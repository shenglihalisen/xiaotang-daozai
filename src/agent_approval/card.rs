//! 审批卡片和提问卡片的界面。
//!
//! 尺寸与配色照搬 DSH 自己的审批卡片（`packages/client/ui-approval` 的
//! `ApprovalPanel.module.css` 与 `ui-primitives` 的 `Button.module.css`）：
//!
//! | 部件 | DSH 的写法 | 这里 |
//! | --- | --- | --- |
//! | 卡片 | `radius-xl` 20px、1px `state-warn-secondary`、`shadow-lv2` | 同 |
//! | 顶带 | `padding 10/16`、13px/18、`state-warn-tertiary` 底、`state-warn-primary` 字 | 同 |
//! | 状态点 | 10px 占位、6px 实心圆 | 同 |
//! | 正文 | `padding 12/16/0`、行间距 6 | 同 |
//! | 标题 | 15px/500/24、`label-primary` | 同 |
//! | 说明 | 13px/20、`label-secondary` | 同 |
//! | 命令 | 等宽 13px/20、`label-tertiary`、**无底色** | 同 |
//! | 按钮行 | `padding 14/16`、间距 8、右对齐 | 同 |
//! | 按钮 | 36 高、radius 12、14px；primary 深底、outline 细边 | 同 |
//!
//! 色值取自 `ui-theme/src/styles/design-platform.css` 的静态色板。

use eframe::egui::{self, Color32, RichText, Vec2};

use super::decision::{Answers, Decision, Kind};
use super::preview::{always_allow_rule, approval_preview, parse_questions, AgentQuestion, ApprovalPreview};
use super::queue::ApprovalRequest;

/// 卡片出现后这么久之内不能点：鼠标或键盘正落在上面时，不该替用户做决定。
pub const ARM_DELAY_SECS: f64 = 0.5;

/// 卡片宽度（窗口宽度，`mod.rs` 用它发 InnerSize）。
pub const CARD_WIDTH: f32 = 520.0;

/// 用户按下的东西。
#[derive(Debug, Clone, PartialEq)]
pub enum CardAction {
    /// 允许 / 拒绝（不带理由）/ 去终端 / 始终允许。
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
    /// 说明那一段（13px 灰字）是否点开了。
    note_open: bool,
    deny_open: bool,
    deny_text: String,
    picks: Vec<Pick>,
    /// 提问卡现在停在第几题（一页一题）。
    page: usize,
    /// 提问卡是否收起到只剩标题行。
    minimized: bool,
    /// 答完了、停在「确认一下」那一页。
    review: bool,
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
        self.note_open = false;
        self.deny_open = false;
        self.deny_text.clear();
        self.picks.clear();
        self.page = 0;
        self.minimized = false;
        self.review = false;
    }

    fn armed(&self, now: f64) -> bool {
        self.armed_at.is_none_or(|at| now >= at)
    }

    /// 键盘快捷键也走这条：只有卡片已经能点、并且不在输入框里时才算数。
    pub fn armed_now(&self, now: f64) -> bool {
        self.armed(now)
    }
}

// ── DSH 的静态色板（light / dark 共用基色，别名指向不同）────────────────
const AMBER_100: [u8; 3] = [254, 245, 231];
const AMBER_400: [u8; 3] = [247, 173, 49];
const AMBER_500: [u8; 3] = [245, 158, 11];
const AMBER_900: [u8; 3] = [39, 36, 31];
const NEUTRAL_00: [u8; 3] = [255, 255, 255];
const NEUTRAL_50: [u8; 3] = [249, 250, 251];
const NEUTRAL_300: [u8; 3] = [207, 211, 214];
const NEUTRAL_400: [u8; 3] = [173, 178, 184];
const NEUTRAL_600: [u8; 3] = [129, 133, 140];
const NEUTRAL_700: [u8; 3] = [97, 102, 107];
const NEUTRAL_850: [u8; 3] = [44, 44, 46];
const NEUTRAL_1000: [u8; 3] = [15, 17, 21];

fn rgb(color: [u8; 3]) -> Color32 {
    Color32::from_rgb(color[0], color[1], color[2])
}

