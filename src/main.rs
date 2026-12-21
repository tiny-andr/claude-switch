#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod clipboard;
#[cfg(windows)]
mod ui;

#[cfg(windows)]
use claude_switch::i18n::{self, t, tf};
#[cfg(windows)]
use claude_switch::instance;

#[cfg(windows)]
fn main() {
    // 自升级维护模式：由已校验的新版 GUI 在旧进程退出前以隐藏参数启动，不走单实例锁，
    // 不初始化供应商库，只等待旧进程退出、替换两个 exe 并重新启动新版。
    if let Some(code) = claude_switch::upgrade::run_update_helper_if_requested() {
        std::process::exit(code);
    }
    // 语言必须在任何首帧/错误弹窗之前确定（prefs.json → 系统 UI 语言）。
    let _ = i18n::init_default_language();
    // 锁必须覆盖整个 UI 生命周期，且在其他初始化之前获取。
    let _instance = match instance::InstanceGuard::acquire() {
        Ok(guard) => guard,
        Err(instance::InstanceError::AlreadyRunning) => {
            if !instance::activate_existing_window() {
                show_message(
                    t("start.already_running"),
                    t("app.title"),
                    windows_sys::Win32::UI::WindowsAndMessaging::MB_OK
                        | windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION,
                );
            }
            return;
        }
        Err(err) => {
            let detail = err.to_string();
            show_message(
                &tf("err.lock_failed", &[("err", detail.as_str())]),
                t("app.title"),
                windows_sys::Win32::UI::WindowsAndMessaging::MB_OK
                    | windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONERROR,
            );
            return;
        }
    };
    if let Err(err) = ui::run_ui() {
        show_message(
            &tf("err.start_failed", &[("err", err.as_str())]),
            t("app.title"),
            windows_sys::Win32::UI::WindowsAndMessaging::MB_OK
                | windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONERROR,
        );
    }
}

#[cfg(windows)]
fn show_message(text: &str, caption: &str, flags: u32) {
    let text: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let caption: Vec<u16> = caption.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            flags,
        );
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("ClaudeSwitch GUI is Windows-only; use ClaudeSwitchCli on this platform.");
    std::process::exit(1);
}
