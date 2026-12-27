//! 岛仔独立 DSH 的 SDK stdio 内核（daozai-sdk profile）。
//!
//! spawn `node $DSH_INSTALL_DIR/lib/bin.js --profile daozai-sdk`（独立 DSH_HOME），
//! 发 `initialize{params:{cwd,provider:'deepseek-official',model:'deepseek-chat'}}`，
//! 之后 stdin 发 `session/prompt`、stdout 收 `session.event` / `session.status`。
//! 协议见 `@deepseek-ai/dsh-sdk-protocol`。

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Mutex, OnceLock};

struct State {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    ready: bool,
    stopped: bool,
    session_id: Option<String>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
fn st() -> &'static Mutex<State> { STATE.get_or_init(|| Mutex::new(State { child: None, stdin: None, ready: false, stopped: false, session_id: None })) }

fn dsh_home() -> std::path::PathBuf {
    std::env::var_os("APPDATA").map(std::path::PathBuf::from).unwrap_or_default().join("Daozai").join("dsh-home")
}

fn node_exe() -> String { let p = std::path::PathBuf::from(r"C:\Program Files\nodejs\node.exe"); if p.is_file() { p.to_string_lossy().into_owned() } else { "node".into() } }

/// 启动 SDK 内核并发送 initialize（不等待回复；由 reader 线程读）。
pub fn start() -> Result<(), String> {
    let mut s = st().lock().unwrap_or_else(|e| e.into_inner());
    if s.child.as_mut().is_some_and(|c| c.try_wait().ok().flatten().is_none()) { return Ok(()); }
    let dir = std::env::var_os("DSH_INSTALL_DIR").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from(r"D:\app\dsh\resources\app\dsh\node_modules\@deepseek-ai\dsh"));
    let bin = dir.join("lib").join("bin.js");
    if !bin.is_file() { return Err(format!("找不到 DSH CLI: {}", bin.display())); }
    let mut child = Command::new(node_exe()).arg(&bin).args(["--profile", "daozai-sdk"])
        .env("DSH_HOME", dsh_home()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().map_err(|e| format!("启动 daozai-sdk 失败: {e}"))?;
    let stdin = child.stdin.take().ok_or("dsh_sdk: no stdin")?;
    let stdout = child.stdout.take().ok_or("dsh_sdk: no stdout")?;
    s.stdin = Some(stdin); s.child = Some(child); s.ready = false; s.stopped = false; s.session_id = None;
    write_line(s.stdin.as_mut().unwrap(), &serde_json::json!({
        "jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "cwd": std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
            "provider":"magpie","model":"auto/deepseek-v4.1-flash"
        }
    }));
    let reader = std::thread::spawn(move || {
        let mut rdr = BufReader::new(stdout); let mut buf = Vec::new();
        loop { buf.clear(); match rdr.read_until(b'\n', &mut buf) { Ok(0) | Err(_) => break, Ok(_) => {} }
            let line = String::from_utf8_lossy(&buf).trim().to_string();
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
            if v.get("id").and_then(|x| x.as_i64()) == Some(1) && v.get("result").is_some() { st().lock().unwrap_or_else(|e| e.into_inner()).ready = true; }
            else if v.get("method").and_then(|x| x.as_str()) == Some("session.status") {
                let s = &v["params"]["status"];
                let mut g = crate::ai_native::lock();
                if let Some(sid) = v["params"]["sessionId"].as_str() { if g.selected.is_none() { g.selected = Some(sid.to_string()); g.cursor = 0; } }
                g.state.running = s == "running"; g.state.active = s == "running";
            } else if v.get("method").and_then(|x| x.as_str()) == Some("session.event") {
                let p = &v["params"]; let sid = p["sessionId"].as_str().unwrap_or("").to_string();
                let ev = &p["event"]; let seq = ev["seq"].as_i64().unwrap_or(0); let et = ev["type"].as_str().unwrap_or("");
                let mut text = String::new(); let mut name = String::new(); let mut call = String::new(); let mut args = String::new(); let mut is_err = false;
                let kind = match et {
                    "turn/start" => "turn_start",
                    "turn/end" => "turn_end",
                    "assistant/message" => { if let Some(a) = ev["data"]["message"]["content"].as_array() { for b in a { if b["type"]=="text" { text.push_str(b["text"].as_str().unwrap_or("")); } } } "text" }
                    "tool/call" => { name = ev["data"]["name"].as_str().unwrap_or("").to_string(); call = ev["data"]["callId"].as_str().unwrap_or("").to_string(); args = ev["data"]["arguments"].as_str().unwrap_or("").to_string(); "tool_call" }
                    "tool/result" => { call = ev["data"]["message"]["toolCallId"].as_str().unwrap_or("").to_string(); is_err = ev["data"]["message"]["isError"].as_bool().unwrap_or(false); "tool_result" }
                    "assistant/attempt" => "reasoning",
                    _ => "reasoning",
                };
                let mut g = crate::ai_native::lock();
                if g.selected.is_none() && !sid.is_empty() { g.selected = Some(sid.clone()); g.cursor = 0; }
                let _ = g.apply_event(&serde_json::json!({"session_id": sid, "seq": seq, "kind": kind, "text": text, "name": name, "call_id": call, "args": args, "is_error": is_err}));
            }
        }
    });
    let _ = reader;
    Ok(())
}

