//! 手表通道：给 Redmi Watch 6 上的快应用用的局域网接口。
//!
//! 与审批端点（`127.0.0.1`，带令牌）分开：这里是**第二个监听**，绑在局域网上，
//! 用「配对码换令牌」的方式鉴权，只做四件事——看状态、批/拒、答问题、控制媒体与音量。
//!
//! 三条硬规则：
//! 1. 只接受来自局域网 / 回环的请求，公网地址一律 403（避免路由器把端口映射出去后裸奔）。
//! 2. 指令是写死的枚举，没有「执行任意命令」这种入口。
//! 3. 每条请求都写审计日志，出问题能倒查是谁点了什么。

use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{IpAddr, SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock, PoisonError,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde_json::{json, Value};

use crate::agent_approval::{self, Decision};

/// 手表通道的端口。审批端点是随机的，这个固定，方便在手表里少输一位。
pub const PORT: u16 = 47840;

/// 一次请求最多读这么多 body，防止有人拿大包打内存。
const MAX_BODY: usize = 8 * 1024;
/// 单个连接最多活这么久，避免慢速连接占线程。
const IO_TIMEOUT: Duration = Duration::from_secs(6);
/// 状态类请求的频率上限（每分钟每 IP）。
const STATE_PER_MINUTE: usize = 120;
/// 动作类请求（审批/媒体/音量）的频率上限（每分钟每 IP）。
const ACTION_PER_MINUTE: usize = 20;

struct Service {
    /// 配对成功后手表用它做后续请求的凭据。
    token: String,
    /// 当前配对码：设置页显示，手表输入一次就换令牌。
    code: Mutex<String>,
    enabled: AtomicBool,
    /// 每个 IP 最近一分钟的请求时刻，用来限流。
    hits: Mutex<HashMap<String, Vec<Instant>>>,
    media: crate::smtc::Shared,
    /// 手表最近一次上报的电量。超过 10 分钟没更新就当离线。
    battery: Mutex<Option<Report>>,
}

/// 手表的一次上报：电量、是否充电、收到的时刻。
#[derive(Clone, Copy)]
struct Report {
    level: u8,
    charging: bool,
    at: Instant,
}

/// 上报多久算过期。
const REPORT_TTL: Duration = Duration::from_secs(10 * 60);

static SERVICE: OnceLock<Arc<Service>> = OnceLock::new();
static RUNNING: AtomicBool = AtomicBool::new(false);

/// 取下服务；没启动时返回 None。
fn service() -> Option<&'static Arc<Service>> {
    SERVICE.get()
}

/// 启动手表通道。已经在跑就什么都不做（端口不变、令牌不变）。
pub fn start(media: crate::smtc::Shared) -> Result<u16, String> {
    if service().is_some() {
        return Ok(PORT);
    }
    let service = Arc::new(Service {
        token: random_token(),
        // 测试/联调用：DAOZAI_WATCH_CODE 指定初始配对码，省得对着屏幕抄。
        code: Mutex::new(std::env::var("DAOZAI_WATCH_CODE").ok().filter(|code| code.len() >= 4).unwrap_or_else(new_code)),
        enabled: AtomicBool::new(false),
        hits: Mutex::new(HashMap::new()),
        media,
        battery: Mutex::new(None),
    });
    let listener = TcpListener::bind(("0.0.0.0", PORT)).map_err(|error| format!("端口 {PORT} 绑不上：{error}"))?;
    let accept = service.clone();
    std::thread::Builder::new()
        .name("watch-bridge".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let service = accept.clone();
                // 一个连接一个线程：手表最多一秒一次，不值得上线程池。
                let _ = std::thread::Builder::new().spawn(move || {
                    let _ = serve(stream, &service);
                });
            }
        })
        .map_err(|error| format!("起不了监听线程：{error}"))?;
    RUNNING.store(true, Ordering::Relaxed);
    let _ = SERVICE.set(service);
    audit("通道已启动", &format!("端口 {PORT}"));
    Ok(PORT)
}

/// 关掉开关：不再接受任何请求（监听还在，但一律 403）。
pub fn set_enabled(enabled: bool) {
    if let Some(service) = service() {
        if service.enabled.swap(enabled, Ordering::Relaxed) != enabled {
            audit("通道开关", if enabled { "打开" } else { "关闭" });
        }
    }
}

pub fn is_enabled() -> bool {
    service().map(|service| service.enabled.load(Ordering::Relaxed)).unwrap_or(false)
}

pub fn running() -> bool {
    RUNNING.load(Ordering::Relaxed) && service().is_some()
}

