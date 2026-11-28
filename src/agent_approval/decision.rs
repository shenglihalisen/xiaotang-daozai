//! 钩子发来什么，岛上每个选择回什么。
//!
//! `PermissionRequest` 用于审批；Claude Code 的 `PreToolUse`（matcher 为 `AskUserQuestion`）
//! 用于回答提问。回给 Claude Code 的格式照它官方钩子约定；Codex 的命令钩子原样把同一份输出读走。

use serde_json::{json, Map, Value};

/// 请求来自哪个 agent。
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

/// 岛上被要求做的事：批准一个调用，或回答一个问题。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Permission,
    Question,
}

/// Claude Code 的 `PreToolUse`（AskUserQuestion）钩子往哪发。
pub(crate) const QUESTION_PATH: &str = "/claude/ask-user-question";
/// Claude Code 的活动钩子（`PostToolUse`、`Stop` 等）往哪发：会话往前走了，
/// 说明它等的那张卡片已经在终端里被回答掉了。
pub(crate) const ACTIVITY_PATH: &str = "/claude/activity";

/// 一个端点路径对应哪个 agent、哪种请求。
pub(crate) fn route(path: &str) -> Option<(Agent, Kind)> {
    match path {
        "/claude/permission-request" => Some((Agent::ClaudeCode, Kind::Permission)),
        "/codex/permission-request" => Some((Agent::Codex, Kind::Permission)),
        QUESTION_PATH => Some((Agent::ClaudeCode, Kind::Question)),
        _ => None,
    }
}

impl Agent {
    /// 每个 agent 的审批钩子路径。
    pub(crate) fn path(self) -> &'static str {
        match self {
            Self::ClaudeCode => "/claude/permission-request",
            Self::Codex => "/codex/permission-request",
        }
    }
}

/// 钩子输入里岛上要显示、要用来回答的那部分。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HookInput {
    pub session_id: String,
    pub cwd: Option<String>,
    pub tool_name: String,
    pub tool_input: Value,
    /// Claude Code 给这次调用建议的「总是允许」规则，「总是允许」时原样回传。
    pub permission_suggestions: Option<Value>,
    /// 发问的子 agent；主 agent 为 None。
    pub agent_id: Option<String>,
}

impl HookInput {
    pub(crate) fn parse(body: &[u8]) -> Result<Self, &'static str> {
        let input: Value = serde_json::from_slice(body).map_err(|_| "请求体不是 JSON。")?;
        let text = |key: &str| text_field(&input, key);
        Ok(Self {
            session_id: text("session_id").ok_or("缺少 session_id。")?,
            cwd: text("cwd"),
            tool_name: text("tool_name").ok_or("缺少 tool_name。")?,
            tool_input: input["tool_input"].clone(),
            permission_suggestions: Some(input["permission_suggestions"].clone())
                .filter(|value| !value.is_null()),
            agent_id: text("agent_id"),
        })
    }

    /// Claude Code 的 AskUserQuestion，走它的 PreToolUse 钩子回答。
    pub(crate) fn is_question(&self) -> bool {
        self.tool_name == "AskUserQuestion"
    }
}

fn text_field(input: &Value, key: &str) -> Option<String> {
    input[key]
        .as_str()
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// 会话在发问之后做了什么，说明它的请求已经在别处（终端里）被回答了。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Activity {
    pub session_id: String,
    /// 事件涉及的子 agent；主 agent 为 None。
    pub agent_id: Option<String>,
    pub settled: Settled,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Settled {
    /// 一个工具调用跑完、失败或被拒（`PostToolUse` / `PostToolUseFailure` / `PermissionDenied`）：
    /// 为那次调用而等的那张卡片结束了。
    ToolCall { tool_name: String, tool_input: Value },
    /// 这一轮结束或来了新提示（`Stop` / `SubagentStop` / `UserPromptSubmit`）：
    /// 那个 agent 名下再没有等待中的请求。
    Turn,
}

impl Activity {
    /// 对等待中的请求没有意义的事件返回 None。
    pub(crate) fn parse(body: &[u8]) -> Result<Option<Self>, &'static str> {
        let input: Value = serde_json::from_slice(body).map_err(|_| "请求体不是 JSON。")?;
        let session_id = text_field(&input, "session_id").ok_or("缺少 session_id。")?;
        let agent_id = text_field(&input, "agent_id");
        let settled = match input["hook_event_name"].as_str().unwrap_or_default() {
            "PostToolUse" | "PostToolUseFailure" | "PermissionDenied" => Settled::ToolCall {
                tool_name: text_field(&input, "tool_name").ok_or("缺少 tool_name。")?,
                tool_input: input["tool_input"].clone(),
            },
            "Stop" | "UserPromptSubmit" => {
                return Ok(Some(Self { session_id, agent_id: None, settled: Settled::Turn }))
            }
            // 没有 agent_id 的 SubagentStop 说不清是谁的请求结束了。
            "SubagentStop" if agent_id.is_some() => Settled::Turn,
            _ => return Ok(None),
        };
        Ok(Some(Self { session_id, agent_id, settled }))
    }
}

