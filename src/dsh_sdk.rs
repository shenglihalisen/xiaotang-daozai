//! 岛仔独立 DSH 的 SDK stdio 内核（daozai-sdk profile）。
//!
//! spawn `node $DSH_INSTALL_DIR/lib/bin.js --profile daozai-sdk`（独立 DSH_HOME），
//! 发 `initialize{params:{cwd,provider:'magpie',model:'auto/deepseek-v4.1-flash'}}`，
//! 之后 stdin 发 `session/prompt`、stdout 收 `session.event` / `session.status`。
//! 协议见 `@deepseek-ai/dsh-sdk-protocol`。

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

struct State {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    ready: bool,
    stopped: bool,
    session_id: Option<String>,
    /// 内核正在 initialize（通常 4~5 秒）或 stop 后重启时，先把用户这条消息攒着，
    /// ready 后由 reader 线程补发——不再丢「第一句」。
    pending_prompt: Option<String>,
    /// 最近一次启动/运行错误（成功进入 ready 时清掉），界面用它提示。
    last_error: Option<String>,
    /// 本次 spawn 的时刻：用来判断 initialize 迟迟不回（卡死）还是刚起。
    started_at: Option<Instant>,
    /// 每次 spawn 递增。旧 reader 线程（被 stop / 卡死重启换掉的）用它识别自己已过期，
    /// 不再往新子进程的状态里写 ready/started_at/错误。
    generation: u64,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
fn st() -> &'static Mutex<State> {
    STATE.get_or_init(|| Mutex::new(State {
        child: None,
        stdin: None,
        ready: false,
        stopped: false,
        session_id: None,
        pending_prompt: None,
        last_error: None,
        started_at: None,
        generation: 0,
    }))
}

/// UI 每帧登记 egui Context：后台线程收到事件/变成 ready 后主动 `request_repaint()`，
/// 否则回复要等下一次鼠标或键盘事件才会显示出来。
static CTX: OnceLock<Mutex<Option<eframe::egui::Context>>> = OnceLock::new();

/// 仅测试用：截获 prompt/stop/new_chat，让 UI 交互测试能验证真实按钮/回车接线，
/// 而不必在测试进程里启动 node 内核。非 test 构建完全编译掉。
#[cfg(test)]
static TEST_INTERCEPT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(test)]
static TEST_CALLS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
#[cfg(test)]
pub(crate) fn test_intercept(enabled: bool) {
    use std::sync::atomic::Ordering;
    TEST_INTERCEPT.store(enabled, Ordering::SeqCst);
    if !enabled { test_calls().lock().unwrap_or_else(|e| e.into_inner()).clear(); }
}
#[cfg(test)]
pub(crate) fn test_calls() -> &'static Mutex<Vec<String>> {
    TEST_CALLS.get_or_init(|| Mutex::new(Vec::new()))
}
#[cfg(test)]
fn intercepted() -> bool { TEST_INTERCEPT.load(std::sync::atomic::Ordering::SeqCst) }
#[cfg(test)]
fn record(call: String) { test_calls().lock().unwrap_or_else(|e| e.into_inner()).push(call); }

pub fn attach_ctx(ctx: eframe::egui::Context) {
    let slot = CTX.get_or_init(|| Mutex::new(None));
    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx);
}

fn wake() {
    if let Some(slot) = CTX.get() {
        let ctx = slot.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    }
}

fn dsh_home() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default().join("Daozai").join("dsh-home")
}

fn node_exe() -> String {
    let p = PathBuf::from(r"C:\Program Files\nodejs\node.exe");
    if p.is_file() { p.to_string_lossy().into_owned() } else { "node".into() }
}

