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

use ring::hmac;
use std::path::PathBuf;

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
/// 翻页键的上限：连翻 PDF 时一秒能按好几次，给得宽松一点（每分钟 240 = 4 次/秒）。
const KEY_PER_MINUTE: usize = 240;
/// 手表语音的请求体上限：64 KiB 原始音频的 base64 块（约 87 KB）+ JSON 外壳。
const VOICE_MAX_BODY: usize = 128 * 1024;
/// 语音原始字节上限：30 秒 16 kHz/16 bit/单声道 WAV = 960 000 B。
const VOICE_MAX_BYTES: usize = 960_000;
/// 单块解码后的上限。
const VOICE_CHUNK_LIMIT: usize = 64 * 1024;
/// 语音相关请求的频率上限（每分钟每 IP；30 秒录音要分 15 块上传）。
const VOICE_PER_MINUTE: usize = 30;
const VOICE_CONFIRM_TIMEOUT: Duration = Duration::from_secs(120);
const VOICE_QUEUE_TIMEOUT: Duration = Duration::from_secs(300);
const VOICE_SEND_TIMEOUT: Duration = Duration::from_secs(120);
const VOICE_SESSIONS_MAX: usize = 20;
const VOICE_TEXT_MAX: usize = 2000;

/// 语音任务的状态。
#[derive(Clone, Copy, PartialEq)]
enum VoicePhase { Queued, Working, Confirm, Sending, Sent, Error }

impl VoicePhase {
    fn key(self) -> &'static str {
        match self {
            Self::Queued => "queued", Self::Working => "working", Self::Confirm => "confirm",
            Self::Sending => "sending", Self::Sent => "sent", Self::Error => "error",
        }
    }
}

/// 一次语音输入：从手表分块上传、等 DSH 插件转写、可能等用户确认、再提交给 AI。
struct VoiceJob {
    id: String,
    phase: VoicePhase,
    total: usize,
    chunks: Vec<Option<Vec<u8>>>,
    received: usize,
    path: Option<PathBuf>,
    seconds: f32,
    target: Option<String>,
    text: String,
    error: String,
    started_ms: u64,
    phase_at: Instant,
    confirm_until: Option<Instant>,
    commit_issued: bool,
}

#[derive(Clone)]
struct VoiceSession { id: String, title: String, active: bool }

#[derive(Default)]
struct VoiceState {
    job: Option<VoiceJob>,
    sessions: Vec<VoiceSession>,
    target: Option<String>,
}
struct Service {
    /// 配对成功后手表用它做后续请求的凭据。
    token: String,
    /// 当前配对码：设置页显示，手表输入一次就换令牌。
    code: Mutex<String>,
    /// 配对窗口的截止时刻。默认关闭——码本身不再长期有效，
    /// 必须在电脑上点「允许配对」之后的一小段时间里才接受配对请求。
    /// 这样局域网里长期蹲守的嗅探者拿不到令牌分发的那一刻。
    pair_until: Mutex<Option<Instant>>,
    enabled: AtomicBool,
    /// 每个 IP 最近一分钟的请求时刻，用来限流。
    hits: Mutex<HashMap<String, Vec<Instant>>>,
    /// 已经用过的 HMAC nonce 与它的时间，用来防重放。超过 10 分钟的清掉。
    nonces: Mutex<HashMap<String, Instant>>,
    media: crate::smtc::Shared,
    /// 手表最近一次上报的电量。超过 10 分钟没更新就当离线。
    battery: Mutex<Option<Report>>,
    /// 最近一条验证码（由 App 每秒同步一次）。手表轮询时读它。
    code_item: Mutex<Option<Value>>,
    /// 手表请求「把这条验证码复制到电脑剪贴板」，等 App 下一帧取走。
    pending_copy: Mutex<Option<String>>,
    /// 今天要看的待办与日程快照（App 每 5 秒同步一次）。
    snapshot: Mutex<Value>,
    /// 手表语音任务与会话列表。
    voice: Mutex<VoiceState>,
    /// 「发送前确认」开关（设置页同步）。
    voice_confirm: AtomicBool,
}

