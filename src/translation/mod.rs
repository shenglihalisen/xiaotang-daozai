//! 快捷翻译：`Ctrl+Shift+F` 打开一个小窗口，粘贴或输入文字，按 `Ctrl+Enter` 翻译。
//!
//! 方向自动判断（中文为主的译成英文，其余译成中文），默认走免密钥通道，
//! 所以不用配置账号就能用。窗口是独立的普通窗口，不参与岛体的排版。

mod direction;
mod free;

use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, OnceLock,
};

use eframe::egui;

pub use direction::{auto_target, direction_label, MAX_CHARS};
pub use free::Outcome;

/// 打开/关闭翻译窗口的组合键编号。
const TOGGLE_HOTKEY: u32 = 0x5401;
/// 在共用热键模块里的登记号：审批占 1，翻译占 2。
const HOTKEY_OWNER: u32 = 2;
const VK_F: u32 = 0x46;

static TOGGLE_REQUESTED: AtomicBool = AtomicBool::new(false);
static ENABLED: AtomicBool = AtomicBool::new(true);
static CONTEXT: OnceLock<egui::Context> = OnceLock::new();

/// 注册快捷键。由 `App::new` 调一次。
pub fn init(ctx: &egui::Context) {
    let _ = CONTEXT.set(ctx.clone());
    crate::hotkeys::set_action(
        TOGGLE_HOTKEY,
        std::sync::Arc::new(|| {
            TOGGLE_REQUESTED.store(true, Ordering::Relaxed);
            if let Some(ctx) = CONTEXT.get() {
                ctx.request_repaint();
            }
        }),
    );
    apply_bindings();
}

/// 设置里开关它：关掉时把组合键还给别的程序。
pub fn set_enabled(enabled: bool) {
    if ENABLED.swap(enabled, Ordering::Relaxed) != enabled {
        apply_bindings();
    }
}

fn apply_bindings() {
    if ENABLED.load(Ordering::Relaxed) {
        crate::hotkeys::set_bindings(
            HOTKEY_OWNER,
            vec![crate::hotkeys::Binding::new(TOGGLE_HOTKEY, true, false, true, VK_F)],
        );
    } else {
        crate::hotkeys::set_bindings(HOTKEY_OWNER, Vec::new());
    }
}

/// 设置页显示的一行：热键到底注册上了没有。
pub fn status_line() -> &'static str {
    if !ENABLED.load(Ordering::Relaxed) {
        return "快捷翻译已关闭";
    }
    if crate::hotkeys::is_registered(TOGGLE_HOTKEY) {
        "热键 Ctrl+Shift+F 已就绪"
    } else {
        "热键 Ctrl+Shift+F 被别的程序占用，点下面按钮也能打开"
    }
}

/// 翻译窗口的界面状态，由 `App` 持有。
#[derive(Default)]
pub struct Ui {
    open: bool,
    placing: bool,
    source: String,
    result: Option<String>,
    note: Option<String>,
    error: Option<String>,
    busy: bool,
    rx: Option<mpsc::Receiver<Result<Outcome, String>>>,
    /// 上次翻译用的方向，窗口标题上显示。
    last_target: Option<&'static str>,
    /// 岛内面板是否打开（默认走岛内，不再弹独立窗口）。
    inline: bool,
    /// 打开后第一帧把焦点给输入框。
    focus_pending: bool,
}

impl Ui {
    pub fn new() -> Self {
        Self::default()
    }

    /// 从设置页的按钮打开（热键被占用时的备用入口）。
    pub fn open(&mut self) {
        self.open = true;
        self.placing = false;
    }

    /// 窗口开着没有。
    pub fn is_open(&self) -> bool {
        self.open
    }
    /// 岛内面板开着没有。
    pub fn inline_open(&self) -> bool { self.inline }

    /// 岛内翻译面板：输入和译文都在岛上，不再弹独立窗口。
    pub fn inline_panel(&mut self, c: &crate::paint::Card) {
        let rect = c.rect(12.0, 34.0, 395.0, 184.0);
        let mut ui = egui::Ui::new(
            c.ui.ctx().clone(),
            egui::Id::new("translate-inline"),
            egui::UiBuilder::new()
                .max_rect(rect)
                .layer_id(c.painter.layer_id())
                .style(c.ui.style().clone()),
        );
        ui.set_clip_rect(rect.intersect(c.painter.clip_rect()));
        ui.set_opacity(c.painter.opacity());
        if !c.live { ui.disable(); }
        if self.focus_pending {
            self.focus_pending = false;
            ui.memory_mut(|memory| memory.request_focus(egui::Id::new("translate-inline-input")));
        }
        if c.ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.inline = false;
            return;
        }
        ui.spacing_mut().item_spacing.y = 4.0 * c.s;