/// 一套配色。
struct Palette {
    /// 卡片底色：`specific-input-major`。
    bg: Color32,
    /// 顶带底色：`state-warn-tertiary`。
    band: Color32,
    /// 卡片描边：`state-warn-secondary`。
    border: Color32,
    /// 顶带文字：`state-warn-primary`。
    accent: Color32,
    dot: Color32,
    /// `label-primary`。
    text: Color32,
    /// `label-secondary`。
    secondary: Color32,
    /// `label-tertiary`。
    tertiary: Color32,
    primary_bg: Color32,
    primary_text: Color32,
    outline_border: Color32,
    outline_text: Color32,
    /// `interactive-bg-hover`：选项行选中/悬停的底色。
    hover_bg: Color32,
    /// `border-l2`：选中行的描边。
    line_border: Color32,
    /// `bg-module-platform`：序号/勾选框的底色。
    indicator_bg: Color32,
}

fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            bg: rgb(NEUTRAL_850),
            band: rgb(AMBER_900),
            border: rgb(AMBER_400),
            accent: rgb(AMBER_500),
            dot: rgb(AMBER_500),
            text: rgb(NEUTRAL_50),
            secondary: rgb(NEUTRAL_300),
            tertiary: rgb(NEUTRAL_400),
            primary_bg: rgb(NEUTRAL_50),
            primary_text: rgb(NEUTRAL_1000),
            outline_border: Color32::from_white_alpha(38),
            outline_text: rgb(NEUTRAL_50),
            hover_bg: Color32::from_white_alpha(20),
            line_border: Color32::from_white_alpha(31),
            indicator_bg: Color32::from_rgb(42, 43, 47),
        }
    } else {
        Palette {
            bg: rgb(NEUTRAL_00),
            band: rgb(AMBER_100),
            border: rgb(AMBER_400),
            accent: rgb(AMBER_500),
            dot: rgb(AMBER_500),
            text: rgb(NEUTRAL_1000),
            secondary: rgb(NEUTRAL_700),
            tertiary: rgb(NEUTRAL_600),
            primary_bg: rgb(NEUTRAL_1000),
            primary_text: rgb(NEUTRAL_00),
            outline_border: Color32::from_black_alpha(31),
            outline_text: rgb(NEUTRAL_1000),
            hover_bg: Color32::from_rgba_unmultiplied(38, 49, 72, 15),
            line_border: Color32::from_black_alpha(31),
            indicator_bg: Color32::from_rgb(244, 245, 247),
        }
    }
}

/// `radius-xl`。
const RADIUS: u8 = 20;
/// `radius-md`，按钮用。
const BUTTON_RADIUS: u8 = 12;
/// 按钮高度（`md`）。
const BUTTON_H: f32 = 36.0;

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
        .stroke(egui::Stroke::new(1.0, p.border))
        .shadow(egui::epaint::Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(if dark { 110 } else { 28 }),
        });

    let response = egui::CentralPanel::default().frame(card).show(ctx, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;

        // 提问卡照 DSH 自己的样子画：没有顶带，标题 + 带序号的选项行 + 底部动作。
        if matches!(request.kind, Kind::Question | Kind::DshQuestion) {
            action = question_page(ui, &request, armed, state, &p);
            return;
        }

        // ── 顶带 ────────────────────────────────────────────────────────
        egui::Frame::new()
            .fill(p.band)
            .corner_radius(egui::CornerRadius { nw: RADIUS - 1, ne: RADIUS - 1, sw: 0, se: 0 })
            .inner_margin(egui::Margin { left: 16, right: 16, top: 10, bottom: 10 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    // 10px 的占位里画 6px 的实心点，和 DSH 的 StateDot 一致。
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                    ui.painter().circle_filled(rect.center(), 3.0, p.dot);
                    let label = match request.kind {
                        Kind::Question | Kind::DshQuestion => "等待回答",
                        _ => "等待审批",
                    };
                    ui.label(RichText::new(label).size(13.0).line_height(Some(18.0)).color(p.accent));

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
                        ui.label(RichText::new(meta).size(11.0).color(p.accent.gamma_multiply(0.75_f32)));
                    });
                });
            });

        // ── 正文：`padding 12/16/0`，行间距 6 ───────────────────────────
        egui::Frame::new()
            .inner_margin(egui::Margin { left: 16, right: 16, top: 12, bottom: 0 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 6.0;
                match request.kind {
                    Kind::Question | Kind::DshQuestion => {}
                    Kind::Permission | Kind::DshPermission => {
                        let preview = approval_preview(&request.tool_input);
                        let (headline, note) = copy_of(request, &preview);
                        ui.add(
                            egui::Label::new(
                                RichText::new(headline).size(15.0).line_height(Some(24.0)).color(p.text),
                            )
                            .wrap()
                            .selectable(true),
                        );
                        if let Some(note) = note {
                            note_block(ui, &note, &mut state.note_open, &p);
                        }
                        command_block(ui, &command_text(request, &preview), &mut state.expanded, &p);
                        if state.deny_open {
                            ui.add_space(2.0);
                            ui.add(
                                egui::TextEdit::singleline(&mut state.deny_text)
                                    .hint_text("跟 AI 说一句为什么（可不填）")
                                    .desired_width(f32::INFINITY),
                            );
                        }
                    }
                }
            });

        // ── 按钮行：`padding 14/16`，间距 8，右对齐 ─────────────────────
        egui::Frame::new()
            .inner_margin(egui::Margin { left: 16, right: 16, top: 14, bottom: 14 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if !matches!(request.kind, Kind::Question | Kind::DshQuestion) {
                    let rule = always_allow_rule(request.permission_suggestions.as_ref());
                    action = permission_buttons(
                        ui,
                        armed,
                        rule.as_deref(),
                        &mut state.deny_open,
                        &mut state.deny_text,
                        &p,
                    );
                }
            });
    });

    let height = response.response.rect.height().max(110.0);
    CardOutcome { action, height }
}