/// 同时处理的连接上限。一个连接一个线程，不设上限的话局域网里随便
/// 开几千个连接就能把线程耗光（手表通道是常开的监听口）。
const MAX_CONNECTIONS: usize = 32;
/// 活跃连接计数。
static ACTIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// 读完整个请求头的总时限。单次 read 有 6 秒超时，但慢速灌一个字节
/// 也能一直占着线程，所以要有一个从连上算起的总预算。
const HEAD_DEADLINE: Duration = Duration::from_secs(5);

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
    // 启动时清空上次遗留的语音临时文件。
    if let Ok(entries) = std::fs::read_dir(voice_dir()) {
        for entry in entries.flatten() { let _ = std::fs::remove_file(entry.path()); }
    }
    let service = Arc::new(Service {
        token: load_or_create_token(),
        // 测试/联调用：DAOZAI_WATCH_CODE 指定初始配对码，省得对着屏幕抄。
        code: Mutex::new(std::env::var("DAOZAI_WATCH_CODE").ok().filter(|code| code.len() >= 4).unwrap_or_else(new_code)),
        // 开发用：显式给了配对码就顺便开 30 分钟窗口，省得每次点按钮。
        // 正常启动（没有这个环境变量）必须由用户在设置里点「允许配对」。
        pair_until: Mutex::new(std::env::var("DAOZAI_WATCH_CODE").ok().map(|_| Instant::now() + Duration::from_secs(1800))),
        enabled: AtomicBool::new(false),
        hits: Mutex::new(HashMap::new()),
        nonces: Mutex::new(HashMap::new()),
        media,
        battery: Mutex::new(None),
        code_item: Mutex::new(None),
        pending_copy: Mutex::new(None),
        snapshot: Mutex::new(json!({"todos": [], "events": []})),
        voice: Mutex::new(VoiceState::default()),
        voice_confirm: AtomicBool::new(false),
    });
    let listener = TcpListener::bind(("0.0.0.0", PORT)).map_err(|error| format!("端口 {PORT} 绑不上：{error}"))?;
    let accept = service.clone();
    std::thread::Builder::new()
        .name("watch-bridge".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let service = accept.clone();
                // 超出并发上限就直接丢掉这条连接，别让线程被撑爆。
                if ACTIVE.fetch_add(1, Ordering::Relaxed) >= MAX_CONNECTIONS {
                    ACTIVE.fetch_sub(1, Ordering::Relaxed);
                    drop(stream);
                    continue;
                }
                // 一个连接一个线程：手表最多一秒一次，不值得上线程池。
                let _ = std::thread::Builder::new().spawn(move || {
                    let _ = serve(stream, &service);
                    ACTIVE.fetch_sub(1, Ordering::Relaxed);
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

/// 打开配对窗口：接下来 `seconds` 秒内才接受 `/w/pair`。
/// 返回还有没有服务在跑。
pub fn open_pairing_window(seconds: u64) -> bool {
    let Some(service) = service() else { return false };
    *lock(&service.pair_until) = Some(Instant::now() + Duration::from_secs(seconds.clamp(10, 600)));
    audit("配对窗口打开", &format!("{seconds} 秒"));
    true
}

/// 配对窗口还剩多少秒；0 表示没开。
pub fn pairing_seconds_left() -> u64 {
    let Some(service) = service() else { return 0 };
    let until = lock(&service.pair_until);
    match *until {
        Some(at) => at.saturating_duration_since(Instant::now()).as_secs(),
        None => 0,
    }
}

/// App 发现新的验证码就同步过来；过期或者被隐藏就传 `None`。
/// 只保留最近两分钟的，手表那边看到的就是「现在还有效的码」。
pub fn set_code_item(value: Option<Value>) {
    if let Some(service) = service() {
        *lock(&service.code_item) = value;
    }
}

/// 手表请求把验证码复制到电脑剪贴板；App 每帧取一次。
pub fn take_pending_copy() -> Option<String> {
    let service = service()?;
    lock(&service.pending_copy).take()
}

/// App 每 5 秒同步一次「今天」：待办最多 6 条、日程最多 6 条。
pub fn set_snapshot(value: Value) {
    if let Some(service) = service() {
        *lock(&service.snapshot) = value;
    }
}

/// 手表勾选待办：`(index, done)`。App 每帧取一次，应用到真正的 TodoList。
///
/// 不在这里直接改 `todo.txt`：App 内存里有一份，两边同时写会互相覆盖。
static PENDING_TODO: Mutex<Option<(usize, bool)>> = Mutex::new(None);

pub fn take_pending_todo() -> Option<(usize, bool)> {
    lock(&PENDING_TODO).take()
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

/// 令牌持久化：存在 config_dir/watch-token.txt，重启后继续沿用。
///
/// 以前每次启动都换随机令牌，重启一次手表就会被 401，要重新配对。
fn load_or_create_token() -> String {
    let path = crate::model::config_dir().join("watch-token.txt");
    if let Ok(text) = std::fs::read_to_string(&path) {
        let token = text.trim();
        if token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return token.to_string();
        }
    }
    let token = random_token();
    let _ = std::fs::create_dir_all(crate::model::config_dir());
    let _ = std::fs::write(&path, &token);
    token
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
    method: String,
    path: String,
    body: Vec<u8>,
    /// 旧的 Bearer 令牌（兼容没升级的手表）。
    auth: String,
    /// Host 头。用来挡 DNS rebinding：只认 IP 字面量、daozai.local、localhost。
    host: String,
    /// Origin 头。手表不会带这个头，浏览器跨站请求会带，见到一律拒。
    origin: String,
    /// HMAC 签名三件套：时间戳、随机数、签名。
    sig: String,
    ts: String,
    nonce: String,
    peer: SocketAddr,
}

fn serve(mut stream: TcpStream, service: &Service) -> std::io::Result<()> {
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let peer = stream.peer_addr()?;
    let started = Instant::now();
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 1024];
    // 读完请求头（到空行）为止，再做长度判断，避免慢速大包。
    loop {
        if buffer.windows(4).any(|window| window == b"\r\n\r\n") || buffer.len() > 16 * 1024 {
            break;
        }
        // 总时限：每次 read 都有 6 秒超时，但慢速滴字节能一直占着线程。
        if started.elapsed() > HEAD_DEADLINE {
            return respond(&mut stream, 408, &json!({"ok":false,"error":"请求头超时"}));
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
    let mut host = String::new();
    let mut origin = String::new();
    let mut sig = String::new();
    let mut ts = String::new();
    let mut nonce = String::new();
    let mut length = 0_usize;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else { continue };
        match name.trim().to_ascii_lowercase().as_str() {
            "authorization" => auth = value.trim().to_string(),
            "host" => host = value.trim().to_string(),
            "origin" => origin = value.trim().to_string(),
            "x-daozai-sig" => sig = value.trim().to_string(),
            "x-daozai-ts" => ts = value.trim().to_string(),
            "x-daozai-nonce" => nonce = value.trim().to_string(),
            "content-length" => length = value.trim().parse().unwrap_or(0),
            _ => {}
        }
    }
    let body_limit = if path == "/w/voice" { VOICE_MAX_BODY } else { MAX_BODY };
    if length > body_limit {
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
    let request = Request { method, path, body, auth, host, origin, sig, ts, nonce, peer };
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
        408 => "Request Timeout",
        409 => "Conflict",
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
    // DNS rebinding 防护：恶意网页可以把域名解析到内网 IP，让浏览器把请求
    // 打进 127.0.0.1/192.168.x。浏览器一定会带 Origin（跨站时）或一个域名 Host，
    // 而手表只会带 IP 或 daozai.local，所以这两样一对就能挡住。
    if !host_is_local(&request.host) {
        audit("拒绝可疑 Host", &format!("{} host={}", request.peer, request.host));
        return (403, json!({"ok": false, "error": "Host 不合法"}));
    }
    if !request.origin.is_empty() {
        audit("拒绝带 Origin 的请求", &format!("{} origin={}", request.peer, request.origin));
        return (403, json!({"ok": false, "error": "不接受跨站请求"}));
    }
    if request.path == "/w/pair" {
        return pair(request, service);
    }
    // 发现端点：**不需要令牌**，只报「我是岛仔、我叫什么、通道开没开」。
    // 手表扫网段时靠它认出哪台是电脑，不能要求先有令牌——那会变成先有鸡还是先有蛋。
    // 它也不要令牌，所以单独限流，别让人拿它当 DoS 放大点。
    if request.path == "/w/find" {
        if !within_rate(service, &format!("find:{}", request.peer.ip()), STATE_PER_MINUTE) {
            return (429, json!({"ok": false, "error": "请求太频繁"}));
        }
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
    let limit = match request.path.as_str() {
        "/w/key" => KEY_PER_MINUTE,
        "/w/voice" | "/w/voice-commit" | "/w/voice-target" | "/w/input" => VOICE_PER_MINUTE,
        "/w/decide" | "/w/answer" | "/w/media" | "/w/volume" | "/w/copy" | "/w/todo" => ACTION_PER_MINUTE,
        _ => STATE_PER_MINUTE,
    };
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
        "/w/key" => key(&body),
        "/w/copy" => copy(&body, service),
        "/w/todo" => todo(&body, service),
        "/w/report" => report(&body, service),
        "/w/voice" => voice_upload(&body, service),
        "/w/voice-commit" => voice_commit(&body, service),
        "/w/voice-target" => voice_target(&body, service),
        "/w/input" => voice_input(&body, service),
        _ => (404, json!({"ok": false, "error": "没有这条路由"})),
    }
}

fn pair(request: &Request, service: &Service) -> (u16, Value) {
    if !service.enabled.load(Ordering::Relaxed) {
        return (403, json!({"ok": false, "error": "岛仔的手表通道没开"}));
    }
    // 配对窗口没开就一律拒绝：码不再是长期有效的凭据，必须由用户
    // 在电脑上点「允许配对」打开一个小窗口。
    {
        let until = lock(&service.pair_until);
        match *until {
            Some(at) if at > Instant::now() => {}
            _ => {
                audit("配对被拒", &format!("{} 不在配对窗口内", request.peer.ip()));
                return (403, json!({"ok": false, "error": "没在配对状态，先在电脑上点「允许配对」"}));
            }
        }
    }
    if !within_rate(service, &format!("pair:{}", request.peer.ip()), ACTION_PER_MINUTE) {
        return (429, json!({"ok": false, "error": "试太多次了，等一分钟"}));
    }
    let body: Value = serde_json::from_slice(&request.body).unwrap_or_else(|_| json!({}));
    let given = body.get("code").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let expected = lock(&service.code).clone();
    // 用常数时间比较，别让「前几位对不对」从耗时上漏出去。
    if given.is_empty() || !constant_eq(&given, &expected) {
        audit("配对失败", &format!("{} 给的码不对", request.peer.ip()));
        return (401, json!({"ok": false, "error": "配对码不对"}));
    }
    // 配一次就换码：旧码立刻作废，别人捡到手机也进不来。
    *lock(&service.code) = new_code();
    // 窗口用完即关，一次配对只开一次。
    *lock(&service.pair_until) = None;
    audit("配对成功", &request.peer.ip().to_string());
    (200, json!({"ok": true, "token": service.token, "port": PORT}))
}

/// Host 头必须是本机能出现的形态：IP 字面量、`daozai.local`、`localhost`。
///
/// 只放行这几种，是为了挡 DNS rebinding——攻击者把自己的域名解析到内网 IP，
/// 浏览器就会以「同源」身份请求本机端口，读走 `/w/find` 甚至暴力试配对码。
fn host_is_local(host: &str) -> bool {
    let host = host.trim();
    if host.is_empty() {
        // HTTP/1.1 必须带 Host；手表带的是 IP。没有就按可疑处理。
        return false;
    }
    // [::1]:47840 这种 IPv6 写法：取出方括号里的部分。
    let bare = if let Some(rest) = host.strip_prefix('[') {
        match rest.split_once(']') {
            Some((addr, _)) => addr,
            None => return false,
        }
    } else {
        match host.rsplit_once(':') {
            Some((addr, port)) => {
                // 端口只做基本合法性检查，不要求等于 PORT：某些 HTTP 栈
                // （比如手表上的 fetch）可能省略端口或带代理端口，卡死这条
                // 会让整个通道直接不可用。挡 DNS rebinding 靠的是「主机名必须
                // 是 IP 字面量」——攻击者的域名这一关就过不去。
                if port.parse::<u16>().is_err() {
                    return false;
                }
                addr
            }
            None => host,
        }
    };
    if bare.eq_ignore_ascii_case("localhost") || bare.eq_ignore_ascii_case("daozai.local") {
        return true;
    }
    bare.parse::<IpAddr>().is_ok()
}

/// HMAC-SHA256 的十六进制表示。
fn hmac_hex(key: &[u8], data: &[u8]) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, key);
    hmac::sign(&key, data).as_ref().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// HMAC-SHA256 的 base64 表示。Vela 的 `hmacDigest` 到底回十六进制还是 base64
/// 没有写死，两种都认一下，省得因为编码差异整条链路不能用。
fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { TABLE[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[n as usize & 63] as char } else { '=' });
    }
    out
}

/// 校验一次 HMAC 签名。成功时顺手把 nonce 记下来防重放。
fn verify_signature(request: &Request, service: &Service) -> bool {
    if request.sig.is_empty() || request.ts.is_empty() || request.nonce.is_empty() {
        return false;
    }
    // 时间窗 ±5 分钟：足够容忍两边时钟的小偏差，又不给重放留太长窗口。
    let Ok(ts) = request.ts.parse::<i64>() else { return false };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    if (now - ts).abs() > 300 {
        return false;
    }
    // nonce 不能重复。同一个 nonce 再来一次就是重放。
    {
        let mut nonces = lock(&service.nonces);
        nonces.retain(|_, at| at.elapsed() < Duration::from_secs(600));
        if nonces.contains_key(&request.nonce) {
            return false;
        }
    }
    let body = String::from_utf8_lossy(&request.body);
    let data = format!("{}\n{}\n{}\n{}\n{}", request.method, request.path, request.ts, request.nonce, body);
    let key = hmac::Key::new(hmac::HMAC_SHA256, service.token.as_bytes());
    let mac = hmac::sign(&key, data.as_bytes());
    let ok = request.sig.eq_ignore_ascii_case(&hmac_hex(service.token.as_bytes(), data.as_bytes()))
        || request.sig == base64(mac.as_ref());
    if ok {
        lock(&service.nonces).insert(request.nonce.clone(), Instant::now());
    }
    ok
}

fn authorized(request: &Request, service: &Service) -> bool {
    // 新客户端走 HMAC：密钥（令牌）不出现在报文里，抓包也只能抓到一次性的签名。
    if !request.sig.is_empty() {
        return verify_signature(request, service);
    }
    // 旧客户端的 Bearer：保留兼容，但它是明文令牌，升级后就不再发了。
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
            "tool": request.tool_name.clone(),
            "cwd": request.cwd.clone().unwrap_or_default(),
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
    let snapshot = lock(&service.snapshot).clone();
    let (voice, sessions, target) = {
        let mut state = lock(&service.voice);
        voice_expire(&mut state);
        let job = state.job.as_ref().map(|job| json!({
            "id": job.id, "phase": job.phase.key(), "text": job.text, "error": job.error,
            "at": job.started_ms / 1000,
        }));
        let sessions: Vec<Value> = state.sessions.iter().map(|session| json!({
            "id": session.id, "title": session.title, "active": session.active,
        })).collect();
        (job, sessions, state.target.clone())
    };
    json!({
        "ok": true,
        "serverTime": now_ms(),
        "pending": pending,
        "media": media_view,
        "volume": volume,
        // 手表翻页前先显示「按键会发到哪」，避免切走窗口后误按。
        "foreground": foreground_title(),
        // 最近两分钟内的验证码；没有就是 null。
        "code": lock(&service.code_item).clone(),
        // 今天：待办（最多 6 条）+ 日程（最多 6 条）。
        "todos": snapshot.get("todos").cloned().unwrap_or_else(|| json!([])),
        "events": snapshot.get("events").cloned().unwrap_or_else(|| json!([])),
        // 手表语音：当前任务 / 可选会话 / 上次选择 / 是否要确认。
        "voice": voice,
        "voice_sessions": sessions,
        "voice_target": target,
        "voice_confirm_required": service.voice_confirm.load(Ordering::Relaxed),
    })
}

/// 前台窗口标题。非 Windows 上恒为空（手表通道本身也只在 Windows 上有意义）。
fn foreground_title() -> String {
    #[cfg(windows)]
    {
        crate::keys::foreground_title()
    }
    #[cfg(not(windows))]
    {
        String::new()
    }
}

/// 手表当翻页器：只接受白名单里的导航键。
fn key(body: &Value) -> (u16, Value) {
    let Some(name) = body.get("key").and_then(Value::as_str) else {
        return (400, json!({"ok": false, "error": "缺少 key"}));
    };
    #[cfg(windows)]
    {
        let Some(vk) = crate::keys::vk_for(name) else {
            audit("手表翻页被拒", name);
            return (400, json!({"ok": false, "error": "这个键不在白名单里"}));
        };
        if !crate::keys::tap(vk) {
            return (500, json!({"ok": false, "error": "按键注入失败"}));
        }
        audit("手表翻页", name);
        (200, json!({"ok": true, "key": name}))
    }
    #[cfg(not(windows))]
    {
        let _ = name;
        (501, json!({"ok": false, "error": "这个平台不支持按键注入"}))
    }
}

/// 手表勾选待办：只接受快照里真实存在的 id。
///
/// 不直接改 `todo.txt`——App 内存里有一份，两边同时写会互相覆盖。
/// 这里只排队，App 下一帧按 id 去 toggle 并落盘。
fn todo(body: &Value, service: &Service) -> (u16, Value) {
    let Some(index) = body.get("id").and_then(Value::as_u64).map(|value| value as usize) else {
        return (400, json!({"ok": false, "error": "缺少 id"}));
    };
    let done = body.get("done").and_then(Value::as_bool).unwrap_or(true);
    let snapshot = lock(&service.snapshot).clone();
    let valid = snapshot
        .get("todos")
        .and_then(Value::as_array)
        .is_some_and(|items| items.iter().any(|item| item.get("id").and_then(Value::as_u64) == Some(index as u64)));
    if !valid {
        return (404, json!({"ok": false, "error": "这条待办已经不在列表里"}));
    }
    *lock(&PENDING_TODO) = Some((index, done));
    audit("手表勾选待办", &format!("#{index} done={done}"));
    (200, json!({"ok": true, "accepted": true}))
}

/// 手表点验证码卡片：把这条码复制到电脑剪贴板。
///
/// 只接受 `id`，不接受任意文本——否则这个接口就成了「往剪贴板写任意内容」。
fn copy(body: &Value, service: &Service) -> (u16, Value) {
    let Some(id) = body.get("id").and_then(Value::as_str) else {
        return (400, json!({"ok": false, "error": "缺少 id"}));
    };
    let current = lock(&service.code_item).clone();
    let Some(item) = current else {
        return (404, json!({"ok": false, "error": "现在没有验证码"}));
    };
    if item.get("id").and_then(Value::as_str) != Some(id) {
        return (404, json!({"ok": false, "error": "验证码已经变了"}));
    }
    let Some(value) = item.get("value").and_then(Value::as_str) else {
        return (404, json!({"ok": false, "error": "这条没有验证码"}));
    };
    *lock(&service.pending_copy) = Some(value.to_string());
    audit("手表复制验证码", id);
    (200, json!({"ok": true}))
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

// ── 手表语音：分块上传、状态机、给 DSH 插件取的队列 ──────────────────────

fn voice_dir() -> PathBuf {
    crate::model::config_dir().join("voice").join("pending")
}

fn voice_valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64
        && id.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

fn voice_normalize_error(error: &str) -> &'static str {
    match error {
        "voice_unsupported" => "voice_unsupported",
        "voice_not_ready" => "voice_not_ready",
        "voice_empty" => "voice_empty",
        "voice_no_session" => "voice_no_session",
        "voice_send_failed" => "voice_send_failed",
        "voice_timeout" => "voice_timeout",
        _ => "voice_failed",
    }
}

fn voice_end(job: &mut VoiceJob, phase: VoicePhase, error: &str) {
    if let Some(path) = job.path.take() {
        let _ = std::fs::remove_file(path);
    }
    job.phase = phase;
    job.error = error.to_string();
    job.phase_at = Instant::now();
    job.confirm_until = None;
    job.commit_issued = false;
}

fn voice_expire(state: &mut VoiceState) {
    let Some(job) = state.job.as_mut() else { return };
    let (expired, error) = match job.phase {
        VoicePhase::Queued => (job.phase_at.elapsed() > VOICE_QUEUE_TIMEOUT, "voice_timeout"),
        VoicePhase::Working => (job.phase_at.elapsed() > VOICE_SEND_TIMEOUT, "voice_timeout"),
        VoicePhase::Confirm => (job.confirm_until.is_some_and(|until| Instant::now() > until), "voice_confirm_timeout"),
        VoicePhase::Sending => (job.phase_at.elapsed() > VOICE_SEND_TIMEOUT, "voice_timeout"),
        _ => (false, ""),
    };
    if expired {
        voice_end(job, VoicePhase::Error, error);
    }
}

/// 设置页的「发送前确认」开关（App 每帧同步一次，只有一个原子写）。
pub(crate) fn set_voice_confirm_required(value: bool) {
    if let Some(service) = service() {
        service.voice_confirm.store(value, Ordering::Relaxed);
    }
}

/// 校验 16 kHz / 16 bit / 单声道 / 规范 WAV 头，返回时长（秒）。DSH 侧还会再校验一次。
/// 把 RIFF/WAVE 拆出 fmt 与 data，检查 16 kHz / 单声道 / PCM16，再拼成规范的 44 字节头。
/// SAPI 等来源的 fmt 块可能是 18 字节或带额外块，这里只认字段、不要求字节布局完全一样。
fn normalize_wav(bytes: &[u8]) -> Result<(Vec<u8>, f32), &'static str> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" { return Err("bad_audio"); }
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    let mut pcm: Option<&[u8]> = None;
    let mut at = 12usize;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32::from_le_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]]) as usize;
        let body = at + 8;
        if size > bytes.len() - body { break; }
        if id == b"fmt " && size >= 16 {
            fmt = Some((
                u16::from_le_bytes([bytes[body], bytes[body + 1]]),
                u16::from_le_bytes([bytes[body + 2], bytes[body + 3]]),
                u32::from_le_bytes([bytes[body + 4], bytes[body + 5], bytes[body + 6], bytes[body + 7]]),
                u16::from_le_bytes([bytes[body + 14], bytes[body + 15]]),
            ));
        } else if id == b"data" {
            pcm = Some(&bytes[body..body + size]);
            break;
        }
        at = body + size + (size & 1);
    }
    let Some((format, channels, rate, bits)) = fmt else { return Err("bad_audio"); };
    let Some(pcm) = pcm else { return Err("bad_audio"); };
    if format != 1 || channels != 1 || rate != 16000 || bits != 16 || pcm.len() % 2 != 0 { return Err("bad_audio"); }
    if pcm.len() + 44 > VOICE_MAX_BYTES { return Err("too_large"); }
    let seconds = pcm.len() as f32 / 32000.0;
    if !(0.05..=30.0).contains(&seconds) { return Err("bad_audio"); }
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36u32 + pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&16000u32.to_le_bytes());
    out.extend_from_slice(&32000u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(pcm);
    Ok((out, seconds))
}
fn voice_upload(body: &Value, service: &Service) -> (u16, Value) {
    use base64::Engine as _;
    let Some(id) = body.get("id").and_then(Value::as_str).filter(|id| voice_valid_id(id)) else {
        return (400, json!({"ok": false, "error": "bad_request"}));
    };
    let seq = body.get("seq").and_then(Value::as_u64).unwrap_or(0) as usize;
    let total = body.get("total").and_then(Value::as_u64).unwrap_or(1) as usize;
    if total == 0 || total > 32 || seq >= total {
        return (400, json!({"ok": false, "error": "bad_audio"}));
    }
    let data = body.get("data").and_then(Value::as_str).unwrap_or("");
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) else {
        return (400, json!({"ok": false, "error": "bad_audio"}));
    };
    if bytes.is_empty() { return (400, json!({"ok": false, "error": "bad_audio"})); }
    if bytes.len() > VOICE_CHUNK_LIMIT { return (400, json!({"ok": false, "error": "too_large"})); }
    let requested_target = body.get("target").and_then(Value::as_str)
        .filter(|value| !value.is_empty()).map(str::to_owned);
    let mut state = lock(&service.voice);
    voice_expire(&mut state);
    let replace = match state.job.as_ref() {
        Some(job) if job.id == id => {
            if matches!(job.phase, VoicePhase::Sent | VoicePhase::Error) {
                1
            } else if job.total != total {
                return (400, json!({"ok": false, "error": "bad_audio"}));
            } else {
                0
            }
        }
        Some(job) if matches!(job.phase, VoicePhase::Sent | VoicePhase::Error) => 1,
        Some(_) => return (409, json!({"ok": false, "error": "busy"})),
        None => 1,
    };
    if replace == 1 {
        let target = requested_target.or_else(|| state.target.clone());
        state.job = Some(VoiceJob {
            id: id.to_string(), phase: VoicePhase::Queued, total, chunks: vec![None; total],
            received: 0, path: None, seconds: 0.0, target, text: String::new(), error: String::new(),
            started_ms: now_ms(), phase_at: Instant::now(), confirm_until: None, commit_issued: false,
        });
    }
    let job = state.job.as_mut().expect("voice job");
    if job.chunks[seq].is_none() {
        let added = bytes.len();
        job.chunks[seq] = Some(bytes);
        job.received += added;
        if job.received > VOICE_MAX_BYTES + 4096 {
            voice_end(job, VoicePhase::Error, "too_large");
            return (400, json!({"ok": false, "error": "too_large"}));
        }
    }
    let complete = job.path.is_none() && job.chunks.iter().all(Option::is_some);
    if complete {
        let mut all = Vec::with_capacity(job.received);
        for chunk in job.chunks.iter().flatten() { all.extend_from_slice(chunk); }
        match normalize_wav(&all) {
            Ok((canonical, seconds)) => {
                let dir = voice_dir();
                let path = dir.join(format!("{id}.wav"));
                let written = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, &canonical));
                if written.is_ok() { job.path = Some(path); job.seconds = seconds; }
                else { voice_end(job, VoicePhase::Error, "voice_failed"); }
            }
            Err(code) => voice_end(job, VoicePhase::Error, code),
        }
    }
    if job.phase == VoicePhase::Error {
        let error = job.error.clone();
        audit("语音上传被拒", &format!("id={id} error={error}"));
        return (400, json!({"ok": false, "id": id, "error": error}));
    }
    (200, json!({"ok": true, "id": id, "phase": job.phase.key()}))
}