/// 用户在岛上做的选择。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny,
    /// 允许，并且这一轮会话里同类调用都允许（Claude Code）。
    AllowAlways,
    /// 交还给 agent：让它自己在终端里弹审批提示。
    Terminal,
    /// 回答提问，答案随决定一起给出。
    Answer,
}

impl Decision {
    /// `kind` 这种请求接不接受这个决定：提问只能被回答或交还。
    pub(crate) fn fits(self, kind: Kind) -> bool {
        match kind {
            Kind::Permission => self != Self::Answer,
            Kind::Question => matches!(self, Self::Answer | Self::Terminal),
        }
    }
}

/// 一个提问的答案，按问题原文索引：选项的 label，多个用「, 」连起来，也可以是自由文本。
pub type Answers = std::collections::BTreeMap<String, String>;

const DEFAULT_DENY_MESSAGE: &str = "在岛仔里拒绝了";

/// 钩子的回答。`{}` 表示把决定权交回 agent，它接着在终端里问。
pub(crate) fn hook_response(
    decision: Option<Decision>,
    message: Option<&str>,
    suggestions: Option<&Value>,
) -> String {
    let decision = match decision {
        None | Some(Decision::Terminal | Decision::Answer) => return "{}".to_string(),
        Some(Decision::Allow) => json!({ "behavior": "allow" }),
        Some(Decision::AllowAlways) => match suggestions.and_then(session_only) {
            Some(rules) => json!({ "behavior": "allow", "updatedPermissions": rules }),
            None => json!({ "behavior": "allow" }),
        },
        Some(Decision::Deny) => json!({
            "behavior": "deny",
            "message": message.map(str::trim).filter(|text| !text.is_empty()).unwrap_or(DEFAULT_DENY_MESSAGE),
        }),
    };
    json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": decision } })
        .to_string()
}

/// `PreToolUse` 对提问的回答：工具带着 `answers` 继续跑，终端不再弹提示。
/// 没有答案时返回 `{}`，让终端照常问。
pub(crate) fn question_response(answers: Option<&Answers>, tool_input: &Value) -> String {
    let Some(answers) = answers.filter(|answers| !answers.is_empty()) else {
        return "{}".to_string();
    };
    let mut input = tool_input.as_object().cloned().unwrap_or_default();
    input.insert("answers".into(), json!(answers));
    json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "allow",
            "updatedInput": input,
        }
    })
    .to_string()
}