fn project_of(request: &ApprovalRequest) -> Option<&str> {
    request
        .cwd
        .as_deref()
        .and_then(|cwd| cwd.rsplit(['\\', '/']).find(|part| !part.is_empty()))
        .filter(|part| !part.is_empty())
}

/// 标题（15px 主色）与说明（13px 次要色）。
///
/// DSH 的卡片是「标题 + 可选说明 + 可选命令」三层：插件给的 `summary` 当标题最合适，
/// agent 自己写的一句说明降级成说明；两者都没有时给一句兜底。
fn copy_of(request: &ApprovalRequest, preview: &ApprovalPreview) -> (String, Option<String>) {
    let summary = request.summary.as_deref().map(str::trim).filter(|text| !text.is_empty());
    let note = preview.note.as_deref().map(str::trim).filter(|text| !text.is_empty());

    match (summary, note) {
        (Some(summary), Some(note)) if summary != note => (summary.to_string(), Some(note.to_string())),
        (Some(summary), _) => (summary.to_string(), None),
        (None, Some(note)) => (note.to_string(), None),
        (None, None) => (
            match request.kind {
                Kind::Question => "AI 想问你一个问题。".to_string(),
                _ => format!("AI 想执行一次「{}」，需要你确认。", tool_label(&request.tool_name)),
            },
            None,
        ),
    }
}

/// 命令：标题里已经说到了就不重复（DSH 的 detail 槽是可选的）。
///
/// 插件给的摘要常写成「运行命令：npm test」，这已经把命令说了；再单独列一遍
/// 只会让卡片变长。判断用「包含」，因为摘要前面还可能带上下文前缀。
fn command_text(request: &ApprovalRequest, preview: &ApprovalPreview) -> String {
    let text = preview.text.trim();
    if text.is_empty() {
        return String::new();
    }
    let (headline, _) = copy_of(request, preview);
    if headline.contains(text) {
        String::new()
    } else {
        preview.text.clone()
    }
}

/// 说明：13px/20 的灰字，默认只露两行，点一下展开。
///
/// 审批理由常常是一整段话，原样铺开会把卡片拉得很长；两行够判断「要不要看下去」。
fn note_block(ui: &mut egui::Ui, text: &str, expanded: &mut bool, p: &Palette) {
    const LINE_H: f32 = 20.0;
    const COLLAPSED_LINES: f32 = 2.0;
    let max_height = if *expanded { 240.0 } else { LINE_H * COLLAPSED_LINES };
    let output = egui::ScrollArea::vertical()
        .id_salt("approval-note")
        .max_height(max_height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::Label::new(RichText::new(text).size(13.0).line_height(Some(LINE_H)).color(p.secondary))
                    .wrap()
                    .selectable(true),
            )
        });
    // 只有真的被裁掉才让它可点，短句子不该出现「展开」的错觉。
    let clipped = output.content_size.y > max_height + 1.0;
    let response = output.inner.interact(egui::Sense::click());
    if clipped && response.clicked() {
        *expanded = !*expanded;
    }
    if clipped {
        response.on_hover_text(if *expanded { "点一下收起" } else { "点一下看完整理由" });
    }
}

