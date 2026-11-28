//! 在岛仔的卡片上批准 AI 的工具调用，以及回答 Claude Code 的 AskUserQuestion。
//!
//! Claude Code 的 `PermissionRequest` HTTP 钩子、Codex 的转发命令钩子，都 POST 到 127.0.0.1
//! 上的一个端点，然后等我们回答。等待期间 agent 的终端不弹自己的提示，所以每条出路
//! （超时、去终端、岛仔退出）都把决定权交回 agent，它接着在终端里照常问。
//! 新一点的 Claude Code 在钩子等待时也会显示自己的提示，用户在终端答完它不会关掉连接；
//! 所以还有一条活动钩子（`PostToolUse`、`Stop` 等）告诉我们「会话往前走了」，卡片跟着收掉。
//!
//! 界面是一块独立的小窗，不参与岛体的形变计算：审批随时可能来，不该打断用户手上的排版。

mod card;
mod config;
mod decision;
mod hooks;
mod hotkeys;
mod http;
mod preview;
mod queue;
mod server;

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
    time::Duration,
};

pub use card::CardAction;
pub use hooks::InstallReport;
pub use preview::ApprovalPreview;
pub use queue::{ApprovalRequest, CloseReason};

use card::CardState;
use decision::{Answers, Decision};
use hotkeys::HotkeyAction;
use queue::Outcome;
use server::{ApprovalEvent, Shared};

/// 等这么久还没决定就交回终端；装着的钩子等得更久（150 秒）。
const WAIT_LIMIT: Duration = Duration::from_secs(120);

struct Service {
    shared: Arc<Shared>,
    port: u16,
    token: String,
}

static SERVICE: OnceLock<Service> = OnceLock::new();

/// 快捷键只在卡片已经能点的时候算数。
static HOTKEYS_ARMED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub port: u16,
    pub token: String,
}

/// 起端点：上次用的端口还空着就用它。在开关打开之前，它把每个请求都立刻交回终端。
pub fn start(ctx: egui::Context) -> Result<(), String> {
    if SERVICE.get().is_some() {
        return Ok(());
    }
    let path = crate::model::config_dir().join(config::CONFIG_FILE_NAME);
    let (mut saved, mut changed) = config::load_config(&path)?;
    let repaint = ctx.clone();
    let notify: server::Notify = Arc::new(move |event| {
        // 只有「要显示/要收掉」这两种事件；界面每帧自己从队列里读，所以这里只需要叫醒它。
        if matches!(event, ApprovalEvent::Requested(_) | ApprovalEvent::Closed { .. }) {
            repaint.request_repaint();
        }
    });
    let (shared, port) = server::listen(saved.port, saved.token.clone(), WAIT_LIMIT, notify)?;
    if port != saved.port {
        // 保存的端口被占了：钩子要用新端口重装一次。
        saved.port = port;
        changed = true;
    }
    if changed {
        config::save_config(&path, &saved)?;
    }
    hotkeys::set_handler(Arc::new(|action| {
        if !HOTKEYS_ARMED.load(Ordering::Relaxed) {
            return;
        }
        let decision = match action {
            HotkeyAction::Allow => Decision::Allow,
            HotkeyAction::Deny => Decision::Deny,
            HotkeyAction::Terminal => Decision::Terminal,
        };
        if let Ok(Some(request)) = pending_first() {
            let _ = decide(request.id, decision, None, None);
        }
    }));
    let _ = SERVICE.set(Service { shared, port, token: saved.token });
    Ok(())
}

/// 把每个等待中的请求交回终端；岛仔退出时调用。
pub fn shutdown() {
    hotkeys::set_actions(Vec::new());
    if let Some(service) = SERVICE.get() {
        service.shared.shut_down();
    }
}

/// 端点的端口与令牌；端点没起来时是 None。
pub fn endpoint() -> Option<Endpoint> {
    SERVICE
        .get()
        .map(|service| Endpoint { port: service.port, token: service.token.clone() })
}

fn service() -> Result<&'static Service, String> {
    SERVICE.get().ok_or_else(|| "审批端点没有启动。".to_string())
}

/// 打开或关掉在岛上审批。关掉时请求直接交回终端。
pub fn set_enabled(enabled: bool) {
    if let Some(service) = SERVICE.get() {
        service.shared.set_enabled(enabled);
    }
}

/// 现在要显示的请求：每个会话最早的一个。
pub fn pending() -> Vec<ApprovalRequest> {
    SERVICE.get().map(|service| service.shared.pending()).unwrap_or_default()
}

fn pending_first() -> Result<Option<ApprovalRequest>, String> {
    Ok(service()?.shared.pending().into_iter().next())
}

/// 回答一个请求。审批用 allow / deny（可带一句给 agent 的话）/ allowAlways / terminal；
/// 提问用 answer 加 answers。
pub fn decide(
    id: u64,
    decision: Decision,
    message: Option<String>,
    answers: Option<Answers>,
) -> Result<(), String> {
    service()?.shared.decide(id, Outcome { decision, message, answers })
}

/// 装上 Claude Code 和 Codex 的钩子。已装过就重写一遍（端口变了会跟着更新）。
pub fn install_hooks() -> InstallReport {
    let Some(endpoint) = endpoint() else {
        return InstallReport { installed: Vec::new(), problems: vec!["审批端点没有启动。".into()] };
    };
    let config = config::ApprovalConfig { port: endpoint.port, token: endpoint.token.clone() };
    hooks::install(&endpoint, &config)
}