fn write_line(w: &mut impl Write, v: &serde_json::Value) { let _ = w.write_all(format!("{v}\n").as_bytes()); let _ = w.flush(); }

/// 发一条用户文字（未知 sessionId 会由 SDK 懒创建 session，默认 preset 是 daozai-slim）。
pub fn prompt(text: &str) -> bool {
    let need_restart = { let mut s = st().lock().unwrap_or_else(|e| e.into_inner()); if s.stopped { s.stopped = false; true } else { false } };
    if need_restart { let _ = start(); return false; }
    let mut s = st().lock().unwrap_or_else(|e| e.into_inner());
    if !s.ready { return false; }
    let sid = s.session_id.get_or_insert_with(|| format!("daozai-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs())).clone();
    let Some(w) = s.stdin.as_mut() else { return false };
    write_line(w, &serde_json::json!({
        "jsonrpc":"2.0","id":2,"method":"session/prompt","params":{
            "sessionId":sid,"contentBlocks":[{"type":"text","text":text}]
        }
    }));
    true
}

pub fn stop() { let mut s = st().lock().unwrap_or_else(|e| e.into_inner()); if let Some(mut c) = s.child.take() { let _ = c.kill(); let _ = c.wait(); } s.stdin = None; s.ready = false; s.stopped = true; let mut g = crate::ai_native::lock(); g.state.running = false; g.state.active = false; }

/// 只尝试启动一次（供 UI 每帧调用，不会反复 spawn）。
pub fn ensure_started() {
    let (stopped, alive) = { let mut s = st().lock().unwrap_or_else(|e| e.into_inner());
        (s.stopped, s.child.as_mut().is_some_and(|c| c.try_wait().ok().flatten().is_none())) };
    if stopped || alive { return; }
    static LAST_TRY: OnceLock<Mutex<Option<std::time::Instant>>> = OnceLock::new();
    let mut last = LAST_TRY.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(3)) { return; }
    *last = Some(std::time::Instant::now());
    drop(last);
    let _ = start();
}

#[cfg(test)]
mod tests {
    use super::*;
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
        for _ in 0..300 { if crate::ai_native::lock().messages.iter().any(|m| m.kind == "text" && !m.text.is_empty()) { got = true; break; } std::thread::sleep(std::time::Duration::from_millis(100)); }
        { let ms = crate::ai_native::lock().messages.clone(); println!("DBG msgs={} ", ms.len()); for m in ms.iter().take(25) { println!("DBG kind={} textlen={}", m.kind, m.text.len()); } let g = crate::ai_native::lock(); println!("DBG cursor={} sel={:?} running={}", g.cursor, g.selected, g.state.running); }
        assert!(got, "no text message in ai_native");
        stop();
    }
}
pub fn new_chat() { let mut s = st().lock().unwrap_or_else(|e| e.into_inner()); s.session_id = None; s.stopped = false; let mut g = crate::ai_native::lock(); g.messages.clear(); g.cursor = 0; g.selected = None; g.state.running = false; g.state.active = false; }
