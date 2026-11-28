//! 把审批钩子装进 Claude Code 和 Codex，以及卸掉它们。
//!
//! 只动自己写的那几条：用户自己的钩子原样保留。Claude Code 支持 HTTP 钩子，
//! 直接把请求挂到端点上；Codex 没有 HTTP 钩子，所以放一个 PowerShell 转发脚本。
//!
//! 卸载的依据是签名：Claude 那边看 `X-Daozai-Hook` 头，Codex 那边看脚本路径里带 `daozai-agent-`。
//! 这样即使用户改过设置文件，我们也只摘掉自己的。

use serde_json::{json, Map, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

use super::config::ApprovalConfig;

/// 我们的钩子签名。出现在 Claude 的请求头里和 Codex 的脚本路径里。
pub(crate) const HOOK_SIGNATURE: &str = "daozai-agent-";
const APPROVAL_SCRIPT_FILE_NAME: &str = "daozai-agent-approval.ps1";
const CLAUDE_MARKER_HEADER: &str = "X-Daozai-Hook";
const CODEX_BLOCK_BEGIN: &str = "# BEGIN Daozai Agent Approval";
const CODEX_BLOCK_END: &str = "# END Daozai Agent Approval";
/// 岛仔最多等 120 秒；钩子要等得更久，这样岛仔总会先把手上的请求交回去。
const HOOK_TIMEOUT_SECONDS: i64 = 150;
/// 这些事件之后会话已经往前走了，说明等它的卡片是在终端里被回答的。
const ACTIVITY_EVENTS: [&str; 6] = [
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionDenied",
    "Stop",
    "SubagentStop",
    "UserPromptSubmit",
];

/// 装了什么、跳过了什么。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct InstallReport {
    /// 装好了的 agent 名。
    pub installed: Vec<String>,
    /// 没装成的原因，逐条给用户看。
    pub problems: Vec<String>,
}

/// 端点地址：装进钩子里的东西。和 `super::Endpoint` 是同一个东西，这里只借来看。
type Endpoint = super::Endpoint;

fn url(endpoint: &Endpoint, path: &str) -> String {
    format!("http://127.0.0.1:{}{path}", endpoint.port)
}

fn claude_settings_path() -> PathBuf {
    if let Ok(path) = std::env::var("DAOZAI_CLAUDE_SETTINGS") {
        return PathBuf::from(path);
    }
    home().join(".claude").join("settings.json")
}

fn codex_config_path() -> PathBuf {
    if let Ok(path) = std::env::var("DAOZAI_CODEX_CONFIG") {
        return PathBuf::from(path);
    }
    home().join(".codex").join("config.toml")
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default())
}

/// 脚本和配置副本放这里：`<配置目录>/scripts`。
pub(crate) fn script_dir() -> PathBuf {
    crate::model::config_dir().join("scripts")
}

fn approval_script_path() -> PathBuf {
    script_dir().join(APPROVAL_SCRIPT_FILE_NAME)
}

/// 装上两个 agent 的钩子。任何一边失败都不影响另一边，失败原因进 `problems`。
pub fn install(endpoint: &Endpoint, config: &ApprovalConfig) -> InstallReport {
    let mut report = InstallReport::default();
    if let Err(error) = write_scripts(config) {
        report.problems.push(format!("写转发脚本失败：{error}"));
        return report;
    }
    match install_claude(endpoint) {
        Ok(()) => report.installed.push("Claude Code".into()),
        Err(error) => report.problems.push(format!("Claude Code：{error}")),
    }
    match install_codex() {
        Ok(()) => report.installed.push("Codex".into()),
        Err(error) => report.problems.push(format!("Codex：{error}")),
    }
    report
}

/// 摘掉两边的钩子。设置文件不存在时不算失败。
pub fn uninstall() -> InstallReport {
    let mut report = InstallReport::default();
    match remove_claude() {
        Ok(()) => report.installed.push("Claude Code".into()),
        Err(error) => report.problems.push(format!("Claude Code：{error}")),
    }
    match remove_codex() {
        Ok(()) => report.installed.push("Codex".into()),
        Err(error) => report.problems.push(format!("Codex：{error}")),
    }
    report
}

