//! DSH 原生桥接数据层（docs/dsh-bridge-contract-v1.md §3）。
//!
//! 纯状态机：DSH Host 插件推来的 `dsh_sessions` / `dsh_state` / `dsh_event` /
//! `dsh_command_result` 都交给这里，`NativeState` 维护会话列表、当前会话的
//! 事件流和待拉取命令。没有 IO、没有全局状态，全部可单测。
//!
//! 用法（plugin_notice）：
//! - 收到 `dsh_sessions` → `state.apply_sessions(&value)`
//! - 收到 `dsh_state` → `state.apply_state(&value)`
//! - 收到 `dsh_event` → `state.apply_event(&value)`
//! - 收到 `dsh_command_result` → `state.apply_command_result(&value)`
//! - 回答 `poll_dsh_command` → `state.poll_response()`
//!   （有命令：`{"command": {...}}`，没有：`{"command": null}`）

use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Map, Value};

/// `new_chat()` 新建会话时使用的默认 agent preset。
pub const DEFAULT_AGENT_PRESET: &str = "daozai-slim";
/// `read` 命令默认一次最多取多少条。
pub const READ_MAX: i64 = 200;

/// 一条 `dsh_sessions` 会话摘要（契约 §1.1）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NativeSession {
    pub id: String,
    pub title: String,
    pub cwd: Option<String>,
    pub running: bool,
    pub updated_at: i64,
    pub blank: bool,
    pub agent_preset: Option<String>,
}

/// 一条统一 DTO 事件（契约 §1.3）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NativeEvent {
    pub seq: i64,
    pub kind: String,
    pub text: String,
    pub name: String,
    pub call_id: String,
    pub args: String,
    pub is_error: bool,
}

impl NativeEvent {
    /// 本地先显示的用户消息：`seq = -1`，不参与 seq 去重。
    pub fn local_text(text: &str) -> Self {
        Self {
            seq: -1,
            kind: "text".to_string(),
            text: text.to_string(),
            ..Self::default()
        }
    }

    pub fn is_local(&self) -> bool {
        self.seq < 0
    }
}

/// `dsh_state` —— 选中会话的状态（契约 §1.2）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DshState {
    pub session_id: String,
    pub cursor: i64,
    pub active: bool,
    pub running: bool,
    pub queue: i64,
    pub pending_input: Vec<String>,
}

/// 岛仔 → DSH 的一条待拉取命令（契约 §2.1）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DshCommand {
    pub id: String,
    pub kind: String,
    pub session_id: String,
    pub after_seq: i64,
    pub max: i64,
    pub text: String,
    pub request_id: String,
    pub cwd: String,
    pub agent_preset: String,
}

impl DshCommand {
    pub fn read(session_id: &str, after_seq: i64, max: i64) -> Self {
        Self {
            kind: "read".to_string(),
            session_id: session_id.to_string(),
            after_seq,
            max,
            ..Self::default()
        }
    }

    pub fn create(agent_preset: &str) -> Self {
        Self {
            kind: "create".to_string(),
            agent_preset: agent_preset.to_string(),
            ..Self::default()
        }
    }

    pub fn prompt(session_id: &str, text: &str, request_id: &str) -> Self {
        Self {
            kind: "prompt".to_string(),
            session_id: session_id.to_string(),
            text: text.to_string(),
            request_id: request_id.to_string(),
            ..Self::default()
        }
    }

    pub fn cancel(session_id: &str) -> Self {
        Self {
            kind: "cancel".to_string(),
            session_id: session_id.to_string(),
            ..Self::default()
        }
    }

