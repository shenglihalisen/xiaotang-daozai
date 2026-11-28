//! 卡片上显示什么：从工具调用里挑出那条命令、那个文件、那个地址；以及提问卡片要显示的问题。

use serde_json::Value;

/// 一张卡片显示的工具调用内容。
#[derive(Debug, Clone, PartialEq)]
pub struct ApprovalPreview {
    /// command / file / url / input，决定预览行的排版。
    pub kind: PreviewKind,
    pub text: String,
    /// agent 自己给的一句话说明（Bash 的 `description`）。
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewKind {
    Command,
    File,
    Url,
    Input,
}

/// 原样显示的输入最多这么长；剩下的在 agent 的终端里。
const MAX_INPUT_CHARS: usize = 600;

const FILE_KEYS: [&str; 3] = ["file_path", "notebook_path", "path"];

fn text_of(value: &Value) -> Option<String> {
    value.as_str().map(str::to_string).filter(|value| !value.trim().is_empty())
}

/// Codex 把命令发成参数数组，Claude Code 发成一个字符串。
fn command_text(value: &Value) -> Option<String> {
    if let Some(parts) = value.as_array() {
        let parts: Vec<&str> = parts.iter().filter_map(Value::as_str).collect();
        return (!parts.is_empty()).then(|| parts.join(" "));
    }
    text_of(value)
}

pub fn approval_preview(tool_input: &Value) -> ApprovalPreview {
    let empty = Value::Object(Default::default());
    let input = tool_input.as_object().map(|_| tool_input).unwrap_or(&empty);
    let note = input.get("description").and_then(text_of);

    let command = input.get("command").and_then(command_text).or_else(|| input.get("cmd").and_then(command_text));
    if let Some(command) = command {
        return ApprovalPreview { kind: PreviewKind::Command, text: command, note };
    }
    for key in FILE_KEYS {
        if let Some(file) = input.get(key).and_then(text_of) {
            return ApprovalPreview { kind: PreviewKind::File, text: file, note };
        }
    }
    if let Some(url) = input.get("url").and_then(text_of).or_else(|| input.get("query").and_then(text_of)) {
        return ApprovalPreview { kind: PreviewKind::Url, text: url, note };
    }
    let raw = tool_input.to_string();
    let text = if raw.chars().count() > MAX_INPUT_CHARS {
        let mut short: String = raw.chars().take(MAX_INPUT_CHARS).collect();
        short.push('…');
        short
    } else {
        raw
    };
    ApprovalPreview { kind: PreviewKind::Input, text, note }
}

/// 「总是允许」会加的那条规则，照 Claude Code 的写法（`Bash(npm test:*)`），
/// 取自第一条 `addRules` 建议；没有建议时返回 None，卡片就不显示这个按钮。
pub fn always_allow_rule(suggestions: Option<&Value>) -> Option<String> {
    for suggestion in suggestions?.as_array()? {
        if suggestion.get("type").and_then(Value::as_str) != Some("addRules") {
            continue;
        }
        let rule = suggestion.get("rules")?.as_array()?.first()?;
        let tool = rule.get("toolName").and_then(Value::as_str)?;
        return Some(match rule.get("ruleContent").and_then(Value::as_str) {
            Some(content) if !content.trim().is_empty() => format!("{tool}({content})"),
            _ => tool.to_string(),
        });
    }
    None
}

/// Claude Code 的 AskUserQuestion 里的一条问题，按卡片显示的样子。
#[derive(Debug, Clone, PartialEq)]
pub struct AgentQuestion {
    pub question: String,
    /// 问题上方的小标签（如「喝什么」），可能为空。
    pub header: String,
    pub multi_select: bool,
    /// (选项名, 说明)。
    pub options: Vec<(String, String)>,
}

/// AskUserQuestion 输入里的问题；没有问题原文的丢掉。
pub fn parse_questions(tool_input: &Value) -> Vec<AgentQuestion> {
    let Some(items) = tool_input.get("questions").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let question = item.get("question").and_then(Value::as_str).map(str::trim)?.to_string();
            if question.is_empty() {
                return None;
            }
            let options = item
                .get("options")
                .and_then(Value::as_array)
                .map(|options| {
                    options
                        .iter()
                        .filter_map(|option| {
                            let label = option.get("label").and_then(Value::as_str).map(str::trim)?;
                            if label.is_empty() {
                                return None;
                            }
                            let description = option
                                .get("description")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string();
                            Some((label.to_string(), description))
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(AgentQuestion {
                question,
                header: item.get("header").and_then(Value::as_str).unwrap_or_default().to_string(),
                multi_select: item.get("multiSelect").and_then(Value::as_bool).unwrap_or(false),
                options,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_command_is_shown_as_one_line() {
        let preview = approval_preview(&json!({ "command": "npm test", "description": "跑测试" }));
        assert_eq!(preview.kind, PreviewKind::Command);
        assert_eq!(preview.text, "npm test");
        assert_eq!(preview.note.as_deref(), Some("跑测试"));
    }

    #[test]
    fn codex_sends_a_command_as_an_array() {
        let preview = approval_preview(&json!({ "command": ["powershell", "-c", "ls"] }));
        assert_eq!(preview.text, "powershell -c ls");
    }

    #[test]
    fn a_file_and_a_url_are_recognized() {
        assert_eq!(approval_preview(&json!({ "file_path": "C:\\a.txt" })).kind, PreviewKind::File);
        assert_eq!(approval_preview(&json!({ "notebook_path": "b.ipynb" })).kind, PreviewKind::File);
        assert_eq!(approval_preview(&json!({ "url": "https://example.com" })).kind, PreviewKind::Url);
    }

    #[test]
    fn anything_else_falls_back_to_json() {
        let preview = approval_preview(&json!({ "weird": 1 }));
        assert_eq!(preview.kind, PreviewKind::Input);
        assert!(preview.text.contains("\"weird\""));
    }

    #[test]
    fn a_long_input_is_cut() {
        let long = "x".repeat(MAX_INPUT_CHARS + 50);
        let preview = approval_preview(&json!({ "blob": long }));
        assert!(preview.text.chars().count() <= MAX_INPUT_CHARS + 1);
        assert!(preview.text.ends_with('…'));
    }

    #[test]
    fn the_always_rule_comes_from_the_first_add_rules_suggestion() {
        let suggestions = json!([
            { "type": "other" },
            { "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": "npm test:*" }] },
        ]);
        assert_eq!(always_allow_rule(Some(&suggestions)).as_deref(), Some("Bash(npm test:*)"));
        assert_eq!(always_allow_rule(Some(&json!([{ "type": "addRules", "rules": [{ "toolName": "Edit" }] }]))).as_deref(), Some("Edit"));
        assert_eq!(always_allow_rule(None), None);
        assert_eq!(always_allow_rule(Some(&json!([]))), None);
    }

    #[test]
    fn questions_with_their_options_are_parsed() {
        let input = json!({ "questions": [
            { "question": "用哪个分支？", "header": "分支", "multiSelect": false,
              "options": [{ "label": "main", "description": "主线" }, { "label": "" }] },
            { "question": "  " },
        ]});
        let questions = parse_questions(&input);
        assert_eq!(questions.len(), 1, "空问题被丢掉");
        assert_eq!(questions[0].question, "用哪个分支？");
        assert_eq!(questions[0].header, "分支");
        assert_eq!(questions[0].options.len(), 1, "空选项被丢掉");
        assert_eq!(questions[0].options[0], ("main".to_string(), "主线".to_string()));
    }

    #[test]
    fn a_permission_request_has_no_questions() {
        assert!(parse_questions(&json!({ "command": "ls" })).is_empty());
    }
}
