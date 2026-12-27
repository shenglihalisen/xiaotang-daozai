//! 岛仔独立 DSH 内核的 Web UI 进程管理。
//!
//! 走自己的 `%APPDATA%\Daozai\dsh-home`（不是 ~/.dsh），`dsh --profile daozai` 的 web 模板。
//! `dsh --no-open --port 0` 打一行 `dsh web: http://127.0.0.1:<port>/?token=…`。
//! 这里只负责：spawn → 解析 URL → 存 Child（退出时 kill）——给 WebView2 用。

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

struct State {
    child: Option<Child>,
    url: Option<String>,
    error: Option<String>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

fn state() -> &'static Mutex<State> {
    STATE.get_or_init(|| Mutex::new(State { child: None, url: None, error: None }))
}

/// dsh CLI 的 JS 入口：`$DSH_INSTALL_DIR/lib/bin.js`。
fn dsh_bin() -> Option<PathBuf> {
    let dir = std::env::var_os("DSH_INSTALL_DIR")?;
    Some(PathBuf::from(dir).join("lib").join("bin.js"))
}

fn dsh_home() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default().join("Daozai").join("dsh-home")
}

fn node_exe() -> String {
    let p = PathBuf::from(r"C:\Program Files\nodejs\node.exe");
    if p.is_file() { p.to_string_lossy().into_owned() } else { "node".into() }
}

/// 从一行 stdout 解析 `dsh web: http://...`（返回带 token 的完整 URL）。
pub fn parse_web_url(line: &str) -> Option<String> {
    let rest = line.split("dsh web:").nth(1)?.trim();
    if rest.starts_with("http://127.0.0.1:") && rest.contains("/?token=") { Some(rest.to_string()) } else { None }
}

/// 确保独立 DSH web 内核在跑；返回带 token 的 URL（已启动就返回缓存）。
pub fn ensure_started() -> Result<String, String> {
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(url) = st.url.clone() {
        if st.child.as_mut().is_some_and(|c| c.try_wait().ok().flatten().is_none()) {
            return Ok(url);
        }
    }
    let bin = dsh_bin().ok_or_else(|| "DSH_INSTALL_DIR 未设置".to_string())?;
    if !bin.is_file() { return Err(format!("找不到 DSH CLI: {}", bin.display())); }
    let mut child = Command::new(node_exe())
        .arg(&bin).args(["--profile", "daozai", "--no-open", "--port", "0"])
        .env("DSH_HOME", dsh_home())
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().map_err(|e| format!("启动 dsh web 失败: {e}"))?;
    let stdout = child.stdout.take().ok_or_else(|| "dsh web 没有 stdout".to_string())?;
    // 等第一行 dsh web: URL（最多 20 秒）
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(url) = parse_web_url(&line) { let _ = tx.send(Some(url)); return; }
        }
        let _ = tx.send(None);
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    let url = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() { break None; }
        match rx.recv_timeout(left) { Ok(v) => break v, Err(_) => break None }
    };
    match url {
        Some(url) => { st.child = Some(child); st.url = Some(url.clone()); st.error = None; Ok(url) }
        None => { let _ = child.kill(); st.error = Some("dsh web 未在 20 秒内打印 URL".into()); Err(st.error.clone().unwrap()) }
    }
}

/// 停掉独立内核（岛仔退出时调用）。
pub fn stop() {
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(mut c) = st.child.take() { let _ = c.kill(); let _ = c.wait(); }
    st.url = None;
    if let Some(slot) = URL_SLOT.get() { if let Ok(mut u) = slot.lock() { *u = None; } }
}

#[cfg(test)]
mod tests {
    use super::parse_web_url;
    #[test]
    fn parses_dsh_web_url() {
        assert_eq!(parse_web_url("dsh web: http://127.0.0.1:60008/?token=abc").as_deref(), Some("http://127.0.0.1:60008/?token=abc"));
        assert!(parse_web_url("random").is_none());
    }
    #[test]
    fn rejects_other_hosts() {
        assert!(parse_web_url("dsh web: http://10.0.0.1:1/?token=x").is_none());
    }
}

static URL_SLOT: OnceLock<Mutex<Option<String>>> = OnceLock::new();
static START_ONCE: OnceLock<()> = OnceLock::new();

/// UI 线程调用：首次就调用起后台线程，不阻塞帧；之后 `ready_url` 拿结果。
pub fn request_start() {
    if START_ONCE.set(()).is_ok() {
        std::thread::spawn(|| {
            if let Ok(url) = ensure_started() {
                *URL_SLOT.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(|e| e.into_inner()) = Some(url);
            }
        });
    }
}

pub fn ready_url() -> Option<String> {
    URL_SLOT.get()?.lock().ok()?.clone()
}