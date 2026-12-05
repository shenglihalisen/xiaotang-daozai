//! 发信：SMTP + `AUTH LOGIN`，纯文本邮件。
//!
//! 设计取舍：
//! - 自己写协议而不是引 lettre：以后要给 Outlook 加 `AUTH XOAUTH2`，自写更容易插；
//!   报文拼装也全在掌控里，测试能覆盖到点号转义、RFC 2047 这些坑。
//! - 只支持**隐式 TLS（465）**。iCloud 与以后的 Outlook 走 587 + STARTTLS，
//!   那需要「明文起手再升级」，风险与实现量都更大，先明确拒绝并给出提示。
//! - 正文一律 UTF-8 + base64，主题按 RFC 2047 编，避免各家客户端乱码。

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use crate::mail::{Account, Provider};

/// SMTP 端点：只给支持隐式 TLS 的邮箱。
pub fn endpoint(account: &Account) -> Result<(String, u16), String> {
    let host = match account.provider {
        Provider::Qq => "smtp.qq.com",
        Provider::Mail163 => "smtp.163.com",
        Provider::Mail126 => "smtp.126.com",
        Provider::Exmail => "smtp.exmail.qq.com",
        Provider::Gmail => "smtp.gmail.com",
        Provider::ICloud => {
            return Err(crate::tr!(
                "iCloud 的发信端口只支持 STARTTLS（587），这一版还没做",
                "iCloud SMTP needs STARTTLS on 587, which this version does not support yet";
            )
            .into())
        }
        Provider::Microsoft => {
            return Err(crate::tr!(
                "Outlook 发信要走 OAuth，等授权做完再开",
                "Outlook sending needs OAuth; it will come with the authorization flow";
            )
            .into())
        }
        Provider::Custom => {
            let custom = account.custom.as_ref().ok_or(crate::tr!("请先填写自定义 SMTP 主机", "Enter a custom SMTP host first"))?;
            let host = custom.host.trim().to_ascii_lowercase();
            // 与 IMAP 那边的校验保持一致：域名或 IPv4，别把「http://…」这种当主机名。
            let labels: Vec<&str> = host.split('.').collect();
            let looks_like_host = !host.is_empty()
                && host.len() <= 253
                && labels.iter().all(|label| {
                    !label.is_empty()
                        && label.len() <= 63
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                });
            if !looks_like_host {
                return Err(crate::tr!("SMTP 主机不是合法域名", "The SMTP host is not a valid hostname").into());
            }
            // 自定义账号只走隐式 TLS；STARTTLS 这一版不做，别让用户以为自己填了端口就能用。
            return Ok((host, 465));
        }
    };
    Ok((host.to_string(), 465))
}

/// 拼一封纯文本邮件。返回的报文已经统一成 `\r\n`。
pub fn build_message(from: &str, to: &[String], subject: &str, body: &str) -> String {
    let mut out = String::new();
    let date = chrono::Local::now().to_rfc2822();
    out.push_str(&format!("Date: {date}\r\n"));
    out.push_str(&format!("From: {}\r\n", encode_address(from)));
    out.push_str(&format!("To: {}\r\n", to.iter().map(|address| encode_address(address)).collect::<Vec<_>>().join(", ")));
    out.push_str(&format!("Subject: {}\r\n", encode_header(subject)));
    out.push_str("MIME-Version: 1.0\r\n");
    out.push_str("Content-Type: text/plain; charset=utf-8\r\n");
    out.push_str("Content-Transfer-Encoding: base64\r\n");
    out.push_str("\r\n");
    out.push_str(&wrap_base64(&body.as_bytes()));
    out.push_str("\r\n");
    out
}

/// 主题编码：纯 ASCII 原样，含非 ASCII 就按 RFC 2047 折成 base64。
fn encode_header(value: &str) -> String {
    if value.is_ascii() {
        return value.to_string();
    }
    format!("=?UTF-8?B?{}?=", base64_encode(value.as_bytes()))
}

/// 地址里的显示名：`张三 <a@b.com>` 这种要编码显示名，别让中文名乱码。
fn encode_address(address: &str) -> String {
    let address = address.trim();
    if let Some(start) = address.rfind('<') {
        let name = address[..start].trim().trim_matches('"');
        let mail = address[start..].trim();
        if !name.is_empty() && !name.is_ascii() {
            return format!("{} {mail}", encode_header(name));
        }
    }
    address.to_string()
}

