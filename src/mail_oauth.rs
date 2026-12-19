//! Outlook / Microsoft 365 的 OAuth：**公共客户端 + PKCE + 环回回调**。
//!
//! 关键约束（决定了下面所有实现）：
//! - 桌面程序**不能**有 client_secret，所以用 PKCE（S256）代替，靠 `code_verifier` 防授权码被截。
//! - 回调走 `http://127.0.0.1:<端口>`，微软对环回地址忽略端口。
//! - 令牌进 Windows 凭据管理器；`refresh_token` 每次刷新都会轮换，必须原子写回。
//! - 任何一步失败都要能区分「网络问题」「用户拒绝」「管理员没同意」「需要重新授权」。
//!
//! 这个模块只做协议，不碰 UI、不碰 IMAP。上层拿 `Tokens.access` 去做 XOAUTH2。

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 微软允许的授权端点（`common` 同时覆盖个人账号与组织账号）。
const AUTH_HOST: &str = "https://login.microsoftonline.com/common/oauth2/v2.0/authorize";
const TOKEN_HOST: &str = "https://login.microsoftonline.com/common/oauth2/v2.0/token";

/// 内置的公共客户端 ID。
///
/// 桌面程序要收 Outlook 邮件就必须走 OAuth，而 OAuth 需要一个已注册的
/// `client_id`。微软从 2023 年起不再允许个人 Microsoft 账号直接注册应用，
/// 普通用户（没有 Azure 租户）拿不到自己的 ID。
///
/// 这里用 Thunderbird 公开注册的公共客户端 ID（Apache-2.0 源码里的公开常量，
/// 公共客户端没有 client_secret，靠 PKCE 防冒用）。设置里填了自己的 ID 时优先用
/// 用户自己的，留空就用这个 —— 这样开箱即可登录，不必先去 Azure 注册应用。
pub const DEFAULT_CLIENT_ID: &str = "9e5f94bc-e8a4-4e73-b8be-63364c29d753";

/// 等用户完成浏览器授权的最长秒数。
///
/// 微软登录页经常要选账号、输密码、过双重验证，180 秒对第一次登录偏紧
/// （踩过一次：超时后 PKCE verifier 随进程丢掉，只能整条重来）。
pub const AUTHORIZE_WAIT_SECS: u64 = 300;

/// 读信 + 发信需要的 scope；`offline_access` 才会给 refresh_token。
pub const SCOPES: &str = "offline_access https://outlook.office.com/IMAP.AccessAsUser.All https://outlook.office.com/SMTP.Send";

/// 一个 PKCE 对：verifier 自己留着，challenge 发给微软。
#[derive(Debug, Clone, PartialEq)]
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

impl Pkce {
    /// 随机生成：32 字节 → 43 字符 base64url（无填充），正好符合 RFC 7636 的长度要求。
    pub fn generate() -> Self {
        let bytes = random_bytes(32);
        Self::from_verifier(&b64url(&bytes))
    }

    /// 由给定的 verifier 算出 challenge。测试用，也方便以后对接别的随机源。
    pub fn from_verifier(verifier: &str) -> Self {
        Self { verifier: verifier.to_string(), challenge: b64url(&sha256(verifier.as_bytes())) }
    }
}

/// 令牌集合。`expires_at` 是 Unix 秒，刷新前要留提前量。
#[derive(Debug, Clone, PartialEq)]
pub struct Tokens {
    pub access: String,
    pub refresh: String,
    pub expires_at: i64,
}

impl Tokens {
    /// 还剩多少秒有效（可能为负）。
    pub fn remaining(&self) -> i64 {
        self.expires_at - now()
    }

    /// 是否该刷新了：剩不到 5 分钟。
    pub fn needs_refresh(&self) -> bool {
        self.remaining() < 300
    }
}