        ui.horizontal(|ui| {
            let direction = self.last_target.map(|target| direction_label(target).to_string()).unwrap_or_else(|| "方向自动".to_string());
            ui.label(egui::RichText::new(direction).size(11.0).strong());
            if let Some(note) = self.note.as_deref() {
                ui.label(egui::RichText::new(note).size(10.0).weak());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("窗口").clicked() {
                    self.inline = false;
                    self.open = true;
                    self.placing = false;
                }
                if ui.small_button("清空").clicked() {
                    self.source.clear();
                    self.result = None;
                    self.error = None;
                    self.note = None;
                }
            });
        });

        ui.add(
            egui::TextEdit::multiline(&mut self.source)
                .id(egui::Id::new("translate-inline-input"))
                .hint_text("输入或粘贴，Ctrl+Enter 翻译")
                .desired_rows(3)
                .desired_width(f32::INFINITY)
                .font(c.font(10.5, crate::theme::W::Regular)),
        );

        ui.horizontal(|ui| {
            let can_go = !self.busy && !self.source.trim().is_empty();
            let label = if self.busy { "翻译中…" } else { "翻译" };
            if ui.add_enabled(can_go, egui::Button::new(label)).clicked() {
                self.translate();
            }
            let has_result = self.result.as_deref().is_some_and(|text| !text.is_empty());
            if ui.add_enabled(has_result, egui::Button::new("复制")).clicked() {
                if let Some(text) = self.result.clone() {
                    c.ui.ctx().copy_text(text);
                    self.note = Some("已复制".to_string());
                }
            }
        });

        if !self.busy && c.ui.input(|input| input.modifiers.ctrl && input.key_pressed(egui::Key::Enter)) {
            self.translate();
        }

        if let Some(error) = self.error.as_deref() {
            ui.label(egui::RichText::new(error).size(10.5).color(egui::Color32::from_rgb(200, 90, 90)));
        } else if let Some(text) = self.result.as_deref() {
            egui::ScrollArea::vertical().id_salt("translate-inline-result").max_height(48.0).show(&mut ui, |ui| {
                ui.label(egui::RichText::new(text).size(10.5));
            });
        }
    }


    /// 每帧调一次。窗口没开时什么也不做。
    pub fn show(&mut self, ctx: &egui::Context, dark: bool) {
        if TOGGLE_REQUESTED.swap(false, Ordering::Relaxed) {
            // 热键默认切岛内面板；独立窗口只在面板里点「在窗口中打开」时使用。
            self.inline = !self.inline;
            self.open = false;
            self.placing = false;
            if self.inline { self.focus_pending = true; }
        }
        if !ENABLED.load(Ordering::Relaxed) && self.open {
            self.open = false;
        }
        self.poll();
        if self.inline || !self.open {
            return;
        }

        let id = egui::ViewportId::from_hash_of("daozai-translation");
        let title = match self.last_target {
            Some(target) => format!("翻译 · {}", direction_label(target)),
            None => "翻译 · 岛仔".to_string(),
        };
        let builder = egui::ViewportBuilder::default()
            .with_title(title)
            .with_icon(crate::theme::app_icon())
            .with_inner_size([560.0, 470.0])
            .with_min_inner_size([420.0, 320.0]);

        // 一个借用贯穿整个视口闭包：里面只碰 state，不再单独借字段。
        let state = &mut *self;
        ctx.show_viewport_immediate(id, builder, |ctx, _class| {
            if !state.placing {
                state.placing = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            let original = ctx.style();
            let mut style = (*original).clone();
            style.visuals = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
            ctx.set_style(style);

            if ctx.input(|input| input.viewport().close_requested()) {
                state.open = false;
            }
            state.body(ctx);
        });
    }

    fn poll(&mut self) {
        let Some(rx) = self.rx.as_ref() else { return };
        match rx.try_recv() {
            Ok(Ok(outcome)) => {
                self.result = Some(outcome.text);
                self.note = Some(format!("{} · {}", outcome.service, if outcome.route == "proxy" { "代理" } else { "直连" }));
                self.error = None;
                self.busy = false;
                self.rx = None;
            }
            Ok(Err(error)) => {
                self.error = Some(error);
                self.busy = false;
                self.rx = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.error = Some("翻译线程意外结束。".to_string());
                self.busy = false;
                self.rx = None;
            }
        }
    }

    fn translate(&mut self) {
        let text = self.source.trim().to_string();
        if text.is_empty() {
            self.error = Some("先输入或粘贴要翻译的文字。".to_string());
            return;
        }
        let target = auto_target(&text);
        self.last_target = Some(target);
        let (tx, rx) = mpsc::channel();
        let worker = text.clone();
        std::thread::Builder::new()
            .name("daozai-translate".into())
            .spawn(move || {
                let _ = tx.send(free::translate(&worker, target));
            })
            .ok();
        self.rx = Some(rx);
        self.busy = true;
        self.error = None;
        self.note = None;
    }

    fn body(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(14, 12)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let direction = self
                        .last_target
                        .map(|target| direction_label(target).to_string())
                        .unwrap_or_else(|| "方向自动".to_string());
                    ui.label(egui::RichText::new(direction).size(12.0).strong());
                    if let Some(note) = self.note.as_deref() {
                        ui.label(egui::RichText::new(note).size(11.0).weak());
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("清空").clicked() {
                            self.source.clear();
                            self.result = None;
                            self.error = None;
                            self.note = None;
                        }
                    });
                });
                ui.add_space(6.0);

                let height = (ui.available_height() * 0.42).max(90.0);
                egui::ScrollArea::vertical().id_salt("translate-source").max_height(height).show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut self.source)
                            .hint_text("粘贴或输入要翻译的文字，Ctrl+Enter 翻译")
                            .desired_rows(6)
                            .desired_width(f32::INFINITY),
                    );
                });

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let can_go = !self.busy && !self.source.trim().is_empty();
                    let label = if self.busy { "翻译中…" } else { "翻译" };
                    if ui.add_enabled(can_go, egui::Button::new(label)).clicked() {
                        self.translate();
                    }
                    let has_result = self.result.as_deref().is_some_and(|text| !text.is_empty());
                    if ui.add_enabled(has_result, egui::Button::new("复制译文")).clicked() {
                        if let Some(text) = self.result.clone() {
                            ctx.copy_text(text);
                            self.note = Some("已复制".to_string());
                        }
                    }
                    ui.label(egui::RichText::new(format!("{} / {MAX_CHARS}", self.source.chars().count())).size(11.0).weak());
                });

                // Ctrl+Enter 也能翻译。
                if !self.busy && ctx.input(|input| input.modifiers.ctrl && input.key_pressed(egui::Key::Enter)) {
                    self.translate();
                }

                if let Some(error) = self.error.as_deref() {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(egui::RichText::new(error).size(11.5).color(egui::Color32::from_rgb(200, 90, 90)))
                            .wrap(),
                    );
                }

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(4.0);
                match self.result.as_deref() {
                    Some(result) if !result.is_empty() => {
                        egui::ScrollArea::vertical().id_salt("translate-result").show(ui, |ui| {
                            ui.add(egui::Label::new(egui::RichText::new(result).size(14.0)).selectable(true).wrap());
                        });
                    }
                    _ => {
                        ui.label(egui::RichText::new("译文显示在这里。").size(12.0).weak());
                    }
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_window_starts_empty_and_closed() {
        let ui = Ui::new();
        assert!(!ui.is_open());
        assert!(ui.result.is_none() && ui.error.is_none());
    }

    #[test]
    fn translating_nothing_explains_itself() {
        let mut ui = Ui::new();
        ui.source = "   ".into();
        ui.translate();
        assert!(ui.error.as_deref().is_some_and(|error| error.contains("先输入")));
        assert!(ui.rx.is_none(), "不该起线程");
    }

    #[test]
    fn the_direction_is_decided_before_the_request() {
        let mut ui = Ui::new();
        ui.source = "今天天气不错".into();
        // 只检查方向判断接上了；真正的请求在测试里不发。
        assert_eq!(auto_target(&ui.source), "en");
        ui.source = "The weather is fine".into();
        assert_eq!(auto_target(&ui.source), "zh");
    }
}