fn voice_commit(body: &Value, service: &Service) -> (u16, Value) {
    let Some(id) = body.get("id").and_then(Value::as_str).filter(|id| voice_valid_id(id)) else {
        return (400, json!({"ok": false, "error": "bad_request"}));
    };
    let send = body.get("send").and_then(Value::as_bool).unwrap_or(false);
    let mut state = lock(&service.voice);
    voice_expire(&mut state);
    let Some(job) = state.job.as_mut() else { return (409, json!({"ok": false, "error": "stale"})); };
    if job.id != id || job.phase != VoicePhase::Confirm {
        return (409, json!({"ok": false, "error": "stale"}));
    }
    if send {
        job.phase = VoicePhase::Sending;
        job.phase_at = Instant::now();
        job.confirm_until = None;
        job.commit_issued = false;
    } else {
        voice_end(job, VoicePhase::Error, "voice_cancelled");
    }
    (200, json!({"ok": true}))
}

fn voice_target(body: &Value, service: &Service) -> (u16, Value) {
    let mut state = lock(&service.voice);
    let target = match body.get("id") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) if id.is_empty() => None,
        Some(Value::String(id)) => {
            if state.sessions.iter().any(|session| &session.id == id) { Some(id.clone()) }
            else { return (400, json!({"ok": false, "error": "bad_target"})); }
        }
        _ => return (400, json!({"ok": false, "error": "bad_target"})),
    };
    state.target = target.clone();
    (200, json!({"ok": true, "target": target}))
}

