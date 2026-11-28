//! 审批卡片的全局快捷键。
//!
//! 只在卡片显示时注册，卡片一收就立刻释放——其余时间这几个键属于别的程序。
//! 按下之后交回界面，和点按钮完全一样。

use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    Allow,
    Deny,
    Terminal,
}

impl HotkeyAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Allow => "Ctrl+Alt+Y 允许",
            Self::Deny => "Ctrl+Alt+N 拒绝",
            Self::Terminal => "Ctrl+Alt+T 去终端",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Allow => 0,
            Self::Deny => 1,
            Self::Terminal => 2,
        }
    }

    fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::Allow),
            1 => Some(Self::Deny),
            2 => Some(Self::Terminal),
            _ => None,
        }
    }
}

struct State {
    thread: Option<u32>,
    wanted: Vec<HotkeyAction>,
    handler: Option<std::sync::Arc<dyn Fn(HotkeyAction) + Send + Sync>>,
}

fn state() -> MutexGuard<'static, State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE
        .get_or_init(|| Mutex::new(State { thread: None, wanted: Vec::new(), handler: None }))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// 按下快捷键之后做什么。只设一次。
pub fn set_handler(handler: std::sync::Arc<dyn Fn(HotkeyAction) + Send + Sync>) {
    state().handler = Some(handler);
}

/// 现在要注册哪些快捷键；空列表表示全部释放。
pub fn set_actions(actions: Vec<HotkeyAction>) {
    let (thread, start) = {
        let mut state = state();
        if state.wanted == actions {
            return;
        }
        state.wanted = actions;
        let start = state.thread.is_none() && !state.wanted.is_empty();
        (state.thread, start)
    };
    if start {
        imp::start();
    } else if let Some(thread) = thread {
        imp::refresh(thread);
    }
}

fn dispatch(action: HotkeyAction) {
    // 先把回调克隆出来再放锁：处理函数里可能又会回头问审批队列。
    let handler = state().handler.clone();
    if let Some(handler) = handler {
        handler(action);
    }
}

fn wanted() -> Vec<HotkeyAction> {
    state().wanted.clone()
}

fn action_for(id: usize) -> Option<HotkeyAction> {
    let index = id.checked_sub(1)?;
    HotkeyAction::from_index(index)
}

#[cfg(windows)]
/// 每个动作的注册 id：1 = 允许，2 = 拒绝，3 = 去终端。
const FIRST_ID: usize = 1;

#[cfg(windows)]
mod imp {
    use super::{action_for, dispatch, wanted, FIRST_ID};
    use windows::Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::Threading::GetCurrentThreadId,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    };

    const REFRESH_MESSAGE: u32 = WM_APP + 0x71;
    const MOD_NOREPEAT: HOT_KEY_MODIFIERS = HOT_KEY_MODIFIERS(0x4000);

    /// 每个动作的键：VK_Y / VK_N / VK_T，都配 Ctrl+Alt。
    fn key_of(index: usize) -> u32 {
        match index {
            0 => 0x59,
            1 => 0x4E,
            _ => 0x54,
        }
    }

    pub(super) fn start() {
        let _ = std::thread::Builder::new().name("daozai-approval-hotkeys".into()).spawn(run);
    }

    pub(super) fn refresh(thread: u32) {
        unsafe {
            let _ = PostThreadMessageW(thread, REFRESH_MESSAGE, WPARAM(0), LPARAM(0));
        }
    }

    fn run() {
        let thread = unsafe { GetCurrentThreadId() };
        {
            // 先把线程消息队列建起来，否则别的线程投不进来。
            let mut message = MSG::default();
            unsafe {
                let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
            }
        }
        super::state().thread = Some(thread);
        register();

        let mut message = MSG::default();
        while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
            match message.message {
                REFRESH_MESSAGE => register(),
                WM_HOTKEY => {
                    if let Some(action) = action_for(message.wParam.0) {
                        dispatch(action);
                    }
                }
                _ => {}
            }
        }
    }

    /// 按当前想要的列表重排注册。被别的程序占着的那几个跳过，按钮照样能用。
    fn register() {
        unsafe {
            for index in 0..3 {
                let _ = UnregisterHotKey(HWND::default(), (FIRST_ID + index) as i32);
            }
            for action in wanted() {
                let index = action.index();
                let _ = RegisterHotKey(
                    HWND::default(),
                    (FIRST_ID + index) as i32,
                    MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                    key_of(index),
                );
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub(super) fn start() {}
    pub(super) fn refresh(_thread: u32) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_round_trips_through_its_id() {
        for action in [HotkeyAction::Allow, HotkeyAction::Deny, HotkeyAction::Terminal] {
            assert_eq!(action_for(action.index() + 1), Some(action));
        }
        assert_eq!(action_for(0), None);
        assert_eq!(action_for(9), None);
    }

    #[test]
    fn setting_the_same_list_twice_is_a_no_op() {
        let before = wanted();
        set_actions(before.clone());
        assert_eq!(wanted(), before);
    }
}
