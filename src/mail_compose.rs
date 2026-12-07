//! 快捷写信：一个独立小窗，按热键弹出，填完就发。
//!
//! 取舍：
//! - 不从零做富文本，V1 只有纯文本；附件留到以后。
//! - 主题留空就取正文首行，省一个字段的输入。
//! - 草稿写本地，关窗/崩溃都不丢；**发送成功才清**。
//! - 第一次发信要二次确认，避免热键误触把半截话发出去。
//! - 发送在后台线程做，界面不卡；密码只在发送线程里从凭据管理器取，不留在内存里。

use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};

use eframe::egui::{self, Color32, RichText};

/// 发送状态：界面只读这个。
#[derive(Clone, Debug)]
enum Status {
    Idle,
    Sending,
    Sent(String),
    Failed(String),
}

pub struct Ui {
    open: bool,
    placing: bool,
    to: String,
    subject: String,
    body: String,
    status: Status,
    /// 第一次点发送时置真，再点一次才真的发。
    confirm: bool,
    rx: Option<mpsc::Receiver<Result<String, String>>>,
    /// 草稿有没有未落盘的变化。
    dirty: bool,
    last_save: f64,
}

impl Default for Ui {
    fn default() -> Self {
        let draft = load_draft();
        Self {
            open: false,
            placing: false,
            to: draft.as_ref().map(|draft| draft.to.clone()).unwrap_or_default(),
            subject: draft.as_ref().map(|draft| draft.subject.clone()).unwrap_or_default(),
            body: draft.as_ref().map(|draft| draft.body.clone()).unwrap_or_default(),
            status: Status::Idle,
            confirm: false,
            rx: None,
            dirty: false,
            last_save: 0.0,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct Draft {
    to: String,
    subject: String,
    body: String,
}

fn draft_path() -> std::path::PathBuf {
    crate::model::config_dir().join("mail-compose-draft.json")
}

fn load_draft() -> Option<Draft> {
    let raw = std::fs::read(draft_path()).ok()?;
    serde_json::from_slice(&raw).ok()
}

/// 岛内写信面板用：读回上次的草稿（收件人、主题、正文）。
pub(crate) fn load_draft_public() -> Option<(String, String, String)> {
    load_draft().map(|draft| (draft.to, draft.subject, draft.body))
}

/// 上一次落盘的快照与时间，用于节流。
static DRAFT_STAMP: std::sync::Mutex<Option<(String, String, String, f64)>> =
    std::sync::Mutex::new(None);

/// 岛内写信面板用：内容变了才写，且两秒内最多一次，避免每敲一个字都写盘。
pub(crate) fn save_draft_throttled(to: &str, subject: &str, body: &str, now: f64) {
    let Ok(mut slot) = DRAFT_STAMP.lock() else { return };
    if let Some((prev_to, prev_subject, prev_body, prev_at)) = slot.as_ref() {
        let unchanged = prev_to == to && prev_subject == subject && prev_body == body;
        if unchanged || now - prev_at < 2.0 {
            return;
        }
    }
    save_draft(&Draft { to: to.to_string(), subject: subject.to_string(), body: body.to_string() });
    *slot = Some((to.to_string(), subject.to_string(), body.to_string(), now));
}

/// 岛内写信面板用：发送成功后丢掉草稿。
pub(crate) fn discard_draft() {
    clear_draft();
    if let Ok(mut slot) = DRAFT_STAMP.lock() {
        *slot = None;
    }
}


fn save_draft(draft: &Draft) {
    if let Ok(bytes) = serde_json::to_vec(draft) {
        let path = draft_path();
        // 首次运行或换了数据目录时父目录可能还不存在，先建出来再写。
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = crate::model::atomic_write(&path, &bytes);
    }
}

fn clear_draft() {
    let _ = std::fs::remove_file(draft_path());
}

impl Ui {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// 从设置页/托盘打开：带上剪贴板里最新的一段文字当正文草稿。
    pub fn open_with(&mut self, prefill: Option<String>) {
        if !self.open {
            self.placing = false;
            if self.body.trim().is_empty() {
                if let Some(text) = prefill.filter(|text| text.chars().count() >= 20) {
                    self.body = text;
                    self.dirty = true;
                }
            }
        }
        self.open = true;
    }

    /// 每帧调一次；窗口没开就什么都不做。
    ///
    /// 注意：热键不再由这里消费。热键现在走 `take_toggle()`，由外壳在岛里
    /// 打开写信面板（见 `app::mail_compose_ui`）。这个独立窗口只在外部显式
    /// `open_with()` 时才会出现，保留它是因为 `record` 特性下的样例还用得到。
    pub fn show(&mut self, ctx: &egui::Context, dark: bool) {
        self.poll();
        if !self.open {
            return;
        }

        let id = egui::ViewportId::from_hash_of("daozai-mail-compose");
        let builder = egui::ViewportBuilder::default()
            .with_title("写信 · 岛仔")
            .with_icon(crate::theme::app_icon())
            .with_inner_size([560.0, 440.0])
            .with_min_inner_size([460.0, 360.0]);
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
            state.body_ui(ctx);
        });
    }

    fn poll(&mut self) {
        let Some(rx) = self.rx.as_ref() else { return };
        match rx.try_recv() {
            Ok(Ok(to)) => {
                self.rx = None;
                self.status = Status::Sent(to);
                self.confirm = false;
                self.to.clear();
                self.subject.clear();
                self.body.clear();
                clear_draft();
            }
            Ok(Err(error)) => {
                self.rx = None;
                self.status = Status::Failed(error);
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.rx = None;
                self.status = Status::Failed("发送线程意外退出".into());
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    fn body_ui(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("收件人").size(13.0).color(ui.visuals().weak_text_color()));
                ui.add(
                    egui::TextEdit::singleline(&mut self.to)
                        .hint_text("a@b.com，多个用逗号分隔")
                        .desired_width(f32::INFINITY),
                );
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("主题").size(13.0).color(ui.visuals().weak_text_color()));
                ui.add(
                    egui::TextEdit::singleline(&mut self.subject)
                        .hint_text("留空则取正文首行")
                        .desired_width(f32::INFINITY),
                );
            });
            ui.add_space(6.0);
            let height = (ui.available_height() - 70.0).max(120.0);
            egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut self.body)
                        .hint_text("正文…")
                        .desired_rows(12)
                        .desired_width(f32::INFINITY),
                );
            });

            // 草稿：改了就存，最多两秒一次，避免每敲一个字都写盘。
            if ctx.input(|input| input.events.iter().any(|event| matches!(event, egui::Event::Text(_) | egui::Event::Key { pressed: true, .. }))) {
                self.dirty = true;
            }
            let now = ctx.input(|input| input.time);
            if self.dirty && now - self.last_save > 2.0 {
                self.last_save = now;
                self.dirty = false;
                save_draft(&Draft { to: self.to.clone(), subject: self.subject.clone(), body: self.body.clone() });
            }

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let sending = matches!(self.status, Status::Sending);
                let ready = !self.to.trim().is_empty() && !self.body.trim().is_empty() && !sending;
                let label = if self.confirm { "确认发送" } else { "发送" };
                if ui.add_enabled(ready, egui::Button::new(RichText::new(label).strong())).clicked() {
                    if self.confirm {
                        self.start_send();
                    } else {
                        // 第一次点：先问一次，热键误触不至于把半截话发出去。
                        self.confirm = true;
                    }
                }
                if self.confirm && ui.button("取消").clicked() {
                    self.confirm = false;
                }
                ui.add_space(8.0);
                match &self.status {
                    Status::Idle => {
                        ui.label(RichText::new("Ctrl+Enter 发送 · Esc 关闭").size(12.0).color(ui.visuals().weak_text_color()));
                    }
                    Status::Sending => {
                        ui.label(RichText::new("发送中…").size(12.0));
                    }
                    Status::Sent(to) => {
                        ui.label(RichText::new(format!("已发给 {to}")).size(12.0).color(Color32::from_rgb(58, 160, 92)));
                    }
                    Status::Failed(error) => {
                        ui.label(RichText::new(error.clone()).size(12.0).color(Color32::from_rgb(210, 90, 70)));
                    }
                }
            });

            // 键盘：Ctrl+Enter 发送，Esc 关闭。
            if ctx.input(|input| input.modifiers.ctrl && input.key_pressed(egui::Key::Enter)) {
                if self.confirm {
                    self.start_send();
                } else {
                    self.confirm = true;
                }
            }
            if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
                self.open = false;
            }
        });
    }

    fn start_send(&mut self) {
        let to = self
            .to
            .split(|ch| ch == ',' || ch == ';' || ch == '\n')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>();
        if to.is_empty() {
            self.status = Status::Failed("收件人是空的".into());
            return;
        }
        let subject = if self.subject.trim().is_empty() {
            // 留空取正文首行前 40 字。
            let first = self.body.lines().find(|line| !line.trim().is_empty()).unwrap_or("");
            let mut text: String = first.trim().chars().take(40).collect();
            if text.is_empty() {
                text = "(无主题)".to_string();
            }
            text
        } else {
            self.subject.clone()
        };
        let body = self.body.clone();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.status = Status::Sending;
        self.confirm = false;
        std::thread::spawn(move || {
            let result = (|| -> Result<String, String> {
                let accounts = crate::mail::load_accounts();
                let account = accounts
                    .into_iter()
                    .find(|account| account.enabled)
                    .ok_or("没有已启用的邮箱账号")?;
                let password = crate::mail::secrets::load(&account.email)?;
                crate::mail_send::send(&account, &password, &to, &subject, &body)?;
                Ok(to.first().cloned().unwrap_or_default())
            })();
            let _ = tx.send(result);
        });
    }
}