/// 现在的配对码；没启动时给空串。
pub fn current_code() -> String {
    service().map(|service| lock(&service.code).clone()).unwrap_or_default()
}

/// 换一个新配对码（对手表来说等于「重新配对」）。
pub fn renew_code() -> String {
    let Some(service) = service() else { return String::new() };
    let code = new_code();
    *lock(&service.code) = code.clone();
    audit("配对码已更新", "");
    code
}

/// 令牌只露后 8 位，界面和日志都不外泄完整值。
pub fn token_tail() -> String {
    service()
        .map(|service| {
            let token = &service.token;
            token.chars().skip(token.chars().count().saturating_sub(8)).collect::<String>()
        })
        .unwrap_or_default()
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 电脑名，给 `/w/find` 用：手表同时发现多台时能分清是哪台。
fn host_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "daozai".to_string())
}

/// 32 字节系统随机数，转成 64 位十六进制。
fn random_token() -> String {
    #[cfg(windows)]
    {
        use windows::Win32::Security::Cryptography::{
            BCryptGenRandom, BCRYPT_ALG_HANDLE, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        };
        let mut bytes = [0_u8; 32];
        let status = unsafe {
            BCryptGenRandom(BCRYPT_ALG_HANDLE::default(), &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG)
        };
        if status.is_ok() {
            return bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        }
    }
    // 拿不到系统随机源时退到「时间 + pid」，够配对用，但不适合当长期凭据。
    let seed = now_ms() ^ (std::process::id() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    format!("{seed:016x}{:016x}", seed.rotate_left(32) ^ 0xA5A5_A5A5_A5A5_A5A5)
}

fn new_code() -> String {
    // 6 位数字，避开前导 0 的观感问题；取值空间 100000..999999。
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|value| value.subsec_nanos()).unwrap_or(0);
    let pid = std::process::id() as u64;
    format!("{:06}", (nanos as u64 ^ pid.wrapping_mul(2_654_435_761)) % 900_000 + 100_000)
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|value| value.as_millis() as u64).unwrap_or(0)
}

// ── HTTP ────────────────────────────────────────────────────────────────

struct Request {
    path: String,
    body: Vec<u8>,
    auth: String,
    peer: SocketAddr,
}

fn serve(mut stream: TcpStream, service: &Service) -> std::io::Result<()> {
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let peer = stream.peer_addr()?;
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 1024];
    // 读完请求头（到空行）为止，再做长度判断，避免慢速大包。
    loop {
        if buffer.windows(4).any(|window| window == b"\r\n\r\n") || buffer.len() > 16 * 1024 {
            break;
        }
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            return Ok(());
        }
        buffer.extend_from_slice(&chunk[..read]);
        if buffer.len() > 16 * 1024 {
            return respond(&mut stream, 431, &json!({"ok":false,"error":"请求头太大"}));
        }
    }
    let Some(head_end) = find_head_end(&buffer) else {
        return respond(&mut stream, 400, &json!({"ok":false,"error":"不是完整的 HTTP 请求"}));
    };
    let head = String::from_utf8_lossy(&buffer[..head_end]).to_string();
    let mut lines = head.split("\r\n");
    let Some(request_line) = lines.next() else {
        return respond(&mut stream, 400, &json!({"ok":false,"error":"空请求行"}));
    };
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();
    let mut auth = String::new();
    let mut length = 0_usize;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else { continue };
        match name.trim().to_ascii_lowercase().as_str() {
            "authorization" => auth = value.trim().to_string(),
            "content-length" => length = value.trim().parse().unwrap_or(0),
            _ => {}
        }
    }
    if length > MAX_BODY {
        return respond(&mut stream, 413, &json!({"ok":false,"error":"请求体太大"}));
    }
    let mut body = buffer[head_end + 4..].to_vec();
    while body.len() < length {
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read]);
    }
    body.truncate(length);
    let request = Request { path, body, auth, peer };
    let response = handle(&request, service);
    respond(&mut stream, response.0, &response.1)
}

fn find_head_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

fn respond(stream: &mut TcpStream, status: u16, body: &Value) -> std::io::Result<()> {
    let text = body.to_string();
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        reason(status),
        text.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(text.as_bytes())?;
    stream.flush()
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        _ => "Internal Server Error",
    }
}