/// 手表自绘键盘直接送来的文字（不经转写）：和语音识别结果走同一条提交/确认/送达链路。
fn voice_input(body: &Value, service: &Service) -> (u16, Value) {
    let text = body.get("text").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if text.is_empty() || text.chars().count() > VOICE_TEXT_MAX {
        return (400, json!({"ok": false, "error": "bad_request"}));
    }
    let mut state = lock(&service.voice);
    voice_expire(&mut state);
    if let Some(job) = state.job.as_ref() {
        if matches!(job.phase, VoicePhase::Queued | VoicePhase::Working | VoicePhase::Confirm | VoicePhase::Sending) {
            return (409, json!({"ok": false, "error": "busy"}));
        }
    }
    let requested_target = body.get("target").and_then(Value::as_str)
        .filter(|value| !value.is_empty()).map(str::to_owned);
    let target = requested_target.or_else(|| state.target.clone());
    let id = format!("k{}-{}", now_ms(), std::process::id());
    let confirm = service.voice_confirm.load(Ordering::Relaxed);
    state.job = Some(VoiceJob {
        id: id.clone(),
        phase: if confirm { VoicePhase::Confirm } else { VoicePhase::Sending },
        total: 0, chunks: Vec::new(), received: 0, path: None, seconds: 0.0, target, text,
        error: String::new(), started_ms: now_ms(), phase_at: Instant::now(),
        confirm_until: if confirm { Some(Instant::now() + VOICE_CONFIRM_TIMEOUT) } else { None },
        commit_issued: false,
    });
    let phase = state.job.as_ref().map(|job| job.phase.key()).unwrap_or("");
    (200, json!({"ok": true, "id": id, "phase": phase}))
}