/// 给 AI 的默认工作目录。
///
/// 从开机自启/快捷方式启动时进程 cwd 可能是 System32 之类，AI 的文件工具会落在错误位置；
/// 优先用用户主目录（存在才用），否则退回当前 cwd。
fn default_cwd() -> String {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .or_else(|| std::env::current_dir().ok())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// 启动 SDK 内核并发送 initialize（不等待回复；由 reader 线程读）。
pub fn start() -> Result<(), String> {
    let mut s = st().lock().unwrap_or_else(|e| e.into_inner());
    if s.child.as_mut().is_some_and(|c| c.try_wait().ok().flatten().is_none()) { return Ok(()); }
    let dir = std::env::var_os("DSH_INSTALL_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"D:\app\dsh\resources\app\dsh\node_modules\@deepseek-ai\dsh"));
    let bin = dir.join("lib").join("bin.js");
    if !bin.is_file() {
        let msg = format!("找不到 DSH CLI：{}（设置 DSH_INSTALL_DIR 或安装 DSH）", bin.display());
        s.last_error = Some(msg.clone());
        return Err(msg);
    }
    let mut child = match Command::new(node_exe()).arg(&bin).args(["--profile", "daozai-sdk"])
        .env("DSH_HOME", dsh_home()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(e) => {
            let msg = format!("启动 daozai-sdk 失败：{e}");
            s.last_error = Some(msg.clone());
            return Err(msg);
        }
    };
    let stdin = match child.stdin.take() { Some(v) => v, None => { let msg = "dsh_sdk: 子进程没有 stdin".to_string(); s.last_error = Some(msg.clone()); return Err(msg); } };
    let stdout = match child.stdout.take() { Some(v) => v, None => { let msg = "dsh_sdk: 子进程没有 stdout".to_string(); s.last_error = Some(msg.clone()); return Err(msg); } };
    s.stdin = Some(stdin);
    s.child = Some(child);
    s.ready = false;
    s.stopped = false;
    s.session_id = None;
    s.last_error = None;
    s.started_at = Some(Instant::now());
    let generation = s.generation.wrapping_add(1);
    s.generation = generation;
    write_line(s.stdin.as_mut().unwrap(), &serde_json::json!({
        "jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "cwd": default_cwd(),
            "provider":"magpie","model":"auto/deepseek-v4.1-flash"
        }
    }));
    let reader = std::thread::spawn(move || {
        let mut rdr = BufReader::new(stdout);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match rdr.read_until(b'\n', &mut buf) { Ok(0) | Err(_) => break, Ok(_) => {} }
            // 自己已经被新一轮 spawn 取代：旧子进程的残余输出全部丢掉。
            if st().lock().unwrap_or_else(|e| e.into_inner()).generation != generation { break; }
            let line = String::from_utf8_lossy(&buf).trim().to_string();
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
            let method = v.get("method").and_then(|x| x.as_str()).unwrap_or("");
            if v.get("id").and_then(|x| x.as_i64()) == Some(1) && v.get("result").is_some() {
                let mut s = st().lock().unwrap_or_else(|e| e.into_inner());
                s.ready = true;
                s.last_error = None;
                // 启动期间攒下的那条消息，现在就发。
                if let Some(text) = s.pending_prompt.take() { let _ = send_prompt(&mut s, &text); }
                drop(s);
                wake();
            } else if method == "session.status" {
                let p = &v["params"];
                let sid = p["sessionId"].as_str().unwrap_or("").to_string();
                let status = p["status"].as_str().unwrap_or("");
                // 只认当前会话的状态：new_chat 之后旧会话还在跑的 turn 一律不认。
                let mine = { let s = st().lock().unwrap_or_else(|e| e.into_inner()); s.session_id.as_deref() == Some(sid.as_str()) };
                if !mine { continue; }
                let mut g = crate::ai_native::lock();
                if g.selected.is_none() { g.selected = Some(sid); g.cursor = 0; }
                g.state.running = status == "running";
                g.state.active = status == "running";
                drop(g);
                wake();
            } else if method == "session.event" {
                let p = &v["params"];
                let sid = p["sessionId"].as_str().unwrap_or("").to_string();
                // 旧会话（new_chat 之前那个）的迟到事件不该混进新对话。
                let mine = { let s = st().lock().unwrap_or_else(|e| e.into_inner()); s.session_id.as_deref() == Some(sid.as_str()) };
                if !mine { continue; }
                let ev = &p["event"];
                let seq = ev["seq"].as_i64().unwrap_or(0);
                let et = ev["type"].as_str().unwrap_or("");
                let mut text = String::new();
                let mut name = String::new();
                let mut call = String::new();
                let mut args = String::new();
                let mut is_err = false;
                let kind = match et {
                    "turn/start" => "turn_start",
                    "turn/end" => "turn_end",
                    "assistant/message" => {
                        if let Some(a) = ev["data"]["message"]["content"].as_array() {
                            for b in a { if b["type"] == "text" { text.push_str(b["text"].as_str().unwrap_or("")); } }
                        }
                        "text"
                    }
                    "tool/call" => {
                        name = ev["data"]["name"].as_str().unwrap_or("").to_string();
                        call = ev["data"]["callId"].as_str().unwrap_or("").to_string();
                        args = ev["data"]["arguments"].as_str().unwrap_or("").to_string();
                        "tool_call"
                    }
                    "tool/result" => {
                        call = ev["data"]["message"]["toolCallId"].as_str().unwrap_or("").to_string();
                        is_err = ev["data"]["message"]["isError"].as_bool().unwrap_or(false);
                        "tool_result"
                    }
                    _ => "reasoning",
                };
                let mut g = crate::ai_native::lock();
                if g.selected.is_none() && !sid.is_empty() { g.selected = Some(sid.clone()); g.cursor = 0; }
                let _ = g.apply_event(&serde_json::json!({"session_id": sid, "seq": seq, "kind": kind, "text": text, "name": name, "call_id": call, "args": args, "is_error": is_err}));
                drop(g);
                wake();
            }
        }
        // stdout 断了 = 子进程退出。若不是用户主动 stop，记一笔让界面能提示。
        // 只在自己还是当前 generation 时才动状态，避免把新子进程的 ready/started_at 抹掉。
        let mut s = st().lock().unwrap_or_else(|e| e.into_inner());
        if s.generation == generation {
            s.ready = false;
            s.started_at = None;
            if !s.stopped && s.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(Some(_)))) {
                s.child = None;
                s.stdin = None;
                if s.last_error.is_none() { s.last_error = Some("AI 内核意外退出，正在自动重启…".into()); }
            }
        }
        drop(s);
        wake();
    });
    let _ = reader;
    Ok(())
}

