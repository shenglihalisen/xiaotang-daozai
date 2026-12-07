//! GitHub 贡献日历：用 GraphQL 拉一年，含私有仓库（取决于令牌权限）。
//!
//! 为什么要令牌：`contributionsCollection` 只有在带 `read:user` 的 PAT 下才完整；
//! 匿名抓主页 HTML 拿不到私有仓库的贡献。令牌进 Windows 凭据管理器，不写设置文件。
//!
//! 失败处理：网络错、令牌过期、用户名不存在要能区分开——界面据此提示，
//! 而不是统一显示「加载失败」。

use std::time::Duration;

use serde_json::{json, Value};

const GRAPHQL: &str = "https://api.github.com/graphql";
/// 令牌在凭据管理器里的服务名，和邮件账号分开。
pub const SERVICE: &str = "Daozai.GitHub";

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Day {
    /// `YYYY-MM-DD`
    pub date: String,
    /// 0–4，对应 GitHub 的五档绿。
    pub level: u8,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct Calendar {
    /// 按时间正序（最早在前）。
    pub days: Vec<Day>,
    pub total: u32,
    /// 当前连续有贡献的天数（从最后一天往前数）。
    pub streak: u32,
    /// 今年单日最高。
    pub best: u32,
}

/// 落盘的缓存：日历 + 抓到它的时刻。
///
/// 一分钟一拉，失败是常态（断网、代理挂了、GitHub 抖动）。没有缓存的话
/// 一次失败就把格子清空，看起来像「贡献归零」。所以成功一次就存盘，
/// 下次启动和拉取失败都先用它顶着。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Cache {
    pub calendar: Calendar,
    /// 抓到这份数据的 Unix 秒。
    pub fetched_at: i64,
    /// 这份数据属于哪个用户名；换号之后不能拿旧号的数据充数。
    pub login: String,
}

fn cache_path() -> std::path::PathBuf {
    crate::model::config_dir().join("github-contrib-cache.json")
}

/// 写入缓存。失败只是少一层保险，不影响界面，所以不返回错误。
pub fn save_cache(login: &str, calendar: &Calendar, fetched_at: i64) {
    let cache = Cache {
        calendar: calendar.clone(),
        fetched_at,
        login: login.trim().to_string(),
    };
    let Ok(bytes) = serde_json::to_vec(&cache) else { return };
    let path = cache_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = crate::model::atomic_write(&path, &bytes);
}

/// 读缓存。用户名对不上就当作没有——换了账号还显示旧数据会误导。
pub fn load_cache(login: &str) -> Option<Cache> {
    let raw = std::fs::read(cache_path()).ok()?;
    let cache: Cache = serde_json::from_slice(&raw).ok()?;
    if !cache.login.eq_ignore_ascii_case(login.trim()) {
        return None;
    }
    Some(cache)
}

pub fn clear_cache() {
    let _ = std::fs::remove_file(cache_path());
}

impl Calendar {
    /// 最近 `weeks` 周的数据（侧边竖版只画得下这么多）。
    pub fn tail_weeks(&self, weeks: usize) -> &[Day] {
        let keep = (weeks * 7).min(self.days.len());
        &self.days[self.days.len() - keep..]
    }
}

/// GraphQL 查询体。一次拿全年，省得分页。
pub fn query(login: &str) -> String {
    let login = login.replace('"', "");
    format!(
        r#"{{"query":"query($login:String!){{user(login:$login){{contributionsCollection{{contributionCalendar{{totalContributions weeks{{contributionDays{{date contributionCount contributionLevel}}}}}}}}}}}}","variables":{{"login":"{login}"}}}}"#
    )
}