fn base64_encode(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// base64 每行 76 字符，CRLF 结尾。
fn wrap_base64(bytes: &[u8]) -> String {
    let encoded = base64_encode(bytes);
    let mut out = String::with_capacity(encoded.len() + encoded.len() / 76 * 2);
    for (index, chunk) in encoded.as_bytes().chunks(76).enumerate() {
        if index > 0 {
            out.push_str("\r\n");
        }
        out.push_str(std::str::from_utf8(chunk).unwrap_or(""));
    }
    out
}

/// SMTP 的 DATA 阶段必须转义行首的点（否则一个孤立的 `.` 会提前结束报文）。
fn dot_stuff(payload: &str) -> String {
    let mut out = String::with_capacity(payload.len() + 8);
    for line in payload.split("\r\n") {
        if line.starts_with('.') {
            out.push('.');
        }
        out.push_str(line);
        out.push_str("\r\n");
    }
    out
}

/// 真正发出去。密码由调用方从凭据管理器取好传进来，这个函数不碰存储。
pub fn send(account: &Account, password: &str, to: &[String], subject: &str, body: &str) -> Result<(), String> {
    if to.is_empty() {
        return Err(crate::tr!("还没填收件人", "No recipient yet").into());
    }
    let (host, port) = endpoint(account)?;
    let tls = native_tls::TlsConnector::builder()
        .min_protocol_version(Some(native_tls::Protocol::Tlsv12))
        .build()
        .map_err(|error| format!("TLS 初始化失败：{error}"))?;
    let tcp = if account.provider == Provider::Gmail {
        crate::mail::mail_proxy::connect(&host, port, account.uses_windows_proxy())?
    } else {
        TcpStream::connect((host.as_str(), port)).map_err(|error| crate::tr!("连不上 {host}：{error}", "Could not reach {host}: {error}";))?
    };
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(20)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(20)));
    let mut stream = tls.connect(&host, tcp).map_err(|error| format!("TLS 握手失败：{error}"))?;

    expect(&mut stream, 220, "服务器问候")?;
    let helo = ehlo_name(account);
    command(&mut stream, &format!("EHLO {helo}"), 250, "EHLO")?;
    command(&mut stream, "AUTH LOGIN", 334, "AUTH LOGIN")?;
    command(&mut stream, &base64_encode(account.email.as_bytes()), 334, "发送用户名")?;
    // 密码不写日志、不进错误信息。
    let auth = command(&mut stream, &base64_encode(password.as_bytes()), 235, "认证");
    let auth = match auth {
        Ok(_) => Ok(()),
        Err(_) => Err(crate::tr!(
            "认证失败：检查授权码是否有效、SMTP 服务是否已开启",
            "Authentication failed: check the app password and that SMTP is enabled"
        )
        .to_string()),
    };
    auth?;
    command(&mut stream, &format!("MAIL FROM:<{}>", account.email), 250, "MAIL FROM")?;
    for recipient in to {
        let address = extract_address(recipient);
        command(&mut stream, &format!("RCPT TO:<{address}>"), 250, "RCPT TO")?;
    }
    command(&mut stream, "DATA", 354, "DATA")?;
    let payload = build_message(&account.email, to, subject, body);
    stream.write_all(dot_stuff(&payload).as_bytes()).map_err(|error| format!("写报文失败：{error}"))?;
    command(&mut stream, ".", 250, "结束报文")?;
    let _ = stream.write_all(b"QUIT\r\n");
    Ok(())
}

/// `张三 <a@b.com>` → `a@b.com`。
fn extract_address(value: &str) -> String {
    let value = value.trim();
    if let Some(start) = value.rfind('<') {
        return value[start + 1..].trim_end_matches('>').trim().to_string();
    }
    value.to_string()
}

fn ehlo_name(account: &Account) -> String {
    account.email.split('@').nth(1).unwrap_or("localhost").to_string()
}

fn command<S: Read + Write>(stream: &mut S, line: &str, expect_code: u16, stage: &str) -> Result<(), String> {
    stream.write_all(format!("{line}\r\n").as_bytes()).map_err(|error| format!("{stage}：写入失败 {error}"))?;
    expect(stream, expect_code, stage)
}