    /// 给 `poll_dsh_command` 的 `command` 字段用的 JSON：按 kind 只带有意义的字段。
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("id".to_string(), Value::String(self.id.clone()));
        m.insert("kind".to_string(), Value::String(self.kind.clone()));
        match self.kind.as_str() {
            "read" => {
                m.insert(
                    "session_id".to_string(),
                    Value::String(self.session_id.clone()),
                );
                m.insert("after_seq".to_string(), json!(self.after_seq));
                m.insert(
                    "max".to_string(),
                    json!(if self.max > 0 { self.max } else { READ_MAX }),
                );
            }
            "create" => {
                if !self.cwd.is_empty() {
                    m.insert("cwd".to_string(), Value::String(self.cwd.clone()));
                }
                if !self.agent_preset.is_empty() {
                    m.insert(
                        "agent_preset".to_string(),
                        Value::String(self.agent_preset.clone()),
                    );
                }
            }
            "prompt" => {
                m.insert(
                    "session_id".to_string(),
                    Value::String(self.session_id.clone()),
                );
                m.insert("text".to_string(), Value::String(self.text.clone()));
                m.insert(
                    "request_id".to_string(),
                    Value::String(self.request_id.clone()),
                );
            }
            "cancel" => {
                m.insert(
                    "session_id".to_string(),
                    Value::String(self.session_id.clone()),
                );
            }
            _ => {
                if !self.session_id.is_empty() {
                    m.insert(
                        "session_id".to_string(),
                        Value::String(self.session_id.clone()),
                    );
                }
                if !self.text.is_empty() {
                    m.insert("text".to_string(), Value::String(self.text.clone()));
                }
            }
        }
        Value::Object(m)
    }
}

/// 岛仔端 DSH 原生状态（契约 §3）。
#[derive(Debug, Clone)]
pub struct NativeState {
    /// 来自 `dsh_sessions` 的会话列表快照。
    pub sessions: Vec<NativeSession>,
    /// 当前看/聊的 session id。
    pub selected: Option<String>,
    /// 来自 `dsh_event` / read result 的事件流（含 seq=-1 的本地回显）。
    pub messages: Vec<NativeEvent>,
    /// 已收到的最大 seq（去重用）。
    pub cursor: i64,
    /// `dsh_state` —— 选中会话状态。
    pub state: DshState,
    /// 等 `poll_dsh_command` 取走的下一条命令。
    pub pending_command: Option<DshCommand>,
    /// 有一个命令在途（已 take / 已提交，等 `dsh_command_result`）。
    pub busy: bool,
    /// 最近一次命令失败的中文原因（成功时清 None）。
    pub last_error: Option<String>,
    /// 已 take 出去、还没等到回执的命令。
    pub in_flight: Option<DshCommand>,
    /// 还没轮到 pending_command 的命令（FIFO）。
    pub command_queue: VecDeque<DshCommand>,
    next_command_seq: u64,
}

impl Default for NativeState {
    fn default() -> Self {
        Self {
            sessions: Vec::new(),
            selected: None,
            messages: Vec::new(),
            cursor: 0,
            state: DshState::default(),
            pending_command: None,
            busy: false,
            last_error: None,
            in_flight: None,
            command_queue: VecDeque::new(),
            next_command_seq: 0,
        }
    }
}

impl NativeState {
    pub fn new() -> Self {
        Self::default()
    }

    // ---------- 入站：DSH → 岛仔 ----------

    /// 收 `dsh_sessions` 快照（可传整个 message 对象或 sessions 数组）。
    pub fn apply_sessions(&mut self, v: &Value) -> bool {
        let arr = if let Some(a) = v.as_array() {
            a
        } else if let Some(a) = v.get("sessions").and_then(Value::as_array) {
            a
        } else if let Some(a) = v
            .get("result")
            .and_then(|r| r.get("sessions"))
            .and_then(Value::as_array)
        {
            a
        } else {
            return false;
        };
        let next: Vec<NativeSession> = arr.iter().filter_map(parse_session).collect();
        let changed = next != self.sessions;
        self.sessions = next;
        changed
    }

    /// 收 `dsh_state` —— 选中会话状态。session_id 与当前 selected 不一致时忽略。
    pub fn apply_state(&mut self, v: &Value) -> bool {
        if !v.is_object() {
            return false;
        }
        let sid = str_any(v, &["session_id", "sessionId"]);
        if let Some(sel) = &self.selected {
            if !sid.is_empty() && sel != &sid {
                return false;
            }
        }
        let pending_input = v
            .get("pending_input")
            .or_else(|| v.get("pendingInput"))
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        self.state = DshState {
            session_id: sid,
            cursor: int_any(v, &["cursor"]),
            active: bool_any(v, &["active"]),
            running: bool_any(v, &["running"]),
            queue: int_any(v, &["queue"]),
            pending_input,
        };
        true
    }

