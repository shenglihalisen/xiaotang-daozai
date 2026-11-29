//! 审批卡片和提问卡片的界面。
//!
//! 只负责画面和点击：状态（点了哪个、要不要展开）留在 [`CardState`]，
//! 真正答给 agent 的动作以 [`CardAction`] 交回外面。
//!
//! 视觉：顶部一条暖色带（琥珀圆点 + 「等待审批」），中间是说人话的正文，
//! 命令单独放进灰色等宽块，右下角「拒绝 / 允许一次」。内容多高窗口就多高。

use eframe::egui::{self, Color32, RichText, Vec2};

use super::decision::{Answers, Decision, Kind};
use super::preview::{always_allow_rule, approval_preview, parse_questions, AgentQuestion, ApprovalPreview};
use super::queue::ApprovalRequest;

/// 卡片出现后这么久之内不能点：鼠标或键盘正落在上面时，不该替用户做决定。
pub const ARM_DELAY_SECS: f64 = 0.5;

/// 卡片宽度（窗口宽度，`mod.rs` 用它发 InnerSize）。
pub const CARD_WIDTH: f32 = 460.0;

/// 用户按下的东西。
#[derive(Debug, Clone, PartialEq)]
pub enum CardAction {
    /// 允许 / 拒绝（不带理由）/ 去终端 / 总是允许。
    Decide(Decision),
    /// 拒绝，并给 agent 一句话。
    Deny(Option<String>),
    /// 回答了提问。
    Answer(Answers),
}

/// `card_ui` 的结果：这一帧用户做了什么，以及卡片需要多高。
pub struct CardOutcome {
    pub action: Option<CardAction>,
    pub height: f32,
}

#[derive(Debug, Clone, Default)]
struct Pick {
    labels: Vec<String>,
    text: String,
}

/// 卡片的界面状态，按请求 id 重置。
#[derive(Debug, Default)]
pub struct CardState {
    id: Option<u64>,
    armed_at: Option<f64>,
    expanded: bool,
    deny_open: bool,
    deny_text: String,
    picks: Vec<Pick>,
}

impl CardState {
    /// 换了一张卡片：清掉上一张的展开、拒绝理由和已选项。
    pub fn show(&mut self, id: u64, now: f64) {
        if self.id == Some(id) {
            return;
        }
        self.id = Some(id);
        self.armed_at = Some(now + ARM_DELAY_SECS);
        self.expanded = false;
        self.deny_open = false;
        self.deny_text.clear();
        self.picks.clear();
    }

    fn armed(&self, now: f64) -> bool {
        self.armed_at.is_none_or(|at| now >= at)
    }

    /// 键盘快捷键也走这条：只有卡片已经能点、并且不在输入框里时才算数。
    pub fn armed_now(&self, now: f64) -> bool {
        self.armed(now)
    }
}

/// 一套配色。
struct Palette {
    bg: Color32,
    band: Color32,
    border: Color32,
    accent: Color32,
    dot: Color32,
    text: Color32,
    muted: Color32,
    mono_bg: Color32,
    mono_text: Color32,
    primary_bg: Color32,
    primary_text: Color32,
    secondary_bg: Color32,
    secondary_border: Color32,
    secondary_text: Color32,
}

fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            bg: Color32::from_rgb(27, 28, 31),
            band: Color32::from_rgb(36, 31, 22),
            border: Color32::from_rgb(58, 51, 36),
            accent: Color32::from_rgb(224, 177, 92),
            dot: Color32::from_rgb(224, 169, 74),
            text: Color32::from_rgb(236, 237, 239),
            muted: Color32::from_rgb(154, 160, 166),
            mono_bg: Color32::from_rgb(19, 20, 23),
            mono_text: Color32::from_rgb(228, 230, 234),
            primary_bg: Color32::from_rgb(243, 244, 246),
            primary_text: Color32::from_rgb(20, 21, 26),
            secondary_bg: Color32::from_rgb(35, 36, 40),
            secondary_border: Color32::from_rgb(56, 59, 64),
            secondary_text: Color32::from_rgb(228, 230, 234),
        }
    } else {
        Palette {
            bg: Color32::from_rgb(255, 255, 255),
            band: Color32::from_rgb(253, 246, 231),
            border: Color32::from_rgb(240, 220, 180),
            accent: Color32::from_rgb(169, 114, 26),
            dot: Color32::from_rgb(233, 166, 60),
            text: Color32::from_rgb(31, 35, 40),
            muted: Color32::from_rgb(107, 114, 128),
            mono_bg: Color32::from_rgb(245, 245, 247),
            mono_text: Color32::from_rgb(36, 41, 46),
            primary_bg: Color32::from_rgb(23, 24, 28),
            primary_text: Color32::from_rgb(255, 255, 255),
            secondary_bg: Color32::from_rgb(255, 255, 255),
            secondary_border: Color32::from_rgb(221, 226, 232),
            secondary_text: Color32::from_rgb(43, 47, 54),
        }
    }
}

