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
    Dsh,
}

impl Agent {
    pub fn label(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Dsh => "DSH",
        }
    }
}

/// 岛上被要求做的事：批准一个调用，或回答一个问题。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Permission,
    Question,
    /// DSH 插件发来的审批：请求体与回答都是中性的 `decision`，不是 Claude Code 的钩子格式。
    DshPermission,
    /// DSH 插件发来的提问：内部复用提问卡片，回答是 `{"answers":{…}}`。
    DshQuestion,
}

/// Claude Code 的 `PreToolUse`（AskUserQuestion）钩子往哪发。
pub(crate) const QUESTION_PATH: &str = "/claude/ask-user-question";
/// Claude Code 的活动钩子（`PostToolUse`、`Stop` 等）往哪发：会话往前走了，
/// 说明它等的那张卡片已经在终端里被回答掉了。
pub(crate) const ACTIVITY_PATH: &str = "/claude/activity";
/// DSH 插件可选上报的活动事件：会话往前走了，把等着的卡片收掉。
pub(crate) const DSH_ACTIVITY_PATH: &str = "/dsh/activity";
/// 异步模式的结果查询：插件 POST `{"id":N}`，拿 `{"pending":true}` 或 `{"decision":"…"}`。
pub(crate) const DSH_RESULT_PATH: &str = "/dsh/permission-result";
/// DSH 插件的提问：DSH 问「选 A 还是 B」，用户在岛上或表上选。
pub(crate) const DSH_QUESTION_PATH: &str = "/dsh/question";

/// 一个端点路径对应哪个 agent、哪种请求。
pub(crate) fn route(path: &str) -> Option<(Agent, Kind)> {
    match path {
        "/claude/permission-request" => Some((Agent::ClaudeCode, Kind::Permission)),
        "/codex/permission-request" => Some((Agent::Codex, Kind::Permission)),
        "/dsh/permission-request" => Some((Agent::Dsh, Kind::DshPermission)),
        QUESTION_PATH => Some((Agent::ClaudeCode, Kind::Question)),
        DSH_QUESTION_PATH => Some((Agent::Dsh, Kind::DshQuestion)),
        _ => None,
    }
}

impl Agent {
    /// 每个 agent 的审批钩子路径。
    pub(crate) fn path(self) -> &'static str {
        match self {
            Self::ClaudeCode => "/claude/permission-request",
            Self::Codex => "/codex/permission-request",
            Self::Dsh => "/dsh/permission-request",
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
    /// 插件自己给的一句话摘要，有就优先显示（DSH 才有）。
    pub summary: Option<String>,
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
            summary: None,
        })
    }

    /// DSH 插件的请求体：camelCase，字段见 `docs/dsh-plugin-contract.md`。
    /// 第三个返回值是「异步模式」：宿主不允许插件挂住时，插件用 `mode: "async"`，
    /// 立刻拿到 id，之后再轮询结果。
    pub(crate) fn parse_dsh(body: &[u8]) -> Result<(Self, u32, bool, Option<Value>), &'static str> {
        let input: Value = serde_json::from_slice(body).map_err(|_| "请求体不是 JSON。")?;
        let version = input.get("apiVersion").and_then(Value::as_u64).unwrap_or(0);
        let text = |key: &str| input.get(key).and_then(Value::as_str).filter(|value| !value.is_empty()).map(str::to_string);
        let parsed = Self {
            session_id: text("sessionId").ok_or("缺少 sessionId。")?,
            cwd: text("cwd"),
            tool_name: text("toolName").ok_or("缺少 toolName。")?,
            tool_input: input.get("toolInput").cloned().unwrap_or(Value::Null),
            permission_suggestions: input.get("suggestions").cloned().filter(|value| !value.is_null()),
            agent_id: None,
            summary: text("summary"),
        };
        let suggestions = parsed.permission_suggestions.clone();
        let asynchronous = input.get("mode").and_then(Value::as_str) == Some("async");
        Ok((parsed, u32::try_from(version).unwrap_or(0), asynchronous, suggestions))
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
            Kind::Permission | Kind::DshPermission => self != Self::Answer,
            Kind::Question | Kind::DshQuestion => matches!(self, Self::Answer | Self::Terminal),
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