/// 命令：等宽 13px、`label-tertiary`、**没有底色**，和 DSH 的 `.command` 一致。
fn command_block(ui: &mut egui::Ui, text: &str, expanded: &mut bool, p: &Palette) {
    if text.trim().is_empty() {
        return;
    }
    let max_height = if *expanded { 260.0 } else { 74.0 };
    let response = egui::ScrollArea::vertical()
        .id_salt("approval-command")
        .max_height(max_height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut body = text.to_string();
            ui.add(
                egui::TextEdit::multiline(&mut body)
                    .font(egui::FontId::monospace(13.0))
                    .text_color(p.tertiary)
                    .frame(false)
                    .desired_width(f32::INFINITY)
                    .interactive(false),
            )
        })
        .inner;
    let clicked = response.interact(egui::Sense::click());
    if clicked.clicked() {
        *expanded = !*expanded;
    }
    clicked.on_hover_text(if *expanded { "点一下收起" } else { "点一下展开" });
}

/// primary：`--dsw-alias-brand-primary` 底 + `label-primary-foreground` 字。
fn primary_button(text: &str, enabled: bool, p: &Palette) -> egui::Button<'static> {
    // 不可用时不能只是「主色打 4 折」——浅底白字会整块看不见。换成浅底灰字，位置和形状仍在。
    let fill = if enabled { p.primary_bg } else { p.indicator_bg };
    let text_color = if enabled { p.primary_text } else { p.tertiary };
    egui::Button::new(RichText::new(text).size(14.0).line_height(Some(22.0)).color(text_color))
        .fill(fill)
        .corner_radius(f32::from(BUTTON_RADIUS))
        .min_size(Vec2::new(0.0, BUTTON_H))
}

/// outline：透明底 + 细边（DSH 是 0.5px inset，egui 用 1px 12% 黑/白近似）。
fn outline_button(text: &str, p: &Palette) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).size(14.0).line_height(Some(22.0)).color(p.outline_text))
        .fill(Color32::TRANSPARENT)
        .stroke(egui::Stroke::new(1.0, p.outline_border))
        .corner_radius(f32::from(BUTTON_RADIUS))
        .min_size(Vec2::new(0.0, BUTTON_H))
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
    // DSH 的顺序（右起）：始终允许 → 允许一次 → 拒绝；没有「始终允许」时「允许一次」是主按钮。
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if always_rule.is_some() {
            if ui.add_enabled(armed, primary_button("始终允许", armed, p)).clicked() {
                action = Some(CardAction::Decide(Decision::AllowAlways));
            }
            if ui.add_enabled(armed, outline_button("允许一次", p)).clicked() {
                action = Some(CardAction::Decide(Decision::Allow));
            }
        } else if ui.add_enabled(armed, primary_button("允许一次", armed, p)).clicked() {
            action = Some(CardAction::Decide(Decision::Allow));
        }
        if ui
            .add_enabled(armed, outline_button(if *deny_open { "确认拒绝" } else { "拒绝" }, p))
            .clicked()
        {
            if *deny_open {
                let text = deny_text.trim();
                action = Some(CardAction::Deny((!text.is_empty()).then(|| text.to_string())));
            } else {
                *deny_open = true;
            }
        }
        if ui
            .add_enabled(armed, outline_button("去终端", p))
            .on_hover_text("不在岛上决定，让 AI 自己在终端里问")
            .clicked()
        {
            action = Some(CardAction::Decide(Decision::Terminal));
        }
    });
    action
}

