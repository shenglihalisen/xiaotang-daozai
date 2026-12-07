//! 一次性工具：把 Outlook / Microsoft 邮箱授权进岛仔。
//!
//! 用法：
//!   cargo run --example outlook_login -- <邮箱地址> [client_id]
//!
//! - 不填 `client_id` 就用内置公共客户端（`mail_oauth::DEFAULT_CLIENT_ID`）。
//! - 走的是和岛仔设置页「用 Microsoft 账号登录」完全同一条代码路径：
//!   PKCE → 开浏览器 → 环回回调 → 换令牌 → 写 Windows 凭据管理器。
//! - 成功后把账号写进 `mail-accounts.json`，并把邮箱记入
//!   `settings.txt` 的 `outlook_oauth_accounts`，岛仔启动后直接收信。
//! - 令牌只在凭据管理器里，本工具不打印、不落盘。

use daozai::mail::{self, Provider};
use daozai::mail_oauth;
use daozai::model::Settings;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(email) = args.next() else {
        eprintln!("用法：cargo run --example outlook_login -- <邮箱地址> [client_id]");
        std::process::exit(2);
    };
    let email = email.trim().to_string();
    if !email.contains('@') {
        eprintln!("邮箱地址看起来不对：{email}");
        std::process::exit(2);
    }
    let client_id = args.next().unwrap_or_default();
    let effective = if client_id.trim().is_empty() {
        mail_oauth::DEFAULT_CLIENT_ID
    } else {
        client_id.trim()
    };

    println!("账号    : {email}");
    println!(
        "客户端  : {}",
        if client_id.trim().is_empty() {
            format!("内置公共客户端（{effective}）")
        } else {
            effective.to_string()
        }
    );
    println!("回调    : {}", mail_oauth::redirect_uri());
    println!("正在打开浏览器，请完成 Microsoft 登录…");

    let proxy = daozai::quota::system_proxy();
    let tokens = match mail_oauth::authorize(&client_id, proxy.as_deref()) {
        Ok(tokens) => tokens,
        Err(error) => {
            eprintln!("授权失败：{error}");
            std::process::exit(1);
        }
    };
    println!("拿到令牌：access 长度 {}，refresh {}，到期 {}",
        tokens.access.len(),
        if tokens.refresh.is_empty() { "缺失" } else { "有" },
        tokens.expires_at
    );

    if let Err(error) = mail_oauth::save_tokens(&email, &tokens) {
        eprintln!("写凭据管理器失败：{error}");
        std::process::exit(1);
    }
    println!("令牌已写入 Windows 凭据管理器（服务名 {}）", mail_oauth::KEYRING_SERVICE);

    // 账号表：已存在就不重复加。
    let mut accounts = mail::load_accounts();
    if !accounts.iter().any(|a| a.email.eq_ignore_ascii_case(&email)) {
        accounts.push(mail::Account {
            email: email.clone(),
            provider: Provider::Microsoft,
            custom: None,
            use_windows_proxy: false,
            enabled: true,
        });
        mail::save_accounts(&accounts);
        println!("已加入账号列表；当前 {} 个账号", accounts.len());
    } else {
        println!("账号已在列表里，跳过");
    }

    // 设置里的 OAuth 名单决定「这个账号走令牌而不是密码」。
    let mut settings = Settings::load();
    if !settings
        .outlook_oauth_accounts
        .iter()
        .any(|e| e.eq_ignore_ascii_case(&email))
    {
        settings.outlook_oauth_accounts.push(email.clone());
        settings.save();
        println!("已记入 settings.txt 的 outlook_oauth_accounts");
    } else {
        println!("settings.txt 里已有该账号");
    }

    println!("完成。重启岛仔后会自动开始收信。");
}
