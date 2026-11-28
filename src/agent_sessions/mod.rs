//! 本机 AI 编码会话一览：谁在跑、在哪个项目、最后动过是什么时候。
//!
//! 只读 Claude Code 与 Codex 写在磁盘上的会话记录，不联网、不改它们的文件，
//! 也不需要往它们里面装任何东西。窗口独立，不参与岛体的排版。

mod scan;

use std::time::{Duration, Instant};

use eframe::egui;

pub use scan::{scan, Agent, Session};

/// 窗口开着的时候多久重扫一次。
const REFRESH: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Ui {
    open: bool,
    placed: bool,
    sessions: Vec<Session>,
    scanned: Option<Instant>,
}

impl Ui {
    pub fn new() -> Self {
        Self::default()
    }

    /// 由设置页的按钮打开。
    pub fn open(&mut self) {
        self.open = true;
        self.placed = false;
        self.scanned = None;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// 每帧调一次；窗口没开时只做最低限度的判断。
    pub fn show(&mut self, ctx: &egui::Context, dark: bool) {
        if !self.open {
            return;
        }
        let stale = self.scanned.is_none_or(|at| at.elapsed() >= REFRESH);
        if stale {
            self.sessions = scan();
            self.scanned = Some(Instant::now());
        }

        let id = egui::ViewportId::from_hash_of("daozai-agent-sessions");
        let builder = egui::ViewportBuilder::default()
            .with_title("AI 会话 · 岛仔")
            .with_icon(crate::theme::app_icon())
            .with_inner_size([620.0, 470.0])
            .with_min_inner_size([420.0, 300.0]);

        let state = &mut *self;
        ctx.show_viewport_immediate(id, builder, |ctx, _class| {
            if !state.placed {
                state.placed = true;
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
            // 窗口开着时按固定间隔重扫，保证「运行中」这个判断跟得上。
            ctx.request_repaint_after(REFRESH);
        });
    }

    fn body(&mut self, ctx: &egui::Context) {
        let now = chrono::Local::now().timestamp();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 14)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(format!("{} 个会话", self.sessions.len())).size(13.0).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("重新扫描").clicked() {
                            self.sessions = scan();
                            self.scanned = Some(Instant::now());
                        }
                    });
                });
                ui.add_space(6.0);

                if self.sessions.is_empty() {
                    ui.add_space(20.0);
                    ui.label(
                        egui::RichText::new("没找到会话。需要 Claude Code 或 Codex 在这台机器上跑过，并且留下了会话记录。")
                            .size(12.0)
                            .weak(),
                    );
                    return;
                }

                egui::ScrollArea::vertical().show(ui, |ui| {
                    for session in &self.sessions {
                        session_row(ui, session, now);
                        ui.add_space(2.0);
                    }
                });
            });
    }
}

fn session_row(ui: &mut egui::Ui, session: &Session, now: i64) {
    let running = session.running(now);
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(10, 8))
        .corner_radius(8.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let color = match session.agent {
                    Agent::ClaudeCode => egui::Color32::from_rgb(214, 140, 60),
                    Agent::Codex => egui::Color32::from_rgb(80, 150, 230),
                };
                let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), 4.5, color);
                ui.label(egui::RichText::new(session.agent.label()).size(11.0).weak());
                let title = session
                    .title
                    .as_deref()
                    .filter(|title| !title.is_empty())
                    .or(session.project())
                    .unwrap_or("（没有标题）");
                ui.label(egui::RichText::new(title).size(13.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let age = if running { "运行中".to_string() } else { session.age_label(now) };
                    let color = if running { egui::Color32::from_rgb(52, 160, 96) } else { ui.visuals().weak_text_color() };
                    ui.label(egui::RichText::new(age).size(11.0).color(color));
                    ui.label(egui::RichText::new(format!("{} 条", session.entries)).size(11.0).weak());
                });
            });
            if let Some(cwd) = session.cwd.as_deref() {
                ui.label(egui::RichText::new(cwd).size(10.5).weak());
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_window_is_closed_and_empty() {
        let ui = Ui::new();
        assert!(!ui.is_open());
        assert!(ui.sessions.is_empty());
    }

    #[test]
    fn opening_requests_a_fresh_scan() {
        let mut ui = Ui::new();
        ui.open();
        assert!(ui.is_open());
        assert!(ui.scanned.is_none(), "打开时应重新扫一遍");
    }
}