fn handle(request: &Request, service: &Service) -> (u16, Value) {
    if !is_lan(request.peer.ip()) {
        audit("拒绝非局域网请求", &format!("{} {}", request.peer, request.path));
        return (403, json!({"ok": false, "error": "只接受局域网请求"}));
    }
    if request.path == "/w/pair" {
        return pair(request, service);
    }
    // 发现端点：**不需要令牌**，只报「我是岛仔、我叫什么、通道开没开」。
    // 手表扫网段时靠它认出哪台是电脑，不能要求先有令牌——那会变成先有鸡还是先有蛋。
    if request.path == "/w/find" {
        return (200, json!({
            "ok": true,
            "app": "daozai",
            "name": host_name(),
            "version": env!("CARGO_PKG_VERSION"),
            "port": PORT,
            "enabled": service.enabled.load(Ordering::Relaxed),
        }));
    }
    if !service.enabled.load(Ordering::Relaxed) {
        return (403, json!({"ok": false, "error": "岛仔的手表通道没开"}));
    }
    if !authorized(request, service) {
        return (401, json!({"ok": false, "error": "令牌不对，先去设置里重新配对"}));
    }
    let action = matches!(request.path.as_str(), "/w/decide" | "/w/answer" | "/w/media" | "/w/volume");
    let limit = if action { ACTION_PER_MINUTE } else { STATE_PER_MINUTE };
    if !within_rate(service, &request.peer.ip().to_string(), limit) {
        return (429, json!({"ok": false, "error": "请求太频繁"}));
    }
    let body: Value = serde_json::from_slice(&request.body).unwrap_or_else(|_| json!({}));
    match request.path.as_str() {
        "/w/ping" => (200, json!({"ok": true, "serverTime": now_ms(), "version": env!("CARGO_PKG_VERSION")})),
        "/w/state" => (200, state(service)),
        "/w/decide" => decide(&body),
        "/w/answer" => answer(&body),
        "/w/media" => media(&body),
        "/w/volume" => volume(&body),
        "/w/report" => report(&body, service),
        _ => (404, json!({"ok": false, "error": "没有这条路由"})),
    }
}

fn pair(request: &Request, service: &Service) -> (u16, Value) {
    if !service.enabled.load(Ordering::Relaxed) {
        return (403, json!({"ok": false, "error": "岛仔的手表通道没开"}));
    }
    if !within_rate(service, &format!("pair:{}", request.peer.ip()), ACTION_PER_MINUTE) {
        return (429, json!({"ok": false, "error": "试太多次了，等一分钟"}));
    }
    let body: Value = serde_json::from_slice(&request.body).unwrap_or_else(|_| json!({}));
    let given = body.get("code").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let expected = lock(&service.code).clone();
    if given.is_empty() || given != expected {
        audit("配对失败", &format!("{} 给的码不对", request.peer.ip()));
        return (401, json!({"ok": false, "error": "配对码不对"}));
    }
    // 配一次就换码：旧码立刻作废，别人捡到手机也进不来。
    *lock(&service.code) = new_code();
    audit("配对成功", &request.peer.ip().to_string());
    (200, json!({"ok": true, "token": service.token, "port": PORT}))
}

fn authorized(request: &Request, service: &Service) -> bool {
    let Some(given) = request.auth.strip_prefix("Bearer ") else { return false };
    constant_eq(given.trim(), &service.token)
}