/// 现在是不是装着（以 Claude 的设置文件为准）。
pub fn installed() -> bool {
    fs::read_to_string(claude_settings_path())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .is_some_and(|config| config_has_signature(&config))
}

fn config_has_signature(config: &Value) -> bool {
    fn walk(value: &Value) -> bool {
        match value {
            Value::String(text) => text.contains(HOOK_SIGNATURE),
            Value::Array(items) => items.iter().any(walk),
            Value::Object(map) => map.values().any(walk),
            _ => false,
        }
    }
    walk(config)
}

/// 转发脚本和它的配置副本。脚本每次运行都读旁边的 `agent-approval.json`，
/// 所以换了端口不用重装。
fn write_scripts(config: &ApprovalConfig) -> Result<(), String> {
    let dir = script_dir();
    fs::create_dir_all(&dir).map_err(|error| format!("{}：{error}", dir.display()))?;
    let script = approval_script_path();
    fs::write(&script, APPROVAL_SCRIPT).map_err(|error| format!("{}：{error}", script.display()))?;
    let config_path = dir.join(super::config::CONFIG_FILE_NAME);
    let text = serde_json::to_string_pretty(config).map_err(|error| error.to_string())?;
    fs::write(&config_path, text).map_err(|error| format!("{}：{error}", config_path.display()))
}

fn install_claude(endpoint: &Endpoint) -> Result<(), String> {
    let path = claude_settings_path();
    let mut config = match fs::read_to_string(&path) {
        Ok(content) if !content.trim().is_empty() => serde_json::from_str::<Value>(&content)
            .map_err(|error| format!("settings.json 不是合法 JSON：{error}"))?,
        _ => json!({}),
    };
    let Some(root) = config.as_object_mut() else {
        return Err("settings.json 的最外层必须是对象。".into());
    };
    let hooks = root.entry("hooks").or_insert_with(|| Value::Object(Map::new()));
    if !hooks.is_object() {
        *hooks = Value::Object(Map::new());
    }
    let hooks = hooks.as_object_mut().ok_or("hooks 必须是对象。")?;

    let entries: Vec<(&'static str, Value)> = {
        let mut entries = vec![
            ("PermissionRequest", http_hook(&url(endpoint, "/claude/permission-request"), &endpoint.token, "approval")),
        ];
        let mut question = http_hook(&url(endpoint, super::decision::QUESTION_PATH), &endpoint.token, "question");
        if let Value::Object(object) = &mut question {
            object.insert("matcher".to_string(), Value::String("AskUserQuestion".to_string()));
        }
        entries.push(("PreToolUse", question));
        for event in ACTIVITY_EVENTS {
            entries.push((event, activity_hook(&url(endpoint, super::decision::ACTIVITY_PATH), &endpoint.token)));
        }
        entries
    };
    install_events(hooks, entries);

    let text = serde_json::to_string_pretty(&config).map_err(|error| error.to_string())?;
    write_atomic(&path, &text)
}

fn remove_claude() -> Result<(), String> {
    let path = claude_settings_path();
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(_) => return Ok(()),
    };
    if text.trim().is_empty() {
        return Ok(());
    }
    let mut config: Value = serde_json::from_str(&text).map_err(|error| format!("settings.json 不是合法 JSON：{error}"))?;
    let Some(root) = config.as_object_mut() else {
        return Ok(());
    };
    let Some(Value::Object(hooks)) = root.get_mut("hooks") else {
        return Ok(());
    };
    let names: Vec<String> = hooks.keys().cloned().collect();
    for name in names {
        let kept = unmanaged_entries(hooks, &name);
        if kept.is_empty() {
            hooks.remove(&name);
        } else {
            hooks.insert(name, Value::Array(kept));
        }
    }
    if hooks.is_empty() {
        root.remove("hooks");
    }
    let text = serde_json::to_string_pretty(&config).map_err(|error| error.to_string())?;
    write_atomic(&path, &text)
}

/// HTTP 钩子：它把请求挂在岛仔这里，等用户回答。
fn http_hook(url: &str, token: &str, marker: &str) -> Value {
    json!({
        "hooks": [{
            "type": "http",
            "url": url,
            "headers": {
                "Authorization": format!("Bearer {token}"),
                CLAUDE_MARKER_HEADER: format!("{HOOK_SIGNATURE}{marker}"),
            },
            "timeout": HOOK_TIMEOUT_SECONDS,
        }]
    })
}

