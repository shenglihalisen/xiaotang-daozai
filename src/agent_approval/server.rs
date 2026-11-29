//! 127.0.0.1 上的审批监听。
//!
//! 每个钩子请求一个线程：用户做决定期间，这个线程一直挂着连接，等到用户给出选择、
//! 等待超时、或者岛仔退出时才回答。同时它还盯着套接字——用户在终端里按 Esc 时 agent 会关掉连接，
//! 卡片也得跟着消失。

use std::{
    io::{BufReader, ErrorKind},
    net::{TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use super::{
    decision::{
        dsh_answer_response, dsh_queued, dsh_response, dsh_result, hook_response, parse_dsh_activity,
        parse_dsh_question, question_response, route, Activity, Agent, Decision, HookInput, Kind,
        ACTIVITY_PATH, DSH_ACTIVITY_PATH, DSH_QUESTION_PATH, DSH_RESULT_PATH,
    },
    http::{check_access, read_request, write_response, HttpError},
    queue::{ApprovalRequest, CloseReason, Outcome, Queue},
};

/// 一个请求最多用多久读完。
const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// 等待中的请求多久看一次有没有挂断。
const POLL_INTERVAL: Duration = Duration::from_millis(250);
/// 退出时等等待中的请求被回答多久。
const SHUTDOWN_WAIT: Duration = Duration::from_secs(1);
/// 异步模式：决定最多替插件留这么久，之后丢弃（插件应在此之前取走）。
const RESULT_TTL: Duration = Duration::from_secs(600);
/// 异步模式：卡片挂这么久还没人点，就当交回终端，免得一直挂在屏幕上。
const PENDING_TTL: Duration = Duration::from_secs(130);

/// 岛上要知道的事：该显示一张卡片，或者该把某张收掉。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ApprovalEvent {
    Requested(ApprovalRequest),
    Closed { id: u64 },
}

pub(crate) type Notify = Arc<dyn Fn(ApprovalEvent) + Send + Sync>;

/// 异步模式的账本：哪些请求在等、哪些已经有结果但插件还没来取。
#[derive(Default)]
struct AsyncState {
    pending: std::collections::HashMap<u64, Instant>,
    results: std::collections::HashMap<u64, (Outcome, Instant)>,
}

/// 监听线程、请求线程和界面共用的一份状态。
pub(crate) struct Shared {
    queue: Mutex<Queue>,
    async_state: Mutex<AsyncState>,
    changed: Condvar,
    /// 关掉时：请求立刻交回终端，装着的钩子不花任何代价。
    enabled: AtomicBool,
    token: String,
    wait_limit: Duration,
    notify: Notify,
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn async_state(&self) -> MutexGuard<'_, AsyncState> {
        self.async_state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
    }

    /// 异步请求入账：卡片照常显示，但没有线程等它，结果要等插件来取。
    pub fn queue_async(&self, id: u64, requested: ApprovalRequest) {
        self.async_state().pending.insert(id, Instant::now());
        (self.notify)(ApprovalEvent::Requested(requested));
    }

    /// 插件来取结果：还没决定给 None，决定了把结果交给它并销账。
    pub fn take_result(&self, id: u64) -> Option<Option<Outcome>> {
        self.sweep_async();
        let mut state = self.async_state();
        if let Some((outcome, _)) = state.results.remove(&id) {
            return Some(Some(outcome));
        }
        state.pending.contains_key(&id).then_some(None)
    }

    /// 丢掉过期的东西：结果留 10 分钟；卡片挂过 130 秒当交回终端。
    fn sweep_async(&self) {
        let mut state = self.async_state();
        state.results.retain(|_, (_, at)| at.elapsed() < RESULT_TTL);
        let expired: Vec<u64> = state
            .pending
            .iter()
            .filter(|(_, at)| at.elapsed() >= PENDING_TTL)
            .map(|(id, _)| *id)
            .collect();
        if expired.is_empty() {
            return;
        }
        for id in &expired {
            state.pending.remove(id);
        }
        drop(state);
        // 先把卡片收掉，再记结果：锁顺序始终是 queue → async_state。
        for id in expired {
            let next = self.queue().remove(id);
            self.async_state().results.insert(id, (Outcome { decision: Decision::Terminal, message: None, answers: None }, Instant::now()));
            if let Some(next) = next {
                (self.notify)(ApprovalEvent::Requested(next));
            }
        }
    }

    pub fn decide(&self, id: u64, outcome: Outcome) -> Result<(), String> {
        let asynchronous = self.async_state().pending.contains_key(&id);
        let next = {
            let mut queue = self.queue();
            queue.decide(id, outcome.clone())?;
            // 异步请求没有等待线程：卡片当场收掉，结果留着等插件来取。
            if asynchronous {
                queue.remove(id)
            } else {
                None
            }
        };
        if asynchronous {
            let mut state = self.async_state();
            state.pending.remove(&id);
            state.results.insert(id, (outcome, Instant::now()));
        }
        if let Some(next) = next {
            (self.notify)(ApprovalEvent::Requested(next));
        }
        self.changed.notify_all();
        Ok(())
    }

    pub fn pending(&self) -> Vec<ApprovalRequest> {
        self.queue().shown()
    }

    /// 会话在岛上没有参与的情况下走下去了：它等待中的线程自己把卡片收掉。
    pub fn settle_elsewhere(&self, agent: Agent, activity: &Activity) -> Vec<u64> {
        let settled = self.queue().settle_elsewhere(agent, activity);
        if !settled.is_empty() {
            self.changed.notify_all();
        }
        settled
    }

    /// 让每个等待中的请求都交回终端，等一小会儿把回答发出去。
    pub fn shut_down(&self) {
        self.queue().shut_down();
        self.changed.notify_all();
        let deadline = Instant::now() + SHUTDOWN_WAIT;
        let mut queue = self.queue();
        while queue.len() > 0 && Instant::now() < deadline {
            queue = self
                .changed
                .wait_timeout(queue, POLL_INTERVAL)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// 在 `preferred_port` 上监听，被占用时换一个空闲端口。返回共享状态和实际端口。
pub(crate) fn listen(
    preferred_port: u16,
    token: String,
    wait_limit: Duration,
    notify: Notify,
) -> Result<(Arc<Shared>, u16), String> {
    let listener = TcpListener::bind(("127.0.0.1", preferred_port))
        .or_else(|_| TcpListener::bind(("127.0.0.1", 0)))
        .map_err(|error| format!("审批端点起不来：{error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| format!("审批端点没有地址：{error}"))?
        .port();
    let shared = Arc::new(Shared {
        queue: Mutex::new(Queue::default()),
        async_state: Mutex::new(AsyncState::default()),
        changed: Condvar::new(),
        enabled: AtomicBool::new(false),
        token,
        wait_limit,
        notify,
    });
    let accepting = Arc::clone(&shared);
    thread::Builder::new()
        .name("agent-approval".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let shared = Arc::clone(&accepting);
                let _ = thread::Builder::new()
                    .name("agent-approval-request".into())
                    .spawn(move || handle(&shared, stream, port));
            }
        })
        .map_err(|error| format!("审批端点线程起不来：{error}"))?;
    Ok((shared, port))
}

fn handle(shared: &Shared, stream: TcpStream, port: u16) {
    let (status, body) = match answer(shared, &stream, port) {
        Ok(Some(body)) => (200, body),
        // agent 挂断了：没人可回答。
        Ok(None) => return,
        Err(error) => (error.status, serde_json::json!({ "error": error.message }).to_string()),
    };
    let _ = stream.set_nonblocking(false);
    let _ = write_response(&mut &stream, status, &body);
}

/// 钩子的回答；agent 在等待中挂断时是 None。
fn answer(shared: &Shared, stream: &TcpStream, port: u16) -> Result<Option<String>, HttpError> {
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let request = read_request(&mut BufReader::new(stream))?;
    if request.method != "POST" {
        return Err(HttpError { status: 405, message: "只接受 POST。" });
    }
    let route = route(&request.path);
    if route.is_none()
        && request.path != ACTIVITY_PATH
        && request.path != DSH_ACTIVITY_PATH
        && request.path != DSH_RESULT_PATH
        && request.path != DSH_QUESTION_PATH
    {
        return Err(HttpError { status: 404, message: "不认识的路径。" });
    }
    check_access(&request, &shared.token, port)?;
    if request.path == DSH_RESULT_PATH {
        let body: serde_json::Value =
            serde_json::from_slice(&request.body).map_err(|_| HttpError { status: 400, message: "请求体不是 JSON。" })?;
        let id = body
            .get("id")
            .and_then(serde_json::Value::as_u64)
            .ok_or(HttpError { status: 400, message: "缺少 id。" })?;
        return Ok(Some(match shared.take_result(id) {
            // 异步模式下插件手里本来就有自己的 `suggestions`，不用岛仔再回传一遍。
            Some(Some(outcome)) => dsh_result(Some(outcome.decision), outcome.message.as_deref(), None),
            Some(None) => dsh_result(None, None, None),
            None => return Err(HttpError { status: 404, message: "这个请求已经过期或者不存在。" }),
        }));
    }

    let Some((agent, kind)) = route else {
        // 活动事件：立刻回答；它们都在后台跑，不读回任何东西。
        let (agent, activity) = if request.path == DSH_ACTIVITY_PATH {
            (Agent::Dsh, parse_dsh_activity(&request.body).map_err(|message| HttpError { status: 400, message })?)
        } else {
            (Agent::ClaudeCode, Activity::parse(&request.body).map_err(|message| HttpError { status: 400, message })?)
        };
        if let Some(activity) = activity {
            shared.settle_elsewhere(agent, &activity);
        }
        return Ok(Some("{}".to_string()));
    };
    // DSH 插件用自己的一套字段；版本不认识就明确拒绝，让插件回落。
    let mut asynchronous = false;
    let input = if kind == Kind::DshQuestion {
        let (input, version) =
            parse_dsh_question(&request.body).map_err(|message| HttpError { status: 400, message })?;
        if version != 1 {
            return Err(HttpError { status: 400, message: "不支持的 apiVersion。" });
        }
        input
    } else if kind == Kind::DshPermission {
        let (input, version, async_mode, _) =
            HookInput::parse_dsh(&request.body).map_err(|message| HttpError { status: 400, message })?;
        if version != 1 {
            return Err(HttpError { status: 400, message: "不支持的 apiVersion。" });
        }
        asynchronous = async_mode;
        input
    } else {
        HookInput::parse(&request.body).map_err(|message| HttpError { status: 400, message })?
    };

    // 提问也会从 PermissionRequest 过来（PreToolUse 交还之后，或那条钩子没装时）：
    // 立刻让终端去问。反过来，PreToolUse 那条路径只接受 AskUserQuestion，
    // 不管装钩子时用的什么 matcher。
    let question_elsewhere = match kind {
        Kind::Permission => input.is_question(),
        Kind::Question => !input.is_question(),
        Kind::DshPermission | Kind::DshQuestion => false,
    };
    let hand_back = !shared.enabled.load(Ordering::Relaxed)
        || question_elsewhere
        || shared.queue().is_shutting_down();
    if hand_back {
        // DSH 插件不认识 `{}`：明确告诉它「这次岛上没参与」，它必须回落。
        return Ok(Some(match kind {
            Kind::DshPermission => dsh_response(None, None, None),
            Kind::DshQuestion => dsh_answer_response(None),
            _ => "{}".to_string(),
        }));
    }

    let suggestions = input.permission_suggestions.clone();
    let tool_input = input.tool_input.clone();
    let (request, shown) = shared.queue().push(agent, kind, input, unix_millis());
    if asynchronous {
        // 卡片照常显示；插件立刻拿到 id，之后用 /dsh/permission-result 取结果。
        shared.queue_async(request.id, request.clone());
        return Ok(Some(dsh_queued(request.id)));
    }
    if shown {
        (shared.notify)(ApprovalEvent::Requested(request.clone()));
    }
    let (outcome, reason) = wait(shared, stream, request.id, Instant::now() + shared.wait_limit);

    let next = shared.queue().remove(request.id);
    shared.changed.notify_all();
    (shared.notify)(ApprovalEvent::Closed { id: request.id });
    if let Some(next) = next {
        (shared.notify)(ApprovalEvent::Requested(next));
    }
    if reason == CloseReason::Disconnected {
        return Ok(None);
    }
    let decision = outcome.as_ref().map(|outcome| outcome.decision);
    Ok(Some(match kind {
        Kind::Permission => {
            let message = outcome.as_ref().and_then(|outcome| outcome.message.as_deref());
            hook_response(decision, message, suggestions.as_ref())
        }
        Kind::Question => {
            let answers = outcome
                .as_ref()
                .filter(|_| decision == Some(Decision::Answer))
                .and_then(|outcome| outcome.answers.as_ref());
            question_response(answers, &tool_input)
        }
        Kind::DshPermission => {
            let message = outcome.as_ref().and_then(|outcome| outcome.message.as_deref());
            dsh_response(decision, message, suggestions.as_ref())
        }
        Kind::DshQuestion => {
            let answers = outcome
                .as_ref()
                .filter(|_| decision == Some(Decision::Answer))
                .and_then(|outcome| outcome.answers.as_ref());
            dsh_answer_response(answers)
        }
    }))
}

/// 等用户的选择、等到时限、等到挂断，或者等到岛仔退出。
fn wait(shared: &Shared, stream: &TcpStream, id: u64, deadline: Instant) -> (Option<Outcome>, CloseReason) {
    loop {
        {
            let queue = shared.queue();
            if let Some(outcome) = queue.outcome(id) {
                let reason = if outcome.decision == Decision::Terminal {
                    CloseReason::HandedBack
                } else {
                    CloseReason::Decided
                };
                return (Some(outcome), reason);
            }
            if queue.answered_elsewhere(id) {
                return (None, CloseReason::AnsweredElsewhere);
            }
            if queue.is_shutting_down() {
                return (None, CloseReason::Shutdown);
            }
            let now = Instant::now();
            if now >= deadline {
                return (None, CloseReason::Timeout);
            }
            let _ = shared
                .changed
                .wait_timeout(queue, POLL_INTERVAL.min(deadline - now))
                .unwrap_or_else(PoisonError::into_inner);
        }
        if hung_up(stream) {
            return (None, CloseReason::Disconnected);
        }
    }
}

/// agent 是不是关掉了它那一端：读一下就知道了——会阻塞说明连接还活着。
fn hung_up(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return false;
    }
    let mut byte = [0u8; 1];
    let closed = match stream.peek(&mut byte) {
        Ok(0) => true,
        Ok(_) => false,
        Err(error) => error.kind() != ErrorKind::WouldBlock,
    };
    let _ = stream.set_nonblocking(false);
    closed
}

fn unix_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}
