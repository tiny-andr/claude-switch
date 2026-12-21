//! Notification-area (system tray) icon for the lifetime of the GUI process.
//!
//! The icon is owned by the main window's own message loop; no second window, background
//! thread or service is created. It exists while the window is visible, minimised or hidden,
//! and is removed only when the process is really exiting (including session shutdown).
//! Interaction contract:
//!
//! * Left click (or keyboard select) brings the main window back or to the foreground. It
//!   never removes the icon: the tray is where the app lives, not just where it starts.
//! * Hover/keyboard-menu opens a small native menu with Open (default, bold) and Exit.
//! * Closing the main window hides it while a tray icon exists; only Exit tears down the app.
//! * If Explorer restarts, Windows broadcasts the registered `TaskbarCreated` message; the
//!   icon is added again without changing the window's visibility.
//!
//! `TrayIcon::install` only returns `Some` once `Shell_NotifyIconW(NIM_ADD)` succeeded, so the
//! controller never hides the window unless a working tray entry exists to bring it back.
//!
//! Callbacks intentionally use the shell's documented legacy shape (no `NIM_SETVERSION`):
//! the mouse message arrives in `lParam`, and `wParam` is not needed to recognise it. In
//! particular, do not set `NOTIFYICON_VERSION_4` and then require `wParam == NIN_SELECT`:
//! Explorer may keep delivering the classic mouse messages, which made real clicks look like
//! unrelated notifications even though injected version-4 messages worked in a probe.

use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, POINT, WPARAM};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIN_SELECT, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos, GetSystemMetrics, HICON,
    MF_SEPARATOR, MF_STRING, PostMessageW, RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON,
    SetForegroundWindow, SetMenuDefaultItem, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx,
    WM_APP, WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP,
};

/// Private callback message delivered to the main window for icon events.
pub const WM_TRAY_CALLBACK: u32 = WM_APP + 0x70;

/// Identifier of our single icon on the main window, passed as `uID` to the shell.
pub const TRAY_ICON_ID: u32 = 1;

/// `NIN_KEYSELECT` is missing from some windows-sys releases; its value is stable since Vista.
const NIN_KEYSELECT: u32 = 0x0401;

const TRAY_OPEN_CMD: u32 = 0x7101;
const TRAY_EXIT_CMD: u32 = 0x7102;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    /// Left click / keyboard select on the icon: bring the window back.
    Activate,
    /// Right click: show the Open / Exit menu at the cursor.
    ContextMenu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayMenuAction {
    Open,
    Exit,
}

/// Classify a notification-area callback addressed to the main window.
///
/// We register with the shell's default (legacy) callback, so the mouse message itself is
/// delivered in `lParam` — `WM_LBUTTONUP`, `WM_LBUTTONDBLCLK`, `WM_RBUTTONUP`, … — and that is
/// the primary, `wParam`-independent signal used here. Real Explorer callbacks must keep
/// working even if `wParam` is not the icon id, so it is deliberately ignored for this shape.
///
/// A few shell builds deliver the newer `wParam` event codes (`NIN_SELECT`, `NIN_KEYSELECT`,
/// `WM_CONTEXTMENU`) instead. They are accepted as a secondary hint only when `lParam` is
/// not a mouse message; hover and unrelated notifications classify as `None`.
pub fn tray_event(msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<TrayEvent> {
    if msg != WM_TRAY_CALLBACK {
        return None;
    }
    if let Some(event) = mouse_action(lparam as usize as u32) {
        return Some(event);
    }
    match (wparam & 0xFFFF) as u32 {
        NIN_SELECT | NIN_KEYSELECT => Some(TrayEvent::Activate),
        WM_CONTEXTMENU => Some(TrayEvent::ContextMenu),
        _ => None,
    }
}

fn mouse_action(mouse_message: u32) -> Option<TrayEvent> {
    match mouse_message {
        WM_LBUTTONUP | WM_LBUTTONDBLCLK => Some(TrayEvent::Activate),
        WM_RBUTTONUP | WM_CONTEXTMENU => Some(TrayEvent::ContextMenu),
        _ => None,
    }
}

/// `TaskbarCreated` is a runtime-registered message, identical for every process that asks
/// for the same string. Cached once; explorer restart broadcasts it to our hidden window.
pub fn taskbar_created_message() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| {
        let name: Vec<u16> = "TaskbarCreated".encode_utf16().chain(std::iter::once(0)).collect();
        unsafe { RegisterWindowMessageW(name.as_ptr()) }
    })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Owns one notification-area icon and its private `HICON` copy. Dropping removes the icon.
pub struct TrayIcon {
    data: NOTIFYICONDATAW,
    hicon: HICON,
    installed: bool,
}

