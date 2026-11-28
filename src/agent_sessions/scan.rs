//! 找本机的 AI 编码会话：Claude Code 与 Codex 各自把对话写成 JSONL，
//! 这里只读文件、不碰网络，也不改动它们。
//!
//! 只取「够用」的信息：项目目录、第一句用户输入（当标题）、最后活动时间、条目数。
//! 状态没有钩子可依，所以按最后活动时间推断：两分钟内算运行中，之后算空闲。

use std::{
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use serde_json::Value;

/// 超过这么大的 transcript 只读尾部的活动时间，不为了标题把整份读进来。
const MAX_READ_BYTES: u64 = 16 * 1024 * 1024;
/// 最后活动在两分钟以内，认为它还在跑。
const RUNNING_WINDOW: i64 = 120;
/// 标题最长这么多字。
const TITLE_CHARS: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    ClaudeCode,
    Codex,
}

impl Agent {
    pub fn label(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub agent: Agent,
    pub id: String,
    /// 会话所在的项目目录，原样保留。
    pub cwd: Option<String>,
    /// 第一句用户输入，压缩成一行。
    pub title: Option<String>,
    /// 最后活动时间（Unix 秒）。
    pub last_at: Option<i64>,
    pub entries: usize,
}

impl Session {
    /// 两分钟内动过就算运行中。
    pub fn running(&self, now: i64) -> bool {
        self.last_at.is_some_and(|last| now - last <= RUNNING_WINDOW)
    }

    /// 项目名：取 cwd 的最后一段。
    pub fn project(&self) -> Option<&str> {
        self.cwd
            .as_deref()
            .and_then(|cwd| cwd.rsplit(['\\', '/']).find(|part| !part.is_empty()))
    }

    /// 「刚动过 / 3 分钟前 / 2 小时前」。
    pub fn age_label(&self, now: i64) -> String {
        let Some(last) = self.last_at else { return "时间未知".to_string() };
        let seconds = (now - last).max(0);
        if seconds <= RUNNING_WINDOW {
            "刚刚".to_string()
        } else if seconds < 3600 {
            format!("{} 分钟前", seconds / 60)
        } else if seconds < 86_400 {
            format!("{} 小时前", seconds / 3600)
        } else {
            format!("{} 天前", seconds / 86_400)
        }
    }
}

/// 扫两个 agent 的数据目录，按最后活动时间从新到旧。
pub fn scan() -> Vec<Session> {
    let mut sessions = Vec::new();
    if let Some(home) = home() {
        sessions.extend(scan_claude(&home.join(".claude")));
        sessions.extend(scan_codex(&home.join(".codex")));
    }
    sessions.sort_by(|a, b| b.last_at.unwrap_or(0).cmp(&a.last_at.unwrap_or(0)));
    sessions
}

fn home() -> Option<PathBuf> {
    std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).ok().map(PathBuf::from)
}

/// `~/.claude/projects/<项目>/<会话>.jsonl`。
fn scan_claude(root: &Path) -> Vec<Session> {
    let projects = root.join("projects");
    let mut out = Vec::new();
    for (path, project_dir) in jsonl_files(&projects) {
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else { continue };
        let parsed = read_transcript(&path, Dialect::Claude);
        out.push(Session {
            agent: Agent::ClaudeCode,
            id: stem.to_string(),
            // 会话里记着真实 cwd 时用它；没有就退回到目录名还原的路径。
            cwd: parsed.cwd.or_else(|| project_dir.as_deref().and_then(decode_project_dir)),
            title: parsed.title,
            last_at: parsed.last_at,
            entries: parsed.entries,
        });
    }
    out
}

/// `~/.codex/sessions/年/月/日/rollout-*.jsonl`。
fn scan_codex(root: &Path) -> Vec<Session> {
    let sessions_dir = root.join("sessions");
    let mut out = Vec::new();
    for (path, _) in jsonl_files(&sessions_dir) {
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else { continue };
        let parsed = read_transcript(&path, Dialect::Codex);
        // 一条有效记录都没有的文件不算会话：不能靠修改时间撑出一个条目。
        if parsed.entries == 0 {
            continue;
        }
        out.push(Session {
            agent: Agent::Codex,
            id: stem.to_string(),
            cwd: parsed.cwd,
            title: parsed.title,
            last_at: parsed.last_at,
            entries: parsed.entries,
        });
    }
    out
}