/// 摘掉钩子。
pub fn uninstall_hooks() -> InstallReport {
    hooks::uninstall()
}

/// 钩子现在装没装。
pub fn hooks_installed() -> bool {
    hooks::installed()
}

/// 审批小窗的界面状态。由 `App` 持有，每帧调一次 [`ApprovalUi::show`]。
#[derive(Default)]
pub struct ApprovalUi {
    card: CardState,
    open: bool,
    placed: bool,
}

impl ApprovalUi {
    pub fn new() -> Self {
        Self::default()
    }

    /// 有没有卡片正等着回答。
    pub fn busy(&self) -> bool {
        self.open
    }

    /// 画审批小窗。没有待答的请求时把它藏起来。
    pub fn show(&mut self, ctx: &egui::Context, dark: bool) {
        let requests = pending();
        let Some(request) = requests.first().cloned() else {
            HOTKEYS_ARMED.store(false, Ordering::Relaxed);
            if self.open {
                self.open = false;
                self.placed = false;
                hotkeys::set_actions(Vec::new());
            }
            return;
        };
        let queued = requests.len().saturating_sub(1);
        let opening = !self.open;
        self.open = true;
        // 固定高度，内容在里面滚动：窗口每帧跳高跳低比滚动条烦人得多。
        let size = match request.kind {
            decision::Kind::Question => egui::vec2(440.0, 360.0),
            decision::Kind::Permission => egui::vec2(440.0, 208.0),
        };

        let id = egui::ViewportId::from_hash_of("daozai-agent-approval");
        let builder = egui::ViewportBuilder::default()
            .with_title("岛仔 · 审批")
            .with_icon(crate::theme::app_icon())
            .with_inner_size(size)
            .with_resizable(false)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_taskbar(false)
            .with_visible(false);

        let mut action = None;
        {
            // 借用收在这一段里：下面还要读 card 的状态算快捷键。
            let card = &mut self.card;
            let placed = &mut self.placed;

        ctx.show_viewport_immediate(id, builder, |ctx, _class| {
            let original = ctx.style();
            let mut style = (*original).clone();
            style.visuals = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
            ctx.set_style(style);

            if !*placed {
                *placed = true;
                if let Some(position) = top_center(ctx, size) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(position));
                }
            }
            if opening {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.request_repaint();
            }

            action = card::card_ui(ctx, &request, queued, None, dark, card);
        });
        }

        // 卡片能点了才收快捷键；收起或换张卡时先松开，避免误触上一条决定。
        let armed = self.card.armed_now(ctx.input(|input| input.time));
        HOTKEYS_ARMED.store(armed, Ordering::Relaxed);
        hotkeys::set_actions(if armed {
            vec![HotkeyAction::Allow, HotkeyAction::Deny, HotkeyAction::Terminal]
        } else {
            Vec::new()
        });

        if let Some(action) = action {
            let (decision, message, answers) = match action {
                CardAction::Decide(decision) => (decision, None, None),
                CardAction::Deny(message) => (Decision::Deny, message, None),
                CardAction::Answer(answers) => (Decision::Answer, None, Some(answers)),
            };
            let _ = decide(request.id, decision, message, answers);
            ctx.request_repaint();
        }
    }
}

/// 主屏工作区顶部居中。
#[cfg(windows)]
fn top_center(ctx: &egui::Context, size: egui::Vec2) -> Option<egui::Pos2> {
    use windows::Win32::{
        Foundation::RECT,
        UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS},
    };
    let mut work = RECT::default();
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut work as *mut _ as *mut std::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    if ok.is_err() {
        return None;
    }
    let ppp = ctx.pixels_per_point();
    let width = (work.right - work.left) as f32 / ppp;
    let top = work.top as f32 / ppp;
    let x = (work.left as f32 / ppp) + (width - size.x) / 2.0;
    Some(egui::pos2(x.max(0.0), top + 12.0))
}

#[cfg(not(windows))]
fn top_center(_ctx: &egui::Context, _size: egui::Vec2) -> Option<egui::Pos2> {
    None
}

/// 给设置页用的一句话说明：端点在哪、钩子装没装。
pub fn status_line() -> String {
    match endpoint() {
        Some(endpoint) if hooks_installed() => format!("钩子已装，端口 {}", endpoint.port),
        Some(endpoint) => format!("钩子未装，端口 {}", endpoint.port),
        None => "审批端点没有启动".to_string(),
    }
}

/// 测试用：清掉全局状态（只在 `cfg(test)` 下可用），让同一进程里的多个用例互不干扰。
#[cfg(test)]
fn reset_for_tests() {
    if let Some(service) = SERVICE.get() {
        service.shared.shut_down();
    }
    HOTKEYS_ARMED.store(false, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_line_says_what_state_we_are_in() {
        let line = status_line();
        assert!(line.contains("端口") || line.contains("没有启动"));
    }

    #[test]
    fn starting_twice_is_harmless() {
        let ctx = egui::Context::default();
        let first = start(ctx.clone());
        let second = start(ctx);
        assert_eq!(first.is_ok(), second.is_ok(), "重复启动不该报错");
        let endpoint = endpoint().expect("端点应已启动");
        assert!(endpoint.port > 0);
        assert_eq!(endpoint.token.len(), 64);
        reset_for_tests();
    }
}