impl TrayIcon {
    /// Load the executable's own small icon and register it with the shell for `hwnd`.
    /// Returns `None` if either step fails; the caller must then keep normal close semantics
    /// and a visible main window so the app can never become unreachable.
    pub fn install(hwnd: HWND, hinst: HINSTANCE, tooltip: &str) -> Option<Self> {
        if hwnd.is_null() {
            return None;
        }
        unsafe {
            let hicon = super::load_app_icon(
                hinst,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
            ) as HICON;
            if hicon.is_null() {
                return None;
            }
            let mut data = NOTIFYICONDATAW::default();
            data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = hwnd;
            data.uID = TRAY_ICON_ID;
            data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            data.uCallbackMessage = WM_TRAY_CALLBACK;
            data.hIcon = hicon;
            // szTip holds up to 127 characters plus its NUL terminator.
            for (slot, unit) in data.szTip.iter_mut().zip(tooltip.encode_utf16().take(127)) {
                *slot = unit;
            }
            // Stay on the default legacy callback; see the module comment for why.
            if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
                DestroyIcon(hicon);
                return None;
            }
            Some(Self { data, hicon, installed: true })
        }
    }

    /// Re-register after Explorer restarted (the shell forgot every icon it hosted).
    pub fn readd(&mut self) {
        if !self.installed || self.hicon.is_null() {
            return;
        }
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &self.data);
        }
    }

    /// Idempotently remove the icon from the notification area.
    pub fn remove(&mut self) {
        if self.installed {
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &self.data);
            }
            self.installed = false;
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        self.remove();
        if !self.hicon.is_null() {
            unsafe {
                DestroyIcon(self.hicon);
            }
            self.hicon = null_mut();
        }
    }
}

/// Show the native tray context menu at the cursor. Returns the chosen action, or `None` when
/// dismissed. The owner window receives `WM_NULL` afterwards so the next click elsewhere
/// dismisses the menu reliably (the classic notification-area menu requirement).
pub fn show_context_menu(hwnd: HWND, open_label: &str, exit_label: &str) -> Option<TrayMenuAction> {
    if hwnd.is_null() {
        return None;
    }
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        let open = wide(open_label);
        let exit = wide(exit_label);
        AppendMenuW(menu, MF_STRING, TRAY_OPEN_CMD as usize, open.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, TRAY_EXIT_CMD as usize, exit.as_ptr());
        let _ = SetMenuDefaultItem(menu, TRAY_OPEN_CMD, 0);
        let mut pt = POINT { x: 0, y: 0 };
        let _ = GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            hwnd,
            null(),
        ) as u32;
        let _ = DestroyMenu(menu);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        match cmd {
            TRAY_OPEN_CMD => Some(TrayMenuAction::Open),
            TRAY_EXIT_CMD => Some(TrayMenuAction::Exit),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NON_ICON_MESSAGE: LPARAM = 0;

    #[test]
    fn keyboard_select_and_wm_context_menu_shapes_are_still_recognised() {
        assert_eq!(tray_event(WM_TRAY_CALLBACK, NIN_SELECT as usize, NON_ICON_MESSAGE), Some(TrayEvent::Activate));
        assert_eq!(tray_event(WM_TRAY_CALLBACK, NIN_KEYSELECT as usize, NON_ICON_MESSAGE), Some(TrayEvent::Activate));
        assert_eq!(
            tray_event(WM_TRAY_CALLBACK, (NIN_SELECT as usize) | ((TRAY_ICON_ID as usize) << 16), NON_ICON_MESSAGE),
            Some(TrayEvent::Activate),
            "the high word carries the icon id and must not disturb classification"
        );
        assert_eq!(tray_event(WM_TRAY_CALLBACK, WM_CONTEXTMENU as usize, NON_ICON_MESSAGE), Some(TrayEvent::ContextMenu));
    }

    #[test]
    fn legacy_mouse_messages_activate_and_open_the_menu_regardless_of_wparam() {
        // This is the shape Explorer actually delivers for the default callback. The mouse
        // message lives in lParam; wParam may be the icon id, zero, or omitted entirely.
        for wparam in [0usize, 0xFFFF, TRAY_ICON_ID as usize, 0x0203] {
            assert_eq!(
                tray_event(WM_TRAY_CALLBACK, wparam, WM_LBUTTONUP as LPARAM),
                Some(TrayEvent::Activate),
                "left click on the tray icon must restore for wParam={wparam:#x}"
            );
            assert_eq!(
                tray_event(WM_TRAY_CALLBACK, wparam, WM_LBUTTONDBLCLK as LPARAM),
                Some(TrayEvent::Activate),
                "double click on the tray icon must restore for wParam={wparam:#x}"
            );
            assert_eq!(
                tray_event(WM_TRAY_CALLBACK, wparam, WM_RBUTTONUP as LPARAM),
                Some(TrayEvent::ContextMenu),
                "right click on the tray icon must open the menu for wParam={wparam:#x}"
            );
        }
        // Hover and unrelated private messages never trigger an action.
        for quiet in [0u32, 0x0200 /* WM_MOUSEMOVE */, 0x0201 /* WM_LBUTTONDOWN */, 0x0204 /* WM_RBUTTONDOWN */, 0x020A /* WM_MOUSEWHEEL */] {
            assert_eq!(tray_event(WM_TRAY_CALLBACK, TRAY_ICON_ID as usize, quiet as LPARAM), None);
        }
        assert_eq!(tray_event(WM_APP + 0x71, NIN_SELECT as usize, NON_ICON_MESSAGE), None);
        assert_eq!(tray_event(WM_LBUTTONUP, TRAY_ICON_ID as usize, NON_ICON_MESSAGE), None);
        assert_eq!(tray_event(WM_LBUTTONUP, TRAY_ICON_ID as usize, WM_LBUTTONUP as LPARAM), None);
    }

    #[test]
    fn taskbar_created_message_is_stable_and_nonzero() {
        let first = taskbar_created_message();
        assert_ne!(first, 0);
        assert_eq!(first, taskbar_created_message());
        assert_ne!(first, WM_TRAY_CALLBACK);
    }
}