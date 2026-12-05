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
mod http;
pub mod preview;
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
pub use decision::{Answers, Decision, Kind};
pub use hooks::InstallReport;
pub use preview::ApprovalPreview;
pub use queue::{ApprovalRequest, CloseReason};


use eframe::egui;

use card::CardState;
use crate::hotkeys::Binding;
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
/// 在共用热键模块里的登记号：审批占 1，翻译占 2，互不覆盖。
const HOTKEY_OWNER: u32 = 1;
/// 卡片三个动作的组合键编号（`Ctrl+Alt+Y` / `N` / `T`）。
const ALLOW_HOTKEY: u32 = 0x5301;
const DENY_HOTKEY: u32 = 0x5302;
const TERMINAL_HOTKEY: u32 = 0x5303;
const VK_Y: u32 = 0x59;
const VK_N: u32 = 0x4E;
const VK_T: u32 = 0x54;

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
    // 每个动作单独登记，别的模块登记自己的不会把这三个顶掉。
    for (id, decision) in [
        (ALLOW_HOTKEY, Decision::Allow),
        (DENY_HOTKEY, Decision::Deny),
        (TERMINAL_HOTKEY, Decision::Terminal),
    ] {
        crate::hotkeys::set_action(
            id,
            Arc::new(move || {
                if !HOTKEYS_ARMED.load(Ordering::Relaxed) {
                    return;
                }
                if let Ok(Some(request)) = pending_first() {
                    let _ = decide(request.id, decision, None, None);
                }
            }),
        );
    }
    // 开关立刻按设置生效：界面第一帧要等一会儿，这期间来的请求不能因为还写着「关」而被交回终端。
    shared.set_enabled(crate::model::Settings::load().agent_approval);
    let _ = SERVICE.set(Service { shared, port, token: saved.token });
    Ok(())
}

