//! 联调工具：把 GitHub 令牌写进 Windows 凭据管理器。
//! 用法：cargo run --example save_gh_token -- <token>
fn main() {
    let Some(token) = std::env::args().nth(1) else {
        eprintln!("用法：save_gh_token <token>");
        std::process::exit(2);
    };
    match daozai::github_contrib::save_token(&token) {
        Ok(()) => println!("已写入凭据管理器（服务名 {}）", daozai::github_contrib::SERVICE),
        Err(error) => {
            eprintln!("写入失败：{error}");
            std::process::exit(1);
        }
    }
}