const RADIUS: u8 = 14;
const BAND_H: f32 = 38.0;

/// 画一张卡片，返回用户这一帧做了什么和卡片高度。
pub fn card_ui(
    ctx: &egui::Context,
    request: &ApprovalRequest,
    queued: usize,
    session_title: Option<&str>,
    dark: bool,
    state: &mut CardState,
) -> CardOutcome {
    let now = ctx.input(|input| input.time);
    state.show(request.id, now);
    let armed = state.armed(now);
    let p = palette(dark);
    let mut action = None;

    let card = egui::Frame::new()
        .fill(p.bg)
        .corner_radius(f32::from(RADIUS))
        .stroke(egui::Stroke::new(1.0, p.border));

    let response = egui::CentralPanel::default().frame(card).show(ctx, |ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 9.0);

        // ── 顶部暖色带：琥珀点 + 「等待审批」 ──────────────────────────────
        egui::Frame::new()
            .fill(p.band)
            .corner_radius(egui::CornerRadius { nw: RADIUS - 1, ne: RADIUS - 1, sw: 0, se: 0 })
            .inner_margin(egui::Margin { left: 16, right: 12, top: 9, bottom: 9 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                    ui.painter().circle_filled(rect.center(), 3.5, p.dot);
                    let label = match request.kind {
                        Kind::Question => "待回答",
                        _ => "等待审批",
                    };
                    ui.label(RichText::new(label).size(12.5).strong().color(p.accent));

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut meta = String::new();
                        if let Some(title) = session_title {
                            meta.push_str(title);
                        } else if let Some(project) = project_of(request) {
                            meta.push_str(project);
                            meta.push_str(" · ");
                        }
                        meta.push_str(request.agent.label());
                        if queued > 0 {
                            meta.push_str(&format!("  +{queued}"));
                        }
                        ui.label(RichText::new(meta).size(11.0).color(p.muted));
                    });
                });
            });

        // ── 正文 ────────────────────────────────────────────────────────
        egui::Frame::new()
            .inner_margin(egui::Margin { left: 16, right: 16, top: 13, bottom: 14 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                match request.kind {
                    Kind::Permission | Kind::DshPermission => {
                        let preview = approval_preview(&request.tool_input);
                        let body = body_text(request, &preview);
                        ui.add(
                            egui::Label::new(RichText::new(body).size(14.0).color(p.text))
                                .wrap()
                                .selectable(true),
                        );
                        ui.add_space(2.0);
                        command_block(ui, &command_text(request, &preview), &mut state.expanded, &p);
                        if state.deny_open {
                            ui.add_space(2.0);
                            ui.add(
                                egui::TextEdit::singleline(&mut state.deny_text)
                                    .hint_text("跟 AI 说一句为什么（可不填）")
                                    .desired_width(f32::INFINITY),
                            );
                        }
                        ui.add_space(6.0);
                        action = permission_buttons(
                            ui,
                            armed,
                            always_allow_rule(request.permission_suggestions.as_ref()).as_deref(),
                            &mut state.deny_open,
                            &mut state.deny_text,
                            &p,
                        );
                    }
                    Kind::Question => {
                        action = question_body(ui, &parse_questions(&request.tool_input), armed, &mut state.picks, &p);
                    }
                }
            });
    });

    let height = response.response.rect.height().max(BAND_H + 60.0);
    CardOutcome { action, height }
}

fn project_of(request: &ApprovalRequest) -> Option<&str> {
    request
        .cwd
        .as_deref()
        .and_then(|cwd| cwd.rsplit(['\\', '/']).find(|part| !part.is_empty()))
        .filter(|part| !part.is_empty())
}

/// 正文那句话：插件给的摘要最优先，其次是 agent 自己写的说明，最后给一句兜底。
fn body_text(request: &ApprovalRequest, preview: &ApprovalPreview) -> String {
    if let Some(summary) = request.summary.as_deref().map(str::trim).filter(|text| !text.is_empty()) {
        return summary.to_string();
    }
    if let Some(note) = preview.note.as_deref().map(str::trim).filter(|text| !text.is_empty()) {
        return note.to_string();
    }
    match request.kind {
        Kind::Question => "AI 想问你一个问题。".to_string(),
        _ => format!("AI 想执行一次「{}」，需要你确认。", tool_label(&request.tool_name)),
    }
}

/// 等宽块里的那行：摘要已经把命令说全了就不重复。
fn command_text(request: &ApprovalRequest, preview: &ApprovalPreview) -> String {
    match request.summary.as_deref().map(str::trim) {
        Some(summary) if summary == preview.text.trim() => String::new(),
        _ => preview.text.clone(),
    }
}

