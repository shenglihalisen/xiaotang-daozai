//! 审批卡片和提问卡片的界面。
//!
//! 只负责画面和点击：状态（点了哪个、要不要展开）留在 [`CardState`]，
//! 真正答给 agent 的动作以 [`CardAction`] 交回外面。

use eframe::egui::{self, Color32, RichText, Vec2};

use super::decision::{Answers, Decision, Kind};
use super::preview::{always_allow_rule, approval_preview, parse_questions, AgentQuestion, PreviewKind};
use super::queue::ApprovalRequest;

/// 卡片出现后这么久之内不能点：鼠标或键盘正落在上面时，不该替用户做决定。
pub const ARM_DELAY_SECS: f64 = 0.5;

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

struct Palette {
    bg: Color32,
    border: Color32,
    title: Color32,
    muted: Color32,
    chip: Color32,
    chip_text: Color32,
    preview_bg: Color32,
    preview_text: Color32,
    allow: Color32,
    allow_text: Color32,
    deny: Color32,
    deny_text: Color32,
    plain: Color32,
    plain_text: Color32,
}

fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            bg: Color32::from_rgb(30, 30, 32),
            border: Color32::from_rgb(58, 58, 62),
            title: Color32::from_rgb(240, 240, 242),
            muted: Color32::from_rgb(150, 150, 156),
            chip: Color32::from_rgb(52, 52, 56),
            chip_text: Color32::from_rgb(200, 200, 206),
            preview_bg: Color32::from_rgb(22, 22, 24),
            preview_text: Color32::from_rgb(226, 226, 230),
            allow: Color32::from_rgb(48, 122, 78),
            allow_text: Color32::from_rgb(236, 255, 243),
            deny: Color32::from_rgb(74, 40, 40),
            deny_text: Color32::from_rgb(255, 214, 214),
            plain: Color32::from_rgb(56, 56, 60),
            plain_text: Color32::from_rgb(226, 226, 230),
        }
    } else {
        Palette {
            bg: Color32::from_rgb(252, 252, 253),
            border: Color32::from_rgb(226, 229, 234),
            title: Color32::from_rgb(24, 26, 30),
            muted: Color32::from_rgb(120, 124, 132),
            chip: Color32::from_rgb(238, 240, 244),
            chip_text: Color32::from_rgb(70, 74, 82),
            preview_bg: Color32::from_rgb(244, 245, 248),
            preview_text: Color32::from_rgb(40, 44, 52),
            allow: Color32::from_rgb(32, 122, 72),
            allow_text: Color32::from_rgb(255, 255, 255),
            deny: Color32::from_rgb(250, 232, 232),
            deny_text: Color32::from_rgb(150, 44, 44),
            plain: Color32::from_rgb(238, 240, 244),
            plain_text: Color32::from_rgb(52, 56, 64),
        }
    }
}

/// 画一张卡片，返回用户这一帧做了什么。
pub fn card_ui(
    ctx: &egui::Context,
    request: &ApprovalRequest,
    queued: usize,
    session_title: Option<&str>,
    dark: bool,
    state: &mut CardState,
) -> Option<CardAction> {
    let now = ctx.input(|input| input.time);
    state.show(request.id, now);
    let armed = state.armed(now);
    let palette = palette(dark);
    let mut action = None;

    let frame = egui::Frame::new()
        .fill(palette.bg)
        .corner_radius(16.0)
        .stroke(egui::Stroke::new(1.0, palette.border))
        .inner_margin(egui::Margin::symmetric(18, 16));

    egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
        header(ui, request, queued, session_title, &palette);

        match request.kind {
            Kind::Permission | Kind::DshPermission => {
                let preview = approval_preview(&request.tool_input);
                // 插件自己给的摘要比宿主猜的准，优先用它。
                let text = request.summary.clone().unwrap_or(preview.text);
                if let Some(note) = preview.note.as_deref().filter(|_| request.summary.is_none()) {
                    ui.label(RichText::new(note).size(12.0).color(palette.muted));
                }
                preview_box(ui, &text, preview.kind, &mut state.expanded, &palette);
                let rule = always_allow_rule(request.permission_suggestions.as_ref());
                action = permission_buttons(ui, armed, rule.as_deref(), &mut state.deny_open, &mut state.deny_text, &palette);
            }
            Kind::Question => {
                let questions = parse_questions(&request.tool_input);
                action = question_body(ui, &questions, armed, &mut state.picks, &palette);
            }
        }

        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Ctrl+Alt+Y 允许 · N 拒绝 · T 去终端").size(10.5).color(palette.muted));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(egui::Button::new(RichText::new("去终端").size(11.5).color(palette.chip_text)).fill(palette.chip))
                    .on_hover_text("不在岛上决定，让 agent 自己在终端里问")
                    .clicked()
                {
                    action = Some(CardAction::Decide(Decision::Terminal));
                }
            });
        });
    });

    action
}

fn header(
    ui: &mut egui::Ui,
    request: &ApprovalRequest,
    queued: usize,
    session_title: Option<&str>,
    palette: &Palette,
) {
    ui.horizontal(|ui| {
        // 一个小圆点：审批是琥珀色，提问是蓝色。不用图标字体，免得缺字。
        let color = match request.kind {
            Kind::Permission => Color32::from_rgb(226, 152, 62),
            Kind::DshPermission => Color32::from_rgb(96, 108, 226),
            Kind::Question => Color32::from_rgb(72, 138, 226),
        };
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 5.0, color);

        let project = request
            .cwd
            .as_deref()
            .and_then(|cwd| cwd.rsplit(['\\', '/']).find(|part| !part.is_empty()))
            .filter(|part| !part.is_empty());
        let mut title = String::new();
        if let Some(project) = project {
            title.push_str(project);
            title.push_str(" · ");
        }
        title.push_str(session_title.unwrap_or_else(|| request.agent.label()));
        ui.label(RichText::new(title).size(13.5).strong().color(palette.title));

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let label = match request.kind {
                Kind::Permission | Kind::DshPermission => tool_label(&request.tool_name),
                Kind::Question => "提问".to_string(),
            };
            ui.label(RichText::new(label).size(11.0).color(palette.muted));
            if queued > 0 {
                ui.label(RichText::new(format!("+{queued}")).size(11.0).color(palette.muted));
            }
        });
    });
}

