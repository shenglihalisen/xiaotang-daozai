//! 联调工具：用岛仔自己的 fetch 跑一次 GitHub 贡献查询，打印真实错误。
fn main() {
    let token = daozai::github_contrib::load_token();
    println!("token: {}", match &token { Some(t) => format!("有，{} 字符，前缀 {}", t.len(), &t[..t.len().min(4)]), None => "没有".into() });
    let env_proxy = ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy", "HTTP_PROXY", "http_proxy"]
        .iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
    println!("环境代理: {env_proxy:?}");
    let sys = daozai::quota::system_proxy();
    println!("系统代理: {sys:?}");
    let proxy = sys.or(env_proxy);
    let login = "shenglihalisen";
    match token {
        Some(token) => match daozai::github_contrib::fetch(login, &token, proxy.as_deref()) {
            Ok(cal) => println!("OK 总贡献={} 天数={} 连续={}", cal.total, cal.days.len(), cal.streak),
            Err(error) => println!("FAIL: {error}"),
        },
        None => println!("没有令牌，无法继续"),
    }
}