/// 解析 GraphQL 响应。注意 GitHub 的「业务错误」也返回 200，要看 `errors`。
pub fn parse(body: &Value) -> Result<Calendar, String> {
    if let Some(errors) = body.get("errors").and_then(Value::as_array) {
        if !errors.is_empty() {
            let message = errors
                .first()
                .and_then(|error| error.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("未知错误");
            return Err(format!("GitHub 拒绝了这次查询：{message}"));
        }
    }
    let user = body
        .get("data")
        .and_then(|data| data.get("user"))
        .filter(|user| !user.is_null())
        .ok_or("没有这个用户，或者令牌没有 read:user 权限")?;
    let calendar = user
        .get("contributionsCollection")
        .and_then(|collection| collection.get("contributionCalendar"))
        .ok_or("响应里没有贡献日历")?;
    let total = calendar.get("totalContributions").and_then(Value::as_u64).unwrap_or(0) as u32;
    let mut days = Vec::new();
    for week in calendar.get("weeks").and_then(Value::as_array).into_iter().flatten() {
        for day in week.get("contributionDays").and_then(Value::as_array).into_iter().flatten() {
            let date = day.get("date").and_then(Value::as_str).unwrap_or_default().to_string();
            if date.is_empty() {
                continue;
            }
            let count = day.get("contributionCount").and_then(Value::as_u64).unwrap_or(0) as u32;
            let level = match day.get("contributionLevel").and_then(Value::as_str).unwrap_or("NONE") {
                "FIRST_QUARTILE" => 1,
                "SECOND_QUARTILE" => 2,
                "THIRD_QUARTILE" => 3,
                "FOURTH_QUARTILE" => 4,
                _ => 0,
            };
            days.push(Day { date, level, count });
        }
    }
    if days.is_empty() {
        return Err("贡献日历是空的".into());
    }
    days.sort_by(|a, b| a.date.cmp(&b.date));
    let best = days.iter().map(|day| day.count).max().unwrap_or(0);
    // 连续天数：从最后一天往前数；最后一天是 0 也允许从倒数第二天算起（今天还没提交很正常）。
    let mut streak = 0;
    let mut index = days.len();
    while index > 0 {
        index -= 1;
        if days[index].count > 0 {
            streak += 1;
        } else if index + 1 == days.len() {
            continue;
        } else {
            break;
        }
    }
    Ok(Calendar { days, total, streak, best })
}

/// 拉一次。`token` 必须带 `read:user`。
pub fn fetch(login: &str, token: &str, proxy: Option<&str>) -> Result<Calendar, String> {
    let login = login.trim();
    if login.is_empty() {
        return Err("还没填 GitHub 用户名".into());
    }
    if token.trim().is_empty() {
        return Err("还没填访问令牌".into());
    }
    let mut builder = ureq::AgentBuilder::new().timeout(Duration::from_secs(25));
    if let Some(proxy) = proxy.and_then(|value| ureq::Proxy::new(value).ok()) {
        builder = builder.proxy(proxy);
    }
    let agent = builder.build();
    let response = agent
        .post(GRAPHQL)
        .set("Authorization", &format!("bearer {}", token.trim()))
        .set("Accept", "application/json")
        .set("User-Agent", "daozai")
        .send_string(&query(login));
    let response = match response {
        Ok(response) => response,
        Err(ureq::Error::Status(status, _)) => {
            return Err(match status {
                401 => "令牌无效或已过期，重新生成一个".to_string(),
                403 => "令牌没有权限，需要 read:user".to_string(),
                404 => "用户名不存在".to_string(),
                other => format!("GitHub 返回 {other}"),
            })
        }
        Err(error) => return Err(format!("连不上 GitHub：{error}")),
    };
    let text = response.into_string().map_err(|error| format!("读响应失败：{error}"))?;
    let json: Value = serde_json::from_str(&text).map_err(|_| "GitHub 返回的不是 JSON".to_string())?;
    parse(&json)
}

/// 令牌存取：只进凭据管理器，键固定。
pub fn save_token(token: &str) -> Result<(), String> {
    let entry = keyring::Entry::new(SERVICE, "token").map_err(|error| format!("凭据管理器不可用：{error}"))?;
    entry.set_password(token).map_err(|error| format!("保存令牌失败：{error}"))
}

pub fn load_token() -> Option<String> {
    keyring::Entry::new(SERVICE, "token").ok()?.get_password().ok().filter(|token| !token.trim().is_empty())
}

pub fn clear_token() {
    if let Ok(entry) = keyring::Entry::new(SERVICE, "token") {
        let _ = entry.delete_credential();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Value {
        json!({
            "data": { "user": { "contributionsCollection": { "contributionCalendar": {
                "totalContributions": 42,
                "weeks": [
                    { "contributionDays": [
                        { "date": "2026-01-01", "contributionCount": 0, "contributionLevel": "NONE" },
                        { "date": "2026-01-02", "contributionCount": 3, "contributionLevel": "SECOND_QUARTILE" }
                    ]},
                    { "contributionDays": [
                        { "date": "2026-01-03", "contributionCount": 9, "contributionLevel": "FOURTH_QUARTILE" },
                        { "date": "2026-01-04", "contributionCount": 1, "contributionLevel": "FIRST_QUARTILE" }
                    ]}
                ]
            }}}}
        })
    }

    #[test]
    fn parses_days_levels_and_totals() {
        let calendar = parse(&fixture()).expect("能解析");
        assert_eq!(calendar.total, 42);
        assert_eq!(calendar.days.len(), 4);
        assert_eq!(calendar.days[0].date, "2026-01-01");
        assert_eq!(calendar.days[2].level, 4);
        assert_eq!(calendar.days[1].level, 2);
        assert_eq!(calendar.best, 9);
    }

    #[test]
    fn streak_counts_back_from_the_end_and_tolerates_an_empty_today() {
        let calendar = parse(&fixture()).expect("能解析");
        // 1-02 / 1-03 / 1-04 都有提交 → 连续 3 天
        assert_eq!(calendar.streak, 3);

        let mut value = fixture();
        value["data"]["user"]["contributionsCollection"]["contributionCalendar"]["weeks"][1]
            ["contributionDays"][1]["contributionCount"] = json!(0);
        let calendar = parse(&value).expect("能解析");
        // 最后一天为 0 时从昨天往前算：1-02、1-03 → 2 天
        assert_eq!(calendar.streak, 2);
    }

    #[test]
    fn business_errors_are_surfaced_even_on_http_200() {
        let body = json!({ "errors": [ { "message": "Could not resolve to a User" } ] });
        let error = parse(&body).unwrap_err();
        assert!(error.contains("Could not resolve"), "{error}");
    }

    #[test]
    fn missing_user_is_explained() {
        let body = json!({ "data": { "user": null } });
        assert!(parse(&body).unwrap_err().contains("read:user"));
    }

    #[test]
    fn query_escapes_the_login() {
        let body = query("some\"user");
        assert!(!body.contains("some\"user"), "引号必须被去掉");
        assert!(body.contains("\"login\":\"someuser\""));
        assert!(body.contains("contributionCalendar"));
    }

    #[test]
    fn tail_weeks_keeps_the_latest_days() {
        let calendar = parse(&fixture()).expect("能解析");
        let tail = calendar.tail_weeks(1);
        assert_eq!(tail.len(), 4, "总共才 4 天，取一周就是全部");
        assert_eq!(tail.last().unwrap().date, "2026-01-04");
    }

    #[test]
    fn fetch_refuses_without_credentials() {
        assert!(fetch("someone", "", None).unwrap_err().contains("令牌"));
        assert!(fetch("", "token", None).unwrap_err().contains("用户名"));
    }
}