fn write_line(w: &mut impl Write, v: &serde_json::Value) {
    let _ = w.write_all(format!("{v}\n").as_bytes());
    let _ = w.flush();
}

/// 就地把一条文字发进当前会话（要求 ready、有 stdin）。session id 首次发送时生成。
fn send_prompt(s: &mut State, text: &str) -> bool {
    if !s.ready { return false; }
    let sid = match s.session_id.clone() {
        Some(id) => id,
        None => {
            let id = format!("daozai-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs());
            s.session_id = Some(id.clone());
            id
        }
    };
    let Some(w) = s.stdin.as_mut() else { return false };
    write_line(w, &serde_json::json!({
        "jsonrpc":"2.0","id":2,"method":"session/prompt","params":{
            "sessionId":sid,"contentBlocks":[{"type":"text","text":text}]
        }
    }));
    true
}

/// 发一条用户文字（未知 sessionId 会由 SDK 懒创建 session，默认 preset 是 daozai-slim）。
///
/// 内核还在启动（initialize 没回）或刚被 stop：消息先攒着、返回 true，ready 后由 reader 补发。
/// 只有内核实在起不来（start 失败）才返回 false。
pub fn prompt(text: &str) -> bool {
    let text = text.trim();
    if text.is_empty() { return false; }
    #[cfg(test)]
    if intercepted() { record(format!("prompt:{text}")); return true; }
    let mut s = st().lock().unwrap_or_else(|e| e.into_inner());
    if s.stopped {
        s.stopped = false;
        s.pending_prompt = Some(text.to_string());
        drop(s);
        return match start() {
            Ok(()) => true,
            Err(_) => { st().lock().unwrap_or_else(|e| e.into_inner()).pending_prompt = None; false }
        };
    }
    if s.ready { return send_prompt(&mut s, text); }
    let alive = s.child.as_mut().is_some_and(|c| c.try_wait().ok().flatten().is_none());
    s.pending_prompt = Some(text.to_string());
    if alive { return true; }
    drop(s);
    match start() {
        Ok(()) => true,
        Err(_) => { st().lock().unwrap_or_else(|e| e.into_inner()).pending_prompt = None; false }
    }
}

pub fn stop() {
    #[cfg(test)]
    if intercepted() {
        record("stop".into());
        let mut g = crate::ai_native::lock();
        g.state.running = false;
        g.state.active = false;
        return;
    }
    let mut s = st().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(mut c) = s.child.take() { let _ = c.kill(); let _ = c.wait(); }
    s.stdin = None;
    s.ready = false;
    s.stopped = true;
    s.pending_prompt = None;
    s.started_at = None;
    drop(s);
    let mut g = crate::ai_native::lock();
    g.state.running = false;
    g.state.active = false;
    drop(g);
    wake();
}

/// 给界面的一行状态提示（内核起不来/退出时才有，正常 ready 或用户主动 stop 时为 None）。
pub fn status_line() -> Option<String> {
    let mut s = st().lock().unwrap_or_else(|e| e.into_inner());
    if s.stopped || s.ready { return None; }
    if let Some(err) = &s.last_error { return Some(err.clone()); }
    let exited = s.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(Some(_))));
    if exited { return Some("AI 内核已退出，正在自动重启…".into()); }
    if s.started_at.is_some_and(|t| t.elapsed() > Duration::from_secs(12)) && s.child.is_some() {
        return Some("AI 内核启动较慢（首次启动或独立 DSH 环境缺失时会这样）…".into());
    }
    None
}