/// 热键触发：由 `hotkeys` 的回调置位，`take_toggle` 里消费。
static TOGGLE: AtomicBool = AtomicBool::new(false);

/// 岛内写信用：热键按下后由外壳取走这个信号，改为在岛里打开面板。
///
/// 以前热键直接开一个独立小窗（`show` 里的 `ViewportBuilder`）。现在统一走
/// 岛内面板，热键只负责置位，由 `main.rs` 取走并调 `mail_compose_begin`。
pub fn take_toggle() -> bool {
    TOGGLE.swap(false, Ordering::Relaxed)
}
/// 开关（设置里关掉后热键不再登记）。
static ENABLED: AtomicBool = AtomicBool::new(true);
/// 热键编号，跟审批/翻译错开。
const HOTKEY_ID: u32 = 0x5403;
/// 在共用热键模块里的登记号：审批 1、翻译 2、写信 3。
const HOTKEY_OWNER: u32 = 3;

/// 可选的热键：都在小键盘右侧，不挡常用快捷键。
pub const HOTKEYS: [&str; 3] = ["Ctrl+Alt+M", "Ctrl+Shift+M", "Ctrl+Alt+N"];
const VK_CODES: [u32; 3] = [0x4D, 0x4D, 0x4E];

/// 注册热键；`index` 取 [`HOTKEYS`] 的下标。
pub fn init(ctx: &egui::Context, enabled: bool, index: usize) {
    let ctx = ctx.clone();
    crate::hotkeys::set_action(
        HOTKEY_ID,
        Arc::new(move || {
            TOGGLE.store(true, Ordering::Relaxed);
            ctx.request_repaint();
        }),
    );
    set_enabled(enabled, index);
}

pub fn set_enabled(enabled: bool, index: usize) {
    let changed = ENABLED.swap(enabled, Ordering::Relaxed) != enabled;
    if !changed {
        return;
    }
    apply(index);
}

fn apply(index: usize) {
    if !ENABLED.load(Ordering::Relaxed) {
        crate::hotkeys::set_bindings(HOTKEY_OWNER, Vec::new());
        return;
    }
    let index = index.min(VK_CODES.len() - 1);
    let (ctrl, shift) = match index {
        0 => (true, false),
        1 => (true, true),
        _ => (true, false),
    };
    crate::hotkeys::set_bindings(
        HOTKEY_OWNER,
        vec![crate::hotkeys::Binding::new(HOTKEY_ID, ctrl, false, shift, VK_CODES[index])],
    );
}

/// 设置页改了热键：重新登记。
pub fn set_hotkey(index: usize) {
    if ENABLED.load(Ordering::Relaxed) {
        apply(index);
    }
}
