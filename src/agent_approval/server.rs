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
        dsh_response, hook_response, parse_dsh_activity, question_response, route, Activity, Agent,
        Decision, HookInput, Kind, ACTIVITY_PATH, DSH_ACTIVITY_PATH,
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

/// 岛上要知道的事：该显示一张卡片，或者该把某张收掉。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ApprovalEvent {
    Requested(ApprovalRequest),
    Closed { id: u64 },
}

pub(crate) type Notify = Arc<dyn Fn(ApprovalEvent) + Send + Sync>;

/// 监听线程、请求线程和界面共用的一份状态。
pub(crate) struct Shared {
    queue: Mutex<Queue>,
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

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn decide(&self, id: u64, outcome: Outcome) -> Result<(), String> {
        self.queue().decide(id, outcome)?;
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
    if route.is_none() && request.path != ACTIVITY_PATH && request.path != DSH_ACTIVITY_PATH {
        return Err(HttpError { status: 404, message: "不认识的路径。" });
    }
    check_access(&request, &shared.token, port)?;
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
    let input = if kind == Kind::DshPermission {
        let (input, version, _) = HookInput::parse_dsh(&request.body).map_err(|message| HttpError { status: 400, message })?;
        if version != 1 {
            return Err(HttpError { status: 400, message: "不支持的 apiVersion。" });
        }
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
        Kind::DshPermission => false,
    };
    let hand_back = !shared.enabled.load(Ordering::Relaxed)
        || question_elsewhere
        || shared.queue().is_shutting_down();
    if hand_back {
        // DSH 插件不认识 `{}`：明确告诉它「这次岛上没参与」，它必须回落。
        return Ok(Some(match kind {
            Kind::DshPermission => dsh_response(None, None, None),
            _ => "{}".to_string(),
        }));
    }

    let suggestions = input.permission_suggestions.clone();
    let tool_input = input.tool_input.clone();
    let (request, shown) = shared.queue().push(agent, kind, input, unix_millis());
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