    /// 收一条 `dsh_event`。
    ///
    /// - seq <= cursor：重复，丢弃；
    /// - seq > cursor + 1：有缺口，不瞎填——把 pending_command 设成
    ///   `read{session_id, after_seq: cursor, max: 200}` 请求补齐；
    /// - seq == cursor + 1：append 并推进 cursor。
    pub fn apply_event(&mut self, v: &Value) -> bool {
        if !v.is_object() {
            return false;
        }
        let sid = str_any(v, &["session_id", "sessionId"]);
        if !sid.is_empty() {
            if let Some(sel) = &self.selected {
                if sel != &sid {
                    return false;
                }
            }
        }
        let ev = parse_event(v);
        if ev.seq <= self.cursor {
            return false;
        }
        if ev.seq > self.cursor.saturating_add(1) {
            let target = if sid.is_empty() {
                self.selected.clone().unwrap_or_default()
            } else {
                sid
            };
            self.queue_read(&target, self.cursor, READ_MAX);
            return false;
        }
        self.cursor = ev.seq;
        // 占位事件：DSH 的原始 seq 连续但可投影记录会跳号，插件用
        // `{kind:"reasoning", text:""}` 给不可投影记录占位保连续——
        // 只推进 cursor，不进 messages。
        if ev.kind == "reasoning" && ev.text.is_empty() {
            return true;
        }
        self.messages.push(ev);
        true
    }

    /// 收 `read` 命令的 result：`{events:[...], has_more, cursor}`。
    pub fn apply_event_list(&mut self, events: &Value, has_more: bool, cursor: i64) -> bool {
        let Some(arr) = events.as_array() else {
            return false;
        };
        let mut changed = false;
        for e in arr {
            changed |= self.apply_event(e);
        }
        if has_more {
            let after = self.cursor.max(cursor);
            let sid = self.selected.clone().unwrap_or_default();
            self.queue_read(&sid, after, READ_MAX);
        }
        changed
    }

    /// 收 `dsh_command_result` 整个 message：`{id, ok, result?, error?}`。
    pub fn apply_command_result(&mut self, v: &Value) -> bool {
        let id = str_any(v, &["id"]);
        let ok = bool_any(v, &["ok"]);
        let result = v.get("result").cloned().unwrap_or(Value::Null);
        let error = str_any(v, &["error"]);
        self.apply_command_result_parts(&id, ok, &result, &error)
    }

