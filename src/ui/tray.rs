//! Notification-area (system tray) icon for the lifetime of the GUI process.
//!
//! The icon is owned by the main window's own message loop; no second window, background
//! thread or service is created. It exists while the window is visible, minimised or hidden,
//! and is removed only when the process is really exiting (including session shutdown).
//! Interaction contract:
//!
//! * Left click (or keyboard select) brings the main window back or to the foreground. It
//!   never removes the icon: the tray is where the app lives, not just where it starts.
//! * Right click opens a dynamic native menu: every visible provider is a top-level submenu
//!   whose models are applied with one click; the active provider and its active model are
//!   check-marked. Below them are Check for updates, Show main window, Open Tools panel and
//!   Exit, separated into groups.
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
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_ERROR, NIIF_INFO, NIIF_WARNING, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NIN_SELECT, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos, GetSystemMetrics, HICON,
    MF_CHECKED, MF_DISABLED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    PostMessageW, RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON, SetForegroundWindow,
    SetMenuDefaultItem, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx, WM_APP, WM_CONTEXTMENU,
    WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP,
};

/// Private callback message delivered to the main window for icon events.
pub const WM_TRAY_CALLBACK: u32 = WM_APP + 0x70;

/// Identifier of our single icon on the main window, passed as `uID` to the shell.
pub const TRAY_ICON_ID: u32 = 1;

/// `NIN_KEYSELECT` is missing from some windows-sys releases; its value is stable since Vista.
const NIN_KEYSELECT: u32 = 0x0401;

/// First command id handed to `TrackPopupMenuEx(TPM_RETURNCMD)`. Private to our popup; the
/// remaining ids are consecutive entries in the plan's action table.
const COMMAND_BASE: u32 = 0x7200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    /// Left click / keyboard select on the icon: bring the window back.
    Activate,
    /// Right click: show the provider / action menu at the cursor.
    ContextMenu,
}

/// What a chosen tray menu entry asks the controller to do. Provider/model selections are
/// applied through the same `AppService` as the window, never through a second write path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayMenuAction {
    Apply { provider_id: u64, model: String },
    CheckUpdate,
    Open,
    OpenTools,
    Exit,
}

/// One visible provider as shown in the tray. `current` and `current_model` describe Claude
/// Code's actual on-disk configuration, not a remembered click history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayProvider {
    pub id: u64,
    pub name: String,
    pub models: Vec<String>,
    pub current: bool,
    /// The active primary model, only when it belongs to this provider's model list.
    pub current_model: Option<String>,
}

impl TrayProvider {
    pub fn marks_model(&self, model: &str) -> bool {
        self.current && self.current_model.as_deref() == Some(model)
    }
}

/// Localized labels and data needed to build one popup. The controller fills this from the
/// current vault, disk inspection and language; the tray module only lays it out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayMenuModel {
    pub providers: Vec<TrayProvider>,
    pub no_providers_label: String,
    pub no_models_label: String,
    pub update_label: String,
    pub update_enabled: bool,
    pub open_label: String,
    pub tools_label: String,
    pub exit_label: String,
}

/// One top-level entry in the planned popup. Labels are already escaped for Win32 menus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayEntry {
    Submenu { label: String, checked: bool, items: Vec<TrayLeaf> },
    Action { label: String, action: TrayMenuAction },
    Disabled { label: String },
    Separator,
}

/// One provider-submenu row. `action: None` is a disabled informational row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayLeaf {
    pub label: String,
    pub checked: bool,
    pub action: Option<TrayMenuAction>,
}

/// Win32 menus treat `&` as an accelerator marker; visible names must double it to show it.
fn menu_label(text: &str) -> String {
    text.replace('&', "&&")
}