/// 提问卡：照 DSH 那张卡的样子——eyebrow + 标题、编号选项、推荐标、自定义输入、
/// 底部分页（一页一题）+「跳过 / 提交」。
fn question_page(
    ui: &mut egui::Ui,
    request: &ApprovalRequest,
    armed: bool,
    state: &mut CardState,
    p: &Palette,
) -> Option<CardAction> {
    let questions = parse_questions(&request.tool_input);
    if questions.is_empty() {
        egui::Frame::new()
            .inner_margin(egui::Margin { left: 24, right: 20, top: 20, bottom: 0 })
            .show(ui, |ui| {
                ui.label(RichText::new("这条提问读不出来，去终端里回答。").size(14.0).color(p.secondary));
            });
        return None;
    }
    state.picks.resize_with(questions.len(), Pick::default);
    let total = questions.len();
    state.page = state.page.min(total - 1);
    let mut action = None;

    let questions_ref = &questions;
    let picks = &mut state.picks;
    let page = &mut state.page;
    let minimized = &mut state.minimized;
    let review = &mut state.review;

    // ── 确认页：把所有题目和答案摊开，让人过一眼再提交 ────────────────
    if *review {
        let answers = answers_for(questions_ref, picks.as_slice()).unwrap_or_default();
        let mut action = None;
        egui::Frame::new()
            .inner_margin(egui::Margin { left: 24, right: 20, top: 18, bottom: 0 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("确认一下").size(11.0).line_height(Some(16.0)).color(p.tertiary));
                ui.add_space(5.0);
                ui.label(RichText::new("下面这些答案对吗？").size(16.0).line_height(Some(22.0)).color(p.text));
                ui.add_space(10.0);
                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for (index, question) in questions_ref.iter().enumerate() {
                        ui.label(
                            RichText::new(format!("{}. {}", index + 1, question.question))
                                .size(13.0)
                                .line_height(Some(18.0))
                                .color(p.tertiary),
                        );
                        let answer = answers.get(&question.question).cloned().unwrap_or_else(|| "（没答）".into());
                        ui.label(RichText::new(answer).size(15.0).line_height(Some(21.0)).color(p.text));
                        if index + 1 < questions_ref.len() {
                            ui.add_space(10.0);
                            let width = ui.available_width();
                            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 1.0), egui::Sense::hover());
                            ui.painter().rect_filled(rect, 0.0, p.line_border.gamma_multiply(0.6));
                            ui.add_space(10.0);
                        }
                    }
                });
            });
        egui::Frame::new()
            .inner_margin(egui::Margin { left: 16, right: 16, top: 14, bottom: 14 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui.add_enabled(armed, primary_button("确认提交", armed, p)).clicked() {
                        action = Some(CardAction::Answer(answers.clone()));
                    }
                    if ui.add_enabled(armed, outline_button("返回修改", p)).clicked() {
                        *review = false;
                    }
                });
            });
        return action;
    }

    // ── 头部：eyebrow + 收起/关闭 ──────────────────────────────
    egui::Frame::new()
        .inner_margin(egui::Margin { left: 24, right: 20, top: 18, bottom: 0 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let question = &questions_ref[*page];
                let eyebrow = if question.header.trim().is_empty() {
                    if total > 1 { format!("问题 {} / {total}", *page + 1) } else { "提问".to_string() }
                } else {
                    question.header.clone()
                };
                ui.label(RichText::new(eyebrow).size(11.0).line_height(Some(16.0)).color(p.tertiary));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if icon_button(ui, IconKind::Close, p, "交回终端").clicked() {
                        action = Some(CardAction::Decide(Decision::Terminal));
                    }
                    if icon_button(ui, IconKind::Chevron, p, "收起/展开").clicked() {
                        *minimized = !*minimized;
                    }
                });
            });
        });

    if *minimized {
        return action;
    }

    // ── 当前这一题 ────────────────────────────────────────────
    egui::Frame::new()
        .inner_margin(egui::Margin { left: 24, right: 20, top: 10, bottom: 0 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let question = &questions_ref[*page];
            ui.add(
                egui::Label::new(
                    RichText::new(&question.question).size(16.0).line_height(Some(22.0)).color(p.text),
                )
                .wrap()
                .selectable(true),
            );
            ui.add_space(8.0);

            let pick = &mut picks[*page];
            for (index, (label, description)) in question.options.iter().enumerate() {
                let selected = pick.labels.contains(label);
                if option_row_q(ui, index, label, description, selected, question.multi_select, p).clicked() {
                    if question.multi_select {
                        if selected {
                            pick.labels.retain(|item| item != label);
                        } else {
                            pick.labels.push(label.clone());
                        }
                        pick.text.clear();
                    } else {
                        pick.labels = vec![label.clone()];
                        pick.text.clear();
                        // 单选：点完自动滑到下一题，省一次翻页。
                        if *page + 1 < total {
                            *page += 1;
                        }
                    }
                }
            }

            // 自定义答案：一条浅描边的输入行，左边铅笔。
            ui.add_space(2.0);
            let active = !pick.text.trim().is_empty();
            egui::Frame::new()
                .stroke(egui::Stroke::new(1.0, if active { p.line_border } else { p.hover_bg }))
                .corner_radius(f32::from(BUTTON_RADIUS))
                .inner_margin(egui::Margin { left: 10, right: 12, top: 9, bottom: 9 })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), egui::Sense::hover());
                        pencil(ui, rect, p.tertiary);
                        ui.add(
                            egui::TextEdit::singleline(&mut pick.text)
                                .hint_text(RichText::new("输入你的答案").size(15.0).color(p.tertiary))
                                .desired_width(f32::INFINITY),
                        );
                    });
                });
        });

    // ── 底部：分页 + 跳过/提交 ───────────────────────────────
    let answers = answers_for(questions_ref, picks.as_slice());
    let ready = answers.is_some();
    egui::Frame::new()
        .inner_margin(egui::Margin { left: 16, right: 16, top: 14, bottom: 14 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                // 左：‹ 4 / 4 ›
                let can_prev = *page > 0;
                let can_next = *page + 1 < total;
                if pager_button(ui, "‹", can_prev && armed, p).clicked() {
                    *page = page.saturating_sub(1);
                }
                ui.label(
                    RichText::new(format!("{} / {total}", *page + 1))
                        .size(13.0)
                        .color(p.secondary),
                );
                if pager_button(ui, "›", can_next && armed, p).clicked() {
                    *page = (*page + 1).min(total - 1);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui.add_enabled(armed && ready, primary_button("提交", armed && ready, p)).clicked() {
                        // 不直接发：先进确认页，把题目和答案摊开让人看一眼。
                        *review = true;
                    }
                    if ui.add_enabled(armed, outline_button("跳过", p)).clicked() {
                        action = Some(CardAction::Decide(Decision::Terminal));
                    }
                });
            });
        });
    action
}