/// 灰色等宽块：点一下展开/收起，长命令内部滚动。
fn command_block(ui: &mut egui::Ui, text: &str, expanded: &mut bool, p: &Palette) {
    if text.trim().is_empty() {
        return;
    }
    let max_height = if *expanded { 260.0 } else { 96.0 };
    let response = egui::Frame::new()
        .fill(p.mono_bg)
        .corner_radius(8.0)
        .inner_margin(egui::Margin { left: 10, right: 10, top: 8, bottom: 8 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt("approval-command")
                .max_height(max_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let mut body = text.to_string();
                    ui.add(
                        egui::TextEdit::multiline(&mut body)
                            .font(egui::FontId::monospace(12.5))
                            .text_color(p.mono_text)
                            .frame(false)
                            .desired_width(f32::INFINITY)
                            .interactive(false),
                    );
                });
        })
        .response;
    let clicked = response.interact(egui::Sense::click());
    if clicked.clicked() {
        *expanded = !*expanded;
    }
    clicked.on_hover_text(if *expanded { "点一下收起" } else { "点一下展开" });
}

/// 主按钮：深底浅字。
fn primary_button(text: &str, enabled: bool, p: &Palette) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).size(13.0).color(p.primary_text))
        .fill(if enabled { p.primary_bg } else { p.primary_bg.gamma_multiply(0.45) })
        .corner_radius(8.0)
        .min_size(Vec2::new(0.0, 34.0))
}

/// 次按钮：浅底细边。
fn secondary_button(text: &str, p: &Palette) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).size(13.0).color(p.secondary_text))
        .fill(p.secondary_bg)
        .stroke(egui::Stroke::new(1.0, p.secondary_border))
        .corner_radius(8.0)
        .min_size(Vec2::new(0.0, 34.0))
}

/// 文字按钮：没有底色，用在「去终端」「总是允许」这类低频动作上。
fn small_button(text: &str, p: &Palette) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).size(12.0).color(p.muted))
        .fill(Color32::TRANSPARENT)
        .stroke(egui::Stroke::NONE)
        .min_size(Vec2::new(0.0, 28.0))
}

fn permission_buttons(
    ui: &mut egui::Ui,
    armed: bool,
    always_rule: Option<&str>,
    deny_open: &mut bool,
    deny_text: &mut String,
    p: &Palette,
) -> Option<CardAction> {
    let mut action = None;
    ui.horizontal(|ui| {
        // 右侧对齐：先加最右的主按钮，再加它左边的次按钮。
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add_enabled(armed, primary_button("允许一次", armed, p)).clicked() {
                action = Some(CardAction::Decide(Decision::Allow));
            }
            if ui
                .add_enabled(armed, secondary_button(if *deny_open { "确认拒绝" } else { "拒绝" }, p))
                .clicked()
            {
                if *deny_open {
                    let text = deny_text.trim();
                    action = Some(CardAction::Deny((!text.is_empty()).then(|| text.to_string())));
                } else {
                    *deny_open = true;
                }
            }
            if let Some(rule) = always_rule {
                if ui
                    .add_enabled(armed, small_button("总是允许", p))
                    .on_hover_text(format!("这一轮会话里都允许 {rule}"))
                    .clicked()
                {
                    action = Some(CardAction::Decide(Decision::AllowAlways));
                }
            }
            if ui
                .add_enabled(armed, small_button("去终端", p))
                .on_hover_text("不在岛上决定，让 AI 自己在终端里问")
                .clicked()
            {
                action = Some(CardAction::Decide(Decision::Terminal));
            }
        });
    });
    action
}