/// Pure menu layout shared by the controller and tests. Top-level order is fixed by product
/// design: providers, Check for updates, separator, Show main window / Open Tools, separator,
/// Exit. The active provider gets a check on its submenu and its active model a check inside.
pub fn plan_menu(model: &TrayMenuModel) -> Vec<TrayEntry> {
    let mut entries = Vec::new();
    if model.providers.is_empty() {
        entries.push(TrayEntry::Disabled { label: menu_label(&model.no_providers_label) });
    }
    for provider in &model.providers {
        let items = if provider.models.is_empty() {
            vec![TrayLeaf {
                label: menu_label(&model.no_models_label),
                checked: false,
                action: None,
            }]
        } else {
            provider
                .models
                .iter()
                .map(|name| TrayLeaf {
                    label: menu_label(name),
                    checked: provider.marks_model(name),
                    action: Some(TrayMenuAction::Apply {
                        provider_id: provider.id,
                        model: name.clone(),
                    }),
                })
                .collect()
        };
        entries.push(TrayEntry::Submenu {
            label: menu_label(&provider.name),
            checked: provider.current,
            items,
        });
    }
    if model.update_enabled {
        entries.push(TrayEntry::Action {
            label: menu_label(&model.update_label),
            action: TrayMenuAction::CheckUpdate,
        });
    } else {
        entries.push(TrayEntry::Disabled { label: menu_label(&model.update_label) });
    }
    entries.push(TrayEntry::Separator);
    entries.push(TrayEntry::Action {
        label: menu_label(&model.open_label),
        action: TrayMenuAction::Open,
    });
    entries.push(TrayEntry::Action {
        label: menu_label(&model.tools_label),
        action: TrayMenuAction::OpenTools,
    });
    entries.push(TrayEntry::Separator);
    entries.push(TrayEntry::Action {
        label: menu_label(&model.exit_label),
        action: TrayMenuAction::Exit,
    });
    entries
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

/// Visual severity of a native tray notification. Never carries secrets: callers pass only
/// status text such as a provider/model name or a check-update summary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayNoticeKind {
    Info,
    Warning,
    Error,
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

    /// Show a native notification balloon/toast for this icon. The persistent icon data is
    /// left untouched; only a copy with `NIF_INFO` is sent to `NIM_MODIFY`. Titles and bodies
    /// are truncated to the shell's UTF-16 limits. Returns whether the shell accepted it.
    pub fn notify(&self, title: &str, body: &str, kind: TrayNoticeKind) -> bool {
        if !self.installed || self.data.hWnd.is_null() {
            return false;
        }
        let mut data = self.data;
        data.uFlags = NIF_INFO;
        data.szInfo.fill(0);
        data.szInfoTitle.fill(0);
        // Leave room for the terminating NUL in both fixed arrays.
        for (slot, unit) in data.szInfoTitle.iter_mut().zip(title.encode_utf16().take(63)) {
            *slot = unit;
        }
        for (slot, unit) in data.szInfo.iter_mut().zip(body.encode_utf16().take(255)) {
            *slot = unit;
        }
        data.dwInfoFlags = match kind {
            TrayNoticeKind::Info => NIIF_INFO,
            TrayNoticeKind::Warning => NIIF_WARNING,
            TrayNoticeKind::Error => NIIF_ERROR,
        };
        data.Anonymous.uTimeout = 10_000;
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) != 0 }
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
pub fn show_context_menu(hwnd: HWND, model: &TrayMenuModel) -> Option<TrayMenuAction> {
    if hwnd.is_null() {
        return None;
    }
    let plan = plan_menu(model);
    let mut actions: Vec<TrayMenuAction> = Vec::new();
    let mut open_command: Option<u32> = None;
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        let mut failed = false;
        for entry in &plan {
            if failed {
                break;
            }
            match entry {
                TrayEntry::Separator => {
                    if AppendMenuW(menu, MF_SEPARATOR, 0, null()) == 0 {
                        failed = true;
                    }
                }
                TrayEntry::Disabled { label } => {
                    let text = wide(label);
                    if AppendMenuW(menu, MF_STRING | MF_DISABLED | MF_GRAYED, 0, text.as_ptr()) == 0 {
                        failed = true;
                    }
                }
                TrayEntry::Action { label, action } => {
                    let id = COMMAND_BASE + actions.len() as u32;
                    actions.push(action.clone());
                    if matches!(action, TrayMenuAction::Open) {
                        open_command = Some(id);
                    }
                    let text = wide(label);
                    if AppendMenuW(menu, MF_STRING, id as usize, text.as_ptr()) == 0 {
                        failed = true;
                    }
                }
                TrayEntry::Submenu { label, checked, items } => {
                    let submenu = CreatePopupMenu();
                    if submenu.is_null() {
                        failed = true;
                        break;
                    }
                    let mut sub_failed = false;
                    for leaf in items {
                        let text = wide(&leaf.label);
                        let (id, flags) = match &leaf.action {
                            Some(action) => {
                                let id = COMMAND_BASE + actions.len() as u32;
                                actions.push(action.clone());
                                let check = if leaf.checked { MF_CHECKED } else { MF_UNCHECKED };
                                (id as usize, MF_STRING | check)
                            }
                            None => (0usize, MF_STRING | MF_DISABLED | MF_GRAYED),
                        };
                        if AppendMenuW(submenu, flags, id, text.as_ptr()) == 0 {
                            sub_failed = true;
                            break;
                        }
                    }
                    if sub_failed {
                        DestroyMenu(submenu);
                        failed = true;
                        break;
                    }
                    let text = wide(label);
                    let flags = MF_POPUP | if *checked { MF_CHECKED } else { MF_UNCHECKED };
                    if AppendMenuW(menu, flags, submenu as usize, text.as_ptr()) == 0 {
                        DestroyMenu(submenu);
                        failed = true;
                    }
                }
            }
        }
        if failed {
            DestroyMenu(menu);
            return None;
        }
        if let Some(id) = open_command {
            let _ = SetMenuDefaultItem(menu, id, 0);
        }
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
        let index = cmd.checked_sub(COMMAND_BASE)? as usize;
        actions.get(index).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NON_ICON_MESSAGE: LPARAM = 0;

    fn sample_model() -> TrayMenuModel {
        TrayMenuModel {
            providers: vec![
                TrayProvider {
                    id: 7,
                    name: "Moonshot".into(),
                    models: vec!["kimi-k2".into(), "kimi-k2-thinking".into()],
                    current: true,
                    current_model: Some("kimi-k2-thinking".into()),
                },
                TrayProvider {
                    id: 8,
                    name: "A & B".into(),
                    models: vec!["glm-4.7".into()],
                    current: false,
                    current_model: None,
                },
                TrayProvider { id: 9, name: "Empty".into(), models: vec![], current: false, current_model: None },
            ],
            no_providers_label: "No providers".into(),
            no_models_label: "No models".into(),
            update_label: "Check for updates".into(),
            update_enabled: true,
            open_label: "Show main window".into(),
            tools_label: "Open Tools panel".into(),
            exit_label: "Exit".into(),
        }
    }

    #[test]
    fn planned_menu_lists_every_provider_then_update_window_tools_exit_in_order() {
        let plan = plan_menu(&sample_model());
        assert_eq!(plan.len(), 9, "3 providers + update + separator + open + tools + separator + exit");
        let TrayEntry::Submenu { label, checked, items } = &plan[0] else { panic!("provider submenu expected") };
        assert_eq!(label, "Moonshot");
        assert!(*checked, "the active provider is check-marked");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].label, "kimi-k2");
        assert_eq!(items[0].action, Some(TrayMenuAction::Apply { provider_id: 7, model: "kimi-k2".into() }));
        assert!(!items[0].checked);
        assert_eq!(items[1].label, "kimi-k2-thinking");
        assert!(items[1].checked, "the actual active model is check-marked in its provider submenu");
        assert_eq!(items[1].action, Some(TrayMenuAction::Apply { provider_id: 7, model: "kimi-k2-thinking".into() }));

        let TrayEntry::Submenu { label, checked, items } = &plan[1] else { panic!("second provider") };
        assert_eq!(label, "A && B", "ampersands are doubled so Win32 shows the literal name");
        assert!(!*checked);
        assert!(!items[0].checked);
        let TrayEntry::Submenu { checked, items, .. } = &plan[2] else { panic!("empty provider") };
        assert!(!*checked);
        assert!(items[0].action.is_none() && !items[0].checked, "a provider without models is informational and disabled");

        assert_eq!(plan[3], TrayEntry::Action { label: "Check for updates".into(), action: TrayMenuAction::CheckUpdate });
        assert_eq!(plan[4], TrayEntry::Separator);
        assert_eq!(plan[5], TrayEntry::Action { label: "Show main window".into(), action: TrayMenuAction::Open });
        assert_eq!(plan[6], TrayEntry::Action { label: "Open Tools panel".into(), action: TrayMenuAction::OpenTools });
        assert_eq!(plan[7], TrayEntry::Separator);
        assert_eq!(plan[8], TrayEntry::Action { label: "Exit".into(), action: TrayMenuAction::Exit });
    }

    #[test]
    fn checked_marks_require_both_the_active_provider_and_its_model() {
        let active = TrayProvider {
            id: 1, name: "P".into(), models: vec!["m1".into(), "m2".into()], current: true,
            current_model: Some("m2".into()),
        };
        assert!(active.marks_model("m2"));
        assert!(!active.marks_model("m1"));
        let inactive = TrayProvider { id: 2, name: "Q".into(), models: vec!["m2".into()], current: false, current_model: None };
        assert!(!inactive.marks_model("m2"), "a model name shared with an inactive provider is never marked");
        let unmatched = TrayProvider { id: 3, name: "R".into(), models: vec!["m1".into()], current: true, current_model: None };
        assert!(!unmatched.marks_model("m1"), "provider match without a matching model marks only the provider");
    }

    #[test]
    fn empty_vault_and_busy_update_produce_disabled_rows_not_actions() {
        let mut model = sample_model();
        model.providers.clear();
        model.update_enabled = false;
        model.update_label = "Checking…".into();
        let plan = plan_menu(&model);
        assert_eq!(plan[0], TrayEntry::Disabled { label: "No providers".into() });
        assert_eq!(plan[1], TrayEntry::Disabled { label: "Checking…".into() });
        assert!(!plan.iter().any(|e| matches!(e, TrayEntry::Action { action: TrayMenuAction::Apply { .. } | TrayMenuAction::CheckUpdate, .. })));
    }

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