/// 把每个等待中的请求交回终端；岛仔退出时调用。
pub fn shutdown() {
    crate::hotkeys::set_bindings(HOTKEY_OWNER, Vec::new());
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
    /// 上一帧量到的卡片高度：窗口跟着内容长，不滚动。
    height: f32,
    /// 卡片刚换上来之后连发几帧「显示」，用来自愈窗口创建命令丢失。
    frames: u8,
    /// 当前显示的是哪一张卡。换卡（或从隐藏里回来）必须重新发「显示」，
    /// 否则窗口会存在但不可见——上一张卡被对端挂断撤掉时界面收不到重绘，`open` 会一直留着真。
    shown_id: Option<u64>,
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
            if self.open || self.shown_id.is_some() {
                self.open = false;
                self.placed = false;
                self.shown_id = None;
                crate::hotkeys::set_bindings(HOTKEY_OWNER, Vec::new());
            }
            return;
        };
        let queued = requests.len().saturating_sub(1);
        // 「这张卡是不是刚换上来」比「窗口之前开没开」可靠：换卡一定要重新显示。
        let fresh = self.shown_id != Some(request.id);
        if fresh {
            self.placed = false;
            self.frames = 0;
        }
        self.shown_id = Some(request.id);
        self.open = true;
        // 宽度固定；高度按内容量，量到变化超过 2px 才改窗口，免得每帧抖。
        let width = card::CARD_WIDTH;
        let height = if self.height > 0.0 { self.height } else { 190.0 };
        let size = egui::vec2(width, height);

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
            let state = &mut *self;
            ctx.show_viewport_immediate(id, builder, |ctx, _class| {
                let original = ctx.style();
                let mut style = (*original).clone();
                style.visuals = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
                ctx.set_style(style);

                if !state.placed {
                    state.placed = true;
                    if let Some(position) = card_position(ctx, size) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(position));
                    }
                }
                // 连发三帧：第一次显示时窗口可能还没建好，命令会丢。
                if fresh || state.frames < 3 {
                    state.frames = state.frames.saturating_add(1);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.request_repaint();
                }

                let outcome = card::card_ui(ctx, &request, queued, None, dark, &mut state.card);
                action = outcome.action;
                if (outcome.height - state.height).abs() > 2.0 {
                    state.height = outcome.height;
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                        card::CARD_WIDTH,
                        outcome.height,
                    )));
                }
            });
        }

        // 卡片能点了才收快捷键；收起或换张卡时先松开，避免误触上一条决定。
        let armed = self.card.armed_now(ctx.input(|input| input.time));
        HOTKEYS_ARMED.store(armed, Ordering::Relaxed);
        crate::hotkeys::set_bindings(HOTKEY_OWNER, if armed {
            vec![
                Binding::new(ALLOW_HOTKEY, true, true, false, VK_Y),
                Binding::new(DENY_HOTKEY, true, true, false, VK_N),
                Binding::new(TERMINAL_HOTKEY, true, true, false, VK_T),
            ]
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
fn card_position(ctx: &egui::Context, size: egui::Vec2) -> Option<egui::Pos2> {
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
    let left = work.left as f32 / ppp;
    let width = (work.right - work.left) as f32 / ppp;
    let top = work.top as f32 / ppp;
    let height = (work.bottom - work.top) as f32 / ppp;
    // 卡片跟着岛仔的停靠边走：停在左右边缘时，卡片出现在岛体旁边，而不是顶上居中。
    let settings = crate::model::Settings::load();
    let scale = settings.island_scale();
    let side_thickness = crate::side_dock::SIDE_BAR_W * scale + 10.0;
    let centered_x = left + (width - size.x) / 2.0;
    let centered_y = top + ((height - size.y) / 2.0).max(0.0);
    let position = match settings.dock {
        crate::model::Dock::Top => egui::pos2(centered_x.max(0.0), top + top_gap()),
        crate::model::Dock::Bottom => egui::pos2(centered_x.max(0.0), top + height - size.y - 12.0),
        crate::model::Dock::Left => {
            egui::pos2((left + side_thickness).max(0.0), centered_y)
        }
        crate::model::Dock::Right => {
            egui::pos2(left + width - size.x - side_thickness, centered_y)
        }
    };
    Some(position)
}

#[cfg(not(windows))]
fn card_position(_ctx: &egui::Context, _size: egui::Vec2) -> Option<egui::Pos2> {
    None
}

/// 往下让多少：岛仔停在顶部时，卡片要让开岛体（收起药丸高 30，可缩放到 140%），
/// 不能压在它上面；停在别的边时只留一点边距。
fn top_gap() -> f32 {
    let settings = crate::model::Settings::load();
    top_gap_for(settings.dock, settings.minimal, settings.island_scale())
}

/// 纯函数版本：测试不该去看用户真实设置里岛停在哪一边。
fn top_gap_for(dock: crate::model::Dock, minimal: bool, scale: f32) -> f32 {
    if dock != crate::model::Dock::Top {
        return 12.0;
    }
    let bar = if minimal { crate::app::BAR_H_MIN } else { crate::app::BAR_H };
    // 岛体本身 + 药丸上下的柔光/描边余量，再加 10 的空隙。
    bar * scale + 16.0 + 10.0
}

#[cfg(test)]
mod placement_tests {
    #[test]
    fn the_card_clears_the_island() {
        // 用纯函数算：岛在顶部、非极简、100% 缩放。
        let gap = super::top_gap_for(crate::model::Dock::Top, false, 1.0);
        assert!(gap >= 45.0, "要给岛体让出空间，实际 {gap}");
        assert!(gap <= 90.0, "别让到半个屏幕，实际 {gap}");
    }
}

/// 给设置页用的一句话说明：端点在哪、钩子装没装。
pub fn status_line() -> String {
    match endpoint() {
        Some(endpoint) if hooks_installed() => format!("钩子已装，端口 {}", endpoint.port),
        Some(endpoint) => format!("钩子未装，端口 {}", endpoint.port),
        None => "审批端点没有启动".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_line_says_what_state_we_are_in() {
        let line = status_line();
        assert!(line.contains("端口") || line.contains("没有启动"));
    }

    /// 端点会把配置写到 `config_dir()`；用例一律指到临时目录，不碰真实配置。
    struct TempData(std::path::PathBuf);

    impl Drop for TempData {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_data(name: &str) -> TempData {
        let dir = std::env::temp_dir().join(format!("daozai-approval-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("DAOZAI_DATA_DIR", &dir);
        TempData(dir)
    }

    /// 真起端点、真发一条钩子请求、真点一次允许，看 agent 那头收到什么。
    fn post_hook(port: u16, token: &str, path: &str, body: &str) -> String {
        use std::io::{Read, Write};
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).expect("连接端点");
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .expect("设超时");
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).expect("发请求");
        stream.flush().expect("冲缓冲");
        let mut answer = String::new();
        stream.read_to_string(&mut answer).expect("读回答");
        answer
    }

    fn wait_for_card() -> ApprovalRequest {
        for _ in 0..300 {
            if let Some(request) = pending().first().cloned() {
                return request;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("卡片一直没出现");
    }

    #[test]
    fn a_hook_request_waits_for_the_card_and_gets_the_decision() {
        let _data = temp_data("e2e");
        start(egui::Context::default()).expect("起端点");
        let endpoint = endpoint().expect("端点");
        set_enabled(true);

        let port = endpoint.port;
        let token = endpoint.token.clone();
        let body = r#"{"session_id":"e2e","tool_name":"Bash","tool_input":{"command":"npm test","description":"跑测试"}}"#;
        let handle = std::thread::spawn(move || post_hook(port, &token, "/claude/permission-request", body));

        let request = wait_for_card();
        assert_eq!(request.tool_name, "Bash");
        assert_eq!(request.agent, decision::Agent::ClaudeCode);
        assert_eq!(request.kind, decision::Kind::Permission);
        assert_eq!(request.tool_input["command"], "npm test");

        decide(request.id, Decision::Allow, None, None).expect("允许");
        let answer = handle.join().expect("请求线程");
        assert!(answer.contains("200 OK"), "状态行：{answer}");
        assert!(answer.contains(r#""behavior":"allow""#), "回答体：{answer}");
        assert!(pending().is_empty(), "回答之后不该再有卡片");
        set_enabled(false);
    }

    #[test]
    fn with_approvals_off_the_hook_is_handed_back_at_once() {
        let _data = temp_data("off");
        start(egui::Context::default()).expect("起端点");
        let endpoint = endpoint().expect("端点");
        set_enabled(false);

        let body = r#"{"session_id":"off","tool_name":"Bash","tool_input":{"command":"ls"}}"#;
        let answer = post_hook(endpoint.port, &endpoint.token, "/claude/permission-request", body);
        assert!(answer.contains("200 OK"), "状态行：{answer}");
        assert!(answer.trim_end().ends_with("{}"), "关着时应立刻交回终端：{answer}");
        assert!(pending().is_empty());
    }

    #[test]
    fn a_request_without_the_token_is_refused() {
        let _data = temp_data("token");
        start(egui::Context::default()).expect("起端点");
        let endpoint = endpoint().expect("端点");
        set_enabled(true);
        let body = r#"{"session_id":"x","tool_name":"Bash","tool_input":{}}"#;
        let answer = post_hook(endpoint.port, "wrong", "/claude/permission-request", body);
        assert!(answer.contains("401"), "应回 401：{answer}");
        assert!(pending().is_empty());
        set_enabled(false);
    }

    #[test]
    fn starting_twice_is_harmless() {
        let _data = temp_data("twice");
        let ctx = egui::Context::default();
        let first = start(ctx.clone());
        let second = start(ctx);
        assert_eq!(first.is_ok(), second.is_ok(), "重复启动不该报错");
        let endpoint = endpoint().expect("端点应已启动");
        assert!(endpoint.port > 0);
        assert_eq!(endpoint.token.len(), 64);
    }
}