/// DSH 插件上报 root 会话列表（最多 20 条，标题截 40 字）。
pub(crate) fn voice_sessions_from_plugin(sessions: Vec<(String, String, bool)>) {
    if let Some(service) = service() { voice_sessions_for(service, sessions); }
}

fn voice_sessions_for(service: &Service, sessions: Vec<(String, String, bool)>) {
    let list: Vec<VoiceSession> = sessions.into_iter().take(VOICE_SESSIONS_MAX).filter_map(|(id, title, active)| {
        let id = id.trim().to_string();
        if id.is_empty() || id.len() > 128 || id.chars().any(char::is_control) { return None; }
        let title: String = title.trim().chars().filter(|ch| !ch.is_control()).take(40).collect();
        let title = if title.is_empty() { id.chars().take(12).collect() } else { title };
        Some(VoiceSession { id, title, active })
    }).collect();
    let mut state = lock(&service.voice);
    if state.target.as_ref().is_some_and(|target| !list.iter().any(|session| &session.id == target)) {
        state.target = None;
    }
    state.sessions = list;
}

/// 插件取一个待转写的任务（queued → working）。
pub(crate) fn voice_poll() -> Value {
    match service() { Some(service) => voice_poll_for(service), None => json!({"ok": true, "voice": null}) }
}