/// 活动钩子：后台跑，把钩子的 stdin 原样 POST 给岛仔，什么都不打印。
/// 用 curl.exe 而不是 HTTP 钩子：它每次工具调用后都跑，而岛仔关着时 Windows
/// 要花两秒才拒绝本机连接，Claude Code 会干等。
fn activity_hook(url: &str, token: &str) -> Value {
    let args = [
        "-s".to_string(),
        "-o".to_string(),
        "NUL".to_string(),
        "--connect-timeout".to_string(),
        "1".to_string(),
        "-m".to_string(),
        "5".to_string(),
        "-H".to_string(),
        format!("Authorization: Bearer {token}"),
        "-H".to_string(),
        "Content-Type: application/json".to_string(),
        "-H".to_string(),
        format!("{CLAUDE_MARKER_HEADER}: {HOOK_SIGNATURE}activity"),
        "--data-binary".to_string(),
        "@-".to_string(),
        url.to_string(),
    ];
    let mut entry = json!({
        "hooks": [{ "type": "command", "command": "curl.exe", "args": args, "timeout": 10 }]
    });
    if let Some(hook) = entry["hooks"][0].as_object_mut() {
        hook.insert("async".to_string(), Value::Bool(true));
    }
    entry
}

/// 把 `entries` 挂到各事件下，先摘掉自己旧的。每个事件只清一次，
/// 所以同一个事件下的两条（如 PermissionRequest 的状态钩子与审批钩子）能共存。
fn install_events(hooks: &mut Map<String, Value>, entries: Vec<(&'static str, Value)>) {
    let mut cleared: Vec<&str> = Vec::new();
    for (event, entry) in entries {
        if !cleared.contains(&event) {
            cleared.push(event);
            let kept = unmanaged_entries(hooks, event);
            hooks.insert(event.to_string(), Value::Array(kept));
        }
        if let Some(Value::Array(list)) = hooks.get_mut(event) {
            list.push(entry);
        }
    }
    // 这次没写、但里面还有我们旧钩子的事件：一并清掉，空了就整个删掉。
    let others: Vec<String> = hooks.keys().filter(|name| !cleared.contains(&name.as_str())).cloned().collect();
    for event in others {
        let has_ours = matches!(hooks.get(&event), Some(Value::Array(list)) if list.iter().any(contains_signature));
        if !has_ours {
            continue;
        }
        let kept = unmanaged_entries(hooks, &event);
        if kept.is_empty() {
            hooks.remove(&event);
        } else {
            hooks.insert(event, Value::Array(kept));
        }
    }
}

/// 用户自己的条目，从 `hooks` 里取出来（顺手摘掉我们的钩子）。
fn unmanaged_entries(hooks: &mut Map<String, Value>, event: &str) -> Vec<Value> {
    hooks
        .remove(event)
        .and_then(|value| match value {
            Value::Array(entries) => Some(entries),
            _ => None,
        })
        .unwrap_or_default()
        .into_iter()
        .filter_map(strip_managed)
        .collect()
}

fn strip_managed(mut entry: Value) -> Option<Value> {
    let Value::Object(object) = &mut entry else {
        return Some(entry);
    };
    let Some(Value::Array(hooks)) = object.get_mut("hooks") else {
        return Some(entry);
    };
    hooks.retain(|hook| !contains_signature(hook));
    (!hooks.is_empty()).then_some(entry)
}

fn contains_signature(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains(HOOK_SIGNATURE),
        Value::Array(items) => items.iter().any(contains_signature),
        Value::Object(map) => map.values().any(contains_signature),
        _ => false,
    }
}

fn install_codex() -> Result<(), String> {
    let path = codex_config_path();
    let content = fs::read_to_string(&path).unwrap_or_default();
    let kept = remove_codex_block(&content);
    let block = codex_block();
    let mut next = kept.trim_end().to_string();
    if !next.is_empty() {
        next.push_str("\n\n");
    }
    next.push_str(&block);
    write_atomic(&path, &next)
}

