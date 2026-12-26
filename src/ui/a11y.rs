//! Native Windows UI Automation server provider and thread-marshalling bridge.
//!
//! The application is one owner-drawn Win32 window. This module exposes its real, live
//! painted controls as native UIA fragments: roles, localized names from the same view
//! models/i18n tables, current bounds, enabled/focus/checked/selected/expanded/value state,
//! and the matching control patterns. Every pattern action is marshalled onto the UI thread
//! and routed through the existing controller command (`dispatch_hit`, the existing native
//! EDIT contents, or the same model mutators used by keyboard focus). There is no shadow API:
//! every node is derived from the currently visible surface, and absent controls disappear.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::Duration;

use windows::core::{implement, Error as WinError, HRESULT, IUnknown, IUnknownImpl, Result as WinResult, VARIANT};
use windows::Win32::Foundation::{BOOL, E_INVALIDARG, HWND as WinHwnd, LPARAM, POINT as WinPoint, WPARAM};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::System::Variant::VT_I4;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows_sys::Win32::UI::WindowsAndMessaging::{CallWindowProcW, GetWindowLongPtrW, SetWindowLongPtrW, GWLP_WNDPROC, WNDPROC};

use super::*;

pub(super) const WM_A11Y_REQUEST: u32 = 0x8000 + 0x61;

#[cfg(debug_assertions)]
fn debug_log(message: &str) {
    if let Ok(path) = std::env::var("CLAUDE_SWITCH_A11Y_DEBUG") {
        use std::io::Write;
        static LOG_LOCK: Mutex<()> = Mutex::new(());
        let _guard = LOG_LOCK.lock();
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "[{:?}] {}", std::thread::current().id(), message);
        }
    }
}

#[cfg(debug_assertions)]
macro_rules! a11y_debug {
    ($message:expr) => { debug_log(&$message) };
}

#[cfg(not(debug_assertions))]
macro_rules! a11y_debug {
    ($message:expr) => {};
}

/// The real native EDIT children (and the read-only raw viewer) keep their native input, IME and
/// painting, but their default accessibility proxies would appear as extra anonymous Pane nodes
/// under the HWND host. The provider above already publishes each of them as a proper Edit with
/// Value/read-only/password state backed by that same HWND, so hide the duplicate proxy only.
fn old_edit_procs() -> &'static Mutex<HashMap<isize, isize>> {
    static PROCS: OnceLock<Mutex<HashMap<isize, isize>>> = OnceLock::new();
    PROCS.get_or_init(|| Mutex::new(HashMap::new()))
}