/// 拼授权 URL。`state` 由调用方生成并在回调里比对。
pub fn authorize_url(client_id: &str, redirect_uri: &str, state: &str, pkce: &Pkce) -> String {
    format!(
        "{AUTH_HOST}?client_id={}&response_type=code&redirect_uri={}&response_mode=query\
         &scope={}&state={}&code_challenge={}&code_challenge_method=S256&prompt=select_account",
        url_encode(client_id),
        url_encode(redirect_uri),
        url_encode(SCOPES),
        url_encode(state),
        url_encode(&pkce.challenge),
    )
}

/// 从回调的查询串里取授权码，并核对 state。
pub fn parse_callback(query: &str, expect_state: &str) -> Result<String, String> {
    let mut code = None;
    let mut state = None;
    let mut error = None;
    let mut description = None;
    for pair in query.trim_start_matches('?').split('&') {
        let Some((key, value)) = pair.split_once('=') else { continue };
        let value = url_decode(value);
        match key {
            "code" => code = Some(value),
            "state" => state = Some(value),
            "error" => error = Some(value),
            "error_description" => description = Some(value),
            _ => {}
        }
    }
    if let Some(error) = error {
        return Err(match (error.as_str(), description) {
            ("access_denied", _) => "你在微软页面上点了拒绝".to_string(),
            ("consent_required", _) => "需要管理员同意这个应用".to_string(),
            (_, Some(description)) => format!("授权失败：{description}"),
            (code, None) => format!("授权失败：{code}"),
        });
    }
    let Some(state) = state else { return Err("回调里没有 state，可能是伪造的回调".into()) };
    if state != expect_state {
        return Err("state 对不上，回调可能被掉包".into());
    }
    code.ok_or_else(|| "回调里没有授权码".to_string())
}

/// 用授权码换令牌。
pub fn exchange(
    client_id: &str,
    redirect_uri: &str,
    code: &str,
    pkce: &Pkce,
    proxy: Option<&str>,
) -> Result<Tokens, String> {
    let body = format!(
        "client_id={}&grant_type=authorization_code&code={}&redirect_uri={}&code_verifier={}&scope={}",
        url_encode(client_id),
        url_encode(code),
        url_encode(redirect_uri),
        url_encode(&pkce.verifier),
        url_encode(SCOPES),
    );
    post_token(body, proxy, None)
}

/// 用 refresh_token 续期。微软会同时下发新的 refresh_token，调用方必须把两个都存回去。
pub fn refresh(client_id: &str, refresh_token: &str, proxy: Option<&str>) -> Result<Tokens, String> {
    let body = format!(
        "client_id={}&grant_type=refresh_token&refresh_token={}&scope={}",
        url_encode(client_id),
        url_encode(refresh_token),
        url_encode(SCOPES),
    );
    post_token(body, proxy, Some(refresh_token))
}

fn post_token(body: String, proxy: Option<&str>, previous_refresh: Option<&str>) -> Result<Tokens, String> {
    let mut builder = ureq::AgentBuilder::new().timeout(Duration::from_secs(20));
    if let Some(proxy) = proxy.and_then(|value| ureq::Proxy::new(value).ok()) {
        builder = builder.proxy(proxy);
    }
    let agent = builder.build();
    let response = agent
        .post(TOKEN_HOST)
        .set("Content-Type", "application/x-www-form-urlencoded")
        .set("Accept", "application/json")
        .send_string(&body);
    let response = match response {
        Ok(response) => response,
        // 400 也带 JSON 错误体，要读出来才能区分「授权码过期」和「管理员拒绝」。
        Err(ureq::Error::Status(_, response)) => response,
        Err(error) => return Err(format!("连不上微软登录服务：{error}")),
    };
    let text = response.into_string().map_err(|error| format!("读响应失败：{error}"))?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|_| "微软返回的不是 JSON".to_string())?;
    if let Some(error) = json.get("error").and_then(|v| v.as_str()) {
        let description = json.get("error_description").and_then(|v| v.as_str()).unwrap_or("");
        return Err(match error {
            "invalid_grant" => "授权已失效（改过密码或被管理员撤销），请重新登录".to_string(),
            "invalid_client" => "客户端 ID 不对，检查应用注册".to_string(),
            _ => format!("换令牌失败：{error} {description}"),
        });
    }
    let access = json.get("access_token").and_then(|v| v.as_str()).ok_or("响应里没有 access_token")?;
    // 微软有时续期不回新 refresh_token：不能把旧的丢了，否则下一次续期必挂。
    let refresh = json.get("refresh_token").and_then(|v| v.as_str()).filter(|value| !value.is_empty()).or(previous_refresh).unwrap_or_default();
    let expires_in = json.get("expires_in").and_then(|v| v.as_u64()).unwrap_or(3600);
    Ok(Tokens {
        access: access.to_string(),
        refresh: refresh.to_string(),
        expires_at: now() + expires_in as i64,
    })
}

