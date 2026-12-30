//! AI 分栏的轻量 UI 状态与文本工具。
//!
//! 旧的自研 6-agent 后端（小 agent CLI 轮询 / Claude / Codex / Pi / DSH / OpenCode）
//! 已移除：当前 AI 由 `src/dsh_sdk.rs` 的独立 `daozai-sdk` 内核驱动，界面见
//! `src/office/tabs.rs::draw_ai_native`。背景见仓库根 `HANDOFF.md`。

pub const PERMISSION_NAMES: [&str; 3] = ["完全权限", "只读", "逐次确认"];

#[derive(Default)]
pub struct State {
    pub input: String,
    pub permission: usize,
    /// DSH 同款页签：0=对话，1=轨迹。
    pub ui_tab: usize,
    /// ＋ 菜单是否展开。
    pub menu_open: bool,
    /// 当前 turn 开始时刻，用来显示真实耗时；不 running 时清空。
    pub turn_started: Option<std::time::Instant>,
    /// 对话滚动：用户是否向上翻过（false = 自动贴底跟随新消息）。
    pub scrolled_up: bool,
    /// 上一帧的 office.first，用来识别用户滚动方向。
    pub last_first: usize,
}

pub fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max { text.to_string() } else { text.chars().take(max).collect::<String>() + "…" }
}

/// 把一段回复压成单行短句，供对话轨迹显示。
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
}