unsafe extern "system" fn edit_filter_proc(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> LRESULT {
    if msg == WM_GETOBJECT {
        a11y_debug!(format!("edit_filter WM_GETOBJECT hwnd={hwnd:p} w={wparam} l={lparam}"));
        let hidden: IRawElementProviderSimple = HiddenNativeProxy { hwnd: hwnd as isize }.into();
        return unsafe { UiaReturnRawElementProvider(WinHwnd(hwnd), WPARAM(wparam), LPARAM(lparam), &hidden) }.0;
    }
    let old = old_edit_procs().lock().ok().and_then(|p| p.get(&(hwnd as isize)).copied());
    match old.and_then(|p| std::mem::transmute::<isize, WNDPROC>(p)) {
        Some(proc) => CallWindowProcW(Some(proc), hwnd, msg, wparam, lparam),
        None => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub(super) fn suppress_native_proxies(handles: impl IntoIterator<Item = HWND>) {
    for hwnd in handles {
        if hwnd.is_null() { continue; }
        let key = hwnd as isize;
        if old_edit_procs().lock().ok().is_some_and(|p| p.contains_key(&key)) { continue; }
        unsafe {
            let old = GetWindowLongPtrW(hwnd, GWLP_WNDPROC);
            if old == 0 || old == edit_filter_proc as *const () as isize { continue; }
            if let Ok(mut procs) = old_edit_procs().lock() { procs.insert(key, old); }
            SetWindowLongPtrW(hwnd, GWLP_WNDPROC, edit_filter_proc as *const () as isize);
        }
    }
}

fn hres(code: u32) -> HRESULT {
    HRESULT(code as i32)
}

fn err(code: u32) -> WinError {
    WinError::from_hresult(hres(code))
}

fn not_supported<T>() -> WinResult<T> {
    // Windows' generated COM glue turns Err into the HRESULT and leaves out-pointers null.
    // S_OK/null is how UIA providers report "no such fragment/pattern/property".
    Err(WinError::empty())
}

fn element_gone<T>() -> WinResult<T> {
    Err(err(UIA_E_ELEMENTNOTAVAILABLE))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Root,
    Dialog,
    Group,
    Button,
    Toggle,
    Radio,
    ListItem,
    TabItem,
    Option,
    Edit,
    Combo,
    Text,
    MenuItem,
}

impl Kind {
    fn control_type(self) -> i32 {
        match self {
            Kind::Root | Kind::Dialog => UIA_WindowControlTypeId.0,
            Kind::Group => UIA_GroupControlTypeId.0,
            Kind::Button => UIA_ButtonControlTypeId.0,
            Kind::Toggle => UIA_CheckBoxControlTypeId.0,
            Kind::Radio => UIA_RadioButtonControlTypeId.0,
            Kind::ListItem => UIA_ListItemControlTypeId.0,
            Kind::TabItem => UIA_TabItemControlTypeId.0,
            Kind::Option => UIA_ListItemControlTypeId.0,
            Kind::Edit => UIA_EditControlTypeId.0,
            Kind::Combo => UIA_ComboBoxControlTypeId.0,
            Kind::Text => UIA_TextControlTypeId.0,
            Kind::MenuItem => UIA_MenuItemControlTypeId.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ValueField {
    Name,
    Url,
    ModelsUrl,
    Key,
    Models,
    CatalogQuery,
    ProxyHost,
    ProxyPort,
    ProxyUser,
    ProxyPass,
    ExportPath,
    ExportPass,
    ImportPath,
    ImportPass,
    Reader,
    RawResponse,
}

#[derive(Clone, Copy, Debug)]
enum Action {
    Hit(Hit),
    Value(ValueField),
}

#[derive(Clone, Debug)]
struct Node {
    id: u32,
    parent: u32,
    kind: Kind,
    name: String,
    help: String,
    automation_id: &'static str,
    rect: Rect,
    enabled: bool,
    focusable: bool,
    focused: bool,
    invoke: bool,
    toggle: Option<bool>,
    selected: Option<bool>,
    expanded: Option<bool>,
    value_pattern: bool,
    value: String,
    password: bool,
    read_only: bool,
    live: bool,
    action: Option<Action>,
}

impl Node {
    fn new(id: u32, parent: u32, kind: Kind, name: impl Into<String>, automation_id: &'static str, rect: Rect) -> Self {
        Self {
            id,
            parent,
            kind,
            name: name.into(),
            help: String::new(),
            automation_id,
            rect,
            enabled: true,
            focusable: false,
            focused: false,
            invoke: false,
            toggle: None,
            selected: None,
            expanded: None,
            value_pattern: false,
            value: String::new(),
            password: false,
            read_only: false,
            live: false,
            action: None,
        }
    }

    fn help(mut self, text: impl Into<String>) -> Self {
        self.help = text.into();
        self
    }

    fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    fn focus(mut self, possible: bool, focused: bool) -> Self {
        self.focusable = possible;
        self.focused = focused;
        self
    }

    fn action(mut self, action: Action) -> Self {
        self.action = Some(action);
        self
    }

    fn hit(self, hit: Hit) -> Self {
        self.action(Action::Hit(hit))
    }

    fn invoke(mut self, hit: Hit) -> Self {
        self.invoke = true;
        self.action(Action::Hit(hit))
    }

    fn toggle(mut self, hit: Hit, on: bool) -> Self {
        self.toggle = Some(on);
        self.action(Action::Hit(hit))
    }

    fn select(mut self, hit: Hit, on: bool) -> Self {
        self.selected = Some(on);
        self.action(Action::Hit(hit))
    }

    fn expand(mut self, hit: Hit, open: bool) -> Self {
        self.expanded = Some(open);
        self.action(Action::Hit(hit))
    }

    fn value(mut self, field: ValueField, text: impl Into<String>, password: bool, read_only: bool) -> Self {
        self.action = Some(Action::Value(field));
        self.value_pattern = true;
        self.value = if password { String::new() } else { text.into() };
        self.password = password;
        self.read_only = read_only;
        self
    }

    fn raw_value(mut self, field: ValueField, text: impl Into<String>) -> Self {
        self.action = Some(Action::Value(field));
        self.value_pattern = true;
        self.value = text.into();
        self.read_only = true;
        self
    }

    fn live(mut self) -> Self {
        self.live = true;
        self
    }
}

#[derive(Clone, Debug)]
struct Snapshot {
    scale: f32,
    nodes: Vec<Node>,
}

impl Snapshot {
    fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    fn children(&self, id: u32) -> Vec<&Node> {
        self.nodes.iter().filter(|n| n.parent == id && n.id != id).collect()
    }
}

struct Builder {
    nodes: Vec<Node>,
    next: std::cell::Cell<u32>,
}

impl Builder {
    fn new() -> Self {
        Self { nodes: Vec::new(), next: std::cell::Cell::new(1) }
    }

    fn alloc(&self) -> u32 {
        let id = self.next.get();
        self.next.set(id + 1);
        id
    }

    fn push(&mut self, node: Node) -> u32 {
        let id = node.id;
        self.nodes.push(node);
        id
    }
}

/// Runtime IDs are allocated per logical path (automation id + occurrence among siblings), not per
/// snapshot position. A cached UIA element/pattern therefore keeps referring to the same live
/// control across state changes, and becomes unavailable instead of aliasing an unrelated node.
fn stabilize_ids(nodes: &mut [Node]) {
    static IDS: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();
    let Ok(mut ids) = IDS.get_or_init(|| Mutex::new(HashMap::new())).lock() else { return };
    let mut assigned: HashMap<u32, (u32, String)> = HashMap::new();
    assigned.insert(0, (0, String::new()));
    let mut occurrences: HashMap<String, u32> = HashMap::new();
    for node in nodes.iter_mut() {
        if node.id == 0 {
            node.parent = 0;
            continue;
        }
        let Some((parent_id, parent_key)) = assigned.get(&node.parent).cloned() else { continue };
        let base = if parent_key.is_empty() { node.automation_id.to_string() } else { format!("{parent_key}/{}", node.automation_id) };
        let occurrence = occurrences.entry(base.clone()).or_insert(0);
        let key = format!("{base}#{occurrence}");
        *occurrence += 1;
        let id = match ids.get(&key) {
            Some(id) => *id,
            None => {
                let id = ids.len() as u32 + 1;
                ids.insert(key.clone(), id);
                id
            }
        };
        assigned.insert(node.id, (id, key));
        node.id = id;
        node.parent = parent_id;
    }
}

fn focused_child(_state: &UiState, hwnd: HWND) -> bool {
    !hwnd.is_null() && unsafe { GetFocus() == hwnd }
}

fn text_of(hwnd: HWND) -> String {
    if hwnd.is_null() { String::new() } else { read_edit(hwnd) }
}

fn edit_node(state: &UiState, parent: u32, id: u32, name: &str, auto: &'static str, rect: Rect, hwnd: HWND, enabled: bool, field: ValueField, password: bool) -> Node {
    let enabled = enabled && !hwnd.is_null();
    Node::new(id, parent, Kind::Edit, name, auto, rect)
        .enabled(enabled)
        .focus(enabled, enabled && focused_child(state, hwnd))
        .value(field, if password { String::new() } else { text_of(hwnd) }, password, !enabled)
}

fn build_snapshot(state: &UiState) -> Snapshot {
    let mut b = Builder::new();
    let root_rect = Rect::new(0.0, 0.0, state.client_w.max(1.0), state.client_h.max(1.0));
    let mut root = Node::new(0, 0, Kind::Root, i18n::window_title(), "main.window", root_rect);
    root.enabled = true;
    b.push(root);

    if state.client_w < 50.0 || state.client_h < 50.0 {
        return Snapshot { scale: state.scale, nodes: b.nodes };
    }

    if let Some(modal) = state.modal.as_ref() {
        build_modal(&mut b, state, modal);
    } else if let Some(vm) = state.test_result.as_ref() {
        build_test_result(&mut b, state, vm);
    } else if state.tools_open {
        if let Some(reader) = state.tools_reader.as_ref() {
            build_reader(&mut b, state, reader);
        } else {
            build_tools(&mut b, state);
        }
    } else if state.settings_open {
        build_settings(&mut b, state);
    } else if state.page == PAGE_MAIN {
        build_main(&mut b, state);
    } else {
        build_editor(&mut b, state);
    }

    // A toast belongs to the window surface and can be read even while a dialog is open.
    // It never takes focus; its close affordance is a real button when shown.
    if let Some(toast) = state.toast.as_ref() {
        if state.modal.is_none() {
            let rect = state.toast_rects_for(&toast.vm).0;
            let id = b.alloc();
            let mut n = Node::new(id, 0, Kind::Text, &toast.vm.text, "main.toast", rect).live();
            n.focusable = false;
            n.enabled = true;
            b.push(n);
            if let Some((_, close)) = state.current_toast_rects() {
                if close.w > 0.0 && close.h > 0.0 {
                    let id = b.alloc();
                    b.push(Node::new(id, 0, Kind::Button, t("btn.close"), "main.toast.close", close).enabled(true).focus(true, false).invoke(Hit::ToastClose));
                }
            }
        }
    }

    stabilize_ids(&mut b.nodes);
    Snapshot { scale: state.scale, nodes: b.nodes }
}

fn dialog(b: &mut Builder, name: &str, auto: &'static str, panel: Rect) -> u32 {
    let id = b.alloc();
    b.push(Node::new(id, 0, Kind::Dialog, name, auto, panel));
    id
}

fn push_text(b: &mut Builder, parent: u32, name: &str, auto: &'static str, rect: Rect, live: bool) {
    if name.trim().is_empty() || rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    let id = b.alloc();
    let mut n = Node::new(id, parent, Kind::Text, name, auto, rect);
    n.enabled = true;
    n.live = live;
    b.push(n);
}

fn build_main(b: &mut Builder, state: &UiState) {
    let vm = state.make_main_vm();
    let Some(g) = state.main_geo.as_ref() else { return };
    let root = 0u32;

    let on_parent = |f: Option<Focus>, want: Focus| f == Some(want);
    let f = state.focus;
    let en = &vm.enabled;

    b.push(Node::new(b.alloc(), root, Kind::Button, t("btn.refresh"), "main.refresh", g.refresh_btn)
        .enabled(en.refresh).focus(en.refresh, en.refresh && on_parent(f, Focus::Refresh)).invoke(Hit::Refresh));
    b.push(Node::new(b.alloc(), root, Kind::Button, t("btn.settings"), "main.settings", g.settings_btn)
        .enabled(en.settings).focus(en.settings, en.settings && on_parent(f, Focus::Settings)).invoke(Hit::Settings));
    b.push(Node::new(b.alloc(), root, Kind::Button, t("btn.tools"), "main.tools", g.tools_btn)
        .enabled(en.tools).focus(en.tools, en.tools && on_parent(f, Focus::Tools)).invoke(Hit::Tools));
    b.push(Node::new(b.alloc(), root, Kind::Button, t("btn.add_provider"), "main.add", g.add_btn)
        .enabled(en.add).focus(en.add, en.add && on_parent(f, Focus::AddProvider)).invoke(Hit::AddProvider));

    if vm.hero.can_copy_base {
        b.push(Node::new(b.alloc(), root, Kind::Button, t("btn.copy"), "main.copy.base_url", g.hero_copy_base)
            .help(format!("{}: {}", t("field.base_url"), vm.hero.base_url))
            .enabled(true).focus(true, on_parent(f, Focus::CopyBaseUrl)).invoke(Hit::CopyBaseUrl));
    }
    if vm.hero.can_copy_key {
        b.push(Node::new(b.alloc(), root, Kind::Button, t("btn.copy"), "main.copy.auth_key", g.hero_copy_auth)
            .help(t("hero.auth_key"))
            .enabled(true).focus(true, on_parent(f, Focus::CopyAuthKey)).invoke(Hit::CopyAuthKey));
    }

    let rows_enabled = !(vm.checking || vm.applying);
    for (i, row) in vm.providers.iter().enumerate() {
        let Some(r) = g.visible_prov_row(i) else { continue };
        let selected = vm.selected_provider == Some(i);
            let note = if row.current { format!(" · {}", t("provider.current_badge")) } else { String::new() };
        let mut n = Node::new(b.alloc(), root, Kind::ListItem, &row.name, "main.provider", r)
            .help(format!("{}{}", row.meta, note))
            .enabled(rows_enabled)
            .focus(rows_enabled, rows_enabled && on_parent(f, Focus::ProviderList))
            .select(Hit::ProviderRow(i), selected);
        n.focusable = rows_enabled;
        b.push(n);
    }

    b.push(Node::new(b.alloc(), root, Kind::Button, t("btn.edit"), "main.edit", g.edit_btn)
        .enabled(en.edit).focus(en.edit, en.edit && on_parent(f, Focus::EditProvider)).invoke(Hit::EditProvider));
    b.push(Node::new(b.alloc(), root, Kind::Button, t("btn.delete"), "main.delete", g.delete_btn)
        .enabled(en.delete).focus(en.delete, en.delete && on_parent(f, Focus::DeleteProvider)).invoke(Hit::DeleteProvider));

    for (i, model) in vm.models.iter().enumerate() {
        let Some(r) = g.visible_model_row(i) else { continue };
        let selected = vm.selected_model == Some(i);
        b.push(Node::new(b.alloc(), root, Kind::ListItem, model, "main.model", r)
            .help(t("menu.test_model"))
            .enabled(rows_enabled)
            .focus(rows_enabled, rows_enabled && on_parent(f, Focus::ModelList))
            .select(Hit::ModelRow(i), selected));
    }

    b.push(Node::new(b.alloc(), root, Kind::Button, t("btn.undo"), "main.undo", g.undo_btn)
        .enabled(en.undo).focus(en.undo, en.undo && on_parent(f, Focus::Undo)).invoke(Hit::Undo));
    b.push(Node::new(b.alloc(), root, Kind::Button, t("btn.apply"), "main.apply", g.apply_btn)
        .enabled(en.apply).focus(en.apply, en.apply && on_parent(f, Focus::Apply)).invoke(Hit::Apply));

    if let Some((ax, ay)) = state.ctx_menu {
        let cg = context_menu_layout(ax, ay, state.client_w, state.client_h, t("menu.test_model"));
        b.push(Node::new(b.alloc(), root, Kind::MenuItem, t("menu.test_model"), "main.context.test", cg.item)
            .enabled(true).focus(true, false).invoke(Hit::ContextTest));
    }
}

fn build_settings(b: &mut Builder, state: &UiState) {
    let vm = state.make_settings_vm();
    let g = settings_layout(state.client_w, state.client_h, state.proxy.enabled);
    let dlg = dialog(b, t("settings.title"), "settings.dialog", g.panel);

    b.push(Node::new(b.alloc(), dlg, Kind::Button, t("btn.close"), "settings.close", g.close_btn)
        .enabled(true).focus(true, false).invoke(Hit::SettingsClose));

    // While the language popup is open, only the selector and its options are interactive.
    if state.lang_menu_open {
        if let Some(menu) = state.lang_menu_layout() {
            let list = b.alloc();
            let list_rect = Rect::new(menu.panel.x, menu.panel.y, menu.panel.w, menu.panel.h);
            b.push(Node::new(list, dlg, Kind::Group, t("settings.language"), "settings.language.list", list_rect).enabled(true));
            let cur = i18n::current_lang();
            for (i, lang) in Lang::ALL.iter().enumerate() {
                let Some(r) = menu.items.get(i).map(|it| Rect::new(it.x, it.y, it.w, it.h)) else { continue };
                let n = Node::new(b.alloc(), list, Kind::Option, lang.native_name(), "settings.language.item", r)
                    .enabled(true).focus(true, state.lang_menu_focus == i).select(Hit::LanguageItem(i), *lang == cur);
                b.push(n);
            }
        }
        // Keep the collapsed trigger in the dialog but non-actionable while its menu owns input.
        let cur = i18n::current_lang();
        let mut trig = Node::new(b.alloc(), dlg, Kind::Combo, t("settings.language"), "settings.language", g.language_select)
            .help(t("settings.language_desc")).enabled(false).focus(false, false).expand(Hit::SettingsLanguage, true);
        trig.value_pattern = true;
        trig.value = cur.native_name().to_string();
        trig.read_only = true;
        b.push(trig);
        return;
    }

    let cur = i18n::current_lang();
    let mut lang = Node::new(b.alloc(), dlg, Kind::Combo, t("settings.language"), "settings.language", g.language_select)
        .help(t("settings.language_desc")).enabled(true)
        .focus(true, state.settings_focus == SETTINGS_FOCUS_LANGUAGE)
        .expand(Hit::SettingsLanguage, false);
    lang.value_pattern = true;
    lang.value = cur.native_name().to_string();
    lang.read_only = true;
    b.push(lang);

    b.push(Node::new(b.alloc(), dlg, Kind::Toggle, t("settings.autostart"), "settings.autostart", g.autostart_toggle)
        .help(t("settings.autostart_desc")).enabled(true)
        .focus(true, state.settings_focus == SETTINGS_FOCUS_AUTOSTART)
        .toggle(Hit::SettingsAutostart, state.autostart_on));

    let tray_text = if state.autostart_on { t("settings.minimize_to_tray_desc") } else { t("settings.minimize_to_tray_disabled") };
    let tray_enabled = state.autostart_on;
    b.push(Node::new(b.alloc(), dlg, Kind::Toggle, t("settings.minimize_to_tray"), "settings.tray", g.tray_toggle)
        .help(tray_text).enabled(tray_enabled)
        .focus(tray_enabled, tray_enabled && state.settings_focus == SETTINGS_FOCUS_TRAY)
        .toggle(Hit::SettingsTray, state.minimize_to_tray));

    b.push(Node::new(b.alloc(), dlg, Kind::Toggle, t("settings.mask_keys"), "settings.mask", g.mask_toggle)
        .help(t("settings.mask_keys_desc")).enabled(true)
        .focus(true, state.settings_focus == SETTINGS_FOCUS_MASK)
        .toggle(Hit::SettingsMask, state.mask_keys));

    b.push(Node::new(b.alloc(), dlg, Kind::Toggle, t("settings.proxy.title"), "settings.proxy.toggle", g.proxy_toggle)
        .help(t("settings.proxy.desc")).enabled(true)
        .focus(true, state.settings_focus == SETTINGS_FOCUS_PROXY_ENABLE)
        .toggle(Hit::SettingsProxyToggle, state.proxy.enabled));

    if state.proxy.enabled && g.proxy_expanded {
        let scheme = state.proxy.scheme;
        b.push(Node::new(b.alloc(), dlg, Kind::Radio, t("settings.proxy.socks5"), "settings.proxy.socks5", g.proxy_socks5_btn)
            .enabled(true).focus(true, state.settings_focus == SETTINGS_FOCUS_PROXY_SCHEME)
            .select(Hit::SettingsProxySocks5, scheme == ProxyScheme::Socks5));
        b.push(Node::new(b.alloc(), dlg, Kind::Radio, t("settings.proxy.http"), "settings.proxy.http", g.proxy_http_btn)
            .enabled(true).focus(true, state.settings_focus == SETTINGS_FOCUS_PROXY_SCHEME)
            .select(Hit::SettingsProxyHttp, scheme == ProxyScheme::Http));

        b.push(edit_node(state, dlg, b.alloc(), t("settings.proxy.host"), "settings.proxy.host", g.proxy_host, state.h_proxy_host, state.proxy.enabled, ValueField::ProxyHost, false));
        b.push(edit_node(state, dlg, b.alloc(), t("settings.proxy.port"), "settings.proxy.port", g.proxy_port, state.h_proxy_port, state.proxy.enabled, ValueField::ProxyPort, false));
        b.push(edit_node(state, dlg, b.alloc(), t("settings.proxy.username"), "settings.proxy.username", g.proxy_username, state.h_proxy_user, state.proxy.enabled, ValueField::ProxyUser, false));
        b.push(edit_node(state, dlg, b.alloc(), t("settings.proxy.password"), "settings.proxy.password", g.proxy_password, state.h_proxy_pass, state.proxy.enabled, ValueField::ProxyPass, true));

        let test_busy = vm.proxy_test_busy;
        b.push(Node::new(b.alloc(), dlg, Kind::Button, if test_busy { t("settings.proxy.testing") } else { t("settings.proxy.test") }, "settings.proxy.test", g.proxy_test_btn)
            .enabled(!test_busy).focus(!test_busy, !test_busy && state.settings_focus == SETTINGS_FOCUS_PROXY_TEST)
            .invoke(Hit::SettingsProxyTest));
        push_text(b, dlg, &vm.proxy_test_text, "settings.proxy.result", g.proxy_test_result, true);
    }

    let update_enabled = !vm.update_busy;
    b.push(Node::new(b.alloc(), dlg, Kind::Button, &vm.update_action_text, "settings.update", g.update_btn)
        .enabled(update_enabled).focus(update_enabled, update_enabled && state.settings_focus == SETTINGS_FOCUS_UPDATE)
        .invoke(Hit::SettingsUpdate));
    push_text(b, dlg, &vm.update_text, "settings.update.result", g.update_result, true);

    if g.auto_update_check.w > 0.0 && g.auto_update_check.h > 0.0 {
        b.push(Node::new(b.alloc(), dlg, Kind::Toggle, t("settings.update.auto_check"), "settings.auto_update", g.auto_update_check)
            .enabled(true).focus(true, state.settings_focus == SETTINGS_FOCUS_AUTO_UPDATE)
            .toggle(Hit::SettingsAutoUpdate, state.auto_update_check));
        push_text(b, dlg, &format!("ClaudeSwitch {}", env!("CARGO_PKG_VERSION")), "settings.version", g.version, false);
    }
    if state.settings_skip_visible() && g.skip_update.w > 0.0 {
        let label = if vm.update_skipped { t("settings.update.unskip") } else { t("settings.update.skip") };
        b.push(Node::new(b.alloc(), dlg, Kind::Button, label, "settings.skip", g.skip_update)
            .enabled(true).focus(true, state.settings_focus == SETTINGS_FOCUS_SKIP_UPDATE)
            .invoke(Hit::SettingsSkip));
    }
    b.push(Node::new(b.alloc(), dlg, Kind::Button, t("settings.done"), "settings.done", g.done_btn)
        .enabled(true).focus(true, state.settings_focus == SETTINGS_FOCUS_DONE).invoke(Hit::SettingsDone));
}

fn build_modal(b: &mut Builder, state: &UiState, modal: &ModalState) {
    let g = modal_layout(state.client_w, state.client_h, &modal.vm);
    let dlg = dialog(b, &modal.vm.title, "modal.dialog", g.panel);
    let msg_rect = Rect::new(g.panel.x + 22.0, g.message_y, (g.panel.w - 44.0).max(1.0), (g.button_rects.first().map(|r| r.y).unwrap_or(g.panel.bottom()) - g.message_y).max(1.0));
    push_text(b, dlg, &modal.vm.message, "modal.message", msg_rect, true);
    for (i, btn) in modal.vm.buttons.iter().enumerate() {
        let Some(r) = g.button_rects.get(i).copied() else { continue };
        b.push(Node::new(b.alloc(), dlg, Kind::Button, &btn.label, "modal.button", r)
            .enabled(true).focus(true, modal.vm.buttons.get(modal.focus).is_some_and(|f| f.focused) && modal.focus == i)
            .invoke(Hit::ModalButton(i)));
    }
}

fn build_test_result(b: &mut Builder, state: &UiState, vm: &TestResultVm) {
    let g = test_result_layout(state.client_w, state.client_h, vm, state.test_raw_scroll);
    let title = if vm.running { t("test.title.running") } else { t("test.title") };
    let dlg = dialog(b, title, "test_result.dialog", g.panel);
    let subtitle = format!("{} · {}", vm.provider, vm.model);
    let sub_rect = Rect::new(g.raw_label_y - 2.0, g.subtitle_y, g.panel.w - 48.0, 20.0);
    push_text(b, dlg, &subtitle, "test_result.subtitle", sub_rect, false);
    push_text(b, dlg, &vm.status_line, "test_result.status", g.status_bar, true);
    push_text(b, dlg, &vm.diagnostic, "test_result.diagnostic", Rect::new(g.panel.x + 24.0, g.status_bar.bottom(), g.panel.w - 48.0, 22.0), vm.running);
    if let Some(raw) = vm.raw.as_deref() {
        let label = t("test.raw_label");
        let id = b.alloc();
        let mut content = raw.to_string();
        if vm.raw_truncated {
            content.push_str("\r\n");
            content.push_str(t("test.raw_truncated"));
        }
        b.push(Node::new(id, dlg, Kind::Edit, label, "test_result.raw", g.raw_view).enabled(true).raw_value(ValueField::RawResponse, content));
    } else if vm.running {
        push_text(b, dlg, t("test.waiting"), "test_result.waiting", g.raw_view, true);
    } else {
        push_text(b, dlg, t("test.raw_empty"), "test_result.raw_empty", g.raw_view, false);
    }
    let label = if vm.running { t("btn.cancel_check") } else { t("btn.close") };
    b.push(Node::new(b.alloc(), dlg, Kind::Button, label, "test_result.button", g.button)
        .enabled(true).focus(true, false).invoke(Hit::TestResultButton));
}

fn build_reader(b: &mut Builder, state: &UiState, reader: &SettingsReaderVm) {
    let g = settings_reader_layout(state.client_w, state.client_h, reader);
    let dlg = dialog(b, "settings.json", "tools.reader.dialog", g.panel);
    let title = b.alloc();
    b.push(Node::new(title, dlg, Kind::Text, t("inject.action.viewer"), "tools.reader.title", Rect::new(g.tile.x, g.title_y, g.panel.w - 100.0, 28.0)).enabled(true).help(&reader.path));
    push_text(b, dlg, &reader.path, "tools.reader.path", Rect::new(g.tile.x, g.path_y, g.panel.w - 130.0, 18.0), false);
    push_text(b, dlg, t("reader.warning"), "tools.reader.warning", g.warning_box, true);
    if let Some(err) = reader.load_error.as_deref() {
        push_text(b, dlg, err, "tools.reader.error", g.view, true);
    } else if let Some(raw) = (!reader.text.is_empty()).then_some(reader.text.as_str()) {
        let id = b.alloc();
        let mut n = Node::new(id, dlg, Kind::Edit, "settings.json", "tools.reader.text", g.view)
            .help(t("reader.warning")).enabled(true).raw_value(ValueField::Reader, raw);
        if reader.native_text {
            n.focused = focused_child(state, state.h_reader);
            n.focusable = true;
        }
        b.push(n);
    } else {
        push_text(b, dlg, t("reader.empty"), "tools.reader.empty", g.view, false);
    }
    if let Some(note) = reader.copy_error.as_deref().filter(|_| !reader.copied) {
        push_text(b, dlg, note, "tools.reader.error", Rect::new(g.close_btn.x - 260.0, g.meta_y, 250.0, 20.0), true);
    }
    b.push(Node::new(b.alloc(), dlg, Kind::Button, t("reader.copy"), "tools.reader.copy_all", g.copy_btn)
        .enabled(g.copy_enabled).focus(g.copy_enabled, false).invoke(Hit::ReaderCopyAll));
    b.push(Node::new(b.alloc(), dlg, Kind::Button, t("btn.close"), "tools.reader.close", g.close_btn)
        .enabled(true).focus(true, false).invoke(Hit::ReaderClose));
}

fn primary_tools_label(vm: &ToolsVm) -> String {
    match &vm.phase {
        ToolsPhase::InstallFailed(_) => t("tools.retry.button").to_string(),
        ToolsPhase::Installed(inst) if inst.path_repair => t("tools.path.add").to_string(),
        ToolsPhase::Broken(f) if f.retryable => t("tools.repair.button").to_string(),
        _ => t("tools.install.button").to_string(),
    }
}

fn build_tools(b: &mut Builder, state: &UiState) {
    let vm = state.make_tools_vm();
    let g = tools_layout(state.client_w, state.client_h, &vm);
    let dlg = dialog(b, t("tools.title"), "tools.dialog", g.panel);
    let active = vm.active_index();
    let focused = g.focused_hit(&vm);
    let focus_hit = |h: Hit| focused == Some(h);

    if g.close_enabled && g.close_btn.w > 0.0 {
        b.push(Node::new(b.alloc(), dlg, Kind::Button, t("btn.close"), "tools.close", g.close_btn)
            .enabled(true).focus(true, false).invoke(Hit::ToolsClose));
    }

    // Navigation rail cards, when more than one tool is registered.
    if vm.catalog.len() > 1 {
        for (i, r) in g.rail_items.iter().enumerate() {
            let Some(item) = vm.catalog.get(i) else { continue };
            let selected = active == i;
            let enabled = !vm.export.as_ref().is_some_and(|e| e.busy);
            b.push(Node::new(b.alloc(), dlg, Kind::TabItem, &item.name, "tools.item", *r)
                .help(&item.summary).enabled(enabled).focus(enabled, enabled && focus_hit(Hit::ToolsItem(i)))
                .select(Hit::ToolsItem(i), selected));
        }
    }

    if let Some(inj) = vm.injector.as_ref().filter(|_| active == 1) {
        let Some(ig) = g.injector.as_ref() else { return };
        let dropdown_open = inj.open_row.is_some();
        for (i, row) in inj.rows.iter().enumerate() {
            let Some(rg) = ig.rows.get(i) else { continue };
            let is_open = inj.open_row == Some(i);
            let label = injector_option_label(row.field, row.staged.as_deref(), row.owned.is_some());
            let mut n = Node::new(b.alloc(), dlg, Kind::Combo, &row.title, "tools.inject.open", rg.select)
                .help(format!("{}: {} — {}", row.raw_path, label, row.status))
                .enabled(!dropdown_open || is_open)
                .focus(!dropdown_open, !dropdown_open && focus_hit(Hit::ToolsInjectOpen(i)))
                .expand(Hit::ToolsInjectOpen(i), is_open);
            n.value_pattern = true;
            n.value = label;
            n.read_only = true;
            b.push(n);
            let status = Node::new(b.alloc(), dlg, Kind::Text, &row.status, "tools.inject.status", rg.status).enabled(true).live();
            b.push(status);
        }
        if dropdown_open {
            if let Some(row) = inj.open_row.and_then(|i| inj.rows.get(i)) {
                if let Some(panel) = ig.options_panel {
                    let list = b.alloc();
                    b.push(Node::new(list, dlg, Kind::Group, &row.title, "tools.inject.options", panel).enabled(true));
                    for (k, raw_idx) in ig.option_indices.iter().enumerate() {
                        let Some(r) = ig.options.get(k).copied() else { continue };
                        let candidate = if *raw_idx == 0 { None } else { row.field.allowed().get(*raw_idx - 1).copied() };
                        let selected = row.staged.as_deref() == candidate;
                        let label = injector_option_label(row.field, candidate, row.owned.is_some());
                        let hit = Hit::ToolsInjectOption(inj.open_row.unwrap_or(0), *raw_idx);
                        b.push(Node::new(b.alloc(), list, Kind::Option, label, "tools.inject.option", r)
                            .enabled(true).focus(true, focus_hit(hit)).select(hit, selected));
                    }
                }
            }
        }
        if let Some(r) = ig.viewer_btn {
            let enabled = !dropdown_open;
            b.push(Node::new(b.alloc(), dlg, Kind::Button, t("inject.action.viewer"), "tools.inject.viewer", r)
                .enabled(enabled).focus(enabled, enabled && focus_hit(Hit::ToolsInjectViewer)).invoke(Hit::ToolsInjectViewer));
        }
        if let Some(r) = ig.restore_btn {
            let enabled = inj.can_restore_all && !dropdown_open;
            b.push(Node::new(b.alloc(), dlg, Kind::Button, t("inject.action.restore"), "tools.inject.restore_all", r)
                .enabled(enabled).focus(enabled, enabled && focus_hit(Hit::ToolsInjectRestoreAll)).invoke(Hit::ToolsInjectRestoreAll));
        }
        if let Some(r) = ig.apply_btn {
            let enabled = inj.can_apply && !dropdown_open;
            b.push(Node::new(b.alloc(), dlg, Kind::Button, t("inject.action.apply"), "tools.inject.apply", r)
                .enabled(enabled).focus(enabled, enabled && focus_hit(Hit::ToolsInjectApply)).invoke(Hit::ToolsInjectApply));
        }
        if let Some(r) = ig.hint {
            push_text(b, dlg, &inj.message, "tools.inject.message", r, true);
        }
        return;
    }

    if let Some(exp) = vm.export.as_ref().filter(|_| active == 2) {
        let Some(eg) = g.export.as_ref() else { return };
        let enabled = !exp.busy;
        let importing = exp.mode == TransferMode::Import;
        b.push(Node::new(b.alloc(), dlg, Kind::Radio, t("export.mode.export"), "tools.export.mode.export", eg.mode_export_btn)
            .enabled(enabled).focus(enabled, enabled && focus_hit(Hit::ToolsExportModeExport))
            .select(Hit::ToolsExportModeExport, !importing));
        b.push(Node::new(b.alloc(), dlg, Kind::Radio, t("export.mode.import"), "tools.export.mode.import", eg.mode_import_btn)
            .enabled(enabled).focus(enabled, enabled && focus_hit(Hit::ToolsExportModeImport))
            .select(Hit::ToolsExportModeImport, importing));

        let path_key = if importing { "import.field.path" } else { "export.field.path" };
        let pw = if importing { &state.tools_import_password } else { &state.tools_export_password };
        let password_set = !pw.is_empty();
        let field_enabled = enabled;
        b.push(edit_node(state, dlg, b.alloc(), t(path_key), if importing { "tools.import.path" } else { "tools.export.path" }, eg.path_input, if importing { state.h_import_path } else { state.h_export_path }, field_enabled, if importing { ValueField::ImportPath } else { ValueField::ExportPath }, false));
        b.push(edit_node(state, dlg, b.alloc(), t("export.field.password"), if importing { "tools.import.password" } else { "tools.export.password" }, eg.password_input, if importing { state.h_import_pass } else { state.h_export_pass }, field_enabled, if importing { ValueField::ImportPass } else { ValueField::ExportPass }, true));
        if let Some(r) = eg.browse_btn {
            b.push(Node::new(b.alloc(), dlg, Kind::Button, t("export.action.browse"), "tools.export.browse", r)
                .enabled(field_enabled).focus(field_enabled, field_enabled && focus_hit(Hit::ToolsExportBrowse)).invoke(Hit::ToolsExportBrowse));
        }
        if let Some(r) = eg.submit_btn {
            let label = if importing {
                if exp.busy { t("import.action.importing") } else { t("import.action.import") }
            } else if exp.busy {
                t("export.action.exporting")
            } else if exp.overwrite_armed {
                t("export.action.overwrite")
            } else {
                t("export.action.export")
            };
            b.push(Node::new(b.alloc(), dlg, Kind::Button, label, "tools.export.submit", r)
                .help(t("export.field.password").to_string() + if password_set { ": ●●●●" } else { "" })
                .enabled(exp.can_export).focus(exp.can_export, exp.can_export && focus_hit(Hit::ToolsExportSubmit))
                .invoke(Hit::ToolsExportSubmit));
        }
        push_text(b, dlg, &exp.message, "tools.export.message", eg.message, true);
        push_text(b, dlg, &exp.summary, "tools.export.summary", g.status_pill, true);
        return;
    }

    // Installer workspace (the first registered tool).
    if let Some(inst) = match &vm.phase { ToolsPhase::Installed(i) => Some(i), _ => None } {
        b.push(Node::new(b.alloc(), dlg, Kind::Button, t("tools.path.copy"), "tools.copy_path", g.copy_btn.unwrap_or_default())
            .help(&inst.binary_path).enabled(g.copy_btn.is_some()).focus(g.copy_btn.is_some(), g.copy_btn.is_some() && focus_hit(Hit::ToolsCopyPath))
            .invoke(Hit::ToolsCopyPath));
        if let Some(r) = g.refresh_btn {
            b.push(Node::new(b.alloc(), dlg, Kind::Button, t("tools.update.recheck"), "tools.refresh", r)
                .enabled(g.refresh_enabled).focus(g.refresh_enabled, g.refresh_enabled && focus_hit(Hit::ToolsRefresh)).invoke(Hit::ToolsRefresh));
        }
        if let Some(r) = g.update_row {
            push_text(b, dlg, &tools_update_detail(&inst.update, &inst.version), "tools.update.status", r, true);
        }
    }
    if let Some(r) = g.primary_btn {
        let enabled = g.focus_targets(&vm).iter().any(|(h, _)| *h == Hit::ToolsPrimary);
        b.push(Node::new(b.alloc(), dlg, Kind::Button, primary_tools_label(&vm), "tools.primary", r)
            .enabled(enabled).focus(enabled, enabled && focus_hit(Hit::ToolsPrimary)).invoke(Hit::ToolsPrimary));
    }
    if let Some(r) = g.secondary_btn {
        let enabled = g.focus_targets(&vm).iter().any(|(h, _)| *h == Hit::ToolsDone);
        b.push(Node::new(b.alloc(), dlg, Kind::Button, t("tools.close"), "tools.done", r)
            .enabled(enabled).focus(enabled, enabled && focus_hit(Hit::ToolsDone)).invoke(Hit::ToolsDone));
    }
    if let Some(r) = g.done_btn {
        let enabled = g.focus_targets(&vm).iter().any(|(h, _)| *h == Hit::ToolsDone);
        b.push(Node::new(b.alloc(), dlg, Kind::Button, t("tools.done"), "tools.done", r)
            .enabled(enabled).focus(enabled, enabled && focus_hit(Hit::ToolsDone)).invoke(Hit::ToolsDone));
    }
    if let Some(r) = g.body {
        match &vm.phase {
            ToolsPhase::Scanning => push_text(b, dlg, t("tools.scanning.body"), "tools.body", r, true),
            ToolsPhase::Unsupported => push_text(b, dlg, t("tools.unsupported.body"), "tools.body", r, false),
            ToolsPhase::NotInstalled => {
                push_text(b, dlg, t("tools.not_installed.body"), "tools.body", r, false);
                if let Some(ib) = g.info_box {
                    push_text(b, dlg, &format!("{}\r\n{}", t("tools.not_installed.info_source"), t("tools.not_installed.info_location")), "tools.info", ib, false);
                }
            }
            ToolsPhase::Installing => {
                push_text(b, dlg, t("tools.installing.title"), "tools.body", r, true);
                if let Some(d) = g.detail {
                    push_text(b, dlg, &format!("{}\r\n{}", t("tools.installing.body"), t("tools.installing.no_cancel")), "tools.detail", d, true);
                }
            }
            ToolsPhase::InstallFailed(f) | ToolsPhase::Broken(f) => {
                push_text(b, dlg, &f.message, "tools.body", r, true);
                if let Some(ib) = g.info_box {
                    push_text(b, dlg, f.binary_path.as_deref().unwrap_or(""), "tools.info", ib, false);
                }
            }
            ToolsPhase::Installed(_) => {}
        }
    }
}

fn build_editor(b: &mut Builder, state: &UiState) {
    let vm = state.make_editor_vm();
    let Some(g) = state.edit_geo.as_ref() else { return };
    let root = 0u32;
    let en = &vm.enabled;
    let f = state.focus;
    let native_idx = state.native_focus_index();
    let native_focused = |i: usize| native_idx == Some(i);

    let template_name = if vm.template_label.trim().is_empty() { t("editor.template.placeholder") } else { vm.template_label.as_str() };
    if vm.template_enabled && !vm.editing {
        let open = state.tpl_menu_open;
        b.push(Node::new(b.alloc(), root, Kind::Combo, template_name, "editor.template.select", g.tpl_select)
            .enabled(true).focus(true, f == Some(Focus::EditTemplate) || open)
            .expand(Hit::TemplateSelect, open));
        if open {
            let layout = view_editor::template_menu_layout(g.tpl_select, state.client_w, state.client_h, state.tpl_menu_scroll);
            let list = b.alloc();
            b.push(Node::new(list, root, Kind::Group, template_name, "editor.template.list", layout.panel).enabled(true));
            for v in &layout.visible {
                if let view_editor::TemplateMenuEntry::Item(i) = v.entry {
                    if let Some(tpl) = templates::all().get(i) {
                        b.push(Node::new(b.alloc(), list, Kind::Option, tpl.name, "editor.template.item", v.rect)
                            .enabled(true).focus(true, state.tpl_menu_focus == i).select(Hit::TemplateItem(i), vm.template_selected == Some(i)));
                    }
                }
            }
            return;
        }
    }

    let field_enabled = state.page == PAGE_EDIT && !(state.check.is_some() || state.fetch.is_some());
    let focus_for = |want: Focus| f == Some(want);
    b.push(edit_node(state, root, b.alloc(), t("editor.label.name"), "editor.field.name", native_edit_rect(0, g.name), state.h_name, field_enabled, ValueField::Name, false));
    b.push(edit_node(state, root, b.alloc(), t("field.base_url"), "editor.field.base_url", native_edit_rect(1, g.url), state.h_url, field_enabled, ValueField::Url, false));
    b.push(edit_node(state, root, b.alloc(), t("editor.label.models_url"), "editor.field.models_url", native_edit_rect(2, g.models_url), state.h_models_url, field_enabled, ValueField::ModelsUrl, false));

    let auth_text = if vm.auth_index == 1 { t("auth.api_key") } else { t("auth.bearer") };
    b.push(Node::new(b.alloc(), root, Kind::Combo, auth_text, "editor.auth", g.auth)
        .help(t("field.auth_mode")).enabled(en.auth)
        .focus(en.auth, en.auth && focus_for(Focus::EditAuth))
        .invoke(Hit::AuthSelect));

    let key_hint = &vm.key_hint;
    let mut key = edit_node(state, root, b.alloc(), t("field.api_key"), "editor.field.key", native_edit_rect(3, g.key), state.h_key, field_enabled, ValueField::Key, true);
    key.help = key_hint.clone();
    b.push(key);

    if vm.editing && en.copy {
        b.push(Node::new(b.alloc(), root, Kind::Button, t("btn.copy_key"), "editor.copy_key", g.copy_btn)
            .enabled(en.copy).focus(en.copy, en.copy && focus_for(Focus::CopyKey)).invoke(Hit::CopyKey));
    }

    // The fetched model catalog replaces the raw multiline field while it is in list mode.
    let catalog_visual = vm.catalog.as_ref().is_some_and(|c| !c.text_mode);
    if catalog_visual {
        if let (Some(cvm), Some(cat)) = (vm.catalog.as_ref(), g.catalog.as_ref()) {
            let focused_search = f == Some(Focus::CatalogSearch) && !native_focused(0);
            let mut search = Node::new(b.alloc(), root, Kind::Edit, t("catalog.search_placeholder"), "editor.catalog.search", cat.search)
                .enabled(cvm.enabled).focus(cvm.enabled, cvm.enabled && focused_search)
                .value(ValueField::CatalogQuery, &cvm.query, false, !cvm.enabled);
            search.help = format!("{} / {}", cvm.selected, cvm.total);
            b.push(search);
            if let Some(r) = cat.clear {
                if !cvm.query.is_empty() {
                    b.push(Node::new(b.alloc(), root, Kind::Button, t("catalog.clear_search"), "editor.catalog.clear", r)
                        .enabled(cvm.enabled).focus(cvm.enabled, cvm.enabled && focused_search).invoke(Hit::CatalogClear));
                }
            }
            for (idx, row) in cat.rows.iter().enumerate() {
                if row.rect.bottom() <= cat.viewport.y || row.rect.y >= cat.viewport.bottom() || row.rect.h < 1.0 {
                    continue;
                }
                let rect = row.rect.clamp_height(cat.viewport.y, cat.viewport.bottom());
                match row.kind {
                    CatalogRowKind::Group { group, collapsed } => {
                        let Some(grp) = cvm.groups.get(group) else { continue };
                        b.push(Node::new(b.alloc(), root, Kind::Button, &grp.name, "editor.catalog.group", rect)
                            .enabled(cvm.enabled).focus(false, false).expand(Hit::CatalogItem(idx), !collapsed));
                    }
                    CatalogRowKind::Model { group, model } => {
                        let Some(m) = cvm.groups.get(group).and_then(|x| x.models.get(model)) else { continue };
                        b.push(Node::new(b.alloc(), root, Kind::Toggle, &m.id, "editor.catalog.item", rect)
                            .enabled(cvm.enabled).focus(cvm.enabled, false).toggle(Hit::CatalogItem(idx), m.checked));
                    }
                }
            }
            if let Some(r) = g.catalog_deselect_btn {
                let enabled = cvm.enabled && en.fetch && cvm.selected > 0;
                b.push(Node::new(b.alloc(), root, Kind::Button, t("catalog.deselect_all"), "editor.catalog.deselect_all", r)
                    .enabled(enabled).focus(enabled, enabled && focus_for(Focus::CatalogDeselectAll)).invoke(Hit::CatalogDeselectAll));
            }
            if let Some(r) = g.catalog_toggle_btn {
                let label = if cvm.text_mode { t("catalog.show_list") } else { t("catalog.edit_text") };
                let enabled = cvm.enabled && en.fetch;
                b.push(Node::new(b.alloc(), root, Kind::Button, label, "editor.catalog.toggle_text", r)
                    .enabled(enabled).focus(enabled, enabled && focus_for(Focus::CatalogToggleText)).invoke(Hit::CatalogToggleText));
            }
        }
    } else {
        let models_rect = g.models;
        b.push(edit_node(state, root, b.alloc(), t("editor.label.models"), "editor.field.models", native_edit_rect(4, g.models), state.h_models, field_enabled, ValueField::Models, false));
        if let Some(r) = g.catalog_toggle_btn {
            if vm.catalog.is_some() {
                let enabled = en.fetch;
                b.push(Node::new(b.alloc(), root, Kind::Button, t("catalog.show_list"), "editor.catalog.toggle_text", r)
                    .enabled(enabled).focus(enabled, enabled && focus_for(Focus::CatalogToggleText)).invoke(Hit::CatalogToggleText));
            }
        }
        let _ = models_rect;
    }

    {
        let label = vm.fetch_label.clone();
        b.push(Node::new(b.alloc(), root, Kind::Button, label, "editor.fetch", g.fetch_btn)
            .enabled(en.fetch).focus(en.fetch, en.fetch && focus_for(Focus::FetchModels)).invoke(Hit::FetchModels));
    }
    if let Some(r) = g.suggested_btn {
        if let Some(label) = vm.suggested_models_label.as_ref() {
            b.push(Node::new(b.alloc(), root, Kind::Button, label, "editor.use_suggested", r)
                .enabled(en.fetch).focus(en.fetch, en.fetch && focus_for(Focus::UseSuggestedModels)).invoke(Hit::UseSuggestedModels));
        }
    }
    push_text(b, root, &vm.fetch_status, "editor.fetch_status", g.fetch_status.unwrap_or_default(), true);
    if let Some(err) = vm.edit_error.as_deref() {
        push_text(b, root, err, "editor.error", g.error.unwrap_or_default(), true);
    }
    b.push(Node::new(b.alloc(), root, Kind::Button, t("btn.cancel"), "editor.cancel", g.cancel_btn)
        .enabled(en.cancel).focus(en.cancel, en.cancel && focus_for(Focus::CancelEdit)).invoke(Hit::CancelEdit));
    b.push(Node::new(b.alloc(), root, Kind::Button, t("btn.save_provider"), "editor.save", g.save_btn)
        .enabled(en.save).focus(en.save, en.save && focus_for(Focus::Save)).invoke(Hit::Save));
}

// ---------------------------------------------------------------------------
// UI-thread action execution
// ---------------------------------------------------------------------------

enum Act {
    Invoke,
    Toggle,
    SetValue(String),
    Select,
    AddToSelection,
    RemoveFromSelection,
    Expand,
    Collapse,
    SetFocus,
}

struct Request {
    kind: Req,
    reply: mpsc::SyncSender<Response>,
}

enum Req {
    Snapshot,
    Act { node: u32, act: Act },
}

struct Response {
    code: i32,
    snapshot: Option<Snapshot>,
    old_toggle: Option<bool>,
    new_toggle: Option<bool>,
    old_selected: Option<bool>,
    new_selected: Option<bool>,
    old_expanded: Option<bool>,
    new_expanded: Option<bool>,
    old_value: Option<String>,
    new_value: Option<String>,
}

impl Response {
    fn fail(code: u32) -> Self {
        Self { code: code as i32, snapshot: None, old_toggle: None, new_toggle: None, old_selected: None, new_selected: None, old_expanded: None, new_expanded: None, old_value: None, new_value: None }
    }
}

fn requests() -> &'static Mutex<VecDeque<Request>> {
    static QUEUE: OnceLock<Mutex<VecDeque<Request>>> = OnceLock::new();
    QUEUE.get_or_init(|| Mutex::new(VecDeque::new()))
}

pub(super) fn wm_get_object(state: &mut UiState, wparam: usize, lparam: isize) -> Option<isize> {
    const UIA_ROOT_OBJECT_ID: isize = -25;
    a11y_debug!(format!("wm_get_object wparam={wparam} lparam={lparam}"));
    if lparam != UIA_ROOT_OBJECT_ID {
        return None;
    }
    let adapter = Arc::new(Adapter {
        hwnd: AtomicIsize::new(state.hwnd as isize),
        tid: AtomicU32::new(unsafe { GetCurrentThreadId() }),
        scale: AtomicU32::new(state.scale.to_bits()),
    });
    let provider: IRawElementProviderSimple = A11yProvider { adapter, node_id: 0 }.into();
    let hwnd = WinHwnd(state.hwnd);
    let r = unsafe { UiaReturnRawElementProvider(hwnd, WPARAM(wparam), LPARAM(lparam), &provider) };
    Some(r.0)
}

pub(super) fn drain_requests(state: &mut UiState) {
    a11y_debug!("drain enter");
    loop {
        let req = { requests().lock().ok().and_then(|mut q| q.pop_front()) };
        let Some(req) = req else { break };
        let response = match req.kind {
            Req::Snapshot => Response { code: 0, snapshot: Some(build_snapshot(state)), ..Response::fail(0) },
            Req::Act { node, act } => execute_action(state, node, act),
        };
        a11y_debug!(format!("drain reply code={}", response.code));
        let _ = req.reply.send(response);
    }
}

fn execute_action(state: &mut UiState, node_id: u32, act: Act) -> Response {
    let before = build_snapshot(state);
    let Some(node) = before.node(node_id).cloned() else { return Response::fail(UIA_E_ELEMENTNOTAVAILABLE) };
    // A popup-open trigger is disabled for pointer/keyboard input, but its expanded element must
    // still honor Collapse so UIA clients can dismiss the popup through its owning control.
    let dismiss_expanded = matches!(act, Act::Collapse) && node.expanded == Some(true);
    if !node.enabled && !dismiss_expanded {
        return Response::fail(UIA_E_ELEMENTNOTENABLED);
    }
    let old_toggle = node.toggle;
    let old_selected = node.selected;
    let old_expanded = node.expanded;
    let old_value = node.value_pattern.then_some(node.value.clone());
    let _act_name = match &act { Act::Invoke => "Invoke", Act::Toggle => "Toggle", Act::SetValue(_) => "SetValue", Act::Select => "Select", Act::AddToSelection => "AddToSelection", Act::RemoveFromSelection => "RemoveFromSelection", Act::Expand => "Expand", Act::Collapse => "Collapse", Act::SetFocus => "SetFocus" };
    a11y_debug!(format!("execute_action node={node_id} act={_act_name} old_toggle={old_toggle:?} old_selected={old_selected:?} old_expanded={old_expanded:?}"));
    let mut code = 0i32;
    let ok = match act {
        Act::Invoke => {
            if !node.invoke || node.action.is_none() { return Response::fail(UIA_E_NOTSUPPORTED); }
            perform_node(state, node_id, &node, false);
            true
        }
        Act::Toggle => {
            if node.toggle.is_none() { return Response::fail(UIA_E_NOTSUPPORTED); }
            perform_node(state, node_id, &node, false);
            true
        }
        Act::Select => {
            if node.selected.is_none() { return Response::fail(UIA_E_NOTSUPPORTED); }
            perform_node(state, node_id, &node, false);
            true
        }
        Act::AddToSelection | Act::RemoveFromSelection => {
            if node.selected.is_none() { return Response::fail(UIA_E_NOTSUPPORTED); }
            if node.kind == Kind::TabItem || node.kind == Kind::Radio {
                if act_is_add(&act) && node.selected == Some(true) { true } else if !act_is_add(&act) && node.selected == Some(false) { true } else { perform_node(state, node_id, &node, false); true }
            } else {
                return Response::fail(UIA_E_INVALIDOPERATION);
            }
        }
        Act::Expand => {
            if node.expanded.is_none() { return Response::fail(UIA_E_NOTSUPPORTED); }
            if node.expanded == Some(false) { perform_node(state, node_id, &node, false); }
            true
        }
        Act::Collapse => {
            if node.expanded.is_none() { return Response::fail(UIA_E_NOTSUPPORTED); }
            if node.expanded == Some(true) {
                match node.automation_id {
                    "settings.language" => { state.close_lang_menu(); }
                    "editor.template.select" => { state.close_template_menu(); }
                    "tools.inject.open" => { state.close_inject_dropdown(); state.invalidate(); }
                    "editor.catalog.group" => { perform_node(state, node_id, &node, false); }
                    _ => { perform_node(state, node_id, &node, false); }
                }
            }
            true
        }
        Act::SetFocus => {
            if !node.focusable { return Response::fail(UIA_E_ELEMENTNOTENABLED); }
            focus_node(state, &node);
            true
        }
        Act::SetValue(ref value) => {
            if !node.value_pattern { return Response::fail(UIA_E_NOTSUPPORTED); }
            if node.read_only { return Response::fail(UIA_E_INVALIDOPERATION); }
            match set_value(state, node_id, value) {
                Ok(()) => true,
                Err(e) => { code = e; false }
            }
        }
    };
    if !ok && code == 0 { code = UIA_E_NOTSUPPORTED as i32; }
    a11y_debug!(format!("execute_action done node={node_id} act={_act_name} code={code} ok={ok}"));
    let after = build_snapshot(state);
    let find = |snap: &Snapshot| after_match(snap, &node);
    let newnode = if code == 0 { find(&after) } else { None };
    Response {
        code,
        old_toggle,
        new_toggle: newnode.as_ref().and_then(|n| n.toggle),
        old_selected,
        new_selected: newnode.as_ref().and_then(|n| n.selected),
        old_expanded,
        new_expanded: newnode.as_ref().and_then(|n| n.expanded),
        old_value,
        new_value: newnode.as_ref().and_then(|n| n.value_pattern.then_some(n.value.clone())),
        snapshot: Some(after),
    }
}

fn act_is_add(a: &Act) -> bool { matches!(a, Act::AddToSelection) }

fn after_match(snapshot: &Snapshot, old: &Node) -> Option<Node> {
    if let Some(n) = snapshot.node(old.id) {
        if n.automation_id == old.automation_id { return Some(n.clone()); }
    }
    snapshot.nodes.iter().find(|n| n.automation_id == old.automation_id && n.name == old.name).cloned()
}

fn focus_node(state: &mut UiState, node: &Node) {
    match node.action {
        Some(Action::Hit(hit)) => focus_hit(state, hit),
        Some(Action::Value(field)) => focus_value(state, field),
        None => {}
    }
}

fn focus_value(state: &mut UiState, field: ValueField) {
    if state.hwnd.is_null() { return; }
    unsafe {
        match field {
            ValueField::Name => { SetFocus(state.h_name); }
            ValueField::Url => { SetFocus(state.h_url); }
            ValueField::ModelsUrl => { SetFocus(state.h_models_url); }
            ValueField::Key => { state.focus = Some(Focus::EditKey); SetFocus(state.h_key); }
            ValueField::Models => { state.focus = Some(Focus::EditModels); SetFocus(state.h_models); }
            ValueField::CatalogQuery => { state.focus = Some(Focus::CatalogSearch); SetFocus(state.hwnd); }
            ValueField::ProxyHost | ValueField::ProxyPort | ValueField::ProxyUser | ValueField::ProxyPass => {
                let h = match field {
                    ValueField::ProxyHost => state.h_proxy_host,
                    ValueField::ProxyPort => state.h_proxy_port,
                    ValueField::ProxyUser => state.h_proxy_user,
                    _ => state.h_proxy_pass,
                };
                let idx = settings_native_index(field).unwrap_or(SETTINGS_FOCUS_PROXY_HOST);
                state.settings_focus = idx;
                state.settings_focus_visible = true;
                SetFocus(h);
            }
            ValueField::ExportPath | ValueField::ExportPass | ValueField::ImportPath | ValueField::ImportPass => {
                let vm = state.make_tools_vm();
                let g = tools_layout(state.client_w, state.client_h, &vm);
                let hit = if matches!(field, ValueField::ImportPath | ValueField::ImportPass) { Hit::ToolsExportPath } else { Hit::ToolsExportPath };
                let targets = g.focus_targets(&vm);
                if let Some(i) = targets.iter().position(|(h, _)| *h == hit) {
                    state.set_tools_focus_index(&targets, i);
                }
                let h = match field {
                    ValueField::ExportPath => state.h_export_path,
                    ValueField::ExportPass => state.h_export_pass,
                    ValueField::ImportPath => state.h_import_path,
                    _ => state.h_import_pass,
                };
                SetFocus(h);
            }
            ValueField::Reader => {
                if !state.h_reader.is_null() && !state.hwnd.is_null() { SetFocus(state.h_reader); }
            }
            ValueField::RawResponse => {}
        }
        state.invalidate();
    }
}

fn settings_native_index(field: ValueField) -> Option<usize> {
    match field {
        ValueField::ProxyHost => Some(SETTINGS_FOCUS_PROXY_HOST),
        ValueField::ProxyPort => Some(SETTINGS_FOCUS_PROXY_PORT),
        ValueField::ProxyUser => Some(SETTINGS_FOCUS_PROXY_USERNAME),
        ValueField::ProxyPass => Some(SETTINGS_FOCUS_PROXY_PASSWORD),
        _ => None,
    }
}

fn focus_hit(state: &mut UiState, hit: Hit) {
    if state.hwnd.is_null() { return; }
    match hit {
        Hit::Refresh => { state.focus = Some(Focus::Refresh); unsafe { SetFocus(state.hwnd); } }
        Hit::AddProvider => { state.focus = Some(Focus::AddProvider); unsafe { SetFocus(state.hwnd); } }
        Hit::ProviderRow(_) => { state.focus = Some(Focus::ProviderList); unsafe { SetFocus(state.hwnd); } }
        Hit::ModelRow(_) => { state.focus = Some(Focus::ModelList); unsafe { SetFocus(state.hwnd); } }
        Hit::EditProvider => { state.focus = Some(Focus::EditProvider); unsafe { SetFocus(state.hwnd); } }
        Hit::DeleteProvider => { state.focus = Some(Focus::DeleteProvider); unsafe { SetFocus(state.hwnd); } }
        Hit::Undo => { state.focus = Some(Focus::Undo); unsafe { SetFocus(state.hwnd); } }
        Hit::Apply => { state.focus = Some(Focus::Apply); unsafe { SetFocus(state.hwnd); } }
        Hit::CopyBaseUrl => { state.focus = Some(Focus::CopyBaseUrl); unsafe { SetFocus(state.hwnd); } }
        Hit::CopyAuthKey => { state.focus = Some(Focus::CopyAuthKey); unsafe { SetFocus(state.hwnd); } }
        Hit::Settings => { state.focus = Some(Focus::Settings); unsafe { SetFocus(state.hwnd); } }
        Hit::Tools => { state.focus = Some(Focus::Tools); unsafe { SetFocus(state.hwnd); } }
        Hit::ToastClose => { state.focus = Some(Focus::ToastClose); unsafe { SetFocus(state.hwnd); } }
        Hit::AuthSelect => { state.focus = Some(Focus::EditAuth); unsafe { SetFocus(state.hwnd); } }
        Hit::CopyKey => { state.focus = Some(Focus::CopyKey); unsafe { SetFocus(state.hwnd); } }
        Hit::FetchModels => { state.focus = Some(Focus::FetchModels); unsafe { SetFocus(state.hwnd); } }
        Hit::UseSuggestedModels => { state.focus = Some(Focus::UseSuggestedModels); unsafe { SetFocus(state.hwnd); } }
        Hit::TemplateSelect => { state.focus = Some(Focus::EditTemplate); unsafe { SetFocus(state.hwnd); } }
        Hit::CancelEdit => { state.focus = Some(Focus::CancelEdit); unsafe { SetFocus(state.hwnd); } }
        Hit::Save => { state.focus = Some(Focus::Save); unsafe { SetFocus(state.hwnd); } }
        Hit::CatalogSearch | Hit::CatalogClear => { state.focus = Some(Focus::CatalogSearch); unsafe { SetFocus(state.hwnd); } }
        Hit::CatalogToggleText => { state.focus = Some(Focus::CatalogToggleText); unsafe { SetFocus(state.hwnd); } }
        Hit::CatalogDeselectAll => { state.focus = Some(Focus::CatalogDeselectAll); unsafe { SetFocus(state.hwnd); } }
        Hit::SettingsLanguage | Hit::Language => { state.settings_focus = SETTINGS_FOCUS_LANGUAGE; state.settings_focus_visible = true; unsafe { SetFocus(state.hwnd); } }
        Hit::SettingsAutostart | Hit::Autostart => { state.settings_focus = SETTINGS_FOCUS_AUTOSTART; state.settings_focus_visible = true; unsafe { SetFocus(state.hwnd); } }
        Hit::SettingsTray if state.autostart_on => { state.settings_focus = SETTINGS_FOCUS_TRAY; state.settings_focus_visible = true; unsafe { SetFocus(state.hwnd); } }
        Hit::SettingsMask => { state.settings_focus = SETTINGS_FOCUS_MASK; state.settings_focus_visible = true; unsafe { SetFocus(state.hwnd); } }
        Hit::SettingsProxyToggle => { state.settings_focus = SETTINGS_FOCUS_PROXY_ENABLE; state.settings_focus_visible = true; unsafe { SetFocus(state.hwnd); } }
        Hit::SettingsProxySocks5 | Hit::SettingsProxyHttp => { state.settings_focus = SETTINGS_FOCUS_PROXY_SCHEME; state.settings_focus_visible = true; unsafe { SetFocus(state.hwnd); } }
        Hit::SettingsProxyTest => { state.settings_focus = SETTINGS_FOCUS_PROXY_TEST; state.settings_focus_visible = true; unsafe { SetFocus(state.hwnd); } }
        Hit::SettingsUpdate => { state.settings_focus = SETTINGS_FOCUS_UPDATE; state.settings_focus_visible = true; unsafe { SetFocus(state.hwnd); } }
        Hit::SettingsAutoUpdate => { state.settings_focus = SETTINGS_FOCUS_AUTO_UPDATE; state.settings_focus_visible = true; unsafe { SetFocus(state.hwnd); } }
        Hit::SettingsSkip => { state.settings_focus = SETTINGS_FOCUS_SKIP_UPDATE; state.settings_focus_visible = true; unsafe { SetFocus(state.hwnd); } }
        Hit::SettingsDone => { state.settings_focus = SETTINGS_FOCUS_DONE; state.settings_focus_visible = true; unsafe { SetFocus(state.hwnd); } }
        Hit::SettingsClose => { unsafe { SetFocus(state.hwnd); } }
        Hit::LanguageItem(i) => { state.lang_menu_focus = i; unsafe { SetFocus(state.hwnd); } }
        Hit::ToolsInjectOpen(row) => {
            let vm = state.make_tools_vm();
            let g = tools_layout(state.client_w, state.client_h, &vm);
            let targets = g.focus_targets(&vm);
            if let Some(i) = targets.iter().position(|(h, _)| *h == Hit::ToolsInjectOpen(row)) { state.set_tools_focus_index(&targets, i); }
        }
        Hit::ModalButton(i) => state.set_modal_focus(i),
        Hit::ToolsClose | Hit::ToolsDone | Hit::ToolsCopyPath | Hit::ToolsRefresh | Hit::ToolsPrimary | Hit::ToolsItem(_) | Hit::ToolsInjectApply | Hit::ToolsInjectRestoreAll | Hit::ToolsInjectViewer | Hit::ToolsExportModeExport | Hit::ToolsExportModeImport | Hit::ToolsExportPath | Hit::ToolsExportPassword | Hit::ToolsExportBrowse | Hit::ToolsExportSubmit | Hit::ToolsInjectOption(_, _) | Hit::ReaderCopyAll | Hit::ReaderClose => {
            let vm = state.make_tools_vm();
            let g = tools_layout(state.client_w, state.client_h, &vm);
            let targets = g.focus_targets(&vm);
            if let Some(i) = targets.iter().position(|(h, _)| *h == hit) { state.set_tools_focus_index(&targets, i); }
        }
        _ => {}
    }
}

fn perform_node(state: &mut UiState, node_id: u32, node: &Node, focus_only: bool) {
    if focus_only { return; }
    // Keep focus coherent with the command: invoking/toggling selects the real keyboard target.
    if node.kind != Kind::Text {
        match node.action {
            Some(Action::Hit(Hit::ToolsInjectOption(_, _))) => { /* selection closes menu */ }
            Some(Action::Hit(Hit::TemplateItem(_))) => { state.tpl_menu_focus = match node.action { Some(Action::Hit(Hit::TemplateItem(i))) => i, _ => 0 }; }
            Some(Action::Hit(_)) => focus_node(state, node),
            _ => {}
        }
    }
    let _ = node_id;
    if let Some(Action::Hit(hit)) = node.action {
        match hit {
            Hit::TemplateItem(i) => { state.tpl_menu_focus = i; state.choose_template(i); }
            Hit::ModalButton(i) => { state.set_modal_focus(i); state.activate_modal(i); }
            _ => state.dispatch_hit(hit, false),
        }
    }
    state.invalidate();
}

fn set_value(state: &mut UiState, _node_id: u32, value: &str) -> Result<(), i32> {
    let set = |h: HWND, s: &str| {
        if h.is_null() { return; }
        let w = to_wide(s);
        unsafe { SetWindowTextW(h, w.as_ptr()); }
    };
    let field = {
        let snap = build_snapshot(state);
        match snap.node(_node_id).and_then(|n| n.action) {
            Some(Action::Value(f)) => f,
            _ => return Err(UIA_E_NOTSUPPORTED as i32),
        }
    };
    match field {
        ValueField::Name => set(state.h_name, value),
        ValueField::Url => set(state.h_url, value),
        ValueField::ModelsUrl => set(state.h_models_url, value),
        ValueField::Key => {
            if state.key_is_masked { state.on_key_edit_focused(); }
            set(state.h_key, value);
        }
        ValueField::Models => set(state.h_models, value),
        ValueField::CatalogQuery => {
            if state.page != PAGE_EDIT || state.fetch.is_some() || state.check.is_some() { return Err(UIA_E_ELEMENTNOTENABLED as i32); }
            let Some(st) = state.catalog.as_mut() else { return Err(UIA_E_ELEMENTNOTAVAILABLE as i32); };
            st.query = value.chars().filter(|c| !c.is_control()).take(120).collect();
            st.scroll = 0.0;
            state.on_catalog_search_changed();
        }
        ValueField::ProxyHost | ValueField::ProxyPort | ValueField::ProxyUser | ValueField::ProxyPass => {
            if !state.settings_open || !state.proxy.enabled { return Err(UIA_E_ELEMENTNOTENABLED as i32); }
            match field {
                ValueField::ProxyHost => set(state.h_proxy_host, value),
                ValueField::ProxyPort => set(state.h_proxy_port, value),
                ValueField::ProxyUser => set(state.h_proxy_user, value),
                _ => set(state.h_proxy_pass, value),
            }
            // SetWindowTextW dispatches EN_CHANGE synchronously; keep models aligned even if the
            // text was already identical.
            state.on_proxy_control_changed(match field {
                ValueField::ProxyHost => ID_PROXY_HOST,
                ValueField::ProxyPort => ID_PROXY_PORT,
                ValueField::ProxyUser => ID_PROXY_USER,
                _ => ID_PROXY_PASS,
            });
        }
        ValueField::ExportPath | ValueField::ExportPass | ValueField::ImportPath | ValueField::ImportPass => {
            if !state.tools_open || state.transfer_busy() { return Err(UIA_E_ELEMENTNOTENABLED as i32); }
            let h = match field {
                ValueField::ExportPath => state.h_export_path,
                ValueField::ExportPass => state.h_export_pass,
                ValueField::ImportPath => state.h_import_path,
                _ => state.h_import_pass,
            };
            set(h, value);
            // Sync the draft fields directly as well as via EN_CHANGE.
            match field {
                ValueField::ExportPath => state.tools_export_path = value.to_string(),
                ValueField::ExportPass => state.tools_export_password = value.to_string(),
                ValueField::ImportPath => state.tools_import_path = value.to_string(),
                ValueField::ImportPass => state.tools_import_password = value.to_string(),
                _ => {}
            }
            state.tools_export_armed = None;
            state.tools_export_notice = None;
            state.tools_import_notice = None;
        }
        ValueField::Reader | ValueField::RawResponse => return Err(UIA_E_INVALIDOPERATION as i32),
    }
    state.invalidate();
    Ok(())
}

// ---------------------------------------------------------------------------
// COM provider
// ---------------------------------------------------------------------------

struct Adapter {
    hwnd: AtomicIsize,
    tid: AtomicU32,
    scale: AtomicU32,
}

impl Adapter {
    fn hwnd_isize(&self) -> isize { self.hwnd.load(Ordering::SeqCst) }

    fn request(&self, kind: Req) -> WinResult<Response> {
        let hwnd = self.hwnd_isize();
        if hwnd == 0 { return element_gone(); }
        let _summary = match &kind { Req::Snapshot => "Snapshot".to_string(), Req::Act { node, .. } => format!("Act({node})") };
        a11y_debug!(format!("request enter {_summary} hwnd={hwnd}"));
        if self.tid.load(Ordering::SeqCst) == unsafe { GetCurrentThreadId() } {
            let ptr = STATE.load(Ordering::SeqCst);
            if ptr.is_null() { return element_gone(); }
            let state = unsafe { &mut *ptr };
            let response = match kind {
                Req::Snapshot => Response { code: 0, snapshot: Some(build_snapshot(state)), ..Response::fail(0) },
                Req::Act { node, act } => execute_action(state, node, act),
            };
            return Ok(response);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        requests().lock().map_err(|_| WinError::from_hresult(HRESULT(E_FAIL)))?.push_back(Request { kind, reply: tx });
        let posted = unsafe { PostMessageW(hwnd as HWND, WM_A11Y_REQUEST, 0, 0) };
        if posted == 0 {
            return Err(WinError::from_hresult(HRESULT(E_FAIL)));
        }
        a11y_debug!(format!("request posted {_summary} ok={posted}"));
        let r = rx.recv_timeout(Duration::from_secs(8));
        a11y_debug!(format!("request recv {_summary} ok={}", r.is_ok()));
        r.map_err(|_| WinError::from_hresult(HRESULT(RPC_E_TIMEOUT)))
    }

    fn snapshot(&self) -> WinResult<Snapshot> {
        let r = self.request(Req::Snapshot)?;
        r.snapshot.ok_or_else(|| WinError::from_hresult(HRESULT(E_FAIL)))
    }
}

const RPC_E_TIMEOUT: i32 = 0x8001011Fu32 as i32;

#[allow(non_snake_case)]
mod vtable_names {
    // E_FAIL is not exported as a constant by windows::core.
    pub const E_FAIL: i32 = 0x80004005u32 as i32;
}
use vtable_names::E_FAIL;

/// Native child controls are input/paint implementation details of the controls published by
/// `A11yProvider`. Answering their WM_GETOBJECT with a non-control/non-content provider keeps
/// the real HWNDs (and IME/painting) intact while UIA does not add duplicate anonymous panes.
#[implement(IRawElementProviderSimple)]
struct HiddenNativeProxy {
    hwnd: isize,
}

impl IRawElementProviderSimple_Impl for HiddenNativeProxy_Impl {
    fn ProviderOptions(&self) -> WinResult<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, _patternid: UIA_PATTERN_ID) -> WinResult<IUnknown> {
        not_supported()
    }

    fn GetPropertyValue(&self, propertyid: UIA_PROPERTY_ID) -> WinResult<VARIANT> {
        let v = if propertyid == UIA_ProcessIdPropertyId {
            VARIANT::from(std::process::id() as i32)
        } else if propertyid == UIA_NativeWindowHandlePropertyId {
            VARIANT::from(self.hwnd as i32)
        } else if propertyid == UIA_IsControlElementPropertyId || propertyid == UIA_IsContentElementPropertyId || propertyid == UIA_IsOffscreenPropertyId {
            VARIANT::from(false)
        } else if propertyid == UIA_ControlTypePropertyId {
            VARIANT::from(UIA_PaneControlTypeId.0)
        } else {
            VARIANT::default()
        };
        Ok(v)
    }

    fn HostRawElementProvider(&self) -> WinResult<IRawElementProviderSimple> {
        not_supported()
    }
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot,
    IInvokeProvider,
    IToggleProvider,
    IValueProvider,
    ISelectionItemProvider,
    IExpandCollapseProvider
)]
struct A11yProvider {
    adapter: Arc<Adapter>,
    node_id: u32,
}

impl A11yProvider {
    fn node(&self) -> WinResult<Node> {
        let snapshot = self.adapter.snapshot()?;
        snapshot.node(self.node_id).cloned().ok_or_else(|| err(UIA_E_ELEMENTNOTAVAILABLE))
    }

    fn act(&self, action: Act) -> WinResult<Response> {
        let r = self.adapter.request(Req::Act { node: self.node_id, act: action })?;
        if r.code < 0 {
            Err(WinError::from_hresult(HRESULT(r.code)))
        } else {
            Ok(r)
        }
    }

    fn fragment(&self, id: u32) -> IRawElementProviderFragment {
        let p: IRawElementProviderFragment = A11yProvider { adapter: self.adapter.clone(), node_id: id }.into();
        p
    }

    fn ensure_kind(&self, allowed: &[Kind]) -> WinResult<Node> {
        let node = self.node()?;
        if !allowed.contains(&node.kind) && node.expanded.is_none() && node.toggle.is_none() && node.selected.is_none() && !node.invoke {
            return not_supported();
        }
        Ok(node)
    }
}

impl Drop for A11yProvider {
    fn drop(&mut self) {
        // COM objects can be released on UIA's worker thread. No UI state is touched here.
    }
}

impl IRawElementProviderSimple_Impl for A11yProvider_Impl {
    fn ProviderOptions(&self) -> WinResult<ProviderOptions> {
        a11y_debug!(format!("ProviderOptions node={}", self.node_id));
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, patternid: UIA_PATTERN_ID) -> WinResult<IUnknown> {
        a11y_debug!(format!("GetPatternProvider node={} pattern={}", self.node_id, patternid.0));
        let node = self.node()?;
        let supported = if patternid == UIA_InvokePatternId { node.invoke }
            else if patternid == UIA_TogglePatternId { node.toggle.is_some() }
            else if patternid == UIA_ValuePatternId { node.value_pattern }
            else if patternid == UIA_SelectionItemPatternId { node.selected.is_some() }
            else if patternid == UIA_ExpandCollapsePatternId { node.expanded.is_some() }
            else { false };
        if supported {
            Ok(self.to_interface::<IUnknown>())
        } else {
            not_supported()
        }
    }

    fn GetPropertyValue(&self, propertyid: UIA_PROPERTY_ID) -> WinResult<VARIANT> {
        a11y_debug!(format!("GetPropertyValue node={} prop={}", self.node_id, propertyid.0));
        let snapshot = self.adapter.snapshot()?;
        let node = snapshot.node(self.node_id).ok_or_else(|| err(UIA_E_ELEMENTNOTAVAILABLE))?;
        let v = if propertyid == UIA_NamePropertyId {
            VARIANT::from(node.name.as_str())
        } else if propertyid == UIA_AutomationIdPropertyId {
            VARIANT::from(node.automation_id)
        } else if propertyid == UIA_ControlTypePropertyId {
            VARIANT::from(node.kind.control_type())
        } else if propertyid == UIA_LocalizedControlTypePropertyId {
            VARIANT::from(match node.kind {
                Kind::Root | Kind::Dialog => "window",
                Kind::Group => "group",
                Kind::Button => "button",
                Kind::Toggle => "check box",
                Kind::Radio => "radio button",
                Kind::ListItem => "list item",
                Kind::TabItem => "tab item",
                Kind::Option => "option",
                Kind::Edit => "edit",
                Kind::Combo => "combo box",
                Kind::Text => "text",
                Kind::MenuItem => "menu item",
            })
        } else if propertyid == UIA_IsEnabledPropertyId {
            VARIANT::from(node.enabled)
        } else if propertyid == UIA_IsKeyboardFocusablePropertyId {
            VARIANT::from(node.focusable)
        } else if propertyid == UIA_HasKeyboardFocusPropertyId {
            VARIANT::from(node.focused)
        } else if propertyid == UIA_IsOffscreenPropertyId {
            VARIANT::from(false)
        } else if propertyid == UIA_IsControlElementPropertyId || propertyid == UIA_IsContentElementPropertyId {
            // Disabled controls remain in the UIA tree (with IsEnabled=false); only absent
            // surfaces/controls are omitted from the snapshot.
            VARIANT::from(true)
        } else if propertyid == UIA_IsPasswordPropertyId {
            VARIANT::from(node.password)
        } else if propertyid == UIA_HelpTextPropertyId {
            VARIANT::from(node.help.as_str())
        } else if propertyid == UIA_FullDescriptionPropertyId {
            VARIANT::from(node.help.as_str())
        } else if propertyid == UIA_AccessKeyPropertyId {
            VARIANT::from("")
        } else if propertyid == UIA_ValueValuePropertyId {
            if !node.value_pattern { return not_supported(); }
            VARIANT::from(node.value.as_str())
        } else if propertyid == UIA_ValueIsReadOnlyPropertyId {
            if !node.value_pattern { return not_supported(); }
            VARIANT::from(node.read_only || !node.enabled)
        } else if propertyid == UIA_ToggleToggleStatePropertyId {
            let Some(on) = node.toggle else { return not_supported(); };
            VARIANT::from(if on { ToggleState_On.0 } else { ToggleState_Off.0 })
        } else if propertyid == UIA_SelectionItemIsSelectedPropertyId {
            let Some(on) = node.selected else { return not_supported(); };
            VARIANT::from(on)
        } else if propertyid == UIA_ExpandCollapseExpandCollapseStatePropertyId {
            let Some(open) = node.expanded else { return not_supported(); };
            VARIANT::from(if open { ExpandCollapseState_Expanded.0 } else { ExpandCollapseState_Collapsed.0 })
        } else if propertyid == UIA_IsInvokePatternAvailablePropertyId {
            VARIANT::from(node.invoke)
        } else if propertyid == UIA_IsTogglePatternAvailablePropertyId {
            VARIANT::from(node.toggle.is_some())
        } else if propertyid == UIA_IsValuePatternAvailablePropertyId {
            VARIANT::from(node.value_pattern)
        } else if propertyid == UIA_IsSelectionItemPatternAvailablePropertyId {
            VARIANT::from(node.selected.is_some())
        } else if propertyid == UIA_IsExpandCollapsePatternAvailablePropertyId {
            VARIANT::from(node.expanded.is_some())
        } else if propertyid == UIA_IsSelectionPatternAvailablePropertyId || propertyid == UIA_IsTextPatternAvailablePropertyId {
            VARIANT::from(false)
        } else if propertyid == UIA_LiveSettingPropertyId {
            VARIANT::from(if node.live { 2 } else { 0 }) // Polite vs Off
        } else if propertyid == UIA_ProcessIdPropertyId {
            VARIANT::from(std::process::id() as i32)
        } else if propertyid == UIA_FrameworkIdPropertyId {
            VARIANT::from("ClaudeSwitch")
        } else if propertyid == UIA_ClassNamePropertyId {
            VARIANT::from("ClaudeSwitch.A11y")
        } else if propertyid == UIA_IsRequiredForFormPropertyId || propertyid == UIA_IsDataValidForFormPropertyId {
            VARIANT::from(false)
        } else {
            VARIANT::default()
        };
        a11y_debug!(format!("GetPropertyValue done node={} prop={}", self.node_id, propertyid.0));
        Ok(v)
    }

    fn HostRawElementProvider(&self) -> WinResult<IRawElementProviderSimple> {
        a11y_debug!(format!("HostRaw node={}", self.node_id));
        if self.node_id == 0 {
            unsafe { UiaHostProviderFromHwnd(WinHwnd(self.adapter.hwnd_isize() as *mut std::ffi::c_void)) }
        } else {
            not_supported()
        }
    }
}

impl IRawElementProviderFragment_Impl for A11yProvider_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> WinResult<IRawElementProviderFragment> {
        let snapshot = self.adapter.snapshot()?;
        a11y_debug!(format!("Navigate node={} nodes={} dir={}", self.node_id, snapshot.nodes.len(), direction.0));
        let node = snapshot.node(self.node_id).ok_or_else(|| err(UIA_E_ELEMENTNOTAVAILABLE))?;
        if direction == NavigateDirection_Parent {
            if node.id == 0 { return not_supported(); }
            return Ok(self.fragment(node.parent));
        }
        let siblings = snapshot.children(node.parent);
        if direction == NavigateDirection_NextSibling || direction == NavigateDirection_PreviousSibling {
            let Some(pos) = siblings.iter().position(|n| n.id == node.id) else { return not_supported(); };
            let next = if direction == NavigateDirection_NextSibling { siblings.get(pos + 1) } else if pos > 0 { siblings.get(pos - 1) } else { None };
            return next.map(|n| self.fragment(n.id)).ok_or_else(WinError::empty);
        }
        if direction == NavigateDirection_FirstChild {
            let children = snapshot.children(node.id);
            return children.first().map(|n| self.fragment(n.id)).ok_or_else(WinError::empty);
        }
        if direction == NavigateDirection_LastChild {
            let children = snapshot.children(node.id);
            return children.last().map(|n| self.fragment(n.id)).ok_or_else(WinError::empty);
        }
        not_supported()
    }

    fn GetRuntimeId(&self) -> WinResult<*mut SAFEARRAY> {
        a11y_debug!(format!("GetRuntimeId node={}", self.node_id));
        unsafe {
            let arr = SafeArrayCreateVector(VT_I4, 0, 3);
            if arr.is_null() { return Err(WinError::from_hresult(HRESULT(E_OUTOFMEMORY))); }
            for (idx, val) in [UiaAppendRuntimeId as i32, std::process::id() as i32, self.node_id as i32].into_iter().enumerate() {
                let mut v = val;
                let _ = SafeArrayPutElement(arr, &(idx as i32), &mut v as *mut _ as *const _);
            }
            Ok(arr)
        }
    }

    fn BoundingRectangle(&self) -> WinResult<UiaRect> {
        let snapshot = self.adapter.snapshot()?;
        let node = snapshot.node(self.node_id).ok_or_else(|| err(UIA_E_ELEMENTNOTAVAILABLE))?;
        let s = snapshot.scale.max(0.1);
        let hwnd = WinHwnd(self.adapter.hwnd_isize() as *mut std::ffi::c_void);
        let mut pt = WinPoint { x: (node.rect.x * s).round() as i32, y: (node.rect.y * s).round() as i32 };
        let ok = unsafe { ClientToScreen(hwnd, &mut pt).as_bool() };
        let (x, y) = if ok { (pt.x as f64, pt.y as f64) } else { ((node.rect.x * s) as f64, (node.rect.y * s) as f64) };
        Ok(UiaRect { left: x, top: y, width: (node.rect.w * s).max(0.0) as f64, height: (node.rect.h * s).max(0.0) as f64 })
    }

    fn GetEmbeddedFragmentRoots(&self) -> WinResult<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> WinResult<()> {
        let _ = self.act(Act::SetFocus)?;
        Ok(())
    }

    fn FragmentRoot(&self) -> WinResult<IRawElementProviderFragmentRoot> {
        a11y_debug!(format!("FragmentRoot node={}", self.node_id));
        if self.node_id == 0 {
            Ok(self.to_interface::<IRawElementProviderFragmentRoot>())
        } else {
            Ok(A11yProvider { adapter: self.adapter.clone(), node_id: 0 }.into())
        }
    }
}

const E_OUTOFMEMORY: i32 = 0x8007000Eu32 as i32;

impl IRawElementProviderFragmentRoot_Impl for A11yProvider_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> WinResult<IRawElementProviderFragment> {
        let snapshot = self.adapter.snapshot()?;
        let s = snapshot.scale.max(0.1) as f64;
        let hwnd = WinHwnd(self.adapter.hwnd_isize() as *mut std::ffi::c_void);
        let mut pt = WinPoint { x: x.round() as i32, y: y.round() as i32 };
        unsafe { let _ = ScreenToClient(hwnd, &mut pt); };
        let (lx, ly) = (pt.x as f64 / s, pt.y as f64 / s);
        // Prefer the deepest/on-top painted hit: later actionable nodes win ties (popup/modal).
        let mut hit: Option<u32> = None;
        for n in &snapshot.nodes {
            if n.id == 0 { continue; }
            let r = n.rect;
            if lx >= r.x as f64 && lx < (r.x + r.w) as f64 && ly >= r.y as f64 && ly < (r.y + r.h) as f64 && n.action.is_some() {
                hit = Some(n.id);
            }
        }
        Ok(self.fragment(hit.unwrap_or(0)))
    }

    fn GetFocus(&self) -> WinResult<IRawElementProviderFragment> {
        let snapshot = self.adapter.snapshot()?;
        let id = snapshot.nodes.iter().find(|n| n.focused).map(|n| n.id).unwrap_or(0);
        Ok(self.fragment(id))
    }
}

impl IInvokeProvider_Impl for A11yProvider_Impl {
    fn Invoke(&self) -> WinResult<()> {
        let r = self.act(Act::Invoke)?;
        unsafe {
            let p = self.to_interface::<IRawElementProviderSimple>();
            let _ = UiaRaiseAutomationEvent(&p, UIA_Invoke_InvokedEventId);
        }
        let _ = r;
        Ok(())
    }
}

impl IToggleProvider_Impl for A11yProvider_Impl {
    fn Toggle(&self) -> WinResult<()> {
        let r = self.act(Act::Toggle)?;
        if let (Some(old), Some(new)) = (r.old_toggle, r.new_toggle) {
            unsafe {
                let p = self.to_interface::<IRawElementProviderSimple>();
                let oldv = VARIANT::from(if old { ToggleState_On.0 } else { ToggleState_Off.0 });
                let newv = VARIANT::from(if new { ToggleState_On.0 } else { ToggleState_Off.0 });
                let _ = UiaRaiseAutomationPropertyChangedEvent(&p, UIA_ToggleToggleStatePropertyId, &oldv, &newv);
            }
        }
        Ok(())
    }

    fn ToggleState(&self) -> WinResult<ToggleState> {
        let node = self.node()?;
        let on = node.toggle.ok_or_else(|| err(UIA_E_NOTSUPPORTED))?;
        Ok(if on { ToggleState_On } else { ToggleState_Off })
    }
}

impl IValueProvider_Impl for A11yProvider_Impl {
    fn SetValue(&self, val: &windows::core::PCWSTR) -> WinResult<()> {
        if val.is_null() { return Err(WinError::from_hresult(E_INVALIDARG)); }
        let text = unsafe { val.to_string() }.map_err(|_| WinError::from_hresult(E_INVALIDARG))?;
        let r = self.act(Act::SetValue(text))?;
        if let (Some(old), Some(new)) = (r.old_value, r.new_value) {
            unsafe {
                let p = self.to_interface::<IRawElementProviderSimple>();
                let oldv = VARIANT::from(old.as_str());
                let newv = VARIANT::from(new.as_str());
                let _ = UiaRaiseAutomationPropertyChangedEvent(&p, UIA_ValueValuePropertyId, &oldv, &newv);
            }
        }
        Ok(())
    }

    fn Value(&self) -> WinResult<windows::core::BSTR> {
        let node = self.node()?;
        if !node.value_pattern { return not_supported(); }
        Ok(windows::core::BSTR::from(node.value.as_str()))
    }

    fn IsReadOnly(&self) -> WinResult<BOOL> {
        let node = self.node()?;
        if !node.value_pattern { return not_supported(); }
        Ok(BOOL::from(node.read_only || !node.enabled))
    }
}

impl ISelectionItemProvider_Impl for A11yProvider_Impl {
    fn Select(&self) -> WinResult<()> {
        let _ = self.act(Act::Select)?;
        unsafe {
            let p = self.to_interface::<IRawElementProviderSimple>();
            let _ = UiaRaiseAutomationEvent(&p, UIA_SelectionItem_ElementSelectedEventId);
        }
        Ok(())
    }

    fn AddToSelection(&self) -> WinResult<()> {
        let _ = self.act(Act::AddToSelection)?;
        Ok(())
    }

    fn RemoveFromSelection(&self) -> WinResult<()> {
        let _ = self.act(Act::RemoveFromSelection)?;
        Ok(())
    }

    fn IsSelected(&self) -> WinResult<BOOL> {
        let node = self.node()?;
        let on = node.selected.ok_or_else(|| err(UIA_E_NOTSUPPORTED))?;
        Ok(BOOL::from(on))
    }

    fn SelectionContainer(&self) -> WinResult<IRawElementProviderSimple> {
        not_supported()
    }
}

impl IExpandCollapseProvider_Impl for A11yProvider_Impl {
    fn Expand(&self) -> WinResult<()> {
        let _ = self.act(Act::Expand)?;
        unsafe {
            let p = self.to_interface::<IRawElementProviderSimple>();
            let _ = UiaRaiseAutomationEvent(&p, UIA_MenuOpenedEventId);
        }
        Ok(())
    }

    fn Collapse(&self) -> WinResult<()> {
        let _ = self.act(Act::Collapse)?;
        unsafe {
            let p = self.to_interface::<IRawElementProviderSimple>();
            let _ = UiaRaiseAutomationEvent(&p, UIA_MenuClosedEventId);
        }
        Ok(())
    }

    fn ExpandCollapseState(&self) -> WinResult<ExpandCollapseState> {
        let node = self.node()?;
        let open = node.expanded.ok_or_else(|| err(UIA_E_NOTSUPPORTED))?;
        Ok(if open { ExpandCollapseState_Expanded } else { ExpandCollapseState_Collapsed })
    }
}