#[derive(Clone, Copy)]
enum IconKind {
    Close,
    Chevron,
}

/// 头部那两个小图标：22×22 的点击区，按线条画，不依赖字体。
fn icon_button(ui: &mut egui::Ui, kind: IconKind, p: &Palette, hint: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(22.0), egui::Sense::click());
    let hovered = response.hovered();
    let color = if hovered { p.text } else { p.tertiary };
    let stroke = egui::Stroke::new(1.4, color);
    let c = rect.center();
    match kind {
        IconKind::Close => {
            ui.painter().line_segment([egui::pos2(c.x - 4.5, c.y - 4.5), egui::pos2(c.x + 4.5, c.y + 4.5)], stroke);
            ui.painter().line_segment([egui::pos2(c.x + 4.5, c.y - 4.5), egui::pos2(c.x - 4.5, c.y + 4.5)], stroke);
        }
        IconKind::Chevron => {
            ui.painter().line_segment([egui::pos2(c.x - 4.5, c.y - 1.5), egui::pos2(c.x, c.y + 3.0)], stroke);
            ui.painter().line_segment([egui::pos2(c.x, c.y + 3.0), egui::pos2(c.x + 4.5, c.y - 1.5)], stroke);
        }
    }
    response.on_hover_text(hint)
}

/// 自定义答案那一行的铅笔图标。
fn pencil(ui: &mut egui::Ui, rect: egui::Rect, color: Color32) {
    let stroke = egui::Stroke::new(1.3, color);
    let c = rect.center();
    ui.painter().line_segment([egui::pos2(c.x - 5.0, c.y + 5.0), egui::pos2(c.x + 4.0, c.y - 4.0)], stroke);
    ui.painter().line_segment([egui::pos2(c.x + 4.0, c.y - 4.0), egui::pos2(c.x + 5.5, c.y - 2.0)], stroke);
}

/// 翻页键：44×36 的圆角块。之前 22 太小，手表和触屏都点不准。
fn pager_button(ui: &mut egui::Ui, glyph: &str, enabled: bool, p: &Palette) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(44.0, 36.0), egui::Sense::click());
    let hovered = enabled && response.hovered();
    let fill = if !enabled {
        Color32::TRANSPARENT
    } else if hovered {
        p.line_border
    } else {
        p.hover_bg
    };
    if enabled {
        ui.painter().rect_filled(rect, 10.0, fill);
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        egui::FontId::proportional(20.0),
        if !enabled {
            p.tertiary.gamma_multiply(0.5)
        } else if hovered {
            p.text
        } else {
            p.secondary
        },
    );
    response
}

