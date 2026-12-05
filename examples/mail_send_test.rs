//! 一次性验证：用已配置的邮箱给自己（或指定地址）发一封纯文本测试信。
//!
//! 用法：
//!   cargo run --example mail_send_test -- <收件人> [主题]
//!
//! 密码只从 Windows 凭据管理器读，不打印、不落盘。

use daozai::mail::{self, secrets};
use daozai::mail_send;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(to) = args.next() else {
        eprintln!("用法：cargo run --example mail_send_test -- <收件人> [主题]");
        std::process::exit(2);
    };
    let subject = args.next().unwrap_or_else(|| "岛仔发信测试".to_string());
    let body = format!(
        "这是岛仔用自写 SMTP 客户端发出的一封测试信。\n\n\
         发送时间：{}\n\
         发件账号：{}\n\n\
         如果你看到这封，说明 TLS、认证与报文拼装都正常。",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
        "（见下）"
    );

    let accounts = mail::load_accounts();
    let Some(account) = accounts.iter().find(|account| account.enabled) else {
        eprintln!("没有已启用的邮箱账号，先去岛仔设置里加一个");
        std::process::exit(3);
    };
    println!("发件账号：{}（{:?}）", account.email, account.provider);
    let endpoint = match mail_send::endpoint(account) {
        Ok(endpoint) => endpoint,
        Err(error) => {
            eprintln!("这个账号还不能发信：{error}");
            std::process::exit(4);
        }
    };
    println!("SMTP 端点：{}:{}", endpoint.0, endpoint.1);

    let password = match secrets::load(&account.email) {
        Ok(password) => password,
        Err(error) => {
            eprintln!("取授权码失败：{error}");
            std::process::exit(5);
        }
    };

    let body = body.replace("（见下）", &account.email);
    let started = std::time::Instant::now();
    match mail_send::send(account, &password, &[to.clone()], &subject, &body) {
        Ok(()) => println!("✅ 已投递给 {to} · 用时 {} ms", started.elapsed().as_millis()),
        Err(error) => {
            eprintln!("❌ 发送失败：{error}");
            std::process::exit(1);
        }
    }
}