/// 目录下的 `*.jsonl`，附带它所在的子目录名（Claude 用它还原 cwd）。
/// Codex 按 年/月/日 分层，所以往下走到 4 层为止。
fn jsonl_files(root: &Path) -> Vec<(PathBuf, Option<String>)> {
    let mut out = Vec::new();
    walk(root, 0, None, &mut out);
    out
}

fn walk(dir: &Path, depth: usize, label: Option<&str>, out: &mut Vec<(PathBuf, Option<String>)>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            // 第一层子目录名就是 Claude 的项目名，往下继承。
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_string)
                .or_else(|| label.map(str::to_string));
            walk(&path, depth + 1, name.as_deref(), out);
        } else if is_jsonl(&path) {
            out.push((path, label.map(str::to_string)));
        }
    }
}

fn is_jsonl(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dialect {
    Claude,
    Codex,
}

#[derive(Default)]
struct Parsed {
    cwd: Option<String>,
    title: Option<String>,
    last_at: Option<i64>,
    entries: usize,
}

fn read_transcript(path: &Path, dialect: Dialect) -> Parsed {
    let mut parsed = Parsed::default();
    let meta_len = fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    // 超大的文件只取修改时间，标题放弃：为了一个标题把几百兆读进来不值。
    if meta_len > MAX_READ_BYTES {
        parsed.last_at = modified_secs(path);
        return parsed;
    }
    let Ok(file) = fs::File::open(path) else { return parsed };
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let Ok(value) = serde_json::from_str::<Value>(&line) else { continue };
        if let Some(cwd) = value.get("cwd").and_then(Value::as_str).filter(|cwd| !cwd.is_empty()) {
            parsed.cwd.get_or_insert_with(|| cwd.to_string());
        }
        if let Some(at) = timestamp(&value) {
            parsed.last_at = Some(parsed.last_at.map_or(at, |last| last.max(at)));
        }
        match dialect {
            Dialect::Claude => claude_entry(&value, &mut parsed),
            Dialect::Codex => codex_entry(&value, &mut parsed),
        }
    }
    if parsed.last_at.is_none() {
        parsed.last_at = modified_secs(path);
    }
    parsed
}

fn claude_entry(value: &Value, parsed: &mut Parsed) {
    // 子 agent 的旁支记录不算一次会话。
    if value.get("isSidechain").and_then(Value::as_bool) == Some(true) {
        return;
    }
    let kind = value.get("type").and_then(Value::as_str).unwrap_or_default();
    if kind != "user" && kind != "assistant" {
        return;
    }
    parsed.entries += 1;
    if kind != "user" || parsed.title.is_some() {
        return;
    }
    let content = value.get("message").and_then(|message| message.get("content"));
    if let Some(text) = text_of_content(content) {
        let compacted = compact(&text);
        if !compacted.is_empty() {
            parsed.title = Some(compacted);
        }
    }
}

fn codex_entry(value: &Value, parsed: &mut Parsed) {
    // Codex 的记录形如 {"type":"message","payload":{"role":"user","content":[…]}}。
    let payload = value.get("payload").unwrap_or(value);
    let role = payload.get("role").and_then(Value::as_str)
        .or_else(|| value.get("type").and_then(Value::as_str).filter(|kind| *kind == "user" || *kind == "assistant"));
    if role != Some("user") && role != Some("assistant") {
        return;
    }
    parsed.entries += 1;
    if role != Some("user") || parsed.title.is_some() {
        return;
    }
    if let Some(text) = text_of_content(payload.get("content")).or_else(|| payload.get("text").and_then(Value::as_str).map(str::to_string)) {
        let compacted = compact(&text);
        if !compacted.is_empty() {
            parsed.title = Some(compacted);
        }
    }
}

/// 会话里的时间戳：ISO8601 字符串或 Unix 秒/毫秒。
fn timestamp(value: &Value) -> Option<i64> {
    let raw = value.get("timestamp").or_else(|| value.get("time"))?;
    if let Some(text) = raw.as_str() {
        return chrono::DateTime::parse_from_rfc3339(text).ok().map(|at| at.timestamp());
    }
    let number = raw.as_i64()?;
    // 毫秒会明显大于 10^11。
    Some(if number > 100_000_000_000 { number / 1000 } else { number })
}

