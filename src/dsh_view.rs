//! DSH 原版 Web UI 的 WebView2 薄封装（Windows）。
//!
//! 给 workbench AI 分栏用：找一个岛仔窗口的 HWND，CreateCoreWebView2Controller
//! 铺到指定像素 rect，Navigate 到 `dsh_web::ensure_started()` 的 URL。
//! 只是最小实现：controller 存在 thread_local，UI 线程调用。

#![cfg(windows)]

use std::cell::RefCell;
use std::sync::mpsc;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows62::core::HSTRING;
use windows62::Win32::Foundation::{HWND, RECT};
use windows62::Win32::UI::WindowsAndMessaging::FindWindowW;

thread_local! {
    static VIEW: RefCell<Option<ICoreWebView2Controller>> = const { RefCell::new(None) };
}

fn find_window() -> Option<HWND> {
    unsafe { FindWindowW(&HSTRING::from("岛仔"), None).ok().filter(|h| !h.0.is_null()) }
}

/// 确保 WebView2 已创建并导航到 `url`。返回 Err 文本给 UI 显示。
pub fn ensure(url: &str, x: f32, y: f32, w: f32, h: f32, scale: f32) -> std::result::Result<(), String> {
    let mut need_create = true;
    VIEW.with(|v| { if v.borrow().is_some() { need_create = false; } });
    if need_create {
        let parent = find_window().ok_or_else(|| "找不到岛仔窗口 HWND".to_string())?;
        let (tx, rx) = mpsc::channel();
        unsafe {
            CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
                Box::new(|handler| CreateCoreWebView2Environment(&handler).map_err(webview2_com::Error::WindowsError)),
                Box::new(move |error_code, environment| {
                    error_code?;
                    let _ = tx.send(environment.ok_or_else(|| windows62::core::Error::from(windows62::Win32::Foundation::E_POINTER)));
                    Ok(())
                }),
            ).map_err(|e| format!("建 WebView2 环境: {e:?}"))?;
        }
        let environment = rx.recv().map_err(|_| "WebView2 环境无响应".to_string())?.map_err(|e| format!("WebView2 环境: {e}"))?;
        let (tx, rx) = mpsc::channel();
        unsafe {
            CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
                Box::new(move |handler| environment.CreateCoreWebView2Controller(parent, &handler).map_err(webview2_com::Error::WindowsError)),
                Box::new(move |error_code, controller| {
                    error_code?;
                    let _ = tx.send(controller.ok_or_else(|| windows62::core::Error::from(windows62::Win32::Foundation::E_POINTER)));
                    Ok(())
                }),
            ).map_err(|e| format!("建 WebView2 控制器: {e:?}"))?;
        }
        let controller = rx.recv().map_err(|_| "WebView2 控制器无响应".to_string())?.map_err(|e| format!("WebView2 控制器: {e}"))?;
        unsafe {
            let _ = controller.SetIsVisible(true);
            if let Ok(webview) = controller.CoreWebView2() {
                let _ = webview.Navigate(&HSTRING::from(url));
            }
        }
        VIEW.with(|v| { *v.borrow_mut() = Some(controller); });
    }
    set_bounds(x, y, w, h, scale)
}

/// 把 WebView2 的区域改成 workbench AI 分栏的 body（逻辑 px → 物理 px）。
pub fn set_bounds(x: f32, y: f32, w: f32, h: f32, scale: f32) -> std::result::Result<(), String> {
    VIEW.with(|v| {
        let v = v.borrow();
        let Some(controller) = v.as_ref() else { return Ok(()); };
        unsafe {
            controller.SetBounds(RECT { left: (x * scale) as i32, top: (y * scale) as i32, right: ((x + w) * scale) as i32, bottom: ((y + h) * scale) as i32 })
                .map_err(|e| format!("SetBounds: {e}")).ok();
        }
        Ok(())
    })
}

/// 关闭并清掉（岛仔退出时）。
pub fn close() {
    VIEW.with(|v| {
        if let Some(controller) = v.borrow_mut().take() { unsafe { let _ = controller.Close(); } }
    });
}
