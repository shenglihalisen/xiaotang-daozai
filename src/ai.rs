//! 岛仔 AI 对话框的会话状态与后端桥接（工作台 →「AI 助手」）。
//!
//! 小 agent（0）走 OpenAI 兼容的 `/chat/completions`，配置放 `%APPDATA%\Daozai\ai.json`
//! （base_url / model / api_key，也可用环境变量 DAOZAI_AI_* 覆盖）。
//! 其余几项是本地 agent 的一次性命令行调用：Claude Code / Codex / OpenCode 用本机
//! npm 安装的真实可执行文件；Pi / DSH 先按 PATH 里的 `pi` / `dsh` 找，找不到就回报错。
//! 网络和子进程都放到后台线程，UI 线程只轮询结果。

use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

pub const AGENT_NAMES: [&str; 6] = ["小 agent", "Claude", "Codex", "Pi", "DSH", "OpenCode"];
pub const MODEL_NAMES: [&str; 3] = ["DeepSeek V4.1 Flash", "GLM-5.3", "Kimi K2.6"];
/// 界面上「模型 ▼」对应的网关 model id（Magpie 路由组）。
pub const MODEL_IDS: [&str; 3] = ["auto/deepseek-v4.1-flash", "auto/glm-5.3", "auto/kimi-k2.6"];
pub const PERMISSION_NAMES: [&str; 3] = ["完全权限", "只读", "逐次确认"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role { User, Assistant, Error }

#[derive(Clone, Debug)]
pub struct Msg { pub role: Role, pub text: String }

#[derive(Default)]
pub struct State {
    pub input: String,
    pub messages: Vec<Msg>,
    pub busy: bool,
    rx: Option<Receiver<Result<String, String>>>,
    pub permission: usize,
    pub model_idx: usize,
    pub skill_on: bool,
    /// DSH 同款页签：0=对话，1=轨迹。
    pub ui_tab: usize,
    pub attach: Vec<String>,
    pub workspace: String,
    /// ＋ 菜单是否展开；目标 goal / 计划 plan 的状态。
    pub menu_open: bool,
    pub goal: String,
    pub plan_mode: bool,
}

impl State {
    pub fn poll(&mut self) {
        let Some(rx) = &self.rx else { return };
        match rx.try_recv() {
            Ok(result) => {
                self.rx = None;
                self.busy = false;
                match result {
                    Ok(text) => self.messages.push(Msg { role: Role::Assistant, text }),
                    Err(err) => self.messages.push(Msg { role: Role::Error, text: err }),
                }
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.rx = None;
                self.busy = false;
                self.messages.push(Msg { role: Role::Error, text: "后台任务意外结束。".into() });
            }
        }
    }

    /// 发一条消息给选中的 agent（不阻塞 UI）。
    pub fn send(&mut self, agent: usize) {
        if self.busy { return; }
        let text = self.input.trim().to_string();
        if text.is_empty() { return; }
        let mut prompt = text.clone();
        if !self.attach.is_empty() {
            prompt.push_str("\n\n[附件: ");
            prompt.push_str(&self.attach.join(", "));
            prompt.push(']');
        }
        self.input.clear();
        self.messages.push(Msg { role: Role::User, text });
        self.busy = true;
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let model = MODEL_IDS[self.model_idx % MODEL_IDS.len()].to_string();
        std::thread::spawn(move || {
            let _ = tx.send(run_agent(agent, &prompt, &model));
        });
    }

    pub fn new_chat(&mut self) {
        self.messages.clear();
        self.input.clear();
        self.attach.clear();
        self.goal.clear();
        self.plan_mode = false;
        self.menu_open = false;
        // 丢弃正在跑的旧会话：旧线程的 send 会失败（接收端已丢），不会污染新对话。
        self.rx = None;
        self.busy = false;
    }
}

fn run_agent(agent: usize, prompt: &str, model: &str) -> Result<String, String> {
    match agent {
        0 => small_agent(prompt, model),
        1 => {
            let exe = npm_path(r"node_modules\@anthropic-ai\claude-code\bin\claude.exe");
            let program = if exe.is_file() { exe.to_string_lossy().into_owned() } else { "claude".into() };
            run_program(&program, &["-p".to_string(), prompt.to_string()])
        }
        2 => {
            let script = npm_path(r"node_modules\@openai\codex\bin\codex.js");
            let node = PathBuf::from(r"C:\Program Files\nodejs\node.exe");
            let program = if node.is_file() { node.to_string_lossy().into_owned() } else { "node".into() };
            let mut args = Vec::new();
            if script.is_file() { args.push(script.to_string_lossy().into_owned()); }
            args.push("exec".into());
            args.push(prompt.to_string());
            run_program(&program, &args)
        }
        3 => run_program("pi", &["-p".to_string(), prompt.to_string()]),
        4 => run_program("dsh", &["-p".to_string(), prompt.to_string()]),
        5 => {
            let exe = npm_path(r"node_modules\opencode-ai\bin\opencode.exe");
            let program = if exe.is_file() { exe.to_string_lossy().into_owned() } else { "opencode".into() };
            run_program(&program, &["run".to_string(), prompt.to_string()])
        }
        _ => Err("未知的 agent。".into()),
    }
}

fn npm_path(rel: &str) -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default().join("npm").join(rel)
}