/// 建议的规则，每条都只在这一轮会话里有效，不写进设置文件。
fn session_only(suggestions: &Value) -> Option<Value> {
    let rules: Vec<Value> = suggestions
        .as_array()?
        .iter()
        .filter_map(Value::as_object)
        .map(|rule| {
            let mut rule: Map<String, Value> = rule.clone();
            rule.insert("destination".into(), Value::from("session"));
            Value::Object(rule)
        })
        .collect();
    (!rules.is_empty()).then_some(Value::Array(rules))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hand_back_answers_with_an_empty_object() {
        assert_eq!(hook_response(None, None, None), "{}");
        assert_eq!(hook_response(Some(Decision::Terminal), None, None), "{}");
        assert_eq!(hook_response(Some(Decision::Answer), None, None), "{}");
    }

    #[test]
    fn allow_and_deny_use_claude_codes_shape() {
        let allow: Value = serde_json::from_str(&hook_response(Some(Decision::Allow), None, None)).expect("JSON");
        assert_eq!(allow["hookSpecificOutput"]["hookEventName"], "PermissionRequest");
        assert_eq!(allow["hookSpecificOutput"]["decision"]["behavior"], "allow");

        let deny: Value = serde_json::from_str(&hook_response(Some(Decision::Deny), Some("   "), None)).expect("JSON");
        assert_eq!(deny["hookSpecificOutput"]["decision"]["behavior"], "deny");
        assert_eq!(deny["hookSpecificOutput"]["decision"]["message"], DEFAULT_DENY_MESSAGE);

        let deny: Value = serde_json::from_str(&hook_response(Some(Decision::Deny), Some("不跑这个"), None)).expect("JSON");
        assert_eq!(deny["hookSpecificOutput"]["decision"]["message"], "不跑这个");
    }

    #[test]
    fn allow_always_sends_the_suggested_rules_for_this_session_only() {
        let suggestions = json!([{ "type": "addRules", "rules": [{ "toolName": "Bash" }], "behavior": "allow", "destination": "localSettings" }]);
        let answer: Value = serde_json::from_str(&hook_response(Some(Decision::AllowAlways), None, Some(&suggestions))).expect("JSON");
        let rule = &answer["hookSpecificOutput"]["decision"]["updatedPermissions"][0];
        assert_eq!(rule["destination"], "session", "不写进用户的设置文件");
        assert_eq!(rule["rules"][0]["toolName"], "Bash");

        // 没有建议时退化成普通允许，而不是报错。
        let answer: Value = serde_json::from_str(&hook_response(Some(Decision::AllowAlways), None, None)).expect("JSON");
        assert_eq!(answer["hookSpecificOutput"]["decision"]["behavior"], "allow");
        assert!(answer["hookSpecificOutput"]["decision"].get("updatedPermissions").is_none());
    }

    #[test]
    fn a_question_answer_goes_into_the_tool_input() {
        let mut answers = Answers::new();
        answers.insert("用哪个分支？".into(), "main".into());
        let tool_input = json!({ "questions": [{ "question": "用哪个分支？" }] });
        let answer: Value = serde_json::from_str(&question_response(Some(&answers), &tool_input)).expect("JSON");
        let output = &answer["hookSpecificOutput"];
        assert_eq!(output["permissionDecision"], "allow");
        assert_eq!(output["updatedInput"]["answers"]["用哪个分支？"], "main");
        assert!(output["updatedInput"]["questions"].is_array(), "原有输入保留");
        assert_eq!(question_response(None, &tool_input), "{}");
    }

    #[test]
    fn every_path_routes_and_an_unknown_one_does_not() {
        assert_eq!(route("/claude/permission-request"), Some((Agent::ClaudeCode, Kind::Permission)));
        assert_eq!(route("/codex/permission-request"), Some((Agent::Codex, Kind::Permission)));
        assert_eq!(route(QUESTION_PATH), Some((Agent::ClaudeCode, Kind::Question)));
        assert_eq!(route(ACTIVITY_PATH), None);
        assert_eq!(route("/claude/nope"), None);
    }

    #[test]
    fn only_the_matching_decision_fits_a_request() {
        assert!(Decision::Allow.fits(Kind::Permission));
        assert!(!Decision::Answer.fits(Kind::Permission));
        assert!(Decision::Answer.fits(Kind::Question));
        assert!(Decision::Terminal.fits(Kind::Question));
        assert!(!Decision::Allow.fits(Kind::Question));
    }

    #[test]
    fn activity_parses_only_events_that_settle_something() {
        let turn = Activity::parse(
            br#"{"hook_event_name":"Stop","session_id":"s"}"#,
        )
        .expect("解析")
        .expect("有事件");
        assert_eq!(turn.settled, Settled::Turn);

        let call = Activity::parse(
            br#"{"hook_event_name":"PostToolUse","session_id":"s","tool_name":"Bash","tool_input":{"command":"ls"}}"#,
        )
        .expect("解析")
        .expect("有事件");
        assert_eq!(
            call.settled,
            Settled::ToolCall { tool_name: "Bash".into(), tool_input: json!({ "command": "ls" }) }
        );

        // 没有 agent_id 的 SubagentStop 说不清是谁，直接忽略。
        assert!(Activity::parse(br#"{"hook_event_name":"SubagentStop","session_id":"s"}"#).expect("解析").is_none());
        // 无关事件。
        assert!(Activity::parse(br#"{"hook_event_name":"SessionStart","session_id":"s"}"#).expect("解析").is_none());
    }
}