fn remove_codex() -> Result<(), String> {
    let path = codex_config_path();
    let Ok(content) = fs::read_to_string(&path) else {
        return Ok(());
    };
    let kept = remove_codex_block(&content);
    if kept == content {
        return Ok(());
    }
    write_atomic(&path, kept.trim_end())
}

fn codex_block() -> String {
    let script = approval_script_path();
    let command = format!(
        "powershell.exe -NoProfile -ExecutionPolicy Bypass -File \"{}\" codex permission",
        script.to_string_lossy()
    );
    let quoted = toml_string(&command);
    format!(
        "{CODEX_BLOCK_BEGIN}\n\
         [[hooks.PermissionRequest]]\n\
         [[hooks.PermissionRequest.hooks]]\n\
         type = \"command\"\n\
         command = {quoted}\n\
         command_windows = {quoted}\n\
         timeout = {HOOK_TIMEOUT_SECONDS}\n\
         \n\
         {CODEX_BLOCK_END}"
    )
}

fn remove_codex_block(content: &str) -> String {
    let mut remaining = content;
    let mut out = String::new();
    while let Some(start) = remaining.find(CODEX_BLOCK_BEGIN) {
        out.push_str(&remaining[..start]);
        let after = &remaining[start..];
        let Some(end) = after.find(CODEX_BLOCK_END) else {
            // 只有开头没有结尾：整段都不要了。
            remaining = "";
            break;
        };
        remaining = &after[end + CODEX_BLOCK_END.len()..];
        if let Some(stripped) = remaining.strip_prefix("\r\n") {
            remaining = stripped;
        } else if let Some(stripped) = remaining.strip_prefix('\n') {
            remaining = stripped;
        }
    }
    out.push_str(remaining);
    out
}

fn toml_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("{}：{error}", parent.display()))?;
    }
    crate::model::atomic_write(path, text.as_bytes()).map_err(|error| format!("{}：{error}", path.display()))
}

