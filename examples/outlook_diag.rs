//! 一次性诊断：用和岛仔完全相同的 keyring 调用读 Outlook 令牌。
//!
//! 用法：
//!   cargo run --example outlook_diag -- <邮箱地址>
//!
//! 只读：把分片读取的每一步结果打印出来，定位是哪一片读不到。

use daozai::mail_oauth;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(email) = args.next() else {
        eprintln!("用法：cargo run --example outlook_diag -- <邮箱地址>");
        std::process::exit(2);
    };
    let email = email.trim().to_string();

    println!("邮箱: {email}");
    println!("服务名: {}", mail_oauth::KEYRING_SERVICE);
    println!();

    match mail_oauth::load_tokens(&email) {
        Some(tokens) => {
            println!("读取成功");
            println!("  access 长度: {}", tokens.access.len());
            println!("  refresh 长度: {}", tokens.refresh.len());
            println!("  expires_at: {}", tokens.expires_at);
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let left = tokens.expires_at - now;
            println!("  剩余: {left} 秒");
            println!("  needs_refresh: {}", tokens.needs_refresh());
        }
        None => {
            println!("读取失败：load_tokens 返回 None");
            println!("逐片排查：");
            for index in 0..4 {
                let user = format!("{email}#{index}");
                match keyring::Entry::new(mail_oauth::KEYRING_SERVICE, &user) {
                    Ok(entry) => match entry.get_password() {
                        Ok(value) => println!("  片 {index}: 读到 {} 字符", value.chars().count()),
                        Err(error) => println!("  片 {index}: 读取失败 {error}"),
                    },
                    Err(error) => println!("  片 {index}: 建条目失败 {error}"),
                }
            }
            std::process::exit(1);
        }
    }

    // 顺带验证 oauth_account 判定链路的每一步。
    println!();
    println!("判定链路：");
    let settings = daozai::model::Settings::load();
    println!("  settings.txt 里 outlook_oauth_accounts = {:?}", settings.outlook_oauth_accounts);
    println!("  outlook_client_id = {:?}", settings.outlook_client_id);
    let account = daozai::mail::Account {
        email: email.clone(),
        provider: daozai::mail::Provider::Microsoft,
        custom: None,
        use_windows_proxy: false,
        enabled: true,
    };
    println!("  oauth_account() = {}", account.oauth_account());
    println!("  requires_microsoft_oauth() 见 endpoint:");
    match account.endpoint() {
        Ok((host, port, user)) => println!("    endpoint -> {host}:{port} user={user}"),
        Err(error) => println!("    endpoint -> 错误：{error}"),
    }
}
