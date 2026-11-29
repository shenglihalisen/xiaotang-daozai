//! 全程序共用的全局快捷键。
//!
//! 只在需要的时候注册（审批卡片显示期间、翻译窗口打开期间），用完立刻释放——
//! 其余时间这几个键属于别的程序。按下之后按 id 交回各自的模块，和点按钮完全一样。
//!
//! 用 `RegisterHotKey` 而不是低级键盘钩子：不拦截、不改键，注册不上就是注册不上，
//! 被别的程序占着的组合跳过即可，界面上还有按钮可点。

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
};

/// 一个组合键。`vk` 是虚拟键码（`VK_*`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    /// 交回时用的编号，由调用方自己约定，全局唯一。
    pub id: u32,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub vk: u32,
}

impl Binding {
    pub const fn new(id: u32, ctrl: bool, alt: bool, shift: bool, vk: u32) -> Self {
        Self { id, ctrl, alt, shift, vk }
    }
}

struct State {
    thread: Option<u32>,
    /// 按「谁要的」分开存：一个模块清空自己的组合键，不能顺手把别人的也清掉。
    owners: BTreeMap<u32, Vec<Binding>>,
    /// 这次真正注册成功的 id。
    registered: Vec<u32>,
    /// 每个 id 按下之后做什么。
    actions: HashMap<u32, Arc<dyn Fn() + Send + Sync>>,
}

fn state() -> MutexGuard<'static, State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE
        .get_or_init(|| {
            Mutex::new(State {
                thread: None,
                owners: BTreeMap::new(),
                registered: Vec::new(),
                actions: HashMap::new(),
            })
        })
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// 某个 id 被按下之后做什么。id 由各模块自己约定，全局唯一。
pub fn set_action(id: u32, action: Arc<dyn Fn() + Send + Sync>) {
    state().actions.insert(id, action);
}

/// 某个模块想要哪些组合键；空列表表示它自己全部释放，**不影响别人**。
pub fn set_bindings(owner: u32, bindings: Vec<Binding>) {
    let (thread, start) = {
        let mut state = state();
        if state.owners.get(&owner) == Some(&bindings) {
            return;
        }
        if bindings.is_empty() {
            state.owners.remove(&owner);
        } else {
            state.owners.insert(owner, bindings);
        }
        let wanted = union(&state.owners);
        let start = state.thread.is_none() && !wanted.is_empty();
        (state.thread, start)
    };
    if start {
        imp::start();
    } else if let Some(thread) = thread {
        imp::refresh(thread);
    }
}

/// 各模块要的组合键合在一起，按 id 去重。
fn union(owners: &BTreeMap<u32, Vec<Binding>>) -> Vec<Binding> {
    let mut out: Vec<Binding> = Vec::new();
    for bindings in owners.values() {
        for binding in bindings {
            if !out.iter().any(|known| known.id == binding.id) {
                out.push(*binding);
            }
        }
    }
    out
}

/// 这个组合键现在是不是真的注册上了。界面上用它显示「被占用」。
pub fn is_registered(id: u32) -> bool {
    state().registered.contains(&id)
}

fn dispatch(id: u32) {
    // 先把回调克隆出来再放锁：处理函数里可能又要注册/释放别的组合键。
    let action = state().actions.get(&id).cloned();
    if let Some(action) = action {
        action();
    }
}

fn wanted() -> Vec<Binding> {
    let state = state();
    union(&state.owners)
}

/// 记下这次实际注册成功的 id，下次释放时按它来。
fn commit(registered: Vec<u32>) {
    state().registered = registered;
}

fn registered() -> Vec<u32> {
    state().registered.clone()
}

#[cfg(windows)]
mod imp {
    use super::{commit, dispatch, registered, wanted, Binding};
    use windows::Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::Threading::GetCurrentThreadId,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    };

    const REFRESH_MESSAGE: u32 = WM_APP + 0x71;
    const MOD_NOREPEAT: HOT_KEY_MODIFIERS = HOT_KEY_MODIFIERS(0x4000);

    pub(super) fn start() {
        let _ = std::thread::Builder::new().name("daozai-hotkeys".into()).spawn(run);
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
                WM_HOTKEY => dispatch(message.wParam.0 as u32),
                _ => {}
            }
        }
    }

    fn modifiers(binding: &Binding) -> HOT_KEY_MODIFIERS {
        let mut modifiers = MOD_NOREPEAT;
        if binding.ctrl {
            modifiers |= MOD_CONTROL;
        }
        if binding.alt {
            modifiers |= MOD_ALT;
        }
        if binding.shift {
            modifiers |= MOD_SHIFT;
        }
        modifiers
    }

    /// 按当前想要的列表重排注册。被别的程序占着的那几个跳过，界面上的按钮照样能用。
    fn register() {
        unsafe {
            for id in registered() {
                let _ = UnregisterHotKey(HWND::default(), id as i32);
            }
            let mut live = Vec::new();
            for binding in wanted() {
                if RegisterHotKey(HWND::default(), binding.id as i32, modifiers(&binding), binding.vk).is_ok() {
                    live.push(binding.id);
                }
            }
            commit(live);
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
    fn one_owner_clearing_does_not_take_the_others_down() {
        let approval = Binding::new(0x5301, true, true, false, 0x59);
        let translation = Binding::new(0x5401, true, false, true, 0x46);
        set_bindings(1, vec![approval]);
        set_bindings(2, vec![translation]);
        assert_eq!(wanted().len(), 2);

        // 审批收起自己那张卡片时只清自己的，翻译的组合键必须还在。
        set_bindings(1, Vec::new());
        let left = wanted();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, translation.id);

        set_bindings(2, Vec::new());
        assert!(wanted().is_empty());
    }

    #[test]
    fn the_same_list_twice_changes_nothing() {
        let binding = Binding::new(0x5401, true, false, true, 0x46);
        set_bindings(2, vec![binding]);
        set_bindings(2, vec![binding]);
        assert_eq!(wanted().len(), 1);
        set_bindings(2, Vec::new());
    }

    #[test]
    fn bindings_carry_their_own_id() {
        let binding = Binding::new(7, true, true, false, 0x59);
        assert_eq!((binding.id, binding.ctrl, binding.vk), (7, true, 0x59));
    }
}