// ── 编码与哈希 ─────────────────────────────────────────────────────────

/// 小函数自己实现，避免为一两个用途多拉依赖。
fn b64url(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn url_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len() * 3);
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*byte as char),
            b' ' => out.push_str("%20"),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn url_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
                if let Ok(byte) = u8::from_str_radix(hex, 16) {
                    out.push(byte);
                    index += 3;
                    continue;
                }
                out.push(b'%');
            }
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            other => {
                out.push(other);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 系统随机源；拿不到就退回「时间 + pid」，够 PKCE 用。
fn random_bytes(count: usize) -> Vec<u8> {
    #[cfg(windows)]
    {
        use windows::Win32::Security::Cryptography::{
            BCryptGenRandom, BCRYPT_ALG_HANDLE, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        };
        let mut bytes = vec![0_u8; count];
        let status = unsafe {
            BCryptGenRandom(BCRYPT_ALG_HANDLE::default(), &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG)
        };
        if status.is_ok() {
            return bytes;
        }
    }
    let seed = now() as u64 ^ (std::process::id() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    (0..count).map(|index| (seed.rotate_left((index as u32) % 63) >> 24) as u8).collect()
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|value| value.as_secs() as i64).unwrap_or(0)
}

/// SHA-256：只为了 PKCE 的 S256，四十行够用，犯不上加依赖。
fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut message = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in message.chunks(64) {
        let mut w = [0_u32; 64];
        for (index, word) in chunk.chunks(4).enumerate() {
            w[index] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for index in 16..64 {
            let s0 = w[index - 15].rotate_right(7) ^ w[index - 15].rotate_right(18) ^ (w[index - 15] >> 3);
            let s1 = w[index - 2].rotate_right(17) ^ w[index - 2].rotate_right(19) ^ (w[index - 2] >> 10);
            w[index] = w[index - 16].wrapping_add(s0).wrapping_add(w[index - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for index in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[index]).wrapping_add(w[index]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v[7] = v[6];
            v[6] = v[5];
            v[5] = v[4];
            v[4] = v[3].wrapping_add(t1);
            v[3] = v[2];
            v[2] = v[1];
            v[1] = v[0];
            v[0] = t1.wrapping_add(t2);
        }
        for index in 0..8 {
            h[index] = h[index].wrapping_add(v[index]);
        }
    }
    let mut out = [0_u8; 32];
    for (index, word) in h.iter().enumerate() {
        out[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 7636 附录 B 的示例：验证 S256 实现正确。
    #[test]
    fn pkce_matches_the_rfc_vector() {
        let pkce = Pkce::from_verifier("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
        assert_eq!(pkce.challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn sha256_matches_known_digests() {
        assert_eq!(
            sha256(b"abc").iter().map(|byte| format!("{byte:02x}")).collect::<String>(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256(b"").iter().map(|byte| format!("{byte:02x}")).collect::<String>(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn generated_verifiers_are_long_enough_and_unique() {
        let first = Pkce::generate();
        let second = Pkce::generate();
        assert!((43..=128).contains(&first.verifier.len()));
        assert_ne!(first.verifier, second.verifier);
        assert_eq!(first.challenge.len(), 43);
    }

    #[test]
    fn authorize_url_carries_everything_microsoft_needs() {
        let pkce = Pkce::from_verifier("verifier-abc");
        let url = authorize_url("client-123", "http://localhost:52123/callback", "state-xyz", &pkce);
        assert!(url.starts_with(AUTH_HOST));
        assert!(url.contains("client_id=client-123"));
        assert!(url.contains("response_type=code"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("state=state-xyz"));
        assert!(url.contains("redirect_uri=http%3A%2F%2Flocalhost%3A52123%2Fcallback"));
        assert!(url.contains("offline_access"));
        assert!(url.contains("IMAP.AccessAsUser.All"));
        assert!(url.contains("SMTP.Send"));
        let challenge_at = url.find("code_challenge=").expect("有 challenge");
        assert!(challenge_at < url.find("code_challenge_method").expect("有方法"));
    }

    #[test]
    fn callback_requires_matching_state() {
        assert_eq!(parse_callback("code=abc&state=s1", "s1").unwrap(), "abc");
        assert!(parse_callback("code=abc&state=s1", "s2").unwrap_err().contains("state"));
        assert!(parse_callback("code=abc", "s1").unwrap_err().contains("state"));
        assert!(parse_callback("state=s1", "s1").unwrap_err().contains("授权码"));
    }

    #[test]
    fn callback_errors_are_explained_in_chinese() {
        assert!(parse_callback("error=access_denied", "s").unwrap_err().contains("拒绝"));
        assert!(parse_callback("error=consent_required", "s").unwrap_err().contains("管理员"));
        let err = parse_callback("error=invalid_request&error_description=bad%20scope", "s").unwrap_err();
        assert!(err.contains("bad scope"), "{err}");
    }

    #[test]
    fn urls_escape_reserved_characters() {
        assert_eq!(url_encode("a b+c/d"), "a%20b%2Bc%2Fd");
        assert_eq!(url_decode("a%20b%2Bc%2Fd"), "a b+c/d");
        assert_eq!(url_decode("a+b"), "a b");
    }

    #[test]
    fn tokens_ask_for_refresh_five_minutes_early() {
        let fresh = Tokens { access: "a".into(), refresh: "r".into(), expires_at: now() + 3600 };
        assert!(!fresh.needs_refresh());
        let nearly = Tokens { access: "a".into(), refresh: "r".into(), expires_at: now() + 200 };
        assert!(nearly.needs_refresh());
    }
}

// ───────────────────────── 环回回调 ─────────────────────────

/// 默认回调端口。微软对 `localhost` / `127.0.0.1` 这类环回地址**忽略端口**，
/// 所以注册时填 `http://127.0.0.1` 即可，端口变了也不用改注册。
pub const CALLBACK_PORT: u16 = 45871;

/// 回调地址，与 `authorize_url` 的 redirect_uri 必须一字不差。
///
/// 用 `127.0.0.1` 而不是 `localhost`：内置客户端（Thunderbird）注册的就是
/// `http://127.0.0.1`，两者在微软那边不等价。监听本来也只绑 127.0.0.1。
pub fn redirect_uri() -> String {
    format!("http://127.0.0.1:{CALLBACK_PORT}")
}

/// 在环回地址上等一次授权回调，返回 `code`。
///
/// 只绑 `127.0.0.1`：别让局域网里别人替你把授权码送进来。
/// 浏览器的 favicon、预连接之类的无关请求会被忽略，继续等。
pub fn wait_for_code(port: u16, expect_state: &str, timeout: std::time::Duration) -> Result<String, String> {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|error| format!("回调端口 {port} 被占用：{error}"))?;
    listener.set_nonblocking(true).map_err(|error| format!("设置非阻塞失败：{error}"))?;
    let deadline = std::time::Instant::now() + timeout;

    loop {
        if std::time::Instant::now() > deadline {
            return Err("等了太久还没完成授权，重新点一次登录".into());
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(3)));
                let mut buffer = [0_u8; 4096];
                let read = stream.read(&mut buffer).unwrap_or(0);
                let request = String::from_utf8_lossy(&buffer[..read]);
                let Some(first) = request.lines().next() else { continue };
                let target = first.split_whitespace().nth(1).unwrap_or("/");
                let Some(query) = target.split_once('?').map(|(_, query)| query) else {
                    let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
                    continue;
                };
                let result = parse_callback(query, expect_state);
                let message = match &result {
                    Ok(_) => "授权完成，可以关掉这个页面了。",
                    Err(error) => error.as_str(),
                };
                let body = format!(
                    "<!doctype html><meta charset=\"utf-8\"><title>岛仔</title>\
                     <body style=\"font:15px/1.7 system-ui;padding:48px;background:#17181d;color:#eceef1\">\
                     <h2 style=\"margin:0 0 8px\">岛仔</h2><p>{message}</p></body>"
                );
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                return result;
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
            Err(error) => return Err(format!("回调监听失败：{error}")),
        }
    }
}

// ───────────────────────── 令牌存储 ─────────────────────────

/// 令牌在凭据管理器里的服务名；用户名是邮箱地址，一个账号一条。
pub const KEYRING_SERVICE: &str = "Daozai.Outlook";

/// Windows 凭据管理器单条密码上限约 1280 字符（UTF-16 后 2560 字节）。
///
/// 微软的 access token 本身就有 1400+ 字符，加上 refresh token 后整条 JSON
/// 必然超限，直接 `set_password` 会报
/// "Attribute 'password encoded as UTF-16' is longer than platform limit of 2560 chars"。
/// 所以按固定宽度切成若干片，每片单独一条凭据（用户名后缀 `#0`、`#1`…），
/// 第一条额外记下片数，读的时候拼回去。
const CHUNK_CHARS: usize = 1000;

fn chunk_username(email: &str, index: usize) -> String {
    format!("{email}#{index}")
}

pub fn save_tokens(email: &str, tokens: &Tokens) -> Result<(), String> {
    let payload = serde_json::json!({
        "access": tokens.access,
        "refresh": tokens.refresh,
        "expires_at": tokens.expires_at,
    })
    .to_string();
    let chars: Vec<char> = payload.chars().collect();
    let total = chars.len().div_ceil(CHUNK_CHARS).max(1);
    // 先清掉旧的分片，避免这次比上次短时留下尾巴。
    clear_tokens(email);
    for index in 0..total {
        let start = index * CHUNK_CHARS;
        let end = (start + CHUNK_CHARS).min(chars.len());
        let body: String = chars[start..end].iter().collect();
        let text = if index == 0 {
            // 第一片带头部：片数 + 真正的 JSON。
            format!("{total}\n{body}")
        } else {
            body
        };
        let entry = keyring::Entry::new(KEYRING_SERVICE, &chunk_username(email, index))
            .map_err(|error| format!("凭据管理器不可用：{error}"))?;
        entry
            .set_password(&text)
            .map_err(|error| format!("保存令牌失败（第 {} 片）：{error}", index + 1))?;
    }
    Ok(())
}

pub fn load_tokens(email: &str) -> Option<Tokens> {
    let first = keyring::Entry::new(KEYRING_SERVICE, &chunk_username(email, 0))
        .ok()?
        .get_password()
        .ok()?;
    let (header, head_body) = first.split_once('\n')?;
    let total: usize = header.trim().parse().ok()?;
    let mut payload = String::from(head_body);
    for index in 1..total {
        let part = keyring::Entry::new(KEYRING_SERVICE, &chunk_username(email, index))
            .ok()?
            .get_password()
            .ok()?;
        payload.push_str(&part);
    }
    let value: serde_json::Value = serde_json::from_str(&payload).ok()?;
    Some(Tokens {
        access: value.get("access")?.as_str()?.to_string(),
        refresh: value.get("refresh")?.as_str()?.to_string(),
        expires_at: value.get("expires_at")?.as_i64()?,
    })
}

pub fn clear_tokens(email: &str) {
    // 不知道上次存了几片，从 0 往后清到第一个不存在的为止（多清几个保险）。
    for index in 0..16 {
        match keyring::Entry::new(KEYRING_SERVICE, &chunk_username(email, index)) {
            Ok(entry) => {
                let existed = entry.delete_credential().is_ok();
                if !existed && index > 0 {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    // 兼容旧版单条存储。
    if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, email) {
        let _ = entry.delete_credential();
    }
}

/// 用默认浏览器打开一个地址。Windows 走 ShellExecuteW，不经过 cmd，
/// 免得 URL 里的 `&` 被 shell 当成命令分隔符。
pub fn open_browser(url: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let verb = HSTRING::from("open");
        let target = HSTRING::from(url);
        let result = unsafe { ShellExecuteW(None, &verb, &target, None, None, SW_SHOWNORMAL) };
        if result.0 as isize <= 32 {
            return Err(format!("打不开浏览器（ShellExecute 返回 {}）", result.0 as isize));
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(url).spawn().map(|_| ()).map_err(|error| error.to_string())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(url).spawn().map(|_| ()).map_err(|error| error.to_string())
    }
}

/// 一条完整的授权：生成 PKCE → 开浏览器 → 等回调 → 换令牌。
///
/// `client_id` 留空就用内置的公共客户端（见 [`DEFAULT_CLIENT_ID`]）。
pub fn authorize(client_id: &str, proxy: Option<&str>) -> Result<Tokens, String> {
    let trimmed = client_id.trim();
    let client_id = if trimmed.is_empty() { DEFAULT_CLIENT_ID } else { trimmed };
    let pkce = Pkce::generate();
    let state = random_state();
    let redirect = redirect_uri();
    let url = authorize_url(client_id, &redirect, &state, &pkce);
    open_browser(&url)?;
    let code = wait_for_code(CALLBACK_PORT, &state, std::time::Duration::from_secs(AUTHORIZE_WAIT_SECS))?;
    exchange(client_id, &redirect, &code, &pkce, proxy)
}

fn random_state() -> String {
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
    let seed = now() as u64 ^ (std::process::id() as u64).rotate_left(17);
    format!("{seed:016x}{:016x}", seed.rotate_left(32) ^ 0xA5A5_A5A5_A5A5_A5A5)
}

#[cfg(test)]
mod callback_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    #[test]
    fn redirect_uri_is_the_loopback_form() {
        // 内置客户端注册的是 127.0.0.1 而不是 localhost，两者在微软那边不等价。
        assert!(redirect_uri().starts_with("http://127.0.0.1:"));
        assert_eq!(CALLBACK_PORT, 45871);
    }

    #[test]
    fn wait_for_code_ignores_noise_and_returns_the_code() {
        let port = 45879;
        let expect = "state-abc";
        let handle = std::thread::spawn(move || {
            wait_for_code(port, expect, std::time::Duration::from_secs(8))
        });
        std::thread::sleep(std::time::Duration::from_millis(250));
        if let Ok(mut noise) = TcpStream::connect(("127.0.0.1", port)) {
            let _ = noise.write_all(b"GET /favicon.ico HTTP/1.1\r\nHost: localhost\r\n\r\n");
            let mut sink = [0_u8; 128];
            let _ = noise.read(&mut sink);
        }
        let mut real = TcpStream::connect(("127.0.0.1", port)).expect("连上回调端口");
        let request = format!("GET /?code=the-code&state={expect} HTTP/1.1\r\nHost: localhost\r\n\r\n");
        real.write_all(request.as_bytes()).unwrap();
        let mut sink = [0_u8; 256];
        let _ = real.read(&mut sink);
        assert_eq!(handle.join().unwrap().unwrap(), "the-code");
    }

    #[test]
    fn wait_for_code_rejects_a_wrong_state() {
        let port = 45880;
        let handle = std::thread::spawn(move || {
            wait_for_code(port, "expected", std::time::Duration::from_secs(5))
        });
        std::thread::sleep(std::time::Duration::from_millis(250));
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("连上回调端口");
        stream.write_all(b"GET /?code=x&state=wrong HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        let mut sink = [0_u8; 256];
        let _ = stream.read(&mut sink);
        let error = handle.join().unwrap().unwrap_err();
        assert!(error.contains("state"), "{error}");
    }
}