fn expect<S: Read>(stream: &mut S, code: u16, stage: &str) -> Result<(), String> {
    let mut buffer = Vec::new();
    let mut byte = [0_u8; 1];
    // 逐行读到「<code> 」开头的应答；多行应答（250-）先收完再判断。
    loop {
        buffer.clear();
        loop {
            match stream.read(&mut byte) {
                Ok(0) => return Err(format!("{stage}：连接被服务器关闭")),
                Ok(_) => {
                    buffer.push(byte[0]);
                    if buffer.ends_with(b"\r\n") {
                        break;
                    }
                    if buffer.len() > 4096 {
                        return Err(format!("{stage}：应答过长"));
                    }
                }
                Err(error) => return Err(format!("{stage}：读应答失败 {error}")),
            }
        }
        let line = String::from_utf8_lossy(&buffer);
        let digits: String = line.chars().take(3).collect();
        let Ok(actual) = digits.parse::<u16>() else { continue };
        let multiline = line.as_bytes().get(3) == Some(&b'-');
        if multiline {
            continue;
        }
        if actual != code {
            return Err(format!("{stage}：服务器回 {actual} {}", line.trim()));
        }
        return Ok(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::CustomImap;

    fn account(provider: Provider) -> Account {
        Account {
            email: "someone@example.com".into(),
            provider,
            custom: None,
            use_windows_proxy: false,
            enabled: true,
        }
    }

    #[test]
    fn endpoints_are_the_ones_each_provider_documents() {
        assert_eq!(endpoint(&account(Provider::Mail163)).unwrap(), ("smtp.163.com".into(), 465));
        assert_eq!(endpoint(&account(Provider::Qq)).unwrap(), ("smtp.qq.com".into(), 465));
        assert_eq!(endpoint(&account(Provider::Gmail)).unwrap(), ("smtp.gmail.com".into(), 465));
        assert_eq!(endpoint(&account(Provider::Exmail)).unwrap(), ("smtp.exmail.qq.com".into(), 465));
        // 还没支持的要明确拒绝，而不是悄悄试一遍
        assert!(endpoint(&account(Provider::ICloud)).unwrap_err().contains("STARTTLS"));
        assert!(endpoint(&account(Provider::Microsoft)).unwrap_err().contains("OAuth"));
    }

    #[test]
    fn custom_host_must_look_like_a_hostname() {
        let mut account = account(Provider::Custom);
        assert!(endpoint(&account).is_err());
        account.custom = Some(CustomImap { host: "mail.example.com".into(), port: 993, username: String::new() });
        assert_eq!(endpoint(&account).unwrap(), ("mail.example.com".into(), 465));
        account.custom = Some(CustomImap { host: "http://bad host".into(), port: 993, username: String::new() });
        assert!(endpoint(&account).is_err());
    }

    #[test]
    fn subject_is_encoded_only_when_needed() {
        assert_eq!(encode_header("Hello"), "Hello");
        let encoded = encode_header("测试主题");
        assert!(encoded.starts_with("=?UTF-8?B?") && encoded.ends_with("?="));
    }

    #[test]
    fn display_names_are_encoded_but_addresses_kept() {
        assert_eq!(encode_address("张三 <a@b.com>"), "=?UTF-8?B?5byg5LiJ?= <a@b.com>");
        assert_eq!(encode_address("a@b.com"), "a@b.com");
        assert_eq!(extract_address("张三 <a@b.com>"), "a@b.com");
        assert_eq!(extract_address(" a@b.com "), "a@b.com");
    }

    #[test]
    fn message_uses_crlf_and_declares_utf8_base64() {
        let message = build_message("me@163.com", &["you@example.com".into()], "hi", "正文");
        assert!(message.contains("Content-Type: text/plain; charset=utf-8"));
        assert!(message.contains("Content-Transfer-Encoding: base64"));
        assert!(!message.contains("\n\n"), "不能出现裸 LF 换行");
        assert!(message.ends_with("\r\n"));
    }

    #[test]
    fn base64_body_is_wrapped_at_76_columns() {
        let body = "a".repeat(300);
        let wrapped = wrap_base64(body.as_bytes());
        for line in wrapped.split("\r\n") {
            assert!(line.len() <= 76, "行太长：{}", line.len());
        }
    }

    #[test]
    fn leading_dots_are_stuffed() {
        let stuffed = dot_stuff("hello\r\n.\r\nworld");
        assert!(stuffed.contains("\r\n..\r\n"), "行首的点要变成两个：{stuffed:?}");
    }

    #[test]
    fn multiline_replies_are_read_to_the_last_line() {
        let mut input: &[u8] = b"250-smtp.163.com\r\n250-AUTH LOGIN\r\n250 OK\r\n";
        assert!(expect(&mut input, 250, "EHLO").is_ok());
        let mut wrong: &[u8] = b"535 Error\r\n";
        let error = expect(&mut wrong, 235, "认证").unwrap_err();
        assert!(error.contains("535"), "{error}");
    }
}