/// 工具名翻译成人话；不认识的照原样显示。
fn tool_label(tool: &str) -> String {
    match tool {
        "Bash" => "命令".into(),
        "Edit" | "Write" | "NotebookEdit" => "改文件".into(),
        "Read" => "读文件".into(),
        "WebFetch" | "WebSearch" => "联网".into(),
        "Glob" | "Grep" => "找文件".into(),
        "Task" => "子任务".into(),
        other => other.to_string(),
    }
}

fn preview_box(ui: &mut egui::Ui, text: &str, kind: PreviewKind, expanded: &mut bool, palette: &Palette) {
    let max_height = if *expanded { 240.0 } else { 54.0 };
    let response = egui::Frame::new()
        .fill(palette.preview_bg)
        .corner_radius(9.0)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .max_height(max_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let mut text = text.to_string();
                    let font = if matches!(kind, PreviewKind::Command) {
                        egui::FontId::monospace(12.5)
                    } else {
                        egui::FontId::proportional(12.5)
                    };
                    let edit = egui::TextEdit::multiline(&mut text)
                        .font(font)
                        .text_color(palette.preview_text)
                        .frame(false)
                        .desired_width(f32::INFINITY)
                        .interactive(false);
                    ui.add(edit);
                });
        })
        .response;
    // 点一下展开/收起；长命令在收起状态下也能看全，只是要滚。
    if response.interact(egui::Sense::click()).clicked() {
        *expanded = !*expanded;
    }
}

fn permission_buttons(
    ui: &mut egui::Ui,
    armed: bool,
    always_rule: Option<&str>,
    deny_open: &mut bool,
    deny_text: &mut String,
    palette: &Palette,
) -> Option<CardAction> {
    let mut action = None;
    if *deny_open {
        ui.horizontal(|ui| {
            let response = ui.add(
                egui::TextEdit::singleline(deny_text)
                    .hint_text("跟 agent 说一句为什么（可不填）")
                    .desired_width(f32::INFINITY),
            );
            response.request_focus();
        });
    }
    ui.horizontal(|ui| {
        let size = Vec2::new(0.0, 30.0);
        if ui
            .add_enabled(
                armed,
                egui::Button::new(RichText::new("允许").size(12.5).color(palette.allow_text)).fill(palette.allow).min_size(size),
            )
            .clicked()
        {
            action = Some(CardAction::Decide(Decision::Allow));
        }
        if ui
            .add_enabled(
                armed,
                egui::Button::new(RichText::new(if *deny_open { "确认拒绝" } else { "拒绝" }).size(12.5).color(palette.deny_text)).fill(palette.deny).min_size(size),
            )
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
            let button = egui::Button::new(RichText::new("总是允许").size(12.5).color(palette.plain_text))
                .fill(palette.plain)
                .min_size(size);
            if ui
                .add_enabled(armed, button)
                .on_hover_text(format!("这一轮会话里都允许 {rule}"))
                .clicked()
            {
                action = Some(CardAction::Decide(Decision::AllowAlways));
            }
        }
    });
    action
}

fn question_body(
    ui: &mut egui::Ui,
    questions: &[AgentQuestion],
    armed: bool,
    picks: &mut Vec<Pick>,
    palette: &Palette,
) -> Option<CardAction> {
    if questions.is_empty() {
        ui.label(RichText::new("这条提问读不出来，去终端里回答。").size(12.0).color(palette.muted));
        return None;
    }
    picks.resize_with(questions.len(), Pick::default);

    let mut auto_submit = false;
    egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
        for (index, question) in questions.iter().enumerate() {
            let pick = &mut picks[index];
            if !question.header.trim().is_empty() {
                ui.label(RichText::new(&question.header).size(10.5).color(palette.muted));
            }
            ui.label(RichText::new(&question.question).size(13.0).strong().color(palette.title));
            for (label, description) in &question.options {
                let picked = pick.labels.contains(label);
                let mut text = RichText::new(label).size(12.5).color(if picked { palette.allow_text } else { palette.plain_text });
                if picked {
                    text = text.strong();
                }
                let fill = if picked { palette.allow } else { palette.chip };
                if ui
                    .add(egui::Button::new(text).fill(fill).min_size(Vec2::new(0.0, 26.0)))
                    .on_hover_text(description)
                    .clicked()
                {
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
                    ui.label(RichText::new(description).size(10.5).color(palette.muted));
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
        if ui
            .add_enabled(
                armed && ready,
                egui::Button::new(RichText::new("回答").size(12.5).color(palette.allow_text)).fill(palette.allow).min_size(Vec2::new(0.0, 30.0)),
            )
            .clicked()
        {
            action = answers.clone().map(CardAction::Answer);
        }
        if !ready {
            ui.label(RichText::new("每个问题都要有答案").size(10.5).color(palette.muted));
        }
    });
    action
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
        let answers = answers_for(&questions, &picks).expect("有答案");
        assert_eq!(answers["一"], "自己写");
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