/// DSH 插件的回答：中性 `decision`，由插件翻译成 DSH 自己的审批结果。
/// `terminal` 表示这次岛上没参与，插件必须回落到 DSH 原生审批。
/// DSH 插件的提问：`{apiVersion, sessionId, cwd?, questions:[{header,question,options,multiSelect}]}`。
/// 内部转成 Claude 的 `toolInput.questions` 形状，复用同一张提问卡片。
pub(crate) fn parse_dsh_question(body: &[u8]) -> Result<(HookInput, u32), &'static str> {
    let input: Value = serde_json::from_slice(body).map_err(|_| "请求体不是 JSON。")?;
    let version = input.get("apiVersion").and_then(Value::as_u64).unwrap_or(0);
    let text = |key: &str| input.get(key).and_then(Value::as_str).filter(|value| !value.is_empty()).map(str::to_string);
    let questions = input.get("questions").and_then(Value::as_array).cloned().ok_or("缺少 questions。")?;
    if questions.is_empty() {
        return Err("questions 不能为空。");
    }
    // 选项允许写成纯字符串，卡片层要的是 {label, description}。
    let normalized: Vec<Value> = questions
        .into_iter()
        .map(|question| {
            let options = question
                .get("options")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .map(|option| match option {
                            Value::String(label) => json!({ "label": label, "description": "" }),
                            other => other.clone(),
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            json!({
                "header": question.get("header").and_then(Value::as_str).unwrap_or_default(),
                "question": question.get("question").and_then(Value::as_str).unwrap_or_default(),
                "multiSelect": question.get("multiSelect").and_then(Value::as_bool).unwrap_or(false),
                "options": options,
            })
        })
        .collect();
    let parsed = HookInput {
        session_id: text("sessionId").ok_or("缺少 sessionId。")?,
        cwd: text("cwd"),
        tool_name: "AskUserQuestion".to_string(),
        tool_input: json!({ "questions": normalized }),
        permission_suggestions: None,
        agent_id: None,
        summary: text("summary"),
    };
    Ok((parsed, u32::try_from(version).unwrap_or(0)))
}

/// DSH 提问的回答：`{"answers":{问题:答案}}`；没答（超时/去终端）回 `{"terminal":true}`。
pub(crate) fn dsh_answer_response(answers: Option<&Answers>) -> String {
    match answers.filter(|answers| !answers.is_empty()) {
        Some(answers) => json!({ "answers": answers }).to_string(),
        None => json!({ "terminal": true }).to_string(),
    }
}

pub(crate) fn dsh_response(decision: Option<Decision>, message: Option<&str>, suggestions: Option<&Value>) -> String {
    let decision = match decision {
        None | Some(Decision::Terminal | Decision::Answer) => "terminal",
        Some(Decision::Allow) => "allow",
        Some(Decision::Deny) => "deny",
        Some(Decision::AllowAlways) => "allowAlways",
    };
    let mut body = json!({ "decision": decision });
    if decision == "deny" {
        if let Some(message) = message.map(str::trim).filter(|text| !text.is_empty()) {
            body["message"] = Value::from(message);
        }
    }
    if decision == "allowAlways" {
        if let Some(suggestions) = suggestions.filter(|value| value.as_array().is_some_and(|list| !list.is_empty())) {
            body["suggestions"] = suggestions.clone();
        }
    }
    body.to_string()
}

/// 异步创建的回答：立刻给 id，卡片照常显示。
pub(crate) fn dsh_queued(id: u64) -> String {
    json!({ "id": id, "pending": true }).to_string()
}

/// 异步轮询：还没决定就 `pending`，决定了给中性 decision。
pub(crate) fn dsh_result(decision: Option<Decision>, message: Option<&str>, suggestions: Option<&Value>) -> String {
    match decision {
        Some(decision) => dsh_response(Some(decision), message, suggestions),
        None => json!({ "pending": true }).to_string(),
    }
}

/// DSH 的活动事件：`{"sessionId":"…","settled":"turn"}` 或 `{"settled":"toolCall","toolName":…,"toolInput":…}`。
pub(crate) fn parse_dsh_activity(body: &[u8]) -> Result<Option<Activity>, &'static str> {
    let input: Value = serde_json::from_slice(body).map_err(|_| "请求体不是 JSON。")?;
    let Some(session_id) = text_field(&input, "sessionId") else { return Ok(None) };
    let settled = match input.get("settled").and_then(Value::as_str) {
        Some("turn") => Settled::Turn,
        Some("toolCall") => Settled::ToolCall {
            tool_name: text_field(&input, "toolName").ok_or("缺少 toolName。")?,
            tool_input: input.get("toolInput").cloned().unwrap_or(Value::Null),
        },
        _ => return Ok(None),
    };
    Ok(Some(Activity { session_id, agent_id: None, settled }))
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
    fn a_dsh_request_is_parsed_from_camel_case() {
        // 路径用正斜杠，避免测试自己陷进转义里。
        let body = r#"{"apiVersion":1,"sessionId":"ses_1","cwd":"D:/work/demo","toolName":"shell",
            "toolInput":{"command":"npm test"},"summary":"跑测试","suggestions":["shell:npm test:*"]}"#;
        let (input, version, asynchronous, suggestions) = HookInput::parse_dsh(body.as_bytes()).expect("解析");
        assert!(!asynchronous, "默认是同步模式");
        assert_eq!(version, 1);
        assert_eq!(input.session_id, "ses_1");
        assert_eq!(input.tool_name, "shell");
        assert_eq!(input.cwd.as_deref(), Some("D:/work/demo"));
        assert_eq!(input.tool_input["command"], "npm test");
        assert_eq!(input.summary.as_deref(), Some("跑测试"));
        assert_eq!(suggestions.unwrap()[0], "shell:npm test:*");
    }

    #[test]
    fn a_dsh_request_can_ask_for_async_mode() {
        let body = br#"{"apiVersion":1,"mode":"async","sessionId":"s","toolName":"shell"}"#;
        let (_, version, asynchronous, _) = HookInput::parse_dsh(body).expect("解析");
        assert_eq!(version, 1);
        assert!(asynchronous);
        // 异步创建立刻给 id，轮询还没决定时给 pending。
        let queued: Value = serde_json::from_str(&dsh_queued(7)).expect("JSON");
        assert_eq!(queued["id"], 7);
        assert_eq!(queued["pending"], true);
        let waiting: Value = serde_json::from_str(&dsh_result(None, None, None)).expect("JSON");
        assert_eq!(waiting["pending"], true);
        let decided: Value = serde_json::from_str(&dsh_result(Some(Decision::Allow), None, None)).expect("JSON");
        assert_eq!(decided["decision"], "allow");
    }

    #[test]
    fn a_dsh_request_needs_its_session_and_tool() {
        assert!(HookInput::parse_dsh(br#"{"apiVersion":1,"toolName":"shell"}"#).is_err());
        assert!(HookInput::parse_dsh(br#"{"apiVersion":1,"sessionId":"s"}"#).is_err());
    }

    #[test]
    fn dsh_answers_are_neutral_decisions() {
        assert_eq!(dsh_response(Some(Decision::Allow), None, None), r#"{"decision":"allow"}"#);
        assert_eq!(dsh_response(None, None, None), r#"{"decision":"terminal"}"#);
        assert_eq!(dsh_response(Some(Decision::Answer), None, None), r#"{"decision":"terminal"}"#);

        let deny: Value = serde_json::from_str(&dsh_response(Some(Decision::Deny), Some("不跑"), None)).expect("JSON");
        assert_eq!(deny["decision"], "deny");
        assert_eq!(deny["message"], "不跑");

        let suggestions = json!(["shell:npm test:*"]);
        let always: Value = serde_json::from_str(&dsh_response(Some(Decision::AllowAlways), None, Some(&suggestions))).expect("JSON");
        assert_eq!(always["decision"], "allowAlways");
        assert_eq!(always["suggestions"][0], "shell:npm test:*", "规则原样回传");

        // 没有规则时退化成普通允许，但仍是明确的值。
        let always: Value = serde_json::from_str(&dsh_response(Some(Decision::AllowAlways), None, None)).expect("JSON");
        assert_eq!(always["decision"], "allowAlways");
        assert!(always.get("suggestions").is_none());
    }

    #[test]
    fn a_dsh_question_is_parsed_into_the_shared_shape() {
        let body = r#"{"apiVersion":1,"sessionId":"s","questions":[
            {"header":"部署","question":"用哪种方式？","options":["直接覆盖","先备份"],"multiSelect":false},
            {"header":"范围","question":"影响哪些？","options":[{"label":"桌面","description":"只改桌面"}],"multiSelect":true}]}"#;
        let (input, version) = parse_dsh_question(body.as_bytes()).expect("解析");
        assert_eq!(version, 1);
        assert_eq!(input.session_id, "s");
        assert_eq!(input.tool_name, "AskUserQuestion");
        let questions = super::super::preview::parse_questions(&input.tool_input);
        assert_eq!(questions.len(), 2);
        assert_eq!(questions[0].question, "用哪种方式？");
        assert_eq!(questions[0].options[0].0, "直接覆盖", "纯字符串选项要补成 label");
        assert!(questions[1].multi_select);
        assert_eq!(questions[1].options[0].1, "只改桌面");
    }

    #[test]
    fn a_dsh_question_needs_questions_and_a_session() {
        assert!(parse_dsh_question(br#"{"apiVersion":1,"sessionId":"s"}"#).is_err());
        assert!(parse_dsh_question(br#"{"apiVersion":1,"sessionId":"s","questions":[]}"#).is_err());
        assert!(parse_dsh_question(br#"{"apiVersion":1,"questions":[{"question":"q"}]}"#).is_err());
    }

    #[test]
    fn dsh_answers_are_neutral_or_terminal() {
        let mut answers = Answers::new();
        answers.insert("用哪种方式？".into(), "先备份".into());
        let body: Value = serde_json::from_str(&dsh_answer_response(Some(&answers))).expect("JSON");
        assert_eq!(body["answers"]["用哪种方式？"], "先备份");
        let terminal: Value = serde_json::from_str(&dsh_answer_response(None)).expect("JSON");
        assert_eq!(terminal["terminal"], true);
    }

    #[test]
    fn dsh_activity_is_parsed_in_its_own_shape() {
        let turn = parse_dsh_activity(br#"{"sessionId":"s","settled":"turn"}"#).expect("解析").expect("有事件");
        assert_eq!(turn.settled, Settled::Turn);
        let call = parse_dsh_activity(br#"{"sessionId":"s","settled":"toolCall","toolName":"shell","toolInput":{"command":"ls"}}"#)
            .expect("解析")
            .expect("有事件");
        assert_eq!(call.settled, Settled::ToolCall { tool_name: "shell".into(), tool_input: json!({"command":"ls"}) });
        assert!(parse_dsh_activity(br#"{"sessionId":"s","settled":"other"}"#).expect("解析").is_none());
    }

    #[test]
    fn every_path_routes_and_an_unknown_one_does_not() {
        assert_eq!(route("/claude/permission-request"), Some((Agent::ClaudeCode, Kind::Permission)));
        assert_eq!(route("/codex/permission-request"), Some((Agent::Codex, Kind::Permission)));
        assert_eq!(route(QUESTION_PATH), Some((Agent::ClaudeCode, Kind::Question)));
        assert_eq!(route("/dsh/permission-request"), Some((Agent::Dsh, Kind::DshPermission)));
        assert_eq!(route(DSH_QUESTION_PATH), Some((Agent::Dsh, Kind::DshQuestion)));
        assert_eq!(route(ACTIVITY_PATH), None);
        assert_eq!(route(DSH_ACTIVITY_PATH), None);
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
