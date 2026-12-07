//! 手表当翻页器：把白名单里的导航键注入到**当前前台窗口**。
//!
//! 只做导航键。理由很直接：`SendInput` 是往当时拥有焦点的窗口发按键，
//! 如果白名单里放了 Enter / Ctrl / 字母，一次误触就可能在某终端里执行命令。
//! 导航键最坏也就是让页面滚一下。
//!
//! 提权窗口（UIPI）收不到普通进程的注入，这是 Windows 的硬限制，不绕过。

use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};

/// 白名单：手表只能发这几个键。
///
/// 返回 `None` 表示不在白名单里，调用方应当拒绝。
pub fn vk_for(name: &str) -> Option<u16> {
    match name {
        "left" => Some(0x25),  // VK_LEFT
        "up" => Some(0x26),    // VK_UP
        "right" => Some(0x27), // VK_RIGHT
        "down" => Some(0x28),  // VK_DOWN
        "space" => Some(0x20), // VK_SPACE
        _ => None,
    }
}

fn key_input(vk: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: windows::Win32::UI::Input::KeyboardAndMouse::INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// 模拟按一下（按下 + 抬起）。返回是否真的发出去了。
pub fn tap(vk: u16) -> bool {
    let inputs = [key_input(vk, KEYBD_EVENT_FLAGS(0)), key_input(vk, KEYEVENTF_KEYUP)];
    unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) == inputs.len() as u32 }
}

/// 当前前台窗口的标题，给手表显示「你正在往哪发按键」。
///
/// 拿不到就返回空串。标题可能很长，截到 40 个字符。
pub fn foreground_title() -> String {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return String::new();
        }
        let mut buffer = [0u16; 512];
        let length = GetWindowTextW(hwnd, &mut buffer);
        if length <= 0 {
            return String::new();
        }
        let text = String::from_utf16_lossy(&buffer[..length as usize]);
        text.chars().take(40).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitelist_only_contains_navigation_keys() {
        for name in ["left", "right", "up", "down", "space"] {
            assert!(vk_for(name).is_some(), "{name} 应该在白名单里");
        }
        // 这几个是最危险的，绝不能进白名单。
        for name in ["enter", "tab", "escape", "ctrl", "alt", "win", "a", "delete"] {
            assert!(vk_for(name).is_none(), "{name} 不该被放行");
        }
    }

    #[test]
    fn whitelist_values_are_the_windows_navigation_codes() {
        assert_eq!(vk_for("left"), Some(0x25));
        assert_eq!(vk_for("up"), Some(0x26));
        assert_eq!(vk_for("right"), Some(0x27));
        assert_eq!(vk_for("down"), Some(0x28));
        assert_eq!(vk_for("space"), Some(0x20));
    }
}