/// UI 每帧调用：按需自动启动（stopped 时不动）。
/// 子进程活着但超过 25 秒还没 ready 视为卡死，杀掉重来；两次尝试之间至少隔 3 秒。
pub fn ensure_started() {
    let stopped = { st().lock().unwrap_or_else(|e| e.into_inner()).stopped };
    if stopped { return; }
    let alive = { let mut s = st().lock().unwrap_or_else(|e| e.into_inner()); s.child.as_mut().is_some_and(|c| c.try_wait().ok().flatten().is_none()) };
    if alive {
        let hung = {
            let s = st().lock().unwrap_or_else(|e| e.into_inner());
            !s.ready && s.started_at.is_some_and(|t| t.elapsed() > Duration::from_secs(25))
        };
        if !hung { return; }
        let mut s = st().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut c) = s.child.take() { let _ = c.kill(); let _ = c.wait(); }
        s.stdin = None;
        s.ready = false;
        s.started_at = None;
        s.last_error = Some("AI 内核启动超时，正在重试…".into());
        drop(s);
    }
    static LAST_TRY: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    let mut last = LAST_TRY.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) { return; }
    *last = Some(Instant::now());
    drop(last);
    let _ = start();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_rejects_blank_text_without_starting_anything() {
        assert!(!prompt(""));
        assert!(!prompt("   "));
    }

    #[test]
    fn status_line_is_quiet_when_stopped_or_ready() {
        {
            let mut s = st().lock().unwrap_or_else(|e| e.into_inner());
            s.stopped = true;
            s.ready = false;
            s.last_error = Some("x".into());
        }
        assert!(status_line().is_none(), "主动 stop 后不再提示错误");
        {
            let mut s = st().lock().unwrap_or_else(|e| e.into_inner());
            s.stopped = false;
            s.ready = true;
            s.last_error = None;
        }
        assert!(status_line().is_none(), "ready 后没有提示");
        {
            let mut s = st().lock().unwrap_or_else(|e| e.into_inner());
            s.ready = false;
            s.last_error = Some("找不到 DSH CLI".into());
        }
        assert_eq!(status_line().as_deref(), Some("找不到 DSH CLI"));
        {
            let mut s = st().lock().unwrap_or_else(|e| e.into_inner());
            s.last_error = None;
            s.child = None;
            s.started_at = None;
        }
        assert!(status_line().is_none());
    }

    fn wait_ready() {
        for _ in 0..300 {
            if st().lock().unwrap().ready { return; }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        panic!("dsh_sdk not ready");
    }

    fn wait_text() -> bool {
        // Magpie 网关偶发慢响应（模型首次路由可能超过 30s），给足 90s 避免误报。
        for _ in 0..600 {
            if crate::ai_native::lock().messages.iter().any(|m| m.kind == "text" && !m.text.is_empty()) { return true; }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        false
    }

    /// 内核刚启动（initialize 还没回）就发消息：应返回 true 并排队，ready 后自动补发，不丢第一句。
    #[test]
    #[ignore = "needs node + dsh install"]
    fn sdk_prompt_during_startup_is_queued() {
        *crate::ai_native::lock() = crate::ai_native::NativeState::new();
        start().unwrap();
        // 不等 ready，立刻发（initialize 正常要 4~5 秒）
        assert!(prompt("只回两个字：在的"), "启动期提交应被接受（排队）");
        assert!(wait_text(), "排队的那句应在 ready 后自动发出并收到回复");
        stop();
    }

    /// 点过停止之后再发：应自动重启内核并发出，不再需要用户点第二次。
    #[test]
    #[ignore = "needs node + dsh install"]
    fn sdk_prompt_after_stop_restarts_and_sends() {
        *crate::ai_native::lock() = crate::ai_native::NativeState::new();
        start().unwrap();
        wait_ready();
        stop();
        assert!(st().lock().unwrap().stopped);
        *crate::ai_native::lock() = crate::ai_native::NativeState::new();
        assert!(prompt("只回两个字：在的"), "stop 后提交应触发重启并排队");
        assert!(!st().lock().unwrap().stopped, "重新提交应清掉 stopped");
        assert!(wait_text(), "重启后应自动发出并收到回复");
        stop();
    }

    #[test]
    #[ignore = "needs node + dsh install"]
    fn sdk_smoke() {
        *crate::ai_native::lock() = crate::ai_native::NativeState::new();
        start().unwrap();
        for _ in 0..300 { if st().lock().unwrap().ready { break; } std::thread::sleep(std::time::Duration::from_millis(100)); }
        assert!(st().lock().unwrap().ready, "dsh_sdk not ready");
        st().lock().unwrap().session_id = Some(format!("smoke-{}", std::process::id()));
        assert!(prompt("只回两个字：在的"));
        let mut got = false;
        for _ in 0..600 { if crate::ai_native::lock().messages.iter().any(|m| m.kind == "text" && !m.text.is_empty()) { got = true; break; } std::thread::sleep(std::time::Duration::from_millis(150)); }
        { let ms = crate::ai_native::lock().messages.clone(); println!("DBG msgs={} ", ms.len()); for m in ms.iter().take(25) { println!("DBG kind={} textlen={}", m.kind, m.text.len()); } let g = crate::ai_native::lock(); println!("DBG cursor={} sel={:?} running={}", g.cursor, g.selected, g.state.running); }
        assert!(got, "no text message in ai_native");
        stop();
    }
}

pub fn new_chat() {
    #[cfg(test)]
    if intercepted() { record("new_chat".into()); }
    let mut s = st().lock().unwrap_or_else(|e| e.into_inner());
    s.session_id = None;
    s.stopped = false;
    s.pending_prompt = None;
    drop(s);
    let mut g = crate::ai_native::lock();
    g.messages.clear();
    g.cursor = 0;
    g.selected = None;
    g.state.running = false;
    g.state.active = false;
    g.last_error = None;
    drop(g);
    wake();
}