    /// `apply_command_result` 的拆字段版本（契约 §3 的 `(id, ok, result, error)` 写法）。
    pub fn apply_command_result_parts(
        &mut self,
        id: &str,
        ok: bool,
        result: &Value,
        error: &str,
    ) -> bool {
        let cmd = self.take_in_flight(id);
        let kind = cmd.as_ref().map(|c| c.kind.clone()).unwrap_or_default();
        self.busy = false;
        if !ok {
            self.last_error = Some(if error.trim().is_empty() {
                "命令失败".to_string()
            } else {
                error.to_string()
            });
            return true;
        }
        self.last_error = None;

        // create result → 新会话成为当前选中，清空旧 transcript；随后拉它的历史。
        let looks_create = kind == "create"
            || (kind.is_empty()
                && (result.get("session_id").is_some() || result.get("sessionId").is_some()));
        if looks_create {
            let sid = str_any(result, &["session_id", "sessionId"]);
            if !sid.is_empty() {
                self.selected = Some(sid.clone());
                self.messages.clear();
                self.cursor = 0;
                self.state = DshState::default();
                self.queue_read(&sid, 0, READ_MAX);
            }
        }

        // read result → events 逐条走 apply_event（seq 去重 / 缺口补齐都在里面）。
        if kind == "read" || result.get("events").and_then(Value::as_array).is_some() {
            let has_more = bool_any(result, &["has_more", "hasMore"]);
            let cursor = int_any(result, &["cursor"]);
            let arr = result
                .get("events")
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new()));
            self.apply_event_list(&arr, has_more, cursor);
        }

        if kind == "cancel" {
            self.state.running = false;
        }
        true
    }

    // ---------- 本机操作 ----------

    /// 选会话：设 selected，清 messages/cursor/state，入队 `read after_seq:0`。
    pub fn select(&mut self, session_id: &str) {
        let id = session_id.trim();
        if id.is_empty() {
            return;
        }
        self.selected = Some(id.to_string());
        self.messages.clear();
        self.cursor = 0;
        self.state = DshState::default();
        self.busy = false;
        self.last_error = None;
        self.in_flight = None;
        self.command_queue.clear();
        let mut cmd = DshCommand::read(id, 0, READ_MAX);
        cmd.id = self.alloc_command_id();
        self.pending_command = Some(cmd);
    }

    /// 发消息：非空、not busy、有 selected 时入队 `prompt`，并先本地回显一条 text。
    pub fn submit_text(&mut self, text: &str) -> bool {
        if text.trim().is_empty() || self.busy {
            return false;
        }
        let Some(sid) = self.selected.clone() else {
            return false;
        };
        let id = self.alloc_command_id();
        let cmd = DshCommand {
            id: id.clone(),
            request_id: id,
            ..DshCommand::prompt(&sid, text, "")
        };
        self.busy = true;
        self.enqueue_command(cmd);
        self.messages.push(NativeEvent::local_text(text));
        true
    }

    /// 新对话：入队 `create{agent_preset:"daozai-slim"}`。
    pub fn new_chat(&mut self) {
        let mut cmd = DshCommand::create(DEFAULT_AGENT_PRESET);
        cmd.id = self.alloc_command_id();
        self.busy = true;
        self.enqueue_command(cmd);
    }

    /// 停止：入队 `cancel{selected}`。没有选中会话时什么也不做，返回 false。
    pub fn stop(&mut self) -> bool {
        let Some(sid) = self.selected.clone() else {
            return false;
        };
        let mut cmd = DshCommand::cancel(&sid);
        cmd.id = self.alloc_command_id();
        self.enqueue_command(cmd);
        true
    }

    // ---------- 出站：poll_dsh_command ----------

    /// 取走一条待发的 `poll_dsh_command` 响应：`{"command": {...}}`；无命令返回 None。
    pub fn take_command(&mut self) -> Option<Value> {
        let cmd = self.take_command_obj()?;
        Some(json!({"command": cmd.to_json()}))
    }

    /// 同上，但返回命令结构本身（测试/调用方想看字段时用）。
    pub fn take_command_obj(&mut self) -> Option<DshCommand> {
        let cmd = self.pending_command.take()?;
        self.in_flight = Some(cmd.clone());
        if let Some(next) = self.command_queue.pop_front() {
            self.pending_command = Some(next);
        }
        Some(cmd)
    }

    /// 直接生成给 `poll_dsh_command` 的完整响应：有命令 `{"command":{...}}`，
    /// 没命令 `{"command": null}`。
    pub fn poll_response(&mut self) -> Value {
        self.take_command()
            .unwrap_or_else(|| json!({"command": null}))
    }

    // ---------- 内部 ----------

    fn alloc_command_id(&mut self) -> String {
        self.next_command_seq = self.next_command_seq.saturating_add(1);
        format!("dsh-{}", self.next_command_seq)
    }

    fn enqueue_command(&mut self, cmd: DshCommand) {
        if self.pending_command.is_none() {
            self.pending_command = Some(cmd);
        } else {
            self.command_queue.push_back(cmd);
        }
    }

    fn queue_read(&mut self, session_id: &str, after_seq: i64, max: i64) {
        if session_id.is_empty() {
            return;
        }
        let same = |c: &DshCommand| {
            c.kind == "read" && c.session_id == session_id && c.after_seq == after_seq
        };
        if self.pending_command.as_ref().is_some_and(same) {
            return;
        }
        if self.command_queue.iter().any(same) {
            return;
        }
        let mut cmd = DshCommand::read(session_id, after_seq, max);
        cmd.id = self.alloc_command_id();
        self.enqueue_command(cmd);
    }

    fn take_in_flight(&mut self, id: &str) -> Option<DshCommand> {
        let matched = |c: &DshCommand| id.is_empty() || c.id == id;
        if self.in_flight.as_ref().is_some_and(matched) {
            return self.in_flight.take();
        }
        if self.pending_command.as_ref().is_some_and(matched) {
            return self.pending_command.take();
        }
        None
    }
}

// ---------- Value 解析（宽容缺字段） ----------

fn str_any(v: &Value, keys: &[&str]) -> String {
    for key in keys {
        if let Some(s) = v.get(*key).and_then(Value::as_str) {
            return s.to_string();
        }
    }
    String::new()
}