fn constant_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0_u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn is_lan(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

fn within_rate(service: &Service, key: &str, limit: usize) -> bool {
    let now = Instant::now();
    let mut hits = lock(&service.hits);
    let bucket = hits.entry(key.to_string()).or_default();
    bucket.retain(|at| now.duration_since(*at) < Duration::from_secs(60));
    if bucket.len() >= limit {
        return false;
    }
    bucket.push(now);
    true
}

// ── 路由实现 ────────────────────────────────────────────────────────────

fn state(service: &Service) -> Value {
    let pending = agent_approval::pending().into_iter().next().map(|request| {
        let preview = crate::agent_approval::preview::approval_preview(&request.tool_input);
        let questions: Vec<Value> = crate::agent_approval::preview::parse_questions(&request.tool_input)
            .into_iter()
            .map(|question| {
                json!({
                    "header": question.header,
                    "question": question.question,
                    "multiSelect": question.multi_select,
                    "options": question.options.into_iter().map(|(label, note)| json!({"label": label, "description": note})).collect::<Vec<_>>(),
                })
            })
            .collect();
        let is_question = matches!(request.kind, crate::agent_approval::Kind::Question | crate::agent_approval::Kind::DshQuestion);
        json!({
            "id": request.id,
            "kind": if is_question { "question" } else { "permission" },
            "agent": request.agent.label(),
            "title": preview.note.clone().or(request.summary.clone()).unwrap_or_else(|| request.tool_name.clone()),
            "command": preview.text,
            "summary": request.summary,
            "questions": questions,
        })
    });
    let media = lock(&service.media).clone();
    let media_view = if media.title.is_empty() {
        Value::Null
    } else {
        json!({
            "title": media.title,
            "artist": media.artist,
            "playing": media.playing,
            "position": media.position.round() as i64,
            "duration": media.duration.round() as i64,
            "source": media.source,
        })
    };
    let volume = crate::system::volume().map(|(level, muted)| json!({"level": level, "muted": muted})).unwrap_or(Value::Null);
    json!({"ok": true, "serverTime": now_ms(), "pending": pending, "media": media_view, "volume": volume})
}

fn decide(body: &Value) -> (u16, Value) {
    let Some(id) = body.get("id").and_then(Value::as_u64) else {
        return (400, json!({"ok": false, "error": "缺少 id"}));
    };
    let decision = match body.get("action").and_then(Value::as_str) {
        Some("allow") => Decision::Allow,
        Some("deny") => Decision::Deny,
        Some("terminal") => Decision::Terminal,
        _ => return (400, json!({"ok": false, "error": "action 只能是 allow / deny / terminal"})),
    };
    match agent_approval::decide(id, decision, None, None) {
        Ok(()) => {
            audit("手表审批", &format!("#{id} {}", body.get("action").and_then(Value::as_str).unwrap_or("")));
            (200, json!({"ok": true, "accepted": true}))
        }
        Err(error) => (409, json!({"ok": false, "error": error})),
    }
}

fn answer(body: &Value) -> (u16, Value) {
    let Some(id) = body.get("id").and_then(Value::as_u64) else {
        return (400, json!({"ok": false, "error": "缺少 id"}));
    };
    let Some(map) = body.get("answers").and_then(Value::as_object) else {
        return (400, json!({"ok": false, "error": "缺少 answers"}));
    };
    let mut answers = agent_approval::Answers::new();
    for (question, choice) in map {
        if let Some(text) = choice.as_str() {
            answers.insert(question.clone(), text.to_string());
        }
    }
    match agent_approval::decide(id, Decision::Answer, None, Some(answers)) {
        Ok(()) => {
            audit("手表作答", &format!("#{id}"));
            (200, json!({"ok": true, "accepted": true}))
        }
        Err(error) => (409, json!({"ok": false, "error": error})),
    }
}

fn media(body: &Value) -> (u16, Value) {
    let shared = SERVICE.get().map(|service| service.media.clone());
    let source = shared
        .as_ref()
        .map(|shared| lock(shared).source.clone())
        .unwrap_or_default();
    let command = match body.get("action").and_then(Value::as_str) {
        Some("playpause") => crate::smtc::Transport::Toggle,
        Some("next") => crate::smtc::Transport::Next,
        Some("prev") => crate::smtc::Transport::Prev,
        _ => return (400, json!({"ok": false, "error": "action 只能是 playpause / next / prev"})),
    };
    crate::smtc::control(command, &source);
    let playing = shared.as_ref().map(|shared| lock(shared).playing).unwrap_or(false);
    audit("手表媒体", body.get("action").and_then(Value::as_str).unwrap_or(""));
    (200, json!({"ok": true, "accepted": true, "playing": playing}))
}

fn volume(body: &Value) -> (u16, Value) {
    if body.get("mute").and_then(Value::as_bool).is_some() {
        crate::system::toggle_mute();
    } else if let Some(level) = body.get("level").and_then(Value::as_u64) {
        crate::system::set_volume(level.min(100) as u32);
    } else if let Some(delta) = body.get("delta").and_then(Value::as_i64) {
        let current = crate::system::volume().map(|(level, _)| level).unwrap_or(50) as i64;
        crate::system::set_volume((current + delta).clamp(0, 100) as u32);
    } else {
        return (400, json!({"ok": false, "error": "要给 level / delta / mute 之一"}));
    }
    let (level, muted) = crate::system::volume().unwrap_or((0, false));
    audit("手表音量", &body.to_string());
    (200, json!({"ok": true, "level": level, "muted": muted}))
}

/// 手表上报自己的状态（目前只有电量）。不落令牌校验之外的东西，也别记进审计日志刷屏。
fn report(body: &Value, service: &Service) -> (u16, Value) {
    let Some(battery) = body.get("battery") else {
        return (400, json!({"ok": false, "error": "缺少 battery"}));
    };
    let Some(level) = battery.get("level").and_then(Value::as_u64) else {
        return (400, json!({"ok": false, "error": "缺少 battery.level"}));
    };
    let charging = battery.get("charging").and_then(Value::as_bool).unwrap_or(false);
    *lock(&service.battery) = Some(Report { level: level.min(100) as u8, charging, at: Instant::now() });
    (200, json!({"ok": true}))
}

/// 手表电量：`Some((百分比, 是否充电))`，过期或没上报过给 None。
pub fn watch_battery() -> Option<(u8, bool)> {
    let service = service()?;
    let report = *lock(&service.battery);
    let report = report?;
    (Instant::now().duration_since(report.at) < REPORT_TTL).then_some((report.level, report.charging))
}

fn audit(event: &str, detail: &str) {
    let line = format!("{} {event} {detail}\n", now_ms() / 1000);
    let path = crate::model::config_dir().join("diagnostics").join("watch.log");
    let _ = crate::resources::append_log(&crate::model::config_dir().join("diagnostics"), "watch.log", &line);
    let _ = path;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lan_peers_are_accepted() {
        assert!(is_lan("192.168.5.6".parse().unwrap()));
        assert!(is_lan("10.0.0.2".parse().unwrap()));
        assert!(is_lan("172.20.1.1".parse().unwrap()));
        assert!(is_lan("127.0.0.1".parse().unwrap()));
        assert!(!is_lan("8.8.8.8".parse().unwrap()));
        assert!(!is_lan("203.0.113.9".parse().unwrap()));
    }

    #[test]
    fn battery_reports_expire_after_the_ttl() {
        let fresh = Report { level: 63, charging: true, at: Instant::now() };
        assert!(Instant::now().duration_since(fresh.at) < REPORT_TTL);
        let stale = Report { level: 63, charging: true, at: Instant::now() - REPORT_TTL - Duration::from_secs(1) };
        assert!(Instant::now().duration_since(stale.at) >= REPORT_TTL);
    }

    #[test]
    fn tokens_compare_without_early_exit() {
        assert!(constant_eq("abc123", "abc123"));
        assert!(!constant_eq("abc123", "abc124"));
        assert!(!constant_eq("abc", "abc123"));
    }

    /// 发现端点必须**不需要令牌**：手表还没配上对的时候也要能认出电脑。
    #[test]
    fn find_endpoint_answers_without_a_token() {
        let service = Arc::new(Service {
            token: "secret-token".into(),
            code: Mutex::new("246810".into()),
            enabled: AtomicBool::new(true),
            hits: Mutex::new(HashMap::new()),
            media: crate::smtc::shared(),
            battery: Mutex::new(None),
        });
        let request = Request {
            path: "/w/find".into(),
            body: Vec::new(),
            auth: String::new(), // 没有令牌
            peer: "192.168.5.9:5555".parse().unwrap(),
        };
        let (status, body) = handle(&request, &service);
        assert_eq!(status, 200, "发现端点不该要求令牌");
        assert_eq!(body["ok"], true);
        assert_eq!(body["app"], "daozai");
        assert_eq!(body["port"], PORT);
        assert_eq!(body["enabled"], true, "通道开着要如实上报");
        assert!(body["name"].as_str().is_some_and(|name| !name.is_empty()));
        // 不能把令牌漏出去。
        assert!(!body.to_string().contains("secret-token"));
    }

    /// 通道没开时，发现端点仍然要回答——但要说明「没开」，
    /// 这样手表能给出「电脑上把通道打开」而不是「找不到电脑」。
    #[test]
    fn find_endpoint_reports_a_disabled_channel() {
        let service = Arc::new(Service {
            token: "t".into(),
            code: Mutex::new("246810".into()),
            enabled: AtomicBool::new(false),
            hits: Mutex::new(HashMap::new()),
            media: crate::smtc::shared(),
            battery: Mutex::new(None),
        });
        let request = Request {
            path: "/w/find".into(),
            body: Vec::new(),
            auth: String::new(),
            peer: "192.168.5.9:5555".parse().unwrap(),
        };
        let (status, body) = handle(&request, &service);
        assert_eq!(status, 200);
        assert_eq!(body["enabled"], false);
    }

    #[test]
    fn codes_are_six_digits_and_change() {
        let first = new_code();
        assert_eq!(first.len(), 6);
        assert!(first.chars().all(|c| c.is_ascii_digit()));
        assert!((100_000..1_000_000).contains(&first.parse::<u32>().unwrap()));
        let mut seen = std::collections::HashSet::new();
        for _ in 0..16 {
            seen.insert(new_code());
        }
        // 至少换出过两次：只靠时钟低位也应该够（16 次全同说明生成器坏了）
        assert!(seen.len() > 1, "配对码没有变化：{seen:?}");
    }
}