/// 提问卡的一行选项：26 号块 + 标签（带「推荐」标）+ 说明，选中上浅底。
fn option_row_q(
    ui: &mut egui::Ui,
    index: usize,
    label: &str,
    description: &str,
    selected: bool,
    multi: bool,
    p: &Palette,
) -> egui::Response {
    let recommended = description.contains("推荐") || index == 0;
    let inner = egui::Frame::new()
        .fill(if selected { p.hover_bg } else { Color32::TRANSPARENT })
        .stroke(egui::Stroke::new(1.0, if selected { p.line_border } else { Color32::TRANSPARENT }))
        .corner_radius(f32::from(BUTTON_RADIUS))
        .inner_margin(egui::Margin { left: 8, right: 12, top: 8, bottom: 8 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(26.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 6.0, p.indicator_bg);
                if multi && selected {
                    let c = rect.center();
                    let stroke = egui::Stroke::new(1.6, p.text);
                    ui.painter().line_segment([egui::pos2(c.x - 4.0, c.y), egui::pos2(c.x - 1.0, c.y + 3.0)], stroke);
                    ui.painter().line_segment([egui::pos2(c.x - 1.0, c.y + 3.0), egui::pos2(c.x + 4.5, c.y - 3.5)], stroke);
                } else {
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        (index + 1).to_string(),
                        egui::FontId::proportional(13.0),
                        p.secondary,
                    );
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.add(
                            egui::Label::new(RichText::new(label).size(15.0).line_height(Some(21.0)).color(p.text))
                                .wrap(),
                        );
                        if recommended && !description.is_empty() {
                            ui.label(RichText::new("推荐").size(11.0).color(crate::theme::BLUE));
                        }
                    });
                    if !description.trim().is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(description).size(13.0).line_height(Some(18.0)).color(p.tertiary),
                            )
                            .wrap(),
                        );
                    }
                });
            });
        })
        .response;
    inner.interact(egui::Sense::click())
}

/// 工具名翻译成人话；不认识的照原样显示。
fn tool_label(tool: &str) -> String {
    match tool {
        // Claude Code
        "Bash" => "命令",
        "Edit" | "Write" | "NotebookEdit" => "改文件",
        "Read" => "读文件",
        "WebFetch" | "WebSearch" => "联网",
        "Glob" | "Grep" => "找文件",
        "Task" => "子任务",
        // Codex / DSH
        "shell" | "exec" | "run_command" => "命令",
        "write_file" | "edit_file" | "apply_patch" | "str_replace" => "改文件",
        "read_file" => "读文件",
        "web_fetch" | "web_search" => "联网",
        "list_dir" | "glob" | "grep" => "找文件",
        other => return other.to_string(),
    }
    .to_string()
}

#[cfg(test)]
mod dedupe_tests {
    use super::*;
    use serde_json::json;

    fn request(summary: Option<&str>, command: &str) -> ApprovalRequest {
        ApprovalRequest {
            id: 1,
            agent: super::super::decision::Agent::Dsh,
            kind: Kind::DshPermission,
            session_id: "s".into(),
            cwd: None,
            tool_name: "shell".into(),
            tool_input: json!({ "command": command }),
            permission_suggestions: None,
            received_at: 0,
            summary: summary.map(str::to_string),
            agent_id: None,
        }
    }

    #[test]
    fn a_summary_that_already_names_the_command_hides_the_command_block() {
        let preview = approval_preview(&json!({ "command": "npm test" }));
        let plain = request(Some("运行命令：npm test"), "npm test");
        assert_eq!(command_text(&plain, &preview), "", "摘要里已有命令，不重复");

        let with_context = request(Some("sandbox escalation｜运行命令：npm test"), "npm test");
        assert_eq!(command_text(&with_context, &preview), "", "带前缀也算说到");

        let explained = request(
            Some("允许本次操作使用 danger-full-access 权限：需要验证 MCP 网关启动子进程的链路"),
            "npm test",
        );
        assert_eq!(command_text(&explained, &preview), "npm test", "摘要没提命令就照常显示");

        let bare = request(None, "npm test");
        assert_eq!(command_text(&bare, &preview), "npm test");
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