fn voice_poll_for(service: &Service) -> Value {
    let mut state = lock(&service.voice);
    voice_expire(&mut state);
    let Some(job) = state.job.as_mut() else { return json!({"ok": true, "voice": null}); };
    if job.phase != VoicePhase::Queued { return json!({"ok": true, "voice": null}); }
    let Some(path) = job.path.clone() else { return json!({"ok": true, "voice": null}); };
    job.phase = VoicePhase::Working;
    job.phase_at = Instant::now();
    json!({"ok": true, "voice": {
        "id": job.id, "path": path.to_string_lossy(), "seconds": job.seconds,
        "language": "zh", "target": job.target,
    }})
}

/// 插件写回转写结果。
pub(crate) fn voice_result(id: &str, text: Option<String>, error: Option<String>) -> Value {
    match service() { Some(service) => voice_result_for(service, id, text, error), None => json!({"ok": false, "error": "watch_disabled"}) }
}

fn voice_result_for(service: &Service, id: &str, text: Option<String>, error: Option<String>) -> Value {
    let mut state = lock(&service.voice);
    voice_expire(&mut state);
    let Some(job) = state.job.as_mut() else { return json!({"ok": false, "error": "stale"}); };
    if job.id != id || job.phase != VoicePhase::Working {
        return json!({"ok": false, "error": "stale"});
    }
    if let Some(error) = error.as_deref().filter(|error| !error.is_empty()) {
        voice_end(job, VoicePhase::Error, voice_normalize_error(error));
        return json!({"ok": true});
    }
    let text: String = text.unwrap_or_default().chars()
        .filter(|ch| !ch.is_control() || *ch == '\n' || *ch == '\t')
        .take(VOICE_TEXT_MAX).collect();
    if text.trim().is_empty() {
        voice_end(job, VoicePhase::Error, "voice_empty");
        return json!({"ok": true});
    }
    job.text = text.trim().to_string();
    if service.voice_confirm.load(Ordering::Relaxed) {
        job.phase = VoicePhase::Confirm;
        job.confirm_until = Some(Instant::now() + VOICE_CONFIRM_TIMEOUT);
    } else {
        job.phase = VoicePhase::Sending;
    }
    job.phase_at = Instant::now();
    job.commit_issued = false;
    json!({"ok": true})
}

/// 插件取要提交给 AI 的文本（sending → commit_issued 一次）。
pub(crate) fn voice_poll_commit() -> Value {
    match service() { Some(service) => voice_poll_commit_for(service), None => json!({"ok": true, "commit": null}) }
}

fn voice_poll_commit_for(service: &Service) -> Value {
    let mut state = lock(&service.voice);
    voice_expire(&mut state);
    let Some(job) = state.job.as_mut() else { return json!({"ok": true, "commit": null}); };
    if job.phase != VoicePhase::Sending || job.commit_issued {
        return json!({"ok": true, "commit": null});
    }
    job.commit_issued = true;
    job.phase_at = Instant::now();
    json!({"ok": true, "commit": {"id": job.id, "text": job.text, "target": job.target}})
}

/// 插件回报提交结果。
pub(crate) fn voice_ack(id: &str, sent: bool, error: Option<String>) -> Value {
    match service() { Some(service) => voice_ack_for(service, id, sent, error), None => json!({"ok": false, "error": "watch_disabled"}) }
}