fn run_program(program: &str, args: &[String]) -> Result<String, String> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let output = cmd.output().map_err(|e| format!("无法启动 {program}：{e}"))?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        let detail = if stderr.trim().is_empty() { text.trim().to_string() } else { stderr.trim().to_string() };
        return Err(format!("{program} 失败（{}）：{}", output.status, clip(&detail, 500)));
    }
    if text.trim().is_empty() { text = stderr.into_owned(); }
    Ok(clip(text.trim(), 4000))
}

pub fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max { text.to_string() } else { text.chars().take(max).collect::<String>() + "…" }
}

#[derive(Debug, Deserialize)]
struct FileConfig {
    base_url: Option<String>,
    model: Option<String>,
    api_key: Option<String>,
}

/// 小 agent：OpenAI 兼容的 chat/completions，一次一问一答。
fn small_agent(prompt: &str, model_override: &str) -> Result<String, String> {
    let mut base = "https://api.deepseek.com".to_string();
    let mut model = "deepseek-chat".to_string();
    let mut key = String::new();
    if let Some(dir) = std::env::var_os("APPDATA").map(PathBuf::from) {
        let path = dir.join("Daozai").join("ai.json");
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str::<FileConfig>(&text) {
                if let Some(v) = cfg.base_url { if !v.trim().is_empty() { base = v; } }
                if let Some(v) = cfg.model { if !v.trim().is_empty() { model = v; } }
                if let Some(v) = cfg.api_key { key = v; }
            }
        }
    }
    if let Ok(v) = std::env::var("DAOZAI_AI_BASE_URL") { if !v.trim().is_empty() { base = v; } }
    if let Ok(v) = std::env::var("DAOZAI_AI_MODEL") { if !v.trim().is_empty() { model = v; } }
    if let Ok(v) = std::env::var("DAOZAI_AI_API_KEY") { if !v.trim().is_empty() { key = v; } }
    if !model_override.trim().is_empty() { model = model_override.trim().to_string(); }
    if key.trim().is_empty() {
        return Err("小 agent 还没配 API：在 %APPDATA%\\Daozai\\ai.json 填 {\"base_url\":\"https://api.deepseek.com\",\"model\":\"deepseek-chat\",\"api_key\":\"…\"}，或设 DAOZAI_AI_API_KEY。".into());
    }
    let base = base.trim_end_matches('/');
    let url = if base.ends_with("/chat/completions") { base.to_string() }
        else if base.ends_with("/v1") { format!("{base}/chat/completions") }
        else { format!("{base}/v1/chat/completions") };
    let body = json!({
        "model": model,
        "stream": false,
        "messages": [
            {"role": "system", "content": "你是岛仔的小助手，只做待办、日程、找文件、专注计时这类小活。回答简短，用中文。"},
            {"role": "user", "content": prompt}
        ]
    });
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(60)).build();
    let resp = agent.post(&url)
        .set("Content-Type", "application/json")
        .set("Authorization", &format!("Bearer {}", key.trim()))
        .send_string(&body.to_string());
    let response = match resp {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let text = r.into_string().unwrap_or_default();
            return Err(format!("API 返回 {code}：{}", clip(text.trim(), 300)));
        }
        Err(e) => return Err(format!("请求小 agent API 失败：{e}")),
    };
    let text = response.into_string().map_err(|e| format!("读取 API 响应失败：{e}"))?;
    let value: Value = serde_json::from_str(&text).map_err(|_| format!("API 返回的不是 JSON：{}", clip(text.trim(), 200)))?;
    value["choices"][0]["message"]["content"].as_str().map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty()).ok_or_else(|| format!("API 没有返回内容：{}", clip(text.trim(), 300)))
}

/// 把一段回复压成单行短句，供对话气泡显示。
pub fn one_line(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    clip(&flat, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_collapses_whitespace_and_clips() {
        assert_eq!(one_line("a\n  b\tc", 10), "a b c");
        assert!(one_line("一二三四五", 3).ends_with('…'));
    }

    #[test]
    fn state_send_needs_text_and_new_chat_clears() {
        let mut state = State::default();
        state.input = "  ".into();
        state.send(0);
        assert!(state.messages.is_empty() && !state.busy);
        state.messages.push(Msg { role: Role::User, text: "x".into() });
        state.input = "hi".into();
        state.new_chat();
        assert!(state.messages.is_empty() && state.input.is_empty());
    }
}