/// Codex 的转发脚本：把钩子输入转给岛仔的审批端点，把它的话原样打回去
/// （已经是 Codex 认的格式）。岛仔没开、审批关着、请求被交还（`{}`）或者任何一步失败时，
/// 它什么都不打印，Codex 照常在终端里问。
const APPROVAL_SCRIPT: &str = r#"# Daozai agent approval forwarder for Codex.
# Codex has no HTTP hooks, so this reads the hook input from stdin and posts it to
# Daozai's approval endpoint, then prints the answer. The address and token are read
# from agent-approval.json next to this script on every run, so a new port needs no reinstall.
$ErrorActionPreference = 'Stop'
try {
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    $body = (New-Object System.IO.StreamReader([Console]::OpenStandardInput(), $utf8)).ReadToEnd()
    $config = Get-Content -Raw -Encoding UTF8 -LiteralPath (Join-Path $PSScriptRoot 'agent-approval.json') | ConvertFrom-Json
    $port = [int]$config.port

    # Windows takes about 2 s to give up on a refused local connection; a running app
    # accepts at once, so a short probe keeps Codex from waiting while Daozai is closed.
    $probe = New-Object System.Net.Sockets.TcpClient
    $connected = $probe.ConnectAsync('127.0.0.1', $port).Wait(300)
    $probe.Close()
    if (-not $connected) { exit 0 }

    [System.Net.ServicePointManager]::Expect100Continue = $false
    $request = [System.Net.HttpWebRequest]::Create("http://127.0.0.1:$port/codex/permission-request")
    $request.Method = 'POST'
    $request.Proxy = $null
    $request.ContentType = 'application/json'
    $request.Headers.Add('Authorization', "Bearer $($config.token)")
    $request.Timeout = 140000
    $request.ReadWriteTimeout = 140000
    $bytes = $utf8.GetBytes($body)
    $request.ContentLength = $bytes.Length
    $stream = $request.GetRequestStream()
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Close()

    $response = $request.GetResponse()
    $answer = (New-Object System.IO.StreamReader($response.GetResponseStream(), $utf8)).ReadToEnd().Trim()
    $response.Close()
    if ($answer -and $answer -ne '{}') {
        $out = [Console]::OpenStandardOutput()
        $data = $utf8.GetBytes($answer)
        $out.Write($data, 0, $data.Length)
        $out.Flush()
    }
} catch {
    # No decision: Codex shows its own prompt.
}
exit 0
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("daozai-hooks-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("建测试目录");
        dir
    }

    #[test]
    fn install_keeps_the_users_own_hooks_and_is_idempotent() {
        let dir = temp("claude");
        let path = dir.join("settings.json");
        fs::write(
            &path,
            r#"{"hooks":{"PermissionRequest":[{"hooks":[{"type":"command","command":"my-hook"}]}],"Stop":[{"hooks":[{"type":"command","command":"other"}]}]},"theme":"dark"}"#,
        )
        .expect("写设置");
        std::env::set_var("DAOZAI_CLAUDE_SETTINGS", &path);

        let endpoint = Endpoint { port: 47833, token: "t".into() };
        install_claude(&endpoint).expect("装钩子");
        install_claude(&endpoint).expect("再装一次");

        let config: Value = serde_json::from_str(&fs::read_to_string(&path).expect("读设置")).expect("JSON");
        assert_eq!(config["theme"], "dark", "别的设置不动");
        let permission = config["hooks"]["PermissionRequest"].as_array().expect("数组");
        assert_eq!(permission.len(), 2, "用户的钩子加我们的审批钩子，不重复");
        assert_eq!(permission[0]["hooks"][0]["command"], "my-hook");
        assert_eq!(permission[1]["hooks"][0]["type"], "http");
        assert_eq!(permission[1]["hooks"][0]["url"], "http://127.0.0.1:47833/claude/permission-request");
        assert_eq!(permission[1]["hooks"][0]["timeout"], json!(HOOK_TIMEOUT_SECONDS));
        assert_eq!(permission[1]["hooks"][0]["headers"]["Authorization"], "Bearer t");

        let pre = config["hooks"]["PreToolUse"].as_array().expect("数组");
        assert_eq!(pre[0]["matcher"], "AskUserQuestion");
        for event in ACTIVITY_EVENTS {
            let list = config["hooks"][event].as_array().unwrap_or_else(|| panic!("{event} 没装"));
            let hook = &list.last().expect("有钩子")["hooks"][0];
            assert_eq!(hook["command"], "curl.exe");
            assert_eq!(hook["async"], true);
            assert!(hook["args"].as_array().expect("参数").contains(&json!("@-")));
        }
        assert!(installed(), "签名写入后应报告已安装");

        remove_claude().expect("卸钩子");
        let config: Value = serde_json::from_str(&fs::read_to_string(&path).expect("读设置")).expect("JSON");
        assert_eq!(config["hooks"]["PermissionRequest"].as_array().expect("数组").len(), 1);
        assert!(config["hooks"].get("PreToolUse").is_none(), "空事件被删掉");
        assert_eq!(config["hooks"]["Stop"].as_array().expect("数组").len(), 1, "用户自己的 Stop 钩子留着");
        assert!(!installed());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn codex_block_replaces_itself_and_leaves_the_rest_alone() {
        let dir = temp("codex");
        let path = dir.join("config.toml");
        fs::write(&path, "model = \"gpt-5\"\n").expect("写配置");
        std::env::set_var("DAOZAI_CODEX_CONFIG", &path);

        install_codex().expect("装钩子");
        install_codex().expect("再装一次");
        let text = fs::read_to_string(&path).expect("读配置");
        assert_eq!(text.matches(CODEX_BLOCK_BEGIN).count(), 1, "不重复");
        assert!(text.starts_with("model = \"gpt-5\""));
        assert!(text.contains("[[hooks.PermissionRequest]]"));
        assert!(text.contains("daozai-agent-approval.ps1"));

        remove_codex().expect("卸钩子");
        assert_eq!(fs::read_to_string(&path).expect("读配置").trim_end(), "model = \"gpt-5\"");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_dangling_begin_marker_is_dropped() {
        let content = "a = 1\n# BEGIN Daozai Agent Approval\n[[hooks.PermissionRequest]]\n";
        assert_eq!(remove_codex_block(content).trim_end(), "a = 1");
    }

    #[test]
    fn the_forwarder_script_never_prints_on_failure() {
        assert!(APPROVAL_SCRIPT.contains("catch {\n    # No decision"));
        assert!(APPROVAL_SCRIPT.contains("agent-approval.json"));
        assert!(APPROVAL_SCRIPT.contains("/codex/permission-request"));
    }
}