fn opt_str_any(v: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(s) = v.get(*key).and_then(Value::as_str) {
            if !s.is_empty() {
                return Some(s.to_string());
            }
        }
    }
    None
}

fn bool_any(v: &Value, keys: &[&str]) -> bool {
    for key in keys {
        match v.get(*key) {
            Some(Value::Bool(b)) => return *b,
            Some(Value::Number(n)) => return n.as_i64().unwrap_or(0) != 0,
            Some(Value::String(s)) => return s == "true" || s == "1",
            _ => {}
        }
    }
    false
}

fn int_any(v: &Value, keys: &[&str]) -> i64 {
    for key in keys {
        let Some(n) = v.get(*key) else { continue };
        if let Some(x) = n.as_i64() {
            return x;
        }
        if let Some(x) = n.as_u64() {
            return x as i64;
        }
        if let Some(x) = n.as_f64() {
            return x as i64;
        }
        if let Some(s) = n.as_str() {
            if let Ok(x) = s.parse::<i64>() {
                return x;
            }
        }
    }
    0
}

fn parse_session(v: &Value) -> Option<NativeSession> {
    if !v.is_object() {
        return None;
    }
    let id = str_any(v, &["id", "session_id", "sessionId"]);
    if id.is_empty() {
        return None;
    }
    Some(NativeSession {
        id,
        title: str_any(v, &["title"]),
        cwd: opt_str_any(v, &["cwd"]),
        running: bool_any(v, &["running"]),
        updated_at: int_any(v, &["updated_at", "updatedAt"]),
        blank: bool_any(v, &["blank"]),
        agent_preset: opt_str_any(v, &["agent_preset", "agentPreset"]),
    })
}

fn parse_event(v: &Value) -> NativeEvent {
    NativeEvent {
        seq: int_any(v, &["seq"]),
        kind: str_any(v, &["kind"]),
        text: str_any(v, &["text"]),
        name: str_any(v, &["name"]),
        call_id: str_any(v, &["call_id", "callId"]),
        args: str_any(v, &["args"]),
        is_error: bool_any(v, &["is_error", "isError"]),
    }
}

static GLOBAL: OnceLock<Mutex<NativeState>> = OnceLock::new();

/// 全局 `NativeState`（与 watch::input_* 的全局桥一样，plugin_notice 和 UI 共用一份）。
pub fn global() -> &'static Mutex<NativeState> {
    GLOBAL.get_or_init(|| Mutex::new(NativeState::new()))
}

pub fn lock() -> std::sync::MutexGuard<'static, NativeState> {
    global().lock().unwrap_or_else(|e| e.into_inner())
}