fn question_body(
    ui: &mut egui::Ui,
    questions: &[AgentQuestion],
    armed: bool,
    picks: &mut Vec<Pick>,
    p: &Palette,
) -> Option<CardAction> {
    if questions.is_empty() {
        ui.label(RichText::new("这条提问读不出来，去终端里回答。").size(13.0).color(p.muted));
        return None;
    }
    picks.resize_with(questions.len(), Pick::default);

    let mut auto_submit = false;
    egui::ScrollArea::vertical()
        .id_salt("approval-questions")
        .max_height(300.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for (index, question) in questions.iter().enumerate() {
                let pick = &mut picks[index];
                if !question.header.trim().is_empty() {
                    ui.label(RichText::new(&question.header).size(11.0).color(p.muted));
                }
                ui.label(RichText::new(&question.question).size(14.0).strong().color(p.text));
                ui.add_space(2.0);
                for (label, description) in &question.options {
                    let picked = pick.labels.contains(label);
                    let text = RichText::new(label)
                        .size(13.0)
                        .color(if picked { p.primary_text } else { p.secondary_text });
                    let button = egui::Button::new(text)
                        .fill(if picked { p.primary_bg } else { p.secondary_bg })
                        .stroke(egui::Stroke::new(1.0, p.secondary_border))
                        .corner_radius(8.0)
                        .min_size(Vec2::new(0.0, 32.0));
                    if ui.add(button).on_hover_text(description).clicked() {
                        if question.multi_select {
                            if picked {
                                pick.labels.retain(|item| item != label);
                            } else {
                                pick.labels.push(label.clone());
                            }
                            pick.text.clear();
                        } else {
                            pick.labels = vec![label.clone()];
                            pick.text.clear();
                            // 只有一个单选问题时，点一下就送出去。
                            auto_submit = questions.len() == 1;
                        }
                    }
                    if !description.trim().is_empty() {
                        ui.label(RichText::new(description).size(11.0).color(p.muted));
                    }
                }
                ui.add(
                    egui::TextEdit::singleline(&mut pick.text)
                        .hint_text("或者自己写答案")
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(4.0);
            }
        });

    let answers = answers_for(questions, picks.as_slice());
    let ready = answers.is_some();
    if auto_submit && armed {
        return answers.map(CardAction::Answer);
    }
    let mut action = None;
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add_enabled(armed && ready, primary_button("回答", armed && ready, p))
                .clicked()
            {
                action = answers.clone().map(CardAction::Answer);
            }
            if ui.add_enabled(armed, small_button("去终端", p)).clicked() {
                action = Some(CardAction::Decide(Decision::Terminal));
            }
            if !ready {
                ui.label(RichText::new("每个问题都要有答案").size(11.0).color(p.muted));
            }
        });
    });
    action
}

/// 工具名翻译成人话；不认识的照原样显示。
fn tool_label(tool: &str) -> String {
    match tool {
        "Bash" | "shell" | "exec" => "命令".into(),
        "Edit" | "Write" | "NotebookEdit" => "改文件".into(),
        "Read" => "读文件".into(),
        "WebFetch" | "WebSearch" => "联网".into(),
        "Glob" | "Grep" => "找文件".into(),
        "Task" => "子任务".into(),
        other => other.to_string(),
    }
}

/// 按问题原文收答案：自己写的文字优先于勾选的选项，多个选项用「, 」连起来。
fn answers_for(questions: &[AgentQuestion], picks: &[Pick]) -> Option<Answers> {
    if questions.is_empty() {
        return None;
    }
    let mut answers = Answers::new();
    for (index, question) in questions.iter().enumerate() {
        let pick = picks.get(index);
        let text = pick.map(|pick| pick.text.trim().to_string()).unwrap_or_default();
        let answer = if !text.is_empty() {
            text
        } else {
            pick.map(|pick| pick.labels.join(", ")).unwrap_or_default()
        };
        if answer.is_empty() {
            return None;
        }
        answers.insert(question.question.clone(), answer);
    }
    Some(answers)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question(text: &str, multi: bool) -> AgentQuestion {
        AgentQuestion {
            question: text.into(),
            header: String::new(),
            multi_select: multi,
            options: vec![("a".into(), String::new()), ("b".into(), String::new())],
        }
    }

    #[test]
    fn answers_need_one_per_question() {
        let questions = vec![question("一", false), question("二", false)];
        let picks = vec![Pick { labels: vec!["a".into()], text: String::new() }, Pick::default()];
        assert_eq!(answers_for(&questions, &picks), None, "少一个就不算齐");
        let picks = vec![Pick { labels: vec!["a".into()], text: String::new() }, Pick { labels: vec!["b".into()], text: String::new() }];
        let answers = answers_for(&questions, &picks).expect("齐了");
        assert_eq!(answers["一"], "a");
        assert_eq!(answers["二"], "b");
    }

    #[test]
    fn typed_text_wins_over_picked_options() {
        let questions = vec![question("一", true)];
        let picks = vec![Pick { labels: vec!["a".into(), "b".into()], text: "  自己写  ".into() }];
        assert_eq!(answers_for(&questions, &picks).expect("有答案")["一"], "自己写");
    }

    #[test]
    fn multi_select_labels_are_joined() {
        let questions = vec![question("一", true)];
        let picks = vec![Pick { labels: vec!["a".into(), "b".into()], text: String::new() }];
        assert_eq!(answers_for(&questions, &picks).expect("有答案")["一"], "a, b");
    }

    #[test]
    fn a_new_card_resets_the_previous_one() {
        let mut state = CardState::default();
        state.show(1, 0.0);
        state.expanded = true;
        state.deny_open = true;
        state.deny_text = "不行".into();
        assert!(!state.armed_now(0.1), "刚出现时不能点");
        assert!(state.armed_now(1.0));
        state.show(2, 2.0);
        assert!(!state.expanded && !state.deny_open && state.deny_text.is_empty());
        assert!(!state.armed_now(2.1));
    }
}