fn voice_ack_for(service: &Service, id: &str, sent: bool, error: Option<String>) -> Value {
    let mut state = lock(&service.voice);
    let Some(job) = state.job.as_mut() else { return json!({"ok": false, "error": "stale"}); };
    if job.id != id || job.phase != VoicePhase::Sending {
        return json!({"ok": false, "error": "stale"});
    }
    if sent {
        if let Some(path) = job.path.take() { let _ = std::fs::remove_file(path); }
        job.error.clear();
        job.phase = VoicePhase::Sent;
        job.phase_at = Instant::now();
    } else {
        let code = error.as_deref().filter(|value| !value.is_empty()).unwrap_or("voice_send_failed");
        voice_end(job, VoicePhase::Error, voice_normalize_error(code));
    }
    json!({"ok": true})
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

    /// 造一个最小的测试服务。
    fn test_service(token: &str, enabled: bool) -> Arc<Service> {
        Arc::new(Service {
            token: token.into(),
            code: Mutex::new("246810".into()),
            pair_until: Mutex::new(None),
            enabled: AtomicBool::new(enabled),
            hits: Mutex::new(HashMap::new()),
            nonces: Mutex::new(HashMap::new()),
            media: crate::smtc::shared(),
            battery: Mutex::new(None),
            code_item: Mutex::new(None),
            pending_copy: Mutex::new(None),
            snapshot: Mutex::new(json!({"todos": [], "events": []})),
            voice: Mutex::new(VoiceState::default()),
            voice_confirm: AtomicBool::new(false),
        })
    }

    /// 造一个「手表会发出来的那种」请求：Host 是内网 IP:端口，没有 Origin。
    fn watch_request(path: &str) -> Request {
        Request {
            method: "POST".into(),
            path: path.into(),
            body: Vec::new(),
            auth: String::new(),
            host: format!("192.168.5.9:{PORT}"),
            origin: String::new(),
            sig: String::new(),
            ts: String::new(),
            nonce: String::new(),
            peer: "192.168.5.9:5555".parse().unwrap(),
        }
    }

    /// 发现端点必须**不需要令牌**：手表还没配上对的时候也要能认出电脑。
    #[test]
    fn find_endpoint_answers_without_a_token() {
        let service = test_service("secret-token", true);
        let request = watch_request("/w/find");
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
        let service = test_service("t", false);
        let request = watch_request("/w/find");
        let (status, body) = handle(&request, &service);
        assert_eq!(status, 200);
        assert_eq!(body["enabled"], false);
    }

    /// DNS rebinding：浏览器会把恶意域名塞进 Host，必须挡掉。
    #[test]
    fn requests_with_a_foreign_host_are_rejected() {
        assert!(!host_is_local("evil.example:47840"));
        assert!(!host_is_local("evil.example"));
        assert!(!host_is_local("192.168.5.9:not-a-port"));
        assert!(!host_is_local(""));
        assert!(host_is_local("192.168.5.9:47840"));
        assert!(host_is_local("192.168.5.9"), "省略端口也要能用");
        assert!(host_is_local("daozai.local:47840"));
        assert!(host_is_local("localhost:47840"));
        assert!(host_is_local("[::1]:47840"));

        let service = test_service("tok", true);
        let mut request = watch_request("/w/find");
        request.host = "evil.example:47840".into();
        assert_eq!(handle(&request, &service).0, 403, "外来 Host 必须 403");
    }

    /// 配对窗口：没开就拒，开了才收，成功配对后自动关。
    #[test]
    fn pairing_requires_an_open_window() {
        let service = test_service("tok", true);
        let mut request = watch_request("/w/pair");
        request.body = br#"{"code":"246810"}"#.to_vec();

        // 默认没有任何窗口。
        assert_eq!(handle(&request, &service).0, 403, "没开窗口不能配对");

        // 打开窗口后可以配上。
        *lock(&service.pair_until) = Some(Instant::now() + Duration::from_secs(60));
        assert_eq!(handle(&request, &service).0, 200, "窗口内应能配对");
        // 成功后窗口关闭、码换掉。
        assert!(lock(&service.pair_until).is_none(), "配对成功应关闭窗口");
        assert_ne!(lock(&service.code).clone(), "246810", "配对成功应换码");
    }

    /// 浏览器跨站请求一定带 Origin；手表从不带。见到就拒。
    #[test]
    fn requests_with_an_origin_are_rejected() {
        let service = test_service("tok", true);
        let mut request = watch_request("/w/find");
        request.origin = "https://evil.example".into();
        assert_eq!(handle(&request, &service).0, 403);
    }

    /// HMAC 签名：正确签名放行，改一个字节就不行，重复 nonce 也不行。
    #[test]
    fn hmac_signature_is_required_and_not_replayable() {
        let service = test_service("shared-secret", true);
        let body = br#"{"id":"abc"}"#.to_vec();
        let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let sign = |path: &str, body: &[u8], ts: i64, nonce: &str| {
            let data = format!("POST\n{path}\n{ts}\n{nonce}\n{}", String::from_utf8_lossy(body));
            hmac_hex(b"shared-secret", data.as_bytes())
        };

        let mut request = watch_request("/w/state");
        request.body = body.clone();
        request.ts = ts.to_string();
        request.nonce = "n-1".into();
        request.sig = sign("/w/state", &body, ts, "n-1");
        assert!(authorized(&request, &service), "正确签名应通过");

        // 同一个 nonce 再来一次 = 重放，必须拒。
        assert!(!authorized(&request, &service), "重复 nonce 应被拒");

        // 换个 nonce 再签，通过。
        request.nonce = "n-2".into();
        request.sig = sign("/w/state", &body, ts, "n-2");
        assert!(authorized(&request, &service));

        // 篡改路径后签名对不上。
        request.nonce = "n-3".into();
        request.sig = sign("/w/state", &body, ts, "n-3");
        request.path = "/w/decide".into();
        assert!(!authorized(&request, &service), "路径被改后签名应失效");
    }

    /// 时间戳太旧也要拒——不然抓到一条旧请求能一直用。
    #[test]
    fn stale_signatures_are_rejected() {
        let service = test_service("k", true);
        let body = b"{}".to_vec();
        let old = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64 - 3600;
        let data = format!("POST\n/w/state\n{old}\nn-old\n{{}}");
        let mut request = watch_request("/w/state");
        request.body = body;
        request.ts = old.to_string();
        request.nonce = "n-old".into();
        request.sig = hmac_hex(b"k", data.as_bytes());
        assert!(!authorized(&request, &service), "过期签名应被拒");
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

    /// 翻页只认白名单；白名单外的名字一律 400。
    #[test]
    fn key_endpoint_only_accepts_the_whitelist() {
        let mut body = json!({"key": "enter"});
        assert_eq!(key(&body).0, 400, "enter 不在白名单");
        body = json!({"key": "ctrl"});
        assert_eq!(key(&body).0, 400, "ctrl 不在白名单");
        body = json!({});
        assert_eq!(key(&body).0, 400, "缺 key 应该 400");
    }

    /// 验证码复制：只认当前那条的 id，别的 id 一律 404。
    #[test]
    fn copy_only_accepts_the_current_code_id() {
        let service = test_service("t", true);
        *lock(&service.code_item) = Some(json!({"id": "a@b:7", "value": "482913"}));

        assert_eq!(copy(&json!({"id": "a@b:8"}), &service).0, 404, "旧 id 应拒");
        assert_eq!(copy(&json!({}), &service).0, 400, "缺 id 应 400");

        assert_eq!(copy(&json!({"id": "a@b:7"}), &service).0, 200);
        assert_eq!(take_pending_copy_from(&service).as_deref(), Some("482913"), "应把码排进剪贴板队列");
        // 取过一次就空了。
        assert_eq!(take_pending_copy_from(&service), None);
    }

    /// 测试里没有全局 SERVICE，用服务实例直接取。
    fn take_pending_copy_from(service: &Service) -> Option<String> {
        lock(&service.pending_copy).take()
    }

    /// 没有验证码时 state 里应该是 null，不是报错。
    #[test]
    fn state_reports_no_code_as_null() {
        let service = test_service("t", true);
        let value = state(&service);
        assert!(value["code"].is_null(), "没有码时应该是 null");
        assert!(value["foreground"].is_string(), "前台标题字段应存在");
        assert!(value["todos"].is_array(), "待办字段应是数组");
        assert!(value["events"].is_array(), "日程字段应是数组");
    }

    /// 待办勾选只接受快照里真实存在的 id。
    #[test]
    fn todo_endpoint_only_accepts_ids_from_the_snapshot() {
        let service = test_service("t", true);
        *lock(&service.snapshot) = json!({"todos": [{"id": 3, "text": "写周报"}], "events": []});

        assert_eq!(todo(&json!({"id": 5}), &service).0, 404, "不在快照里的 id 应拒");
        assert_eq!(todo(&json!({}), &service).0, 400, "缺 id 应 400");
        assert_eq!(todo(&json!({"id": 3, "done": true}), &service).0, 200);
        assert_eq!(take_pending_todo(), Some((3, true)), "应把勾选排进队列");
        assert_eq!(take_pending_todo(), None, "取过一次就空了");
    }

    fn wav_bytes(samples: usize) -> Vec<u8> {
        let data = vec![0u8; samples * 2];
        let mut out = Vec::with_capacity(44 + data.len());
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36u32 + data.len() as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&16000u32.to_le_bytes());
        out.extend_from_slice(&32000u32.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend(data);
        out
    }

    fn voice_body(id: &str, seq: usize, total: usize, bytes: &[u8]) -> Value {
        use base64::Engine as _;
        json!({"id": id, "seq": seq, "total": total, "data": base64::engine::general_purpose::STANDARD.encode(bytes)})
    }

    fn with_voice_dir<T>(f: impl FnOnce() -> T) -> T {
        let _g = crate::ui_tests::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("daozai-voice-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let previous = std::env::var_os("DAOZAI_DATA_DIR");
        std::env::set_var("DAOZAI_DATA_DIR", &dir);
        let result = f();
        match previous {
            Some(path) => std::env::set_var("DAOZAI_DATA_DIR", path),
            None => std::env::remove_var("DAOZAI_DATA_DIR"),
        }
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    #[test]
    fn voice_flows_through_queue_confirm_and_send() {
        with_voice_dir(|| {
            let service = test_service("secret-token", true);
            let wav = wav_bytes(16000);
            let half = wav.len() / 2;
            assert_eq!(voice_upload(&voice_body("v-one", 0, 2, &wav[..half]), &service).0, 200);
            assert_eq!(voice_upload(&voice_body("v-one", 1, 2, &wav[half..]), &service).0, 200);
            assert_eq!(state(&service)["voice"]["phase"], "queued");
            let polled = voice_poll_for(&service);
            assert_eq!(polled["voice"]["id"], "v-one");
            assert_eq!(voice_poll_for(&service)["voice"], Value::Null, "同一个任务只能取一次");
            assert_eq!(voice_result_for(&service, "v-one", Some("你好 世界".into()), None)["ok"], true);
            assert_eq!(state(&service)["voice"]["phase"], "sending", "确认开关关：直接进入待发送");
            let commit = voice_poll_commit_for(&service);
            assert_eq!(commit["commit"]["text"], "你好 世界");
            assert_eq!(voice_poll_commit_for(&service)["commit"], Value::Null, "提交只能取一次");
            assert_eq!(voice_ack_for(&service, "v-one", true, None)["ok"], true);
            assert_eq!(state(&service)["voice"]["phase"], "sent");
        });
    }

    #[test]
    fn voice_confirm_toggle_waits_for_commit() {
        with_voice_dir(|| {
            let service = test_service("secret-token", true);
            service.voice_confirm.store(true, Ordering::Relaxed);
            let wav = wav_bytes(16000);
            assert_eq!(voice_upload(&voice_body("v-two", 0, 1, &wav), &service).0, 200);
            let polled = voice_poll_for(&service);
            assert_eq!(polled["voice"]["id"], "v-two");
            assert_eq!(voice_result_for(&service, "v-two", Some("确认一下".into()), None)["ok"], true);
            assert_eq!(state(&service)["voice"]["phase"], "confirm");
            assert_eq!(voice_poll_commit_for(&service)["commit"], Value::Null, "确认前不能提交");
            assert_eq!(voice_commit(&json!({"id": "v-two", "send": true}), &service).0, 200);
            assert_eq!(voice_poll_commit_for(&service)["commit"]["text"], "确认一下");
            assert_eq!(voice_ack_for(&service, "v-two", false, Some("voice_no_session".into()))["ok"], true);
            assert_eq!(state(&service)["voice"]["error"], "voice_no_session");
        });
    }

    #[test]
    fn voice_rejects_bad_and_oversized_audio() {
        with_voice_dir(|| {
            let service = test_service("secret-token", true);
            // 不是 WAV：拼完就报 bad_audio
            let bad = vec![1u8; 3200];
            let (status, body) = voice_upload(&voice_body("v-bad", 0, 1, &bad), &service);
            assert_eq!(status, 400);
            assert_eq!(body["error"], "bad_audio");
            // 单块超过 64 KiB 直接拒
            let big = vec![0u8; VOICE_CHUNK_LIMIT + 1];
            assert_eq!(voice_upload(&voice_body("v-big", 0, 1, &big), &service).0, 400);
            // 合法 WAV 的第二个任务会把上一个 error 的任务换掉
            let wav = wav_bytes(16000);
            assert_eq!(voice_upload(&voice_body("v-ok", 0, 1, &wav), &service).0, 200);
            assert_eq!(state(&service)["voice"]["phase"], "queued");
        });
    }

    #[test]
    fn voice_sessions_and_target_validation() {
        with_voice_dir(|| {
            let service = test_service("secret-token", true);
            voice_sessions_for(&service, vec![("ses_a".into(), "会话 A".into(), true), ("ses_b".into(), "会话 B".into(), false)]);
            let st = state(&service);
            assert_eq!(st["voice_sessions"][0]["title"], "会话 A");
            assert_eq!(voice_target(&json!({"id": "ses_b"}), &service).0, 200);
            assert_eq!(state(&service)["voice_target"], "ses_b");
            assert_eq!(voice_target(&json!({"id": "ses_x"}), &service).0, 400);
        });
    }


    #[test]
    fn voice_text_input_goes_straight_to_send() {
        with_voice_dir(|| {
            let service = test_service("secret-token", true);
            let (status, body) = voice_input(&json!({"text": "明天下午3点提醒我开会"}), &service);
            assert_eq!(status, 200);
            assert_eq!(body["phase"], "sending");
            let commit = voice_poll_commit_for(&service);
            assert_eq!(commit["commit"]["text"], "明天下午3点提醒我开会");
            let id = body["id"].as_str().unwrap().to_string();
            assert_eq!(voice_ack_for(&service, &id, true, None)["ok"], true);
            assert_eq!(state(&service)["voice"]["phase"], "sent");
            // 空文本被拒
            let (bad, _) = voice_input(&json!({"text": "   "}), &service);
            assert_eq!(bad, 400);
        });
    }

}