pub fn ingest_sessions(v: &Value) -> bool { lock().apply_sessions(v) }
pub fn ingest_state(v: &Value) -> bool { lock().apply_state(v) }
pub fn ingest_event(v: &Value) -> bool { lock().apply_event(v) }
pub fn ingest_command_result(v: &Value) -> bool { lock().apply_command_result(v) }
pub fn poll_command_response() -> Value { lock().poll_response() }

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn selected_state(session: &str) -> NativeState {
        let mut st = NativeState::default();
        st.select(session);
        // 把 select 产生的 read 命令取走，后面的断言从干净状态开始。
        let _ = st.take_command();
        st
    }

    #[test]
    fn apply_sessions_replaces_list_with_defaults() {
        let mut st = NativeState::default();
        let changed = st.apply_sessions(&json!({
            "method": "dsh_sessions",
            "sessions": [
                {"id": "s1", "title": "标题一", "cwd": "D:\\x", "running": true,
                 "updated_at": 1760000000, "blank": false, "agent_preset": "daozai-slim"},
                {"id": "s2"}
            ]
        }));
        assert!(changed);
        assert_eq!(st.sessions.len(), 2);
        assert_eq!(st.sessions[0].id, "s1");
        assert_eq!(st.sessions[0].title, "标题一");
        assert_eq!(st.sessions[0].cwd.as_deref(), Some("D:\\x"));
        assert!(st.sessions[0].running);
        assert_eq!(st.sessions[0].updated_at, 1760000000);
        assert_eq!(st.sessions[0].agent_preset.as_deref(), Some("daozai-slim"));
        // 缺字段不出错：默认值
        assert_eq!(st.sessions[1].id, "s2");
        assert_eq!(st.sessions[1].title, "");
        assert_eq!(st.sessions[1].cwd, None);
        assert!(!st.sessions[1].blank);
        assert_eq!(st.sessions[1].agent_preset, None);

        // 再来一份是整体替换，不是追加
        st.apply_sessions(&json!({"sessions": [{"id": "s3"}]}));
        assert_eq!(st.sessions.len(), 1);
        assert_eq!(st.sessions[0].id, "s3");
    }

    #[test]
    fn event_seq_dedupe_discards_old_and_appends_next() {
        let mut st = selected_state("s1");
        st.cursor = 3;
        assert!(
            !st.apply_event(&json!({"session_id": "s1", "seq": 3, "kind": "text", "text": "旧"}))
        );
        assert!(
            !st.apply_event(&json!({"session_id": "s1", "seq": 2, "kind": "text", "text": "更旧"}))
        );
        assert!(st.messages.is_empty());
        assert_eq!(st.cursor, 3);

        assert!(
            st.apply_event(&json!({"session_id": "s1", "seq": 4, "kind": "text", "text": "新"}))
        );
        assert_eq!(st.cursor, 4);
        assert_eq!(st.messages.len(), 1);
        assert_eq!(st.messages[0].text, "新");
        assert_eq!(st.messages[0].kind, "text");

        // 同一 seq 再来一次 → 丢弃
        assert!(
            !st.apply_event(&json!({"session_id": "s1", "seq": 4, "kind": "text", "text": "重"}))
        );
        assert_eq!(st.messages.len(), 1);
    }

    #[test]
    fn empty_reasoning_placeholder_advances_cursor_without_message() {
        let mut st = selected_state("s1");
        st.cursor = 6;
        assert!(
            st.apply_event(&json!({"session_id": "s1", "seq": 7, "kind": "reasoning", "text": ""}))
        );
        assert_eq!(st.cursor, 7);
        assert!(st.messages.is_empty());
        assert!(
            st.apply_event(&json!({"session_id": "s1", "seq": 8, "kind": "text", "text": "正文"}))
        );
        assert_eq!(st.cursor, 8);
        assert_eq!(st.messages.len(), 1);
    }

    #[test]
    fn gap_sets_pending_read_after_cursor() {
        let mut st = selected_state("s1");
        st.cursor = 2;
        let accepted =
            st.apply_event(&json!({"session_id": "s1", "seq": 5, "kind": "text", "text": "跳"}));
        assert!(!accepted);
        assert!(st.messages.is_empty(), "缺口事件不能瞎填进 messages");
        assert_eq!(st.cursor, 2);
        let cmd = st.pending_command.as_ref().expect("应设 pending read");
        assert_eq!(cmd.kind, "read");
        assert_eq!(cmd.session_id, "s1");
        assert_eq!(cmd.after_seq, 2);
        assert_eq!(cmd.max, 200);
    }

    #[test]
    fn create_result_selects_new_session_and_clears() {
        let mut st = NativeState::default();
        st.messages.push(NativeEvent::local_text("旧消息"));
        st.cursor = 9;
        st.new_chat();
        let cmd = st.pending_command.clone().expect("new_chat 应入队 create");
        assert_eq!(cmd.kind, "create");
        assert_eq!(cmd.agent_preset, "daozai-slim");
        let id = cmd.id.clone();
        let _ = st.take_command();

        assert!(st.apply_command_result(&json!({
            "method": "dsh_command_result", "id": id, "ok": true,
            "result": {"session_id": "s-new", "agent_preset": "daozai-slim"}
        })));
        assert_eq!(st.selected.as_deref(), Some("s-new"));
        assert!(st.messages.is_empty());
        assert_eq!(st.cursor, 0);
        // create 成功后自动拉新会话历史
        assert_eq!(st.pending_command.as_ref().unwrap().kind, "read");
        assert_eq!(st.pending_command.as_ref().unwrap().after_seq, 0);
    }

    #[test]
    fn select_clears_and_queues_read_from_zero() {
        let mut st = NativeState::default();
        st.messages.push(NativeEvent::local_text("x"));
        st.cursor = 42;
        st.state = DshState {
            session_id: "old".into(),
            cursor: 42,
            active: true,
            ..Default::default()
        };
        st.select("s9");
        assert_eq!(st.selected.as_deref(), Some("s9"));
        assert!(st.messages.is_empty());
        assert_eq!(st.cursor, 0);
        assert_eq!(st.state, DshState::default());
        let cmd = st.pending_command.as_ref().unwrap();
        assert_eq!(cmd.kind, "read");
        assert_eq!(cmd.session_id, "s9");
        assert_eq!(cmd.after_seq, 0);
        assert_eq!(cmd.max, 200);
    }

    #[test]
    fn submit_text_requires_nonempty_not_busy_and_echoes_locally() {
        let mut st = selected_state("s1");
        assert!(!st.submit_text("   "));
        assert!(st.pending_command.is_none());
        assert!(st.submit_text("你好"));
        let cmd = st.pending_command.as_ref().unwrap();
        assert_eq!(cmd.kind, "prompt");
        assert_eq!(cmd.session_id, "s1");
        assert_eq!(cmd.text, "你好");
        assert!(!cmd.request_id.is_empty());
        assert!(st.busy);
        assert_eq!(st.messages.last().unwrap().kind, "text");
        assert_eq!(st.messages.last().unwrap().text, "你好");
        assert_eq!(st.messages.last().unwrap().seq, -1);
        // busy 时再提交被拒
        assert!(!st.submit_text("再来一条"));
    }

    #[test]
    fn apply_state_parses_all_fields() {
        let mut st = selected_state("s1");
        assert!(st.apply_state(&json!({
            "method": "dsh_state", "session_id": "s1", "cursor": 12, "active": true,
            "running": false, "queue": 2, "pending_input": ["approval", "question"]
        })));
        assert_eq!(st.state.session_id, "s1");
        assert_eq!(st.state.cursor, 12);
        assert!(st.state.active);
        assert!(!st.state.running);
        assert_eq!(st.state.queue, 2);
        assert_eq!(
            st.state.pending_input,
            vec!["approval".to_string(), "question".to_string()]
        );
        // 别的 session 的 state 不能盖掉当前选中
        assert!(!st.apply_state(&json!({"session_id": "other", "cursor": 99})));
        assert_eq!(st.state.cursor, 12);
    }

    #[test]
    fn take_command_returns_poll_response_and_clears() {
        let mut st = NativeState::default();
        assert_eq!(st.poll_response(), json!({"command": null}));
        st.select("s1");
        let resp = st.take_command().expect("select 后应有 read 命令");
        assert_eq!(resp["command"]["kind"], "read");
        assert_eq!(resp["command"]["session_id"], "s1");
        assert_eq!(resp["command"]["after_seq"], 0);
        assert_eq!(resp["command"]["max"], 200);
        assert!(st.take_command().is_none());
        assert_eq!(st.poll_response(), json!({"command": null}));
    }

    #[test]
    fn read_result_drains_events_and_asks_for_next_page() {
        let mut st = selected_state("s1");
        st.select("s1");
        let id = st.pending_command.as_ref().unwrap().id.clone();
        let _ = st.take_command();
        assert!(st.apply_command_result(&json!({
            "id": id, "ok": true,
            "result": {"events": [
                {"seq": 1, "kind": "turn_start"},
                {"seq": 2, "kind": "text", "text": "回复"}
            ], "has_more": true, "cursor": 2}
        })));
        assert_eq!(st.cursor, 2);
        assert_eq!(st.messages.len(), 2);
        assert_eq!(st.messages[1].text, "回复");
        let next = st.pending_command.as_ref().expect("has_more 应继续 read");
        assert_eq!(next.kind, "read");
        assert_eq!(next.after_seq, 2);
    }

    #[test]
    fn failed_command_result_sets_error_and_clears_busy() {
        let mut st = selected_state("s1");
        assert!(st.submit_text("hi"));
        let id = st.pending_command.as_ref().unwrap().id.clone();
        let _ = st.take_command();
        assert!(st.apply_command_result(&json!({"id": id, "ok": false, "error": "会话不存在"})));
        assert_eq!(st.last_error.as_deref(), Some("会话不存在"));
        assert!(!st.busy);
    }
}