fn modified_secs(path: &Path) -> Option<i64> {
    let modified = fs::metadata(path).and_then(|meta| meta.modified()).ok()?;
    let since = modified.duration_since(SystemTime::UNIX_EPOCH).ok().unwrap_or(Duration::ZERO);
    i64::try_from(since.as_secs()).ok()
}

/// `message.content` 可能是字符串，也可能是文本块数组。
fn text_of_content(content: Option<&Value>) -> Option<String> {
    match content? {
        Value::String(text) => Some(text.clone()),
        Value::Array(blocks) => {
            let joined: String = blocks
                .iter()
                .filter_map(|block| match block {
                    Value::String(text) => Some(text.as_str()),
                    Value::Object(map) => map.get("text").and_then(Value::as_str),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ");
            (!joined.trim().is_empty()).then_some(joined)
        }
        _ => None,
    }
}

/// 压成一行、切短；系统注入的 `<command-name>` 之类不是用户的话，返回空串由调用方丢弃。
fn compact(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.starts_with('<') || trimmed.starts_with("Caveat:") {
        return String::new();
    }
    let one_line: String = trimmed
        .chars()
        .map(|ch| if ch == '\n' || ch == '\r' || ch == '\t' { ' ' } else { ch })
        .collect();
    let collapsed = one_line.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(TITLE_CHARS).collect()
}

/// `C--Users-admin-Desktop` → `C:\Users\admin\Desktop`。
fn decode_project_dir(name: &str) -> Option<String> {
    let bytes = name.as_bytes();
    let (drive, rest) = name.split_once("--")?;
    if drive.len() != 1 || !drive.chars().next()?.is_ascii_alphabetic() || bytes.is_empty() {
        return None;
    }
    let rest = rest.replace('-', "\\");
    Some(format!("{}:\\{}", drive.to_ascii_uppercase(), rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, lines: &[&str]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("建目录");
        }
        fs::write(path, lines.join("\n")).expect("写文件");
    }

    #[test]
    fn a_claude_transcript_gives_a_title_and_the_last_activity() {
        let dir = std::env::temp_dir().join(format!("daozai-sessions-claude-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let file = dir.join(".claude").join("projects").join("D--work-demo").join("abc.jsonl");
        write(
            &file,
            &[
                r#"{"type":"mode","sessionId":"abc"}"#,
                r#"{"type":"user","isSidechain":false,"cwd":"D:\\work\\demo","timestamp":"2026-11-28T10:00:00Z","message":{"role":"user","content":"帮我看看这个 bug\n总是复现"}}"#,
                r#"{"type":"assistant","timestamp":"2026-11-28T10:05:00Z","message":{"role":"assistant","content":[{"type":"text","text":"好的"}]}}"#,
                r#"{"type":"user","isSidechain":true,"timestamp":"2026-11-28T10:09:00Z","message":{"role":"user","content":"子任务"}}"#,
            ],
        );
        let sessions = scan_claude(&dir.join(".claude"));
        assert_eq!(sessions.len(), 1);
        let session = &sessions[0];
        assert_eq!(session.agent, Agent::ClaudeCode);
        assert_eq!(session.id, "abc");
        assert_eq!(session.cwd.as_deref(), Some(r"D:\work\demo"));
        assert_eq!(session.title.as_deref(), Some("帮我看看这个 bug 总是复现"));
        assert_eq!(session.last_at, Some(1_795_860_540), "旁支记录的时间也算活动");
        assert_eq!(session.entries, 2, "旁支记录不算");
        assert_eq!(session.project(), Some("demo"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_command_message_is_not_a_title() {
        let dir = std::env::temp_dir().join(format!("daozai-sessions-cmd-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let file = dir.join(".claude").join("projects").join("C--tmp").join("s.jsonl");
        write(
            &file,
            &[
                r#"{"type":"user","timestamp":"2026-11-28T10:00:00Z","message":{"role":"user","content":"<command-name>/clear</command-name>"}}"#,
                r#"{"type":"user","timestamp":"2026-11-28T10:01:00Z","message":{"role":"user","content":"第二句才是真的"}}"#,
            ],
        );
        let sessions = scan_claude(&dir.join(".claude"));
        assert_eq!(sessions[0].title.as_deref(), Some("第二句才是真的"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_transcript_without_cwd_falls_back_to_the_project_folder_name() {
        let dir = std::env::temp_dir().join(format!("daozai-sessions-fallback-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let file = dir.join(".claude").join("projects").join("D--work-demo").join("s.jsonl");
        write(&file, &[r#"{"type":"user","timestamp":"2026-11-28T10:00:00Z","message":{"role":"user","content":"你好"}}"#]);
        let sessions = scan_claude(&dir.join(".claude"));
        assert_eq!(sessions[0].cwd.as_deref(), Some(r"D:\work\demo"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_codex_rollout_is_read_without_knowing_its_exact_shape() {
        let dir = std::env::temp_dir().join(format!("daozai-sessions-codex-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let file = dir.join(".codex").join("sessions").join("2026").join("11").join("28").join("rollout-1.jsonl");
        write(
            &file,
            &[
                r#"{"type":"message","timestamp":"2026-11-28T10:00:00Z","payload":{"role":"user","content":[{"type":"text","text":"整理一下这个仓库"}]}}"#,
                r#"{"type":"message","timestamp":"2026-11-28T10:02:00Z","payload":{"role":"assistant","content":[{"type":"text","text":"好"}]}}"#,
            ],
        );
        let sessions = scan_codex(&dir.join(".codex"));
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].agent, Agent::Codex);
        assert_eq!(sessions[0].title.as_deref(), Some("整理一下这个仓库"), "实际：{:?}", sessions[0]);
        assert_eq!(sessions[0].entries, 2, "实际：{:?}", sessions[0]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_transcript_is_left_out() {
        let dir = std::env::temp_dir().join(format!("daozai-sessions-empty-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        write(&dir.join(".codex").join("sessions").join("rollout-x.jsonl"), &["not json at all"]);
        assert!(scan_codex(&dir.join(".codex")).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    /// 人工确认用：读本机真实的会话目录，只在明确要求时跑。
    /// `cargo test --lib agent_sessions -- --ignored --nocapture`
    #[test]
    #[ignore = "读本机真实数据，不为 CI 而跑"]
    fn real_sessions_on_this_machine() {
        let sessions = scan();
        println!("找到 {} 个会话", sessions.len());
        for session in sessions.iter().take(10) {
            println!(
                "  {:<12} {:<24} {:<40} {}",
                session.agent.label(),
                session.project().unwrap_or("?"),
                session.title.clone().unwrap_or_default(),
                session.age_label(chrono::Local::now().timestamp())
            );
        }
    }

    #[test]
    fn running_is_decided_by_the_last_two_minutes() {
        let session = Session { agent: Agent::ClaudeCode, id: "s".into(), cwd: None, title: None, last_at: Some(1000), entries: 1 };
        assert!(session.running(1060));
        assert!(!session.running(1200));
        assert_eq!(session.age_label(1000 + 90), "刚刚");
        assert_eq!(session.age_label(1000 + 600), "10 分钟前");
        assert_eq!(session.age_label(1000 + 7200), "2 小时前");
        assert_eq!(session.age_label(1000 + 172_800), "2 天前");
    }

    #[test]
    fn timestamps_are_understood_in_both_shapes() {
        assert_eq!(timestamp(&serde_json::json!({"timestamp":"2026-11-28T10:00:00Z"})), Some(1_795_860_000));
        assert_eq!(timestamp(&serde_json::json!({"time":1_795_860_000})), Some(1_795_860_000));
        assert_eq!(timestamp(&serde_json::json!({"time":1_795_860_000_000i64})), Some(1_795_860_000));
        assert_eq!(timestamp(&serde_json::json!({})), None);
    }

    #[test]
    fn a_project_folder_name_decodes_back_to_a_path() {
        assert_eq!(decode_project_dir("C--Users-admin-Desktop").as_deref(), Some(r"C:\Users\admin\Desktop"));
        assert_eq!(decode_project_dir("weird"), None);
    }
}
