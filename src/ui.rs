//! ``Claude 模型切换器`` 的 Win32 原生主界面（「咖啡工坊」设计稿施工版）。
//!
//! 只使用 `windows-sys` 与 `claude_switch` 库：
//! - 整个界面由 [`paint::Canvas`] 双缓冲离屏绘制（GDI+ 矢量 + GDI ClearType 文字），
//!   布局与像素级绘制在 `view.rs` / `view_main.rs` / `view_editor.rs` / `view_overlay.rs`。
//! - 本文件是控制器：状态机、命中测试、交互、后台线程回收与消息循环。
//! - 编辑页的 5 个输入框仍是原生 `EDIT` 子窗口（密码样式、输入法、选择、复制都可靠），
//!   它们被精确摆到自绘输入框底板上方，其余全部自绘。
//! - Key 检测在后台线程调用 `netcheck::check_key`，UI 线程用短周期 timer 回收结果。
//!
//! 所有明文 Key 只从输入框流向 `ProviderDraft`，绝不进入任何窗口文本。

#![allow(unsafe_op_in_unsafe_fn)]
#![allow(dead_code)]

pub mod a11y;
pub mod icons;
pub mod motion;
pub mod paint;
#[cfg(all(windows, feature = "test-hooks"))]
pub mod test_hook;
pub mod theme;
pub mod tray;
pub mod view;
pub mod view_caption;
pub mod view_common;
pub mod view_editor;
pub mod view_main;
pub mod view_overlay;
pub mod view_settings;
pub mod view_tools;

use std::collections::{BTreeMap, HashSet};
use std::ffi::c_void;
use std::mem::zeroed;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::clipboard;
use claude_switch::autostart;
use claude_switch::i18n::{self, t, tf, tnf, Lang};
use claude_switch::instance::{MAIN_WINDOW_CLASS, WM_EXIT_FOR_UPDATE, WM_RESTORE_FROM_TRAY};
use claude_switch::inject::{InjectorField, InjectorInspection, InjectorValue};
use claude_switch::model::{
    mask_key, normalize_models_list_url, AuthMode, Provider, ProviderDraft,
};
use claude_switch::netcheck::{
    self, KeyCheckResult, KeyCheckStatus, ModelListResult, ModelListStatus,
};
use claude_switch::proxy::{
    self, ProxyConfig, ProxyConfigError, ProxyScheme, ProxyTestResult, ProxyTestStatus,
};
use claude_switch::service::{
    current_provider_id, visible_providers, ApplyError, ApplyOutcome, ApplyStage, AppService,
};
use claude_switch::settings::{CheckLevel, ModelField, SettingsInspection};
use claude_switch::templates::{self, ModelSupport};
use claude_switch::export as claude_export;
use claude_switch::tools as claude_tools;
use zeroize::{Zeroize, Zeroizing};

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateRectRgn, CreateSolidBrush, DeleteObject, EndPaint, GetMonitorInfoW,
    InvalidateRect, MonitorFromWindow, ScreenToClient, SetBkColor, SetBkMode, SetTextColor, SetWindowRgn,
    UpdateWindow, HBRUSH, HDC, HFONT, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_DONTADDTORECENT, OFN_EXPLORER, OFN_FILEMUSTEXIST,
    OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Controls::{
    EM_EMPTYUNDOBUFFER, EM_GETPASSWORDCHAR, EM_LINESCROLL, EM_SCROLLCARET, EM_SETSEL, EM_SETLIMITTEXT,
    EM_SETMARGINS, EM_SETPASSWORDCHAR, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX,
};
use windows_sys::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow,
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetCapture, GetFocus, GetKeyState, IsWindowEnabled, ReleaseCapture, SetCapture,
    SetFocus, VK_CONTROL, VK_DOWN, VK_END, VK_ESCAPE, VK_F10, VK_HOME, VK_LEFT, VK_MENU, VK_NEXT, VK_PRIOR,
    VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos,
    GetForegroundWindow, GetMessageW, GetSystemMetrics, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    IsWindowVisible, KillTimer,
    LoadCursorW, LoadImageW, PostMessageW, PostQuitMessage, RegisterClassExW, SendMessageW, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowPos, SetWindowTextW, ShowWindow, SystemParametersInfoW, TranslateMessage,
    EC_LEFTMARGIN, EC_RIGHTMARGIN, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_LEFT,
    ES_MULTILINE, ES_NOHIDESEL, ES_PASSWORD, ES_READONLY, ES_WANTRETURN, HTCLIENT, ICON_BIG, ICON_SMALL, IDC_ARROW, IDC_HAND,
    IDC_IBEAM, IMAGE_ICON, LR_DEFAULTCOLOR, MINMAXINFO, MSG, SC_KEYMENU, SM_CXICON, SM_CXSMICON,
    SM_CYICON, SM_CYSMICON, SPI_GETWORKAREA, SwitchToThisWindow, SWP_NOACTIVATE, SWP_NOZORDER,
    SWP_SHOWWINDOW, IsIconic, SW_HIDE, SW_MAXIMIZE, SW_RESTORE, SW_SHOW, SW_SHOWDEFAULT, WM_CHAR,
    WM_CLOSE, WM_COMMAND, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED,
    WM_ENDSESSION, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_GETOBJECT, WM_KEYDOWN, WM_KILLFOCUS, WM_QUERYENDSESSION,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCREATE, WM_RBUTTONUP, WM_RBUTTONDOWN,
    WM_NCDESTROY, WM_PAINT, WM_SETFOCUS, WM_SETICON, WM_SETCURSOR, WM_SIZE,
    WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WM_CLEAR, WM_COPY, WM_CUT, WM_PASTE, WM_UNDO, WNDCLASSEXW,
    WM_SETREDRAW, WS_CHILD, WS_CLIPCHILDREN, WS_EX_APPWINDOW, WS_OVERLAPPEDWINDOW, WS_VSCROLL,
};

use self::icons::Icon;
use self::motion::{MotionState, SettingsFx, ToggleKind};
use self::paint::Canvas;
use self::theme::*;
use self::view::*;

// ---------------------------------------------------------------------------
// 常量
// ---------------------------------------------------------------------------

const PAGE_MAIN: u8 = 0;
const PAGE_EDIT: u8 = 1;

/// 基准客户区逻辑尺寸：宽 ≥ 1252 时 `.app` 取满 1180；高 920 让主页面在默认窗口下
/// 完整显示（设计稿 1440×1000 的文档流不滚动体验）。
const BASE_CLIENT_W: i32 = 1252;
const BASE_CLIENT_H: i32 = 920;

const TIMER_CHECK_ID: usize = 1;
const TIMER_FETCH_ID: usize = 2;
const TIMER_COPY_ID: usize = 3;
const TIMER_TOAST_ID: usize = 4;
const TIMER_ANIM_ID: usize = 5;
const TIMER_APPLY_ID: usize = 6;
const TIMER_UPDATE_ID: usize = 7;
const TIMER_PROXY_ID: usize = 8;
const TIMER_TOOLS_ID: usize = 9;

/// 应用按钮内进度条/流光的刷新间隔（约 60fps）。
const APPLY_TICK_MS: u32 = 16;
/// 即使后台写入瞬间完成，也让进度条至少走完一轮再切成功绿，避免只闪一下看不清反馈。
const APPLY_MIN_PROGRESS_MS: u64 = 900;
/// 「应用成功」绿色按钮的停留时间；之后自动回到可再次操作的主按钮。
const APPLY_SUCCESS_HOLD_MS: u64 = 2600;
/// 流光完整扫过一枚按钮的周期（秒）。
const APPLY_SHEEN_PERIOD_S: f32 = 1.45;

/// 开关钮位移 / Toast 入场期间共享时钟的刷新间隔（约 60fps）；只在确有局部动画时运行。
const MOTION_TICK_MS: u32 = 15;
/// 仅在局部动画活动期间向 Windows 请求的 1 ms 时钟精度（结束后立即归还）。
const MOTION_TIMER_PERIOD_MS: u32 = 1;
/// 既有忙碌微旋转的原始节拍，保持其角速度不变。
const SPINNER_TICK_MS: u32 = 33;
/// Windows「显示动画」无障碍偏好（SystemParametersInfoW）。
const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
/// 用户在辅助功能里切换「显示动画」时立即生效。
const WM_SETTINGCHANGE: u32 = 0x001A;

/// 应用失败弹窗的标题。
pub fn apply_failed_title() -> &'static str {
    t("modal.apply_failed.title")
}

/// 弹窗 `(标题, 正文)`。正文保留真实原因，因为其中包含「Claude 已更新但本地历史保存失败」
/// 等不能声称未写入的情况。
fn apply_failure_copy(err: &ApplyError) -> (String, String) {
    (apply_failed_title().to_string(), err.message.clone())
}

const ID_EDIT_NAME: usize = 130;
const ID_EDIT_URL: usize = 131;
const ID_EDIT_KEY: usize = 133;
const ID_EDIT_MODELS: usize = 134;
const ID_EDIT_MODELS_URL: usize = 135;
/// Read-only raw settings viewer text. Kept separate from the five editable form fields.
const ID_READER_EDIT: usize = 136;

/// Settings → network proxy fields. These are real single-line native EDIT children, just
/// like the provider form, so IME, selection, paste and password masking behave natively.
const ID_PROXY_HOST: usize = 140;
const ID_PROXY_PORT: usize = 141;
const ID_PROXY_USER: usize = 142;
const ID_PROXY_PASS: usize = 143;
const PROXY_EDIT_IDS: [usize; 4] = [ID_PROXY_HOST, ID_PROXY_PORT, ID_PROXY_USER, ID_PROXY_PASS];
const EM_LIMITTEXT: u32 = 0x00C5;
const PROXY_HOST_MAX_CHARS: usize = 253;
const PROXY_PORT_MAX_CHARS: usize = 5;
const PROXY_CREDENTIAL_MAX_CHARS: usize = 255;

/// Tools → model-config transfer fields. Export and import each own a path and a masked
/// password native EDIT so switching direction keeps drafts; IDs map to focus/hit targets.
const ID_EXPORT_PATH: usize = 144;
const ID_EXPORT_PASS: usize = 145;
const ID_IMPORT_PATH: usize = 146;
const ID_IMPORT_PASS: usize = 147;
const EXPORT_EDIT_IDS: [usize; 4] = [ID_EXPORT_PATH, ID_EXPORT_PASS, ID_IMPORT_PATH, ID_IMPORT_PASS];
const EXPORT_PATH_MAX_CHARS: usize = 1024;
const EXPORT_PASSWORD_MAX_CHARS: usize = 255;

const EN_SETFOCUS: u32 = 0x0100;
const EN_KILLFOCUS: u32 = 0x0200;
const EN_CHANGE: u32 = 0x0300;

/// `EM_SETCUEBANNER`（comctl32 v6）：空输入时由 EDIT 自身绘制灰色占位符。
/// wParam = TRUE 表示聚焦时也显示，行为与浏览器 placeholder 一致。
const EM_SETCUEBANNER: u32 = 0x1501;
const WM_SETFONT: u32 = 0x0030;
const WS_EX_TRANSPARENT: u32 = 0x00000020;
const SS_NOPREFIX: u32 = 0x0080;

// 占位符：Provider name / Base URL 用原生 cue banner；模型 ID 多行文本域用鼠标穿透的
// STATIC 示例覆盖层。API Key 不再有占位提示：常驻字段标签与必填/遮罩说明已经足够，
// 密码 EDIT 由系统按掩码绘制输入内容。文案随当前语言读取（见 apply_ui_texts / create_children）。

/// 拉取卡片底部说明（纯函数，便于单测）。设计稿里 `{Base URL}` 是模板占位；
/// 表单已填 Base URL 时替换成真实值（去掉末尾斜杠，规则同 `messagesEndpoint`），
/// 为空时保留 `{Base URL}` 字面量，与设计稿空表单一致。
fn fetch_caption(editing: bool, models_url: &str, base_url: &str) -> String {
    if !models_url.trim().is_empty() {
        return t("editor.fetch_caption_custom").to_string();
    }
    let base = base_url.trim().trim_end_matches('/');
    let token = if base.is_empty() { "{Base URL}" } else { base };
    if editing {
        tf("editor.fetch_caption.editing", &[("token", token)])
    } else {
        tf("editor.fetch_caption.new", &[("token", token)])
    }
}

const TOAST_MS: u64 = 4200;
const COPY_MS: u32 = 1500;
/// The raw test dialog renders at most this many UTF-8 bytes; the transport cap is still 1 MiB.
const MAX_RAW_DISPLAY_BYTES: usize = 64 * 1024;

/// 原生输入框底板上的内边距（逻辑像素）：与 `view_editor.rs` 画的输入框对齐。
/// 输入框底色 = `view_editor::INPUT_BG`，EDIT 的 WM_CTLCOLOREDIT 返回同一个颜色。
const EDIT_PAD_X: f32 = 15.0;
/// 单行原生 EDIT 的上边距基准值；实际高度由 `native_edit_rect` 在当前输入框高度内居中。
const EDIT_PAD_SINGLE_Y: f32 = 1.0;
const EDIT_PAD_MULTI_Y: f32 = 12.0;
/// 原生单行 EDIT 的紧凑高度（逻辑 px）。Win32 单行 EDIT 把文字画在客户区顶部；
/// 若把窗口拉满输入框高度，文字会贴着上沿。保留接近字体的自然行高并垂直居中放进
/// `theme::control::INPUT`（38px）的自绘输入框里，原生提示、用户输入与密码掩码才都会上下居中。
/// 多行模型框保持顶部对齐 + 12px 内边距，并继续由几何保证 176/140px 的编辑高度。
const EDIT_SINGLE_H: f32 = 22.5;

fn edit_inset(index: usize) -> (f32, f32) {
    (EDIT_PAD_X, if index == 4 { EDIT_PAD_MULTI_Y } else { EDIT_PAD_SINGLE_Y })
}

/// 逻辑坐标下原生 EDIT 子窗口的实际矩形（`r` 是自绘输入框外框，`theme::control::INPUT` 高）。
fn native_edit_rect(index: usize, r: Rect) -> Rect {
    if index == 4 {
        let (px, py) = edit_inset(index);
        return Rect::new(
            r.x + px,
            r.y + py,
            (r.w - px * 2.0).max(1.0),
            (r.h - py * 2.0).max(1.0),
        );
    }
    let h = EDIT_SINGLE_H.min(r.h);
    Rect::new(
        r.x + EDIT_PAD_X,
        r.y + (r.h - h) * 0.5,
        (r.w - EDIT_PAD_X * 2.0).max(1.0),
        h,
    )
}

// ---------------------------------------------------------------------------
// 状态
// ---------------------------------------------------------------------------

struct CheckInFlight {
    provider_id: u64,
    provider_name: String,
    model: String,
    cancel: Arc<AtomicBool>,
    slot: Arc<Mutex<Option<KeyCheckResult>>>,
    join: Option<JoinHandle<()>>,
}

struct CheckShown {
    provider_id: u64,
    provider_name: String,
    model: String,
    status: KeyCheckStatus,
    summary: String,
}

struct FetchInFlight {
    cancel: Arc<AtomicBool>,
    slot: Arc<Mutex<Option<ModelListResult>>>,
    join: Option<JoinHandle<()>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UpdateJobKind {
    /// Manual = explicit Settings click; silent = proactive launch check which never spins and
    /// never surfaces transport failures. Downloads are always user-confirmed (second click).
    Check { manual: bool },
    Download,
}

enum UpgradeEvent {
    Checked(claude_switch::upgrade::CheckResult),
    Staged(Result<claude_switch::upgrade::StagedInstaller, claude_switch::upgrade::UpgradeError>),
}

struct UpdateInFlight {
    kind: UpdateJobKind,
    cancel: Arc<AtomicBool>,
    slot: Arc<Mutex<Option<UpgradeEvent>>>,
    /// Bytes received for the current download; read lock-free by the UI timer.
    progress: Arc<AtomicU64>,
    join: Option<JoinHandle<()>>,
}

struct ProxyTestInFlight {
    cancel: Arc<AtomicBool>,
    slot: Arc<Mutex<Option<ProxyTestResult>>>,
    /// Dropped on cancel/close to detach immediately; the blocking ureq call observes its own
    /// connect/read timeout, and any late result is discarded with the slot.
    _join: Option<JoinHandle<()>>,
}

struct ToolsSlotJob<T> {
    slot: Arc<Mutex<Option<T>>>,
    join: Option<JoinHandle<()>>,
}

struct ToolsReleaseJob {
    cancel: Arc<AtomicBool>,
    slot: Arc<Mutex<Option<claude_tools::ReleaseCheckResult>>>,
    join: Option<JoinHandle<()>>,
}

/// In-memory browse state for the last successful fetch. `selected` is written through to
/// the native models EDIT on every toggle, so Save still reads the same canonical text.
#[derive(Default)]
struct CatalogState {
    fetched: Vec<String>,
    /// Context windows reported by the vendor alongside the fetched model IDs.
    context_windows: BTreeMap<String, u64>,
    /// Verified maximum-output values reported by the vendor alongside the same model IDs.
    output_tokens: BTreeMap<String, u64>,
    selected: HashSet<String>,
    extras: Vec<String>,
    query: String,
    collapsed: HashSet<String>,
    scroll: f32,
    text_mode: bool,
}

/// 后台应用线程的完整返回值：把操作后的 `AppService` 一起交还 UI 线程，
/// 避免重新加载导致刚写入的历史记录或 pending 状态丢失。
struct ApplyWorkerDone {
    result: Result<ApplyOutcome, ApplyError>,
    service: Option<AppService>,
}

/// Where an apply was started. Window applies keep their main-UI progress/success/failure
/// feedback; tray applies additionally report the outcome through a native tray notification
/// and never pop a hidden main-window error dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ApplyOrigin {
    Window,
    Tray,
}

/// 一次正在后台执行、或在等待进度动画收尾的应用操作。
struct ApplyInFlight {
    #[allow(dead_code)]
    provider_id: u64,
    #[allow(dead_code)]
    model: String,
    origin: ApplyOrigin,
    started: Instant,
    last_tick: Instant,
    /// 已展示的平滑进度 0..=1。
    shown: f32,
    /// 后台线程写入的阶段码（ApplyStage::code）；无锁读取避免动画卡在锁上。
    stage: Arc<AtomicU8>,
    slot: Arc<Mutex<Option<ApplyWorkerDone>>>,
    join: Option<JoinHandle<()>>,
    /// 已取回的最终结果；Ok 会等进度走完再切成功态，Err 立即弹窗。
    finished: Option<Result<ApplyOutcome, ApplyError>>,
}

struct Toast {
    vm: ToastVm,
    until: Instant,
    /// Start of the local entrance tween. `None` means "paint settled immediately" (reduced
    /// motion, headless tests, or an overlay already covers the toast). Cleared by the first
    /// paint that reaches progress 1; the final local frame is opaque and then stays cached.
    entrance: Option<Instant>,
    /// Set only by a real `toast_now`: the first painted frame arms the clock *after* the
    /// one-time underlay render finishes, so that synchronous page repaint does not consume
    /// the 240 ms entrance before its first visible frame. Unit fixtures leave it false to
    /// drive the compositor with an explicit synthetic clock.
    arm_clock_on_first_paint: bool,
}

/// Windows accessibility preference: with "Show animations" off, knob travel and toast
/// entrance collapse to their final state. Business waits (apply minimum progress etc.) are
/// not affected.
fn system_reduced_motion() -> bool {
    let mut enabled: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            &mut enabled as *mut i32 as *mut c_void,
            0,
        )
    };
    ok != 0 && enabled == 0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ModalAction {
    DeleteProvider(u64),
    /// 表单已有内容时，确认用指定模板替换。下标对应 `templates::all()`。
    TemplateConfirm(usize),
    /// Settings injector: user explicitly confirmed replacing existing values and/or writing
    /// bypassPermissions. Flags are passed to the backend transaction unchanged.
    InjectorConfirm { allow_takeover: bool, allow_bypass: bool },
    Error,
}

struct ModalState {
    vm: ModalVm,
    action: ModalAction,
    focus: usize,
    hover: Option<usize>,
    pressed: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabItem {
    Native(HWND),
    SelfDrawn(Focus),
}

const fn colorref(argb: u32) -> u32 {
    ((argb & 0xFF) << 16) | (argb & 0xFF00) | ((argb >> 16) & 0xFF)
}

/// Painted reader viewport background; the native read-only EDIT uses the identical brush.
fn reader_view_bg() -> u32 {
    mix(SURFACE_WARM, SURFACE, 58)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StartupRegistrationAction {
    AlreadySettled,
    KeepRegistryState,
    RetryLater,
}

/// Pure startup reconciliation decision. Autostart is opt-in: a fresh setup without a Run
/// entry is left off, so only the installer's autostart task or an explicit Settings toggle
/// writes one. An existing registration, a deliberate Windows disable record, or an entry
/// written by the installer is kept as-is and only its path is calibrated by the caller.
fn startup_registration_action(applied: bool, status: Option<&autostart::StartupStatus>) -> StartupRegistrationAction {
    if applied {
        return StartupRegistrationAction::AlreadySettled;
    }
    match status {
        None => StartupRegistrationAction::RetryLater,
        Some(_) => StartupRegistrationAction::KeepRegistryState,
    }
}

/// Whether this GUI launch should begin hidden in the notification area.
///
/// All three conditions are required: this process was started by Windows from our Run entry
/// (the `--autostart` marker), the user left the tray switch checked, and the registry confirms
/// autostart is enabled. A manual double-click has no marker and therefore always opens the
/// window normally, even when the stored preference is on. The tray itself exists in every
/// case; this decision only controls whether the first frame is shown.
fn should_start_in_tray(launched_by_autostart: bool, minimize_to_tray: bool, autostart_on: bool) -> bool {
    launched_by_autostart && minimize_to_tray && autostart_on
}

/// What a tray "open" request should do to the main window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrayReveal {
    /// Minimised (possibly also hidden): restore its previous normal/maximised placement.
    RestoreMinimized,
    /// Hidden with no saved minimise state: show it again at its current placement.
    ShowHidden,
    /// Already visible: only bring it to the foreground.
    Foreground,
}

fn tray_reveal(visible: bool, iconic: bool) -> TrayReveal {
    if iconic {
        TrayReveal::RestoreMinimized
    } else if !visible {
        TrayReveal::ShowHidden
    } else {
        TrayReveal::Foreground
    }
}

/// What a close request means while the app owns a notification-area icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CloseDisposition {
    /// The X button / Alt+F4 hides the window; the process and tray icon stay alive.
    HideToTray,
    /// Tray Exit, session shutdown, or a missing tray icon really closes the process.
    CloseWindow,
}

fn close_disposition(tray_installed: bool, exit_requested: bool) -> CloseDisposition {
    if tray_installed && !exit_requested {
        CloseDisposition::HideToTray
    } else {
        CloseDisposition::CloseWindow
    }
}

/// Make the already shown/restored main window the foreground window.
///
/// A plain `SetForegroundWindow` is not reliable here: by the time Explorer delivers the tray
/// click, the taskbar (`Shell_TrayWnd`) or another app can own the foreground lock, and the
/// request is then refused even though the user just clicked our icon. Attaching to the
/// foreground thread's input queue for the duration of the activation lets `BringWindowToTop`
/// raise and activate the window; the attachment is always undone. `SwitchToThisWindow` is a
/// last-resort fallback for shells that hand focus elsewhere between those calls.
fn activate_main_window(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    unsafe {
        if GetForegroundWindow() == hwnd {
            return;
        }
        if SetForegroundWindow(hwnd) != 0 && GetForegroundWindow() == hwnd {
            return;
        }
        let foreground = GetForegroundWindow();
        let foreground_thread = if foreground.is_null() {
            0
        } else {
            GetWindowThreadProcessId(foreground, null_mut())
        };
        let own_thread = GetCurrentThreadId();
        let attached = foreground_thread != 0
            && foreground_thread != own_thread
            && AttachThreadInput(foreground_thread, own_thread, 1) != 0;
        BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached {
            let _ = AttachThreadInput(foreground_thread, own_thread, 0);
        }
        if GetForegroundWindow() != hwnd {
            SwitchToThisWindow(hwnd, 1);
        }
    }
}

static STATE: AtomicPtr<UiState> = AtomicPtr::new(null_mut());


/// 以 `UiState` 为上下文的纯状态机 + 窗口过程辅助。
struct UiState {
    hwnd: HWND,
    hinst: HINSTANCE,
    scale: f32,
    client_w: f32,
    client_h: f32,

    service: AppService,
    page: u8,
    editing_id: Option<u64>,
    key_is_masked: bool,
    suppress_key_mask_focus: bool,
    key_password_char: usize,

    selected_provider: Option<u64>,
    selected_model: Option<String>,

    check: Option<CheckInFlight>,
    last_check: Option<CheckShown>,
    fetch: Option<FetchInFlight>,
    catalog: Option<CatalogState>,

    insp: SettingsInspection,

    edit_title: String,
    auth_index: usize,
    key_hint: String,
    copied: bool,
    hero_copied: Option<HeroCopyKind>,
    fetch_status: String,
    fetch_tone: Tone,
    /// 是否尚未发起过拉取。空闲时界面不显示状态文案；此标记只保留内部状态并用于重置展示。
    fetch_status_idle: bool,
    edit_error: Option<String>,

    h_name: HWND,
    h_url: HWND,
    h_models_url: HWND,
    h_key: HWND,
    h_models: HWND,
    h_proxy_host: HWND,
    h_proxy_port: HWND,
    h_proxy_user: HWND,
    h_proxy_pass: HWND,
    h_export_path: HWND,
    h_export_pass: HWND,
    h_import_path: HWND,
    h_import_pass: HWND,
    hfont_edit: HFONT,
    hfont_mono_ph: HFONT,
    h_models_ph: HWND,
    /// Native multiline read-only EDIT used only while the settings.json reader is open.
    h_reader: HWND,
    reader_brush: HBRUSH,
    reader_shown: bool,
    reader_rect: (i32, i32, i32, i32),
    ph_shown: [bool; 2],
    ph_rect: [(i32, i32, i32, i32); 2],
    ph_clipped: [bool; 2],
    input_brush: HBRUSH,

    toast: Option<Toast>,
    toast_hover_close: bool,
    /// 后台应用/进度动画进行中。
    apply_in_flight: Option<ApplyInFlight>,
    /// 绿色「应用成功」按钮的停留截止时间；超时后恢复普通主按钮。
    apply_success_until: Option<Instant>,
    modal: Option<ModalState>,

    hover: Option<Hit>,
    pressed: Option<Hit>,
    focus: Option<Focus>,
    last_click: Option<(Hit, Instant)>,
    /// 标题条语言下拉菜单是否展开；展开时记录键盘高亮项。
    lang_menu_open: bool,
    lang_menu_focus: usize,
    /// 标题条开机自启开关的当前状态。只缓存注册表读回的结果：启动校准/每次切换后刷新，
    /// 不在 prefs.json 另存，系统设置里改过也会被读回。
    autostart_on: bool,
    /// Non-secret GUI preferences (prefs.json).
    mask_keys: bool,
    autostart_default_applied: bool,
    /// Subordinate to `autostart_on`: when both are on, a Windows sign-in launch starts hidden
    /// in the tray. Stored independently so the greyed-out switch keeps the user's choice.
    minimize_to_tray: bool,
    /// Notification-area icon. Installed once at startup for the whole process lifetime;
    /// restoring or closing the window never removes it.
    tray: Option<tray::TrayIcon>,
    /// Set only by the tray's Exit command, an installer's graceful-exit request, or a Windows
    /// session ending. Until then WM_CLOSE hides to the tray instead of destroying the window.
    exit_requested: bool,
    /// True only in `--test-mode`: disables real registry reads/writes and external
    /// tool-release network checks as defense in depth.
    test_mode: bool,
    /// True between an installer/self-upgrade exit request and the moment in-flight safe
    /// writers finish. While set, normal close requests may hide but the real close waits.
    exit_pending: bool,
    /// The in-flight manual update check was started from the tray and needs a native
    /// notification when it reports; window-initiated checks keep their Settings feedback.
    update_from_tray: bool,
    settings_open: bool,
    settings_focus: usize,
    /// Focus-visible modality for Settings' self-drawn controls. Keyboard traversal and native
    /// text fields draw focus rings; clicking a self-drawn control with the mouse does not,
    /// so a pointer-focused toggle keeps the same 40×22 silhouette as its untouched siblings.
    settings_focus_visible: bool,
    /// Outbound proxy preferences (protected `proxy.dat`, never prefs.json).
    proxy: ProxyConfig,
    /// Native port field text; kept separate so a temporarily invalid draft is not coerced.
    proxy_port_text: String,
    proxy_test_in_flight: Option<ProxyTestInFlight>,
    proxy_test_text: String,
    proxy_test_tone: Tone,
    /// Background static-manifest check or verified download, if any.
    update_in_flight: Option<UpdateInFlight>,
    update_result: Option<claude_switch::upgrade::CheckResult>,
    /// Transient inline upgrade message (e.g. after pressing Skip this version).
    update_notice: Option<(String, Tone)>,
    /// Download/verification/staging failure shown instead of the previous check result.
    update_download_error: Option<String>,
    /// True when `update_result` is a failed background launch check that stays silent.
    update_hide_failure: bool,
    update_percent_shown: u8,
    /// Opt out of proactive launch checks; manual checks stay available.
    auto_update_check: bool,
    /// Exact manifest version skipped for automatic offers. Manual checks still show it.
    skipped_update_version: Option<String>,
    /// Raw connection-test dialog; remains open after completion until dismissed.
    test_result: Option<TestResultVm>,
    test_raw_scroll: f32,
    /// Right-click menu anchor in client logical pixels.
    ctx_menu: Option<(f32, f32)>,

    /// 新增页 Hero 的模板下拉是否展开。展开时隐藏原生输入框子窗口，由父窗口自绘并接管键鼠。
    tpl_menu_open: bool,
    /// 下拉中键盘高亮的模板下标（对应 `templates::all()`，与分组标题行无关）。
    tpl_menu_focus: usize,
    /// 下拉首个可见条目的下标（含分组标题行），用于滚轮/键盘滚动。
    tpl_menu_scroll: usize,
    /// 当前表单最近一次套用的模板下标；只属于本次新增草稿的内存状态，不持久化。
    tpl_applied: Option<usize>,
    /// 最近一次拉取失败/空/全被过滤后，是否显示「填入推荐模型」兜底按钮。
    tpl_fallback_available: bool,

    main_scroll: f32,
    edit_scroll: f32,
    prov_scroll: f32,
    model_scroll: f32,

    spin_angle: f32,
    anim_timer_on: bool,
    /// Currently scheduled shared-clock interval in milliseconds (0 while stopped).
    anim_tick_ms: u32,
    /// Whether this state currently holds a `timeBeginPeriod(1)` request for local motion.
    motion_timer_boosted: bool,
    /// Local-only direct tweens (toggle knobs) and Windows' reduced-motion preference.
    motion: MotionState,

    main_geo: Option<MainGeometry>,
    edit_geo: Option<EditorGeometry>,

    // ---- Retained composition for pointer-move repainting ----
    /// Persistent front buffer. Normal frames are fully repainted; a Settings hover only
    /// restores damaged control rectangles from `settings_baseline` and repaints those clips.
    frame_surface: Option<Canvas>,
    /// Set by every state change that may affect arbitrary pixels (including timers with
    /// visible animation outside Settings). A full rebuild of the neutral baseline follows.
    repaint_full: bool,
    /// Logical rectangles changed by the latest hover-only transition in Settings.
    pending_damage: Vec<Rect>,
    /// Dimmed underlying page while Settings is open. Rebuilt only when the page state changes.
    settings_backdrop: Option<Canvas>,
    page_backdrop_dirty: bool,
    /// Settings dialog + language list with neutral pointer hover (pressed/focus preserved).
    settings_baseline: Option<Canvas>,
    settings_retained: bool,
    /// A Settings switch changed real state while only its local pill was repainted. When
    /// the knob arrives, rebuild once so the decorative dimmed page behind the dialog shows
    /// the new preference (for example re-masked API keys) instead of the pre-click text.
    settings_settle_on_motion_end: bool,
    /// Toast entrance scratch layers, only allocated during the 240 ms local fade. `underlay`
    /// is the fully painted page without the toast; `layer` receives only the target toast
    /// rectangle on top of that underlay before local interpolation into the frame.
    toast_underlay: Option<Canvas>,
    toast_layer: Option<Canvas>,

    // ---- Tools panel: Claude Code install and local status ----
    tools_open: bool,
    tools_status: Option<claude_tools::ClaudeStatus>,
    tools_scan_failed: bool,
    tools_release_result: Option<claude_tools::ReleaseCheckResult>,
    tools_install_error: Option<claude_tools::InstallError>,
    tools_just_installed: bool,
    tools_path_added: bool,
    tools_scan: Option<ToolsSlotJob<Result<claude_tools::ClaudeStatus, ()>>>,
    tools_release: Option<ToolsReleaseJob>,
    tools_install: Option<ToolsSlotJob<Result<claude_tools::InstallOutcome, claude_tools::InstallError>>>,
    /// Selected entry in the registered Tools catalog (today there is only Claude Code).
    tools_selected: usize,
    tools_focus: usize,
    /// Keyboard focus-visible modality for Tools. Pointer presses suppress the ring so a
    /// clicked card never leaves an outline on the previously focused, unselected tool.
    tools_focus_visible: bool,
    tools_copied: bool,
    tools_backdrop: Option<Canvas>,
    tools_baseline: Option<Canvas>,
    tools_retained: bool,
    /// Fresh live settings.json injector values + vault ownership metadata. Never logged.
    tools_injector: Option<Result<InjectorInspection, String>>,
    /// Per-field staged choices in `InjectorField::ALL` order; None = do not inject/restore.
    tools_inject_staged: [Option<String>; InjectorField::ALL.len()],
    tools_inject_open: Option<usize>,
    tools_inject_error: Option<String>,
    tools_inject_notice: Option<String>,
    /// Raw read-only settings reader. Held only while its dedicated window is open.
    tools_reader: Option<SettingsReaderVm>,
    /// Active direction of the third tool's shared form (Export by default).
    tools_export_mode: TransferMode,
    /// Model-config export draft. The password stays in memory only and is zeroized on close.
    tools_export_path: String,
    /// The untouched auto-generated default path while it is still the draft. After a real
    /// export to that suggestion the next timestamped default is offered; custom paths stay put.
    tools_export_auto_path: Option<String>,
    tools_export_password: String,
    tools_export_armed: Option<PathBuf>,
    /// Last explicit result/confirmation line; cleared as soon as an input changes.
    tools_export_notice: Option<(String, Tone)>,
    tools_export_job: Option<ToolsSlotJob<Result<claude_export::ExportOutcome, claude_export::ExportError>>>,
    /// Model-config import draft. Its password is separate from export's and zeroized alike.
    tools_import_path: String,
    tools_import_password: String,
    tools_import_notice: Option<(String, Tone)>,
    tools_import_job: Option<ToolsSlotJob<Result<claude_export::ImportDocument, claude_export::ImportError>>>,

    // 原生 EDIT 上次落位缓存
    child_shown: [bool; 5],
    child_rect: [(i32, i32, i32, i32); 5],
    child_clipped: [bool; 5],
    child_enabled: [bool; 5],
    // Settings proxy native EDIT placement/enabled cache, same order as PROXY_EDIT_IDS.
    proxy_child_shown: [bool; 4],
    proxy_child_rect: [(i32, i32, i32, i32); 4],
    proxy_child_enabled: [bool; 4],
    // Tools transfer native EDIT placement/enabled cache, same order as EXPORT_EDIT_IDS
    // (export path, export password, import path, import password).
    export_child_shown: [bool; 4],
    export_child_rect: [(i32, i32, i32, i32); 4],
    export_child_enabled: [bool; 4],
}

fn proxy_edits_of(state: &UiState) -> [HWND; 4] {
    [state.h_proxy_host, state.h_proxy_port, state.h_proxy_user, state.h_proxy_pass]
}

/// Native EDIT id in Settings → the shared keyboard focus index.
fn proxy_focus_for_command(id: usize) -> Option<usize> {
    match id {
        ID_PROXY_HOST => Some(SETTINGS_FOCUS_PROXY_HOST),
        ID_PROXY_PORT => Some(SETTINGS_FOCUS_PROXY_PORT),
        ID_PROXY_USER => Some(SETTINGS_FOCUS_PROXY_USERNAME),
        ID_PROXY_PASS => Some(SETTINGS_FOCUS_PROXY_PASSWORD),
        _ => None,
    }
}

/// Self-drawn Settings hit → the keyboard focus ring it owns.
fn settings_focus_for_hit(hit: Hit) -> Option<usize> {
    match hit {
        Hit::SettingsLanguage => Some(SETTINGS_FOCUS_LANGUAGE),
        Hit::SettingsAutostart => Some(SETTINGS_FOCUS_AUTOSTART),
        Hit::SettingsTray => Some(SETTINGS_FOCUS_TRAY),
        Hit::SettingsMask => Some(SETTINGS_FOCUS_MASK),
        Hit::SettingsProxyToggle => Some(SETTINGS_FOCUS_PROXY_ENABLE),
        Hit::SettingsProxySocks5 | Hit::SettingsProxyHttp => Some(SETTINGS_FOCUS_PROXY_SCHEME),
        Hit::SettingsProxyTest => Some(SETTINGS_FOCUS_PROXY_TEST),
        Hit::SettingsUpdate => Some(SETTINGS_FOCUS_UPDATE),
        Hit::SettingsAutoUpdate => Some(SETTINGS_FOCUS_AUTO_UPDATE),
        Hit::SettingsSkip => Some(SETTINGS_FOCUS_SKIP_UPDATE),
        Hit::SettingsDone => Some(SETTINGS_FOCUS_DONE),
        _ => None,
    }
}

fn edits_of(state: &UiState) -> [HWND; 5] {
    [state.h_name, state.h_url, state.h_models_url, state.h_key, state.h_models]
}

/// 页面级键盘滚动目标（纯函数，便于测试）：PageUp / PageDown 滚动约 85% 视口高度
/// （小窗口下至少 48px），Home / End 直达页首 / 页尾。无需滚动或非分页键返回 `None`。
fn page_scroll_target(vk: u16, current: f32, max_scroll: f32, viewport_h: f32) -> Option<f32> {
    if max_scroll <= 0.01 {
        return None;
    }
    let page = (viewport_h * 0.85).max(48.0);
    let target = match vk {
        VK_PRIOR => (current - page).max(0.0),
        VK_NEXT => (current + page).min(max_scroll),
        VK_HOME => 0.0,
        VK_END => max_scroll,
        _ => return None,
    };
    Some(target.clamp(0.0, max_scroll))
}

/// 无菜单窗口不进入系统「菜单模式」：单独按下再松开 Alt（或按 F10）时，
/// DefWindowProc 会进入模态菜单循环，该循环直接分派消息、绕过消息泵里的快捷键处理，
/// 导致 PageUp / PageDown / Home / End 等按键被吞掉，直到用户真实点击一次窗口。
/// 这类系统菜单激活键对无菜单窗口没有意义，因此在分派前丢弃。
fn is_menu_activation_key(msg: u32, vk: u16) -> bool {
    (msg == WM_SYSKEYDOWN || msg == WM_SYSKEYUP) && (vk == VK_MENU || vk == VK_F10)
}

/// 兜底：即使有外部路径送来 `WM_SYSCOMMAND` + `SC_KEYMENU`（Alt/F10 激活菜单栏），
/// 也直接吞掉，不交给 DefWindowProc 打开系统菜单。
fn is_menu_activation_command(msg: u32, wparam: usize) -> bool {
    msg == WM_SYSCOMMAND && (wparam & 0xFFF0) == SC_KEYMENU as usize
}

/// Toast 定时器到点后的补时计算（纯函数，便于测试）：
/// * 已到期（`now >= until`）→ `None`，调用方隐藏提示；
/// * 尚未到期（`WM_TIMER` 比 `until` 早到几毫秒）→ `Some(ms)`，按剩余时间向上取整
///   补一次定时（至少 1ms），而不是干等下一个完整周期（那样提示会停留近两倍时长）。
fn toast_rearm_ms(now: Instant, until: Instant) -> Option<u32> {
    if now >= until {
        return None;
    }
    let left = until.saturating_duration_since(now);
    let ms = left.as_millis();
    let ceil_ms = if left.subsec_nanos() % 1_000_000 > 0 { ms + 1 } else { ms };
    Some((ceil_ms.max(1)).min(u32::MAX as u128) as u32)
}

/// 应用进度条的后台阶段 → 期望进度映射。Done 单独处理为 1.0。
fn apply_stage_target(code: u8) -> f32 {
    match code {
        x if x == ApplyStage::Preparing.code() => 0.30,
        x if x == ApplyStage::Writing.code() => 0.62,
        x if x == ApplyStage::Finalizing.code() => 0.90,
        _ => 1.0,
    }
}

/// 推进一帧按钮进度（纯函数，便于验证单调性/有界性）。
///
/// * 后台阶段给出最低目标；另有很慢的时间基线（最高 88%），让较慢的写盘仍有可见前进，
///   但后台未返回前绝不会冲到 100% 或提前显示成功。
/// * 用指数趋近让每一段都平滑起落，不会逐格跳变；`Done` 到达后目标锁定 1.0。
/// * 无论后台多快，UI 只在 `APPLY_MIN_PROGRESS_MS` 之后才切到成功态，避免进度条一闪而过。
fn advance_apply_progress(shown: f32, stage_code: u8, elapsed: Duration, dt: Duration) -> f32 {
    let mut shown = if shown.is_finite() { shown.clamp(0.0, 1.0) } else { 0.0 };
    let elapsed_s = elapsed.as_secs_f32().max(0.0);
    let dt_s = dt.as_secs_f32().clamp(0.0, 0.25);
    let done = stage_code == ApplyStage::Done.code();
    let desired = if done {
        1.0
    } else {
        let clock = 0.88 * (1.0 - (-elapsed_s / 1.4).exp());
        apply_stage_target(stage_code).max(clock).clamp(0.0, 0.88)
    };
    // 很短的收尾用更快的时间常数，避免后台早已成功后进度条还拖着长尾。
    let tau = if done && elapsed_s >= APPLY_MIN_PROGRESS_MS as f32 / 1000.0 { 0.07 } else { 0.14 };
    let alpha = 1.0 - (-dt_s / tau).exp();
    let next = shown + (desired - shown) * alpha;
    if next >= 0.992 {
        shown = 1.0;
    } else if next > shown {
        shown = next;
    }
    shown
}

/// 密码框 / 模型文本域占位符覆盖层的显隐判据（纯函数，便于单测）：
/// 编辑页可见、可编辑、且输入框文本为空。与设计稿（HTML `::placeholder` 无
/// `:focus` 隐藏规则）及单行输入的原生 cue（`EM_SETCUEBANNER` wParam=1，聚焦时
/// 仍显示）一致——聚焦但尚未输入时占位符保持可见，开始输入才消失。
fn placeholder_visible(show: bool, editable: bool, empty: bool) -> bool {
    show && editable && empty
}

/// 原生 EDIT 的 WM_COMMAND 通知 id → 设计稿输入框聚焦态（EditorVm.focus 的取值）。
/// 原生 EDIT 获得焦点（EN_SETFOCUS）时必须把焦点映射回这些枚举值，view_editor 才能
/// 为聚焦的输入框画出橙色描边与半透明光晕；离开（EN_KILLFOCUS）时据此精确清除。
fn edit_focus_for_command(id: usize) -> Option<Focus> {
    match id {
        ID_EDIT_NAME => Some(Focus::EditName),
        ID_EDIT_URL => Some(Focus::EditUrl),
        ID_EDIT_MODELS_URL => Some(Focus::EditModelsUrl),
        ID_EDIT_KEY => Some(Focus::EditKey),
        ID_EDIT_MODELS => Some(Focus::EditModels),
        _ => None,
    }
}

/// Convert raw settings text for the native multiline EDIT. Windows EDIT expects CRLF line
/// ends; lone LF/CR are normalised for display only. A literal NUL would terminate Win32 text,
/// so it is shown as the visible control picture ␀ instead of silently hiding the remainder.
/// `Copy all` always copies the untouched original `Arc<String>`, not this display encoding.
fn reader_display_utf16(raw: &str) -> Vec<u16> {
    let mut out: Vec<u16> = Vec::with_capacity(raw.len() + 16);
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push(b'\r' as u16);
                out.push(b'\n' as u16);
            }
            '\n' => {
                out.push(b'\r' as u16);
                out.push(b'\n' as u16);
            }
            '\0' => out.push(0x2400),
            _ => {
                let mut units = [0u16; 2];
                out.extend_from_slice(ch.encode_utf16(&mut units));
            }
        }
    }
    out
}

/// Device-pixel rectangle of the native raw-text editor inside the painted viewport.
/// Eight logical pixels keep the rounded outer border/background painted by Canvas visible.
fn reader_child_device_rect(g: &SettingsReaderGeometry, scale: f32) -> (i32, i32, i32, i32) {
    let r = g.view.inset(8.0, 8.0);
    let x = (r.x * scale).floor() as i32;
    let y = (r.y * scale).floor() as i32;
    let right = (r.right() * scale).ceil() as i32;
    let bottom = (r.bottom() * scale).ceil() as i32;
    (x, y, (right - x).max(1), (bottom - y).max(1))
}

/// User-facing copy for a failed injector transaction. The backend deliberately keeps stable
/// Chinese diagnostics (also used by CLI/tests); the GUI localizes the pending block, an error
/// a user normally encounters, instead of leaking that Chinese sentence into the English
/// workspace. Unknown I/O and settings errors remain verbatim for diagnosis rather than being
/// replaced by a misleading generic success/failure claim.
fn injector_error_text(raw: &str) -> String {
    if raw.starts_with("存在未完成的切换记录") {
        return t("inject.warn.pending").to_string();
    }
    raw.to_string()
}

/// Outcome message after a successful injector transaction. Only a real byte edit counts as
/// an applied/restored change; adoption and release are metadata-only and say so explicitly.
fn injector_success_notice(changed_count: usize, restoring_all: bool, had_owned: bool, adopting: bool) -> String {
    if restoring_all && had_owned {
        if changed_count == 0 {
            t("inject.notice.released").to_string()
        } else {
            t("inject.notice.restored").to_string()
        }
    } else if changed_count > 0 {
        tf("inject.notice.applied", &[("count", &changed_count.to_string())])
    } else if adopting {
        t("inject.notice.adopted").to_string()
    } else {
        t("inject.notice.recorded").to_string()
    }
}

impl UiState {
    fn new(service: AppService, scale: f32) -> Self {
        Self::new_with_mode(service, scale, false)
    }

    #[cfg(all(windows, feature = "test-hooks"))]
    fn new_test_mode(service: AppService, scale: f32) -> Self {
        Self::new_with_mode(service, scale, true)
    }

    fn new_with_mode(service: AppService, scale: f32, test_mode: bool) -> Self {
        let insp = service.inspect_claude();
        Self {
            hwnd: null_mut(),
            hinst: null_mut(),
            scale,
            client_w: 0.0,
            client_h: 0.0,
            service,
            page: PAGE_MAIN,
            editing_id: None,
            key_is_masked: false,
            suppress_key_mask_focus: false,
            key_password_char: 0x25CF,
            selected_provider: None,
            selected_model: None,
            check: None,
            last_check: None,
            fetch: None,
            catalog: None,
            insp,
            edit_title: String::new(),
            auth_index: 0,
            key_hint: String::new(),
            copied: false,
            hero_copied: None,
            fetch_status: String::new(),
            fetch_tone: Tone::Neutral,
            fetch_status_idle: false,
            edit_error: None,
            h_name: null_mut(),
            h_url: null_mut(),
            h_models_url: null_mut(),
            h_key: null_mut(),
            h_models: null_mut(),
            h_proxy_host: null_mut(),
            h_proxy_port: null_mut(),
            h_proxy_user: null_mut(),
            h_proxy_pass: null_mut(),
            h_export_path: null_mut(),
            h_export_pass: null_mut(),
            h_import_path: null_mut(),
            h_import_pass: null_mut(),
            hfont_edit: null_mut(),
            hfont_mono_ph: null_mut(),
            h_models_ph: null_mut(),
            h_reader: null_mut(),
            reader_brush: null_mut(),
            reader_shown: false,
            reader_rect: (0, 0, 0, 0),
            ph_shown: [false; 2],
            ph_rect: [(0, 0, 0, 0); 2],
            ph_clipped: [false; 2],
            input_brush: null_mut(),
            toast: None,
            toast_hover_close: false,
            apply_in_flight: None,
            apply_success_until: None,
            modal: None,
            hover: None,
            pressed: None,
            focus: None,
            last_click: None,
            lang_menu_open: false,
            lang_menu_focus: 0,
            autostart_on: false,
            mask_keys: true,
            autostart_default_applied: false,
            minimize_to_tray: true,
            tray: None,
            exit_requested: false,
            test_mode,
            exit_pending: false,
            update_from_tray: false,
            settings_open: false,
            settings_focus: SETTINGS_FOCUS_LANGUAGE,
            settings_focus_visible: true,
            proxy: ProxyConfig::default(),
            proxy_port_text: String::new(),
            proxy_test_in_flight: None,
            proxy_test_text: String::new(),
            proxy_test_tone: Tone::Neutral,
            update_in_flight: None,
            update_result: None,
            update_notice: None,
            update_download_error: None,
            update_hide_failure: false,
            update_percent_shown: 0,
            auto_update_check: true,
            skipped_update_version: None,
            test_result: None,
            test_raw_scroll: 0.0,
            ctx_menu: None,
            tpl_menu_open: false,
            tpl_menu_focus: 0,
            tpl_menu_scroll: 0,
            tpl_applied: None,
            tpl_fallback_available: false,
            main_scroll: 0.0,
            edit_scroll: 0.0,
            prov_scroll: 0.0,
            model_scroll: 0.0,
            spin_angle: 0.0,
            anim_timer_on: false,
            anim_tick_ms: 0,
            motion_timer_boosted: false,
            motion: MotionState::new(system_reduced_motion()),
            main_geo: None,
            edit_geo: None,
            frame_surface: None,
            repaint_full: true,
            pending_damage: Vec::new(),
            settings_backdrop: None,
            page_backdrop_dirty: true,
            settings_baseline: None,
            settings_retained: false,
            settings_settle_on_motion_end: false,
            toast_underlay: None,
            toast_layer: None,
            tools_open: false,
            tools_status: None,
            tools_scan_failed: false,
            tools_release_result: None,
            tools_install_error: None,
            tools_just_installed: false,
            tools_path_added: false,
            tools_scan: None,
            tools_release: None,
            tools_install: None,
            tools_selected: 0,
            tools_focus: 0,
            tools_focus_visible: false,
            tools_copied: false,
            tools_backdrop: None,
            tools_baseline: None,
            tools_retained: false,
            tools_injector: None,
            tools_inject_staged: std::array::from_fn(|_| None),
            tools_inject_open: None,
            tools_inject_error: None,
            tools_inject_notice: None,
            tools_reader: None,
            tools_export_mode: TransferMode::Export,
            tools_export_path: String::new(),
            tools_export_auto_path: None,
            tools_export_password: String::new(),
            tools_export_armed: None,
            tools_export_notice: None,
            tools_export_job: None,
            tools_import_path: String::new(),
            tools_import_password: String::new(),
            tools_import_notice: None,
            tools_import_job: None,
            child_shown: [false; 5],
            child_rect: [(0, 0, 0, 0); 5],
            child_clipped: [false; 5],
            child_enabled: [false; 5],
            proxy_child_shown: [false; 4],
            proxy_child_rect: [(0, 0, 0, 0); 4],
            proxy_child_enabled: [false; 4],
            export_child_shown: [false; 4],
            export_child_rect: [(0, 0, 0, 0); 4],
            export_child_enabled: [false; 4],
        }
    }

    // -----------------------------------------------------------------------
    // 基础读写
    // -----------------------------------------------------------------------

    fn logical_pos(&self, lparam: LPARAM) -> (f32, f32) {
        let x = (lparam & 0xFFFF) as u16 as i16 as f32 / self.scale;
        let y = ((lparam >> 16) & 0xFFFF) as u16 as i16 as f32 / self.scale;
        (x, y)
    }

    /// Any visible state change: repaint the whole frame and rebuild cached layers.
    fn invalidate(&mut self) {
        self.repaint_full = true;
        self.page_backdrop_dirty = true;
        self.pending_damage.clear();
        unsafe {
            InvalidateRect(self.hwnd, null(), 0);
        }
    }

    /// Animation ticks that only change an overlay control (for example the update spinner)
    /// keep the already dimmed page cache and refresh the overlay baseline above it.
    fn invalidate_overlay_only(&mut self) {
        self.repaint_full = true;
        self.pending_damage.clear();
        unsafe {
            InvalidateRect(self.hwnd, null(), 0);
        }
    }

    fn settings_retained_active(&self) -> bool {
        self.settings_open && self.page == PAGE_MAIN && self.modal.is_none() && self.test_result.is_none()
    }

    /// Logical bounds of everything a hover highlight can touch for `hit`. Only Settings
    /// controls participate in the retained path; caller has already updated `self.hover`.
    fn settings_hover_damage(&self, hit: Option<Hit>) -> Option<Rect> {
        let pad = |r: Rect| r.inset(-4.0, -4.0);
        match hit? {
            Hit::SettingsClose => Some(pad(settings_layout(self.client_w, self.client_h, self.proxy.enabled).close_btn)),
            Hit::SettingsLanguage => Some(pad(settings_layout(self.client_w, self.client_h, self.proxy.enabled).language_select)),
            Hit::SettingsAutostart => Some(pad(settings_layout(self.client_w, self.client_h, self.proxy.enabled).autostart_toggle)),
            Hit::SettingsTray => Some(pad(settings_layout(self.client_w, self.client_h, self.proxy.enabled).tray_toggle)),
            Hit::SettingsMask => Some(pad(settings_layout(self.client_w, self.client_h, self.proxy.enabled).mask_toggle)),
            Hit::SettingsProxyToggle => Some(pad(settings_layout(self.client_w, self.client_h, self.proxy.enabled).proxy_toggle)),
            Hit::SettingsProxySocks5 => Some(pad(settings_layout(self.client_w, self.client_h, self.proxy.enabled).proxy_socks5_btn)),
            Hit::SettingsProxyHttp => Some(pad(settings_layout(self.client_w, self.client_h, self.proxy.enabled).proxy_http_btn)),
            Hit::SettingsProxyTest => Some(pad(settings_layout(self.client_w, self.client_h, self.proxy.enabled).proxy_test_btn)),
            Hit::SettingsUpdate => Some(pad(settings_layout(self.client_w, self.client_h, self.proxy.enabled).update_btn)),
            Hit::SettingsAutoUpdate => {
                let r = settings_layout(self.client_w, self.client_h, self.proxy.enabled).auto_update_check;
                (r.w > 0.0).then(|| pad(r))
            }
            Hit::SettingsSkip => {
                let r = settings_layout(self.client_w, self.client_h, self.proxy.enabled).skip_update;
                (r.w > 0.0 && self.settings_open && self.update_result.as_ref().and_then(|r| r.available()).is_some() && self.update_in_flight.is_none()).then(|| pad(r))
            }
            Hit::SettingsDone => Some(pad(settings_layout(self.client_w, self.client_h, self.proxy.enabled).done_btn)),
            Hit::LanguageItem(i) if self.lang_menu_open => {
                let menu = self.lang_menu_layout()?;
                let item = menu.items.get(i)?;
                Some(pad(Rect::new(item.x, item.y, item.w, item.h)))
            }
            _ => None,
        }
    }

    /// Pointer-only transition: keep the retained pixels and repaint just the old and new
    /// hover regions. Full state changes continue to use `invalidate`.
    fn invalidate_hover_move(&mut self, old: Option<Hit>) {
        if !self.repaint_full && self.settings_retained_active() {
            for hit in [self.hover, old] {
                if let Some(r) = self.settings_hover_damage(hit) {
                    self.pending_damage.push(r);
                }
            }
        } else if self.tools_pointer_local_ready() {
            for hit in [self.hover, old] {
                if let Some(r) = self.tools_hover_damage(hit) {
                    self.pending_damage.push(r);
                }
            }
        }
        unsafe {
            InvalidateRect(self.hwnd, null(), 0);
        }
    }

    /// Toast entrance is a local overlay animation. It needs a live window, animations enabled
    /// and no surface painted above the toast (Settings/result/modal cover it).
    fn toast_entrance_allowed(&self) -> bool {
        !self.hwnd.is_null()
            && !self.motion.reduced
            && !self.settings_open
            && !self.tools_open
            && self.modal.is_none()
            && self.test_result.is_none()
            && !self.lang_menu_open
    }

    /// Drop any in-flight entrance and release its scratch layers; the toast remains visible
    /// at its settled position until its normal dismissal deadline.
    fn settle_toast_entrance(&mut self) {
        if let Some(t) = self.toast.as_mut() {
            t.entrance = None;
        }
        self.toast_underlay = None;
        self.toast_layer = None;
    }

    fn toast_entrance_stored(&self) -> bool {
        self.toast.as_ref().is_some_and(|t| t.entrance.is_some())
    }

    fn toast_entrance_active(&self, now: Instant) -> bool {
        self.toast.as_ref().is_some_and(|t| {
            t.entrance.is_some_and(|start| motion::progress(start, motion::TOAST_IN_MS, now) < 1.0)
        })
    }

    fn toast_now(&mut self, tone: Tone, text: &str) {
        let now = Instant::now();
        let entrance = self.toast_entrance_allowed().then_some(now);
        if entrance.is_none() {
            self.toast_underlay = None;
            self.toast_layer = None;
        }
        self.toast = Some(Toast {
            vm: ToastVm { tone, text: text.to_string() },
            until: now + Duration::from_millis(TOAST_MS),
            entrance,
            arm_clock_on_first_paint: entrance.is_some(),
        });
        unsafe {
            SetTimer(self.hwnd, TIMER_TOAST_ID, TOAST_MS as u32, None);
        }
        self.toast_hover_close = false;
        // While Settings is open the toast sits beneath its dimmed composition. Do not
        // rebuild the whole page (and interrupt knob travel) just to paint something the
        // dialog covers; the ordinary full render on close or next state change shows it.
        if !self.settings_retained_active() {
            self.invalidate();
        }
        self.update_anim_timer();
    }

    fn hide_toast(&mut self) {
        self.toast = None;
        self.toast_hover_close = false;
        self.toast_underlay = None;
        self.toast_layer = None;
        unsafe {
            KillTimer(self.hwnd, TIMER_TOAST_ID);
        }
        self.invalidate();
        self.update_anim_timer();
    }

    /// Current knob travel for a Settings toggle. At rest this is the real on/off value; an
    /// in-flight tween overrides it without touching the persisted/registry state.
    fn toggle_fraction(&self, kind: ToggleKind, now: Instant) -> f32 {
        if let Some(v) = self.motion.toggle_value(kind, now) {
            return v;
        }
        match kind {
            ToggleKind::Autostart => if self.autostart_on { 1.0 } else { 0.0 },
            ToggleKind::Tray => if self.minimize_to_tray { 1.0 } else { 0.0 },
            ToggleKind::Mask => if self.mask_keys { 1.0 } else { 0.0 },
            ToggleKind::Proxy => if self.proxy.enabled { 1.0 } else { 0.0 },
        }
    }

    fn settings_fx(&self, now: Instant) -> SettingsFx {
        SettingsFx {
            autostart: self.toggle_fraction(ToggleKind::Autostart, now),
            tray: self.toggle_fraction(ToggleKind::Tray, now),
            mask: self.toggle_fraction(ToggleKind::Mask, now),
            proxy: self.toggle_fraction(ToggleKind::Proxy, now),
        }
    }

    /// Start/reverse a knob tween from its on-screen value. Only real interactive toggles in
    /// the retained Settings surface animate; headless fixtures and reduced motion settle.
    fn animate_toggle(&mut self, kind: ToggleKind, from: f32, target: bool, now: Instant) {
        if self.hwnd.is_null() || !self.settings_retained_active() {
            self.motion.stop_toggle(kind);
            return;
        }
        let target = if target { 1.0 } else { 0.0 };
        self.motion.retarget_toggle(kind, from, target, now);
        self.update_anim_timer();
    }

    /// Logical bounds of a 22-high toggle pill plus room for its antialiased boundary. These
    /// are the only pixels a knob tick repaints; the rest of the baseline stays untouched.
    fn toggle_damage_rect(&self, kind: ToggleKind) -> Rect {
        let g = settings_layout(self.client_w, self.client_h, self.proxy.enabled);
        let r = match kind {
            ToggleKind::Autostart => g.autostart_toggle,
            ToggleKind::Tray => g.tray_toggle,
            ToggleKind::Mask => g.mask_toggle,
            ToggleKind::Proxy => g.proxy_toggle,
        };
        r.inset(-4.0, -4.0)
    }

    /// Queue local toggle damage for the retained compositor. Never sets `repaint_full`, so a
    /// tick copies back just these tiny rectangles from the neutral baseline and repaints them.
    fn invalidate_toggle_local(&mut self, kinds: &[ToggleKind]) {
        if self.settings_retained_active() {
            for &kind in kinds {
                self.pending_damage.push(self.toggle_damage_rect(kind));
            }
            unsafe {
                InvalidateRect(self.hwnd, null(), 0);
            }
        }
    }

    fn invalidate_toast_local(&mut self) {
        if self.toast_entrance_stored() && !self.settings_retained_active() {
            unsafe {
                InvalidateRect(self.hwnd, null(), 0);
            }
        }
    }

    /// A Settings switch changed real state. Do not call `invalidate()` here: that would
    /// re-render the whole dimmed page and neutral dialog (well over a 180 ms control tween
    /// on a 200% DPI CPU frame) before the first travel frame could even be painted. The
    /// cached baseline is allowed to hold the previous knob pixels for this short journey;
    /// live fx fully overpaints the opaque pills inside the damage clip. The dimmed page
    /// behind the dialog is decorative while open and is rebuilt from real state on close.
    /// Queue the unique local rectangles for Settings pointer feedback (hover/pressed).
    /// Used for press and release so a toggle click paints its pressed tint in ~3 ms and the
    /// travel tween can start on the very next tick, instead of a 150+ ms full rebuild.
    fn push_settings_pointer_damage(&mut self, hits: &[Option<Hit>]) {
        for &hit in hits {
            if let Some(r) = self.settings_hover_damage(hit) {
                if !self.pending_damage.contains(&r) {
                    self.pending_damage.push(r);
                }
            }
        }
    }

    /// `true` when a pure pointer-feedback change can stay inside the retained frame.
    fn settings_pointer_local_ready(&self) -> bool {
        self.settings_retained_active() && self.settings_retained && !self.repaint_full
    }

    fn repaint_after_toggle_changed(&mut self, kind: ToggleKind) {
        if self.settings_retained_active() && self.motion.has_stored_tween() {
            // The retained baseline can be from before this state change. Keep it healthy;
            // only the toggle's local pixels and the already dimmed page are stale. The
            // backdrop is refreshed once when the travel clock reports completion.
            self.settings_settle_on_motion_end = true;
            self.invalidate_toggle_local(&[kind]);
        } else {
            // No travel to wait for (reduced motion, error with no state change, or headless):
            // show the real target and rebuild the page behind the dialog immediately.
            self.invalidate();
        }
    }

    /// Re-read Windows' "Show animations" preference. Turning it off mid-flight snaps the
    /// local tweens to their real target values on the next paint.
    fn refresh_reduced_motion(&mut self) {
        let reduced = system_reduced_motion();
        if reduced == self.motion.reduced {
            return;
        }
        self.motion.set_reduced(reduced);
        if reduced {
            self.settle_toast_entrance();
            self.settings_settle_on_motion_end = false;
            self.invalidate();
        }
        self.update_anim_timer();
    }

    /// 用户开始下一个操作时立刻收起绿色「应用成功」反馈，避免旧操作的成功状态
    /// 被误读成对新选择/新动作的确认。后台仍在运行时不触碰计时器。
    fn dismiss_apply_success(&mut self) {
        if self.apply_in_flight.is_none() && self.apply_success_until.take().is_some() {
            unsafe {
                KillTimer(self.hwnd, TIMER_APPLY_ID);
            }
            self.invalidate();
        }
    }

    /// Keep one shared clock alive only while a real spinner or a local tween needs it. Local
/// motion uses ~60 fps; a lone busy spinner keeps its original 33 ms cadence.
    fn update_anim_timer(&mut self) {
        let now = Instant::now();
        let busy = self.check.is_some() || self.fetch.is_some() || self.update_anim_needed() || self.proxy_test_in_flight.is_some() || (self.tools_open && self.tools_busy());
        let local_motion = self.motion.has_active_tween(now) || self.toast_entrance_active(now);
        let needed = busy || local_motion;
        let interval = if local_motion { MOTION_TICK_MS } else { SPINNER_TICK_MS };
        // Default Windows timer granularity (~15.6 ms) quantizes a 16 ms SetTimer into
        // irregular ~16/31 ms intervals. Hold 1 ms resolution only for the brief local
        // tween/toast entrance; idle, spinners and all other states keep system defaults.
        if local_motion && !self.motion_timer_boosted {
            unsafe { timeBeginPeriod(MOTION_TIMER_PERIOD_MS); }
            self.motion_timer_boosted = true;
        } else if !local_motion && self.motion_timer_boosted {
            unsafe { timeEndPeriod(MOTION_TIMER_PERIOD_MS); }
            self.motion_timer_boosted = false;
        }
        unsafe {
            if needed && (!self.anim_timer_on || self.anim_tick_ms != interval) {
                SetTimer(self.hwnd, TIMER_ANIM_ID, interval, None);
                self.anim_timer_on = true;
                self.anim_tick_ms = interval;
            } else if !needed && self.anim_timer_on {
                KillTimer(self.hwnd, TIMER_ANIM_ID);
                self.anim_timer_on = false;
                self.anim_tick_ms = 0;
                self.spin_angle = 0.0;
            }
        }
    }

    /// One shared-clock tick. Busy spinners may rebuild their page as before; toggle and
    /// toast ticks only queue local damage, and never trigger a whole-window rebuild.
    fn on_anim_tick(&mut self) {
        let now = Instant::now();
        let busy = self.check.is_some() || self.fetch.is_some() || self.update_anim_needed() || self.proxy_test_in_flight.is_some() || (self.tools_open && self.tools_busy());
        if busy {
            self.spin_angle = (self.spin_angle + 21.0) % 360.0;
            // Update/proxy-test/tool spinners live on overlay dialogs only. Reuse the dimmed
            // page; main-page/editor spinners can change arbitrary content, so rebuild those.
            let overlay_only = (self.settings_retained_active()
                && self.check.is_none()
                && self.fetch.is_none()
                && self.apply_in_flight.is_none()
                && (self.update_anim_needed() || self.proxy_test_in_flight.is_some()))
                || (self.tools_retained_active()
                    && self.check.is_none()
                    && self.fetch.is_none()
                    && self.apply_in_flight.is_none()
                    && !self.update_anim_needed()
                    && self.proxy_test_in_flight.is_none()
                    && self.tools_busy());
            if overlay_only {
                self.invalidate_overlay_only();
            } else {
                self.invalidate();
            }
        }
        // Keep every stored tween until its progress reaches 1; the tick that crosses the end
        // still repaints the final settled frame locally, then the tween is dropped.
        if self.motion.service_tweens(now) {
            if self.settings_settle_on_motion_end && !self.motion.has_stored_tween() && self.settings_retained_active() {
                // Travel is complete. The last local frames already show the knob at rest;
                // now pay the one-time full rebuild off the animation's active frames so
                // content behind the dimmed backdrop reflects the new preference too.
                self.invalidate();
            } else {
                self.invalidate_toggle_local(&ToggleKind::ALL);
            }
        }
        if self.toast_entrance_stored() {
            self.invalidate_toast_local();
        }
        self.update_anim_timer();
    }

    // -----------------------------------------------------------------------
    // 纯展示文本
    // -----------------------------------------------------------------------

    fn tone_for(status: KeyCheckStatus) -> Tone {
        match status {
            KeyCheckStatus::Usable => Tone::Success,
            KeyCheckStatus::Cancelled => Tone::Neutral,
            KeyCheckStatus::RateLimited
            | KeyCheckStatus::ServerError
            | KeyCheckStatus::Timeout
            | KeyCheckStatus::NetworkError
            | KeyCheckStatus::ProtocolError => Tone::Warning,
            _ => Tone::Error,
        }
    }

    fn check_line(&self) -> (String, Tone) {
        if let Some(inf) = self.check.as_ref() {
            if inf.cancel.load(Ordering::Relaxed) {
                (t("status.check_cancelling").to_string(), Tone::Info)
            } else {
                (
                    tf(
                        "status.check_running",
                        &[("provider", &inf.provider_name), ("model", &inf.model)],
                    ),
                    Tone::Info,
                )
            }
        } else if let Some(c) = self.last_check.as_ref() {
            let is_current = self.selected_provider == Some(c.provider_id)
                && self.selected_model.as_deref() == Some(c.model.as_str());
            let prefix = if is_current {
                t("status.check_prefix")
            } else {
                t("status.check_prev_prefix")
            };
            let result = tf(
                "status.check_result",
                &[
                    ("summary", &c.summary),
                    ("provider", &c.provider_name),
                    ("model", &c.model),
                ],
            );
            (format!("{prefix}{result}"), Self::tone_for(c.status))
        } else {
            (t("status.check_idle").to_string(), Tone::Neutral)
        }
    }

    fn fetch_cancelling(&self) -> bool {
        self.fetch
            .as_ref()
            .map_or(false, |f| f.cancel.load(Ordering::Relaxed))
    }

    fn fetch_label(&self) -> String {
        if self.fetch.is_some() {
            if self.fetch_cancelling() {
                t("editor.fetch_cancelling").to_string()
            } else {
                t("editor.fetch_cancel").to_string()
            }
        } else {
            t("editor.fetch_models").to_string()
        }
    }

    fn make_catalog_vm(&self) -> Option<CatalogVm> {
        let st = self.catalog.as_ref()?;
        let q = st.query.trim().to_lowercase();
        let mut groups: Vec<CatalogGroupVm> = Vec::new();
        let mut total = 0usize;
        let mut selected_count = 0usize;
        let mut add = |id: &String, checked: bool, groups: &mut Vec<CatalogGroupVm>| {
            if !q.is_empty() && !id.to_lowercase().contains(&q) { return; }
            total += 1;
            if checked { selected_count += 1; }
            let name = catalog_group_for(id);
            let gi = match groups.iter().position(|g| g.name.eq_ignore_ascii_case(&name)) {
                Some(i) => i,
                None => { groups.push(CatalogGroupVm { name, models: Vec::new(), collapsed: false }); groups.len() - 1 }
            };
            groups[gi].models.push(CatalogModelVm { id: id.clone(), checked });
        };
        for id in &st.fetched { add(id, st.selected.contains(id), &mut groups); }
        for id in &st.extras { add(id, st.selected.contains(id), &mut groups); }
        for g in groups.iter_mut() {
            g.collapsed = q.is_empty() && st.collapsed.contains(&g.name);
        }
        Some(CatalogVm {
            groups,
            selected: selected_count,
            total,
            query: st.query.clone(),
            text_mode: st.text_mode,
            search_focused: self.focus == Some(Focus::CatalogSearch),
            scroll: st.scroll,
            enabled: self.fetch.is_none() && self.check.is_none(),
        })
    }

    fn init_catalog(&mut self, models: &[String]) {
        let fetched: Vec<String> = models.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        let selected: HashSet<String> = fetched.iter().cloned().collect();
        self.catalog = Some(CatalogState { fetched, selected, ..Default::default() });
        if self.focus == Some(Focus::CatalogSearch) || self.focus == Some(Focus::EditModels) { self.focus = None; }
    }

    fn catalog_lines(&self) -> Vec<String> {
        let Some(st) = self.catalog.as_ref() else { return Vec::new(); };
        let mut out: Vec<String> = Vec::new();
        for id in st.fetched.iter().chain(st.extras.iter()) {
            if st.selected.contains(id) && !out.contains(id) { out.push(id.clone()); }
        }
        out
    }

    fn write_catalog_to_models_edit(&mut self) {
        let lines = self.catalog_lines();
        let joined = lines.join("\r\n");
        unsafe { SetWindowTextW(self.h_models, to_wide(&joined).as_ptr()); }
        self.edit_error = None;
    }

    fn toggle_catalog_model(&mut self, id: String) {
        if self.fetch.is_some() || self.check.is_some() { return; }
        let Some(st) = self.catalog.as_mut() else { return; };
        if !st.selected.remove(&id) { st.selected.insert(id); }
        self.write_catalog_to_models_edit();
        self.invalidate();
    }

    /// Clear every checked model (including hidden/manual catalog entries) while retaining the
    /// fetched rows so the user can re-check individual models. The native multiline EDIT is
    /// still the canonical model list, so it is updated to empty through the same sync path.
    fn deselect_all_catalog_models(&mut self) {
        if self.fetch.is_some() || self.check.is_some() { return; }
        let Some(st) = self.catalog.as_mut() else { return; };
        if st.selected.is_empty() { return; }
        st.selected.clear();
        self.write_catalog_to_models_edit();
        if self.focus == Some(Focus::CatalogDeselectAll) {
            self.focus = Some(Focus::CatalogSearch);
        }
        self.compute_geometries();
        self.invalidate();
    }

    fn catalog_click_item(&mut self, idx: usize) {
        if self.fetch.is_some() || self.check.is_some() { return; }
        let Some(vm) = self.make_catalog_vm() else { return; };
        let Some(g) = self.edit_geo.as_ref().and_then(|g| g.catalog.as_ref()) else { return; };
        let Some(row) = g.rows.get(idx).copied() else { return; };
        match row.kind {
            CatalogRowKind::Group { group, .. } => {
                if !vm.query.trim().is_empty() { return; }
                let Some(grp) = vm.groups.get(group) else { return; };
                if let Some(st) = self.catalog.as_mut() {
                    if !st.collapsed.remove(&grp.name) { st.collapsed.insert(grp.name.clone()); }
                    // Re-clamp to the new shorter/longer content on the next geometry pass.
                }
            }
            CatalogRowKind::Model { group, model } => {
                let Some(id) = vm.groups.get(group).and_then(|g| g.models.get(model)).map(|m| m.id.clone()) else { return; };
                self.toggle_catalog_model(id);
            }
        }
        self.compute_geometries();
        self.invalidate();
    }

    fn on_catalog_search_changed(&mut self) {
        self.compute_geometries();
        self.invalidate();
    }

    fn on_catalog_char(&mut self, ch: u32) -> bool {
        if self.page != PAGE_EDIT || self.focus != Some(Focus::CatalogSearch) || self.fetch.is_some() || self.check.is_some() { return false; }
        if ch == 0x08 {
            if let Some(st) = self.catalog.as_mut() { st.query.pop(); st.scroll = 0.0; }
            self.on_catalog_search_changed();
            return true;
        }
        let Some(c) = char::from_u32(ch) else { return true; };
        if c.is_control() { return true; }
        if let Some(st) = self.catalog.as_mut() {
            if st.query.chars().count() < 120 { st.query.push(c); st.scroll = 0.0; }
        }
        self.on_catalog_search_changed();
        true
    }

    fn toggle_catalog_text_mode(&mut self) {
        if self.fetch.is_some() || self.check.is_some() { return; }
        let Some(st) = self.catalog.as_ref() else { return; };
        let to_text = !st.text_mode;
        if to_text {
            if let Some(st) = self.catalog.as_mut() { st.text_mode = true; st.scroll = 0.0; }
            self.focus = None;
            self.edit_error = None;
            self.compute_geometries();
            self.sync_children();
            unsafe { SetFocus(self.h_models); }
        } else {
            // Parse the user's manual edits back into checked rows. Unknown IDs are kept as
            // explicit "Added manually" entries; nothing is silently dropped or rewritten.
            let parsed = parse_models_text(&read_edit(self.h_models));
            let mut unique: Vec<String> = Vec::new();
            for id in parsed { if !unique.contains(&id) { unique.push(id); } }
            if let Some(st) = self.catalog.as_mut() {
                let fetched_set: HashSet<String> = st.fetched.iter().cloned().collect();
                st.extras = unique.iter().filter(|id| !fetched_set.contains(*id)).cloned().collect();
                st.selected = unique.into_iter().collect();
                st.text_mode = false;
                st.scroll = 0.0;
            }
            self.focus = Some(Focus::CatalogSearch);
            self.hover = None;
            self.pressed = None;
            self.compute_geometries();
            self.sync_children();
            unsafe { SetFocus(self.hwnd); }
        }
        self.invalidate();
    }

    fn settings_skip_visible(&self) -> bool {
        self.update_in_flight.is_none() && self.update_result.as_ref().and_then(|r| r.available()).is_some()
    }

    fn make_settings_vm(&self) -> SettingsVm {
        use claude_switch::upgrade::{CheckResult, UpgradeStatus};
        let available_info = self.update_result.as_ref().and_then(|r| r.available());
        let percent = available_info.map(|info| {
            let total = info.asset.size.max(1);
            let done = self.update_in_flight.as_ref().map(|inf| inf.progress.load(Ordering::Relaxed)).unwrap_or(0);
            ((done.min(total).saturating_mul(100)) / total).min(100) as u8
        }).unwrap_or(0);
        let (busy, text, tone, action) = if let Some(inf) = self.update_in_flight.as_ref() {
            match inf.kind {
                UpdateJobKind::Check { .. } => (true, t("settings.checking_updates").to_string(), Tone::Info, t("settings.checking_updates").to_string()),
                UpdateJobKind::Download => {
                    let p = percent.to_string();
                    let label = tf("settings.update.downloading", &[("percent", p.as_str())]);
                    (true, label.clone(), Tone::Info, label)
                }
            }
        } else if let Some(err) = self.update_download_error.as_ref() {
            (false, err.clone(), Tone::Error, if available_info.is_some() { t("settings.update.install") } else { t("settings.check_updates") }.to_string())
        } else if let Some((notice, notice_tone)) = self.update_notice.as_ref() {
            let action = if available_info.is_some() { t("settings.update.install") } else { t("settings.check_updates") };
            (false, notice.clone(), *notice_tone, action.to_string())
        } else if self.update_hide_failure {
            (false, String::new(), Tone::Neutral, t("settings.check_updates").to_string())
        } else if let Some(r) = self.update_result.as_ref() {
            let (tone, text) = match &r.status {
                UpgradeStatus::Available(info) => {
                    let size = info.size_mb();
                    let mut summary = tf("settings.update.available_size", &[("version", &info.version), ("size", &size)]);
                    let notes = info.notes.trim();
                    if !notes.is_empty() {
                        summary.push('\n');
                        summary.push_str(notes);
                    }
                    (Tone::Info, summary)
                }
                UpgradeStatus::NotInstallable { latest, .. } => (Tone::Warning, tf("settings.update.not_installable", &[("version", latest)])),
                UpgradeStatus::UpToDate { .. } => (Tone::Success, tf("settings.update.current", &[("version", r.current_version)])),
                UpgradeStatus::Cancelled => (Tone::Neutral, t("settings.update.cancelled").to_string()),
                UpgradeStatus::Timeout => (Tone::Warning, t("settings.update.timeout").to_string()),
                UpgradeStatus::Network => (Tone::Error, t("settings.update.network").to_string()),
                UpgradeStatus::ProxyAuth => (Tone::Error, t("settings.update.proxy_auth").to_string()),
                UpgradeStatus::ProxyInvalid => (Tone::Error, t("settings.update.proxy_invalid").to_string()),
                UpgradeStatus::Http(code) => { let code = code.to_string(); (Tone::Error, tf("settings.update.http", &[("status", &code)])) }
                UpgradeStatus::TooLarge => (Tone::Error, t("settings.update.too_large").to_string()),
                UpgradeStatus::InvalidManifest(_) | UpgradeStatus::InvalidInput => (Tone::Error, t("settings.update.invalid").to_string()),
            };
            let action = if r.available().is_some() { t("settings.update.install") } else { t("settings.check_updates") };
            (false, text, tone, action.to_string())
        } else {
            (false, String::new(), Tone::Neutral, t("settings.check_updates").to_string())
        };
        let _ = std::mem::size_of::<CheckResult>();
        let update_available = available_info.is_some() && self.update_in_flight.is_none();
        let update_skipped = available_info.is_some_and(|info| self.skipped_update_version.as_deref() == Some(info.version.as_str()));
        let proxy_busy = self.proxy_test_in_flight.is_some();
        let (proxy_text, proxy_tone) = if proxy_busy {
            (t("settings.proxy.testing").to_string(), Tone::Info)
        } else {
            (self.proxy_test_text.clone(), self.proxy_test_tone)
        };
        SettingsVm {
            autostart_on: self.autostart_on,
            minimize_to_tray: self.minimize_to_tray,
            mask_keys: self.mask_keys,
            proxy_enabled: self.proxy.enabled,
            proxy_scheme: self.proxy.scheme,
            proxy_test_busy: proxy_busy,
            proxy_test_text: proxy_text,
            proxy_test_tone: proxy_tone,
            update_busy: busy,
            update_text: text,
            update_tone: tone,
            update_action_text: action,
            update_available,
            auto_update_check: self.auto_update_check,
            update_skipped,
            focus: self.settings_open.then_some(self.settings_focus),
            focus_visible: self.settings_focus_visible,
            hover: self.hover,
            pressed: self.pressed,
            spin_angle: self.spin_angle,
        }
    }

    fn open_settings(&mut self) {
        if self.page != PAGE_MAIN || self.modal.is_some() || self.applying() || self.ctx_menu.is_some() || self.test_result.is_some() || self.tools_open {
            return;
        }
        self.settings_open = true;
        self.settings_settle_on_motion_end = false;
        self.settings_focus = SETTINGS_FOCUS_LANGUAGE;
        self.settings_focus_visible = true;
        self.hover = Some(Hit::Settings);
        self.pressed = None;
        self.lang_menu_open = false;
        // Any page toast is immediately covered by the dimmed Settings composition.
        self.settle_toast_entrance();
        self.refresh_autostart_state();
        self.sync_children();
        self.invalidate();
    }

    fn applying(&self) -> bool { self.apply_in_flight.is_some() }

    fn close_settings(&mut self) {
        if !self.settings_open { return; }
        // Commit whatever is currently in the native fields before leaving Settings.
        self.sync_proxy_texts_from_controls();
        self.persist_proxy();
        self.cancel_proxy_test(true);
        self.lang_menu_open = false;
        self.settings_open = false;
        self.motion.stop_all_tweens();
        self.settings_settle_on_motion_end = false;
        self.hover = None;
        self.pressed = None;
        if self.proxy_native_focus().is_some() && !self.hwnd.is_null() {
            unsafe { SetFocus(self.hwnd); }
        }
        // Only a short manual check is joined here. A silent launch check is cancelled and
        // discarded. A download is marked cancelled but kept until its worker reports (or
        // discards a just-finished payload), so closing and quickly reopening Settings cannot
        // start a second writer in the same staging directory.
        match self.update_in_flight.as_ref().map(|inf| inf.kind) {
            Some(UpdateJobKind::Download) => {
                if let Some(inf) = self.update_in_flight.as_ref() { inf.cancel.store(true, Ordering::SeqCst); }
            }
            Some(UpdateJobKind::Check { manual: true }) => self.cancel_update_in_flight(true),
            Some(UpdateJobKind::Check { manual: false }) => self.cancel_update_in_flight(false),
            None => {}
        }
        self.sync_children();
        self.update_anim_timer();
        self.invalidate();
    }

    fn cancel_update_in_flight(&mut self, wait: bool) {
        if let Some(mut inf) = self.update_in_flight.take() {
            inf.cancel.store(true, Ordering::SeqCst);
            if !self.hwnd.is_null() {
                unsafe { KillTimer(self.hwnd, TIMER_UPDATE_ID); }
            }
            if wait {
                if let Some(j) = inf.join.take() { let _ = j.join(); }
            }
        }
    }

    fn update_anim_needed(&self) -> bool {
        match self.update_in_flight.as_ref().map(|inf| inf.kind) {
            Some(UpdateJobKind::Check { manual }) => manual,
            // A cancelled download left winding down behind closed Settings must not keep
            // animating the main page; its lightweight poll timer still collects completion.
            Some(UpdateJobKind::Download) => self.settings_open,
            None => false,
        }
    }

    fn toggle_mask_keys(&mut self) {
        let now = Instant::now();
        // Capture the on-screen position first: a click during travel reverses the knob from
        // where it currently is, not from either endpoint.
        let from = self.toggle_fraction(ToggleKind::Mask, now);
        self.mask_keys = !self.mask_keys;
        self.animate_toggle(ToggleKind::Mask, from, self.mask_keys, now);
        self.persist_prefs();
        self.repaint_after_toggle_changed(ToggleKind::Mask);
    }

    /// Spawn a static-manifest check. `manual` is the explicit Settings click; otherwise this
    /// is the once-per-launch proactive check, which stays silent on failures and is skipped
    /// when the user disabled launch checks or skipped exactly this version.
    fn update_check_allowed(&self, manual: bool) -> bool {
        self.update_in_flight.is_none() && (manual || self.auto_update_check)
    }

    fn begin_update_check(&mut self, manual: bool) {
        if !self.update_check_allowed(manual) { return; }
        if manual {
            self.update_result = None;
            self.update_hide_failure = false;
        }
        self.update_notice = None;
        self.update_download_error = None;
        let kind = UpdateJobKind::Check { manual };
        let cancel = Arc::new(AtomicBool::new(false));
        let slot: Arc<Mutex<Option<UpgradeEvent>>> = Arc::new(Mutex::new(None));
        let progress = Arc::new(AtomicU64::new(0));
        let c2 = cancel.clone();
        let s2 = slot.clone();
        let proxy_config = self.proxy.clone();
        let spawned = std::thread::Builder::new().name("claude-upgrade-check".to_string()).spawn(move || {
            let res = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                claude_switch::upgrade::check_with_proxy(&proxy_config, &c2, Duration::from_secs(15))
            })) {
                Ok(r) => r,
                Err(_) => claude_switch::upgrade::CheckResult {
                    status: claude_switch::upgrade::UpgradeStatus::InvalidManifest("panic"),
                    current_version: env!("CARGO_PKG_VERSION"), elapsed_ms: 0,
                },
            };
            // A cancelled/detached check must never publish into a slot reused by a later job.
            if !c2.load(Ordering::SeqCst) {
                if let Ok(mut g) = s2.lock() { *g = Some(UpgradeEvent::Checked(res)); }
            }
        });
        match spawned {
            Ok(handle) => {
                self.update_in_flight = Some(UpdateInFlight { kind, cancel, slot, progress, join: Some(handle) });
                if !self.hwnd.is_null() { unsafe { SetTimer(self.hwnd, TIMER_UPDATE_ID, 100, None); } }
                self.update_anim_timer();
                self.invalidate();
            }
            Err(_) => {
                self.update_result = Some(claude_switch::upgrade::CheckResult {
                    status: claude_switch::upgrade::UpgradeStatus::Network,
                    current_version: env!("CARGO_PKG_VERSION"), elapsed_ms: 0,
                });
                self.update_hide_failure = !manual;
                self.invalidate();
            }
        }
    }

    /// Second click on an offered release: stream, size/SHA-256 verify and stage it. This
    /// never installs until the verified payload is ready and the helper is launched.
    fn begin_update_download(&mut self, info: claude_switch::upgrade::ReleaseInfo) {
        if self.update_in_flight.is_some() { return; }
        self.update_download_error = None;
        self.update_notice = None;
        self.update_percent_shown = 0;
        let cancel = Arc::new(AtomicBool::new(false));
        let slot: Arc<Mutex<Option<UpgradeEvent>>> = Arc::new(Mutex::new(None));
        let progress = Arc::new(AtomicU64::new(0));
        let c2 = cancel.clone();
        let s2 = slot.clone();
        let p2 = progress.clone();
        let proxy_config = self.proxy.clone();
        let spawned = std::thread::Builder::new().name("claude-upgrade-download".to_string()).spawn(move || {
            let outcome = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                claude_switch::upgrade::download_and_stage(&info, &proxy_config, &c2, &|done, total| {
                    p2.store(done.min(total), Ordering::Relaxed);
                })
            })) {
                Ok(r) => r,
                Err(_) => Err(claude_switch::upgrade::UpgradeError::InvalidAsset("panic")),
            };
            if let Ok(mut g) = s2.lock() { *g = Some(UpgradeEvent::Staged(outcome)); }
        });
        match spawned {
            Ok(handle) => {
                self.update_in_flight = Some(UpdateInFlight { kind: UpdateJobKind::Download, cancel, slot, progress, join: Some(handle) });
                if !self.hwnd.is_null() { unsafe { SetTimer(self.hwnd, TIMER_UPDATE_ID, 100, None); } }
                self.update_anim_timer();
                self.invalidate();
            }
            Err(_) => {
                self.update_download_error = Some(t("settings.update.download.start_failed").to_string());
                self.invalidate();
            }
        }
    }

    fn on_update_clicked(&mut self) {
        if !self.settings_open || self.update_in_flight.is_some() { return; }
        if let Some(info) = self.update_result.as_ref().and_then(|r| r.available()).cloned() {
            // The offered release is already on screen. A prior failed download keeps the offer
            // visible so the same second click simply retries it.
            self.begin_update_download(info);
        } else {
            self.begin_update_check(true);
        }
    }

    fn finish_update_check(&mut self, res: claude_switch::upgrade::CheckResult, manual: bool) {
        use claude_switch::upgrade::UpgradeStatus;
        let tray_feedback = manual && self.update_from_tray;
        if tray_feedback {
            self.update_from_tray = false;
        }
        if !manual {
            if let Some(info) = res.available() {
                if self.skipped_update_version.as_deref() == Some(info.version.as_str()) {
                    self.update_result = None;
                    self.update_hide_failure = false;
                    self.update_notice = Some((tf("settings.update.skipped", &[("version", &info.version)]), Tone::Neutral));
                    return;
                }
                let version = info.version.clone();
                self.update_result = Some(res);
                self.update_hide_failure = false;
                self.update_notice = None;
                self.toast_now(Tone::Info, &tf("settings.update.auto_notice", &[("version", &version)]));
                return;
            }
            let quiet_failure = !matches!(res.status, UpgradeStatus::UpToDate { .. } | UpgradeStatus::NotInstallable { .. });
            self.update_result = Some(res);
            self.update_hide_failure = quiet_failure;
        } else {
            self.update_result = Some(res);
            self.update_hide_failure = false;
            self.update_notice = None;
            if tray_feedback {
                if let Some(result) = self.update_result.clone() {
                    self.report_tray_update_result(&result);
                }
            }
        }
    }

    fn download_error_text(&self, err: &claude_switch::upgrade::UpgradeError) -> String {
        use claude_switch::upgrade::UpgradeError as E;
        match err {
            E::Cancelled => t("settings.update.download.cancelled").to_string(),
            E::ProxyInvalid => t("settings.update.proxy_invalid").to_string(),
            E::ProxyAuth => t("settings.update.proxy_auth").to_string(),
            E::Timeout => t("settings.update.download.timeout").to_string(),
            E::Network => t("settings.update.download.network").to_string(),
            E::Http(code) => tf("settings.update.download.http", &[("status", &code.to_string())]),
            E::HashMismatch => t("settings.update.download.corrupt").to_string(),
            E::SizeMismatch | E::TooLarge => t("settings.update.download.size").to_string(),
            E::InvalidAsset(_) => t("settings.update.download.invalid").to_string(),
            E::Io => t("settings.update.download.io").to_string(),
        }
    }

    fn poll_update(&mut self) {
        let (taken, kind, percent, cancel_requested) = {
            let Some(inf) = self.update_in_flight.as_ref() else {
                if !self.hwnd.is_null() { unsafe { KillTimer(self.hwnd, TIMER_UPDATE_ID); } }
                return;
            };
            let mut percent = None;
            if inf.kind == UpdateJobKind::Download {
                let total = self.update_result.as_ref().and_then(|r| r.available()).map(|i| i.asset.size.max(1)).unwrap_or(1);
                let done = inf.progress.load(Ordering::Relaxed);
                percent = Some(((done.min(total).saturating_mul(100)) / total).min(100) as u8);
            }
            let taken = match inf.slot.lock() { Ok(mut g) => g.take(), Err(_) => None };
            (taken, inf.kind, percent, inf.cancel.load(Ordering::SeqCst))
        };
        if let Some(pct) = percent {
            if pct != self.update_percent_shown {
                self.update_percent_shown = pct;
                self.invalidate();
            }
        }
        let Some(event) = taken else { return; };
        if let Some(inf) = self.update_in_flight.take() {
            if !self.hwnd.is_null() { unsafe { KillTimer(self.hwnd, TIMER_UPDATE_ID); } }
            if let Some(j) = inf.join { let _ = j.join(); }
        }
        match event {
            UpgradeEvent::Checked(res) => self.finish_update_check(res, matches!(kind, UpdateJobKind::Check { manual: true })),
            UpgradeEvent::Staged(Ok(staged)) if cancel_requested => {
                // The user closed Settings while the worker was finishing. Verified bytes
                // exist only in the staging cache; discard them and never launch the helper.
                let _ = std::fs::remove_dir_all(&staged.staging_dir);
                self.update_download_error = None;
                self.update_notice = Some((t("settings.update.download.cancelled").to_string(), Tone::Neutral));
            }
            UpgradeEvent::Staged(Ok(staged)) => {
                self.update_download_error = None;
                self.update_notice = Some((t("settings.update.restarting").to_string(), Tone::Info));
                match claude_switch::upgrade::launch_staged_installer(&staged) {
                    Ok(()) => {
                        // The verified installer waits for this exact PID, then replaces the
                        // installed copy and relaunches it. Close this instance normally so
                        // in-flight safe writers can finish and the tray icon is removed.
                        self.request_graceful_exit();
                    }
                    Err(err) => {
                        self.update_notice = None;
                        let message = if err == claude_switch::upgrade::UpgradeError::Io {
                            t("settings.update.download.start_failed").to_string()
                        } else {
                            self.download_error_text(&err)
                        };
                        self.update_download_error = Some(message);
                    }
                }
            }
            UpgradeEvent::Staged(Err(claude_switch::upgrade::UpgradeError::Cancelled)) => {
                self.update_download_error = None;
                self.update_notice = Some((t("settings.update.download.cancelled").to_string(), Tone::Neutral));
            }
            UpgradeEvent::Staged(Err(err)) => {
                self.update_notice = None;
                self.update_download_error = Some(self.download_error_text(&err));
            }
        }
        self.update_anim_timer();
        self.invalidate();
    }

    fn toggle_auto_update_check(&mut self) {
        self.auto_update_check = !self.auto_update_check;
        if !self.auto_update_check && self.update_in_flight.as_ref().is_some_and(|inf| matches!(inf.kind, UpdateJobKind::Check { manual: false })) {
            self.cancel_update_in_flight(false);
        }
        self.persist_prefs();
        self.invalidate();
    }

    /// Persistently skip exactly the version currently offered. Manual checks still offer it
    /// and the footer link lets the user undo the skip immediately.
    fn toggle_skip_update_version(&mut self) {
        if self.update_in_flight.is_some() { return; }
        let Some(version) = self.update_result.as_ref().and_then(|r| r.available()).map(|i| i.version.clone()) else { return; };
        if self.skipped_update_version.as_deref() == Some(version.as_str()) {
            self.skipped_update_version = None;
            self.update_notice = None;
        } else {
            self.skipped_update_version = Some(version.clone());
            self.update_result = None;
            self.update_download_error = None;
            self.update_notice = Some((tf("settings.update.skipped", &[("version", &version)]), Tone::Neutral));
        }
        self.persist_prefs();
        self.invalidate();
    }

    // -----------------------------------------------------------------------
    // Settings → outbound proxy
    // -----------------------------------------------------------------------

    fn proxy_config_error_text(err: ProxyConfigError) -> String {
        match err {
            ProxyConfigError::HostEmpty => t("settings.proxy.error.host_empty"),
            ProxyConfigError::HostInvalid => t("settings.proxy.error.host_invalid"),
            ProxyConfigError::PortInvalid => t("settings.proxy.error.port"),
            ProxyConfigError::CredentialsPartial => t("settings.proxy.error.credentials_partial"),
            ProxyConfigError::CredentialsInvalid => t("settings.proxy.error.credentials_invalid"),
            ProxyConfigError::CredentialsTooLong => t("settings.proxy.error.credentials_long"),
        }
        .to_string()
    }

    fn proxy_path(&self) -> std::path::PathBuf {
        proxy::proxy_path_for_vault(self.service.vault_path())
    }

    /// Persist the in-memory proxy preference and report a visible, localized error if the
    /// protected file cannot be written. Never includes credentials in any message.
    fn persist_proxy(&mut self) -> bool {
        match proxy::save_proxy(&self.proxy_path(), &self.proxy) {
            Ok(()) => true,
            Err(_) => {
                self.proxy_test_text = t("settings.proxy.save_failed").to_string();
                self.proxy_test_tone = Tone::Error;
                false
            }
        }
    }

    /// Read all four native controls into the canonical preference. Used on focus changes,
    /// before Test, and before closing Settings. `SetWindowTextW` never writes here directly;
    /// normal typing arrives through EN_CHANGE.
    fn sync_proxy_texts_from_controls(&mut self) {
        if self.h_proxy_host.is_null() {
            return;
        }
        self.proxy.host = read_edit(self.h_proxy_host);
        self.proxy_port_text = read_edit(self.h_proxy_port);
        if let Ok(port) = self.proxy_port_text.trim().parse::<u16>() {
            if port > 0 {
                self.proxy.port = port;
            }
        }
        self.proxy.username = read_edit(self.h_proxy_user);
        self.proxy.password = read_edit(self.h_proxy_pass);
    }

    fn cancel_proxy_test(&mut self, clear_result: bool) {
        if let Some(inf) = self.proxy_test_in_flight.take() {
            inf.cancel.store(true, Ordering::SeqCst);
            if !self.hwnd.is_null() {
                unsafe { KillTimer(self.hwnd, TIMER_PROXY_ID); }
            }
        }
        if clear_result {
            self.proxy_test_text.clear();
            self.proxy_test_tone = Tone::Neutral;
        }
    }

    fn on_proxy_enable_clicked(&mut self) {
        if !self.settings_open { return; }
        let now = Instant::now();
        let from = self.toggle_fraction(ToggleKind::Proxy, now);
        self.proxy.enabled = !self.proxy.enabled;
        self.cancel_proxy_test(true);
        self.animate_toggle(ToggleKind::Proxy, from, self.proxy.enabled, now);
        if !self.proxy.enabled && (SETTINGS_FOCUS_PROXY_SCHEME..=SETTINGS_FOCUS_PROXY_TEST).contains(&self.settings_focus) {
            // Collapsing removes those controls from the focus order; never leave the logical
            // focus on a hidden field (for example after a programmatic toggle).
            self.settings_focus = SETTINGS_FOCUS_PROXY_ENABLE;
            if !self.hwnd.is_null() && self.proxy_native_focus().is_some() {
                unsafe { SetFocus(self.hwnd); }
            }
        }
        // Persist even when collapsing; a write error is shown in the inline status area once
        // expanded again. Native fields must follow the new expansion state regardless.
        let _ = self.persist_proxy();
        self.sync_children();
        // Expansion changes the card height, dialog bottom, update button and footer positions.
        // A full rebuild is required even while the switch knob itself keeps its local tween:
        // the rebuilt baseline is settled-off and the stored tween is overlaid into its pill
        // on this and subsequent frames.
        self.invalidate();
    }

    fn select_proxy_scheme(&mut self, scheme: ProxyScheme) {
        if !self.settings_open || !self.proxy.enabled || self.proxy.scheme == scheme {
            return;
        }
        self.proxy.scheme = scheme;
        self.cancel_proxy_test(true);
        self.persist_proxy();
        self.update_anim_timer();
        self.invalidate();
    }

    /// EN_CHANGE from a native proxy field. Updates state immediately, invalidates any test
    /// result for the previous endpoint, and persists only a syntactically valid port draft.
    fn on_proxy_control_changed(&mut self, id: usize) {
        if !self.settings_open {
            return;
        }
        match id {
            ID_PROXY_HOST => self.proxy.host = read_edit(self.h_proxy_host),
            ID_PROXY_PORT => self.proxy_port_text = read_edit(self.h_proxy_port),
            ID_PROXY_USER => self.proxy.username = read_edit(self.h_proxy_user),
            ID_PROXY_PASS => self.proxy.password = read_edit(self.h_proxy_pass),
            _ => return,
        }
        let port_valid = match self.proxy_port_text.trim().parse::<u16>() {
            Ok(port) if port > 0 => {
                self.proxy.port = port;
                true
            }
            _ => false,
        };
        self.cancel_proxy_test(true);
        if port_valid {
            self.persist_proxy();
        }
        self.update_anim_timer();
        self.invalidate();
    }

    fn on_proxy_test_clicked(&mut self) {
        if !self.settings_open || !self.proxy.enabled || self.proxy_test_in_flight.is_some() {
            return;
        }
        self.sync_proxy_texts_from_controls();
        if let Err(err) = self.proxy.validate() {
            self.proxy_test_text = Self::proxy_config_error_text(err);
            self.proxy_test_tone = Tone::Error;
            self.invalidate();
            return;
        }
        self.cancel_proxy_test(true);
        let config = self.proxy.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let slot: Arc<Mutex<Option<ProxyTestResult>>> = Arc::new(Mutex::new(None));
        let c2 = cancel.clone();
        let s2 = slot.clone();
        let spawned = std::thread::Builder::new().name("claude-proxy-test".to_string()).spawn(move || {
            let result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                proxy::test_proxy(&config, &c2, proxy::TEST_TIMEOUT)
            })) {
                Ok(result) => result,
                Err(_) => ProxyTestResult { status: ProxyTestStatus::Failed, elapsed_ms: 0 },
            };
            if let Ok(mut guard) = s2.lock() {
                *guard = Some(result);
            }
        });
        match spawned {
            Ok(handle) => {
                self.proxy_test_in_flight = Some(ProxyTestInFlight { cancel, slot, _join: Some(handle) });
                if !self.hwnd.is_null() {
                    unsafe { SetTimer(self.hwnd, TIMER_PROXY_ID, 100, None); }
                }
                self.update_anim_timer();
                self.invalidate();
            }
            Err(_) => {
                self.proxy_test_text = t("settings.proxy.failed").to_string();
                self.proxy_test_tone = Tone::Error;
                self.invalidate();
            }
        }
    }

    fn poll_proxy_test(&mut self) {
        let taken = match self.proxy_test_in_flight.as_ref() {
            None => {
                if !self.hwnd.is_null() {
                    unsafe { KillTimer(self.hwnd, TIMER_PROXY_ID); }
                }
                return;
            }
            Some(inf) => match inf.slot.lock() {
                Ok(mut guard) => guard.take(),
                Err(_) => None,
            },
        };
        let Some(result) = taken else { return; };
        if let Some(inf) = self.proxy_test_in_flight.take() {
            if !self.hwnd.is_null() {
                unsafe { KillTimer(self.hwnd, TIMER_PROXY_ID); }
            }
            drop(inf);
        }
        let (tone, text) = match result.status {
            ProxyTestStatus::Reachable { http_status } => (
                Tone::Success,
                tf("settings.proxy.reachable", &[("status", &http_status.to_string()), ("ms", &result.elapsed_ms.to_string())]),
            ),
            ProxyTestStatus::AuthFailed => (Tone::Error, t("settings.proxy.auth_failed").to_string()),
            ProxyTestStatus::Timeout => (Tone::Warning, t("settings.proxy.timeout").to_string()),
            ProxyTestStatus::Unreachable => (Tone::Error, t("settings.proxy.unreachable").to_string()),
            ProxyTestStatus::Failed => (Tone::Error, t("settings.proxy.failed").to_string()),
            ProxyTestStatus::Cancelled => (Tone::Neutral, t("settings.proxy.cancelled").to_string()),
        };
        self.proxy_test_tone = tone;
        self.proxy_test_text = text;
        self.update_anim_timer();
        self.invalidate();
    }

    fn proxy_native_focus(&self) -> Option<usize> {
        let cur = unsafe { GetFocus() };
        if cur.is_null() {
            return None;
        }
        proxy_edits_of(self).iter().position(|h| *h == cur)
    }

    /// The native proxy EDITs are compact; clicking the padded area of their drawn chassis
    /// hands focus to the matching child, just like the provider form.
    fn proxy_native_edit_at(&self, x: f32, y: f32) -> Option<HWND> {
        if !self.settings_open || self.page != PAGE_MAIN || !self.proxy.enabled
            || self.modal.is_some() || self.test_result.is_some() || self.lang_menu_open
            || self.tpl_menu_open || y < 0.0 || y >= self.client_h
        {
            return None;
        }
        let g = settings_layout(self.client_w, self.client_h, self.proxy.enabled);
        let fields = [g.proxy_host, g.proxy_port, g.proxy_username, g.proxy_password];
        let index = fields.iter().position(|r| r.contains(x, y))?;
        let h = proxy_edits_of(self)[index];
        (!h.is_null()).then_some(h)
    }

    // -----------------------------------------------------------------------
    // Tools 面板：Claude Code 检测 / 安装 / 默认通道更新提示
    // -----------------------------------------------------------------------

    fn transfer_busy(&self) -> bool {
        self.tools_export_job.is_some() || self.tools_import_job.is_some()
    }

    fn tools_jobs_pending(&self) -> bool {
        self.tools_scan.is_some() || self.tools_release.is_some() || self.tools_install.is_some() || self.transfer_busy()
    }

    fn tools_busy(&self) -> bool {
        self.tools_install.is_some() || self.tools_scan.is_some() || self.tools_release.is_some()
    }

    fn tools_retained_active(&self) -> bool {
        self.tools_open && self.page == PAGE_MAIN && self.modal.is_none() && self.test_result.is_none() && !self.settings_open
    }

    fn tools_pointer_local_ready(&self) -> bool {
        self.tools_retained_active() && self.tools_retained && !self.repaint_full
    }

    fn tools_hover_damage(&self, hit: Option<Hit>) -> Option<Rect> {
        match hit? {
            // The status tooltip and its drop shadow are ephemeral. Damage only their safe
            // interior region (starting at the status lane down to the card's lower shadow
            // edge). Never use the outer rectangular panel: clipped repaint of its rounded
            // corners would blend against final pixels instead of the dimmed backdrop.
            Hit::ToolsInjectInfo(i) => {
                let vm = self.make_tools_vm();
                let g = tools_layout(self.client_w, self.client_h, &vm);
                let ig = g.injector.as_ref()?;
                let status = ig.rows.get(i)?.status;
                let cw = (g.card.w - 48.0).max(0.0);
                let max_w = (cw - 16.0).max(120.0);
                Some(Rect::new(status.x - 2.0, status.y, max_w + 4.0, (g.card.bottom() + 6.0 - status.y).max(0.0)))
            }
            Hit::ReaderCopyAll | Hit::ReaderClose => {
                let reader = self.tools_reader.as_ref()?;
                let rg = settings_reader_layout(self.client_w, self.client_h, reader);
                let r = match hit? {
                    Hit::ReaderCopyAll => rg.copy_enabled.then_some(rg.copy_btn),
                    Hit::ReaderClose => Some(rg.close_btn),
                    _ => None,
                }?;
                Some(r.inset(-4.0, -4.0))
            }
            Hit::ToolsInjectOpen(_) | Hit::ToolsInjectOption(_, _) | Hit::ToolsInjectApply
            | Hit::ToolsInjectRestoreAll | Hit::ToolsInjectViewer => {
                let vm = self.make_tools_vm();
                let g = tools_layout(self.client_w, self.client_h, &vm);
                let ig = g.injector.as_ref()?;
                let r = match hit? {
                    Hit::ToolsInjectOpen(i) => ig.rows.get(i).map(|r| r.select),
                    Hit::ToolsInjectOption(row, idx) => {
                        let k = ig.option_indices.iter().position(|v| *v == idx)?;
                        (vm.injector.as_ref()?.open_row == Some(row)).then(|| ig.options.get(k).copied()).flatten()
                    }
                    Hit::ToolsInjectApply => ig.apply_btn,
                    Hit::ToolsInjectRestoreAll => ig.restore_btn,
                    Hit::ToolsInjectViewer => ig.viewer_btn,
                    _ => None,
                }?;
                Some(r.inset(-4.0, -4.0))
            }
            Hit::ToolsExportSubmit => {
                let vm = self.make_tools_vm();
                let g = tools_layout(self.client_w, self.client_h, &vm);
                let r = g.export.as_ref()?.submit_btn?;
                Some(r.inset(-4.0, -4.0))
            }
            Hit::ToolsExportBrowse => {
                let vm = self.make_tools_vm();
                let g = tools_layout(self.client_w, self.client_h, &vm);
                let r = g.export.as_ref()?.browse_btn?;
                Some(r.inset(-4.0, -4.0))
            }
            Hit::ToolsExportModeExport => {
                let vm = self.make_tools_vm();
                let g = tools_layout(self.client_w, self.client_h, &vm);
                Some(g.export.as_ref()?.mode_export_btn)
            }
            Hit::ToolsExportModeImport => {
                let vm = self.make_tools_vm();
                let g = tools_layout(self.client_w, self.client_h, &vm);
                Some(g.export.as_ref()?.mode_import_btn)
            }
            Hit::ToolsItem(_) | Hit::ToolsClose | Hit::ToolsCopyPath | Hit::ToolsRefresh | Hit::ToolsPrimary | Hit::ToolsDone => {
                let vm = self.make_tools_vm();
                let g = tools_layout(self.client_w, self.client_h, &vm);
                let r = match hit? {
                    Hit::ToolsItem(i) => g.rail_items.get(i).copied(),
                    Hit::ToolsClose => g.close_enabled.then_some(g.close_btn),
                    Hit::ToolsCopyPath => g.copy_btn,
                    Hit::ToolsRefresh => g.refresh_enabled.then_some(g.refresh_btn).flatten(),
                    Hit::ToolsPrimary => g.primary_btn,
                    Hit::ToolsDone => g.done_btn.or(g.secondary_btn),
                    _ => None,
                }?;
                Some(r.inset(-4.0, -4.0))
            }
            _ => None,
        }
    }

    fn ensure_tools_timer(&mut self) {
        if !self.hwnd.is_null() {
            unsafe {
                SetTimer(self.hwnd, TIMER_TOOLS_ID, 80, None);
            }
        }
    }

    fn stop_tools_timer_if_idle(&mut self) {
        if !self.tools_jobs_pending() && !self.hwnd.is_null() {
            unsafe {
                KillTimer(self.hwnd, TIMER_TOOLS_ID);
            }
        }
    }

    fn start_tools_scan(&mut self) {
        if self.tools_scan.is_some() {
            return;
        }
        let slot: Arc<Mutex<Option<Result<claude_tools::ClaudeStatus, ()>>>> = Arc::new(Mutex::new(None));
        let s2 = slot.clone();
        let spawned = std::thread::Builder::new().name("claude-tool-scan".to_string()).spawn(move || {
            let result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(claude_tools::inspect_claude)) {
                Ok(status) => Ok(status),
                Err(_) => Err(()),
            };
            if let Ok(mut g) = s2.lock() {
                *g = Some(result);
            }
        });
        match spawned {
            Ok(handle) => {
                self.tools_scan = Some(ToolsSlotJob { slot, join: Some(handle) });
                self.ensure_tools_timer();
                self.update_anim_timer();
            }
            Err(_) => {
                self.tools_scan_failed = true;
                self.invalidate();
            }
        }
    }

    fn start_tools_release(&mut self, version: String) {
        if self.tools_release.is_some() {
            return;
        }
        // Test mode never contacts the external release channel (no real network from a
        // sandboxed GUI run); report the same "unknown / network" state locally.
        if self.test_mode {
            self.tools_release_result = Some(claude_tools::ReleaseCheckResult {
                channel: claude_tools::CHANNEL,
                installed_version: version,
                latest_version: None,
                state: claude_tools::ReleaseState::Unknown { reason: claude_tools::ReleaseFailure::Network },
                http_status: None,
                elapsed_ms: 0,
            });
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let slot: Arc<Mutex<Option<claude_tools::ReleaseCheckResult>>> = Arc::new(Mutex::new(None));
        let c2 = cancel.clone();
        let s2 = slot.clone();
        let v2 = version.clone();
        // Snapshot the app's own proxy preference: enabled uses only the configured proxy,
        // disabled connects directly. Never fall back to system/environment proxy settings.
        let proxy_config = self.proxy.clone();
        let spawned = std::thread::Builder::new().name("claude-tool-release-wait".to_string()).spawn(move || {
            let res = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                claude_tools::check_latest_for_with_proxy(&proxy_config, &v2, &c2, claude_tools::RELEASE_TIMEOUT)
            })) {
                Ok(r) => r,
                Err(_) => claude_tools::ReleaseCheckResult {
                    channel: claude_tools::CHANNEL,
                    installed_version: v2.clone(),
                    latest_version: None,
                    state: claude_tools::ReleaseState::Unknown { reason: claude_tools::ReleaseFailure::InvalidResponse },
                    http_status: None,
                    elapsed_ms: 0,
                },
            };
            if let Ok(mut g) = s2.lock() {
                *g = Some(res);
            }
        });
        match spawned {
            Ok(handle) => {
                self.tools_release = Some(ToolsReleaseJob { cancel, slot, join: Some(handle) });
                self.ensure_tools_timer();
                self.update_anim_timer();
            }
            Err(_) => {
                self.tools_release_result = Some(claude_tools::ReleaseCheckResult {
                    channel: claude_tools::CHANNEL,
                    installed_version: version,
                    latest_version: None,
                    state: claude_tools::ReleaseState::Unknown { reason: claude_tools::ReleaseFailure::Network },
                    http_status: None,
                    elapsed_ms: 0,
                });
            }
        }
    }

    fn open_tools(&mut self) {
        if self.page != PAGE_MAIN
            || self.tools_open
            || self.settings_open
            || self.modal.is_some()
            || self.applying()
            || self.check.is_some()
            || self.ctx_menu.is_some()
            || self.test_result.is_some()
        {
            return;
        }
        self.tools_open = true;
        self.tools_status = None;
        self.tools_scan_failed = false;
        self.tools_release_result = None;
        self.tools_install_error = None;
        self.tools_just_installed = false;
        self.tools_path_added = false;
        self.tools_selected = 0;
        self.tools_focus = 0;
        self.tools_focus_visible = false;
        self.tools_copied = false;
        self.tools_retained = false;
        self.tools_inject_open = None;
        self.tools_inject_error = None;
        self.tools_inject_notice = None;
        self.reset_export_draft();
        self.release_reader_raw();
        self.refresh_injector(true);
        self.hover = Some(Hit::Tools);
        self.pressed = None;
        self.settle_toast_entrance();
        self.start_tools_scan();
        self.update_anim_timer();
        self.invalidate();
    }

    /// Close the Tools panel. Installation is a committed mutation and cannot be dismissed;
    /// every other state can close. A non-install background probe is allowed to finish and
    /// its late result is simply ignored.
    fn close_tools(&mut self) {
        if !self.tools_open || self.tools_install.is_some() || self.transfer_busy() {
            return;
        }
        if self.tools_export_native_focus().is_some() && !self.hwnd.is_null() {
            unsafe { SetFocus(self.hwnd); }
        }
        self.tools_open = false;
        self.hover = None;
        self.pressed = None;
        self.tools_copied = false;
        if let Some(job) = self.tools_release.take() {
            job.cancel.store(true, Ordering::SeqCst);
            if let Some(j) = job.join {
                let _ = j.join();
            }
        }
        self.tools_inject_open = None;
        self.tools_inject_error = None;
        self.tools_inject_notice = None;
        self.reset_export_draft();
        // Drop the raw settings copy as soon as its window closes; it is never persisted/logged.
        self.release_reader_raw();
        self.tools_backdrop = None;
        self.tools_baseline = None;
        self.tools_retained = false;
        self.page_backdrop_dirty = true;
        self.sync_children();
        self.stop_tools_timer_if_idle();
        self.update_anim_timer();
        self.invalidate();
    }

    fn on_tools_install_clicked(&mut self) {
        if !self.tools_open || self.tools_install.is_some() {
            return;
        }
        self.tools_install_error = None;
        self.tools_just_installed = false;
        self.tools_path_added = false;
        self.tools_scan_failed = false;
        self.tools_copied = false;
        self.tools_focus = 0;
        self.pressed = None;
        let slot: Arc<Mutex<Option<Result<claude_tools::InstallOutcome, claude_tools::InstallError>>>> = Arc::new(Mutex::new(None));
        let s2 = slot.clone();
        let spawned = std::thread::Builder::new().name("claude-tool-install".to_string()).spawn(move || {
            let result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(claude_tools::install_latest_claude)) {
                Ok(r) => r,
                Err(_) => Err(claude_tools::InstallError { kind: claude_tools::InstallErrorKind::LaunchFailed }),
            };
            if let Ok(mut g) = s2.lock() {
                *g = Some(result);
            }
        });
        match spawned {
            Ok(handle) => {
                self.tools_install = Some(ToolsSlotJob { slot, join: Some(handle) });
                self.ensure_tools_timer();
                self.update_anim_timer();
                self.invalidate();
            }
            Err(_) => {
                self.tools_install_error = Some(claude_tools::InstallError { kind: claude_tools::InstallErrorKind::LaunchFailed });
                self.invalidate();
            }
        }
    }

    fn on_tools_refresh_clicked(&mut self) {
        if !self.tools_open || self.tools_release.is_some() {
            return;
        }
        let Some(version) = self.tools_status.as_ref().and_then(|s| s.current_version()).map(str::to_string) else {
            return;
        };
        self.tools_release_result = None;
        // Recheck disappears from the focus list while checking; land on Copy path rather than
        // letting the old index silently turn Enter into Done/Close.
        self.tools_focus = 0;
        self.start_tools_release(version);
        self.invalidate();
    }

    /// Switch the right-hand workspace to another registered tool. Nothing to switch to while
    /// only Claude Code is registered (the rail is hidden); a committed install keeps its
    /// workspace visible until it finishes.
    fn on_tools_item_clicked(&mut self, index: usize) {
        if !self.tools_open || self.tools_install.is_some() || self.transfer_busy() {
            return;
        }
        let vm = self.make_tools_vm();
        if index >= vm.catalog.len() || index == vm.active_index() {
            return;
        }
        let leaving_export = self.tools_selected == 2 && index != 2;
        self.tools_selected = index;
        // Keep the logical focus index on the active card for a later keyboard Tab. Pointer
        // presses hide the ring through `tools_focus_visible`; keyboard activation keeps it.
        self.tools_focus = index;
        self.tools_copied = false;
        self.tools_inject_open = None;
        self.tools_inject_error = None;
        self.tools_inject_notice = None;
        // Any native export EDIT loses real focus when its workspace is left.
        if self.tools_export_native_focus().is_some() && !self.hwnd.is_null() {
            unsafe { SetFocus(self.hwnd); }
        }
        // Leaving the export workspace wipes its password and clears both native fields.
        if leaving_export {
            self.reset_export_draft();
        }
        if index == 2 && self.tools_export_path.is_empty() {
            self.tools_export_path = Self::default_export_path().to_string_lossy().into_owned();
            self.tools_export_auto_path = Some(self.tools_export_path.clone());
            if !self.h_export_path.is_null() {
                let wide = to_wide(&self.tools_export_path);
                unsafe { SetWindowTextW(self.h_export_path, wide.as_ptr()); }
            }
        }
        self.release_reader_raw();
        if index == 1 {
            // Always inspect the live file when entering the injector; vault metadata alone is
            // never treated as the current state of settings.json.
            self.refresh_injector(true);
        }
        self.hover = Some(Hit::ToolsItem(index));
        self.pressed = None;
        self.invalidate();
    }

    /// Reload live injector values. With `reset`, staged choices snap back to the real state:
    /// owned fields show their last injected preset, every unowned field shows "do not inject".
    fn refresh_injector(&mut self, reset: bool) {
        let inspection = self.service.inspect_injector();
        if reset {
            let mut staged: [Option<String>; InjectorField::ALL.len()] = std::array::from_fn(|_| None);
            if let Ok(insp) = &inspection {
                for (i, field) in InjectorField::ALL.into_iter().enumerate() {
                    if let Some(entry) = insp.meta.owned(field) {
                        staged[i] = Some(entry.written.clone());
                    }
                }
            }
            self.tools_inject_staged = staged;
            self.tools_inject_open = None;
        }
        self.tools_injector = Some(inspection);
    }

    fn injector_field_index(field: InjectorField) -> usize {
        InjectorField::ALL.iter().position(|f| *f == field).unwrap_or(0)
    }

    fn on_inject_open_clicked(&mut self, row: usize) {
        if !self.tools_open || self.tools_install.is_some() || self.modal.is_some() || self.tools_reader.is_some() {
            return;
        }
        let vm = self.make_tools_vm();
        let Some(inj) = vm.injector.as_ref() else { return };
        let Some(r) = inj.rows.get(row) else { return };
        let option = match r.staged.as_deref() {
            None => 0,
            Some(v) => r.field.allowed().iter().position(|a| *a == v).map(|i| i + 1).unwrap_or(0),
        };
        self.tools_inject_open = Some(row);
        // With the selector open, focus targets are exactly that row's options.
        self.tools_focus = option;
        self.hover = None;
        self.pressed = None;
        self.invalidate();
    }

    fn close_inject_dropdown(&mut self) {
        if self.tools_inject_open.take().is_some() {
            self.tools_focus = self.tools_selected;
            self.hover = None;
            self.pressed = None;
            self.invalidate();
        }
    }

    fn on_inject_option_clicked(&mut self, row: usize, option: usize) {
        if !self.tools_open || self.tools_selected != 1 || self.modal.is_some() {
            return;
        }
        let Some(field) = InjectorField::ALL.get(row).copied() else { return };
        let value = if option == 0 {
            None
        } else {
            match field.allowed().get(option - 1) {
                Some(raw) => Some((*raw).to_string()),
                None => return,
            }
        };
        self.tools_inject_staged[row] = value;
        self.tools_inject_open = None;
        self.tools_focus = self.tools_selected;
        self.tools_inject_error = None;
        self.tools_inject_notice = None;
        self.hover = None;
        self.pressed = None;
        self.invalidate();
    }

    fn on_inject_apply_clicked(&mut self) {
        if !self.tools_open || self.tools_selected != 1 || self.tools_install.is_some() || self.modal.is_some() {
            return;
        }
        let vm = self.make_tools_vm();
        let Some(inj) = vm.injector.as_ref() else { return };
        if !inj.can_apply || inj.open_row.is_some() {
            return;
        }
        let mut allow_takeover = false;
        let mut allow_bypass = false;
        for row in &inj.rows {
            let owned_written = row.owned.as_ref().map(|o| o.written.as_str());
            match row.staged.as_deref() {
                Some("bypassPermissions") => {
                    // The GUI applies bypassPermissions directly, like every other preset; the
                    // explicit CLI flag still gates the shared backend transaction. A different
                    // unowned value on disk is still a takeover and keeps its confirmation.
                    allow_bypass = true;
                    if owned_written.is_none() {
                        if let Some(existing) = row.observed.stored_text() {
                            if existing != "bypassPermissions" {
                                allow_takeover = true;
                            }
                        }
                    }
                }
                Some(target) => {
                    if owned_written.is_none() {
                        if let Some(existing) = row.observed.stored_text() {
                            if existing != target {
                                allow_takeover = true;
                            }
                        }
                    }
                }
                None => {}
            }
        }
        if allow_takeover {
            let vm_modal = ModalVm {
                icon: Icon::Alert,
                danger: true,
                title: t("inject.confirm.title").to_string(),
                message: t("inject.warn.takeover").to_string(),
                buttons: vec![
                    ModalButtonVm { label: t("btn.cancel").to_string(), icon: None, style: ButtonStyle::Ghost, focused: true },
                    ModalButtonVm {
                        label: t("inject.confirm.button").to_string(),
                        icon: Some(Icon::Check),
                        style: ButtonStyle::Primary,
                        focused: false,
                    },
                ],
            };
            self.modal = Some(ModalState {
                vm: vm_modal,
                action: ModalAction::InjectorConfirm { allow_takeover, allow_bypass },
                focus: 0,
                hover: None,
                pressed: None,
            });
            self.tools_inject_open = None;
            self.hover = None;
            self.pressed = None;
            self.invalidate();
            return;
        }
        self.execute_injector_update(false, allow_bypass);
    }

    fn on_inject_restore_all_clicked(&mut self) {
        if !self.tools_open || self.tools_selected != 1 || self.tools_install.is_some() || self.modal.is_some() {
            return;
        }
        let vm = self.make_tools_vm();
        let Some(inj) = vm.injector.as_ref() else { return };
        if !inj.can_restore_all {
            return;
        }
        self.tools_inject_staged = std::array::from_fn(|_| None);
        self.tools_inject_open = None;
        self.tools_inject_error = None;
        self.tools_inject_notice = None;
        self.execute_injector_update(false, false);
    }

    /// Perform the explicit injector transaction, then re-read settings.json.
    /// Both risk flags are always false here unless the confirmation modal was accepted.
    fn execute_injector_update(&mut self, allow_takeover: bool, allow_bypass: bool) {
        if !self.tools_open {
            return;
        }
        let selections: Vec<(InjectorField, Option<String>)> = InjectorField::ALL
            .into_iter()
            .enumerate()
            .map(|(i, f)| (f, self.tools_inject_staged[i].clone()))
            .collect();
        let had_owned = self.service.injector_pending()
            || self.tools_injector.as_ref().and_then(|r| r.as_ref().ok()).is_some_and(|i| !i.meta.entries.is_empty());
        let restoring_all = selections.iter().all(|(_, v)| v.is_none());
        // Explicitly choosing the value already on disk is a real user action: the backend
        // records ownership without rewriting bytes. Remember that case for an honest notice.
        let adopting = self.tools_injector.as_ref().and_then(|r| r.as_ref().ok()).is_some_and(|insp| {
            selections.iter().any(|(field, value)| match value {
                Some(target) => insp.meta.owned(*field).is_none() && insp.value(*field).matches_stored(*field, target),
                None => false,
            })
        });
        match self.service.update_injector(&selections, allow_takeover, allow_bypass) {
            Ok(changed) => {
                self.tools_inject_error = None;
                self.refresh_injector(true);
                self.tools_inject_notice = Some(injector_success_notice(changed.len(), restoring_all, had_owned, adopting));
            }
            Err(err) => {
                self.tools_inject_error = Some(err);
                self.tools_inject_open = None;
                // Live read may have changed if a concurrent edit caused the conflict; keep the
                // staged choices so the user can review the error, but show fresh on-disk status.
                self.refresh_injector(false);
            }
        }
        self.hover = None;
        self.pressed = None;
        self.invalidate();
    }

    fn on_inject_viewer_clicked(&mut self) {
        if !self.tools_open || self.modal.is_some() || self.tools_reader.is_some() {
            return;
        }
        self.tools_inject_open = None;
        let path = self.service.settings_path().to_path_buf();
        let result = claude_switch::settings::read_settings_text(&path);
        let (text, load_error) = match result {
            Ok(text) => (text, None),
            Err(err) => (String::new(), Some(err)),
        };
        // The production GUI always hosts raw text in the native read-only child; pure
        // controller tests have no HWND and keep the Canvas fallback VM.
        let native_text = !self.h_reader.is_null() && load_error.is_none() && !text.is_empty();
        let line_count = text.lines().count();
        self.tools_reader = Some(SettingsReaderVm {
            path: path.display().to_string(),
            text: Arc::new(text),
            load_error,
            copy_error: None,
            native_text,
            line_count,
            scroll: 0.0,
            copied: false,
            hover: None,
            pressed: None,
        });
        if native_text {
            self.load_reader_native_text();
        }
        self.hover = None;
        self.pressed = None;
        self.sync_children();
        if native_text && self.reader_shown {
            // Keyboard focus goes straight to the text: arrows/PageUp/PageDown scroll natively,
            // drag selects, Ctrl+A selects all and Ctrl+C copies that selection. The global
            // pre-key handler still sees Esc and closes this overlay.
            unsafe {
                SetFocus(self.h_reader);
            }
        }
        self.invalidate();
    }

    /// Push the raw text into the hidden/visible read-only EDIT as a separate UTF-16 display
    /// buffer. It is zeroized after the control takes its own copy; the raw `Arc<String>` is
    /// never altered or persisted. Limit 0 lifts the default 32K editor limit (reader caps 16MiB).
    fn load_reader_native_text(&mut self) {
        if self.h_reader.is_null() {
            return;
        }
        let Some(raw) = self.tools_reader.as_ref().map(|r| Arc::clone(&r.text)) else { return };
        let display = Zeroizing::new(reader_display_utf16(&raw));
        let mut wide: Vec<u16> = Vec::with_capacity(display.len() + 1);
        wide.extend_from_slice(&display);
        wide.push(0);
        let wide = Zeroizing::new(wide);
        unsafe {
            SendMessageW(self.h_reader, WM_SETREDRAW, 0, 0);
            SendMessageW(self.h_reader, EM_SETLIMITTEXT, 0, 0);
            SendMessageW(self.h_reader, 0x000C /* WM_SETTEXT */, 0, wide.as_ptr() as isize);
            SendMessageW(self.h_reader, EM_EMPTYUNDOBUFFER, 0, 0);
            SendMessageW(self.h_reader, EM_SETSEL, 0, 0);
            SendMessageW(self.h_reader, EM_SCROLLCARET, 0, 0);
            SendMessageW(self.h_reader, WM_SETREDRAW, 1, 0);
            InvalidateRect(self.h_reader, null(), 1);
        }
    }

    /// Remove sensitive text from the native EDIT before releasing the raw Arc and hiding it.
    fn clear_reader_native_text(&mut self) {
        if !self.h_reader.is_null() {
            let empty = [0u16];
            unsafe {
                SetWindowTextW(self.h_reader, empty.as_ptr());
                SendMessageW(self.h_reader, EM_EMPTYUNDOBUFFER, 0, 0);
                SendMessageW(self.h_reader, EM_SETSEL, 0, 0);
            }
        }
        if !self.h_reader.is_null() && self.reader_shown {
            unsafe {
                ShowWindow(self.h_reader, SW_HIDE);
            }
        }
        self.reader_shown = false;
        self.reader_rect = (0, 0, 0, 0);
    }

    /// Close the raw preview and drop every copy of its text from GUI-owned state.
    fn release_reader_raw(&mut self) {
        if self.tools_reader.is_some() || !self.h_reader.is_null() {
            self.clear_reader_native_text();
        }
        self.tools_reader = None;
    }

    fn close_reader(&mut self) {
        if self.tools_reader.is_some() {
            let had_native_focus = !self.h_reader.is_null() && unsafe { GetFocus() } == self.h_reader;
            self.release_reader_raw();
            if had_native_focus {
                unsafe {
                    SetFocus(self.hwnd);
                }
            }
            self.hover = None;
            self.pressed = None;
            self.invalidate();
        }
    }

    fn reader_copy_all(&mut self) {
        let Some(reader) = self.tools_reader.as_ref() else { return };
        if reader.load_error.is_some() {
            return;
        }
        let text = Arc::clone(&reader.text);
        let copied = clipboard::copy_secret_text(self.hwnd, &text);
        if let Some(reader) = self.tools_reader.as_mut() {
            match copied {
                Ok(()) => {
                    reader.copied = true;
                    reader.copy_error = None;
                    unsafe {
                        SetTimer(self.hwnd, TIMER_COPY_ID, COPY_MS as u32, None);
                    }
                }
                Err(_err) => {
                    reader.copied = false;
                    reader.copy_error = Some(t("reader.copy_failed").to_string());
                }
            }
        }
        self.invalidate();
    }

    fn scroll_reader(&mut self, delta: f32) {
        let Some(reader) = self.tools_reader.as_mut() else { return };
        let g = settings_reader_layout(self.client_w, self.client_h, reader);
        let next = (g.scroll + delta).clamp(0.0, g.max_scroll);
        if (next - reader.scroll).abs() > 0.01 {
            reader.scroll = next;
            self.invalidate();
        }
    }

    fn make_injector_vm(&self) -> InjectorVm {
        let base_message = || t("inject.hint.scope").to_string();
        let Some(result) = self.tools_injector.as_ref() else {
            return InjectorVm {
                summary: t("tools.inject.summary.error").to_string(),
                summary_tone: Tone::Warning,
                message: t("tools.error.scan_failed").to_string(),
                message_tone: Tone::Error,
                ..Default::default()
            };
        };
        let insp = match result {
            Ok(insp) => insp,
            Err(err) => {
                return InjectorVm {
                    summary: t("tools.inject.summary.error").to_string(),
                    summary_tone: Tone::Warning,
                    message: err.clone(),
                    message_tone: Tone::Warning,
                    ..Default::default()
                };
            }
        };
        let mut rows: Vec<InjectorRowVm> = Vec::new();
        let mut dirty = false;
        let mut any_conflict = false;
        let mut bypass_write = false;
        let mut takeover = false;
        for (i, field) in InjectorField::ALL.into_iter().enumerate() {
            let observed = insp.value(field).clone();
            let owned = insp.meta.owned(field).cloned();
            let staged = self.tools_inject_staged[i].clone();
            let title = match field {
                InjectorField::AutoCompactWindow => t("inject.field.compact"),
                InjectorField::DisableArtifact => t("inject.field.artifact"),
                InjectorField::DefaultMode => t("inject.field.mode"),
                InjectorField::DisableNonessentialTraffic => t("inject.field.traffic"),
                InjectorField::HideAttribution => t("inject.field.attribution"),
                InjectorField::DisableAutoUpdater => t("inject.field.autoupdater"),
            }.to_string();
            let raw_path = field.json_path().to_string();
            let quote = |v: &str| serde_json::to_string(v).unwrap_or_else(|_| "\"\"".to_string());
            // Status lines use the same friendly-plus-raw labels as the controls whenever the
            // value is a recognized preset (notably bypassPermissions → 全部权限（高风险）).
            // Arbitrary external strings remain exact quoted JSON so nothing is misrepresented.
            let display_value = |v: &str| {
                let friendly = injector_value_label(field, v);
                if friendly != v {
                    friendly
                } else if field.is_object() {
                    // Already canonical compact JSON; quoting it again would misrepresent the file.
                    v.to_string()
                } else {
                    quote(v)
                }
            };
            let (status, tone) = if let Some(entry) = owned.as_ref() {
                if observed.matches_stored(field, &entry.written) {
                    let s = match entry.original.as_deref() {
                        None => t("inject.status.injected_absent").to_string(),
                        Some(orig) if orig == entry.written => tf("inject.status.adopted", &[("value", &display_value(orig))]),
                        Some(orig) => tf("inject.status.injected_before", &[("value", &display_value(orig))]),
                    };
                    (s, Tone::Success)
                } else {
                    any_conflict = true;
                    (tf("inject.status.conflict", &[("value", &display_value(&entry.written))]), Tone::Warning)
                }
            } else {
                match &observed {
                    InjectorValue::Absent => {
                        let key = match field {
                            InjectorField::AutoCompactWindow => "inject.status.absent.compact",
                            InjectorField::DisableArtifact => "inject.status.absent.artifact",
                            InjectorField::DefaultMode => "inject.status.absent.mode",
                            InjectorField::DisableNonessentialTraffic => "inject.status.absent.traffic",
                            InjectorField::HideAttribution => "inject.status.absent.attribution",
                            InjectorField::DisableAutoUpdater => "inject.status.absent.autoupdater",
                        };
                        (t(key).to_string(), Tone::Neutral)
                    }
                    InjectorValue::Text(v) | InjectorValue::Object(v) => (tf("inject.status.external", &[("value", &display_value(v))]), Tone::Info),
                    InjectorValue::Unsupported => (t("inject.status.unsupported").to_string(), Tone::Warning),
                }
            };
            // A staged preset is an explicit action. For an unowned field it is dirty even
            // when the file already has the same value: Apply then adopts/manages it and
            // remembers that current value, rather than silently doing nothing.
            match (&owned, staged.as_deref()) {
                (Some(entry), Some(target)) => {
                    if entry.written != target {
                        dirty = true;
                        if target == "bypassPermissions" { bypass_write = true; }
                        if !field.accepts(target) { /* unreachable through UI options */ }
                    }
                }
                (Some(_), None) => dirty = true,
                (None, Some(target)) => {
                    dirty = true;
                    if target == "bypassPermissions" { bypass_write = true; }
                    if observed.stored_text().is_some_and(|existing| existing != target) {
                        takeover = true;
                    }
                }
                (None, None) => {}
            }
            rows.push(InjectorRowVm { field, title, raw_path, observed, owned, staged, status, tone });
        }
        let owned_count = insp.meta.entries.len();
        let pending = self.service.pending();
        let has_owned = owned_count > 0;
        let (summary, summary_tone) = if owned_count > 0 {
            (tf("tools.inject.summary.active", &[("count", &owned_count.to_string())]), if any_conflict { Tone::Warning } else { Tone::Success })
        } else {
            (t("tools.inject.summary.idle").to_string(), Tone::Neutral)
        };
        let (message, message_tone) = if let Some(err) = self.tools_inject_error.clone() {
            (injector_error_text(&err), Tone::Error)
        } else if any_conflict {
            (t("inject.warn.conflict").to_string(), Tone::Warning)
        } else if pending {
            (t("inject.warn.pending").to_string(), Tone::Warning)
        } else if bypass_write {
            (t("inject.warn.bypass").to_string(), Tone::Error)
        } else if takeover {
            (t("inject.warn.takeover").to_string(), Tone::Warning)
        } else if let Some(note) = self.tools_inject_notice.clone() {
            (note, Tone::Success)
        } else {
            (base_message(), Tone::Neutral)
        };
        InjectorVm {
            rows,
            open_row: self.tools_inject_open,
            summary,
            summary_tone,
            dirty,
            can_apply: dirty && !pending,
            has_owned,
            can_restore_all: has_owned && !pending,
            message,
            message_tone,
        }
    }

    /// Default destination for a new export: `Documents\ClaudeSwitch-export-YYYYMMDD-HHMMSS.zip`
    /// using local wall-clock time precise to the second. Nothing is created until the user
    /// explicitly exports.
    fn default_export_path() -> PathBuf {
        let home = std::env::var_os("USERPROFILE")
            .filter(|v| !v.is_empty())
            .or_else(|| std::env::var_os("HOME").filter(|v| !v.is_empty()))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        home.join("Documents").join(claude_export::default_archive_file_name())
    }

    fn export_edits_of(&self) -> [HWND; 4] {
        [self.h_export_path, self.h_export_pass, self.h_import_path, self.h_import_pass]
    }

    /// The two native EDITs belonging to the visible direction (path, password).
    fn active_transfer_edits(&self) -> [HWND; 2] {
        if self.tools_export_mode == TransferMode::Import {
            [self.h_import_path, self.h_import_pass]
        } else {
            [self.h_export_path, self.h_export_pass]
        }
    }

    /// Which transfer field currently owns real keyboard focus (0 path, 1 password), if any.
    fn tools_export_native_focus(&self) -> Option<usize> {
        let cur = unsafe { GetFocus() };
        if cur.is_null() {
            return None;
        }
        self.export_edits_of().iter().position(|h| *h == cur).map(|i| i % 2)
    }

    /// The native export EDITs only cover the centered text line; the painted rounded chassis
    /// around them is also a click target that hands focus to the matching child.
    fn tools_export_native_edit_at(&self, x: f32, y: f32) -> Option<HWND> {
        if !self.tools_open
            || self.page != PAGE_MAIN
            || self.tools_selected != 2
            || self.transfer_busy()
            || self.modal.is_some()
            || self.test_result.is_some()
            || self.lang_menu_open
            || self.tpl_menu_open
            || self.tools_reader.is_some()
            || y < 0.0
            || y >= self.client_h
        {
            return None;
        }
        let vm = self.make_tools_vm();
        if vm.active_index() != 2 {
            return None;
        }
        let g = tools_layout(self.client_w, self.client_h, &vm);
        let eg = g.export.as_ref()?;
        let fields = [eg.path_input, eg.password_input];
        let index = fields.iter().position(|r| r.contains(x, y))?;
        let h = self.active_transfer_edits()[index];
        (!h.is_null()).then_some(h)
    }

    /// Drop both in-memory passwords and clear all four native fields; return to Export.
    /// Called whenever the transfer workspace is left or the Tools dialog closes. Nothing is
    /// persisted, and each password String is zeroized before reuse.
    fn reset_export_draft(&mut self) {
        self.tools_export_mode = TransferMode::Export;
        self.tools_export_path.clear();
        self.tools_export_auto_path = None;
        self.tools_export_password.zeroize();
        self.tools_export_armed = None;
        self.tools_export_notice = None;
        self.tools_import_path.clear();
        self.tools_import_password.zeroize();
        self.tools_import_notice = None;
        let empty = to_wide("");
        for h in self.export_edits_of() {
            if !h.is_null() {
                unsafe { SetWindowTextW(h, empty.as_ptr()); }
            }
        }
    }

    /// Pull the authoritative native text into controller state right before an export.
    fn sync_export_texts_from_controls(&mut self) {
        if !self.h_export_path.is_null() {
            self.tools_export_path = read_edit(self.h_export_path);
        }
        if !self.h_export_pass.is_null() {
            let actual = Zeroizing::new(read_edit(self.h_export_pass));
            self.tools_export_password.zeroize();
            self.tools_export_password.push_str(&actual);
        }
    }

    /// Pull the authoritative native import text into controller state right before importing.
    fn sync_import_texts_from_controls(&mut self) {
        if !self.h_import_path.is_null() {
            self.tools_import_path = read_edit(self.h_import_path);
        }
        if !self.h_import_pass.is_null() {
            let actual = Zeroizing::new(read_edit(self.h_import_pass));
            self.tools_import_password.zeroize();
            self.tools_import_password.push_str(&actual);
        }
    }

    /// EN_CHANGE from either direction's path or password EDIT. Any edit invalidates that
    /// direction's stale result, lowers overwrite confirmation and updates hints immediately.
    fn on_export_control_changed(&mut self, id: usize) {
        if !self.tools_open {
            return;
        }
        match id {
            ID_EXPORT_PATH => {
                let actual = read_edit(self.h_export_path);
                // Programmatic suggestions already update controller state before calling
                // SetWindowTextW; its EN_CHANGE must not wipe the fresh success notice.
                if self.tools_export_path != actual {
                    self.tools_export_path = actual;
                    if self.tools_export_auto_path.as_deref() != Some(self.tools_export_path.as_str()) {
                        self.tools_export_auto_path = None;
                    }
                    self.export_draft_changed();
                }
                return;
            }
            ID_EXPORT_PASS => {
                let actual = Zeroizing::new(read_edit(self.h_export_pass));
                self.tools_export_password.zeroize();
                self.tools_export_password.push_str(&actual);
            }
            ID_IMPORT_PATH => self.tools_import_path = read_edit(self.h_import_path),
            ID_IMPORT_PASS => {
                let actual = Zeroizing::new(read_edit(self.h_import_pass));
                self.tools_import_password.zeroize();
                self.tools_import_password.push_str(&actual);
            }
            _ => return,
        }
        if matches!(id, ID_IMPORT_PATH | ID_IMPORT_PASS) {
            self.import_draft_changed();
        } else {
            self.export_draft_changed();
        }
    }

    /// Editing the import draft clears only the previous import result; it never touches the
    /// export password or result. Ignored while the committed import is in flight.
    fn import_draft_changed(&mut self) {
        if self.tools_import_job.is_some() {
            return;
        }
        self.tools_import_notice = None;
        self.invalidate();
    }

    /// Any edit to the path or password invalidates the previous result and lowers the
    /// overwrite confirmation. Ignored while a committed export is in flight.
    fn export_draft_changed(&mut self) {
        if self.tools_export_job.is_some() {
            return;
        }
        self.tools_export_armed = None;
        self.tools_export_notice = None;
        self.invalidate();
    }

    /// Keyboard activation of an export field hands real focus to its native EDIT child.
    fn on_tools_export_field_clicked(&mut self, hit: Hit) {
        if !self.tools_open || self.transfer_busy() || self.tools_selected != 2 {
            return;
        }
        let edits = self.active_transfer_edits();
        let h = match hit {
            Hit::ToolsExportPath => edits[0],
            Hit::ToolsExportPassword => edits[1],
            _ => return,
        };
        if !h.is_null() {
            unsafe { SetFocus(h); }
        }
    }

    /// Switch the third tool between Export and Import. Drafts and results are kept per
    /// direction while the tool stays open; everything is cleared on leaving. Blocked while
    /// either background transfer is running so the visible form can never change underneath it.
    fn on_tools_export_mode_clicked(&mut self, mode: TransferMode) {
        if !self.tools_open || self.tools_selected != 2 || self.tools_install.is_some() || self.transfer_busy() {
            return;
        }
        if self.tools_export_mode == mode {
            return;
        }
        if self.tools_export_native_focus().is_some() && !self.hwnd.is_null() {
            unsafe { SetFocus(self.hwnd); }
        }
        self.tools_export_mode = mode;
        self.hover = None;
        self.pressed = None;
        self.sync_children();
        self.invalidate();
    }

    /// "Browse…" opens the standard Windows Save dialog (`comdlg32!GetSaveFileNameW`) owned by
    /// this window. It starts at the current draft's existing folder (or Documents/home) with
    /// the current file name, uses the native ZIP filter and extension, and never changes the
    /// process working directory. Cancel leaves the draft untouched. Choosing a path only
    /// fills the field: nothing is written until the user explicitly exports.
    fn on_tools_export_browse_clicked(&mut self) {
        if !self.tools_open
            || self.tools_selected != 2
            || self.tools_export_mode != TransferMode::Export
            || self.tools_install.is_some()
            || self.transfer_busy()
            || self.modal.is_some()
            || self.tools_reader.is_some()
            || self.hwnd.is_null()
        {
            return;
        }
        self.sync_export_texts_from_controls();
        let fallback = Self::default_export_path();
        let typed = self.tools_export_path.trim();
        let candidate = if typed.is_empty() {
            fallback.clone()
        } else {
            claude_export::resolve_target_path(typed).unwrap_or_else(|_| fallback.clone())
        };
        let file_name = candidate
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| claude_export::default_archive_file_name());
        // Prefer the draft's folder when it exists; otherwise fall back to a real user folder.
        let home = std::env::var_os("USERPROFILE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let initial_dir = candidate
            .parent()
            .filter(|p| p.is_dir())
            .map(PathBuf::from)
            .or_else(|| {
                let docs = home.join("Documents");
                if docs.is_dir() { Some(docs) } else if home.is_dir() { Some(home.clone()) } else { None }
            });

        const FILE_CAP: usize = 32_768;
        let mut file_buf: Vec<u16> = vec![0; FILE_CAP];
        for (dst, ch) in file_buf.iter_mut().zip(file_name.encode_utf16()) {
            *dst = ch;
        }
        let mut filter: Vec<u16> = Vec::new();
        let label = to_wide(&tf("export.dialog.filter", &[]));
        filter.extend_from_slice(&label);
        filter.extend("*.zip".encode_utf16());
        filter.push(0);
        filter.push(0);
        let title = to_wide(t("export.dialog.title"));
        let def_ext = to_wide("zip");
        let initial_dir_w = initial_dir.as_ref().map(|p| to_wide(&p.to_string_lossy()));

        let mut ofn: OPENFILENAMEW = unsafe { zeroed() };
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = self.hwnd;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.nFilterIndex = 1;
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = FILE_CAP as u32;
        ofn.lpstrFileTitle = null_mut();
        ofn.nMaxFileTitle = 0;
        ofn.lpstrInitialDir = initial_dir_w.as_ref().map_or(null(), |v| v.as_ptr());
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_HIDEREADONLY | OFN_DONTADDTORECENT;
        ofn.lpstrDefExt = def_ext.as_ptr();
        let accepted = unsafe { GetSaveFileNameW(&mut ofn) } != 0;
        if accepted {
            let end = file_buf.iter().position(|c| *c == 0).unwrap_or(file_buf.len());
            let mut chosen = String::from_utf16_lossy(&file_buf[..end]);
            // The shell dialog may return a name without our extension when the filter has a
            // default; normalize exactly like typed paths so omitted .zip is still completed.
            chosen = claude_export::resolve_target_path(&chosen)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or(chosen);
            self.tools_export_path = chosen.clone();
            if self.tools_export_auto_path.as_deref() != Some(self.tools_export_path.as_str()) {
                self.tools_export_auto_path = None;
            }
            if !self.h_export_path.is_null() {
                let wide = to_wide(&chosen);
                unsafe { SetWindowTextW(self.h_export_path, wide.as_ptr()); }
            }
            self.tools_export_armed = None;
            self.tools_export_notice = None;
        }
        self.invalidate();
    }

    /// "Browse…" in Import opens the standard Windows Open dialog (`GetOpenFileNameW`) owned by
/// this window. It accepts the GUI's ZIP archives and the CLI's plaintext providers.json,
/// starts at the current draft's existing folder (or Documents/home), prefills an existing
/// selected file name, and never changes the working directory. Cancel keeps the draft.
    fn on_tools_import_browse_clicked(&mut self) {
        if !self.tools_open
            || self.tools_selected != 2
            || self.tools_export_mode != TransferMode::Import
            || self.tools_install.is_some()
            || self.transfer_busy()
            || self.modal.is_some()
            || self.tools_reader.is_some()
            || self.hwnd.is_null()
        {
            return;
        }
        self.sync_import_texts_from_controls();
        let typed = claude_export::resolve_import_path(&self.tools_import_path).ok();
        let existing = typed.as_ref().filter(|p| p.is_file());
        let home = std::env::var_os("USERPROFILE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let initial_dir = typed
            .as_ref()
            .and_then(|p| p.parent())
            .filter(|p| !p.as_os_str().is_empty() && p.is_dir())
            .map(PathBuf::from)
            .or_else(|| {
                let docs = home.join("Documents");
                if docs.is_dir() { Some(docs) } else if home.is_dir() { Some(home.clone()) } else { None }
            });

        const FILE_CAP: usize = 32_768;
        let mut file_buf: Vec<u16> = vec![0; FILE_CAP];
        if let Some(name) = existing.and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()) {
            for (dst, ch) in file_buf.iter_mut().zip(name.encode_utf16()) {
                *dst = ch;
            }
        }
        let mut filter: Vec<u16> = Vec::new();
        filter.extend_from_slice(&to_wide(t("import.dialog.filter")));
        filter.extend("*.zip;*.json".encode_utf16());
        filter.push(0);
        filter.push(0);
        let title = to_wide(t("import.dialog.title"));
        let initial_dir_w = initial_dir.as_ref().map(|p| to_wide(&p.to_string_lossy()));

        let mut ofn: OPENFILENAMEW = unsafe { zeroed() };
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = self.hwnd;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.nFilterIndex = 1;
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = FILE_CAP as u32;
        ofn.lpstrFileTitle = null_mut();
        ofn.nMaxFileTitle = 0;
        ofn.lpstrInitialDir = initial_dir_w.as_ref().map_or(null(), |v| v.as_ptr());
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_HIDEREADONLY | OFN_DONTADDTORECENT;
        ofn.lpstrDefExt = null_mut();
        let accepted = unsafe { GetOpenFileNameW(&mut ofn) } != 0;
        if accepted {
            let end = file_buf.iter().position(|c| *c == 0).unwrap_or(file_buf.len());
            let chosen = String::from_utf16_lossy(&file_buf[..end]);
            if !chosen.is_empty() {
                self.tools_import_path = chosen.clone();
                if !self.h_import_path.is_null() {
                    let wide = to_wide(&chosen);
                    unsafe { SetWindowTextW(self.h_import_path, wide.as_ptr()); }
                }
                self.tools_import_notice = None;
            }
        }
        self.invalidate();
    }

    /// Localize a secret-free import failure. Entry positions only; never a key or payload.
    fn import_error_text(&self, err: claude_export::ImportError) -> String {
        use claude_export::ImportError as E;
        match err {
            E::EmptyPath => t("import.error.empty_path").to_string(),
            E::InvalidPath => t("import.error.invalid_path").to_string(),
            E::NotFound => t("import.error.not_found").to_string(),
            E::NotAFile => t("import.error.not_file").to_string(),
            E::PermissionDenied => t("import.error.permission").to_string(),
            E::TooLarge => t("import.error.too_large").to_string(),
            E::Read => t("import.error.read").to_string(),
            E::InvalidJson { .. } => t("import.error.invalid_json").to_string(),
            E::UnsupportedSchema { found } => tf("import.error.schema", &[("found", &found.to_string())]),
            E::InvalidProvider { position, .. } => tf("import.error.invalid_provider", &[("position", &position.to_string())]),
            E::InvalidDefaultModel { position } => tf("import.error.invalid_default", &[("position", &position.to_string())]),
            E::DefaultModelNotListed { position } => tf("import.error.default_not_listed", &[("position", &position.to_string())]),
            E::AddProvider { .. } => t("import.error.not_saved").to_string(),
            E::SaveFailed => t("import.error.vault").to_string(),
            E::PasswordRequired => t("import.error.password_required").to_string(),
            E::WrongPassword => t("import.error.wrong_password").to_string(),
            E::UnsupportedArchive => t("import.error.unsupported_archive").to_string(),
            E::InvalidArchive => t("import.error.invalid_archive").to_string(),
        }
    }

    /// Primary import action. Decoding, decryption and validation happen on a worker thread;
    /// the decoded entries come back to this thread where the service merges them into a
    /// cloned vault and saves once. There is no overwrite prompt and no Claude settings write.
    fn on_tools_import_submit(&mut self) {
        if !self.tools_open
            || self.tools_selected != 2
            || self.tools_export_mode != TransferMode::Import
            || self.tools_install.is_some()
            || self.transfer_busy()
            || self.modal.is_some()
            || self.tools_reader.is_some()
        {
            return;
        }
        self.sync_import_texts_from_controls();
        let path = match claude_export::resolve_import_path(&self.tools_import_path) {
            Ok(path) => path,
            Err(err) => {
                self.tools_import_notice = Some((self.import_error_text(err), Tone::Error));
                self.invalidate();
                return;
            }
        };
        let password = Zeroizing::new(self.tools_import_password.clone());
        let path_for_job = path.clone();
        let slot: Arc<Mutex<Option<Result<claude_export::ImportDocument, claude_export::ImportError>>>> = Arc::new(Mutex::new(None));
        let s2 = slot.clone();
        let spawned = std::thread::Builder::new().name("claude-tools-import".to_string()).spawn(move || {
            let result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let secret = if password.is_empty() { None } else { Some(password.as_str()) };
                claude_export::load_import_document(&path_for_job, secret)
            })) {
                Ok(result) => result,
                Err(_) => Err(claude_export::ImportError::InvalidArchive),
            };
            if let Ok(mut guard) = s2.lock() {
                *guard = Some(result);
            }
        });
        self.tools_import_notice = None;
        match spawned {
            Ok(join) => {
                self.tools_import_job = Some(ToolsSlotJob { slot, join: Some(join) });
                self.ensure_tools_timer();
                self.invalidate();
            }
            Err(_) => {
                self.tools_import_notice = Some((self.import_error_text(claude_export::ImportError::Read), Tone::Error));
                self.invalidate();
            }
        }
    }

    fn poll_import_job(&mut self) -> bool {
        let done = self.tools_import_job.as_ref().and_then(|job| match job.slot.lock() {
            Ok(mut guard) => guard.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        });
        let Some(result) = done else { return false };
        if let Some(job) = self.tools_import_job.take() {
            if let Some(join) = job.join {
                let _ = join.join();
            }
        }
        if self.tools_open {
            match result {
                Ok(doc) => {
                    let format = doc.format;
                    let encrypted = doc.encrypted;
                    match self.service.import_providers(doc.entries) {
                        Ok(counts) => {
                            let imported = counts.imported.to_string();
                            let skipped = counts.skipped.to_string();
                            let renamed = counts.renamed.to_string();
                            let params = [("imported", imported.as_str()), ("skipped", skipped.as_str()), ("renamed", renamed.as_str())];
                            let (message, tone) = if format == claude_export::ImportFormat::Json {
                                (tf("import.success.json", &params), Tone::Warning)
                            } else if encrypted {
                                (tf("import.success.encrypted", &params), Tone::Success)
                            } else {
                                (tf("import.success.plain_zip", &params), Tone::Warning)
                            };
                            self.tools_import_notice = Some((message, tone));
                        }
                        Err(err) => {
                            self.tools_import_notice = Some((self.import_error_text(err), Tone::Error));
                        }
                    }
                }
                Err(err) => {
                    self.tools_import_notice = Some((self.import_error_text(err), Tone::Error));
                }
            }
        }
        true
    }

    fn on_tools_export_focus_gained(&mut self) {
        if !self.tools_open {
            return;
        }
        let Some(field) = self.tools_export_native_focus() else { return };
        let vm = self.make_tools_vm();
        let g = tools_layout(self.client_w, self.client_h, &vm);
        let hit = if field == 0 { Hit::ToolsExportPath } else { Hit::ToolsExportPassword };
        if let Some(i) = g.focus_targets(&vm).iter().position(|(h, _)| *h == hit) {
            self.tools_focus = i;
        }
        self.tools_focus_visible = true;
        self.hover = None;
        self.pressed = None;
        self.invalidate();
    }

    /// Localize a coarse backend failure. No OS error text, path contents or password leak.
    fn export_error_text(&self, err: claude_export::ExportError) -> String {
        use claude_export::ExportError as E;
        match err {
            E::EmptyPath => t("export.error.empty_path").to_string(),
            E::InvalidPath => t("export.error.invalid_path").to_string(),
            E::TargetExists => {
                let name = claude_export::resolve_target_path(&self.tools_export_path)
                    .ok()
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .unwrap_or_default();
                tf("export.error.exists", &[("name", &name)])
            }
            E::PermissionDenied => t("export.error.permission").to_string(),
            E::CreateDirectory => t("export.error.create_dir").to_string(),
            E::Write => t("export.error.write").to_string(),
            E::Encode => t("export.error.encode").to_string(),
            E::Archive => t("export.error.archive").to_string(),
        }
    }

    /// Arm overwrite confirmation for a resolved existing target. The caller must already have
    /// checked that the path exists and that it is not a directory.
    fn arm_export_overwrite(&mut self, target: PathBuf) {
        let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.tools_export_armed = Some(target);
        self.tools_export_notice = Some((tf("export.confirm.overwrite", &[("name", &name)]), Tone::Warning));
    }

    /// After a real export to the untouched generated suggestion, offer the next timestamped
    /// default in the same folder. The completed result still names the archive just written.
    /// Explicitly typed or Save-dialog-chosen custom names are never rotated.
    fn rotate_export_default_after_success(&mut self, exported: &std::path::Path) {
        let Some(auto) = self.tools_export_auto_path.as_deref() else { return };
        let exported_text = exported.to_string_lossy();
        if auto != exported_text || self.tools_export_path != exported_text {
            return;
        }
        let Some(file_name) = exported.file_name().and_then(|name| name.to_str()) else { return };
        let Some(parent) = exported.parent() else { return };
        let next = parent.join(claude_export::next_default_archive_file_name(file_name));
        let next_text = next.to_string_lossy().into_owned();
        if next_text == exported_text {
            return;
        }
        self.tools_export_path = next_text.clone();
        self.tools_export_auto_path = Some(next_text.clone());
        if !self.h_export_path.is_null() {
            let wide = to_wide(&next_text);
            unsafe { SetWindowTextW(self.h_export_path, wide.as_ptr()); }
        }
    }

    /// Primary export action (button, Enter in an export field, or keyboard activation).
    /// First click on an existing file only arms confirmation; the second click overwrites.
    fn on_tools_export_submit(&mut self) {
        if !self.tools_open
            || self.tools_selected != 2
            || self.tools_export_mode != TransferMode::Export
            || self.tools_install.is_some()
            || self.transfer_busy()
            || self.modal.is_some()
            || self.tools_reader.is_some()
        {
            return;
        }
        self.sync_export_texts_from_controls();
        let provider_count = visible_providers(self.service.providers()).len();
        if provider_count == 0 {
            // The dynamic idle state already carries the empty-provider explanation.
            self.tools_export_armed = None;
            self.tools_export_notice = None;
            self.invalidate();
            return;
        }
        let target = match claude_export::resolve_target_path(&self.tools_export_path) {
            Ok(path) => path,
            Err(err) => {
                self.tools_export_armed = None;
                self.tools_export_notice = Some((self.export_error_text(err), Tone::Error));
                self.invalidate();
                return;
            }
        };
        // Freeze a generated or normalized destination into the draft. In particular, a raw
        // directory or trailing separator gets its timestamped name now, so overwrite checks
        // and the background write can never resolve to different seconds.
        let resolved_text = target.to_string_lossy().into_owned();
        if self.tools_export_path != resolved_text {
            self.tools_export_path = resolved_text.clone();
            if self.tools_export_auto_path.as_deref() != Some(self.tools_export_path.as_str()) {
                self.tools_export_auto_path = None;
            }
            if !self.h_export_path.is_null() {
                let wide = to_wide(&resolved_text);
                unsafe { SetWindowTextW(self.h_export_path, wide.as_ptr()); }
            }
        }
        let exists = match std::fs::symlink_metadata(&target) {
            Ok(meta) if meta.is_dir() => {
                self.tools_export_armed = None;
                self.tools_export_notice = Some((self.export_error_text(claude_export::ExportError::InvalidPath), Tone::Error));
                self.invalidate();
                return;
            }
            Ok(_) => true,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
            Err(err) => {
                let kind = if err.kind() == std::io::ErrorKind::PermissionDenied {
                    claude_export::ExportError::PermissionDenied
                } else {
                    claude_export::ExportError::Write
                };
                self.tools_export_armed = None;
                self.tools_export_notice = Some((self.export_error_text(kind), Tone::Error));
                self.invalidate();
                return;
            }
        };
        let armed_for_target = self.tools_export_armed.as_ref() == Some(&target);
        if exists && !armed_for_target {
            self.arm_export_overwrite(target);
            self.invalidate();
            return;
        }
        let overwrite = exists && armed_for_target;

        // Freeze the visible provider snapshot into the shared JSON format on this thread;
        // the worker only compresses/encrypts and writes. Both payload buffers are zeroized.
        let visible = visible_providers(self.service.providers());
        let json = match claude_export::encode_visible(&visible) {
            Ok(json) => json,
            Err(err) => {
                self.tools_export_armed = None;
                self.tools_export_notice = Some((self.export_error_text(err), Tone::Error));
                self.invalidate();
                return;
            }
        };
        let count = visible.len();
        drop(visible);
        let password = Zeroizing::new(self.tools_export_password.clone());
        let path_for_job = target.clone();
        let slot: Arc<Mutex<Option<Result<claude_export::ExportOutcome, claude_export::ExportError>>>> = Arc::new(Mutex::new(None));
        let s2 = slot.clone();
        let spawned = std::thread::Builder::new().name("claude-tools-export".to_string()).spawn(move || {
            let result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let encrypted = !password.is_empty();
                let archive = claude_export::build_archive(&json, if encrypted { Some(password.as_str()) } else { None })?;
                claude_export::write_atomic(&path_for_job, &archive, overwrite)?;
                Ok(claude_export::ExportOutcome { path: path_for_job.clone(), providers: count, encrypted })
            })) {
                Ok(result) => result,
                Err(_) => Err(claude_export::ExportError::Archive),
            };
            if let Ok(mut guard) = s2.lock() {
                *guard = Some(result);
            }
        });
        self.tools_export_armed = None;
        self.tools_export_notice = None;
        match spawned {
            Ok(join) => {
                self.tools_export_job = Some(ToolsSlotJob { slot, join: Some(join) });
                self.ensure_tools_timer();
                self.invalidate();
            }
            Err(_) => {
                self.tools_export_notice = Some((self.export_error_text(claude_export::ExportError::Archive), Tone::Error));
                self.invalidate();
            }
        }
    }

    fn poll_export_job(&mut self) -> bool {
        let done = self.tools_export_job.as_ref().and_then(|job| match job.slot.lock() {
            Ok(mut guard) => guard.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        });
        let Some(result) = done else { return false };
        if let Some(job) = self.tools_export_job.take() {
            if let Some(join) = job.join {
                let _ = join.join();
            }
        }
        if self.tools_open {
            match result {
                Ok(outcome) => {
                    // The chosen path is already visible in its field. The result names the
                    // archive file only, keeping the security note legible without clipping.
                    let name = outcome
                        .path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| outcome.path.to_string_lossy().into_owned());
                    let count = outcome.providers.to_string();
                    let message = if outcome.encrypted {
                        tf("export.success.encrypted", &[("count", &count), ("name", &name)])
                    } else {
                        tf("export.success.plain", &[("count", &count), ("name", &name)])
                    };
                    // Prepare the next suggestion before publishing this completion notice; the
                    // programmatic EN_CHANGE is a no-op because controller state already matches.
                    self.rotate_export_default_after_success(&outcome.path);
                    self.tools_export_armed = None;
                    // An unencrypted archive is still a completed export, but its result stays
                    // amber so the plaintext-key risk is visible after the click, not just before.
                    let tone = if outcome.encrypted { Tone::Success } else { Tone::Warning };
                    self.tools_export_notice = Some((message, tone));
                }
                Err(claude_export::ExportError::TargetExists) => {
                    // The target appeared after the pre-check: go through explicit confirmation.
                    match claude_export::resolve_target_path(&self.tools_export_path) {
                        Ok(target) => self.arm_export_overwrite(target),
                        Err(err) => self.tools_export_notice = Some((self.export_error_text(err), Tone::Error)),
                    }
                }
                Err(err) => {
                    self.tools_export_armed = None;
                    self.tools_export_notice = Some((self.export_error_text(err), Tone::Error));
                }
            }
        }
        true
    }

    fn make_export_vm(&self) -> ExportVm {
        if self.tools_export_mode == TransferMode::Import {
            return self.make_import_vm();
        }
        let count = visible_providers(self.service.providers()).len();
        let busy = self.tools_export_job.is_some();
        let password_set = !self.tools_export_password.is_empty();
        let armed = self.tools_export_armed.is_some();
        let (summary, summary_tone) = if busy {
            (t("export.summary.busy").to_string(), Tone::Info)
        } else if armed {
            (t("export.summary.confirm").to_string(), Tone::Warning)
        } else if let Some((_, Tone::Success)) = &self.tools_export_notice {
            (t("export.summary.success").to_string(), Tone::Success)
        } else if let Some((_, Tone::Error)) = &self.tools_export_notice {
            (t("export.summary.failed").to_string(), Tone::Error)
        } else if let Some((_, Tone::Warning)) = &self.tools_export_notice {
            // Only a completed plaintext export reaches here: overwrite confirmation was
            // already handled above by `armed`, and errors use Tone::Error.
            (t("export.summary.success").to_string(), Tone::Success)
        } else if count == 0 {
            (t("export.summary.empty").to_string(), Tone::Neutral)
        } else {
            (tf("export.summary.providers", &[("count", &count.to_string())]), Tone::Neutral)
        };
        let (message, message_tone) = if let Some((text, tone)) = &self.tools_export_notice {
            (text.clone(), *tone)
        } else if count == 0 {
            (t("export.notice.no_providers").to_string(), Tone::Warning)
        } else if busy {
            (t("export.notice.busy").to_string(), Tone::Info)
        } else if password_set {
            (t("export.notice.encrypted").to_string(), Tone::Success)
        } else {
            (t("export.notice.unencrypted").to_string(), Tone::Warning)
        };
        ExportVm {
            mode: TransferMode::Export,
            provider_count: count,
            password_set,
            busy,
            overwrite_armed: armed,
            can_export: count > 0 && !busy,
            summary,
            summary_tone,
            message,
            message_tone,
        }
    }

    /// Import direction of the same workspace. Import is additive and needs no providers to
    /// already exist; its idle summary is neutral until a result exists. A completed plaintext
    /// source (unencrypted ZIP or CLI JSON) reports success but keeps an amber security note.
    fn make_import_vm(&self) -> ExportVm {
        let busy = self.tools_import_job.is_some();
        let password_set = !self.tools_import_password.is_empty();
        let has_path = claude_export::resolve_import_path(&self.tools_import_path).is_ok();
        let (summary, summary_tone) = if busy {
            (t("import.summary.busy").to_string(), Tone::Info)
        } else if let Some((_, Tone::Error)) = &self.tools_import_notice {
            (t("import.summary.failed").to_string(), Tone::Error)
        } else if self.tools_import_notice.is_some() {
            (t("import.summary.success").to_string(), Tone::Success)
        } else {
            (t("import.summary.ready").to_string(), Tone::Neutral)
        };
        let (message, message_tone) = if let Some((text, tone)) = &self.tools_import_notice {
            (text.clone(), *tone)
        } else if busy {
            (t("import.notice.busy").to_string(), Tone::Info)
        } else if has_path {
            (t("import.notice.ready").to_string(), Tone::Info)
        } else {
            (t("import.notice.pick").to_string(), Tone::Neutral)
        };
        ExportVm {
            mode: TransferMode::Import,
            provider_count: visible_providers(self.service.providers()).len(),
            password_set,
            busy,
            overwrite_armed: false,
            can_export: has_path && !busy,
            summary,
            summary_tone,
            message,
            message_tone,
        }
    }

    fn on_tools_copy_path_clicked(&mut self) {
        if !self.tools_open || self.tools_install.is_some() {
            return;
        }
        let Some(path) = self.tools_status.as_ref().and_then(|s| s.primary()).filter(|p| p.healthy()).map(|p| p.binary_path.to_string_lossy().into_owned()) else {
            return;
        };
        if clipboard::copy_secret_text(self.hwnd, &path).is_ok() {
            self.tools_copied = true;
            unsafe {
                SetTimer(self.hwnd, TIMER_COPY_ID, COPY_MS as u32, None);
            }
            self.invalidate();
        }
    }

    fn poll_tools(&mut self) {
        let mut changed = false;

        // 1) Install result: only a fresh scan may turn this into the green installed state.
        let install_done = self.tools_install.as_ref().and_then(|job| match job.slot.lock() {
            Ok(mut g) => g.take(),
            Err(e) => e.into_inner().take(),
        });
        if let Some(result) = install_done {
            if let Some(job) = self.tools_install.take() {
                if let Some(join) = job.join {
                    let _ = join.join();
                }
            }
            match result {
                Ok(outcome) => {
                    self.tools_install_error = None;
                    self.tools_just_installed = !outcome.already_installed || outcome.path_added;
                    self.tools_path_added = outcome.path_added;
                    self.tools_status = None;
                    self.tools_release_result = None;
                    self.tools_scan_failed = false;
                    self.tools_focus = 0;
                    self.start_tools_scan();
                }
                Err(err) => {
                    self.tools_install_error = Some(err);
                    self.tools_just_installed = false;
                    self.tools_path_added = false;
                    self.tools_focus = 0;
                }
            }
            changed = true;
        }

        // 2) Local detection.
        let scan_done = self.tools_scan.as_ref().and_then(|job| match job.slot.lock() {
            Ok(mut g) => g.take(),
            Err(e) => e.into_inner().take(),
        });
        if let Some(result) = scan_done {
            if let Some(job) = self.tools_scan.take() {
                if let Some(join) = job.join {
                    let _ = join.join();
                }
            }
            match result {
                Ok(status) => {
                    let version = status.current_version().map(str::to_string);
                    self.tools_status = Some(status);
                    self.tools_scan_failed = false;
                    self.tools_focus = 0;
                    if self.tools_open && self.tools_install_error.is_none() && self.tools_release.is_none() {
                        if let Some(version) = version {
                            if self.tools_release_result.as_ref().is_none_or(|r| r.installed_version != version) {
                                self.tools_release_result = None;
                                self.start_tools_release(version);
                            }
                        }
                    }
                }
                Err(()) => {
                    self.tools_status = None;
                    self.tools_scan_failed = true;
                }
            }
            changed = true;
        }

        // 3) Default-channel release metadata (never changes the installation).
        let release_done = self.tools_release.as_ref().and_then(|job| match job.slot.lock() {
            Ok(mut g) => g.take(),
            Err(e) => e.into_inner().take(),
        });
        if let Some(result) = release_done {
            if let Some(job) = self.tools_release.take() {
                if let Some(join) = job.join {
                    let _ = join.join();
                }
            }
            if self.tools_open {
                self.tools_release_result = Some(result);
                changed = true;
            }
        }

        // 4) Model-config transfer results: export (success, confirmation or failure) and
        // import (decoded entries merged by the service, or a classified failure).
        if self.poll_export_job() {
            changed = true;
        }
        if self.poll_import_job() {
            changed = true;
        }

        if changed {
            self.update_anim_timer();
            self.invalidate();
        }
        self.stop_tools_timer_if_idle();
        self.try_finish_graceful_exit();
    }

    fn tools_update_unknown_detail(reason: claude_tools::ReleaseFailure) -> String {
        use claude_tools::ReleaseFailure as R;
        match reason {
            R::Timeout => t("tools.update.reason.timeout").to_string(),
            R::Network | R::Cancelled => t("tools.update.reason.network").to_string(),
            R::Http(status) => tf("tools.update.reason.http", &[("status", &status.to_string())]),
            R::InvalidResponse | R::TooLarge => t("tools.update.reason.invalid").to_string(),
        }
    }

    fn tools_install_failure_vm(err: &claude_tools::InstallError) -> ToolsFailureVm {
        use claude_tools::InstallErrorKind as K;
        let message = match &err.kind {
            K::UnsupportedPlatform => t("tools.unsupported.body").to_string(),
            K::ExistingInstallUnusable => t("tools.error.existing_unusable").to_string(),
            K::PowerShellMissing => t("tools.error.powershell_missing").to_string(),
            K::LaunchFailed => t("tools.error.launch_failed").to_string(),
            K::InstallerFailed(Some(code)) => tf("tools.error.installer_failed", &[("code", &code.to_string())]),
            K::InstallerFailed(None) => t("tools.error.installer_failed_unknown").to_string(),
            K::PathUpdateFailed => t("tools.error.path_update").to_string(),
            K::VerificationFailed => t("tools.error.verify").to_string(),
        };
        ToolsFailureVm { message, binary_path: None, retryable: err.retryable() }
    }

    fn make_tools_vm(&self) -> ToolsVm {
        let phase = if self.tools_install.is_some() {
            ToolsPhase::Installing
        } else if self.tools_status.is_none() {
            if self.tools_scan_failed {
                ToolsPhase::InstallFailed(ToolsFailureVm { message: t("tools.error.scan_failed").to_string(), binary_path: None, retryable: false })
            } else {
                ToolsPhase::Scanning
            }
        } else if let Some(err) = self.tools_install_error.as_ref() {
            ToolsPhase::InstallFailed(Self::tools_install_failure_vm(err))
        } else {
            let status = self.tools_status.as_ref().expect("status is Some in this branch");
            if !status.supported {
                ToolsPhase::Unsupported
            } else if let Some(primary) = status.primary() {
                if primary.healthy() {
                    let version = primary.version.clone().unwrap_or_default();
                    let source_label = match primary.source {
                        claude_tools::InstallSource::Native => t("tools.source.native"),
                        claude_tools::InstallSource::Npm => t("tools.source.npm"),
                        claude_tools::InstallSource::Other => t("tools.source.other"),
                    }.to_string();
                    let update = match self.tools_release_result.as_ref() {
                        Some(r) if r.installed_version == version => match &r.state {
                            claude_tools::ReleaseState::UpToDate => ToolsUpdateVm::UpToDate { latest: r.latest_version.clone().unwrap_or_default() },
                            claude_tools::ReleaseState::UpdateAvailable { latest } => ToolsUpdateVm::Available { latest: latest.clone() },
                            claude_tools::ReleaseState::Unknown { reason } => ToolsUpdateVm::Unknown { detail: Self::tools_update_unknown_detail(*reason) },
                        },
                        _ => ToolsUpdateVm::Checking,
                    };
                    let note = if !primary.on_path {
                        Some((t("tools.note.path_missing").to_string(), Tone::Warning))
                    } else if self.tools_just_installed {
                        let msg = if self.tools_path_added { t("tools.note.install_complete_path") } else { t("tools.note.install_complete") };
                        Some((msg.to_string(), Tone::Success))
                    } else if status.installations.len() > 1 {
                        Some((t("tools.note.multiple").to_string(), Tone::Info))
                    } else {
                        None
                    };
                    ToolsPhase::Installed(ToolsInstalledVm {
                        version,
                        binary_path: primary.binary_path.to_string_lossy().into_owned(),
                        source_label,
                        update,
                        note,
                        just_installed: self.tools_just_installed,
                        path_repair: primary.source == claude_tools::InstallSource::Native && !primary.on_path,
                    })
                } else {
                    let repairable = primary.source == claude_tools::InstallSource::Native;
                    ToolsPhase::Broken(ToolsFailureVm {
                        message: t(if repairable { "tools.error.broken_native" } else { "tools.error.broken" }).to_string(),
                        binary_path: Some(primary.binary_path.to_string_lossy().into_owned()),
                        // Only an incomplete official native install may be repaired by rerunning
                        // its installer. Broken npm/other installs are reported and left alone.
                        retryable: repairable,
                    })
                }
            } else {
                ToolsPhase::NotInstalled
            }
        };
        // Registered tools, in rail order. Future tools append their localized card here and
        // supply their own detail state; the geometry reveals the rail once this has 2+ entries.
        let injector_vm = self.make_injector_vm();
        let export_vm = self.make_export_vm();
        let catalog = vec![
            ToolCatalogItemVm {
                name: t("tools.name").to_string(),
                tagline: t("tools.tagline").to_string(),
                summary: tools_summary_label(&phase),
                tone: tools_phase_tone(&phase),
            },
            ToolCatalogItemVm {
                name: t("tools.inject.name").to_string(),
                tagline: t("tools.inject.tagline").to_string(),
                summary: injector_vm.summary.clone(),
                tone: injector_vm.summary_tone,
            },
            ToolCatalogItemVm {
                name: t("tools.export.name").to_string(),
                tagline: t("tools.export.tagline").to_string(),
                summary: export_vm.summary.clone(),
                tone: export_vm.summary_tone,
            },
        ];
        let selected = self.tools_selected.min(catalog.len().saturating_sub(1));
        let reader = self.tools_reader.as_ref().map(|r| {
            let mut copy = r.clone();
            copy.hover = self.tools_open.then_some(self.hover).flatten();
            copy.pressed = self.tools_open.then_some(self.pressed).flatten();
            copy
        });
        ToolsVm {
            catalog,
            selected,
            phase,
            injector: Some(injector_vm),
            export: Some(export_vm),
            reader,
            hover: self.tools_open.then_some(self.hover).flatten(),
            pressed: self.tools_open.then_some(self.pressed).flatten(),
            focus: (self.tools_open && self.tools_focus_visible).then_some(self.tools_focus),
            spin_angle: self.spin_angle,
            copied: self.tools_copied,
        }
    }

    fn clamp_tools_focus(&mut self) {
        if !self.tools_open {
            return;
        }
        let vm = self.make_tools_vm();
        let g = tools_layout(self.client_w, self.client_h, &vm);
        let n = g.focus_targets(&vm).len();
        if n == 0 {
            self.tools_focus = 0;
        } else {
            self.tools_focus = self.tools_focus.min(n - 1);
        }
    }

    fn tools_activate_focus(&mut self) {
        let vm = self.make_tools_vm();
        let g = tools_layout(self.client_w, self.client_h, &vm);
        if let Some(hit) = g.focused_hit(&vm) {
            self.perform_click(hit);
        }
    }

    /// Move the real keyboard focus to an export native EDIT when the logical Tools focus
    /// lands on one; every self-drawn target keeps focus on the parent window.
    fn focus_tools_target_for_key(&mut self, hit: Option<Hit>) {
        if self.hwnd.is_null() {
            return;
        }
        let edits = self.active_transfer_edits();
        let h = match hit {
            Some(Hit::ToolsExportPath) => edits[0],
            Some(Hit::ToolsExportPassword) => edits[1],
            _ => self.hwnd,
        };
        if !h.is_null() {
            unsafe { SetFocus(h); }
        }
    }

    fn set_tools_focus_index(&mut self, targets: &[(Hit, Rect)], next: usize) {
        if targets.is_empty() {
            return;
        }
        let next = next.min(targets.len() - 1);
        self.tools_focus = next;
        self.tools_focus_visible = true;
        self.hover = None;
        self.pressed = None;
        self.focus_tools_target_for_key(targets.get(next).map(|(hit, _)| *hit));
        self.invalidate();
    }

    fn cycle_tools_focus(&mut self, delta: i32) {
        let vm = self.make_tools_vm();
        let g = tools_layout(self.client_w, self.client_h, &vm);
        let targets = g.focus_targets(&vm);
        if targets.is_empty() {
            return;
        }
        let cur = self.tools_focus.min(targets.len() - 1) as i32;
        let next = (cur + delta).rem_euclid(targets.len() as i32) as usize;
        self.set_tools_focus_index(&targets, next);
    }

    // -----------------------------------------------------------------------
    // 数据刷新
    // -----------------------------------------------------------------------

    fn refresh_all(&mut self) {
        let vis_ids: Vec<u64> = visible_providers(self.service.providers())
            .iter()
            .map(|p| p.id)
            .collect();
        if self.selected_provider.map_or(true, |id| !vis_ids.contains(&id)) {
            self.selected_provider = vis_ids.first().copied();
            self.selected_model = None;
        }
        let models: Vec<String> = self
            .selected_provider
            .and_then(|id| self.service.provider(id))
            .map(|p| p.models.clone())
            .unwrap_or_default();
        if self.selected_model.as_ref().map_or(true, |m| !models.contains(m)) {
            self.selected_model = models.first().cloned();
        }
        self.prov_scroll =
            clamp_list_scroll(self.prov_scroll, vis_ids.len(), PROVIDER_ROW_H, PROVIDER_LIST_MIN_H);
        self.model_scroll =
            clamp_list_scroll(self.model_scroll, models.len(), MODEL_ROW_H, MODEL_LIST_MIN_H);
        self.insp = self.service.inspect_claude();
    }

    fn hero_warning(&self) -> Option<String> {
        if self.service.pending() {
            Some(t("hero.warning.pending").to_string())
        } else if let Some(err) = &self.insp.error {
            Some(tf("hero.warning.read_failed", &[("err", err.trim())]))
        } else if self.insp.detected.is_none() {
            Some(if !self.insp.exists {
                t("hero.warning.no_config").to_string()
            } else {
                t("hero.warning.invalid_config").to_string()
            })
        } else {
            None
        }
    }

    // -----------------------------------------------------------------------
    // 视图模型
    // -----------------------------------------------------------------------

    fn main_vm_hover(&self) -> (Option<Hit>, Option<Hit>) {
        if self.page == PAGE_MAIN {
            // 标题条按钮的悬停/按下由 view_caption 自己消费，不能影响主界面内容的高亮。
            (
                self.hover.filter(|h| !h.is_caption()),
                self.pressed.filter(|h| !h.is_caption()),
            )
        } else {
            let h = if matches!(self.hover, Some(Hit::Refresh)) { self.hover } else { None };
            let p = if matches!(self.pressed, Some(Hit::Refresh)) { self.pressed } else { None };
            (h, p)
        }
    }

    fn make_main_vm(&self) -> MainVm {
        let vis: Vec<&Provider> = visible_providers(self.service.providers());
        let sel_idx = self
            .selected_provider
            .and_then(|id| vis.iter().position(|p| p.id == id));
        let active_id = current_provider_id(
            &self.insp,
            &vis,
            self.service.last_record().map(|r| r.provider_id),
        );
        let providers: Vec<ProviderRowVm> = vis
            .iter()
            .map(|p| {
                let initial = p
                    .name
                    .chars()
                    .next()
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_else(|| "?".to_string());
                ProviderRowVm {
                    name: p.name.clone(),
                    initial,
                    meta: tnf("provider.models_count", p.models.len(), &[]),
                    current: active_id == Some(p.id),
                }
            })
            .collect();
        let models: Vec<String> = sel_idx.map(|i| vis[i].models.clone()).unwrap_or_default();
        let model_idx = self
            .selected_model
            .as_ref()
            .and_then(|m| models.iter().position(|x| x == m));
        let details = sel_idx.map(|i| {
            let p = vis[i];
            DetailsVm {
                name: p.name.clone(),
                id_text: p.id.to_string(),
                base_url: p.base_url.clone(),
                messages_endpoint: p.messages_endpoint(),
                auth_label: auth_label_text(p.auth).to_string(),
                masked_key: if self.mask_keys { p.masked_key() } else { p.api_key.clone() },
                models_url: p
                    .models_url
                    .as_deref()
                    .filter(|u| !u.is_empty())
                    .map(str::to_string),
                model_count: p.models.len(),
            }
        });

        let detected = self.insp.detected.as_ref();
        let raw_base = detected.and_then(|d| d.base_url.as_deref()).filter(|x| !x.is_empty());
        let raw_auth = detected_auth_value(
            detected.and_then(|d| d.auth_token.as_deref()),
            detected.and_then(|d| d.api_key.as_deref()),
        );
        let auth_text = display_auth_value(
            detected.and_then(|d| d.auth_token.as_deref()),
            detected.and_then(|d| d.api_key.as_deref()),
            self.mask_keys,
        );
        let hero = HeroVm {
            model: detected
                .and_then(|d| d.primary_model.clone())
                .filter(|x| !x.is_empty())
                .unwrap_or_else(|| t("value.unset").to_string()),
            base_url: raw_base.unwrap_or(t("value.unset")).to_string(),
            auth_text,
            can_copy_base: raw_base.is_some(),
            can_copy_key: raw_auth.is_some(),
            copied: self.hero_copied,
            slots: detected
                .map(|d| {
                    d.slot_models
                        .iter()
                        .map(|s| (s.key.to_ascii_lowercase(), s.value.clone()))
                        .collect()
                })
                .unwrap_or_default(),
            warning: self.hero_warning(),
        };

        let (check_text, check_tone) = self.check_line();
        let last_text = match self.service.last_record() {
            Some(r) => tf(
                "status.last_switch",
                &[
                    ("provider", &r.provider_name),
                    ("model", &r.model),
                    ("time", &r.created_at),
                ],
            ),
            None => t("status.last_switch_none").to_string(),
        };

        let checking = self.check.is_some();
        let has_provider = self.selected_provider.is_some();
        let has_model = self.selected_model.is_some();
        // 后台写入期间锁定所有会改动配置/供应商库的入口与刷新，避免和服务线程抢写；
        // 绿色成功态只禁用「应用」按钮本身，其他操作触发时会主动收起成功提示。
        let applying = self.apply_in_flight.is_some();
        let success = self.apply_success_until.is_some();
        let en = EnabledVm {
            settings: !applying,
            tools: !applying && !checking,
            refresh: !applying,
            add: !checking && !applying,
            edit: has_provider && !checking && !applying,
            delete: has_provider && !checking && !applying,
            undo: self.service.last_record().is_some() && !applying,
            test: if checking { true } else { has_provider && has_model && !applying },
            apply: has_provider && has_model && !checking && !applying && !success,
            check_cancel: checking,
            auth: false,
            fetch: false,
            copy: false,
            save: false,
            cancel: false,
        };
        let (hover, pressed) = self.main_vm_hover();
        let apply_view = if let Some(run) = self.apply_in_flight.as_ref() {
            let elapsed = Instant::now().saturating_duration_since(run.started).as_secs_f32();
            ApplyVisual::Running {
                progress: run.shown.clamp(0.0, 1.0),
                sheen: (elapsed / APPLY_SHEEN_PERIOD_S).rem_euclid(1.0),
            }
        } else if success {
            ApplyVisual::Success
        } else {
            ApplyVisual::Idle
        };

        MainVm {
            last_text,
            check_text,
            check_tone,
            providers,
            provider_count_text: tnf("main.providers_count", vis.len(), &[]),
            models,
            model_count_text: tnf("provider.models_count", model_idx_count(self), &[]),
            selected_provider: sel_idx,
            selected_model: model_idx,
            details,
            hero,
            checking,
            check_cancelling: self.check.as_ref().map_or(false, |i| i.cancel.load(Ordering::Relaxed)),
            fetching: self.fetch.is_some(),
            applying,
            apply_view,
            enabled: en,
            prov_scroll: self.prov_scroll,
            model_scroll: self.model_scroll,
            hover,
            pressed,
            focus: if self.page == PAGE_MAIN { self.focus } else { None },
            spin_angle: self.spin_angle,
        }
    }

    fn make_editor_vm(&self) -> EditorVm {
        let checking = self.check.is_some();
        let fetching = self.fetch.is_some();
        let busy = checking || fetching;
        let editing = self.editing_id.is_some();
        let en = EnabledVm {
            settings: false,
            tools: false,
            refresh: true,
            add: false,
            edit: false,
            delete: false,
            undo: false,
            test: false,
            apply: false,
            check_cancel: false,
            auth: !busy,
            fetch: fetching || !checking,
            copy: editing,
            save: !busy,
            cancel: !fetching && !checking,
        };
        // 模板只用于新增草稿；编辑已保存的供应商时不显示、也不沿用任何模板状态。
        let selected_template = if editing {
            None
        } else {
            self.tpl_applied.and_then(|i| templates::all().get(i))
        };
        let suggested_models_label = if self.tpl_fallback_available {
            selected_template
                .filter(|tpl| !tpl.fallback_models.is_empty())
                .map(|tpl| {
                    let n = tpl.fallback_models.len().to_string();
                    tf("editor.use_suggested_models", &[("n", n.as_str())])
                })
        } else {
            None
        };
        EditorVm {
            title: self.edit_title.clone(),
            auth_index: self.auth_index,
            key_hint: self.key_hint.clone(),
            copied: self.copied,
            catalog: self.make_catalog_vm(),
            fetch_label: self.fetch_label(),
            fetching,
            fetch_cancelling: self.fetch_cancelling(),
            fetch_status: self.fetch_status.clone(),
            fetch_tone: self.fetch_tone,
            fetch_caption: fetch_caption(
                editing,
                &read_edit(self.h_models_url),
                &read_edit(self.h_url),
            ),
            suggested_models_label,
            edit_error: self.edit_error.clone(),
            template_label: selected_template
                .map(|tpl| tpl.name.to_string())
                .unwrap_or_default(),
            template_selected: self.tpl_applied.filter(|_| selected_template.is_some()),
            template_open: self.tpl_menu_open && !editing && !busy,
            template_enabled: !editing && !busy,
            editing,
            enabled: en,
            hover: if self.page == PAGE_EDIT { self.hover } else { None },
            pressed: if self.page == PAGE_EDIT { self.pressed } else { None },
            focus: if self.page == PAGE_EDIT { self.focus } else { None },
            spin_angle: self.spin_angle,
        }
    }

    // -----------------------------------------------------------------------
    // 几何与子窗口
    // -----------------------------------------------------------------------

    fn compute_geometries(&mut self) {
        let (w, h) = (self.client_w, self.client_h);
        if w < 50.0 || h < 50.0 {
            return;
        }
        if self.page == PAGE_MAIN {
            let vm = self.make_main_vm();
            let mut g = MainGeometry::new(w, h, &vm, self.main_scroll);
            if g.scroll != self.main_scroll {
                self.main_scroll = g.scroll;
            }
            if self.main_scroll == 0.0 {
                g = MainGeometry::new(w, h, &vm, 0.0);
            }
            // 列表视口随窗口高度变化：用几何最终裁剪后的滚动量回写状态，避免残留越界偏移。
            if g.prov_scroll != self.prov_scroll {
                self.prov_scroll = g.prov_scroll;
            }
            if g.model_scroll != self.model_scroll {
                self.model_scroll = g.model_scroll;
            }
            self.main_geo = Some(g);
            self.edit_geo = None;
        } else {
            let evm = self.make_editor_vm();
            let g = EditorGeometry::new(w, h, &evm, self.edit_scroll);
            if g.scroll != self.edit_scroll {
                self.edit_scroll = g.scroll;
            }
            if let (Some(cg), Some(st)) = (g.catalog.as_ref(), self.catalog.as_mut()) {
                st.scroll = cg.scroll;
            }
            self.edit_geo = Some(g);
            // 编辑页在常规窗口 edit_scroll 始终为 0；仅受工作区限制的矮视口保留整页滚动偏移。
            let mvm = self.make_main_vm();
            let mut mg = MainGeometry::new(w, h, &mvm, 0.0);
            if self.edit_scroll != 0.0 {
                mg.shift(-self.edit_scroll);
            }
            self.main_geo = Some(mg);
        }
    }

    /// 把 5 个原生 EDIT 摆到编辑页自绘输入框底板上（含滚动裁剪、模态时隐藏、拉取时禁用）。
    fn sync_children(&mut self) {
        let hwnds = edits_of(self);
        let w = self.client_w;
        let h = self.client_h;
        let checking = self.check.is_some();
        let fetching = self.fetch.is_some();
        let editable = self.page == PAGE_EDIT && !checking && !fetching;
        // A fetched catalog is self-painted in the model field; the native multiline EDIT is
        // shown only in Edit-as-text mode (or when no fetched catalog exists).
        let catalog_visual = self.edit_geo.as_ref().is_some_and(|g| g.catalog.is_some())
            && self.catalog.as_ref().is_some_and(|c| !c.text_mode);
        let show_page = self.page == PAGE_EDIT
            && self.modal.is_none()
            && !self.lang_menu_open
            && !self.tpl_menu_open
            && self.edit_geo.is_some();

        let mut desired: Vec<(bool, i32, i32, i32, i32, bool)> = Vec::with_capacity(5);
        if show_page {
            let g = self.edit_geo.as_ref().unwrap();
            // No in-client toolbar: native edits may use the full client height and are only
            // clipped by the real viewport when the editor itself scrolls in a short window.
            let clip = Rect::new(0.0, 0.0, w, h.max(0.0));
            let rects = [g.name, g.url, g.models_url, g.key, g.models];
            for (i, r) in rects.iter().enumerate() {
                if i == 4 && catalog_visual {
                    desired.push((false, 0, 0, 0, 0, false));
                    continue;
                }
                let field = native_edit_rect(i, *r);
                let x0 = field.x.max(clip.x);
                let y0 = field.y.max(clip.y);
                let x1 = field.right().min(clip.right());
                let y1 = field.bottom().min(clip.bottom());
                if x1 - x0 < 6.0 || y1 - y0 < 6.0 {
                    desired.push((false, 0, 0, 0, 0, false));
                    continue;
                }
                let clipped = (x0 - field.x).abs() > 0.01
                    || (y0 - field.y).abs() > 0.01
                    || (x1 - field.right()).abs() > 0.01
                    || (y1 - field.bottom()).abs() > 0.01;
                let dx = (x0 * self.scale).floor() as i32;
                let dy = (y0 * self.scale).floor() as i32;
                let dr = (x1 * self.scale).ceil() as i32;
                let db = (y1 * self.scale).ceil() as i32;
                desired.push((true, dx, dy, (dr - dx).max(1), (db - dy).max(1), clipped));
            }
        } else {
            for _ in 0..5 {
                desired.push((false, 0, 0, 0, 0, false));
            }
        }

        for i in 0..5 {
            let hwnd = hwnds[i];
            if hwnd.is_null() {
                continue;
            }
            let (show, x, y, cw, ch, clipped) = desired[i];
            let en = editable && show;
            if self.child_enabled[i] != en {
                unsafe {
                    EnableWindow(hwnd, en as i32);
                }
                self.child_enabled[i] = en;
            }
            let rect = (x, y, cw, ch);
            let size_changed = self.child_rect[i] != rect;
            if show {
                if !self.child_shown[i] || size_changed {
                    unsafe {
                        SetWindowPos(
                            hwnd,
                            null_mut(),
                            x,
                            y,
                            cw,
                            ch,
                            SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        );
                    }
                    self.child_shown[i] = true;
                    self.child_rect[i] = rect;
                }
                if clipped != self.child_clipped[i] || (clipped && size_changed) {
                    unsafe {
                        if clipped {
                            let rgn = CreateRectRgn(0, 0, cw, ch);
                            SetWindowRgn(hwnd, rgn, 1);
                        } else {
                            SetWindowRgn(hwnd, null_mut(), 1);
                        }
                    }
                }
                self.child_clipped[i] = clipped;
            } else if self.child_shown[i] {
                unsafe {
                    ShowWindow(hwnd, SW_HIDE);
                }
                self.child_shown[i] = false;
                self.child_rect[i] = (0, 0, 0, 0);
                self.child_clipped[i] = false;
            }
        }

        // Raw settings preview: a real read-only multiline EDIT overlays only the painted text
        // viewport while the reader is open with non-empty, successfully read content. It is
        // hidden for errors/empty files (Canvas draws those messages) and whenever Tools closes.
        if !self.h_reader.is_null() {
            let desired_reader = self.tools_reader.as_ref().and_then(|reader| {
                (reader.native_text && reader.load_error.is_none() && !reader.text.is_empty())
                    .then(|| reader_child_device_rect(&settings_reader_layout(self.client_w, self.client_h, reader), self.scale))
            });
            match desired_reader {
                Some(rect) => {
                    if !self.reader_shown || self.reader_rect != rect {
                        unsafe {
                            SetWindowPos(
                                self.h_reader,
                                null_mut(),
                                rect.0,
                                rect.1,
                                rect.2,
                                rect.3,
                                SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                            );
                        }
                        self.reader_shown = true;
                        self.reader_rect = rect;
                    }
                }
                None if self.reader_shown => {
                    unsafe {
                        ShowWindow(self.h_reader, SW_HIDE);
                    }
                    self.reader_shown = false;
                    self.reader_rect = (0, 0, 0, 0);
                }
                None => {}
            }
        }

        // 占位符覆盖层仅剩多行模型文本域的示例（Key 的浮动占位已移除）。
        // 与对应 EDIT 同一像素矩形；仅当该 EDIT 文本为空时显示。
        let overlays = [(1usize, self.h_models_ph, self.h_models, 4usize)];
        for (j, ph, edit, idx) in overlays {
            if ph.is_null() || edit.is_null() {
                continue;
            }
            let (show, x, y, cw, ch, _) = desired[idx];
            let empty = unsafe { GetWindowTextLengthW(edit) } == 0;
            let visible = placeholder_visible(show, editable, empty);
            if visible {
                let rect = (x, y, cw, ch);
                if !self.ph_shown[j] || self.ph_rect[j] != rect {
                    unsafe {
                        // 不带 SWP_NOZORDER：把覆盖层提到兄弟窗口最上（EDIT 之上）；
                        // 覆盖层为 WS_EX_TRANSPARENT：鼠标命中测试跳过它，点击会落到
                        // 下方 EDIT（改为聚焦）或父窗口。
                        SetWindowPos(
                            ph,
                            null_mut(),
                            x,
                            y,
                            cw,
                            ch,
                            SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        );
                    }
                    self.ph_rect[j] = rect;
                    self.ph_shown[j] = true;
                }
                let clipped = self.child_clipped[idx];
                if clipped != self.ph_clipped[j] {
                    unsafe {
                        if clipped {
                            let rgn = CreateRectRgn(0, 0, cw, ch);
                            SetWindowRgn(ph, rgn, 1);
                        } else {
                            SetWindowRgn(ph, null_mut(), 1);
                        }
                    }
                    self.ph_clipped[j] = clipped;
                }
            } else if self.ph_shown[j] {
                unsafe {
                    ShowWindow(ph, SW_HIDE);
                }
                self.ph_shown[j] = false;
            }
            let _ = (y, ch);
        }
        self.sync_proxy_children();
        self.sync_export_children();
    }

    /// Place the active direction's path and password EDIT children over their painted chassis
    /// only while the transfer workspace is active, uncovered and visible. The inactive pair is
    /// always hidden. During a transfer the active pair stays visible but disabled so the
    /// chosen path and masked password can still be read.
    fn sync_export_children(&mut self) {
        let hwnds = self.export_edits_of();
        if hwnds.iter().all(|h| h.is_null()) {
            return;
        }
        let show = self.tools_open
            && self.page == PAGE_MAIN
            && self.modal.is_none()
            && self.test_result.is_none()
            && !self.lang_menu_open
            && !self.tpl_menu_open
            && self.tools_reader.is_none()
            && self.client_w > 0.0
            && self.client_h > 0.0;
        let mut rects = [Rect::default(); 2];
        let mut visible = show;
        let mut editable = show;
        let mut active_pair = 0usize; // index into hwnds: 0 = export pair, 2 = import pair
        if show {
            let vm = self.make_tools_vm();
            if vm.active_index() == 2 {
                let g = tools_layout(self.client_w, self.client_h, &vm);
                if let Some(eg) = g.export.as_ref() {
                    if vm.export.as_ref().is_some_and(|e| e.mode == TransferMode::Import) {
                        active_pair = 2;
                    }
                    rects = [eg.path_input, eg.password_input];
                    editable = vm.export.as_ref().is_some_and(|e| !e.busy);
                } else {
                    visible = false;
                    editable = false;
                }
            } else {
                visible = false;
                editable = false;
            }
        }
        for i in 0..4 {
            let hwnd = hwnds[i];
            if hwnd.is_null() {
                continue;
            }
            let visible = visible && i / 2 == active_pair / 2;
            let want_enabled = visible && editable;
            if self.export_child_enabled[i] != want_enabled {
                unsafe { EnableWindow(hwnd, want_enabled as i32); }
                self.export_child_enabled[i] = want_enabled;
            }
            if visible {
                let r = native_edit_rect(0, rects[i % 2]);
                let x = (r.x * self.scale).round() as i32;
                let y = (r.y * self.scale).round() as i32;
                let cw = (r.w * self.scale).round().max(1.0) as i32;
                let ch = (r.h * self.scale).round().max(1.0) as i32;
                let rect = (x, y, cw, ch);
                if !self.export_child_shown[i] || self.export_child_rect[i] != rect {
                    unsafe {
                        SetWindowPos(hwnd, null_mut(), x, y, cw, ch, SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                    }
                    self.export_child_rect[i] = rect;
                    self.export_child_shown[i] = true;
                }
            } else if self.export_child_shown[i] {
                unsafe { ShowWindow(hwnd, SW_HIDE); }
                self.export_child_shown[i] = false;
                self.export_child_rect[i] = (0, 0, 0, 0);
            }
        }
    }

    /// Place the four proxy EDIT children over their painted chassis only while Settings is on
    /// top and the proxy detail area is expanded. Switching the proxy off or closing Settings,
    /// opening the language popup, or leaving the main page hides them so they can never
    /// float above another surface or leave an empty editable control behind after collapse.
    fn sync_proxy_children(&mut self) {
        let hwnds = proxy_edits_of(self);
        if hwnds.iter().all(|h| h.is_null()) {
            return;
        }
        let show = self.settings_open
            && self.page == PAGE_MAIN
            && self.proxy.enabled
            && self.modal.is_none()
            && self.test_result.is_none()
            && !self.lang_menu_open
            && !self.tpl_menu_open
            && self.client_w > 0.0
            && self.client_h > 0.0;
        let enabled = show;
        let g = settings_layout(self.client_w, self.client_h, self.proxy.enabled);
        let rects = [g.proxy_host, g.proxy_port, g.proxy_username, g.proxy_password];
        for i in 0..4 {
            let hwnd = hwnds[i];
            if hwnd.is_null() {
                continue;
            }
            let want_enabled = enabled;
            if self.proxy_child_enabled[i] != want_enabled {
                unsafe { EnableWindow(hwnd, want_enabled as i32); }
                self.proxy_child_enabled[i] = want_enabled;
            }
            if show {
                let r = native_edit_rect(0, rects[i]);
                let x = (r.x * self.scale).round() as i32;
                let y = (r.y * self.scale).round() as i32;
                let cw = (r.w * self.scale).round().max(1.0) as i32;
                let ch = (r.h * self.scale).round().max(1.0) as i32;
                let rect = (x, y, cw, ch);
                if !self.proxy_child_shown[i] || self.proxy_child_rect[i] != rect {
                    unsafe {
                        SetWindowPos(hwnd, null_mut(), x, y, cw, ch, SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                    }
                    self.proxy_child_rect[i] = rect;
                    self.proxy_child_shown[i] = true;
                }
            } else if self.proxy_child_shown[i] {
                unsafe { ShowWindow(hwnd, SW_HIDE); }
                self.proxy_child_shown[i] = false;
                self.proxy_child_rect[i] = (0, 0, 0, 0);
            }
        }
    }

    fn edit_hwnd(&self, id: usize) -> HWND {
        match id {
            ID_EDIT_NAME => self.h_name,
            ID_EDIT_URL => self.h_url,
            ID_EDIT_MODELS_URL => self.h_models_url,
            ID_EDIT_KEY => self.h_key,
            ID_EDIT_MODELS => self.h_models,
            _ => null_mut(),
        }
    }

    // -----------------------------------------------------------------------
    // 绘制
    // -----------------------------------------------------------------------

    fn render_frame(&mut self, c: &mut Canvas) {
        let (w, h) = c.logical_size();
        if (w - self.client_w).abs() > 0.01 || (h - self.client_h).abs() > 0.01 {
            self.client_w = w;
            self.client_h = h;
        }
        // 几何始终从当前原生客户区逻辑尺寸重算；DWM 负责客户区之外的框架。
        self.compute_geometries();
        // 不透明暖白底：标准窗口表面由 DWM 合成，不再截取/伪造桌面霜面。
        c.clear(BG);
        if self.client_w < 50.0 || self.client_h < 50.0 {
            return;
        }
        if self.page == PAGE_MAIN {
            let vm = self.make_main_vm();
            let Some(g) = self.main_geo.clone() else { return };
            view_main::paint_main(c, &vm, &g);
        } else {
            let evm = self.make_editor_vm();
            let Some(eg) = self.edit_geo.clone() else { return };
            view_editor::paint_editor(c, &evm, &eg);
            // 模板下拉画在自绘表单之上（打开期间原生 EDIT 由 sync_children 隐藏，
            // 不会盖住弹层；toast/modal 随后绘制，仍在弹层之上）。
            if self.tpl_menu_open {
                let layout = view_editor::template_menu_layout(
                    eg.tpl_select,
                    w,
                    h,
                    self.tpl_menu_scroll,
                );
                self.tpl_menu_scroll = layout.scroll;
                let hover = match self.hover {
                    Some(Hit::TemplateItem(i)) => Some(i),
                    _ => None,
                };
                let pressed = match self.pressed {
                    Some(Hit::TemplateItem(i)) => Some(i),
                    _ => None,
                };
                view_editor::paint_template_menu(
                    c,
                    &layout,
                    hover,
                    hover.or(Some(self.tpl_menu_focus)),
                    pressed,
                    evm.template_selected,
                );
            }
        }

        // Context menu above page content, below modal surfaces and notifications.
        if let Some((ax, ay)) = self.ctx_menu {
            if self.page == PAGE_MAIN && self.modal.is_none() && !self.settings_open && !self.tools_open && self.test_result.is_none() {
                let mvm = self.make_main_vm();
                let cg = context_menu_layout(ax, ay, w, h, t("menu.test_model"));
                view_settings::paint_context_menu(c, &cg, mvm.hover == Some(Hit::ContextTest), mvm.pressed == Some(Hit::ContextTest));
            }
        }

        // toast（页面上方）：与命中测试共用同一实时布局，不在 WM_PAINT 里缓存坐标。
        if let Some(t) = self.toast.as_ref() {
            let (tr, close) = self.toast_rects_for(&t.vm);
            view_overlay::paint_toast(c, &t.vm, tr, close, self.toast_hover_close);
        }

        // Settings is a centred modal over the main page; it replaces the retired toolbar.
        if self.settings_open {
            let vm = self.make_settings_vm();
            let g = settings_layout(w, h, self.proxy.enabled);
            view_settings::paint_settings(c, &vm, &g, w, h);
        }

        // Tools panel (Claude Code installer/status), mutually exclusive with Settings.
        if self.tools_open {
            let vm = self.make_tools_vm();
            let g = tools_layout(w, h, &vm);
            view_tools::paint_tools(c, &vm, &g, w, h);
            if let Some(reader) = vm.reader.as_ref() {
                let rg = settings_reader_layout(w, h, reader);
                view_tools::paint_reader(c, &vm, reader, &rg, w, h);
            }
        }

        // Generic confirmation/error modal, painted above Settings/Tools so its buttons remain
        // visible and clickable while the injector (or any other tool) is open.
        if let Some(m) = self.modal.as_ref() {
            let g = modal_layout(w, h, &m.vm);
            view_overlay::paint_modal_dim(c, w, h);
            view_overlay::paint_modal(c, &m.vm, &g, m.hover, m.pressed);
        }

        // Connection-test result (raw upstream HTTP response). Topmost modal.
        if let Some(vm) = self.test_result.as_ref() {
            let g = test_result_layout(w, h, vm, self.test_raw_scroll);
            self.test_raw_scroll = g.scroll;
            view_settings::paint_test_result(c, vm, &g, w, h);
        }

        // Language list is painted above the settings dialog, anchored to its selector.
        if self.lang_menu_open && self.settings_open {
            if let Some(menu) = self.lang_menu_layout() {
                let hover = match self.hover { Some(Hit::LanguageItem(i)) => Some(i), _ => None };
                view_caption::paint_language_menu(c, &menu, i18n::current_lang(), hover, Some(self.lang_menu_focus));
            }
        }
        // 刷新按钮归主界面 Hero eyebrow 行；编辑页没有该 Hero，因此也不出现刷新入口。
        self.sync_children();
    }

    // -----------------------------------------------------------------------
    // 命中测试
    // -----------------------------------------------------------------------

    fn caption_hit(&self, _x: f32, _y: f32) -> Option<Hit> {
        // The in-client toolbar is retired; its controls live in the settings dialog.
        None
    }

    fn lang_menu_layout(&self) -> Option<i18n::LanguageMenuLayout> {
        if !self.settings_open { return None; }
        let g = settings_layout(self.client_w, self.client_h, self.proxy.enabled);
        let r = g.language_select;
        Some(i18n::language_menu_layout(self.client_w, self.client_h, i18n::RectF::new(r.x, r.y, r.w, r.h)))
    }

    fn lang_menu_item_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.lang_menu_open { return None; }
        self.lang_menu_layout()?.item_at(x, y)
    }

    fn open_lang_menu(&mut self) {
        if !self.settings_open { return; }
        self.lang_menu_open = true;
        self.lang_menu_focus = i18n::current_lang().index();
        self.hover = Some(Hit::SettingsLanguage);
        // The page and scrim underneath are unchanged; refresh only the overlay baseline.
        self.invalidate_overlay_only();
    }

    fn close_lang_menu(&mut self) {
        if !self.lang_menu_open {
            return;
        }
        self.lang_menu_open = false;
        if matches!(self.hover, Some(Hit::LanguageItem(_))) {
            self.hover = None;
        }
        self.sync_children();
        self.invalidate_overlay_only();
    }

    fn toggle_lang_menu(&mut self) {
        if self.lang_menu_open {
            self.close_lang_menu();
        } else {
            self.open_lang_menu();
        }
    }

    fn persist_prefs(&self) {
        let path = i18n::prefs_path_for_vault(self.service.vault_path());
        let prefs = i18n::UiPrefs {
            mask_keys: self.mask_keys,
            autostart_default_applied: self.autostart_default_applied,
            minimize_to_tray: self.minimize_to_tray,
            auto_update_check: self.auto_update_check,
            skipped_update_version: self.skipped_update_version.clone(),
        };
        let _ = i18n::save_prefs(&path, i18n::current_lang(), &prefs);
    }

    /// Toggle the subordinate "minimize to tray on start" preference. It is inert while
    /// autostart is off: the greyed switch neither animates nor changes its stored choice.
    fn toggle_minimize_to_tray(&mut self) {
        if !self.autostart_on {
            return;
        }
        let now = Instant::now();
        let from = self.toggle_fraction(ToggleKind::Tray, now);
        self.minimize_to_tray = !self.minimize_to_tray;
        self.animate_toggle(ToggleKind::Tray, from, self.minimize_to_tray, now);
        self.persist_prefs();
        self.repaint_after_toggle_changed(ToggleKind::Tray);
    }

    /// Startup: keep a registered path pointed at this exe. Autostart is opt-in: never create
    /// a Run entry here. The installer task or the Settings toggle is the only writer that
    /// turns it on, while an existing Run entry (including one written by the installer), an
    /// enabled state, or a Windows Task Manager disable record is preserved untouched. The
    /// live on/off state is always read back from the registry; the legacy prefs marker only
    /// records that startup reconciliation has settled and never mirrors registry state.
    fn init_autostart(&mut self) {
        let _ = autostart::sync_current_exe();
        let status = autostart::status();
        match startup_registration_action(self.autostart_default_applied, status.as_ref().ok()) {
            StartupRegistrationAction::AlreadySettled => {}
            StartupRegistrationAction::KeepRegistryState => {
                self.autostart_default_applied = true;
                self.persist_prefs();
            }
            StartupRegistrationAction::RetryLater => {}
        }
        self.autostart_on = status.map(|s| s.enabled).unwrap_or(false);
    }

    /// 从注册表重新读取「系统登录时是否会启动」，返回是否与当前绘制状态不同。
    fn refresh_autostart_state(&mut self) -> bool {
        // Test mode never reads or writes the real HKCU Run entry.
        if self.test_mode {
            return false;
        }
        // Headless fixtures have no window and no registry access; they set `autostart_on`
        // explicitly. Only a live controller reads the real startup entry back.
        if self.hwnd.is_null() {
            return false;
        }
        let on = autostart::status().map(|s| s.enabled).unwrap_or(false);
        let changed = on != self.autostart_on;
        self.autostart_on = on;
        changed
    }

    /// 标题条上的开机自启开关：目标状态取反，写入/清理注册表后以读回结果为准并弹出 toast。
    fn on_autostart_clicked(&mut self) {
        let now = Instant::now();
        // Start any travel from the knob's on-screen position (including a reversal mid-flight).
        let from = self.toggle_fraction(ToggleKind::Autostart, now);
        // 以注册表实际状态为起点：若用户刚在任务管理器/设置里改过，不会因为缓存过时而切反。
        self.refresh_autostart_state();
        let target = !self.autostart_on;
        let result = if target {
            autostart::enable_current()
        } else {
            autostart::disable()
        };
        // 无论成功失败都按注册表读回结果重绘，界面不显示未经注册表确认的状态。
        self.refresh_autostart_state();
        match result {
            Ok(()) if self.autostart_on == target => {
                let key = if target {
                    "toast.autostart_on"
                } else {
                    "toast.autostart_off"
                };
                self.toast_now(Tone::Success, t(key));
            }
            Ok(()) => {
                let err = autostart::StartupError::VerifyFailed("toggle").to_string();
                let text = tf("toast.autostart_failed", &[("err", err.as_str())]);
                self.toast_now(Tone::Error, &text);
            }
            Err(err) => {
                let text = tf("toast.autostart_failed", &[("err", &err.to_string())]);
                self.toast_now(Tone::Error, &text);
            }
        }
        self.autostart_default_applied = true;
        // The knob always settles on what the registry actually reports, never on the
        // optimistic target. An unchanged result simply stays put.
        self.animate_toggle(ToggleKind::Autostart, from, self.autostart_on, now);
        self.persist_prefs();
        // The tray row below is subordinate: turning autostart off greys it out and turning
        // it on re-enables it. That is a structural repaint of the dialog, not a local pill
        // damage; the autostart knob still travels through the live fx overlay on rebuilds.
        self.invalidate();
    }

    /// Bring the main window back or to the foreground from the tray. The icon is owned for
    /// the whole process lifetime and deliberately stays in place. A hidden window is shown
    /// again, a minimised one is restored to its previous placement, and an already visible
    /// one is only brought forward (never resized or un-maximised).
    fn restore_from_tray(&mut self) {
        if self.hwnd.is_null() || self.exit_requested {
            return;
        }
        let visible = unsafe { IsWindowVisible(self.hwnd) != 0 };
        let iconic = unsafe { IsIconic(self.hwnd) != 0 };
        match tray_reveal(visible, iconic) {
            TrayReveal::RestoreMinimized => unsafe {
                ShowWindow(self.hwnd, SW_RESTORE);
            },
            TrayReveal::ShowHidden => {
                self.invalidate();
                unsafe {
                    ShowWindow(self.hwnd, SW_SHOW);
                    UpdateWindow(self.hwnd);
                }
            }
            TrayReveal::Foreground => {}
        }
        activate_main_window(self.hwnd);
    }

    /// Hide the main window to the tray without touching the icon, timers, workers, open
    /// dialog state or unsaved form contents. Only called while `tray` is installed.
    fn hide_in_tray(&mut self) {
        if self.hwnd.is_null() || self.exit_requested || self.tray.is_none() {
            return;
        }
        unsafe {
            ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    /// Native tray notification; a no-op when the shell rejected the icon (the window then
    /// stays visible and carries its own feedback). Bodies never contain keys or config text.
    fn tray_notify(&self, kind: tray::TrayNoticeKind, body: &str) -> bool {
        self.tray
            .as_ref()
            .is_some_and(|icon| icon.notify(&t("app.title"), body, kind))
    }

    /// Build the right-click menu from the vault plus a fresh read-only inspection of Claude
    /// Code's real settings file, so a hand edit made outside this app never leaves a stale
    /// check mark. Only visible providers appear; the internal legacy snapshot is excluded.
    fn tray_menu_model(&mut self) -> tray::TrayMenuModel {
        self.insp = self.service.inspect_claude();
        let visible = visible_providers(self.service.providers());
        let active_id = current_provider_id(
            &self.insp,
            &visible,
            self.service.last_record().map(|r| r.provider_id),
        );
        let detected_model = self
            .insp
            .detected
            .as_ref()
            .and_then(|d| d.primary_model.as_deref())
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_string);
        let providers = visible
            .iter()
            .map(|p| {
                let current = active_id == Some(p.id);
                let current_model = if current {
                    detected_model
                        .as_deref()
                        .filter(|m| p.models.iter().any(|candidate| candidate == m))
                        .map(str::to_string)
                } else {
                    None
                };
                tray::TrayProvider {
                    id: p.id,
                    name: p.name.clone(),
                    models: p.models.clone(),
                    current,
                    current_model,
                }
            })
            .collect();
        let update_busy = self.update_in_flight.is_some();
        tray::TrayMenuModel {
            providers,
            no_providers_label: t("tray.no_providers").to_string(),
            no_models_label: t("tray.no_models").to_string(),
            update_label: if update_busy { t("tray.checking_update") } else { t("settings.check_updates") }.to_string(),
            update_enabled: !update_busy && !self.exit_requested && !self.exit_pending,
            open_label: t("tray.open").to_string(),
            tools_label: t("tray.tools").to_string(),
            exit_label: t("tray.exit").to_string(),
        }
    }

    /// One click on a provider submenu model. The menu only names a saved target: the actual
    /// write still goes through the shared `AppService::apply` worker with its pending log,
    /// atomic replace and history. Invalid targets fail cleanly and leave disk untouched.
    fn on_tray_apply(&mut self, provider_id: u64, model: String) {
        if self.exit_requested || self.exit_pending {
            return;
        }
        if self.applying() || self.tools_install.is_some() || self.transfer_busy() {
            self.tray_notify(tray::TrayNoticeKind::Warning, t("tray.busy"));
            return;
        }
        let Some(provider) = self.service.provider(provider_id).cloned() else {
            self.tray_notify(tray::TrayNoticeKind::Warning, t("tray.apply.missing"));
            return;
        };
        if !provider.models.iter().any(|candidate| candidate == &model) {
            self.tray_notify(tray::TrayNoticeKind::Warning, t("tray.apply.missing"));
            return;
        }
        self.hover = None;
        self.pressed = None;
        self.begin_apply(provider_id, model, ApplyOrigin::Tray);
    }

    /// Tray "Check for updates": a manual static-manifest check, reported by a native
    /// notification. An available release also reveals the window's Settings dialog where the
    /// existing second-click "Download & install" flow remains the only way to start an update.
    fn on_tray_check_update(&mut self) {
        if self.exit_requested || self.exit_pending {
            return;
        }
        if self.update_in_flight.is_some() {
            self.tray_notify(tray::TrayNoticeKind::Info, t("tray.update_busy"));
            return;
        }
        self.update_from_tray = true;
        self.begin_update_check(true);
        if self.update_in_flight.is_none() {
            // Spawning the worker failed synchronously; begin_update_check already recorded
            // the failure as the current result, so report it through the same tray path.
            self.update_from_tray = false;
            if let Some(result) = self.update_result.clone() {
                self.report_tray_update_result(&result);
            }
        }
    }

    fn update_check_summary(&self, result: &claude_switch::upgrade::CheckResult) -> String {
        use claude_switch::upgrade::UpgradeStatus;
        match &result.status {
            UpgradeStatus::Available(info) => {
                tf("settings.update.auto_notice", &[("version", &info.version)])
            }
            UpgradeStatus::NotInstallable { latest, .. } => {
                tf("settings.update.not_installable", &[("version", latest)])
            }
            UpgradeStatus::UpToDate { .. } => {
                tf("settings.update.current", &[("version", result.current_version)])
            }
            UpgradeStatus::Cancelled => t("settings.update.cancelled").to_string(),
            UpgradeStatus::Timeout => t("settings.update.timeout").to_string(),
            UpgradeStatus::Network => t("settings.update.network").to_string(),
            UpgradeStatus::ProxyAuth => t("settings.update.proxy_auth").to_string(),
            UpgradeStatus::ProxyInvalid => t("settings.update.proxy_invalid").to_string(),
            UpgradeStatus::Http(code) => tf("settings.update.http", &[("status", &code.to_string())]),
            UpgradeStatus::TooLarge => t("settings.update.too_large").to_string(),
            UpgradeStatus::InvalidManifest(_) | UpgradeStatus::InvalidInput => t("settings.update.invalid").to_string(),
        }
    }

    fn report_tray_update_result(&mut self, result: &claude_switch::upgrade::CheckResult) {
        use claude_switch::upgrade::UpgradeStatus;
        let text = self.update_check_summary(result);
        let kind = match result.status {
            UpgradeStatus::Available(_) | UpgradeStatus::UpToDate { .. } => tray::TrayNoticeKind::Info,
            _ => tray::TrayNoticeKind::Warning,
        };
        if self.exit_requested || self.exit_pending {
            return;
        }
        if self.tray.is_some() {
            self.tray_notify(kind, &text);
        }
        if matches!(result.status, UpgradeStatus::Available(_)) {
            self.restore_from_tray();
            if self.page == PAGE_MAIN && !self.settings_open {
                // open_settings itself refuses while applying or while another modal is up;
                // in those cases the notification still tells the user where to upgrade.
                self.open_settings();
            }
        }
    }

    /// Tray "Open Tools panel": reveal the window and open the same Tools overlay as the
    /// in-window button. Closing a plain Settings dialog is safe (it commits proxy edits).
    /// An open provider editor is never discarded silently; it stays visible with a hint.
    fn show_tools_from_tray(&mut self) {
        if self.exit_requested || self.exit_pending {
            return;
        }
        self.restore_from_tray();
        if self.tools_open {
            return;
        }
        if self.page == PAGE_EDIT {
            self.toast_now(Tone::Info, t("tray.tools.edit_busy"));
            return;
        }
        if self.settings_open {
            self.close_settings();
        }
        if self.page == PAGE_MAIN && !self.tools_open {
            self.open_tools();
        }
    }

    /// Notification-area callback: left/keyboard select restores or fronts the window, right
    /// click opens the dynamic provider/action menu at the cursor.
    fn on_tray_callback(&mut self, wparam: WPARAM, lparam: LPARAM) {
        if self.exit_requested || self.exit_pending || self.tray.is_none() {
            return;
        }
        match tray::tray_event(tray::WM_TRAY_CALLBACK, wparam, lparam) {
            Some(tray::TrayEvent::Activate) => self.restore_from_tray(),
            Some(tray::TrayEvent::ContextMenu) => {
                let model = self.tray_menu_model();
                match tray::show_context_menu(self.hwnd, &model) {
                    Some(tray::TrayMenuAction::Apply { provider_id, model }) => self.on_tray_apply(provider_id, model),
                    Some(tray::TrayMenuAction::CheckUpdate) => self.on_tray_check_update(),
                    Some(tray::TrayMenuAction::Open) => self.restore_from_tray(),
                    Some(tray::TrayMenuAction::OpenTools) => self.show_tools_from_tray(),
                    Some(tray::TrayMenuAction::Exit) => self.exit_from_tray(),
                    None => {}
                }
            }
            None => {}
        }
    }

    /// Exit from the tray menu without flashing the window. Only this command (or Windows
    /// ending the session) authorises WM_CLOSE to destroy rather than hide. The icon is
    /// removed before the asynchronous close so it never lingers while teardown runs.
    fn exit_from_tray(&mut self) {
        if self.exit_requested {
            return;
        }
        self.exit_requested = true;
        self.tray.take();
        if !self.hwnd.is_null() {
            unsafe {
                PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
            }
        }
    }

    /// Graceful exit requested by the installer or by our own verified self-upgrade. Stop
    /// background update network work immediately; wait for configuration/vault writers to
    /// finish instead of terminating in the middle of a config or vault write. Once they finish the
    /// tray icon is removed and the normal WM_CLOSE path ends the process.
    fn request_graceful_exit(&mut self) {
        if self.exit_requested {
            self.try_finish_graceful_exit();
            return;
        }
        self.exit_requested = true;
        self.exit_pending = true;
        self.update_from_tray = false;
        if let Some(inf) = self.update_in_flight.take() {
            inf.cancel.store(true, Ordering::SeqCst);
            if !self.hwnd.is_null() {
                unsafe { KillTimer(self.hwnd, TIMER_UPDATE_ID); }
            }
        }
        self.try_finish_graceful_exit();
    }

    fn exit_waiting_for_writer(&self) -> bool {
        self.applying() || self.tools_install.is_some() || self.transfer_busy()
    }

    fn try_finish_graceful_exit(&mut self) {
        if !self.exit_pending || !self.exit_requested || self.exit_waiting_for_writer() {
            return;
        }
        self.exit_pending = false;
        self.tray.take();
        if !self.hwnd.is_null() {
            unsafe {
                PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
            }
        }
    }

    /// 切换到指定语言：立即更新全局语言、原子写入 prefs、重建字体/占位文案/几何并整窗重绘。
    fn select_language(&mut self, lang: Lang) {
        self.lang_menu_open = false;
        self.hover = None;
        self.pressed = None;
        i18n::set_lang(lang);
        self.persist_prefs();
        self.apply_ui_fonts();
        self.apply_ui_texts();
        self.resync_localized_editor_texts();
        self.compute_geometries();
        self.sync_children();
        self.invalidate();
        if !self.hwnd.is_null() {
            unsafe {
                UpdateWindow(self.hwnd);
            }
        }
    }

    /// 语言切换后重建编辑页中已存成字符串的本地化标题/提示。
    fn resync_localized_editor_texts(&mut self) {
        if self.page != PAGE_EDIT {
            return;
        }
        if let Some(id) = self.editing_id {
            if let Some(p) = self.service.provider(id) {
                let name = p.name.clone();
                self.edit_title = tf("editor.title.edit", &[("name", &name)]);
            }
            self.key_hint = t("editor.key_hint.existing").to_string();
        } else {
            self.edit_title = t("editor.title.new").to_string();
            self.key_hint = t("editor.key_hint.new").to_string();
        }
        if self.fetch_status_idle {
            self.fetch_status.clear();
        }
    }

    fn test_result_button_at(&self, x: f32, y: f32) -> bool {
        let Some(vm) = self.test_result.as_ref() else { return false; };
        let g = test_result_layout(self.client_w, self.client_h, vm, self.test_raw_scroll);
        g.button.contains(x, y)
    }

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        if self.lang_menu_open {
            if let Some(i) = self.lang_menu_item_at(x, y) { return Some(Hit::LanguageItem(i)); }
            if self.settings_open && settings_layout(self.client_w, self.client_h, self.proxy.enabled).language_select.contains(x, y) { return Some(Hit::SettingsLanguage); }
            return None;
        }
        if self.modal.is_some() { return None; }
        if self.test_result.is_some() {
            return self.test_result_button_at(x, y).then_some(Hit::TestResultButton);
        }
        if self.tools_open {
            if let Some(reader) = self.tools_reader.as_ref() {
                let rg = settings_reader_layout(self.client_w, self.client_h, reader);
                return rg.hit(x, y, reader);
            }
            let vm = self.make_tools_vm();
            let g = tools_layout(self.client_w, self.client_h, &vm);
            return g.hit(x, y, &vm);
        }
        if self.settings_open {
            let g = settings_layout(self.client_w, self.client_h, self.proxy.enabled);
            return g.hit_with_upgrade_state(x, y, self.update_in_flight.is_some(), self.proxy.enabled, self.proxy_test_in_flight.is_some(), self.autostart_on, self.settings_skip_visible());
        }
        if let Some((ax, ay)) = self.ctx_menu {
            let g = context_menu_layout(ax, ay, self.client_w, self.client_h, t("menu.test_model"));
            return g.item.contains(x, y).then_some(Hit::ContextTest);
        }
        if let Some((tr, tc)) = self.current_toast_rects() {
            if tr.contains(x, y) { return if tc.contains(x, y) { Some(Hit::ToastClose) } else { None }; }
        }
        if self.tpl_menu_open {
            let Some(g) = self.edit_geo.as_ref() else { return None };
            let layout = view_editor::template_menu_layout(g.tpl_select, self.client_w, self.client_h, self.tpl_menu_scroll);
            if let Some(i) = layout.item_at(x, y) { return Some(Hit::TemplateItem(i)); }
            if g.tpl_select.contains(x, y) { return Some(Hit::TemplateSelect); }
            return None;
        }
        if self.page == PAGE_MAIN {
            let g = self.main_geo.as_ref()?;
            let vm = self.make_main_vm();
            let h = g.hit(x, y, &vm)?;
            if (vm.checking || vm.applying) && matches!(h, Hit::ProviderRow(_) | Hit::ModelRow(_)) { return None; }
            Some(h)
        } else {
            let g = self.edit_geo.as_ref()?;
            let evm = self.make_editor_vm();
            g.hit(x, y, &evm)
        }
    }

    /// 编辑页可见单行输入框（整只 44px 圆角外框）对应的原生 EDIT。
    /// 原生子窗口本身只占中央约 22.5px 的紧凑行高；顶部/底部留白处由父窗口收到点击，
    /// 再用这个映射把键盘焦点交还给正确的 EDIT，整框都可点、不会出现「点边框没反应」。
    fn native_edit_at(&self, x: f32, y: f32) -> Option<HWND> {
        if self.page != PAGE_EDIT
            || self.modal.is_some()
            || self.settings_open
            || self.tools_open
            || self.test_result.is_some()
            || self.ctx_menu.is_some()
            || self.tpl_menu_open
            || self.check.is_some()
            || self.fetch.is_some()
            || y < 0.0
            || y >= self.client_h
        {
            return None;
        }
        let g = self.edit_geo.as_ref()?;
        let fields = [g.name, g.url, g.models_url, g.key];
        let index = fields.iter().position(|r| r.contains(x, y))?;
        let h = edits_of(self)[index];
        (!h.is_null()).then_some(h)
    }

    /// 当前客户区/缩放下的 Toast 与关闭按钮矩形（纯函数，无渲染缓存）。
    /// 滚动编辑页时避开原生输入框底板的列表随 `edit_geo` 更新；窗口尺寸变化后无需等待重绘。
    fn toast_rects_for(&self, vm: &ToastVm) -> (Rect, Rect) {
        let avoid: Vec<Rect> = if self.page == PAGE_EDIT && self.modal.is_none() {
            self.edit_geo.as_ref().map_or_else(Vec::new, |eg| {
                [eg.name, eg.url, eg.models_url, eg.key, eg.models]
                    .into_iter()
                    .enumerate()
                    .map(|(i, r)| {
                        let (px, py) = edit_inset(i);
                        r.inset(px, py)
                    })
                    .collect()
            })
        } else {
            Vec::new()
        };
        toast_layout(self.client_w, self.client_h, vm, &avoid)
    }

    fn current_toast_rects(&self) -> Option<(Rect, Rect)> {
        let toast = self.toast.as_ref()?;
        Some(self.toast_rects_for(&toast.vm))
    }

    fn modal_button_at(&self, x: f32, y: f32) -> Option<usize> {
        let m = self.modal.as_ref()?;
        // 不能使用上一次 WM_PAINT 留下的面板坐标：拖动/跨屏后下一次点击可能先于重绘到达。
        modal_layout(self.client_w, self.client_h, &m.vm)
            .button_rects
            .iter()
            .position(|r| r.contains(x, y))
    }

    fn is_clickable_hover(&self) -> bool {
        if self
            .hover
            .map_or(false, |h| h.is_caption() || matches!(h, Hit::LanguageItem(_)))
        {
            return true;
        }
        if self.modal.is_some() {
            return self.modal.as_ref().map_or(false, |m| m.hover.is_some());
        }
        self.toast_hover_close || self.hover.is_some()
    }

    // -----------------------------------------------------------------------
    // 鼠标
    // -----------------------------------------------------------------------

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        if self.lang_menu_open {
            let next = if let Some(i) = self.lang_menu_item_at(x, y) {
                Some(Hit::LanguageItem(i))
            } else if self.settings_open && settings_layout(self.client_w, self.client_h, self.proxy.enabled).language_select.contains(x, y) {
                Some(Hit::SettingsLanguage)
            } else { None };
            if self.hover != next || self.toast_hover_close {
                let old = self.hover;
                self.hover = next;
                self.toast_hover_close = false;
                self.invalidate_hover_move(old);
            }
            return;
        }
        if self.test_result.is_some() {
            let next = self.test_result_button_at(x, y).then_some(Hit::TestResultButton);
            if self.hover != next { self.hover = next; self.invalidate(); }
            return;
        }
        if self.modal.is_some() {
            // The modal is painted above Tools/Settings; pointer hover belongs to its buttons.
            let hov = self.modal_button_at(x, y);
            let changed = self.modal.as_ref().map_or(false, |m| m.hover != hov);
            if let Some(m) = self.modal.as_mut() { m.hover = hov; }
            if changed { self.invalidate(); }
            return;
        }
        if self.tools_open {
            // Route through hit_at: when the read-only reader is topmost it owns the hit map
            // (its X and Copy all buttons), never the installer/injector underneath.
            let next = self.hit_at(x, y);
            let old = self.hover;
            let pointer_changed = old != next || self.toast_hover_close;
            self.hover = next;
            self.toast_hover_close = false;
            if pointer_changed {
                self.invalidate_hover_move(old);
            }
            return;
        }
        if self.settings_open {
            let g = settings_layout(self.client_w, self.client_h, self.proxy.enabled);
            let next = g.hit_with_upgrade_state(x, y, self.update_in_flight.is_some(), self.proxy.enabled, self.proxy_test_in_flight.is_some(), self.autostart_on, self.settings_skip_visible());
            let old = self.hover;
            // The registry can change behind our back; only a real value change invalidates
            // cached pixels. Ordinary hover/language-list movement is a localized repaint.
            // The tray row follows the same live autostart state (including while greyed).
            let watches_autostart = next == Some(Hit::SettingsAutostart)
                || g.tray_toggle.inset(-6.0, -8.0).contains(x, y);
            let state_changed = watches_autostart && self.refresh_autostart_state();
            let next = if state_changed {
                g.hit_with_upgrade_state(x, y, self.update_in_flight.is_some(), self.proxy.enabled, self.proxy_test_in_flight.is_some(), self.autostart_on, self.settings_skip_visible())
            } else {
                next
            };
            let pointer_changed = old != next || self.toast_hover_close;
            self.hover = next;
            self.toast_hover_close = false;
            if state_changed {
                self.invalidate();
            } else if pointer_changed {
                self.invalidate_hover_move(old);
            }
            return;
        }
        if let Some((ax, ay)) = self.ctx_menu {
            let g = context_menu_layout(ax, ay, self.client_w, self.client_h, t("menu.test_model"));
            let next = g.item.contains(x, y).then_some(Hit::ContextTest);
            if self.hover != next || self.toast_hover_close { self.hover = next; self.toast_hover_close = false; self.invalidate(); }
            return;
        }
        let h = self.hit_at(x, y);
        if self.tpl_menu_open {
            if let Some(Hit::TemplateItem(i)) = h { self.tpl_menu_focus = i; }
        }
        let close_hover = matches!(h, Some(Hit::ToastClose));
        if self.hover != h || self.toast_hover_close != close_hover {
            self.hover = h;
            self.toast_hover_close = close_hover;
            self.invalidate();
        }
        if self.pressed.is_some() && unsafe { GetCapture() } != self.hwnd { self.pressed = None; }
    }

    /// Right-clicking a model row selects it (single selection only) and anchors the one-action
    /// connection-test menu at the pointer. No multi-select mode exists.
    fn on_rbutton_up(&mut self, x: f32, y: f32) {
        if self.page != PAGE_MAIN || self.modal.is_some() || self.settings_open || self.tools_open || self.test_result.is_some() || self.tpl_menu_open || self.lang_menu_open {
            return;
        }
        if let Some((tr, _)) = self.current_toast_rects() { if tr.contains(x, y) { return; } }
        let model_row = self.main_geo.as_ref().and_then(|g| {
            let vm = self.make_main_vm();
            if self.check.is_some() || vm.applying || !g.model_list.contains(x, y) { return None; }
            (0..vm.models.len()).find(|&i| g.visible_model_row(i).is_some_and(|r| r.contains(x, y)))
        });
        match model_row {
            Some(i) => {
                self.select_model_index(i);
                self.ctx_menu = Some((x, y));
                let g = context_menu_layout(x, y, self.client_w, self.client_h, t("menu.test_model"));
                self.hover = g.item.contains(x, y).then_some(Hit::ContextTest);
                self.pressed = None;
                self.invalidate();
            }
            None => {
                if self.ctx_menu.take().is_some() { self.hover = None; self.pressed = None; self.invalidate(); }
            }
        }
    }

    fn on_lbutton_down(&mut self, x: f32, y: f32) {
        if self.lang_menu_open {
            if let Some(i) = self.lang_menu_item_at(x, y) {
                self.pressed = Some(Hit::LanguageItem(i));
                self.hover = Some(Hit::LanguageItem(i));
                unsafe { SetCapture(self.hwnd); }
                self.invalidate();
                return;
            }
            self.close_lang_menu();
            self.hover = None;
            self.invalidate();
            return;
        }
        if self.test_result.is_some() {
            let hit = self.test_result_button_at(x, y);
            self.pressed = hit.then_some(Hit::TestResultButton);
            self.hover = hit.then_some(Hit::TestResultButton);
            if hit { unsafe { SetCapture(self.hwnd); } }
            self.invalidate();
            return;
        }
        if self.modal.is_some() {
            // The modal sits above Tools/Settings; route presses to its buttons first.
            let idx = self.modal_button_at(x, y);
            if let Some(m) = self.modal.as_mut() {
                m.pressed = idx;
                m.hover = idx;
            }
            if idx.is_some() {
                unsafe {
                    SetCapture(self.hwnd);
                }
            }
            self.invalidate();
            return;
        }
        if self.tools_open {
            // Export fields are compact native EDITs centered inside painted rounded chassis.
            // A click on the padded chassis focuses the child just like the provider form.
            if let Some(hwnd) = self.tools_export_native_edit_at(x, y) {
                self.hover = None;
                self.pressed = None;
                self.tools_focus_visible = true;
                unsafe { SetFocus(hwnd); }
                self.invalidate();
                return;
            }
            // Any other press on the Tools surface takes focus back from an export EDIT so
            // later typing cannot silently keep editing a path or password.
            if self.tools_export_native_focus().is_some() && !self.hwnd.is_null() {
                unsafe { SetFocus(self.hwnd); }
            }
            // Same topmost reader routing as movement/release; without this the reader X and
            // Copy all never received pressed state and clicks fell through the overlay.
            let h = self.hit_at(x, y);
            let old_hover = self.hover;
            let old_pressed = self.pressed;
            let local = self.tools_pointer_local_ready();
            // A pointer press switches to pointer modality: remove any keyboard focus ring,
            // wherever it was, with one full repaint rather than stale local damage.
            let had_keyboard_ring = self.tools_focus_visible;
            self.tools_focus_visible = false;
            self.pressed = h;
            self.hover = h;
            if h.is_some() { unsafe { SetCapture(self.hwnd); } }
            if local && !had_keyboard_ring {
                for hit in [old_pressed, old_hover, h] {
                    if let Some(r) = self.tools_hover_damage(hit) {
                        if !self.pending_damage.contains(&r) {
                            self.pending_damage.push(r);
                        }
                    }
                }
                if !self.pending_damage.is_empty() {
                    unsafe { InvalidateRect(self.hwnd, null(), 0); }
                }
            } else {
                self.invalidate();
            }
            return;
        }
        if self.settings_open {
            // Padded chassis around a compact native EDIT: hand keyboard focus to the child.
            if let Some(hwnd) = self.proxy_native_edit_at(x, y) {
                self.hover = None;
                self.pressed = None;
                // Text fields always show their caret/focus chassis, even on mouse focus.
                self.settings_focus_visible = true;
                if let Some(index) = proxy_edits_of(self).iter().position(|h| *h == hwnd) {
                    self.settings_focus = [
                        SETTINGS_FOCUS_PROXY_HOST,
                        SETTINGS_FOCUS_PROXY_PORT,
                        SETTINGS_FOCUS_PROXY_USERNAME,
                        SETTINGS_FOCUS_PROXY_PASSWORD,
                    ][index];
                }
                unsafe { SetFocus(hwnd); }
                self.invalidate();
                return;
            }
            let g = settings_layout(self.client_w, self.client_h, self.proxy.enabled);
            let h = g.hit_with_upgrade_state(x, y, self.update_in_flight.is_some(), self.proxy.enabled, self.proxy_test_in_flight.is_some(), self.autostart_on, self.settings_skip_visible());
            if h.is_none() {
                if self.proxy_native_focus().is_some() && !self.hwnd.is_null() {
                    unsafe { SetFocus(self.hwnd); }
                }
                // Clicking empty dialog/page space is pointer interaction too: drop any
                // keyboard-only ring from the previously focused self-drawn control.
                self.settings_focus_visible = false;
                self.hover = None;
                self.pressed = None;
                self.invalidate();
                return;
            }
            // Clicking any self-drawn control takes keyboard focus away from native fields so
            // subsequent typing cannot silently keep changing a proxy credential.
            if self.proxy_native_focus().is_some() && !self.hwnd.is_null() {
                unsafe { SetFocus(self.hwnd); }
            }
            let mut focus_rebuild = self.settings_focus_visible;
            self.settings_focus_visible = false;
            if let Some(index) = h.and_then(settings_focus_for_hit) {
                if self.settings_focus != index {
                    self.settings_focus = index;
                    focus_rebuild = true;
                }
            }
            let old_hover = self.hover;
            let old_pressed = self.pressed;
            let local = self.settings_pointer_local_ready() && !focus_rebuild;
            self.pressed = h;
            self.hover = h;
            if h.is_some() { unsafe { SetCapture(self.hwnd); } }
            if local {
                self.push_settings_pointer_damage(&[old_pressed, old_hover, h]);
                if !self.pending_damage.is_empty() {
                    unsafe { InvalidateRect(self.hwnd, null(), 0); }
                }
            } else {
                // A focus-ring move or keyboard-to-pointer visibility change repaints the
                // previously focused control as well as the new one (and a segmented scheme
                // control can draw its ring on either half), so it needs a real rebuild instead
                // of a pointer-local damage list. Plain pointer presses keep the fast path.
                self.invalidate();
            }
            return;
        }
        if let Some((ax, ay)) = self.ctx_menu {
            let g = context_menu_layout(ax, ay, self.client_w, self.client_h, t("menu.test_model"));
            if g.item.contains(x, y) {
                self.pressed = Some(Hit::ContextTest);
                self.hover = Some(Hit::ContextTest);
                unsafe { SetCapture(self.hwnd); }
            } else {
                self.ctx_menu = None;
                self.hover = None;
                self.pressed = None;
            }
            self.invalidate();
            return;
        }
        if self.lang_menu_open {
            if let Some(i) = self.lang_menu_item_at(x, y) {
                self.pressed = Some(Hit::LanguageItem(i));
                self.hover = Some(Hit::LanguageItem(i));
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.invalidate();
                return;
            }
            if self.caption_hit(x, y) != Some(Hit::Language) {
                // 点击菜单外：关闭菜单并吞掉本次点击（与原生菜单一致）。
                self.close_lang_menu();
                self.hover = None;
                return;
            }
        }
        if self.tpl_menu_open {
            if let Some(Hit::TemplateItem(i)) = self.hit_at(x, y) {
                self.pressed = Some(Hit::TemplateItem(i));
                self.hover = Some(Hit::TemplateItem(i));
                self.toast_hover_close = false;
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.invalidate();
                return;
            }
            // 点击条目以外：收起菜单并吞掉本次点击；若点的是标题条按钮则继续走下面的
            // 标题条处理，保证菜单展开时最小化/关闭等窗口操作不被阻塞。
            let on_caption = self.caption_hit(x, y).is_some();
            self.close_template_menu();
            if !on_caption {
                self.hover = None;
                self.toast_hover_close = false;
                self.invalidate();
                return;
            }
        }
        // 标题条窗口按钮：按下记录 pressed 并捕获鼠标，松开在同一按钮上才触发（可拖出取消）。
        if let Some(h) = self.caption_hit(x, y) {
            self.pressed = Some(h);
            self.hover = Some(h);
            unsafe {
                SetCapture(self.hwnd);
            }
            self.invalidate();
            return;
        }
        // 单行输入框的上下留白落在紧凑原生 EDIT 之外：真实点击仍把焦点交给该 EDIT，
        // EN_SETFOCUS 会同步更新聚焦描边；否则父窗口会把这一下当成「点空白」清掉焦点。
        if let Some(h) = self.native_edit_at(x, y) {
            self.hover = None;
            self.pressed = None;
            unsafe {
                SetFocus(h);
            }
            self.invalidate();
            return;
        }
        let hit = self.hit_at(x, y);
        if let Some(h) = hit {
            if h != Hit::ToastClose && !matches!(h, Hit::ProviderRow(_) | Hit::ModelRow(_)) {
                self.focus = None;
            }
            self.pressed = Some(h);
            if self.page == PAGE_EDIT {
                unsafe {
                    SetFocus(self.hwnd);
                }
            }
            unsafe {
                SetCapture(self.hwnd);
            }
            self.invalidate();
        } else if !self.current_toast_rects().map_or(false, |(tr, _)| tr.contains(x, y)) {
            // 点空白：取消焦点环，结束输入框编辑焦点。
            if self.focus.is_some() || self.page == PAGE_EDIT {
                self.focus = None;
                unsafe {
                    SetFocus(self.hwnd);
                }
                self.invalidate();
            }
        }
    }

    fn on_lbutton_up(&mut self, x: f32, y: f32) {
        // 标题条按钮（优先于模态分支：capture 是我们设的，弹层打开时同样要能点）。
        if self.pressed.map_or(false, |h| h.is_caption()) {
            let pressed = self.pressed.take().unwrap();
            let ours = unsafe { GetCapture() } == self.hwnd;
            if ours {
                unsafe {
                    ReleaseCapture();
                }
            }
            let cur = self.caption_hit(x, y);
            self.hover = cur;
            if cur == Some(pressed) {
                self.perform_click(pressed);
            }
            self.invalidate();
            return;
        }
        // 语言弹出菜单项（优先于模态分支：菜单可覆盖在弹层之上）。
        if self.pressed.map_or(false, |h| matches!(h, Hit::LanguageItem(_))) {
            let pressed = self.pressed.take().unwrap();
            let ours = unsafe { GetCapture() } == self.hwnd;
            if ours {
                unsafe {
                    ReleaseCapture();
                }
            }
            let cur = self.hit_at(x, y);
            self.hover = cur;
            if cur == Some(pressed) {
                self.perform_click(pressed);
            }
            self.invalidate();
            return;
        }
        // 模板下拉条目：松开时仍在同一条目上才触发（按住拖出可取消）。
        if self.pressed.map_or(false, |h| matches!(h, Hit::TemplateItem(_))) {
            let pressed = self.pressed.take().unwrap();
            let ours = unsafe { GetCapture() } == self.hwnd;
            if ours {
                unsafe {
                    ReleaseCapture();
                }
            }
            let cur = self.hit_at(x, y);
            self.hover = cur;
            if cur == Some(pressed) {
                self.perform_click(pressed);
            }
            self.invalidate();
            return;
        }
        // 模态按钮
        if self.modal.is_some() {
            let hover = self.modal_button_at(x, y);
            let (pressed, clicked) = {
                let m = self.modal.as_mut().unwrap();
                let p = m.pressed.take();
                m.hover = hover;
                (p, p.is_some() && p == hover)
            };
            let release_us = unsafe { GetCapture() } == self.hwnd;
            if release_us {
                unsafe {
                    ReleaseCapture();
                }
            }
            if let (true, Some(i)) = (clicked, pressed) {
                self.activate_modal(i);
            }
            self.invalidate();
            return;
        }
        let pressed = self.pressed.take();
        let settings_local = self.settings_pointer_local_ready();
        let tools_local = self.tools_pointer_local_ready();
        let old_hover = self.hover;
        let ours = unsafe { GetCapture() } == self.hwnd;
        if ours {
            unsafe {
                ReleaseCapture();
            }
        }
        let cur = self.hit_at(x, y);
        if self.hover != cur {
            self.hover = cur;
        }
        if let Some(p) = pressed {
            if cur == Some(p) {
                self.perform_click(p);
            }
        }
        // Release normally clears the pressed tint and restores hover. In Settings that is
        // local damage. Actions which changed more (opened the language list, started an
        // update, closed the dialog) already raised `repaint_full` or left the retained
        // surface, and fall through to the ordinary full invalidation below.
        if settings_local && self.settings_retained_active() && self.settings_retained && !self.repaint_full {
            self.push_settings_pointer_damage(&[pressed, old_hover, cur]);
            if !self.pending_damage.is_empty() {
                unsafe { InvalidateRect(self.hwnd, null(), 0); }
            }
            return;
        }
        if tools_local && self.tools_retained_active() && self.tools_retained && !self.repaint_full {
            for hit in [pressed, old_hover, cur] {
                if let Some(r) = self.tools_hover_damage(hit) {
                    if !self.pending_damage.contains(&r) {
                        self.pending_damage.push(r);
                    }
                }
            }
            if !self.pending_damage.is_empty() {
                unsafe { InvalidateRect(self.hwnd, null(), 0); }
            }
            return;
        }
        self.invalidate();
    }

    fn on_wheel(&mut self, x: f32, y: f32, delta: i16) {
        if self.modal.is_some() || self.lang_menu_open || self.settings_open { return; }
        if self.tools_open {
            // Only the read-only settings viewer scrolls; the injector workspace itself is fixed.
            let steps = delta as f32 / 120.0;
            let Some(reader) = self.tools_reader.as_ref() else { return; };
            let rg = settings_reader_layout(self.client_w, self.client_h, reader);
            if reader.native_text {
                // The EDIT receives wheel input directly over the text. If the pointer is over
                // the surrounding painted panel, forward line scrolling; the parent Canvas is
                // neither invalidated nor asked to re-wrap the file.
                if rg.panel.contains(x, y) && steps != 0.0 && self.reader_shown && !self.h_reader.is_null() {
                    let lines = -(steps * 3.0).round() as isize;
                    if lines != 0 {
                        unsafe {
                            SendMessageW(self.h_reader, EM_LINESCROLL, 0, lines);
                        }
                    }
                }
                return;
            }
            if rg.panel.contains(x, y) && steps != 0.0 && rg.max_scroll > 0.0 {
                let next = (rg.scroll - steps * rg.line_h * 3.0).clamp(0.0, rg.max_scroll);
                if (next - rg.scroll).abs() > 0.01 {
                    if let Some(reader) = self.tools_reader.as_mut() {
                        reader.scroll = next;
                    }
                    self.invalidate();
                }
            }
            return;
        }
        let steps = delta as f32 / 120.0;
        if steps == 0.0 { return; }
        if self.ctx_menu.is_some() { self.ctx_menu = None; self.hover = None; self.invalidate(); return; }
        if let Some(vm) = self.test_result.as_mut() {
            let g = test_result_layout(self.client_w, self.client_h, vm, self.test_raw_scroll);
            if g.panel.contains(x, y) {
                let next = (g.scroll - steps * g.raw_line_h * 3.0).clamp(0.0, g.raw_max_scroll);
                if (next - self.test_raw_scroll).abs() > 0.01 { self.test_raw_scroll = next; self.invalidate(); }
            }
            return;
        }
        if self.tpl_menu_open {
            if let Some(g) = self.edit_geo.as_ref() {
                let layout = view_editor::template_menu_layout(
                    g.tpl_select,
                    self.client_w,
                    self.client_h,
                    self.tpl_menu_scroll,
                );
                if layout.panel.contains(x, y) {
                    let rows = (steps.abs().ceil() as usize).max(1) * 3;
                    let next = if steps > 0.0 {
                        layout.scroll.saturating_sub(rows)
                    } else {
                        (layout.scroll + rows).min(layout.max_scroll)
                    };
                    if next != layout.scroll {
                        self.tpl_menu_scroll = next;
                        let updated = view_editor::template_menu_layout(
                            g.tpl_select,
                            self.client_w,
                            self.client_h,
                            next,
                        );
                        self.hover = updated.item_at(x, y).map(Hit::TemplateItem);
                        if let Some(Hit::TemplateItem(i)) = self.hover {
                            self.tpl_menu_focus = i;
                        }
                    }
                }
            }
            self.invalidate();
            return;
        }
        if self.current_toast_rects().map_or(false, |(tr, _)| tr.contains(x, y)) {
            return;
        }
        if self.page == PAGE_MAIN {
            let Some(g) = self.main_geo.as_ref() else { return };
            let vm = self.make_main_vm();
            if g.prov_list.contains(x, y) && !vm.providers.is_empty() {
                let n = vm.providers.len();
                let vp = g.prov_viewport_h;
                self.prov_scroll = clamp_list_scroll(
                    self.prov_scroll - steps * 60.0,
                    n,
                    PROVIDER_ROW_H,
                    vp,
                );
                self.resync_hover_after_scroll(x, y);
                return;
            }
            if g.model_list.contains(x, y) && !vm.models.is_empty() {
                let n = vm.models.len();
                let vp = g.model_viewport_h;
                self.model_scroll = clamp_list_scroll(
                    self.model_scroll - steps * 48.0,
                    n,
                    MODEL_ROW_H,
                    vp,
                );
                self.resync_hover_after_scroll(x, y);
                return;
            }
            let max_scroll = g.max_scroll;
            let next = (self.main_scroll - steps * 64.0).clamp(0.0, max_scroll);
            if (next - self.main_scroll).abs() > 0.01 {
                self.main_scroll = next;
                self.resync_hover_after_scroll(x, y);
            }
        } else {
            // 常规高度下编辑卡整张可见，max_scroll=0，滚轮不会移动表单；只有工作区受限到
            // 原生标题栏之外放不下自然排版时，才允许整页滚动以到达模型区/保存与取消按钮。
            let Some(g) = self.edit_geo.as_ref() else { return };
            if g.catalog.is_some() && g.models.contains(x, y) {
                let Some(cg) = g.catalog.as_ref() else { return };
                if cg.max_scroll > 0.0 {
                    let next = (cg.scroll - steps * CATALOG_MODEL_H * 3.0).clamp(0.0, cg.max_scroll);
                    if (next - cg.scroll).abs() > 0.01 {
                        if let Some(st) = self.catalog.as_mut() { st.scroll = next; }
                        self.resync_hover_after_scroll(x, y);
                        return;
                    }
                }
                if g.models.contains(x, y) { return; }
            }
            let max_scroll = g.max_scroll;
            if max_scroll > 0.0 {
                let next = (self.edit_scroll - steps * 64.0).clamp(0.0, max_scroll);
                if (next - self.edit_scroll).abs() > 0.01 {
                    self.edit_scroll = next;
                    self.resync_hover_after_scroll(x, y);
                }
            }
        }
        // 多行模型 ID 区域上的滚轮由原生 EDIT 自己消费，用于文本内部滚动；其余区域在受限视口滚动整页。
    }

    /// 滚轮滚动后列表/页面几何已整体位移：必须按指针的静止位置重新求一次命中，
    /// 否则 hover 仍绑在滚动前的旧行索引上（行滑走了，高亮却留在原索引，划到别的行）。
    fn resync_hover_after_scroll(&mut self, x: f32, y: f32) {
        if self.modal.is_some() {
            self.invalidate();
            return;
        }
        self.compute_geometries();
        // 编辑页滚动时原生 EDIT 必须与自绘底板一起移动/裁剪；主页面隐藏子窗口，此调用为幂等空操作。
        self.sync_children();
        let h = self.hit_at(x, y);
        self.hover = h;
        self.toast_hover_close = matches!(h, Some(Hit::ToastClose));
        self.invalidate();
    }

    fn perform_click(&mut self, hit: Hit) {
        let now = Instant::now();
        let is_double = self
            .last_click
            .map_or(false, |(h, t)| h == hit && now.duration_since(t) < Duration::from_millis(450));
        self.last_click = Some((hit, now));
        self.dispatch_hit(hit, is_double);
    }

    /// Dispatch one click without consulting the 450 ms double-click window. Real mouse
    /// clicks call this from `perform_click` with the computed flag; test-hook semantic
    /// clicks always pass `false` and never update `last_click`.
    fn dispatch_hit(&mut self, hit: Hit, is_double: bool) {
        match hit {
            Hit::Refresh => self.on_refresh_clicked(),
            Hit::AddProvider => self.on_add_clicked(),
            Hit::ProviderRow(i) => {
                if self.check.is_some() || self.apply_in_flight.is_some() {
                    return;
                }
                self.select_provider_index(i);
                if is_double {
                    self.on_edit_clicked();
                    return;
                }
                self.invalidate();
            }
            Hit::EditProvider => self.on_edit_clicked(),
            Hit::DeleteProvider => self.on_delete_clicked(),
            Hit::ModelRow(i) => {
                if self.check.is_some() || self.apply_in_flight.is_some() {
                    return;
                }
                self.select_model_index(i);
                self.invalidate();
            }
            Hit::Undo => self.on_undo_clicked(),
            Hit::Test => {
                if self.check.is_some() {
                    self.on_cancel_check_clicked();
                } else {
                    self.on_test_clicked();
                }
            }
            Hit::Apply => self.on_apply_clicked(),
            Hit::AuthSelect => self.toggle_auth(),
            Hit::CopyKey => self.on_copy_key_clicked(),
            Hit::FetchModels => self.on_fetch_models_clicked(),
            Hit::UseSuggestedModels => self.on_use_suggested_models(),
            Hit::TemplateSelect => self.toggle_template_menu(),
            Hit::TemplateItem(i) => self.choose_template(i),
            Hit::CancelEdit => self.on_cancel_edit(),
            Hit::Save => self.on_editor_save(),
            Hit::ToastClose => self.hide_toast(),
            Hit::ModalButton(i) => self.activate_modal(i),
            Hit::Language | Hit::SettingsLanguage => self.toggle_lang_menu(),
            Hit::Autostart | Hit::SettingsAutostart => self.on_autostart_clicked(),
            Hit::SettingsTray => self.toggle_minimize_to_tray(),
            Hit::LanguageItem(i) => {
                if let Some(lang) = Lang::ALL.get(i).copied() {
                    self.select_language(lang);
                }
            }
            Hit::Settings => self.open_settings(),
            Hit::Tools => self.open_tools(),
            Hit::ToolsClose | Hit::ToolsDone => self.close_tools(),
            Hit::ToolsItem(i) => self.on_tools_item_clicked(i),
            Hit::ToolsPrimary => self.on_tools_install_clicked(),
            Hit::ToolsRefresh => self.on_tools_refresh_clicked(),
            Hit::ToolsCopyPath => self.on_tools_copy_path_clicked(),
            Hit::ToolsInjectOpen(i) => self.on_inject_open_clicked(i),
            Hit::ToolsInjectOption(row, option) => self.on_inject_option_clicked(row, option),
            Hit::ToolsInjectDismiss => self.close_inject_dropdown(),
            Hit::ToolsInjectApply => self.on_inject_apply_clicked(),
            Hit::ToolsInjectRestoreAll => self.on_inject_restore_all_clicked(),
            Hit::ToolsInjectViewer => self.on_inject_viewer_clicked(),
            Hit::ToolsInjectInfo(_) => {}
            Hit::ToolsExportModeExport => self.on_tools_export_mode_clicked(TransferMode::Export),
            Hit::ToolsExportModeImport => self.on_tools_export_mode_clicked(TransferMode::Import),
            Hit::ToolsExportPath | Hit::ToolsExportPassword => self.on_tools_export_field_clicked(hit),
            Hit::ToolsExportBrowse if self.tools_export_mode == TransferMode::Import => self.on_tools_import_browse_clicked(),
            Hit::ToolsExportBrowse => self.on_tools_export_browse_clicked(),
            Hit::ToolsExportSubmit if self.tools_export_mode == TransferMode::Import => self.on_tools_import_submit(),
            Hit::ToolsExportSubmit => self.on_tools_export_submit(),
            Hit::ReaderCopyAll => self.reader_copy_all(),
            Hit::ReaderClose => self.close_reader(),
            Hit::CopyBaseUrl => self.on_copy_hero_base(),
            Hit::CopyAuthKey => self.on_copy_hero_auth(),
            Hit::ContextTest => { self.ctx_menu = None; self.hover = None; self.pressed = None; self.on_test_clicked(); }
            Hit::SettingsClose | Hit::SettingsDone => self.close_settings(),
            Hit::SettingsMask => self.toggle_mask_keys(),
            Hit::SettingsProxyToggle => self.on_proxy_enable_clicked(),
            Hit::SettingsProxySocks5 => self.select_proxy_scheme(ProxyScheme::Socks5),
            Hit::SettingsProxyHttp => self.select_proxy_scheme(ProxyScheme::Http),
            Hit::SettingsProxyTest => self.on_proxy_test_clicked(),
            Hit::SettingsUpdate => self.on_update_clicked(),
            Hit::SettingsAutoUpdate => self.toggle_auto_update_check(),
            Hit::SettingsSkip => self.toggle_skip_update_version(),
            Hit::TestResultButton => {
                if self.check.is_some() { self.on_cancel_check_clicked(); } else { self.close_test_result(); }
            }
            Hit::CatalogSearch => {
                if self.page == PAGE_EDIT && self.catalog.as_ref().is_some_and(|c| !c.text_mode) {
                    self.focus = Some(Focus::CatalogSearch);
                    unsafe { SetFocus(self.hwnd); }
                    self.invalidate();
                }
            }
            Hit::CatalogClear => {
                if let Some(st) = self.catalog.as_mut() { st.query.clear(); st.scroll = 0.0; }
                self.focus = Some(Focus::CatalogSearch);
                self.on_catalog_search_changed();
            }
            Hit::CatalogToggleText => self.toggle_catalog_text_mode(),
            Hit::CatalogDeselectAll => self.deselect_all_catalog_models(),
            Hit::CatalogItem(i) => self.catalog_click_item(i),
        }
    }

    fn select_provider_index(&mut self, idx: usize) {
        if self.check.is_some() || self.apply_in_flight.is_some() {
            return;
        }
        self.dismiss_apply_success();
        let vis: Vec<(u64, Vec<String>)> = visible_providers(self.service.providers())
            .iter()
            .map(|p| (p.id, p.models.clone()))
            .collect();
        let Some((id, models)) = vis.get(idx) else { return };
        self.selected_provider = Some(*id);
        self.selected_model = models.first().cloned();
        self.model_scroll = 0.0;
        let n = vis.len();
        let vp = self
            .main_geo
            .as_ref()
            .map(|g| g.prov_viewport_h)
            .unwrap_or(PROVIDER_LIST_MIN_H);
        self.prov_scroll =
            scroll_to_row(self.prov_scroll, idx, n, PROVIDER_ROW_H, vp);
    }

    fn select_model_index(&mut self, idx: usize) {
        if self.check.is_some() || self.apply_in_flight.is_some() {
            return;
        }
        self.dismiss_apply_success();
        let models: Vec<String> = self
            .selected_provider
            .and_then(|id| self.service.provider(id))
            .map(|p| p.models.clone())
            .unwrap_or_default();
        let Some(m) = models.get(idx) else { return };
        self.selected_model = Some(m.clone());
        let vp = self
            .main_geo
            .as_ref()
            .map(|g| g.model_viewport_h)
            .unwrap_or(MODEL_LIST_MIN_H);
        self.model_scroll = scroll_to_row(
            self.model_scroll,
            idx,
            models.len(),
            MODEL_ROW_H,
            vp,
        );
    }

    fn toggle_auth(&mut self) {
        if self.fetch.is_some() || self.check.is_some() {
            return;
        }
        self.auth_index = (self.auth_index + 1) % 2;
        self.invalidate();
    }

    // -----------------------------------------------------------------------
    // 编辑页辅助
    // -----------------------------------------------------------------------

    /// 打开模板下拉。仅新增草稿、且没有检测/拉取/模态时可用。
    fn open_template_menu(&mut self) {
        if self.page != PAGE_EDIT
            || self.editing_id.is_some()
            || self.tpl_menu_open
            || self.modal.is_some()
            || self.fetch.is_some()
            || self.check.is_some()
        {
            return;
        }
        let n = templates::all().len();
        if n == 0 {
            return;
        }
        if self.lang_menu_open {
            self.close_lang_menu();
        }
        self.tpl_menu_open = true;
        self.tpl_menu_focus = self.tpl_applied.unwrap_or(0).min(n - 1);
        self.tpl_menu_scroll = 0;
        if let Some(g) = self.edit_geo.as_ref() {
            self.tpl_menu_scroll = view_editor::template_scroll_for_focus(
                g.tpl_select,
                self.client_w,
                self.client_h,
                0,
                self.tpl_menu_focus,
            );
        }
        self.pressed = None;
        if !matches!(self.hover, Some(Hit::TemplateSelect)) {
            self.hover = None;
        }
        self.toast_hover_close = false;
        // 父窗口成为键盘焦点并接管上下键/回车；原生子窗口在 sync_children 中隐藏，
        // 让自绘弹层完整显示在表单之上。
        self.focus = Some(Focus::EditTemplate);
        unsafe {
            SetFocus(self.hwnd);
        }
        self.sync_children();
        self.invalidate();
    }

    fn close_template_menu(&mut self) {
        if !self.tpl_menu_open {
            return;
        }
        self.tpl_menu_open = false;
        self.tpl_menu_scroll = 0;
        if matches!(self.hover, Some(Hit::TemplateItem(_))) {
            self.hover = None;
        }
        if matches!(self.pressed, Some(Hit::TemplateItem(_))) {
            self.pressed = None;
        }
        self.sync_children();
        self.invalidate();
    }

    fn toggle_template_menu(&mut self) {
        if self.tpl_menu_open {
            self.close_template_menu();
        } else {
            self.open_template_menu();
        }
    }

    /// 表单里是否存在「用户自己的内容」——手填的字段，或在套用模板后对预填值的改动。
    /// 仅套用过模板、字段仍是模板原样时不算用户内容，连续切换模板不弹确认。
    fn editor_has_manual_content(&self) -> bool {
        let applied = if self.editing_id.is_none() {
            self.tpl_applied.and_then(|i| templates::all().get(i))
        } else {
            None
        };
        let auth = if self.auth_index == 1 {
            AuthMode::ApiKey
        } else {
            AuthMode::Bearer
        };
        form_has_manual_content(
            applied,
            auth,
            &read_edit(self.h_name),
            &read_edit(self.h_url),
            &read_edit(self.h_models_url),
            &read_edit(self.h_key),
            &read_edit(self.h_models),
            self.key_is_masked,
        )
    }

    /// 用户在下拉里选定模板：先收起菜单；空白表单直接填入，已有内容则先确认。
    fn choose_template(&mut self, idx: usize) {
        if self.page != PAGE_EDIT
            || self.editing_id.is_some()
            || self.fetch.is_some()
            || self.check.is_some()
            || idx >= templates::all().len()
        {
            return;
        }
        self.close_template_menu();
        if self.editor_has_manual_content() {
            self.show_template_confirm(idx);
        } else {
            self.apply_template(idx);
        }
    }

    fn show_template_confirm(&mut self, idx: usize) {
        let Some(tpl) = templates::all().get(idx) else {
            return;
        };
        let title = tf("modal.template_overwrite.title", &[("name", tpl.name)]);
        let vm = ModalVm {
            icon: Icon::Refresh,
            danger: false,
            title,
            message: t("modal.template_overwrite.message").to_string(),
            buttons: vec![
                ModalButtonVm {
                    label: t("btn.cancel").to_string(),
                    icon: None,
                    style: ButtonStyle::Ghost,
                    focused: true,
                },
                ModalButtonVm {
                    label: t("btn.use_template").to_string(),
                    icon: Some(Icon::Check),
                    style: ButtonStyle::Primary,
                    focused: false,
                },
            ],
        };
        self.modal = Some(ModalState {
            vm,
            action: ModalAction::TemplateConfirm(idx),
            // 默认焦点放在「取消」，误按回车不会覆盖已有内容。
            focus: 0,
            hover: None,
            pressed: None,
        });
        self.focus = None;
        self.hover = None;
        self.pressed = None;
        self.compute_geometries();
        self.sync_children();
        self.invalidate();
    }

    /// 把模板预填进新增草稿：名称、Base URL、认证方式与可选列表地址。
    /// 模板均使用服务默认的模型端点，因此清空 models_url；不写入任何模型 ID，
    /// 不自动拉取、不自动保存。API Key 与模型列表清空后焦点交给 API Key 输入框。
    fn apply_template(&mut self, idx: usize) {
        if self.page != PAGE_EDIT || self.editing_id.is_some() {
            return;
        }
        let Some(tpl) = templates::all().get(idx) else {
            return;
        };
        self.tpl_applied = Some(idx);
        self.tpl_fallback_available = false;
        self.tpl_menu_open = false;
        self.tpl_menu_scroll = 0;
        self.tpl_menu_focus = idx;
        self.hover = None;
        self.pressed = None;
        self.toast_hover_close = false;
        self.auth_index = match tpl.auth {
            AuthMode::Bearer => 0,
            AuthMode::ApiKey => 1,
        };
        unsafe {
            let name = to_wide(tpl.name);
            SetWindowTextW(self.h_name, name.as_ptr());
            let url = to_wide(tpl.base_url);
            SetWindowTextW(self.h_url, url.as_ptr());
            let empty = to_wide("");
            SetWindowTextW(self.h_models_url, empty.as_ptr());
            SetWindowTextW(self.h_models, empty.as_ptr());
            KillTimer(self.hwnd, TIMER_COPY_ID);
        }
        self.reset_key_input();
        self.copied = false;
        self.catalog = None;
        self.fetch_status.clear();
        self.fetch_status_idle = true;
        self.fetch_tone = Tone::Neutral;
        self.edit_error = None;
        self.compute_geometries();
        self.sync_children();
        unsafe {
            SetFocus(self.h_key);
        }
        self.invalidate();
    }

    /// 拉取失败/空/过滤为空后，由用户主动点击把模板推荐模型写入左侧模型列表。
    fn on_use_suggested_models(&mut self) {
        if self.page != PAGE_EDIT
            || self.editing_id.is_some()
            || self.fetch.is_some()
            || self.check.is_some()
        {
            return;
        }
        let Some(tpl) = self.tpl_applied.and_then(|i| templates::all().get(i)) else {
            return;
        };
        if tpl.fallback_models.is_empty() {
            return;
        }
        let joined = tpl.fallback_models.join("\r\n");
        unsafe {
            let text = to_wide(&joined);
            SetWindowTextW(self.h_models, text.as_ptr());
        }
        self.tpl_fallback_available = false;
        self.edit_error = None;
        let n = tpl.fallback_models.len().to_string();
        let msg = tf("editor.suggested_applied", &[("n", n.as_str())]);
        self.set_fetch_status(Tone::Info, &msg);
        self.compute_geometries();
        self.sync_children();
        unsafe {
            SetFocus(self.h_models);
        }
        self.invalidate();
    }

    fn on_key_edit_focused(&mut self) {
        if self.key_is_masked && !self.suppress_key_mask_focus {
            self.key_is_masked = false;
            unsafe {
                SetWindowTextW(self.h_key, to_wide("").as_ptr());
                SendMessageW(self.h_key, EM_SETPASSWORDCHAR, self.key_password_char, 0);
            }
        }
    }

    fn reset_key_input(&mut self) {
        self.key_is_masked = false;
        unsafe {
            SendMessageW(self.h_key, EM_SETPASSWORDCHAR, self.key_password_char, 0);
            let empty = to_wide("");
            SetWindowTextW(self.h_key, empty.as_ptr());
        }
    }

    fn show_masked_existing_key(&mut self, masked: &str) {
        self.key_is_masked = true;
        self.suppress_key_mask_focus = true;
        unsafe {
            SendMessageW(self.h_key, EM_SETPASSWORDCHAR, 0, 0);
            let w = to_wide(masked);
            SetWindowTextW(self.h_key, w.as_ptr());
        }
        self.suppress_key_mask_focus = false;
    }

    fn clear_editor_fields(&mut self) {
        let empty = to_wide("");
        unsafe {
            for h in [self.h_name, self.h_url, self.h_models_url, self.h_models] {
                SetWindowTextW(h, empty.as_ptr());
            }
            KillTimer(self.hwnd, TIMER_COPY_ID);
        }
        self.reset_key_input();
        self.copied = false;
        self.hero_copied = None;
        self.catalog = None;
        self.auth_index = 0;
        self.fetch_status.clear();
        self.fetch_status_idle = true;
        self.fetch_tone = Tone::Neutral;
        self.edit_error = None;
        self.key_hint.clear();
        // 模板选择只属于本次新增草稿；离开页面或改为编辑已有供应商时全部清空。
        self.tpl_menu_open = false;
        self.tpl_menu_focus = 0;
        self.tpl_menu_scroll = 0;
        self.tpl_applied = None;
        self.tpl_fallback_available = false;
    }

    fn open_editor_new(&mut self) {
        self.clear_editor_fields();
        self.editing_id = None;
        self.edit_title = t("editor.title.new").to_string();
        self.key_hint = t("editor.key_hint.new").to_string();
        self.page = PAGE_EDIT;
        self.edit_scroll = 0.0;
        self.focus = Some(Focus::EditName);
        self.hover = None;
        self.pressed = None;
        self.compute_geometries();
        self.sync_children();
        unsafe {
            SetFocus(self.h_name);
        }
        self.invalidate();
    }

    fn open_editor_existing(&mut self) {
        let Some(id) = self.selected_provider else { return };
        let Some(p) = self.service.provider(id).cloned() else { return };
        self.clear_editor_fields();
        self.editing_id = Some(id);
        self.edit_title = tf("editor.title.edit", &[("name", &p.name)]);
        self.key_hint = t("editor.key_hint.existing").to_string();
        self.auth_index = match p.auth {
            AuthMode::Bearer => 0,
            AuthMode::ApiKey => 1,
        };
        let masked = p.masked_key();
        let models = p.models.join("\r\n");
        let models_url = p.models_url.clone().unwrap_or_default();
        unsafe {
            let w = to_wide(&p.name);
            SetWindowTextW(self.h_name, w.as_ptr());
            let w = to_wide(&p.base_url);
            SetWindowTextW(self.h_url, w.as_ptr());
            let w = to_wide(&models_url);
            SetWindowTextW(self.h_models_url, w.as_ptr());
            let w = to_wide(&models);
            SetWindowTextW(self.h_models, w.as_ptr());
        }
        self.show_masked_existing_key(&masked);
        self.page = PAGE_EDIT;
        self.edit_scroll = 0.0;
        self.focus = None;
        self.hover = None;
        self.pressed = None;
        // 等几何与子窗口先落位，再让父窗口持有键盘焦点（不主动聚焦 Key 框）。
        self.compute_geometries();
        self.sync_children();
        unsafe {
            SetFocus(self.hwnd);
        }
        self.invalidate();
    }

    fn leave_editor(&mut self) {
        if self.fetch.is_some() {
            return;
        }
        self.clear_editor_fields();
        self.editing_id = None;
        self.page = PAGE_MAIN;
        self.hover = None;
        self.pressed = None;
        self.focus = if self.selected_provider.is_some() {
            Some(Focus::ProviderList)
        } else {
            Some(Focus::AddProvider)
        };
        unsafe {
            SetFocus(self.hwnd);
        }
        self.refresh_all();
        self.compute_geometries();
        self.sync_children();
        self.invalidate();
    }

    // -----------------------------------------------------------------------
    // 操作
    // -----------------------------------------------------------------------

    fn on_refresh_clicked(&mut self) {
        if self.apply_in_flight.is_some() {
            return;
        }
        self.dismiss_apply_success();
        self.refresh_all();
        self.toast_now(Tone::Info, t("toast.refreshed"));
    }

    fn on_add_clicked(&mut self) {
        if self.check.is_some() || self.fetch.is_some() || self.apply_in_flight.is_some() {
            return;
        }
        self.dismiss_apply_success();
        self.open_editor_new();
    }

    fn on_edit_clicked(&mut self) {
        if self.check.is_some() || self.fetch.is_some() || self.apply_in_flight.is_some() {
            return;
        }
        self.dismiss_apply_success();
        self.open_editor_existing();
    }

    /// 复制成功的展示状态：反馈直接落在按钮上（绿色「已复制」保持 COPY_MS），
    /// 不再弹第二条同义 toast；但必须先收起旧的提示（例如上一次复制失败或刷新提示），
    /// 否则按钮的成功态会与旧错误/旧信息同时出现、互相矛盾。
    fn show_copy_success(&mut self) {
        self.copied = true;
        self.hero_copied = None;
        if self.toast.is_some() {
            self.hide_toast();
        }
        unsafe {
            SetTimer(self.hwnd, TIMER_COPY_ID, COPY_MS as u32, None);
        }
        self.invalidate();
    }

    fn show_hero_copy_success(&mut self, kind: HeroCopyKind) {
        self.copied = false;
        self.hero_copied = Some(kind);
        if self.toast.is_some() { self.hide_toast(); }
        unsafe { SetTimer(self.hwnd, TIMER_COPY_ID, COPY_MS as u32, None); }
        self.invalidate();
    }

    fn copy_failed_toast(&mut self, reason: &str) {
        let msg = if reason.trim().is_empty() { t("toast.copy_failed_clipboard").to_string() } else { tf("toast.copy_failed", &[("reason", reason.trim())]) };
        self.toast_now(Tone::Error, &msg);
    }

    fn on_copy_hero_base(&mut self) {
        if self.page != PAGE_MAIN || self.ctx_menu.is_some() || self.settings_open { return; }
        let Some(url) = self.insp.detected.as_ref().and_then(|d| d.base_url.as_deref()).filter(|s| !s.is_empty()).map(str::to_string) else { return; };
        match clipboard::copy_secret_text(self.hwnd, &url) {
            Ok(()) => self.show_hero_copy_success(HeroCopyKind::BaseUrl),
            Err(reason) => self.copy_failed_toast(reason),
        }
    }

    fn on_copy_hero_auth(&mut self) {
        if self.page != PAGE_MAIN || self.ctx_menu.is_some() || self.settings_open { return; }
        let Some(secret) = self.insp.detected.as_ref().and_then(|d| detected_auth_value(d.auth_token.as_deref(), d.api_key.as_deref())).map(str::to_string) else { return; };
        match clipboard::copy_secret_text(self.hwnd, &secret) {
            Ok(()) => self.show_hero_copy_success(HeroCopyKind::AuthKey),
            Err(reason) => self.copy_failed_toast(reason),
        }
    }

    fn on_copy_key_clicked(&mut self) {
        if self.page != PAGE_EDIT {
            return;
        }
        let Some(id) = self.editing_id else { return };
        let Some(p) = self.service.provider(id) else {
            self.toast_now(Tone::Error, t("toast.copy_missing_provider"));
            return;
        };
        match clipboard::copy_secret_text(self.hwnd, &p.api_key) {
            Ok(()) => self.show_copy_success(),
            Err(reason) => {
                let msg = if reason.trim().is_empty() {
                    t("toast.copy_failed_clipboard").to_string()
                } else {
                    tf("toast.copy_failed", &[("reason", reason.trim())])
                };
                self.toast_now(Tone::Error, &msg);
            }
        }
    }

    fn on_cancel_edit(&mut self) {
        if self.fetch.is_some() {
            return;
        }
        self.leave_editor();
    }

    fn set_fetch_status(&mut self, tone: Tone, text: &str) {
        self.fetch_tone = tone;
        self.fetch_status = text.to_string();
        self.fetch_status_idle = false;
    }

    fn on_fetch_models_clicked(&mut self) {
        if self.page != PAGE_EDIT {
            return;
        }
        if let Some(inf) = self.fetch.as_ref() {
            inf.cancel.store(true, Ordering::SeqCst);
            // 按钮自身切到禁用的「正在取消…」并带 spinner；旧状态清空，避免在下方重复同一句话。
            self.set_fetch_status(Tone::Info, "");
            self.invalidate();
            return;
        }
        // 每次新的拉取尝试都先收起上一次的兜底按钮；只有本次失败/空/过滤为空时才重新提供。
        self.tpl_fallback_available = false;
        self.catalog = None;
        self.edit_error = None;
        self.compute_geometries();
        self.sync_children();
        let base_url = read_edit(self.h_url);
        let models_url = read_edit(self.h_models_url);
        let auth = if self.auth_index == 1 { AuthMode::ApiKey } else { AuthMode::Bearer };
        let key_field_text = Zeroizing::new(read_edit(self.h_key));
        let key_input = submitted_key_input(self.key_is_masked, &key_field_text).to_string();
        let editing_owned = match self.editing_id {
            Some(id) => match self.service.provider(id) {
                Some(p) => Some(p.clone()),
                None => {
                    self.set_fetch_status(Tone::Error, t("editor.fetch_missing_provider"));
                    self.invalidate();
                    return;
                }
            },
            None => None,
        };
        let provider = match build_fetch_provider(
            editing_owned.as_ref(),
            base_url,
            models_url,
            auth,
            &key_input,
        ) {
            Ok(provider) => provider,
            Err(reason) => {
                self.set_fetch_status(Tone::Error, &tf("editor.fetch_failed_reason", &[("reason", &reason)]));
                self.invalidate();
                return;
            }
        };

        let cancel = Arc::new(AtomicBool::new(false));
        let slot: Arc<Mutex<Option<ModelListResult>>> = Arc::new(Mutex::new(None));
        let c2 = cancel.clone();
        let s2 = slot.clone();
        let p2 = provider.clone();
        let proxy_config = self.proxy.clone();
        let spawned = std::thread::Builder::new()
            .name("claude-models-fetch".to_string())
            .spawn(move || {
                let res = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    netcheck::fetch_models_with_proxy(&p2, &c2, netcheck::DEFAULT_TIMEOUT, &proxy_config)
                })) {
                    Ok(r) => r,
                    Err(_) => ModelListResult {
                        status: ModelListStatus::ProtocolError,
                        http_status: None,
                        elapsed_ms: 0,
                        summary: t("editor.fetch_thread_panicked").to_string(),
                        models: Vec::new(),
                        context_windows: Default::default(),
                        output_tokens: Default::default(),
                    },
                };
                if let Ok(mut g) = s2.lock() {
                    *g = Some(res);
                }
            });

        match spawned {
            Ok(handle) => {
                self.fetch = Some(FetchInFlight { cancel, slot, join: Some(handle) });
                self.set_fetch_status(
                    Tone::Info,
                    t("editor.fetch_running"),
                );
                unsafe {
                    SetTimer(self.hwnd, TIMER_FETCH_ID, 100, None);
                }
                self.update_anim_timer();
                self.invalidate();
            }
            Err(e) => {
                self.set_fetch_status(Tone::Error, &tf("editor.fetch_spawn_failed", &[("e", &e.to_string())]));
                self.invalidate();
            }
        }
    }

    fn finish_fetch(&mut self, mut res: ModelListResult) {
        let Some(inf) = self.fetch.take() else { return };
        unsafe {
            KillTimer(self.hwnd, TIMER_FETCH_ID);
        }
        if let Some(j) = inf.join {
            let _ = j.join();
        }
        // 拉取期间表单被锁定，且模板下拉与拉取互斥；这里仍只认新增草稿当前套用的模板。
        let applied_template = if self.editing_id.is_none() {
            self.tpl_applied.and_then(|i| templates::all().get(i))
        } else {
            None
        };
        let has_fallback = applied_template.is_some_and(|tpl| !tpl.fallback_models.is_empty());
        match res.status {
            ModelListStatus::Success => {
                let partial = applied_template.filter(|tpl| tpl.support == ModelSupport::Partial);
                if let Some(tpl) = partial {
                    let total = res.models.len();
                    res.models.retain(|id| templates::is_known_messages_model(tpl, id));
                    res.context_windows.retain(|id, _| res.models.contains(id));
                    res.output_tokens.retain(|id, _| res.models.contains(id));
                    let kept = res.models.len();
                    if kept == 0 {
                        // 混合目录里一个已知支持 Messages 的模型都没有：保留左侧原内容，
                        // 改为提示并提供用户主动点击的推荐模型兜底。
                        self.tpl_fallback_available = has_fallback;
                        let total_s = total.to_string();
                        let msg = tf(
                            "editor.fetch_no_confirmed",
                            &[("summary", &res.summary), ("total", total_s.as_str())],
                        );
                        self.set_fetch_status(Tone::Warning, &msg);
                    } else {
                        unsafe {
                            let text = to_wide(&res.models.join("\r\n"));
                            SetWindowTextW(self.h_models, text.as_ptr());
                        }
                        self.init_catalog(&res.models);
                        if let Some(st) = self.catalog.as_mut() {
                            st.context_windows = std::mem::take(&mut res.context_windows);
                            st.output_tokens = std::mem::take(&mut res.output_tokens);
                        }
                        self.tpl_fallback_available = false;
                        let kept_s = kept.to_string();
                        let total_s = total.to_string();
                        let msg = tf(
                            "editor.fetch_success_filtered",
                            &[
                                ("summary", &res.summary),
                                ("kept", kept_s.as_str()),
                                ("total", total_s.as_str()),
                            ],
                        );
                        self.set_fetch_status(Tone::Success, &msg);
                    }
                } else {
                    unsafe {
                        let text = to_wide(&res.models.join("\r\n"));
                        SetWindowTextW(self.h_models, text.as_ptr());
                    }
                    self.init_catalog(&res.models);
                    if let Some(st) = self.catalog.as_mut() {
                        st.context_windows = std::mem::take(&mut res.context_windows);
                        st.output_tokens = std::mem::take(&mut res.output_tokens);
                    }
                    self.tpl_fallback_available = false;
                    self.set_fetch_status(
                        Tone::Success,
                        &tf("editor.fetch_success", &[("summary", &res.summary)]),
                    );
                }
            }
            ModelListStatus::Empty => {
                self.tpl_fallback_available = has_fallback;
                self.set_fetch_status(
                    Tone::Warning,
                    &tf("editor.fetch_empty", &[("summary", &res.summary)]),
                );
            }
            ModelListStatus::Cancelled => {
                self.tpl_fallback_available = false;
                self.set_fetch_status(
                    Tone::Neutral,
                    &tf("editor.fetch_cancelled", &[("summary", &res.summary)]),
                );
            }
            _ => {
                self.tpl_fallback_available = has_fallback;
                self.set_fetch_status(
                    Tone::Error,
                    &tf("editor.fetch_failed", &[("summary", &res.summary)]),
                );
            }
        }
        self.update_anim_timer();
        self.compute_geometries();
        self.sync_children();
        self.invalidate();
    }

    fn poll_fetch(&mut self) {
        let taken = match self.fetch.as_ref() {
            None => {
                unsafe {
                    KillTimer(self.hwnd, TIMER_FETCH_ID);
                }
                return;
            }
            Some(inf) => match inf.slot.lock() {
                Ok(mut g) => g.take(),
                Err(_) => None,
            },
        };
        if let Some(res) = taken {
            self.finish_fetch(res);
        }
    }

    fn on_editor_save(&mut self) {
        if self.fetch.is_some() || self.check.is_some() {
            return;
        }
        let name = read_edit(self.h_name).trim().to_string();
        let base_url = read_edit(self.h_url);
        let models_url = read_edit(self.h_models_url);
        let auth = if self.auth_index == 1 { AuthMode::ApiKey } else { AuthMode::Bearer };
        let key_input = Zeroizing::new(read_edit(self.h_key));
        let models_text = Zeroizing::new(read_edit(self.h_models));
        let models = parse_models_text(&models_text);

        let existing_key = if let Some(id) = self.editing_id {
            match self.service.provider(id) {
                Some(existing) => Some(existing.api_key.clone()),
                None => {
                    self.edit_error = Some(t("editor.save_missing_provider").to_string());
                    self.invalidate();
                    return;
                }
            }
        } else {
            None
        };
        let api_key = Zeroizing::new(resolve_saved_api_key(
            existing_key.as_deref(),
            self.key_is_masked,
            &key_input,
        ));

        let draft = ProviderDraft {
            name: name.clone(),
            base_url,
            models_url,
            auth,
            api_key: api_key.to_string(),
            models,
        };

        let editing = self.editing_id;
        let mut context_windows = editing
            .and_then(|id| self.service.provider(id))
            .map(|provider| provider.model_context_windows.clone())
            .unwrap_or_default();
        if let Some(st) = self.catalog.as_ref() {
            context_windows.extend(st.context_windows.iter().map(|(k, &v)| (k.clone(), v)));
        }
        let mut output_tokens = editing
            .and_then(|id| self.service.provider(id))
            .map(|provider| provider.model_output_tokens.clone())
            .unwrap_or_default();
        if let Some(st) = self.catalog.as_ref() {
            output_tokens.extend(st.output_tokens.iter().map(|(k, &v)| (k.clone(), v)));
        }
        let listed = draft.models.clone();
        context_windows.retain(|model, &mut tokens| listed.contains(model) && claude_switch::model::valid_context_window(tokens));
        output_tokens.retain(|model, &mut tokens| listed.contains(model) && claude_switch::model::valid_output_limit(tokens));
        match self.service.save_provider_with_metadata(editing, draft, Some(context_windows), Some(output_tokens)) {
            Ok(saved_id) => {
                self.editing_id = None;
                self.selected_provider = Some(saved_id);
                self.selected_model = None;
                self.edit_error = None;
                self.leave_editor();
                self.toast_now(Tone::Success, &tf("toast.provider_saved", &[("name", &name)]));
            }
            Err(e) => {
                let msg = tf("editor.save_failed", &[("e", &e.to_string())]);
                self.edit_error = Some(msg.clone());
                self.invalidate();
                self.show_error_modal(t("modal.save_failed.title"), &msg);
            }
        }
    }

    fn on_test_clicked(&mut self) {
        if self.check.is_some() || self.apply_in_flight.is_some() {
            return;
        }
        self.dismiss_apply_success();
        let Some(pid) = self.selected_provider else {
            self.toast_now(Tone::Warning, t("toast.select_provider_model"));
            return;
        };
        let Some(model) = self.selected_model.clone() else {
            self.toast_now(Tone::Warning, t("toast.select_model_for_check"));
            return;
        };
        let Some(provider) = self.service.provider(pid).cloned() else {
            self.toast_now(Tone::Warning, t("toast.provider_missing"));
            return;
        };
        let provider_name = provider.name.clone();

        let cancel = Arc::new(AtomicBool::new(false));
        let slot: Arc<Mutex<Option<KeyCheckResult>>> = Arc::new(Mutex::new(None));
        let c2 = cancel.clone();
        let s2 = slot.clone();
        let p2 = provider.clone();
        let m2 = model.clone();
        let proxy_config = self.proxy.clone();
        let spawned = std::thread::Builder::new()
            .name("claude-key-check".to_string())
            .spawn(move || {
                let res = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    netcheck::check_key_with_proxy(&p2, &m2, &c2, netcheck::DEFAULT_TIMEOUT, &proxy_config)
                })) {
                    Ok(r) => r,
                    Err(_) => KeyCheckResult {
                        status: KeyCheckStatus::ProtocolError,
                        http_status: None,
                        elapsed_ms: 0,
                        summary: t("editor.check_thread_panicked").to_string(),
                        reply_preview: None,
                        raw_http: None,
                    },
                };
                if let Ok(mut g) = s2.lock() {
                    *g = Some(res);
                }
            });

        match spawned {
            Ok(handle) => {
                self.test_result = Some(TestResultVm {
                    provider: provider_name.clone(),
                    model: model.clone(),
                    running: true,
                    cancelling: false,
                    tone: Tone::Info,
                    status_line: t("test.waiting").to_string(),
                    diagnostic: String::new(),
                    raw: None,
                    raw_truncated: false,
                    hover: None,
                    pressed: None,
                    spin_angle: 0.0,
                });
                self.test_raw_scroll = 0.0;
                self.check = Some(CheckInFlight {
                    provider_id: pid,
                    provider_name,
                    model,
                    cancel,
                    slot,
                    join: Some(handle),
                });
                unsafe {
                    SetTimer(self.hwnd, TIMER_CHECK_ID, 100, None);
                }
                self.update_anim_timer();
                self.invalidate();
            }
            Err(e) => {
                self.toast_now(Tone::Error, &tf("toast.check_spawn_failed", &[("e", &e.to_string())]));
            }
        }
    }

    fn finish_check(&mut self, res: KeyCheckResult) {
        let Some(inf) = self.check.take() else { return };
        unsafe { KillTimer(self.hwnd, TIMER_CHECK_ID); }
        if let Some(j) = inf.join { let _ = j.join(); }
        let status = res.status;
        let summary = res.summary.clone();
        let tone = Self::tone_for(status);
        let http_status = res.http_status;
        let elapsed = res.elapsed_ms;
        let status_line = match http_status {
            Some(code) => { let code = code.to_string(); let ms = elapsed.to_string(); tf("test.http_status", &[("status", &code), ("elapsed", &ms)]) }
            None => { let ms = elapsed.to_string(); tf("test.no_http", &[("elapsed", &ms)]) }
        };
        let mut raw_truncated = false;
        let raw = res.raw_http.map(|r| {
            raw_truncated = r.truncated;
            r.body
        });
        let raw = raw.map(|mut body| {
            if body.len() > MAX_RAW_DISPLAY_BYTES {
                let mut cut = MAX_RAW_DISPLAY_BYTES;
                while !body.is_char_boundary(cut) { cut -= 1; }
                body.truncate(cut);
                raw_truncated = true;
            }
            body
        });
        let provider_name = inf.provider_name.clone();
        let model = inf.model.clone();
        self.last_check = Some(CheckShown { provider_id: inf.provider_id, provider_name: provider_name.clone(), model: model.clone(), status, summary: summary.clone() });
        // Keep the dialog that initiated this check open with the factual upstream response.
        if let Some(dialog) = self.test_result.as_mut() {
            dialog.running = false;
            dialog.cancelling = false;
            dialog.tone = tone;
            dialog.status_line = status_line;
            dialog.diagnostic = summary;
            dialog.raw = raw;
            dialog.raw_truncated = raw_truncated;
            dialog.hover = Some(Hit::TestResultButton);
            dialog.pressed = None;
        }
        self.test_raw_scroll = 0.0;
        self.update_anim_timer();
        self.invalidate();
    }

    fn poll_check(&mut self) {
        let taken = match self.check.as_ref() {
            None => {
                unsafe {
                    KillTimer(self.hwnd, TIMER_CHECK_ID);
                }
                return;
            }
            Some(inf) => match inf.slot.lock() {
                Ok(mut g) => g.take(),
                Err(_) => None,
            },
        };
        if let Some(res) = taken {
            self.finish_check(res);
        }
    }

    fn on_cancel_check_clicked(&mut self) {
        if let Some(inf) = self.check.as_ref() {
            inf.cancel.store(true, Ordering::SeqCst);
            if let Some(d) = self.test_result.as_mut() { d.cancelling = true; }
            self.invalidate();
        }
    }

    fn close_test_result(&mut self) {
        if self.check.is_some() { return; }
        self.test_result = None;
        self.test_raw_scroll = 0.0;
        self.hover = None;
        self.pressed = None;
        self.update_anim_timer();
        self.invalidate();
    }

    fn on_apply_clicked(&mut self) {
        if self.check.is_some() || self.apply_in_flight.is_some() || self.apply_success_until.is_some() {
            return;
        }
        let Some(pid) = self.selected_provider else {
            self.toast_now(Tone::Warning, t("toast.select_provider_model"));
            return;
        };
        let Some(model) = self.selected_model.clone() else {
            self.toast_now(Tone::Warning, t("toast.select_model_for_apply"));
            return;
        };

        self.begin_apply(pid, model, ApplyOrigin::Window);
    }

    /// Shared background apply for both the window button and tray model clicks. The worker
    /// reloads the same encrypted vault and settings paths and calls `AppService::apply`;
    /// callers guarantee no other writer is in flight while it runs.
    fn begin_apply(&mut self, pid: u64, model: String, origin: ApplyOrigin) {
        if self.apply_in_flight.is_some() {
            return;
        }
        // 真实应用包含两次可能耗时数秒的会话探测与原子写入：放到独立线程，UI 线程
        // 才能以约 60fps 驱动按钮里的进度条/流光，并在这段时间及时响应重绘与最小化。
        // 后台实例使用同一 settings/vault 路径；操作期间 UI 已禁用其他写入口，不会并发写库。
        let settings_path = self.service.settings_path().to_path_buf();
        let vault_path = self.service.vault_path().to_path_buf();
        let stage = Arc::new(AtomicU8::new(ApplyStage::Preparing.code()));
        let slot: Arc<Mutex<Option<ApplyWorkerDone>>> = Arc::new(Mutex::new(None));
        let stage2 = stage.clone();
        let slot2 = slot.clone();
        let worker_model = model.clone();
        let spawned = std::thread::Builder::new()
            .name("claude-switch-apply".to_string())
            .spawn(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut svc = match AppService::with_paths(settings_path, vault_path) {
                        Ok(svc) => svc,
                        Err(err) => {
                            return ApplyWorkerDone {
                                result: Err(ApplyError::other(tf(
                                    "err.open_store",
                                    &[("err", &err)],
                                ))),
                                service: None,
                            };
                        }
                    };
                    let mut observer = |s: ApplyStage| {
                        stage2.store(s.code(), Ordering::Release);
                    };
                    let result = svc.apply_observed(pid, &worker_model, &mut observer);
                    ApplyWorkerDone {
                        result,
                        service: Some(svc),
                    }
                }));
                let done = match outcome {
                    Ok(done) => done,
                    Err(_) => ApplyWorkerDone {
                        result: Err(ApplyError::other(t("err.apply_aborted"))),
                        service: None,
                    },
                };
                stage2.store(ApplyStage::Done.code(), Ordering::Release);
                let mut g = slot2.lock().unwrap_or_else(|e| e.into_inner());
                *g = Some(done);
            });

        match spawned {
            Ok(join) => {
                let now = Instant::now();
                self.apply_success_until = None;
                self.apply_in_flight = Some(ApplyInFlight {
                    provider_id: pid,
                    model,
                    origin,
                    started: now,
                    last_tick: now,
                    shown: 0.0,
                    stage,
                    slot,
                    join: Some(join),
                    finished: None,
                });
                self.hover = None;
                self.pressed = None;
                unsafe {
                    SetTimer(self.hwnd, TIMER_APPLY_ID, APPLY_TICK_MS, None);
                }
                self.invalidate();
            }
            Err(e) => {
                let reason = tf("err.apply_spawn_failed", &[("e", &e.to_string())]);
                if origin == ApplyOrigin::Tray {
                    self.tray_notify(
                        tray::TrayNoticeKind::Error,
                        &tf("tray.apply.failed", &[("reason", &reason)]),
                    );
                } else {
                    self.show_error_modal(apply_failed_title(), &reason);
                }
            }
        }
    }

    /// 每一帧应用计时器：回收后台结果、推进平滑进度、在合适时机切换成功绿或失败弹窗。
    fn poll_apply(&mut self) {
        let now = Instant::now();
        if self.apply_in_flight.is_none() {
            // 绿色成功态的定时收起：提前醒来时按剩余毫秒补时，避免停留近两倍时长。
            if let Some(until) = self.apply_success_until {
                if now >= until {
                    self.apply_success_until = None;
                    unsafe {
                        KillTimer(self.hwnd, TIMER_APPLY_ID);
                    }
                    self.invalidate();
                } else {
                    let left = until.saturating_duration_since(now);
                    let ms = (left.as_millis().max(1)).min(u32::MAX as u128) as u32;
                    unsafe {
                        SetTimer(self.hwnd, TIMER_APPLY_ID, ms, None);
                    }
                }
            } else {
                unsafe {
                    KillTimer(self.hwnd, TIMER_APPLY_ID);
                }
            }
            return;
        }

        // 1) 非阻塞取回后台线程的返回（结果由 worker 写入后线程立即结束）。
        let fetched = {
            let slot = self.apply_in_flight.as_ref().map(|r| r.slot.clone());
            slot.and_then(|slot| slot.lock().unwrap_or_else(|e| e.into_inner()).take())
        };
        if let Some(mut done) = fetched {
            let join = self.apply_in_flight.as_mut().and_then(|r| r.join.take());
            if let Some(join) = join {
                let _ = join.join();
            }
            // 成功和失败都交还线程内更新后的服务状态；即使失败，pending 清理/内存库也以它为准。
            if let Some(svc) = done.service.take() {
                self.service = svc;
            } else {
                // 极端兜底（后台 panic）：从磁盘重新加载，避免 UI 继续使用陈旧的内存库。
                if let Ok(svc) = AppService::with_paths(
                    self.service.settings_path().to_path_buf(),
                    self.service.vault_path().to_path_buf(),
                ) {
                    self.service = svc;
                }
            }
            if let Some(run) = self.apply_in_flight.as_mut() {
                run.finished = Some(done.result);
            }
            // 只更新实际 Claude 配置的读取，用于「当前配置」标记与失败/成功反馈。
            self.insp = self.service.inspect_claude();
        }

        // 2) 推进本帧进度。
        let (stage_code, shown, elapsed) = {
            let run = self.apply_in_flight.as_mut().unwrap();
            let elapsed = now.saturating_duration_since(run.started);
            let dt = now.saturating_duration_since(run.last_tick);
            run.last_tick = now;
            let code = run.stage.load(Ordering::Acquire);
            run.shown = advance_apply_progress(run.shown, code, elapsed, dt);
            (code, run.shown, elapsed)
        };

        // 3) 失败：立即关闭进度态并按类别弹出友好提示（不等待进度走完）。
        let failed = matches!(
            self.apply_in_flight.as_ref().and_then(|r| r.finished.as_ref()),
            Some(Err(_))
        );
        if failed {
            let run = self.apply_in_flight.take().unwrap();
            unsafe {
                KillTimer(self.hwnd, TIMER_APPLY_ID);
            }
            let err = match run.finished {
                Some(Err(err)) => err,
                _ => ApplyError::other(t("err.apply_failed_generic")),
            };
            if run.origin == ApplyOrigin::Tray {
                // A tray click must report back even while the main window is hidden: use a
                // native notification instead of a modal the user cannot see. `insp` above is
                // already refreshed from disk, so any check marks stay truthful.
                let reason = apply_failure_copy(&err).1;
                let body = tf(
                    "tray.apply.failed_target",
                    &[("model", &run.model), ("reason", &reason)],
                );
                self.apply_success_until = None;
                self.hover = None;
                self.pressed = None;
                self.tray_notify(tray::TrayNoticeKind::Error, &body);
                self.compute_geometries();
                self.update_anim_timer();
                self.invalidate();
                self.try_finish_graceful_exit();
                return;
            }
            self.complete_apply_failure(&err);
            self.try_finish_graceful_exit();
            return;
        }

        // 4) 成功：后台完成 + 进度已走满 + 至少展示一轮进度动画，才切绿色成功按钮。
        let done_ok = matches!(
            self.apply_in_flight.as_ref().and_then(|r| r.finished.as_ref()),
            Some(Ok(_))
        );
        if done_ok
            && stage_code == ApplyStage::Done.code()
            && shown >= 1.0
            && elapsed >= Duration::from_millis(APPLY_MIN_PROGRESS_MS)
        {
            let run = self.apply_in_flight.take().unwrap();
            if run.origin == ApplyOrigin::Tray {
                let already = matches!(run.finished.as_ref(), Some(Ok(outcome)) if outcome.already_active);
                let provider_name = self
                    .service
                    .provider(run.provider_id)
                    .map(|p| p.name.clone())
                    .unwrap_or_default();
                let key = if already { "tray.apply.already" } else { "tray.apply.success" };
                let body = tf(key, &[("provider", &provider_name), ("model", &run.model)]);
                self.tray_notify(tray::TrayNoticeKind::Info, &body);
            }
            self.complete_apply_success(now);
            self.try_finish_graceful_exit();
            return;
        }

        // 进度动画仍在进行：维持 ~60fps 计时器并请求下一帧重绘。
        let wait = if done_ok && elapsed < Duration::from_millis(APPLY_MIN_PROGRESS_MS) {
            let rem = Duration::from_millis(APPLY_MIN_PROGRESS_MS).saturating_sub(elapsed);
            APPLY_TICK_MS.min((rem.as_millis().max(1)) as u32).max(1)
        } else {
            APPLY_TICK_MS
        };
        unsafe {
            SetTimer(self.hwnd, TIMER_APPLY_ID, wait.max(1), None);
        }
        self.invalidate();
    }

    fn complete_apply_failure(&mut self, err: &ApplyError) {
        self.apply_success_until = None;
        self.hover = None;
        self.pressed = None;
        // 失败提示也用最新配置刷新列表标记（失败通常没有改动，但可纠正陈旧状态）。
        self.compute_geometries();
        let (title, message) = apply_failure_copy(err);
        self.show_error_modal(&title, &message);
    }

    fn complete_apply_success(&mut self, now: Instant) {
        self.apply_success_until = Some(now + Duration::from_millis(APPLY_SUCCESS_HOLD_MS));
        self.hover = None;
        self.pressed = None;
        self.compute_geometries();
        self.sync_children();
        unsafe {
            // 成功态是静态绿色按钮：只在到期时再唤醒一次，不再以 60fps 空转重绘。
            SetTimer(self.hwnd, TIMER_APPLY_ID, APPLY_SUCCESS_HOLD_MS as u32, None);
        }
        self.invalidate();
    }

    fn on_undo_clicked(&mut self) {
        if self.check.is_some() || self.apply_in_flight.is_some() {
            return;
        }
        self.dismiss_apply_success();
        let res = self.service.undo_last();
        self.refresh_all();
        self.compute_geometries();
        match res {
            Ok(rec) => {
                self.toast_now(
                    Tone::Success,
                    &tf(
                        "toast.undo_success",
                        &[("provider", &rec.provider_name), ("model", &rec.model)],
                    ),
                );
            }
            Err(e) => {
                let text = tf("modal.undo_failed", &[("e", &e.to_string())]);
                self.show_error_modal(t("modal.undo_failed_title"), &text);
            }
        }
        self.invalidate();
    }

    // -----------------------------------------------------------------------
    // 模态
    // -----------------------------------------------------------------------

    fn show_error_modal(&mut self, title: &str, message: &str) {
        let vm = ModalVm {
            icon: Icon::Alert,
            danger: true,
            title: title.to_string(),
            message: message.to_string(),
            buttons: vec![ModalButtonVm {
                label: t("btn.got_it").to_string(),
                icon: None,
                style: ButtonStyle::Primary,
                focused: true,
            }],
        };
        self.modal = Some(ModalState {
            vm,
            action: ModalAction::Error,
            focus: 0,
            hover: None,
            pressed: None,
        });
        self.focus = None;
        // 让模态先于任何后续重绘被绘制（原生输入框会被隐藏）。
        self.compute_geometries();
        self.sync_children();
        self.invalidate();
    }

    fn on_delete_clicked(&mut self) {
        if self.check.is_some() || self.fetch.is_some() || self.apply_in_flight.is_some() {
            return;
        }
        self.dismiss_apply_success();
        let Some(id) = self.selected_provider else { return };
        let Some(p) = self.service.provider(id) else { return };
        let (name, count) = (p.name.clone(), p.models.len());
        let message = tnf(
            "modal.delete.message",
            count,
            &[("name", &name)],
        );
        let vm = ModalVm {
            icon: Icon::Trash,
            danger: true,
            title: t("modal.delete.title").to_string(),
            message,
            buttons: vec![
                ModalButtonVm {
                    label: t("btn.cancel").to_string(),
                    icon: None,
                    style: ButtonStyle::Ghost,
                    focused: false,
                },
                ModalButtonVm {
                    label: t("btn.delete").to_string(),
                    icon: Some(Icon::Trash),
                    style: ButtonStyle::Danger,
                    focused: true,
                },
            ],
        };
        self.modal = Some(ModalState {
            vm,
            action: ModalAction::DeleteProvider(id),
            focus: 1,
            hover: None,
            pressed: None,
        });
        self.compute_geometries();
        self.sync_children();
        self.invalidate();
    }

    fn set_modal_focus(&mut self, idx: usize) {
        if let Some(m) = self.modal.as_mut() {
            let n = m.vm.buttons.len();
            if n == 0 {
                return;
            }
            m.focus = idx % n;
            for (i, b) in m.vm.buttons.iter_mut().enumerate() {
                b.focused = i == m.focus;
            }
        }
    }

    fn cycle_modal_focus(&mut self, delta: i32) {
        let Some(m) = self.modal.as_ref() else { return };
        let n = m.vm.buttons.len();
        if n == 0 {
            return;
        }
        let cur = m.focus as i32;
        let next = (cur + delta).rem_euclid(n as i32) as usize;
        self.set_modal_focus(next);
        self.invalidate();
    }

    fn close_modal(&mut self) {
        self.modal = None;
        self.invalidate();
    }

    fn activate_modal(&mut self, index: usize) {
        let Some(m) = self.modal.take() else { return };
        match m.action {
            ModalAction::DeleteProvider(id) => {
                if index == 1 {
                    self.delete_provider_now(id);
                }
            }
            ModalAction::TemplateConfirm(idx) => {
                // 0 = 取消（默认焦点）；只有明确点击/激活「使用模板」才替换当前草稿。
                if index == 1 {
                    self.apply_template(idx);
                }
            }
            ModalAction::InjectorConfirm { allow_takeover, allow_bypass } => {
                // 0 = cancel. Only an explicit confirmation arms the risk flags.
                if index == 1 {
                    self.execute_injector_update(allow_takeover, allow_bypass);
                }
            }
            ModalAction::Error => {}
        }
        self.sync_children();
        self.invalidate();
    }

    fn delete_provider_now(&mut self, id: u64) {
        let name = self
            .service
            .provider(id)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        match self.service.delete_provider(id) {
            Ok(()) => {
                if self.selected_provider == Some(id) {
                    self.selected_provider = None;
                    self.selected_model = None;
                }
                self.refresh_all();
                self.compute_geometries();
                self.toast_now(Tone::Success, &tf("toast.provider_deleted", &[("name", &name)]));
            }
            Err(e) => {
                self.show_error_modal(t("modal.delete_failed.title"), &tf("modal.delete_failed", &[("e", &e.to_string())]));
            }
        }
    }

    // -----------------------------------------------------------------------
    // 键盘
    // -----------------------------------------------------------------------

    /// 模板下拉展开期间的键盘导航。菜单吞掉所有按键，避免把方向键/回车泄漏到表单。
    fn handle_template_menu_key(&mut self, vk: u16) -> bool {
        const PAGE_ROWS: usize = 8;
        let n = templates::all().len();
        if n == 0 {
            self.close_template_menu();
            return true;
        }
        let cur = self.tpl_menu_focus.min(n - 1);
        let next = match vk {
            VK_ESCAPE => {
                self.close_template_menu();
                return true;
            }
            VK_RETURN | VK_SPACE => {
                self.choose_template(cur);
                return true;
            }
            VK_UP => (cur + n - 1) % n,
            VK_DOWN => (cur + 1) % n,
            VK_HOME => 0,
            VK_END => n - 1,
            VK_PRIOR => cur.saturating_sub(PAGE_ROWS),
            VK_NEXT => (cur + PAGE_ROWS).min(n - 1),
            _ => return true,
        };
        self.tpl_menu_focus = next;
        if let Some(g) = self.edit_geo.as_ref() {
            self.tpl_menu_scroll = view_editor::template_scroll_for_focus(
                g.tpl_select,
                self.client_w,
                self.client_h,
                self.tpl_menu_scroll,
                next,
            );
        }
        // 键盘操作后高亮跟随键盘焦点，而不是停在鼠标先前悬停的行上。
        self.hover = Some(Hit::TemplateItem(next));
        self.toast_hover_close = false;
        self.invalidate();
        true
    }

    fn handle_escape(&mut self) -> bool {
        if self.lang_menu_open {
            self.close_lang_menu();
            return true;
        }
        if self.ctx_menu.is_some() {
            self.ctx_menu = None; self.hover = None; self.pressed = None; self.invalidate(); return true;
        }
        if self.test_result.is_some() {
            if self.check.is_some() { self.on_cancel_check_clicked(); } else { self.close_test_result(); }
            return true;
        }
        if self.modal.is_some() {
            self.close_modal();
            return true;
        }
        if self.settings_open { self.close_settings(); return true; }
        if self.tools_open {
            if self.tools_install.is_none() {
                self.close_tools();
            }
            return true;
        }
        if self.tpl_menu_open {
            self.close_template_menu();
            return true;
        }
        if self.toast.is_some() {
            self.hide_toast();
            return true;
        }
        if self.page == PAGE_EDIT {
            if self.fetch.is_some() || self.check.is_some() {
                return true;
            }
            self.leave_editor();
            return true;
        }
        if self.focus.is_some() {
            self.focus = None;
            self.invalidate();
            return true;
        }
        false
    }

    fn native_focus_index(&self) -> Option<usize> {
        let cur = unsafe { GetFocus() };
        if cur.is_null() {
            return None;
        }
        edits_of(self).iter().position(|h| *h == cur)
    }

    fn main_focus_list(&self) -> Vec<Focus> {
        let vm = self.make_main_vm();
        let mut list = Vec::new();
        if vm.enabled.refresh {
            list.push(Focus::Refresh);
        }
        if vm.enabled.settings {
            list.push(Focus::Settings);
        }
        if vm.enabled.tools {
            list.push(Focus::Tools);
        }
        if vm.enabled.add {
            list.push(Focus::AddProvider);
        }
        if vm.hero.can_copy_base { list.push(Focus::CopyBaseUrl); }
        if vm.hero.can_copy_key { list.push(Focus::CopyAuthKey); }
        list.push(Focus::ProviderList);
        if vm.enabled.edit {
            list.push(Focus::EditProvider);
        }
        if vm.enabled.delete {
            list.push(Focus::DeleteProvider);
        }
        list.push(Focus::ModelList);
        if vm.enabled.undo {
            list.push(Focus::Undo);
        }
        if vm.enabled.apply {
            list.push(Focus::Apply);
        }
        list
    }

    fn tab_main(&mut self, shift: bool) {
        let list = self.main_focus_list();
        if list.is_empty() {
            return;
        }
        let cur = self.focus.and_then(|f| list.iter().position(|x| *x == f));
        let next = match (cur, shift) {
            (Some(i), false) => (i + 1) % list.len(),
            (Some(i), true) => (i + list.len() - 1) % list.len(),
            (None, false) => 0,
            (None, true) => list.len() - 1,
        };
        self.focus = Some(list[next]);
        unsafe {
            SetFocus(self.hwnd);
        }
        self.invalidate();
    }

    fn editor_tab_list(&self) -> Vec<TabItem> {
        let evm = self.make_editor_vm();
        let mut list = Vec::new();
        if !evm.editing && evm.template_enabled {
            list.push(TabItem::SelfDrawn(Focus::EditTemplate));
        }
        list.push(TabItem::Native(self.h_name));
        list.push(TabItem::Native(self.h_url));
        list.push(TabItem::Native(self.h_models_url));
        if evm.enabled.auth {
            list.push(TabItem::SelfDrawn(Focus::EditAuth));
        }
        list.push(TabItem::Native(self.h_key));
        if evm.editing && evm.enabled.copy {
            list.push(TabItem::SelfDrawn(Focus::CopyKey));
        }
        let catalog_visual = evm.catalog.as_ref().is_some_and(|c| !c.text_mode);
        if catalog_visual {
            if evm.enabled.auth { list.push(TabItem::SelfDrawn(Focus::CatalogSearch)); }
        } else {
            list.push(TabItem::Native(self.h_models));
        }
        if evm.catalog.as_ref().is_some_and(|c| !c.text_mode && c.enabled && c.selected > 0) && evm.enabled.fetch {
            list.push(TabItem::SelfDrawn(Focus::CatalogDeselectAll));
        }
        if evm.catalog.is_some() && evm.enabled.fetch {
            list.push(TabItem::SelfDrawn(Focus::CatalogToggleText));
        }
        if evm.enabled.fetch {
            list.push(TabItem::SelfDrawn(Focus::FetchModels));
        }
        if evm.enabled.fetch && evm.suggested_models_label.is_some() {
            list.push(TabItem::SelfDrawn(Focus::UseSuggestedModels));
        }
        if evm.enabled.cancel {
            list.push(TabItem::SelfDrawn(Focus::CancelEdit));
        }
        if evm.enabled.save {
            list.push(TabItem::SelfDrawn(Focus::Save));
        }
        list
    }

    fn tab_editor(&mut self, shift: bool) {
        let list = self.editor_tab_list();
        if list.is_empty() {
            return;
        }
        let native = self.native_focus_index();
        let cur = if let Some(i) = native {
            list.iter().position(|t| *t == TabItem::Native(edits_of(self)[i]))
        } else {
            self.focus.and_then(|f| list.iter().position(|t| *t == TabItem::SelfDrawn(f)))
        };
        let next = match (cur, shift) {
            (Some(i), false) => (i + 1) % list.len(),
            (Some(i), true) => (i + list.len() - 1) % list.len(),
            (None, false) => 0,
            (None, true) => list.len() - 1,
        };
        match list[next] {
            TabItem::Native(h) => {
                self.focus = None;
                unsafe {
                    SetFocus(h);
                }
            }
            TabItem::SelfDrawn(f) => {
                self.focus = Some(f);
                unsafe {
                    SetFocus(self.hwnd);
                }
            }
        }
        self.invalidate();
    }

    fn arrow_key(&mut self, vk: u16) -> bool {
        if self.modal.is_some() {
            return false;
        }
        match self.focus {
            Some(Focus::ProviderList) => {
                let n = visible_providers(self.service.providers()).len();
                if n == 0 {
                    return true;
                }
                let cur = self
                    .selected_provider
                    .and_then(|id| visible_providers(self.service.providers()).iter().position(|p| p.id == id))
                    .unwrap_or(0) as i32;
                let next = match vk {
                    VK_DOWN => (cur + 1).min(n as i32 - 1),
                    VK_UP => (cur - 1).max(0),
                    _ => return true,
                };
                self.select_provider_index(next as usize);
                self.invalidate();
                true
            }
            Some(Focus::ModelList) => {
                let models: Vec<String> = self
                    .selected_provider
                    .and_then(|id| self.service.provider(id))
                    .map(|p| p.models.clone())
                    .unwrap_or_default();
                if models.is_empty() {
                    return true;
                }
                let cur = self
                    .selected_model
                    .as_ref()
                    .and_then(|m| models.iter().position(|x| x == m))
                    .unwrap_or(0) as i32;
                let next = match vk {
                    VK_DOWN => (cur + 1).min(models.len() as i32 - 1),
                    VK_UP => (cur - 1).max(0),
                    _ => return true,
                };
                self.select_model_index(next as usize);
                self.invalidate();
                true
            }
            Some(Focus::EditAuth) => {
                if matches!(vk, VK_DOWN | VK_UP | VK_LEFT | VK_RIGHT | VK_SPACE) && self.fetch.is_none() {
                    self.toggle_auth();
                }
                true
            }
            Some(Focus::EditTemplate) => {
                if matches!(vk, VK_DOWN | VK_UP | VK_LEFT | VK_RIGHT) {
                    self.open_template_menu();
                }
                true
            }
            Some(Focus::UseSuggestedModels) => true,
            _ => false,
        }
    }

    fn activate_focus(&mut self) {
        let Some(f) = self.focus else { return };
        match f {
            Focus::Refresh => self.on_refresh_clicked(),
            Focus::AddProvider => self.on_add_clicked(),
            Focus::ProviderList => {
                if self.check.is_none() {
                    self.on_edit_clicked();
                }
            }
            Focus::EditProvider => self.on_edit_clicked(),
            Focus::DeleteProvider => self.on_delete_clicked(),
            Focus::ModelList => {}
            Focus::Undo => self.on_undo_clicked(),
            Focus::Apply => self.on_apply_clicked(),
            Focus::Settings => self.open_settings(),
            Focus::Tools => {
                self.open_tools();
                if self.tools_open {
                    self.tools_focus_visible = true;
                    self.invalidate();
                }
            }
            Focus::Test => {},
            Focus::CopyBaseUrl => self.on_copy_hero_base(),
            Focus::CopyAuthKey => self.on_copy_hero_auth(),
            Focus::EditAuth => self.toggle_auth(),
            Focus::CopyKey => self.on_copy_key_clicked(),
            Focus::FetchModels => self.on_fetch_models_clicked(),
            Focus::CatalogToggleText => self.toggle_catalog_text_mode(),
            Focus::CatalogDeselectAll => self.deselect_all_catalog_models(),
            Focus::CatalogSearch => {}
            Focus::EditTemplate => self.open_template_menu(),
            Focus::UseSuggestedModels => self.on_use_suggested_models(),
            Focus::CancelEdit => self.on_cancel_edit(),
            Focus::Save => self.on_editor_save(),
            Focus::EditName => unsafe {
                SetFocus(self.h_name);
            },
            Focus::EditUrl => unsafe {
                SetFocus(self.h_url);
            },
            Focus::EditModelsUrl => unsafe {
                SetFocus(self.h_models_url);
            },
            Focus::EditKey => unsafe {
                SetFocus(self.h_key);
            },
            Focus::EditModels => unsafe {
                SetFocus(self.h_models);
            },
            Focus::ToastClose => self.hide_toast(),
            Focus::ModalButton(i) => self.activate_modal(i),
        }
    }

    /// 消息循环里的预分发键盘处理；返回 true 表示已消费该按键。
    fn settings_native_hwnd(&self, index: usize) -> Option<HWND> {
        let h = match index {
            SETTINGS_FOCUS_PROXY_HOST => self.h_proxy_host,
            SETTINGS_FOCUS_PROXY_PORT => self.h_proxy_port,
            SETTINGS_FOCUS_PROXY_USERNAME => self.h_proxy_user,
            SETTINGS_FOCUS_PROXY_PASSWORD => self.h_proxy_pass,
            _ => return None,
        };
        (!h.is_null()).then_some(h)
    }

    fn settings_focusable(&self) -> Vec<usize> {
        let mut list = vec![SETTINGS_FOCUS_LANGUAGE, SETTINGS_FOCUS_AUTOSTART];
        // The tray row sits between autostart and mask keys. While autostart is off it is
        // greyed out, so it also leaves the keyboard traversal order.
        if self.autostart_on {
            list.push(SETTINGS_FOCUS_TRAY);
        }
        list.extend([SETTINGS_FOCUS_MASK, SETTINGS_FOCUS_PROXY_ENABLE]);
        if self.proxy.enabled {
            // The collapsed card hides the scheme selector together with its fields and test.
            list.extend([
                SETTINGS_FOCUS_PROXY_SCHEME,
                SETTINGS_FOCUS_PROXY_HOST,
                SETTINGS_FOCUS_PROXY_PORT,
                SETTINGS_FOCUS_PROXY_USERNAME,
                SETTINGS_FOCUS_PROXY_PASSWORD,
                SETTINGS_FOCUS_PROXY_TEST,
            ]);
        }
        list.extend([SETTINGS_FOCUS_UPDATE, SETTINGS_FOCUS_AUTO_UPDATE]);
        if self.settings_skip_visible() {
            list.push(SETTINGS_FOCUS_SKIP_UPDATE);
        }
        list.push(SETTINGS_FOCUS_DONE);
        list
    }

    fn cycle_settings_focus(&mut self, delta: i32) {
        if !self.settings_open {
            return;
        }
        let list = self.settings_focusable();
        let cur = self.settings_focus.min(SETTINGS_FOCUS_COUNT - 1);
        let next = match list.iter().position(|&i| i == cur) {
            Some(i) => list[(i as i32 + delta).rem_euclid(list.len() as i32) as usize],
            None => {
                if delta >= 0 {
                    *list.iter().find(|&&i| i > cur).unwrap_or(&list[0])
                } else {
                    *list.iter().rev().find(|&&i| i < cur).unwrap_or(list.last().unwrap())
                }
            }
        };
        self.settings_focus = next;
        self.settings_focus_visible = true;
        match self.settings_native_hwnd(next) {
            Some(h) => {
                unsafe { SetFocus(h); }
            }
            None => {
                if !self.hwnd.is_null() {
                    unsafe { SetFocus(self.hwnd); }
                }
            }
        }
        self.invalidate();
    }

    fn settings_activate_focus(&mut self) {
        // Activating with Enter/Space is keyboard use: reveal the ring even if the same control
        // was last focused by pointer. A rebuild is queued when visibility actually changes so
        // actions that otherwise repaint only their own control still clear/draw the ring.
        if !self.settings_focus_visible {
            self.settings_focus_visible = true;
            self.invalidate();
        }
        match self.settings_focus {
            SETTINGS_FOCUS_LANGUAGE => {
                self.lang_menu_open = true;
                self.lang_menu_focus = i18n::current_lang().index();
                self.hover = Some(Hit::SettingsLanguage);
                self.invalidate();
            }
            SETTINGS_FOCUS_AUTOSTART => self.on_autostart_clicked(),
            SETTINGS_FOCUS_TRAY if self.autostart_on => self.toggle_minimize_to_tray(),
            SETTINGS_FOCUS_MASK => self.toggle_mask_keys(),
            SETTINGS_FOCUS_PROXY_ENABLE => self.on_proxy_enable_clicked(),
            SETTINGS_FOCUS_PROXY_SCHEME if self.proxy.enabled => {
                let next = if self.proxy.scheme == ProxyScheme::Socks5 { ProxyScheme::Http } else { ProxyScheme::Socks5 };
                self.select_proxy_scheme(next);
            }
            SETTINGS_FOCUS_PROXY_HOST | SETTINGS_FOCUS_PROXY_PORT | SETTINGS_FOCUS_PROXY_USERNAME | SETTINGS_FOCUS_PROXY_PASSWORD => {
                if let Some(h) = self.settings_native_hwnd(self.settings_focus) {
                    unsafe { SetFocus(h); }
                }
            }
            SETTINGS_FOCUS_PROXY_TEST => self.on_proxy_test_clicked(),
            SETTINGS_FOCUS_UPDATE => self.on_update_clicked(),
            SETTINGS_FOCUS_AUTO_UPDATE => self.toggle_auto_update_check(),
            SETTINGS_FOCUS_SKIP_UPDATE if self.settings_skip_visible() => self.toggle_skip_update_version(),
            SETTINGS_FOCUS_DONE => self.close_settings(),
            _ => {}
        }
    }

    /// The real native EDIT currently owning keyboard focus, if any. Used only to deliver
    /// messages that were posted/sent to the owner-drawn main HWND while an EDIT has focus.
    fn focused_native_child(&self) -> Option<HWND> {
        if self.hwnd.is_null() {
            return None;
        }
        let focused = unsafe { GetFocus() };
        if focused.is_null() {
            return None;
        }
        [
            self.h_name, self.h_url, self.h_models_url, self.h_key, self.h_models,
            self.h_proxy_host, self.h_proxy_port, self.h_proxy_user, self.h_proxy_pass,
            self.h_export_path, self.h_export_pass, self.h_import_path, self.h_import_pass,
            self.h_reader,
        ]
        .into_iter()
        .find(|h| !h.is_null() && *h == focused)
    }

    /// Physical keyboard input already targets the focused child EDIT. A background
    /// PostMessage(user32) WM_CHAR/SendMessage to the main window does not, so relay it to the
    /// real edit; this keeps background typing, Backspace and multiline input on the same
    /// native buffer and EN_CHANGE pipeline as window-directed hardware input.
    fn relay_focused_char(&self, wparam: usize, lparam: isize) -> bool {
        let Some(target) = self.focused_native_child() else {
            return false;
        };
        unsafe {
            SendMessageW(target, WM_CHAR, wparam, lparam);
        }
        true
    }

    fn relay_focused_control(&self, msg: u32, wparam: usize, lparam: isize) -> bool {
        let Some(target) = self.focused_native_child() else {
            return false;
        };
        unsafe {
            SendMessageW(target, msg, wparam, lparam);
        }
        true
    }

    fn handle_pre_key(&mut self, vk: u16, shift: bool) -> bool {
        if self.lang_menu_open {
            let n = Lang::ALL.len();
            match vk {
                VK_ESCAPE => self.close_lang_menu(),
                VK_UP => {
                    self.lang_menu_focus = (self.lang_menu_focus + n - 1) % n;
                    self.invalidate();
                }
                VK_DOWN => {
                    self.lang_menu_focus = (self.lang_menu_focus + 1) % n;
                    self.invalidate();
                }
                VK_RETURN | VK_SPACE => {
                    let idx = self.lang_menu_focus.min(n - 1);
                    self.select_language(Lang::ALL[idx]);
                }
                _ => {}
            }
            return true;
        }
        if self.ctx_menu.is_some() {
            match vk {
                VK_ESCAPE => { self.ctx_menu = None; self.hover = None; self.pressed = None; self.invalidate(); }
                VK_RETURN | VK_SPACE => { self.ctx_menu = None; self.hover = None; self.pressed = None; self.on_test_clicked(); }
                VK_UP | VK_DOWN => {}
                _ => {}
            }
            return true;
        }
        // Confirmation dialogs can sit above the Tools overlay; they own keys until dismissed.
        if self.modal.is_some() {
            match vk {
                VK_ESCAPE => self.close_modal(),
                VK_TAB => self.cycle_modal_focus(if shift { -1 } else { 1 }),
                VK_LEFT | VK_UP => self.cycle_modal_focus(-1),
                VK_RIGHT | VK_DOWN => self.cycle_modal_focus(1),
                VK_RETURN | VK_SPACE => {
                    let i = self.modal.as_ref().map(|m| m.focus).unwrap_or(0);
                    self.activate_modal(i);
                }
                _ => {}
            }
            return true;
        }
        // The read-only reader is topmost. When its native EDIT has focus, let the EDIT handle
        // arrows, Home/End/PgUp/PgDn, Ctrl+A and Ctrl+C (selection copy); intercept only Esc.
        if self.tools_reader.is_some() {
            let native_focused = self.tools_reader.as_ref().is_some_and(|r| r.native_text)
                && !self.h_reader.is_null()
                && unsafe { GetFocus() } == self.h_reader;
            if native_focused {
                if vk == VK_ESCAPE {
                    self.close_reader();
                    return true;
                }
                return false;
            }
            let ctrl = unsafe { GetKeyState(VK_CONTROL as i32) } < 0;
            match vk {
                VK_ESCAPE => self.close_reader(),
                VK_RETURN | VK_SPACE => self.reader_copy_all(),
                0x43 if ctrl => self.reader_copy_all(), // Canvas/fallback focus: Copy all (native EDIT handles selection copy itself)
                VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT | VK_HOME | VK_END => {
                    let delta = self.tools_reader.as_ref().map(|reader| {
                        let g = settings_reader_layout(self.client_w, self.client_h, reader);
                        match vk {
                            VK_UP => -g.line_h,
                            VK_DOWN => g.line_h,
                            VK_PRIOR => -g.view.h,
                            VK_NEXT => g.view.h,
                            VK_HOME => -g.max_scroll,
                            _ => g.max_scroll,
                        }
                    }).unwrap_or(0.0);
                    self.scroll_reader(delta);
                }
                _ => {}
            }
            return true;
        }
        if self.test_result.is_some() {
            match vk {
                VK_ESCAPE => { if self.check.is_some() { self.on_cancel_check_clicked(); } else { self.close_test_result(); } }
                VK_RETURN | VK_SPACE => { if self.check.is_some() { self.on_cancel_check_clicked(); } else { self.close_test_result(); } }
                VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT | VK_HOME | VK_END => {
                    if let Some(vm) = self.test_result.as_ref() {
                        let g = test_result_layout(self.client_w, self.client_h, vm, self.test_raw_scroll);
                        let delta = match vk { VK_UP => -g.raw_line_h, VK_DOWN => g.raw_line_h, VK_PRIOR => -g.raw_view.h, VK_NEXT => g.raw_view.h, VK_HOME => -g.raw_max_scroll, _ => g.raw_max_scroll };
                        let next = (g.scroll + delta).clamp(0.0, g.raw_max_scroll);
                        if (next - self.test_raw_scroll).abs() > 0.01 { self.test_raw_scroll = next; self.invalidate(); }
                    }
                }
                _ => {}
            }
            return true;
        }
        if self.tools_open {
            // While a native export EDIT has real focus, leave characters, arrows, Home/End,
            // selection and clipboard shortcuts to the EDIT. Intercept only dialog-level keys.
            if self.tools_export_native_focus().is_some() {
                match vk {
                    VK_ESCAPE => self.close_tools(),
                    VK_TAB => self.cycle_tools_focus(if shift { -1 } else { 1 }),
                    VK_RETURN => {
                        if self.tools_export_mode == TransferMode::Import {
                            self.on_tools_import_submit();
                        } else {
                            self.on_tools_export_submit();
                        }
                    }
                    _ => return false,
                }
                return true;
            }
            // Tab/arrows/Enter/Space are keyboard navigation: show the focus ring again even
            // if the dialog was opened or last used with the mouse.
            if matches!(vk, VK_TAB | VK_DOWN | VK_RIGHT | VK_UP | VK_LEFT | VK_RETURN | VK_SPACE) && !self.tools_focus_visible {
                self.tools_focus_visible = true;
                self.invalidate();
            }
            let vm = self.make_tools_vm();
            let g = tools_layout(self.client_w, self.client_h, &vm);
            let targets = g.focus_targets(&vm);
            let n = targets.len();
            let dropdown_open = vm.injector.as_ref().is_some_and(|i| i.open_row.is_some()) && g.injector.is_some();
            match vk {
                VK_ESCAPE if dropdown_open => self.close_inject_dropdown(),
                VK_ESCAPE => {
                    if self.tools_install.is_none() && !self.transfer_busy() {
                        self.close_tools();
                    }
                }
                VK_TAB if shift => {
                    if n > 0 {
                        let next = (self.tools_focus.min(n - 1) + n - 1) % n;
                        self.set_tools_focus_index(&targets, next);
                    }
                }
                VK_TAB | VK_DOWN | VK_RIGHT => {
                    if n > 0 {
                        let next = (self.tools_focus.min(n - 1) + 1) % n;
                        self.set_tools_focus_index(&targets, next);
                    }
                }
                VK_UP | VK_LEFT => {
                    if n > 0 {
                        let next = (self.tools_focus.min(n - 1) + n - 1) % n;
                        self.set_tools_focus_index(&targets, next);
                    }
                }
                // Only live focus targets exist here: a disabled Recheck is never activated,
                // while Copy path and Done/Close stay usable during a background update check.
                VK_RETURN | VK_SPACE => self.tools_activate_focus(),
                _ => {}
            }
            return true;
        }
        if self.settings_open {
            // While a native proxy field has keyboard focus, leave character input, arrows,
            // Home/End, selection and clipboard shortcuts to the EDIT. Only dialog-level
            // Escape, Tab traversal and Enter (run the proxy test) are intercepted.
            if self.proxy_native_focus().is_some() {
                match vk {
                    VK_ESCAPE => self.close_settings(),
                    VK_TAB => self.cycle_settings_focus(if shift { -1 } else { 1 }),
                    VK_RETURN => self.on_proxy_test_clicked(),
                    _ => return false,
                }
                return true;
            }
            match vk {
                VK_ESCAPE => self.close_settings(),
                // Shift+Tab walks backward from self-drawn controls just like it does from a
                // native proxy field; plain Tab, Down and Right move forward.
                VK_TAB => self.cycle_settings_focus(if shift { -1 } else { 1 }),
                VK_DOWN | VK_RIGHT => {
                    if self.settings_focus == SETTINGS_FOCUS_PROXY_SCHEME && vk == VK_RIGHT {
                        self.select_proxy_scheme(ProxyScheme::Http);
                    } else {
                        self.cycle_settings_focus(1);
                    }
                }
                VK_UP | VK_LEFT => {
                    if self.settings_focus == SETTINGS_FOCUS_PROXY_SCHEME && vk == VK_LEFT {
                        self.select_proxy_scheme(ProxyScheme::Socks5);
                    } else {
                        self.cycle_settings_focus(-1);
                    }
                }
                VK_RETURN | VK_SPACE => self.settings_activate_focus(),
                _ => {}
            }
            return true;
        }
        if self.tpl_menu_open {
            return self.handle_template_menu_key(vk);
        }
        if vk == VK_ESCAPE {
            if self.page == PAGE_EDIT && self.focus == Some(Focus::CatalogSearch) {
                if self.catalog.as_ref().is_some_and(|c| !c.query.is_empty()) {
                    if let Some(st) = self.catalog.as_mut() { st.query.clear(); st.scroll = 0.0; }
                    self.on_catalog_search_changed();
                } else {
                    self.focus = None;
                    self.invalidate();
                }
                return true;
            }
            return self.handle_escape();
        }
        if vk == VK_TAB {
            if self.page == PAGE_EDIT {
                self.tab_editor(shift);
                return true;
            }
            if self.page == PAGE_MAIN {
                self.tab_main(shift);
                return true;
            }
            return false;
        }
        if self.native_focus_index().is_some() {
            return false;
        }
        if self.page == PAGE_EDIT && self.focus == Some(Focus::CatalogSearch) {
            // Printable characters and Backspace are delivered as WM_CHAR after translation.
            match vk {
                VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT | VK_HOME | VK_END => {
                    if let (Some(g), Some(cat)) = (self.edit_geo.as_ref(), self.make_editor_vm().catalog) {
                        if let Some(cg) = g.catalog.as_ref() {
                            let delta = match vk { VK_UP => -CATALOG_MODEL_H, VK_DOWN => CATALOG_MODEL_H, VK_PRIOR => -cg.viewport.h, VK_NEXT => cg.viewport.h, VK_HOME => -cg.max_scroll, _ => cg.max_scroll };
                            let _ = cat;
                            if let Some(st) = self.catalog.as_mut() { st.scroll = (cg.scroll + delta).clamp(0.0, cg.max_scroll); }
                            self.invalidate();
                        }
                    }
                    return true;
                }
                VK_RETURN => return true,
                _ => return false,
            }
        }
        match vk {
            VK_PRIOR | VK_NEXT | VK_HOME | VK_END => self.page_key(vk),
            VK_RETURN | VK_SPACE => {
                if self.focus.is_some() {
                    self.activate_focus();
                    return true;
                }
                false
            }
            VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT => self.arrow_key(vk),
            _ => false,
        }
    }

    /// 页面级键盘滚动（PageUp / PageDown / Home / End）。原生桌面窗口不画常驻滚动条：
    /// 整页滚动由滚轮与本组按键驱动，列表内滚动仍用滚轮与方向键。
    /// 原生 EDIT 聚焦时 `handle_pre_key` 在调用本方法之前已返回 false，把这些键留给输入框。
    fn page_key(&mut self, vk: u16) -> bool {
        // 主界面始终可翻页；编辑表单在常规视口 max_scroll=0，按键不会移动它。
        // 仅当受工作区高度限制、原生标题栏之外放不下自然表单时，编辑页才响应整页滚动。
        let (current, max_scroll, viewport_h) = if self.page == PAGE_MAIN {
            let Some(g) = self.main_geo.as_ref() else { return false };
            (self.main_scroll, g.max_scroll, g.height)
        } else {
            let Some(g) = self.edit_geo.as_ref() else { return false };
            if g.max_scroll <= 0.0 {
                return false;
            }
            (self.edit_scroll, g.max_scroll, g.height)
        };
        let Some(target) = page_scroll_target(vk, current, max_scroll, viewport_h) else {
            return false;
        };
        if (target - current).abs() > 0.01 {
            if self.page == PAGE_MAIN {
                self.main_scroll = target;
            } else {
                self.edit_scroll = target;
                self.hover = None;
                self.compute_geometries();
                self.sync_children();
            }
            self.invalidate();
        }
        true
    }

    // -----------------------------------------------------------------------
    // 消息
    // -----------------------------------------------------------------------

    fn on_timer(&mut self, id: usize) {
        match id {
            TIMER_CHECK_ID => self.poll_check(),
            TIMER_FETCH_ID => self.poll_fetch(),
            TIMER_UPDATE_ID => self.poll_update(),
            TIMER_PROXY_ID => self.poll_proxy_test(),
            TIMER_TOOLS_ID => self.poll_tools(),
            TIMER_COPY_ID => {
                unsafe {
                    KillTimer(self.hwnd, TIMER_COPY_ID);
                }
                self.copied = false;
                self.hero_copied = None;
                self.tools_copied = false;
                if let Some(reader) = self.tools_reader.as_mut() {
                    reader.copied = false;
                }
                self.invalidate();
            }
            TIMER_TOAST_ID => {
                // 周期定时器可能比 `until` 早到几毫秒：此时不能干等下一个完整周期
                // （提示会停留近两倍时长、挡住下方命令栏），而要按剩余时间补一次定时。
                let now = Instant::now();
                let wait = self.toast.as_ref().and_then(|t| toast_rearm_ms(now, t.until));
                match wait {
                    Some(ms) => unsafe {
                        SetTimer(self.hwnd, TIMER_TOAST_ID, ms, None);
                    },
                    None => self.hide_toast(),
                }
            }
            TIMER_ANIM_ID => self.on_anim_tick(),
            TIMER_APPLY_ID => self.poll_apply(),
            _ => {}
        }
    }

    fn canvas_matches(c: &Canvas, cw: i32, ch: i32, scale: f32) -> bool {
        c.device_size() == (cw.max(1), ch.max(1)) && (c.scale() - scale).abs() < 1e-6
    }

    /// Static lower layer for Settings: the main page with neutral pointer state, optional
    /// toast, then the modal scrim. It is independent of hover/busy spinner ticks in Settings.
    fn render_dimmed_page(&mut self, c: &mut Canvas) {
        let (w, h) = c.logical_size();
        self.client_w = w;
        self.client_h = h;
        self.compute_geometries();
        c.clear(BG);
        if w < 50.0 || h < 50.0 {
            return;
        }
        let saved_hover = self.hover.take();
        let saved_pressed = self.pressed.take();
        let saved_toast_hover = std::mem::replace(&mut self.toast_hover_close, false);
        if self.page == PAGE_MAIN {
            let vm = self.make_main_vm();
            if let Some(g) = self.main_geo.clone() {
                view_main::paint_main(c, &vm, &g);
            }
        }
        if let Some(t) = self.toast.as_ref() {
            let (tr, close) = self.toast_rects_for(&t.vm);
            view_overlay::paint_toast(c, &t.vm, tr, close, false);
        }
        view_overlay::paint_modal_dim(c, w, h);
        self.hover = saved_hover;
        self.pressed = saved_pressed;
        self.toast_hover_close = saved_toast_hover;
    }

    /// Settings dialog and its language popup above an already dimmed base. No scrim/page.
    /// `fx` supplies direct-drawn knob travel; the neutral baseline always passes settled
    /// values while clipped damage passes the live wall-clock values.
    fn paint_settings_overlay(&mut self, c: &mut Canvas, fx: &SettingsFx) {
        let (w, h) = c.logical_size();
        let vm = self.make_settings_vm();
        let g = settings_layout(w, h, self.proxy.enabled);
        view_settings::paint_settings_surface_with_fx(c, &vm, &g, fx);
        if self.lang_menu_open {
            if let Some(menu) = self.lang_menu_layout() {
                let hover = match self.hover { Some(Hit::LanguageItem(i)) => Some(i), _ => None };
                view_caption::paint_language_menu(c, &menu, i18n::current_lang(), hover, Some(self.lang_menu_focus));
            }
        }
    }

    /// Settings frame fast path. Full invalidations rebuild a neutral baseline and keep it;
    /// pointer-only moves restore just the old/new hover rectangles from that baseline and
    /// repaint those clips with the live hover/pressed state. Rounded corners, ClearType and
    /// all other pixels still come from the same painters — no alternate UI renderer exists.
    fn paint_settings_retained(&mut self, hdc: HDC, cw: i32, ch: i32) {
        let now = Instant::now();
        self.paint_settings_retained_at(hdc, cw, ch, now);
    }

    /// Tools dialog above an already dimmed main page (no scrim/page).
    fn paint_tools_overlay(&mut self, c: &mut Canvas) {
        let (w, h) = c.logical_size();
        let vm = self.make_tools_vm();
        let g = tools_layout(w, h, &vm);
        view_tools::paint_tools_surface(c, &vm, &g);
        if let Some(reader) = vm.reader.as_ref() {
            let rg = settings_reader_layout(w, h, reader);
            view_tools::paint_reader(c, &vm, reader, &rg, w, h);
        }
    }

    /// Retained compositor for the Tools panel: rebuild the dimmed page only when dirty,
    /// keep a neutral pointer baseline, and repaint only old/new hover rectangles locally.
    fn paint_tools_retained(&mut self, hdc: HDC, cw: i32, ch: i32) {
        let scale = self.scale;
        let mut frame = match self.frame_surface.take() {
            Some(c) if Self::canvas_matches(&c, cw, ch, scale) => c,
            _ => Canvas::new(cw, ch, scale),
        };
        if self.tools_backdrop.as_ref().is_some_and(|c| !Self::canvas_matches(c, cw, ch, scale)) {
            self.tools_backdrop = None;
            self.page_backdrop_dirty = true;
        }
        if self.tools_baseline.as_ref().is_some_and(|c| !Self::canvas_matches(c, cw, ch, scale)) {
            self.tools_baseline = None;
            self.tools_retained = false;
        }
        let rebuild = self.repaint_full || !self.tools_retained || self.tools_baseline.is_none();
        if rebuild {
            if self.page_backdrop_dirty || self.tools_backdrop.is_none() {
                let mut backdrop = self.tools_backdrop.take().unwrap_or_else(|| Canvas::new(cw, ch, scale));
                self.render_dimmed_page(&mut backdrop);
                self.tools_backdrop = Some(backdrop);
                self.page_backdrop_dirty = false;
            }
            if let Some(backdrop) = self.tools_backdrop.as_ref() {
                frame.copy_all_from(backdrop);
            }
            let actual_hover = self.hover.take();
            let actual_pressed = self.pressed.take();
            self.paint_tools_overlay(&mut frame);
            self.hover = actual_hover;
            self.pressed = actual_pressed;
            match self.tools_baseline.as_mut() {
                Some(base) => base.copy_all_from(&frame),
                None => {
                    let mut base = Canvas::new(cw, ch, scale);
                    base.copy_all_from(&frame);
                    self.tools_baseline = Some(base);
                }
            }
            self.tools_retained = true;
            self.repaint_full = false;
            self.pending_damage.clear();
            for hit in [self.hover, self.pressed] {
                if let Some(r) = self.tools_hover_damage(hit) {
                    if !self.pending_damage.contains(&r) {
                        self.pending_damage.push(r);
                    }
                }
            }
        }
        if !self.pending_damage.is_empty() {
            let damage = std::mem::take(&mut self.pending_damage);
            if let Some(base) = self.tools_baseline.as_ref() {
                for &r in &damage {
                    frame.copy_rect_from(base, r);
                }
            }
            for &r in &damage {
                frame.push_clip(r);
                self.paint_tools_overlay(&mut frame);
                frame.pop_clip();
            }
        }
        self.sync_children();
        frame.present(hdc);
        self.frame_surface = Some(frame);
    }

    /// Clock-injected form of the retained compositor, so tests can sample exact wall-clock
    /// values of knob travel without relying on how long a debug build takes to paint.
    fn paint_settings_retained_at(&mut self, hdc: HDC, cw: i32, ch: i32, now: Instant) {
        let scale = self.scale;
        let mut frame = match self.frame_surface.take() {
            Some(c) if Self::canvas_matches(&c, cw, ch, scale) => c,
            _ => Canvas::new(cw, ch, scale),
        };
        if self.settings_backdrop.as_ref().is_some_and(|c| !Self::canvas_matches(c, cw, ch, scale)) {
            self.settings_backdrop = None;
            self.page_backdrop_dirty = true;
        }
        if self.settings_baseline.as_ref().is_some_and(|c| !Self::canvas_matches(c, cw, ch, scale)) {
            self.settings_baseline = None;
            self.settings_retained = false;
        }
        let rebuild = self.repaint_full || !self.settings_retained || self.settings_baseline.is_none();
        if rebuild {
            if self.page_backdrop_dirty || self.settings_backdrop.is_none() {
                let mut backdrop = self.settings_backdrop.take().unwrap_or_else(|| Canvas::new(cw, ch, scale));
                self.render_dimmed_page(&mut backdrop);
                self.settings_backdrop = Some(backdrop);
                self.page_backdrop_dirty = false;
            }
            if let Some(backdrop) = self.settings_backdrop.as_ref() {
                frame.copy_all_from(backdrop);
            }
            // Render a neutral pointer state into the same compositor. The baseline deliberately
            // omits both hover and pressed so restoring an old region never resurrects a stale
            // highlight or pressed tint (including after a rebuild requested between down and up).
            let actual_hover = self.hover.take();
            let actual_pressed = self.pressed.take();
            let settled = SettingsFx::settled(self.autostart_on, self.minimize_to_tray, self.mask_keys, self.proxy.enabled);
            self.paint_settings_overlay(&mut frame, &settled);
            self.hover = actual_hover;
            self.pressed = actual_pressed;
            match self.settings_baseline.as_mut() {
                Some(base) => base.copy_all_from(&frame),
                None => {
                    let mut base = Canvas::new(cw, ch, scale);
                    base.copy_all_from(&frame);
                    self.settings_baseline = Some(base);
                }
            }
            self.settings_retained = true;
            self.repaint_full = false;
            self.settings_settle_on_motion_end = false;
            self.pending_damage.clear();
            // A full rebuild can be triggered while the pointer is already over a control
            // (click, focus change, animation tick). Paint that live hover over the neutral base.
            for hit in [self.hover, self.pressed] {
                if let Some(r) = self.settings_hover_damage(hit) {
                    if !self.pending_damage.contains(&r) {
                        self.pending_damage.push(r);
                    }
                }
            }
            // A full rebuild can also happen while a knob is mid-flight (focus, busy spinner,
            // etc.). The neutral baseline is settled, so the live value must be re-overlaid
            // over each travelling control's tiny rectangle.
            if self.motion.has_stored_tween() {
                for kind in ToggleKind::ALL {
                    self.pending_damage.push(self.toggle_damage_rect(kind));
                }
            }
        }
        if !self.pending_damage.is_empty() {
            let damage = std::mem::take(&mut self.pending_damage);
            if let Some(base) = self.settings_baseline.as_ref() {
                for &r in &damage {
                    frame.copy_rect_from(base, r);
                }
            }
            // One wall-clock sample for the whole frame, so simultaneously damaged controls
            // cannot disagree about time. At/past the end this equals the real on/off values.
            let fx = self.settings_fx(now);
            for &r in &damage {
                frame.push_clip(r);
                self.paint_settings_overlay(&mut frame, &fx);
                frame.pop_clip();
            }
        }
        self.sync_children();
        frame.present(hdc);
        self.frame_surface = Some(frame);
    }

    /// Padded logical rectangle a toast entrance can touch: the pill, its soft shadow (up to
    /// 6 px below) and the full 8 px rise, plus a small antialiasing margin. All fade work is
    /// confined to this box; the rest of the 200% DPI frame is never scanned per tick.
    fn toast_entrance_area(toast: Rect) -> Rect {
        Rect::new(toast.x - 4.0, toast.y - 4.0, toast.w + 8.0, toast.h + motion::TOAST_RISE + 24.0)
    }

    fn toast_buffers_valid(&self, cw: i32, ch: i32) -> bool {
        let under_ok = self.toast_underlay.as_ref().is_some_and(|c| Self::canvas_matches(c, cw, ch, self.scale));
        let layer_ok = self.toast_layer.as_ref().is_some_and(|c| Self::canvas_matches(c, cw, ch, self.scale));
        under_ok && layer_ok
    }

    /// Render the whole page *without* the toast, keeping the real toast state intact. This is
    /// the opaque underlay used to restore only the toast's own rectangle. The normal painter
    /// is reused untouched; only the notification call is suppressed.
    fn render_toast_underlay(&mut self, c: &mut Canvas) {
        let saved = self.toast.take();
        self.render_frame(c);
        self.toast = saved;
    }

    /// Composite the entrance for the toast's local rectangle only. `layer` is reset from the
    /// underlay, receives the opaque target toast at its current rise offset, and is blended
    /// into `frame` by the eased opacity. Once progress reaches 1 the exact target pixels are
    /// copied back, the entrance is marked finished and one more ordinary frame is never
    /// needed: the cached frame already equals the settled rendering.
    fn composite_toast_entrance(&mut self, frame: &mut Canvas, now: Instant) {
        let Some(t) = self.toast.as_ref() else { return };
        let Some(start) = t.entrance else { return };
        let (toast, close) = self.toast_rects_for(&t.vm);
        let hover_close = self.toast_hover_close;
        let raw = motion::progress(start, motion::TOAST_IN_MS, now);
        let eased = motion::ease_standard(raw);
        let finished = raw >= 1.0;
        let alpha = if finished { 1.0 } else { eased };
        let dy = if finished { 0.0 } else { motion::TOAST_RISE * (1.0 - eased) };
        let raw_area = Self::toast_entrance_area(toast);
        // The toast sits near the bottom edge; its padded shadow box can extend past the
        // client area. Canvas copies/blends require an in-bounds rectangle, so clip it to
        // the frame once here (offscreen shadow pixels do not exist in either layer).
        let (lw, lh) = frame.logical_size();
        let (ax0, ay0) = (raw_area.x.max(0.0), raw_area.y.max(0.0));
        let (ax1, ay1) = (raw_area.right().min(lw), raw_area.bottom().min(lh));
        if ax1 <= ax0 || ay1 <= ay0 {
            return;
        }
        let area = Rect::new(ax0, ay0, ax1 - ax0, ay1 - ay0);
        let (Some(under), Some(layer)) = (self.toast_underlay.as_ref(), self.toast_layer.as_mut()) else { return };
        // Restore the clean underlay in the target scratch, then draw only the opaque toast
        // pixels at their current offset. The rest of `layer` is never read or written here.
        layer.copy_rect_from(under, area);
        view_overlay::paint_toast(layer, &t.vm, toast.offset(0.0, dy), close.offset(0.0, dy), hover_close);
        if finished {
            frame.copy_rect_from(layer, area);
        } else {
            // Interpolate from the clean underlay, not from the previous partially faded
            // frame. Shadows drawn into `layer` already sit on the underlay and fade with it.
            frame.copy_rect_from(under, area);
            frame.blend_rect_from(layer, area, alpha);
        }
        if finished {
            if let Some(t) = self.toast.as_mut() {
                t.entrance = None;
            }
        }
    }

    fn paint(&mut self, hdc: HDC) {
        let mut rc: RECT = unsafe { zeroed() };
        unsafe {
            GetClientRect(self.hwnd, &mut rc);
        }
        let cw = rc.right - rc.left;
        let ch = rc.bottom - rc.top;
        if cw < 1 || ch < 1 {
            return;
        }
        if self.settings_retained_active() {
            self.paint_settings_retained(hdc, cw, ch);
            return;
        }
        if self.tools_retained_active() {
            self.paint_tools_retained(hdc, cw, ch);
            return;
        }
        let mut c = match self.frame_surface.take() {
            Some(c) if Self::canvas_matches(&c, cw, ch, self.scale) => c,
            _ => Canvas::new(cw, ch, self.scale),
        };
        self.paint_page_frame(&mut c, cw, ch, Instant::now());
        c.present(hdc);
        self.frame_surface = Some(c);
        self.repaint_full = false;
        self.pending_damage.clear();
        self.settings_retained = false;
        if !self.settings_open {
            self.settings_backdrop = None;
            self.settings_baseline = None;
        }
        self.tools_retained = false;
        if !self.tools_open {
            self.tools_backdrop = None;
            self.tools_baseline = None;
        }
    }

    /// Non-Settings compositor. An entrance first paints the toast-less underlay once, then
    /// every following tick reuses the cached underlay and updates only the toast rectangle:
    /// no page repaint, no full-window blend and no text rendering outside that local box.
    fn paint_page_frame(&mut self, c: &mut Canvas, cw: i32, ch: i32, now: Instant) {
        if self.toast_entrance_stored() && !self.toast_entrance_allowed() {
            self.settle_toast_entrance();
        }
        if self.toast_entrance_stored() {
            // Only the first frame of an entrance (or one following a real state change)
            // rebuilds the underlay. Later timer ticks reuse both cached layers.
            let mut composite_at = now;
            if self.repaint_full || !self.toast_buffers_valid(cw, ch) {
                self.render_toast_underlay(c);
                let scale = self.scale;
                let mut under = match self.toast_underlay.take() {
                    Some(u) if Self::canvas_matches(&u, cw, ch, scale) => u,
                    _ => Canvas::new(cw, ch, scale),
                };
                under.copy_all_from(c);
                self.toast_underlay = Some(under);
                let layer = match self.toast_layer.take() {
                    Some(l) if Self::canvas_matches(&l, cw, ch, scale) => l,
                    _ => Canvas::new(cw, ch, scale),
                };
                self.toast_layer = Some(layer);
                // Arm a fresh entrance only now, when the underlay and scratch are ready.
                // The first visible tick can then follow immediately; a full state repaint
                // during an already-running entrance does not restart its clock.
                if let Some(t) = self.toast.as_mut() {
                    if std::mem::take(&mut t.arm_clock_on_first_paint) && t.entrance.is_some() {
                        let ready = Instant::now();
                        t.entrance = Some(ready);
                        composite_at = ready;
                    }
                }
            }
            self.composite_toast_entrance(c, composite_at);
            if !self.toast_entrance_stored() {
                // Final opaque frame is already in `c`; release the entrance scratch.
                self.toast_underlay = None;
                self.toast_layer = None;
            }
        } else {
            self.render_frame(c);
            self.toast_underlay = None;
            self.toast_layer = None;
        }
    }
}

impl Drop for UiState {
    fn drop(&mut self) {
        // Safety net for paths that never reached WM_DESTROY; idempotent after the take there.
        self.tray.take();
        if self.motion_timer_boosted {
            unsafe { timeEndPeriod(MOTION_TIMER_PERIOD_MS); }
            self.motion_timer_boosted = false;
        }
        if let Some(inf) = self.check.take() {
            inf.cancel.store(true, Ordering::SeqCst);
            if let Some(j) = inf.join {
                let _ = j.join();
            }
        }
        if let Some(inf) = self.fetch.take() {
            inf.cancel.store(true, Ordering::SeqCst);
            if let Some(j) = inf.join {
                let _ = j.join();
            }
        }
        if let Some(mut inf) = self.update_in_flight.take() {
            inf.cancel.store(true, Ordering::SeqCst);
            // Joining a manual loopback-sized check is quick; never block exit on a large
            // download or a silent launch request whose socket read is still timing out.
            if matches!(inf.kind, UpdateJobKind::Check { manual: true }) {
                if let Some(j) = inf.join.take() { let _ = j.join(); }
            }
        }
        if let Some(job) = self.tools_release.take() {
            job.cancel.store(true, Ordering::SeqCst);
            if let Some(j) = job.join { let _ = j.join(); }
        }
        if let Some(job) = self.tools_scan.take() {
            if let Some(j) = job.join { let _ = j.join(); }
        }
        // Installation is committed once spawned; wait for the official child and verification.
        if let Some(job) = self.tools_install.take() {
            if let Some(j) = job.join { let _ = j.join(); }
        }
        // 应用一旦开始就不可安全取消（可能正在原子写入配置）：退出时等后台线程完成，
        // 确保设置文件/写前日志的收尾结束再结束进程；已经 join 过的成功态这里为空操作。
        if let Some(inf) = self.apply_in_flight.take() {
            if let Some(j) = inf.join {
                let _ = j.join();
            }
        }
        unsafe {
            if !self.hfont_edit.is_null() {
                DeleteObject(self.hfont_edit as HGDIOBJ);
            }
            if !self.input_brush.is_null() {
                DeleteObject(self.input_brush as HGDIOBJ);
            }
            if !self.reader_brush.is_null() {
                DeleteObject(self.reader_brush as HGDIOBJ);
            }
        }
    }
}

/// 模型数文本（与详情里的模型数一致）。
fn model_idx_count(state: &UiState) -> usize {
    state
        .selected_provider
        .and_then(|id| state.service.provider(id))
        .map(|p| p.models.len())
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// 纯文本展示逻辑（可单测）
// ---------------------------------------------------------------------------

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn read_edit(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf: Vec<u16> = vec![0; len as usize + 2];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if n <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

fn auth_label_text(auth: AuthMode) -> &'static str {
    match auth {
        AuthMode::Bearer => t("auth.bearer"),
        AuthMode::ApiKey => t("auth.api_key"),
    }
}

fn describe_auth(auth_token: Option<&str>, api_key: Option<&str>) -> String {
    let tok = auth_token.filter(|s| !s.is_empty());
    let key = api_key.filter(|s| !s.is_empty());
    match (tok, key) {
        (Some(tok), None) => tf(
            "hero.auth_token_only",
            &[("token", mask_key(tok).as_str())],
        ),
        (None, Some(key)) => tf(
            "hero.auth_api_key_only",
            &[("key", mask_key(key).as_str())],
        ),
        (Some(tok), Some(key)) => tf(
            "hero.auth_both_ambiguous",
            &[("token", mask_key(tok).as_str()), ("key", mask_key(key).as_str())],
        ),
        (None, None) => i18n::t("value.unset").to_string(),
    }
}

/// The raw credential Claude would use: token takes precedence when both are present.
fn detected_auth_value<'a>(auth_token: Option<&'a str>, api_key: Option<&'a str>) -> Option<&'a str> {
    auth_token.filter(|s| !s.is_empty()).or_else(|| api_key.filter(|s| !s.is_empty()))
}

fn display_auth_value(token: Option<&str>, api_key: Option<&str>, mask_keys: bool) -> String {
    match detected_auth_value(token, api_key) {
        Some(v) if mask_keys => mask_key(v),
        Some(v) => v.to_string(),
        None => t("value.unset").to_string(),
    }
}

fn describe_slot_models(slots: &[ModelField]) -> String {
    let mut lines = Vec::with_capacity(slots.len() + 1);
    lines.push(t("hero.slots_summary_header").to_string());
    lines.extend(slots.iter().map(|slot| format!("  {} = {}", slot.key, slot.value)));
    lines.join("\n")
}

/// 「当前 Claude 配置」只读展示只列本工具可能修改的字段及其当前值。
fn build_config_summary(insp: &SettingsInspection, pending: bool) -> String {
    use std::fmt::Write as _;
    let mut s = String::new();

    if pending {
        s.push_str(t("summary.pending"));
    }

    let Some(d) = &insp.detected else {
        if let Some(err) = &insp.error {
            let _ = write!(s, "{}", tf("hero.warning.read_failed", &[("err", err.trim())]));
        } else if !insp.exists {
            s.push_str(t("summary.config_missing"));
        } else {
            let reason = insp
                .checks
                .iter()
                .find(|c| c.level == CheckLevel::Error)
                .map(|c| {
                    let detail = c.detail.trim();
                    if detail.is_empty() {
                        c.title.trim()
                    } else {
                        detail
                    }
                })
                .unwrap_or(t("summary.config_incomplete"));
            let _ = write!(s, "{}", tf("summary.invalid_config", &[("reason", reason)]));
        }
        return s.replace('\n', "\r\n");
    };

    let base = d.base_url.as_deref().filter(|x| !x.is_empty());
    let _ = writeln!(
        s,
        "{}",
        tf("summary.base_url", &[("value", base.unwrap_or(t("value.unset")))])
    );
    let _ = writeln!(
        s,
        "{}",
        tf(
            "summary.auth_key",
            &[("value", describe_auth(d.auth_token.as_deref(), d.api_key.as_deref()).as_str())]
        )
    );
    let _ = writeln!(
        s,
        "{}",
        tf(
            "summary.primary_model",
            &[(
                "value",
                d.primary_model
                    .as_deref()
                    .filter(|x| !x.is_empty())
                    .unwrap_or(t("value.unset"))
            )]
        )
    );
    if !d.slot_models.is_empty() {
        let _ = writeln!(s, "{}", describe_slot_models(&d.slot_models));
    }
    s.trim_end_matches('\n').replace('\n', "\r\n")
}

// 「当前配置」判定在 `service::current_provider_id`，GUI 与 CLI 共用同一份规则。

fn build_provider_details(p: &Provider) -> String {
    let models_list = match p.models_url.as_deref() {
        Some(url) if !url.is_empty() => {
            tf("details.models_url_compat", &[("url", url)])
        }
        _ => t("details.models_url_unset").to_string(),
    };
    let id = p.id.to_string();
    let count = p.models.len().to_string();
    let masked = p.masked_key();
    let endpoint = p.messages_endpoint();
    tf(
        "details.summary_template",
        &[
            ("id", &id),
            ("name", &p.name),
            ("base_url", &p.base_url),
            ("models_url", &models_list),
            ("auth", auth_label_text(p.auth)),
            ("key", &masked),
            ("count", &count),
            ("messages", &endpoint),
        ],
    )
}

/// Key 输入框当前是否只是“已保存 Key 的掩码展示”。掩码展示绝不能被当作新 Key
/// 发给模型列表接口或写回供应商库。
fn submitted_key_input(key_is_masked: bool, field_text: &str) -> &str {
    if key_is_masked {
        ""
    } else {
        field_text
    }
}

/// 编辑已有供应商时：只有用户真正输入了非空内容才替换；仅聚焦清掉掩码、或完全
/// 没聚焦，都继续使用原 Key。新增供应商没有旧 Key，空输入仍保持为空。
/// 选择另一个模板前，判断即将被替换的内容里是否包含用户自己的东西。
///
/// - 未套过模板：必须五项字段全空、认证保持默认 Bearer，才算空白草稿。
/// - 已套过模板：只有当前字段与模板刚填入的状态完全一致时，才视为「仍是模板自动填充」；
///   任意字段被手改、认证被手动切换、或已经输入 Key/写入模型（含拉取结果、主动点击的兜底）
///   都会视为用户内容，切换前需要确认，避免静默丢失。模板名本身、推荐认证值、上一次
///   拉取失败的状态与兜底按钮都不算用户输入。
#[allow(clippy::too_many_arguments)]
fn form_has_manual_content(
    template: Option<&templates::ProviderTemplate>,
    auth: AuthMode,
    name: &str,
    base_url: &str,
    models_url: &str,
    key_input: &str,
    models_text: &str,
    key_is_masked: bool,
) -> bool {
    let Some(tpl) = template else {
        return key_is_masked
            || auth != AuthMode::Bearer
            || !name.is_empty()
            || !base_url.is_empty()
            || !models_url.is_empty()
            || !key_input.is_empty()
            || !models_text.is_empty();
    };
    key_is_masked
        || auth != tpl.auth
        || name != tpl.name
        || base_url != tpl.base_url
        || !models_url.is_empty()
        || !key_input.is_empty()
        || !models_text.is_empty()
}

fn resolve_saved_api_key(existing_key: Option<&str>, key_is_masked: bool, field_text: &str) -> String {
    let typed = submitted_key_input(key_is_masked, field_text).trim();
    if typed.is_empty() {
        existing_key.unwrap_or_default().to_string()
    } else {
        typed.to_string()
    }
}

fn parse_models_text(text: &str) -> Vec<String> {
    text.split(['\n', '\r'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn build_fetch_provider(
    editing: Option<&Provider>,
    base_url: String,
    models_url: String,
    auth: AuthMode,
    key_input: &str,
) -> Result<Provider, String> {
    let typed = key_input.trim();
    let api_key = if !typed.is_empty() {
        typed.to_string()
    } else if let Some(existing) = editing {
        existing.api_key.clone()
    } else {
        return Err(t("editor.error.key_required").to_string());
    };
    if api_key.trim().is_empty() {
        return Err(t("editor.error.key_required").to_string());
    }
    let models_url = normalize_models_list_url(&models_url)?;
    Ok(Provider {
        id: editing.map(|p| p.id).unwrap_or(0),
        name: editing
            .map(|p| p.name.clone())
            .unwrap_or_else(|| t("editor.unsaved_provider").to_string()),
        base_url,
        models_url,
        auth,
        api_key,
        models: Vec::new(),
        model_context_windows: Default::default(),
            model_output_tokens: Default::default(),
    })
}

// ---------------------------------------------------------------------------
// 原生子窗口
// ---------------------------------------------------------------------------

/// 从本 exe 的图标资源（`resources/app.rc`：`1 ICON "app.ico"`）按目标像素尺寸加载图标。
/// 不再用 `LoadIcon(NULL, IDI_APPLICATION)` 的系统占位图标；`size <= 0` 时回退到系统默认图标。
fn load_app_icon(hinst: HINSTANCE, cx: i32, cy: i32) -> windows_sys::Win32::Foundation::HANDLE {
    unsafe {
        let icon = LoadImageW(
            hinst,
            1 as *const u16,
            IMAGE_ICON,
            cx,
            cy,
            LR_DEFAULTCOLOR,
        );
        if icon.is_null() {
            // 仅当资源因非标准构建方式未链接时才退化，窗口仍可正常显示。
            windows_sys::Win32::UI::WindowsAndMessaging::LoadIconW(null_mut(), 32512 as *const u16)
        } else {
            icon
        }
    }
}

fn register_window_class(
    hinst: HINSTANCE,
) -> (windows_sys::Win32::Foundation::HANDLE, windows_sys::Win32::Foundation::HANDLE) {
    unsafe {
        let small = load_app_icon(
            hinst,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
        );
        let big = load_app_icon(hinst, GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CYICON));
        // 类名缓冲区必须活得比 RegisterClassExW 调用久，不能把临时 Vec 的指针填进结构体。
        let class = to_wide(MAIN_WINDOW_CLASS);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            // 不设 CS_HREDRAW/CS_VREDRAW：移动窗口时系统直接平移已有表面，不整窗重绘；
            // 尺寸变化由 WM_SIZE 显式 invalidate，悬停/状态变化也都有显式失效。
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: big,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
            hIconSm: small,
        };
        RegisterClassExW(&wc);
        (small, big)
    }
}

/// 标准可缩放顶层窗口：客户区由应用绘制，标题栏、边框、阴影、圆角、拖动/缩放和
/// 最大化/最小化由 Windows/DWM 管理。`WS_CLIPCHILDREN` 让父画布不覆盖原生 EDIT。
const MAIN_STYLE: u32 = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
const MAIN_EX_STYLE: u32 = WS_EX_APPWINDOW;

/// 标准 Per-Monitor V2 缩放：逻辑 px → 物理 px 只跟随窗口所在显示器的系统 DPI。
/// 不再叠加任何根据屏幕尺寸发明的“舒适放大”，也不根据主屏工作区限制副屏窗口。
pub fn effective_scale(dpi: u32) -> f32 {
    if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
}

/// 用 Windows 自身的非客户区度量，把客户区物理尺寸换算成完整窗口外框尺寸。
fn outer_size_for_client(client_w: i32, client_h: i32, dpi: u32) -> (i32, i32) {
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: client_w.max(1),
        bottom: client_h.max(1),
    };
    let ok = unsafe { AdjustWindowRectExForDpi(&mut rc, MAIN_STYLE, 0, MAIN_EX_STYLE, dpi) };
    if ok == 0 {
        return (client_w.max(1) + 16, client_h.max(1) + 39);
    }
    ((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1))
}


impl UiState {
    /// 按当前 `self.scale`（重新）创建界面字体并应用到 5 个原生 EDIT 与 2 个占位 STATIC。
    /// 启动时与 WM_DPICHANGED（拖到不同 DPI 的显示器）时调用，保证文本随缩放清晰等比。
    fn apply_ui_fonts(&mut self) {
        // 注意：lfHeight 用负值表示字符高度（em），且必须先取绝对值再钳制下限，
        // 否则 `-14.max(8)` 会得到 +8（正 cell height），字形只有约 6px 高。
        let font_px = -((14.0_f32 * self.scale).round().max(8.0) as i32);
        let mono_px = -((13.0_f32 * self.scale).round().max(8.0) as i32);
        unsafe {
            let face = to_wide(i18n::body_font_family(i18n::current_lang()));
            let mono_face = to_wide("Consolas");
            let old_edit = self.hfont_edit;
            let old_mono = self.hfont_mono_ph;
            let new_edit = CreateFontW(font_px, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
            let new_mono = CreateFontW(mono_px, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, mono_face.as_ptr());
            if new_edit.is_null() || new_mono.is_null() {
                if !new_edit.is_null() {
                    DeleteObject(new_edit as HGDIOBJ);
                }
                if !new_mono.is_null() {
                    DeleteObject(new_mono as HGDIOBJ);
                }
                return;
            }
            self.hfont_edit = new_edit;
            self.hfont_mono_ph = new_mono;
            for (h, f) in [
                (self.h_name, new_edit),
                (self.h_url, new_edit),
                (self.h_models_url, new_edit),
                (self.h_key, new_edit),
                (self.h_models, new_mono),
                (self.h_models_ph, new_mono),
                (self.h_proxy_host, new_edit),
                (self.h_proxy_port, new_edit),
                (self.h_proxy_user, new_edit),
                (self.h_proxy_pass, new_edit),
                (self.h_export_path, new_edit),
                (self.h_export_pass, new_edit),
                (self.h_import_path, new_edit),
                (self.h_import_pass, new_edit),
                (self.h_reader, new_mono),
            ] {
                if !h.is_null() {
                    SendMessageW(h, 0x0030 /* WM_SETFONT */, f as usize, 1);
                }
            }
            // 新字体已挂到所有子窗口后再释放旧字体，避免 EDIT 仍引用已删除的 HFONT。
            if !old_edit.is_null() {
                DeleteObject(old_edit as HGDIOBJ);
            }
            if !old_mono.is_null() && old_mono != old_edit {
                DeleteObject(old_mono as HGDIOBJ);
            }
        }
    }

    /// 按当前语言刷新窗口标题、示例占位（Provider name / Base URL 的 cue banner 与模型 ID STATIC）。
    fn apply_ui_texts(&mut self) {
        unsafe {
            if !self.hwnd.is_null() {
                let title = to_wide(&i18n::window_title());
                SetWindowTextW(self.hwnd, title.as_ptr());
            }
            for (h, key) in [
                (self.h_name, "ph.name"),
                (self.h_url, "ph.url"),
            ] {
                if !h.is_null() {
                    let cue = to_wide(t(key));
                    SendMessageW(h, EM_SETCUEBANNER, 1, cue.as_ptr() as isize);
                }
            }
            // Optional Models URL 与 API Key 不再浮示例文字：标签与紧随其后的说明承担解释。
            if !self.h_models_ph.is_null() {
                let w = to_wide(t("ph.models"));
                SetWindowTextW(self.h_models_ph, w.as_ptr());
            }
        }
    }

    fn create_children(&mut self) {
        let hinst = self.hinst;
        let style = |extra: i32| WS_CHILD | (ES_LEFT | extra) as u32;
        unsafe {
            // YaHei 14px / Consolas 13px 的原生 EDIT 字体按当前有效缩放创建。
            self.apply_ui_fonts();
            self.input_brush = CreateSolidBrush(colorref(view_editor::INPUT_BG));
            self.reader_brush = CreateSolidBrush(colorref(reader_view_bg()));
            let make = |hinst: HINSTANCE,
                            parent: HWND,
                            style: u32,
                            id: usize,
                            hfont: HFONT|
             -> HWND {
                let cls = to_wide("EDIT");
                let h = CreateWindowExW(
                    0,
                    cls.as_ptr(),
                    to_wide("").as_ptr(),
                    style,
                    0,
                    0,
                    10,
                    10,
                    parent,
                    id as *mut c_void,
                    hinst,
                    null(),
                );
                if !h.is_null() && !hfont.is_null() {
                    SendMessageW(h, 0x0030 /* WM_SETFONT */, hfont as usize, 1);
                }
                h
            };
            self.h_name = make(hinst, self.hwnd, style(ES_AUTOHSCROLL), ID_EDIT_NAME, self.hfont_edit);
            self.h_url = make(hinst, self.hwnd, style(ES_AUTOHSCROLL), ID_EDIT_URL, self.hfont_edit);
            self.h_models_url = make(
                hinst,
                self.hwnd,
                style(ES_AUTOHSCROLL),
                ID_EDIT_MODELS_URL,
                self.hfont_edit,
            );
            self.h_key = make(
                hinst,
                self.hwnd,
                style(ES_AUTOHSCROLL | ES_PASSWORD),
                ID_EDIT_KEY,
                self.hfont_edit,
            );
            self.h_models = make(
                hinst,
                self.hwnd,
                WS_CHILD | (ES_LEFT | ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32,
                ID_EDIT_MODELS,
                self.hfont_mono_ph,
            );
            // Settings → proxy inputs: same native EDIT pipeline, with a masked password field.
            self.h_proxy_host = make(hinst, self.hwnd, style(ES_AUTOHSCROLL), ID_PROXY_HOST, self.hfont_edit);
            self.h_proxy_port = make(hinst, self.hwnd, style(ES_AUTOHSCROLL), ID_PROXY_PORT, self.hfont_edit);
            self.h_proxy_user = make(hinst, self.hwnd, style(ES_AUTOHSCROLL), ID_PROXY_USER, self.hfont_edit);
            self.h_proxy_pass = make(hinst, self.hwnd, style(ES_AUTOHSCROLL | ES_PASSWORD), ID_PROXY_PASS, self.hfont_edit);
            // Tools → model-config export: path plus an optional masked ZIP password. Both
            // start hidden; sync_export_children places them only on the active workspace.
            self.h_export_path = make(hinst, self.hwnd, style(ES_AUTOHSCROLL), ID_EXPORT_PATH, self.hfont_edit);
            self.h_export_pass = make(hinst, self.hwnd, style(ES_AUTOHSCROLL | ES_PASSWORD), ID_EXPORT_PASS, self.hfont_edit);
            // Import direction: native open-file path plus its own masked archive password.
            self.h_import_path = make(hinst, self.hwnd, style(ES_AUTOHSCROLL), ID_IMPORT_PATH, self.hfont_edit);
            self.h_import_pass = make(hinst, self.hwnd, style(ES_AUTOHSCROLL | ES_PASSWORD), ID_IMPORT_PASS, self.hfont_edit);
            for (h, limit) in [
                (self.h_export_path, EXPORT_PATH_MAX_CHARS),
                (self.h_export_pass, EXPORT_PASSWORD_MAX_CHARS),
                (self.h_import_path, EXPORT_PATH_MAX_CHARS),
                (self.h_import_pass, EXPORT_PASSWORD_MAX_CHARS),
            ] {
                if !h.is_null() {
                    SendMessageW(h, EM_SETMARGINS, (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize, 0);
                    SendMessageW(h, EM_LIMITTEXT, limit, 0);
                    ShowWindow(h, SW_HIDE);
                }
            }
            for h in edits_of(self) {
                SendMessageW(h, EM_SETMARGINS, (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize, 0);
            }
            for (h, limit) in [
                (self.h_proxy_host, PROXY_HOST_MAX_CHARS),
                (self.h_proxy_port, PROXY_PORT_MAX_CHARS),
                (self.h_proxy_user, PROXY_CREDENTIAL_MAX_CHARS),
                (self.h_proxy_pass, PROXY_CREDENTIAL_MAX_CHARS),
            ] {
                if !h.is_null() {
                    SendMessageW(h, EM_SETMARGINS, (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize, 0);
                    SendMessageW(h, EM_LIMITTEXT, limit, 0);
                }
            }
            // Initial contents come from the protected preference already loaded into state.
            for (h, text) in [
                (self.h_proxy_host, self.proxy.host.clone()),
                (self.h_proxy_port, self.proxy_port_text.clone()),
                (self.h_proxy_user, self.proxy.username.clone()),
                (self.h_proxy_pass, self.proxy.password.clone()),
            ] {
                if !h.is_null() {
                    let wide = to_wide(&text);
                    SetWindowTextW(h, wide.as_ptr());
                }
            }
            let pw = SendMessageW(self.h_key, EM_GETPASSWORDCHAR, 0, 0) as usize;
            if pw != 0 {
                self.key_password_char = pw;
            }

            // ---- 示例占位（Provider name / Base URL / 模型 ID）----------------------
            // 1) Provider name 与 Base URL：系统 cue banner（空值时显示；wParam=1 → 聚焦
            //    也保留，直到真正输入字符）由 apply_ui_texts 统一设置。
            // 2) 多行模型文本域（系统无 cue）：鼠标穿透（WS_EX_TRANSPARENT，命中测试跳过）
            //    的 STATIC 示例覆盖层，只在 EDIT 为空时定位到同一像素矩形并显示。文字色
            //    MUTED，底色即输入框底色。API Key 不再创建占位覆盖层，原生密码掩码不受影响。
            //    注意：不能用 WS_DISABLED 的 STATIC —— 实机抓图显示禁用态 STATIC 不绘制文本；
            //    WS_EX_TRANSPARENT 保证鼠标点击仍落到下面的 EDIT。
            let parent = self.hwnd;
            let stat_cls = to_wide("STATIC");
            let mk_static = |text: &str, hfont: HFONT, extra: u32| -> HWND {
                let w = to_wide(text);
                let h = CreateWindowExW(
                    WS_EX_TRANSPARENT,
                    stat_cls.as_ptr(),
                    w.as_ptr(),
                    WS_CHILD | SS_NOPREFIX | extra,
                    0,
                    0,
                    10,
                    10,
                    parent,
                    null_mut(),
                    hinst,
                    null(),
                );
                if !h.is_null() && !hfont.is_null() {
                    SendMessageW(h, WM_SETFONT, hfont as usize, 1);
                }
                h
            };
            self.h_models_ph = mk_static(t("ph.models"), self.hfont_mono_ph, 0);

            // ---- Raw settings read-only viewer (overlay, initially hidden) -----------------
            // A genuine read-only multiline EDIT supplies native drag selection, Ctrl+C,
            // keyboard navigation and an efficient scrollbar. It only overlays the painted
            // viewport while open; its text is cleared on close and never logged or saved.
            let reader_style = WS_CHILD
                | WS_VSCROLL
                | (ES_LEFT | ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL | ES_NOHIDESEL | ES_WANTRETURN) as u32;
            self.h_reader = make(hinst, self.hwnd, reader_style, ID_READER_EDIT, self.hfont_mono_ph);
            if !self.h_reader.is_null() {
                SendMessageW(self.h_reader, EM_SETLIMITTEXT, 0, 0);
                let m = (12.0 * self.scale).round() as usize;
                let margins = (m & 0xFFFF) | ((m & 0xFFFF) << 16);
                SendMessageW(self.h_reader, EM_SETMARGINS, (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize, margins as isize);
                ShowWindow(self.h_reader, SW_HIDE);
            }
            // Publish native EDITs through the single UIA provider instead of duplicate HWND proxies.
            a11y::suppress_native_proxies([
                self.h_name, self.h_url, self.h_models_url, self.h_key, self.h_models,
                self.h_proxy_host, self.h_proxy_port, self.h_proxy_user, self.h_proxy_pass,
                self.h_export_path, self.h_export_pass, self.h_import_path, self.h_import_pass, self.h_reader,
                self.h_models_ph,
            ]);
            self.apply_ui_texts();
        }
    }
}

// ---------------------------------------------------------------------------
// 窗口过程
// ---------------------------------------------------------------------------

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = STATE.load(Ordering::SeqCst);
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *ptr;
    match msg {
        WM_GETOBJECT => {
            if let Some(result) = a11y::wm_get_object(state, wparam, lparam) {
                return result;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        a11y::WM_A11Y_REQUEST => {
            a11y::drain_requests(state);
            0
        }
        #[cfg(all(windows, feature = "test-hooks"))]
        test_hook::WM_TEST_COMMAND => {
            test_hook::on_test_command(state, wparam as u64);
            0
        }
        #[cfg(all(windows, feature = "test-hooks"))]
        test_hook::WM_TEST_SHUTDOWN => {
            test_hook::on_shutdown_message(state);
            0
        }
        WM_ERASEBKGND => 1,
        // 标准窗口：由 DefWindowProc/DWM 处理 WM_NCCALCSIZE、WM_NCHITTEST、非客户区绘制、
        // 系统菜单、拖动、边缘缩放、贴靠与最大化动画。这里只声明最小尺寸并设定最大化范围。
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam as *mut MINMAXINFO);
            let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi: MONITORINFO = zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(mon, &mut mi) != 0 {
                mmi.ptMaxPosition.x = mi.rcWork.left - mi.rcMonitor.left;
                mmi.ptMaxPosition.y = mi.rcWork.top - mi.rcMonitor.top;
                mmi.ptMaxSize.x = mi.rcWork.right - mi.rcWork.left;
                mmi.ptMaxSize.y = mi.rcWork.bottom - mi.rcWork.top;
            }
            // ptMinTrackSize 是完整窗口外框尺寸，必须把原生标题栏和边框算进去，
            // 目标为布局支持的 1000×720 逻辑客户区。但小屏或高缩放下该外框可能高于工作区；
            // 此时上限取工作区物理尺寸，避免系统把窗口强行拉到任务栏之外/屏幕之外。
            // 高度低于常规分界时编辑页自动改用整页滚动（见 EditorGeometry::new）。
            let s = state.scale;
            let dpi = GetDpiForWindow(hwnd);
            let (mut min_w, mut min_h) = outer_size_for_client(
                (MIN_TRACK_W * s).round() as i32,
                (MIN_TRACK_H * s).round() as i32,
                if dpi == 0 { (s * 96.0).round() as u32 } else { dpi },
            );
            if GetMonitorInfoW(mon, &mut mi) != 0 {
                let work_w = (mi.rcWork.right - mi.rcWork.left).max(1);
                let work_h = (mi.rcWork.bottom - mi.rcWork.top).max(1);
                min_w = min_w.min(work_w);
                min_h = min_h.min(work_h);
            }
            mmi.ptMinTrackSize.x = min_w;
            mmi.ptMinTrackSize.y = min_h;
            0
        }
        WM_SYSCOMMAND if is_menu_activation_command(msg, wparam) => 0,
        // 所有尺寸变化（用户拖边、最大化/还原、系统建议矩形、程序化调整）都收敛到这里：
        // 只更新逻辑客户区、几何、原生子窗口位置并异步失效。连续缩放时让 DWM/消息循环合并重绘，
        // 不再每个事件同步整窗 BitBlt，也不切换边框区域或隐藏/重建任何外壳窗口。
        WM_SIZE => {
            let w = (lparam & 0xFFFF) as u16 as i32;
            let h = ((lparam >> 16) & 0xFFFF) as u16 as i32;
            if w > 0 && h > 0 {
                state.client_w = w as f32 / state.scale;
                state.client_h = h as f32 / state.scale;
                state.compute_geometries();
                state.sync_children();
                state.invalidate();
            }
            0
        }
        // Per-Monitor V2：只跟随新显示器的系统 DPI，直接采用 Windows 随消息给出的建议外框。
        // 不再用可变 client_w/client_h 二次乘缩放，也不查询主屏工作区来限制副屏窗口。
        // 这样跨不同 DPI 屏幕时物理尺寸只随系统比例变化；拖回原屏即恢复原尺寸与位置。
        WM_DPICHANGED => {
            if !state.hwnd.is_null() && lparam != 0 {
                let new_dpi = GetDpiForWindow(hwnd).max(((wparam >> 16) & 0xFFFF) as u32);
                let s = effective_scale(new_dpi);
                if (s - state.scale).abs() > 0.0001 {
                    state.scale = s;
                    state.apply_ui_fonts();
                }
                let suggested = &*(lparam as *const RECT);
                let x = suggested.left;
                let y = suggested.top;
                let w = (suggested.right - suggested.left).max(200);
                let h = (suggested.bottom - suggested.top).max(200);
                SetWindowPos(hwnd, null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
                // SetWindowPos 同步送达 WM_SIZE；再读一次真实客户区，确保即使系统在
                // 交互式拖动中合并/抑制了部分尺寸通知，后续字体与布局也基于同一 DPI 基准。
                let mut rc: RECT = zeroed();
                GetClientRect(hwnd, &mut rc);
                if rc.right > 0 && rc.bottom > 0 {
                    state.client_w = rc.right as f32 / state.scale;
                    state.client_h = rc.bottom as f32 / state.scale;
                }
                state.compute_geometries();
                state.sync_children();
                state.invalidate();
            }
            0
        }
        WM_SETTINGCHANGE => {
            state.refresh_reduced_motion();
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            state.paint(hdc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_CLOSE if state.tools_install.is_some() || state.transfer_busy() => {
            // Installation cannot be cancelled safely after the official installer is spawned;
            // an export is already flushing its private temp file. Keep the window alive until
            // the worker has reported its result.
            0
        }
        WM_TIMER => {
            state.on_timer(wparam);
            0
        }
        // Closing the main window (X button, Alt+F4, taskbar Close) only hides it while the
        // daily tray icon is installed. The same window, its open state and its workers stay
        // alive; the tray Open command or a second launch reveals it again. Only the tray's
        // Exit command or Windows ending the session lets the close reach DefWindowProc.
        WM_CLOSE => {
            if close_disposition(state.tray.is_some(), state.exit_requested)
                == CloseDisposition::HideToTray
            {
                state.hide_in_tray();
                0
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        // Shutdown / logoff must never be intercepted as a request to hide in the tray.
        // Authorise close for the duration of the session-end handshake; if Windows cancels
        // it (WM_ENDSESSION with FALSE) ordinary close-to-tray behaviour resumes.
        WM_QUERYENDSESSION => {
            state.exit_requested = true;
            1
        }
        WM_ENDSESSION => {
            if wparam == 0 {
                state.exit_requested = false;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        tray::WM_TRAY_CALLBACK => {
            state.on_tray_callback(wparam, lparam);
            0
        }
        WM_RESTORE_FROM_TRAY => {
            state.restore_from_tray();
            0
        }
        WM_EXIT_FOR_UPDATE => {
            // The installer (or our own verified self-upgrade) asks the tray-resident app to
            // leave without force-killing it. Finish in-flight config writes first, then close normally.
            state.request_graceful_exit();
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = state.logical_pos(lparam);
            state.on_mouse_move(x, y);
            0
        }
        WM_RBUTTONDOWN => {
            // Menu opens on button release; swallow the default non-client context beep.
            if state.page == PAGE_MAIN && state.test_result.is_none() && !state.settings_open && !state.tools_open { state.ctx_menu = None; state.hover = None; state.invalidate(); }
            0
        }
        WM_RBUTTONUP => {
            let (x, y) = state.logical_pos(lparam);
            state.on_rbutton_up(x, y);
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = state.logical_pos(lparam);
            state.on_lbutton_down(x, y);
            0
        }
        WM_LBUTTONUP => {
            let (x, y) = state.logical_pos(lparam);
            state.on_lbutton_up(x, y);
            0
        }
        WM_MOUSEWHEEL => {
            let mut pt = POINT {
                x: (lparam & 0xFFFF) as u16 as i16 as i32,
                y: ((lparam >> 16) & 0xFFFF) as u16 as i16 as i32,
            };
            ScreenToClient(hwnd, &mut pt);
            let x = pt.x as f32 / state.scale;
            let y = pt.y as f32 / state.scale;
            let delta = ((wparam >> 16) & 0xFFFF) as u16 as i16;
            state.on_wheel(x, y, delta);
            0
        }
        WM_SETCURSOR => {
            if (lparam & 0xFFFF) as u32 == HTCLIENT {
                let mut pt = POINT { x: 0, y: 0 };
                GetCursorPos(&mut pt);
                ScreenToClient(hwnd, &mut pt);
                let lx = pt.x as f32 / state.scale;
                let ly = pt.y as f32 / state.scale;
                let over_single_line = state.native_edit_at(lx, ly).is_some()
                    || state.proxy_native_edit_at(lx, ly).is_some()
                    || state.tools_export_native_edit_at(lx, ly).is_some();
                let cur = if over_single_line {
                    LoadCursorW(null_mut(), IDC_IBEAM)
                } else if state.is_clickable_hover() {
                    LoadCursorW(null_mut(), IDC_HAND)
                } else {
                    LoadCursorW(null_mut(), IDC_ARROW)
                };
                SetCursor(cur);
                return 1;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CHAR => {
            if state.relay_focused_char(wparam, lparam) {
                0
            } else if state.on_catalog_char(wparam as u32) {
                0
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_PASTE | WM_COPY | WM_CUT | WM_CLEAR | WM_UNDO => {
            if state.relay_focused_control(msg, wparam, lparam) {
                0
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as usize;
            let code = ((wparam >> 16) & 0xFFFF) as u32;
            match (id, code) {
                // 原生 EDIT 获得焦点：把焦点映射回设计稿的输入框聚焦态（橙色描边 +
                // 半透明光晕，由 view_editor 按 EditorVm.focus 绘制）。注意不能清成 None，
                // 否则聚焦环永远不出现。键盘分发仍以 GetFocus()（native_focus_index）为准。
                (ID_EDIT_KEY, EN_SETFOCUS) => {
                    state.focus = Some(Focus::EditKey);
                    state.on_key_edit_focused();
                    state.invalidate();
                }
                (ID_EXPORT_PATH | ID_EXPORT_PASS | ID_IMPORT_PATH | ID_IMPORT_PASS, EN_SETFOCUS) => {
                    state.on_tools_export_focus_gained();
                }
                (ID_EXPORT_PATH | ID_EXPORT_PASS | ID_IMPORT_PATH | ID_IMPORT_PASS, EN_KILLFOCUS) => {
                    if state.tools_open {
                        state.invalidate();
                    }
                }
                (ID_EXPORT_PATH | ID_EXPORT_PASS | ID_IMPORT_PATH | ID_IMPORT_PASS, EN_CHANGE) => {
                    state.on_export_control_changed(id);
                }
                (_, EN_SETFOCUS) => {
                    if let Some(index) = proxy_focus_for_command(id) {
                        // Native proxy field gained focus (click, Tab, or programmatic SetFocus).
                        if state.settings_open {
                            state.settings_focus = index;
                            state.settings_focus_visible = true;
                            state.hover = None;
                            state.pressed = None;
                            state.invalidate();
                        }
                    } else if let Some(f) = edit_focus_for_command(id) {
                        state.focus = Some(f);
                        state.invalidate();
                    }
                }
                (ID_PROXY_HOST | ID_PROXY_PORT | ID_PROXY_USER | ID_PROXY_PASS, EN_KILLFOCUS) => {
                    // Keep the last logical Settings focus index. Moving between native fields
                    // updates it in EN_SETFOCUS; clicking a self-drawn control sets it before
                    // taking focus; closing the dialog removes the ring with the surface.
                    if state.settings_open {
                        state.invalidate();
                    }
                }
                (ID_PROXY_HOST | ID_PROXY_PORT | ID_PROXY_USER | ID_PROXY_PASS, EN_CHANGE) => {
                    state.on_proxy_control_changed(id);
                }
                // 焦点离开原生 EDIT：仅当当前记录的正是该输入框时才清除聚焦态
                // （避免「新输入框先 SETFOCUS、旧输入框后 KILLFOCUS」时误清新焦点）。
                (ID_EDIT_NAME | ID_EDIT_URL | ID_EDIT_MODELS_URL | ID_EDIT_KEY | ID_EDIT_MODELS, EN_KILLFOCUS) => {
                    if edit_focus_for_command(id).is_some_and(|f| state.focus == Some(f)) {
                        state.focus = None;
                    }
                    state.invalidate();
                }
                (ID_EDIT_MODELS, EN_CHANGE) => {
                    // 仅模型文本域的示例覆盖层关心「空 ↔ 非空」：首字符输入时隐藏、
                    // 清空后重现。Key 已无占位层，原生 EDIT 自己处理文字，无需整帧重绘。
                    let target = lparam as HWND;
                    let empty = unsafe { GetWindowTextLengthW(target) } == 0;
                    let j = 1;
                    if empty || state.ph_shown[j] {
                        state.invalidate();
                    }
                }
                (_, EN_CHANGE) => {}
                _ => {}
            }
            0
        }
        WM_CTLCOLOREDIT => {
            let hdc = wparam as HDC;
            let target = lparam as HWND;
            if target == state.h_reader {
                SetBkColor(hdc, colorref(reader_view_bg()));
                SetTextColor(hdc, colorref(FG));
                return state.reader_brush as LRESULT;
            }
            let enabled = IsWindowEnabled(target) != 0;
            let (fg, bg) = if enabled {
                (FG, view_editor::INPUT_BG)
            } else {
                (MUTED, view_editor::INPUT_BG)
            };
            SetBkColor(hdc, colorref(bg));
            SetTextColor(hdc, colorref(fg));
            state.input_brush as LRESULT
        }
        WM_CTLCOLORSTATIC => {
            let hdc = wparam as HDC;
            let target = lparam as HWND;
            if target == state.h_reader {
                // Read-only EDIT controls request WM_CTLCOLORSTATIC, not WM_CTLCOLOREDIT.
                SetBkColor(hdc, colorref(reader_view_bg()));
                SetTextColor(hdc, colorref(FG));
                state.reader_brush as LRESULT
            } else if target == state.h_models_ph {
                SetBkMode(hdc, 1 /* TRANSPARENT */);
                SetTextColor(hdc, colorref(MUTED));
                state.input_brush as LRESULT
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_DESTROY => {
            #[cfg(all(windows, feature = "test-hooks"))]
            test_hook::on_wm_destroy();
            // Remove the notification-area icon while the window handle is still valid.
            state.tray.take();
            unsafe {
                for id in [
                    TIMER_CHECK_ID,
                    TIMER_FETCH_ID,
                    TIMER_COPY_ID,
                    TIMER_TOOLS_ID,
                    TIMER_TOAST_ID,
                    TIMER_ANIM_ID,
                    TIMER_APPLY_ID,
                    TIMER_UPDATE_ID,
                    TIMER_PROXY_ID,
                ] {
                    KillTimer(hwnd, id);
                }
                if let Some(inf) = state.proxy_test_in_flight.take() { inf.cancel.store(true, Ordering::SeqCst); }
                if let Some(inf) = state.update_in_flight.take() { inf.cancel.store(true, Ordering::SeqCst); }
            }
            PostQuitMessage(0);
            0
        }
        // Explorer restarted and forgot every notification icon: put ours back, whether the
        // main window is visible, minimised or hidden at the time.
        _ if msg == tray::taskbar_created_message() && state.tray.is_some() => {
            if let Some(icon) = state.tray.as_mut() {
                icon.readd();
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ---------------------------------------------------------------------------
// 入口
// ---------------------------------------------------------------------------

/// Startup failure with a stable process exit code (`5` for GUI/service start failures,
/// `4` for sandbox path validation failures reported by the test-mode launcher).
pub(crate) struct UiStartupError {
    pub(crate) code: i32,
    message: String,
}

impl UiStartupError {
    fn new(code: i32, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

#[cfg(all(windows, feature = "test-hooks"))]
#[allow(dead_code)]
pub fn run_test_mode(args_rest: &[std::ffi::OsString]) -> i32 {
    test_hook::run_test_mode(args_rest)
}

pub(crate) enum UiRunMode {
    Production,
    #[cfg(all(windows, feature = "test-hooks"))]
    Test(test_hook::TestModeConfig),
}

/// 运行主界面消息循环；关窗后返回。
pub fn run_ui() -> Result<(), String> {
    run_ui_with(UiRunMode::Production).map_err(|err| err.message)
}

fn run_ui_with(mode: UiRunMode) -> Result<(), UiStartupError> {
    #[cfg(all(windows, feature = "test-hooks"))]
    let is_test = matches!(mode, UiRunMode::Test(_));
    #[cfg(not(all(windows, feature = "test-hooks")))]
    let is_test = false;
    // 启用 Per-Monitor V2 DPI 感知：跨不同缩放的显示器时由 WM_DPICHANGED 重算缩放并重建字体。
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let service = match &mode {
        UiRunMode::Production => AppService::new_default()
            .map_err(|e| UiStartupError::new(5, tf("err.init_service", &[("e", &e.to_string())])))?,
        #[cfg(all(windows, feature = "test-hooks"))]
        UiRunMode::Test(cfg) => AppService::with_paths_and_claude_config(
            cfg.settings_path(),
            cfg.vault_path(),
            cfg.claude_config_path(),
        )
        .map_err(|e| UiStartupError::new(5, format!("test service init failed: {e}")))?,
    };
    // 在任何首帧/窗口标题创建之前加载 prefs.json（缺失/无效回退系统 UI 语言）。
    let _ = i18n::init_language_for_vault(service.vault_path());
    let dpi = unsafe { GetDpiForSystem() };
    let scale = effective_scale(dpi);
    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES,
        };
        let _ = icc;
        let hinst = GetModuleHandleW(null());
        let (small_icon, big_icon) = register_window_class(hinst);
        #[cfg(all(windows, feature = "test-hooks"))]
        let mut state = if is_test {
            UiState::new_test_mode(service, scale)
        } else {
            UiState::new(service, scale)
        };
        #[cfg(not(all(windows, feature = "test-hooks")))]
        let mut state = UiState::new(service, scale);
        let prefs = i18n::UiPrefs::load(&i18n::prefs_path_for_vault(state.service.vault_path()));
        state.mask_keys = prefs.mask_keys;
        state.autostart_default_applied = prefs.autostart_default_applied;
        state.minimize_to_tray = prefs.minimize_to_tray;
        state.auto_update_check = prefs.auto_update_check;
        state.skipped_update_version = prefs.skipped_update_version.clone();
        // Load the protected proxy preferences before any native child is created. When no
        // proxy.dat exists yet (fresh install, or an older install that predates the proxy),
        // persist the neutral opt-in state once: proxy off/direct, no address or port filled in.
        // Existing saved files are honored as-is, including the old enabled local default.
        let port_text = |port: u16| if port == 0 { String::new() } else { port.to_string() };
        let proxy_path = proxy::proxy_path_for_vault(state.service.vault_path());
        match proxy::load_proxy(&proxy_path) {
            Ok(Some(config)) => {
                state.proxy_port_text = port_text(config.port);
                state.proxy = config;
            }
            Ok(None) => {
                let mut defaults = ProxyConfig::default();
                if is_test { defaults.enabled = false; }
                state.proxy_port_text = port_text(defaults.port);
                state.proxy = defaults;
                if proxy::save_proxy(&proxy_path, &state.proxy).is_err() {
                    state.proxy_test_text = t("settings.proxy.save_failed").to_string();
                    state.proxy_test_tone = Tone::Error;
                }
            }
            Err(_) => {
                let mut defaults = ProxyConfig::default();
                if is_test { defaults.enabled = false; }
                state.proxy_port_text = port_text(defaults.port);
                state.proxy = defaults;
                state.proxy_test_text = t("settings.proxy.load_failed").to_string();
                state.proxy_test_tone = Tone::Error;
            }
        }
        if is_test {
            // Always start disabled in test mode and never carry production prefs/tray.
            state.proxy.enabled = false;
            state.autostart_on = false;
            state.minimize_to_tray = false;
            state.auto_update_check = false;
            state.test_mode = true;
        }
        state.hinst = hinst;
        let ptr: *mut UiState = Box::into_raw(Box::new(state));
        STATE.store(ptr, Ordering::SeqCst);

        // 标准 WS_OVERLAPPEDWINDOW：DWM 负责原生标题栏、可缩放边框、阴影、圆角、
        // 最大化/最小化/贴靠及跨屏 DPI 建议。窗口客户区只承载应用内容。
        // 默认客户区 1252×920 逻辑单位；用系统非客户区度量反推外框，并在主屏工作区居中。
        let desired_cw = (BASE_CLIENT_W as f32 * scale).round().max(200.0) as i32;
        let desired_ch = (BASE_CLIENT_H as f32 * scale).round().max(200.0) as i32;
        let (mut ow, mut oh) = outer_size_for_client(desired_cw, desired_ch, dpi);
        let mut wa = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        let (mut wx, mut wy) = (0, 0);
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut RECT as *mut c_void, 0) != 0 {
            let ww = wa.right - wa.left;
            let wh = wa.bottom - wa.top;
            if ww > 0 && wh > 0 {
                // 极小屏幕上首屏不超出工作区；正常 1080p 及以上保持完整默认客户区。
                ow = ow.min(ww);
                oh = oh.min(wh);
                wx = wa.left + ((ww - ow) / 2).max(0);
                wy = wa.top + ((wh - oh) / 2).max(0);
            }
        }
        let title = to_wide(&i18n::window_title());
        let class = to_wide(MAIN_WINDOW_CLASS);
        let hwnd = CreateWindowExW(
            MAIN_EX_STYLE,
            class.as_ptr(),
            title.as_ptr(),
            MAIN_STYLE,
            wx,
            wy,
            ow,
            oh,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            STATE.store(null_mut(), Ordering::SeqCst);
            drop(Box::from_raw(ptr));
            return Err(UiStartupError::new(5, t("err.create_window").to_string()));
        }
        // 显式把 exe 内嵌图标同时设为小图标（任务栏 / Alt+Tab 小组）和大图标，
        // 不只依赖窗口类默认值。图标句柄由类共享，应用退出时随进程回收。
        if !small_icon.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, small_icon as isize);
        }
        if !big_icon.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, big_icon as isize);
        }
        // Only the Run entry written by autostart::enable_current carries this marker. A
        // manual double-click / shell launch has no arguments and always opens normally.
        let launched_by_autostart = if is_test {
            false
        } else {
            autostart::args_request_autostart(std::env::args_os().skip(1))
        };
        let started_in_tray;
        #[cfg(all(windows, feature = "test-hooks"))]
        let mut test_runtime: Option<test_hook::TestRuntime> = None;
        #[cfg_attr(not(all(windows, feature = "test-hooks")), allow(unused_mut))]
        let mut runtime_failed = false;
        {
            let state = &mut *ptr;
            state.hwnd = hwnd;
            let mut client: RECT = zeroed();
            GetClientRect(hwnd, &mut client);
            state.client_w = (client.right - client.left) as f32 / scale;
            state.client_h = (client.bottom - client.top) as f32 / scale;
            state.create_children();
            state.refresh_all();
            if is_test {
                #[cfg(all(windows, feature = "test-hooks"))]
                {
                    // Hidden sandbox startup: no cleanup of the real upgrade dir, no update
                    // check, no autostart calibration, no tray icon and no ShowWindow.
                    state.autostart_on = false;
                    state.tray = None;
                    state.minimize_to_tray = false;
                    state.auto_update_check = false;
                    state.compute_geometries();
                    state.sync_children();
                    if let UiRunMode::Test(cfg) = &mode {
                        match test_hook::start_runtime(hwnd, cfg) {
                            Ok(runtime) => test_runtime = Some(runtime),
                            Err(()) => runtime_failed = true,
                        }
                    }
                }
                started_in_tray = true;
            } else {
                // Remove leftover staging dirs from an earlier finished upgrade, then proactively
                // check for an upgrade on every launch unless the user opted out. The request runs
                // off the UI thread and silent failures never toast; a newer version not skipped
                // notifies once and stays ready for the second-click install in Settings.
                claude_switch::upgrade::cleanup_stale_updates();
                state.begin_update_check(false);
                // 启动时校准开机自启：已登记则把旧路径改写为当前 exe，并读回真实开关状态。
                state.init_autostart();
                state.compute_geometries();
                // The daily tray exists for every launch, regardless of how it was started or
                // whether the autostart switches are on. It is the only way back after closing
                // the window and the only place to exit, so it is never tied to first-frame
                // visibility. If the shell rejects the icon, the app still opens normally and
                // WM_CLOSE keeps standard exit semantics because `tray` is None.
                state.tray = tray::TrayIcon::install(hwnd, hinst, t("app.title"));
                // Subordinate to the live registry state read above. The window was created
                // without WS_VISIBLE, so a hidden sign-in start never shows even one frame.
                // Only stay hidden when the tray icon really exists; otherwise fall back to the
                // normal visible startup so the app can never become unreachable.
                started_in_tray = state.tray.is_some()
                    && should_start_in_tray(
                        launched_by_autostart,
                        state.minimize_to_tray,
                        state.autostart_on,
                    );
            }
        }
        if runtime_failed {
            DestroyWindow(hwnd);
            STATE.store(null_mut(), Ordering::SeqCst);
            drop(Box::from_raw(ptr));
            return Err(UiStartupError::new(5, "test runtime start failed".to_string()));
        }
        if !started_in_tray {
            ShowWindow(hwnd, SW_SHOWDEFAULT);
            UpdateWindow(hwnd);
        }

        let mut msg: MSG = zeroed();
        loop {
            let r = GetMessageW(&mut msg, null_mut(), 0, 0);
            if r <= 0 {
                break;
            }
            if is_menu_activation_key(msg.message, msg.wParam as u16) {
                continue;
            }
            if msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN {
                let p = STATE.load(Ordering::SeqCst);
                if !p.is_null() {
                    let state = &mut *p;
                    let vk = msg.wParam as u16;
                    let shift = (GetKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0;
                    if state.handle_pre_key(vk, shift) {
                        continue;
                    }
                }
            }
            TranslateMessage(&msg);
            // A key message posted to the owner-drawn host (rather than typed into the
            // focused native EDIT) still belongs to that editor. TranslateMessage has already
            // queued its WM_CHAR for the focused child; deliver the key itself there too so
            // arrows/Home/End/Delete/Enter behave exactly as with hardware focus.
            if msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN {
                let p = STATE.load(Ordering::SeqCst);
                if !p.is_null() {
                    let state = &*p;
                    if msg.hwnd == state.hwnd {
                        if let Some(target) = state.focused_native_child() {
                            SendMessageW(target, msg.message, msg.wParam, msg.lParam);
                            continue;
                        }
                    }
                }
            }
            DispatchMessageW(&msg);
        }
        STATE.store(null_mut(), Ordering::SeqCst);
        drop(Box::from_raw(ptr));
        #[cfg(all(windows, feature = "test-hooks"))]
        drop(test_runtime);
    }
    Ok(())
}

// 未使用的导入占位（保持 windows-sys 常量路径稳定）：避免误删仍需的项。
#[allow(dead_code)]
fn _unused_keepalive() {
    let _ = (WM_CHAR, WM_KILLFOCUS, WM_NCCREATE, WM_NCDESTROY, WM_SETFOCUS, DestroyWindow,
             SW_MAXIMIZE, SW_RESTORE, SW_SHOW, IsWindowVisible);
}

#[cfg(test)]
mod tests {
    use super::*;
    use claude_switch::service::AUTO_IMPORT_NAME;
    use claude_switch::settings::{ConfigCheck, DetectedConfig};
    use std::path::PathBuf;

    fn sample_detected(token: &str) -> DetectedConfig {
        DetectedConfig {
            file_path: PathBuf::from("C:/fixture/settings.json"),
            exists: true,
            base_url: Some("https://api.example.test".to_string()),
            auth_token: Some(token.to_string()),
            api_key: None,
            primary_model: Some("claude-opus-4-1".to_string()),
            top_level_model: None,
            slot_models: vec![
                ModelField { key: "ANTHROPIC_DEFAULT_HAIKU_MODEL".to_string(), value: "haiku".to_string() },
            ],
            other_env_model_keys: Vec::new(),
        }
    }

    fn provider(id: u64, name: &str, base_url: &str) -> Provider {
        Provider {
            id,
            name: name.to_string(),
            base_url: base_url.to_string(),
            models_url: None,
            auth: AuthMode::Bearer,
            api_key: String::new(),
            models: Vec::new(),
            model_context_windows: Default::default(),
            model_output_tokens: Default::default(),
        }
    }

    #[test]
    fn effective_scale_is_exactly_the_monitor_dpi_ratio_with_no_invented_comfort_factor() {
        // 当前机器的三块屏幕：192 DPI=200%、120 DPI=125%、144 DPI=150%。
        // 缩放只取决于窗口所在显示器的 DPI，与屏幕尺寸/工作区/是否主屏无关。
        for (dpi, expected) in [
            (96u32, 1.0f32),
            (120, 1.25),
            (144, 1.5),
            (192, 2.0),
            (288, 3.0),
            (0, 1.0),
        ] {
            assert!((effective_scale(dpi) - expected).abs() < 0.0001, "dpi={dpi}");
        }
        // 原生非客户区会计入外框，最小拖动尺寸必须按完整窗口提交。
        let (client_w, client_h) = (1252, 920);
        let (outer_w, outer_h) = outer_size_for_client(client_w, client_h, 192);
        assert!(outer_w >= client_w && outer_h > client_h, "native caption/border must be included: {outer_w}x{outer_h}");
    }

    #[test]
    fn native_single_line_edits_are_compact_and_vertically_centered() {
        let frame = Rect::new(100.0, 200.0, 520.0, 44.0);
        // 0..=3 是四个单行原生 EDIT：还原到接近自然行高，竖直中心与外框中心重合。
        for i in 0..4 {
            let r = native_edit_rect(i, frame);
            assert_eq!(r.h, EDIT_SINGLE_H);
            assert!(r.h < frame.h);
            assert!((r.y + r.h * 0.5 - (frame.y + frame.h * 0.5)).abs() < 0.001);
            assert_eq!(r.x, frame.x + EDIT_PAD_X);
            assert_eq!(r.w, frame.w - EDIT_PAD_X * 2.0);
            assert!(r.y > frame.y && r.bottom() < frame.bottom());
        }
        // 多行模型框保留整块文本域与 12px 顶部内边距：多行文本从顶部起排，不做整体居中。
        let textarea = Rect::new(100.0, 300.0, 700.0, 176.0);
        let multi = native_edit_rect(4, textarea);
        assert_eq!(multi.y, textarea.y + EDIT_PAD_MULTI_Y);
        assert_eq!(multi.h, textarea.h - EDIT_PAD_MULTI_Y * 2.0);
        assert_eq!(multi.w, textarea.w - EDIT_PAD_X * 2.0);
    }

    #[test]
    fn page_scroll_target_scrolls_by_viewport() {
        assert_eq!(page_scroll_target(VK_NEXT, 0.0, 0.0, 800.0), None);
        assert_eq!(page_scroll_target(VK_DOWN, 0.0, 400.0, 800.0), None);
        let page = (800.0 * 0.85f32).max(48.0);
        assert_eq!(page_scroll_target(VK_NEXT, 0.0, 1000.0, 800.0), Some(page));
        assert_eq!(page_scroll_target(VK_NEXT, 900.0, 1000.0, 800.0), Some(1000.0));
        assert_eq!(page_scroll_target(VK_PRIOR, 100.0, 1000.0, 800.0), Some(0.0));
        assert_eq!(page_scroll_target(VK_HOME, 300.0, 1000.0, 800.0), Some(0.0));
        assert_eq!(page_scroll_target(VK_END, 0.0, 1000.0, 800.0), Some(1000.0));
        // 小窗口分页步长至少 48
        assert_eq!(page_scroll_target(VK_NEXT, 0.0, 200.0, 20.0), Some(48.0));
    }

    #[test]
    fn describe_auth_masks_and_handles_empty() {
        let token = "sk-ant-api03-1234567890abcdef";
        let s = describe_auth(Some(token), None);
        assert!(s.starts_with("ANTHROPIC_AUTH_TOKEN = "));
        assert!(!s.contains(token));
        assert_eq!(describe_auth(None, None), t("value.unset"));
        let both = describe_auth(Some("sk-aaa"), Some("sk-bbb"));
        assert!(both.contains("ANTHROPIC_AUTH_TOKEN = "));
        assert!(both.contains("ANTHROPIC_API_KEY = "));
        assert!(!both.contains("sk-aaa"));
    }

    #[test]
    fn parse_models_text_splits_lines() {
        assert_eq!(
            parse_models_text(" a \r\n\r\n b\nc  \n"),
            vec!["a".to_string(), "b".to_string(), "c".to_string()]
        );
        assert!(parse_models_text(" \r\n \n").is_empty());
    }

    #[test]
    fn masked_existing_key_is_never_submitted() {
        assert_eq!(submitted_key_input(true, "sk-••••1234"), "");
        assert_eq!(submitted_key_input(false, " sk-new "), " sk-new ");
        assert_eq!(resolve_saved_api_key(Some("old"), true, "sk-••••"), "old");
        assert_eq!(resolve_saved_api_key(Some("old"), false, "   "), "old");
        assert_eq!(resolve_saved_api_key(Some("old"), false, " new "), "new");
        assert_eq!(resolve_saved_api_key(None, false, ""), "");
    }

    #[test]
    fn provider_list_hides_only_internal_auto_import_record() {
        let a = provider(1, "Claude 官方", "https://api.example.test");
        let b = provider(2, AUTO_IMPORT_NAME, "https://api.example.test");
        let list = vec![a, b];
        let vis = visible_providers(&list);
        assert_eq!(vis.len(), 1);
        assert_eq!(vis[0].name, "Claude 官方");
    }

    #[test]
    fn fetch_provider_reuses_saved_key_only_when_existing_and_input_blank() {
        let mut existing = provider(7, "P", "https://api.example.test");
        existing.api_key = "sk-old".into();
        let p = build_fetch_provider(
            Some(&existing),
            "https://api.example.test".into(),
            "".into(),
            AuthMode::Bearer,
            "  ",
        )
        .unwrap();
        assert_eq!(p.api_key, "sk-old");
        let p = build_fetch_provider(
            Some(&existing),
            "https://api.example.test".into(),
            "".into(),
            AuthMode::Bearer,
            "sk-new",
        )
        .unwrap();
        assert_eq!(p.api_key, "sk-new");
        assert!(build_fetch_provider(None, "https://api.example.test".into(), "".into(), AuthMode::Bearer, "").is_err());
    }

    #[test]
    fn provider_details_show_optional_model_list_source_without_exposing_key() {
        let mut p = provider(1, "Demo", "https://api.example.test");
        p.api_key = "sk-secret-value-1234".into();
        p.models_url = Some("https://api.example.test/v1".into());
        let s = build_provider_details(&p);
        assert!(s.contains("https://api.example.test/v1/models"));
        assert!(s.contains(t("details.openai_compatible")));
        assert!(!s.contains("sk-secret-value-1234"));
        p.models_url = None;
        let s = build_provider_details(&p);
        assert!(s.contains(t("details.models_url_unset")));
    }

    #[test]
    fn tone_for_check_maps_terminal_states() {
        assert_eq!(UiState::tone_for(KeyCheckStatus::Usable), Tone::Success);
        assert_eq!(UiState::tone_for(KeyCheckStatus::Cancelled), Tone::Neutral);
        assert_eq!(UiState::tone_for(KeyCheckStatus::Timeout), Tone::Warning);
        assert_eq!(UiState::tone_for(KeyCheckStatus::RateLimited), Tone::Warning);
        assert_eq!(UiState::tone_for(KeyCheckStatus::AuthFailed), Tone::Error);
    }

    #[test]
    fn config_summary_lists_only_switchable_fields_and_never_plaintext_key() {
        let token = "sk-ant-api03-1234567890abcdef";
        let insp = SettingsInspection {
            path: PathBuf::from("C:/fixture/settings.json"),
            exists: true,
            detected: Some(sample_detected(token)),
            error: None,
            checks: Vec::new(),
        };
        let s = build_config_summary(&insp, false);
        assert!(s.contains("https://api.example.test"));
        assert!(s.contains("claude-opus-4-1"));
        assert!(s.contains("ANTHROPIC_AUTH_TOKEN = "));
        assert!(!s.contains(token));
        assert!(s.contains("ANTHROPIC_DEFAULT_HAIKU_MODEL = haiku"));
        let _: Vec<ConfigCheck> = Vec::new();
    }

    #[test]
    fn missing_config_summary_explains_blocker() {
        let insp = SettingsInspection {
            path: PathBuf::from("C:/fixture/settings.json"),
            exists: false,
            detected: None,
            error: None,
            checks: Vec::new(),
        };
        let s = build_config_summary(&insp, false);
        assert!(s.contains(t("summary.config_missing")));
    }

    #[test]
    fn colorref_swaps_red_and_blue() {
        assert_eq!(colorref(0xFFFFFDF8), 0x00F8_FDFF);
        assert_eq!(colorref(0xFF9B5B32), 0x0032_5B9B);
    }

    #[test]
    fn placeholder_overlay_only_shows_for_empty_editable_fields() {
        // 新增空表单：显示占位符（聚焦未输入时也保持显示，与设计稿 HTML 一致）
        assert!(placeholder_visible(true, true, true));
        // 已输入文本：隐藏
        assert!(!placeholder_visible(true, true, false));
        // 保存/拉取列表进行中（EDIT 被禁用）：隐藏
        assert!(!placeholder_visible(true, false, true));
        // 不在编辑页 / 被弹窗遮挡 / 已滚出视口（show=false）：隐藏
        assert!(!placeholder_visible(false, true, true));
    }

    #[test]
    fn placeholder_copy_matches_design_spec() {
        assert!(!t("ph.name").is_empty());
        assert_eq!(t("ph.url"), "https://api.example.com/anthropic");
        // 可选 Models URL 与 API Key 的浮动占位已按紧凑方案移除；解释由常驻标签与 hint 承担。
        for key in ["ph.models_url", "ph.key"] {
            assert!(i18n::TABLE_EN.iter().all(|(k, _)| *k != key));
            assert!(i18n::TABLE_ZH_CN.iter().all(|(k, _)| *k != key));
        }
        // 三行占位模型，全部是设计稿里的示例 ID（真实模型目录仍来自用户输入/拉取）
        assert_eq!(
            t("ph.models").split("\r\n").collect::<Vec<_>>(),
            vec!["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5"]
        );
        assert_eq!(EM_SETCUEBANNER, 0x1501);
    }

    #[test]
    fn native_edit_focus_notifications_map_to_editor_focus_states() {
        // 5 个原生输入框的 EN_SETFOCUS 必须映射到对应的 Focus，view_editor 才会画聚焦环
        assert_eq!(edit_focus_for_command(ID_EDIT_NAME), Some(Focus::EditName));
        assert_eq!(edit_focus_for_command(ID_EDIT_URL), Some(Focus::EditUrl));
        assert_eq!(edit_focus_for_command(ID_EDIT_MODELS_URL), Some(Focus::EditModelsUrl));
        assert_eq!(edit_focus_for_command(ID_EDIT_KEY), Some(Focus::EditKey));
        assert_eq!(edit_focus_for_command(ID_EDIT_MODELS), Some(Focus::EditModels));
        // 除这 5 个原生输入框外，WM_COMMAND 里的其他命令 id 都不参与输入框聚焦
        let mapped: Vec<usize> = (0..2000).filter(|id| edit_focus_for_command(*id).is_some()).collect();
        let mut expected = vec![ID_EDIT_NAME, ID_EDIT_URL, ID_EDIT_MODELS_URL, ID_EDIT_MODELS, ID_EDIT_KEY];
        expected.sort();
        assert_eq!(mapped, expected);
        assert_eq!(edit_focus_for_command(0), None);
        assert_eq!(edit_focus_for_command(999), None);
    }

    #[test]
    fn page_keys_scroll_by_most_of_a_viewport_and_clamp_to_bounds() {
        // 无需滚动（内容未超出视口）时不消费按键
        assert_eq!(page_scroll_target(VK_NEXT, 0.0, 0.0, 920.0), None);
        // PageDown / PageUp 约 85% 视口高度，并夹在 [0, max_scroll]
        let page = 920.0_f32 * 0.85;
        let down = page_scroll_target(VK_NEXT, 0.0, 2000.0, 920.0).unwrap();
        assert!((down - page).abs() < 0.01, "down={down}");
        assert_eq!(page_scroll_target(VK_NEXT, 400.0, 500.0, 920.0), Some(500.0));
        let up = page_scroll_target(VK_PRIOR, 900.0, 1000.0, 920.0).unwrap();
        assert!((up - (900.0 - page)).abs() < 0.01, "up={up}");
        assert_eq!(page_scroll_target(VK_PRIOR, 100.0, 500.0, 920.0), Some(0.0));
        // Home / End 直达页首 / 页尾
        assert_eq!(page_scroll_target(VK_HOME, 300.0, 500.0, 920.0), Some(0.0));
        assert_eq!(page_scroll_target(VK_END, 120.0, 500.0, 920.0), Some(500.0));
        // 小窗口下分页步长有 48px 下限
        assert_eq!(page_scroll_target(VK_NEXT, 0.0, 500.0, 20.0), Some(48.0));
        // 非分页键不处理
        assert_eq!(page_scroll_target(VK_DOWN, 0.0, 500.0, 920.0), None);
        assert_eq!(page_scroll_target(VK_SPACE, 0.0, 500.0, 920.0), None);
    }

    #[test]
    fn alt_and_f10_never_enter_the_system_menu_loop() {
        // 回归：窗口没有菜单。单独按 Alt / F10 时，WM_SYSKEYDOWN/UP 若交给
        // DefWindowProc 会进入模态菜单循环，绕过消息泵，PageUp/PageDown/Home/End
        // 会全部失效（直到真实鼠标点一下窗口）。按下与松开都必须被丢弃。
        assert!(is_menu_activation_key(WM_SYSKEYDOWN, VK_MENU));
        assert!(is_menu_activation_key(WM_SYSKEYUP, VK_MENU));
        assert!(is_menu_activation_key(WM_SYSKEYDOWN, VK_F10));
        assert!(is_menu_activation_key(WM_SYSKEYUP, VK_F10));
        // 其他系统组合键（Alt+End 等）、普通按键与其他消息不受影响
        assert!(!is_menu_activation_key(WM_SYSKEYDOWN, VK_END));
        assert!(!is_menu_activation_key(WM_SYSKEYUP, VK_NEXT));
        assert!(!is_menu_activation_key(WM_KEYDOWN, VK_MENU));
        assert!(!is_menu_activation_key(0x0101, VK_F10)); // WM_KEYUP
        assert!(!is_menu_activation_key(WM_LBUTTONDOWN, VK_MENU));
        assert!(!is_menu_activation_key(WM_SYSCOMMAND, VK_F10));
        // 兜底的 SC_KEYMENU 命令（含低 4 位保留位）整体吞掉；其他系统命令不受影响
        assert!(is_menu_activation_command(WM_SYSCOMMAND, SC_KEYMENU as usize));
        assert!(is_menu_activation_command(WM_SYSCOMMAND, 0xF10A));
        assert!(!is_menu_activation_command(WM_SYSCOMMAND, 0xF060)); // SC_CLOSE
        assert!(!is_menu_activation_command(WM_COMMAND, SC_KEYMENU as usize));
        assert!(!is_menu_activation_command(WM_KEYDOWN, 0));
    }

    #[test]
    fn early_toast_tick_rearms_for_the_remaining_time_instead_of_a_full_period() {
        // 回归：TOAST_MS=4200 的周期 WM_TIMER 可能在 until 前几毫秒到达（SetTimer
        // 与 Instant 的计时基准不完全一致）。旧实现此时什么都不做，提示要等下一个
        // 4200ms 周期才消失（实测停留约 8.4s，挡住命令栏）。到点后应按剩余时间补时。
        let t0 = Instant::now();
        let until = t0 + Duration::from_millis(TOAST_MS);
        // 到期或已过期：隐藏
        assert_eq!(toast_rearm_ms(until, until), None);
        assert_eq!(toast_rearm_ms(until + Duration::from_millis(5), until), None);
        // 在 4.2s 整到达前 2ms 被唤醒：只补 2ms，绝不重回一个完整周期
        let early = until - Duration::from_millis(2);
        assert_eq!(toast_rearm_ms(early, until), Some(2));
        let barely = until - Duration::from_millis(1);
        assert_eq!(toast_rearm_ms(barely, until), Some(1));
        // 亚毫秒余量向上取整，不会算出 0ms 忙循环
        let sub = until - Duration::from_micros(300);
        assert_eq!(toast_rearm_ms(sub, until), Some(1));
        // 正常剩余时间：起点恰好是一个整周期；中段不早于真实剩余毫秒
        assert_eq!(toast_rearm_ms(t0, until), Some(TOAST_MS as u32));
        assert_eq!(toast_rearm_ms(t0 + Duration::from_millis(TOAST_MS - 150), until), Some(150));
        let r = toast_rearm_ms(t0 + Duration::from_millis(1000), until).unwrap();
        assert!((3200..=3201).contains(&r), "rearm={r}");
        assert!(r as u64 >= TOAST_MS - 1000);
        // 即使极端提前（离到期还 4199ms）补时也接近一个周期而非翻倍
        let almost_full = toast_rearm_ms(t0 + Duration::from_millis(1), until).unwrap();
        assert!((4199..=4200).contains(&almost_full), "rearm={almost_full}");
    }

    #[test]
    fn apply_failure_copy_keeps_the_real_reason_verbatim() {
        // 不再有会话 guard 的专用文案：任何失败都带着真实原因进入弹窗，不能声称「未写入」。
        let other = ApplyError::other("Claude 配置已更新，但本地历史保存失败，请重启应用核对状态：磁盘满");
        let (title, body) = apply_failure_copy(&other);
        assert_eq!(title, apply_failed_title());
        assert_eq!(body, other.message);
    }

    fn detected_fixture(token: Option<&str>, api_key: Option<&str>, model: &str) -> DetectedConfig {
        DetectedConfig {
            file_path: PathBuf::from("C:/fixture/settings.json"),
            exists: true,
            base_url: Some("https://api.example.test/".into()),
            auth_token: token.map(str::to_string),
            api_key: api_key.map(str::to_string),
            primary_model: Some(model.into()),
            top_level_model: None,
            slot_models: vec![],
            other_env_model_keys: vec![],
        }
    }

    fn insp_fixture(detected: Option<DetectedConfig>) -> SettingsInspection {
        SettingsInspection {
            path: PathBuf::from("C:/fixture/settings.json"),
            exists: true,
            detected,
            error: None,
            checks: vec![],
        }
    }

    fn catalog_provider(id: u64, name: &str, auth: AuthMode, key: &str, models: &[&str]) -> Provider {
        let mut p = provider(id, name, "https://api.example.test");
        p.auth = auth;
        p.api_key = key.into();
        p.models = models.iter().map(|m| (*m).to_string()).collect();
        p
    }

    #[test]
    fn current_provider_marker_matches_real_config_not_browsing_selection() {
        let bearer = catalog_provider(1, "主力 Bearer", AuthMode::Bearer, "fake-bearer-key", &["m-a", "m-b"]);
        let apikey = catalog_provider(2, "备用 API Key", AuthMode::ApiKey, "fake-api-key", &["m-c"]);
        let list = vec![&bearer, &apikey];

        // 实际配置是 Bearer 供应商 A，即使浏览选择停在 B，当前配置标记仍应是 A。
        let mut insp = insp_fixture(Some(detected_fixture(Some("fake-bearer-key"), None, "m-b")));
        assert_eq!(current_provider_id(&insp, &list, Some(2)), Some(1));
        // 只改名不影响匹配；实际配置的模型可以是该供应商的任一模型。
        let mut renamed = bearer.clone();
        renamed.name = "改过名称".into();
        assert_eq!(current_provider_id(&insp, &[&renamed, &apikey], Some(2)), Some(1));
        // 外部删掉/改了主模型：连接档案仍完全对应 A，A 仍是当前配置。
        insp = insp_fixture(Some(detected_fixture(Some("fake-bearer-key"), None, "manual-other-model")));
        assert_eq!(current_provider_id(&insp, &list, None), Some(1));

        // 认证方式/Key/地址必须与真实配置吻合；库里改了 Key 而配置没变时不应继续宣称当前。
        let mut edited = bearer.clone();
        edited.api_key = "fake-new-key".into();
        assert_eq!(current_provider_id(&insp, &[&edited, &apikey], None), None);
        let mut wrong_url = bearer.clone();
        wrong_url.base_url = "https://other.example.test".into();
        assert_eq!(current_provider_id(&insp, &[&wrong_url, &apikey], None), None);
        // 同一 Key 写在另一种认证字段里不匹配。
        let swapped = catalog_provider(3, "错误认证", AuthMode::ApiKey, "fake-bearer-key", &["m-a"]);
        assert_eq!(current_provider_id(&insp, &[&swapped], None), None);

        // API Key 认证的供应商同理。
        let insp_key = insp_fixture(Some(detected_fixture(None, Some("fake-api-key"), "m-c")));
        assert_eq!(current_provider_id(&insp_key, &list, Some(1)), Some(2));

        // 两个认证键同时存在（歧义配置）或没有可用配置时不标记任何行。
        let ambiguous = insp_fixture(Some(detected_fixture(Some("fake-bearer-key"), Some("fake-api-key"), "m-a")));
        assert_eq!(current_provider_id(&ambiguous, &list, None), None);
        assert_eq!(current_provider_id(&insp_fixture(None), &list, Some(1)), None);
    }

    #[test]
    fn current_provider_marker_prefers_matching_model_then_last_applied_tiebreaker() {
        // 同地址同 Key 的两个别名：优先模型列表包含当前主模型的那一个。
        let a_wrong_model = catalog_provider(10, "A（不含当前模型）", AuthMode::Bearer, "fake-shared", &["other"]);
        let b_has_model = catalog_provider(11, "B（包含当前模型）", AuthMode::Bearer, "fake-shared", &["m-shared"]);
        let insp = insp_fixture(Some(detected_fixture(Some("fake-shared"), None, "m-shared")));
        assert_eq!(current_provider_id(&insp, &[&a_wrong_model, &b_has_model], Some(10)), Some(11));

        // 完全重复的连接档案无法从配置值区分：用最近一次成功应用记录决胜，无记录则取列表首项；
        // 永远只返回一个 ID，不会两行同时自称当前配置。
        let dup1 = catalog_provider(20, "重复一", AuthMode::Bearer, "fake-shared", &["m-shared"]);
        let dup2 = catalog_provider(21, "重复二", AuthMode::Bearer, "fake-shared", &["m-shared"]);
        assert_eq!(current_provider_id(&insp, &[&dup1, &dup2], Some(21)), Some(21));
        assert_eq!(current_provider_id(&insp, &[&dup1, &dup2], Some(999)), Some(20));
        assert_eq!(current_provider_id(&insp, &[&dup1, &dup2], None), Some(20));
    }

    #[test]
    fn apply_progress_is_monotonic_bounded_and_waits_for_background_completion() {
        let tick = Duration::from_millis(16);
        // 1) 后台一直停在准备阶段：进度缓慢前进但绝不满格、不虚报完成。
        let mut shown = 0.0f32;
        let mut last = 0.0f32;
        for i in 0..400u64 {
            let elapsed = Duration::from_millis(i * 16);
            shown = advance_apply_progress(shown, ApplyStage::Preparing.code(), elapsed, tick);
            assert!((0.0..=0.9).contains(&shown), "i={i} shown={shown}");
            assert!(shown + 1e-6 >= last, "进度不得回退：{last} -> {shown}");
            last = shown;
        }
        assert!(shown > 0.80, "耗时准备期间仍应缓慢前进，shown={shown}");
        assert!(shown < 1.0, "后台未返回不得到 100%");

        // 2) 真实阶段只会把目标推高：同样的时间下 Writing/Finalizing 的进度更大或相等。
        let elapsed = Duration::from_millis(320);
        let mut at_stage = Vec::new();
        for code in [
            ApplyStage::Preparing.code(),
            ApplyStage::Writing.code(),
            ApplyStage::Finalizing.code(),
        ] {
            let mut s = 0.0f32;
            for i in 0..=20u64 {
                s = advance_apply_progress(s, code, Duration::from_millis(i * 16), tick);
            }
            at_stage.push(s);
        }
        for pair in at_stage.windows(2) {
            assert!(pair[1] + 1e-6 >= pair[0], "阶段进度应单调：{at_stage:?}");
        }
        let _ = elapsed;

        // 3) 后台已经 Done：进度趋近并到达 1.0，且首轮足够平滑、不会第一帧就满。
        let mut shown = 0.0f32;
        let mut first = None;
        let mut reached_at = None;
        for i in 0..200u64 {
            let elapsed = Duration::from_millis(i * 16);
            shown = advance_apply_progress(shown, ApplyStage::Done.code(), elapsed, tick);
            if i == 0 {
                first = Some(shown);
                assert!(shown > 0.0 && shown < 0.15, "首帧应已启动但远未满：{shown}");
            }
            if shown >= 1.0 && reached_at.is_none() {
                reached_at = Some(elapsed);
            }
            assert!(shown <= 1.0);
        }
        assert_eq!(shown, 1.0);
        let reached = reached_at.expect("progress reaches 100%");
        assert!(reached >= Duration::from_millis(400), "progress animation must be visible, reached={reached:?}");
        // UI 另有最短展示门槛：通常约 0.6~0.7s 到 100%，再等到 900ms 才切绿色成功。
        assert_eq!(APPLY_MIN_PROGRESS_MS, 900);
        assert!(APPLY_SUCCESS_HOLD_MS >= 1800, "成功反馈应停留到用户能看清");
        assert!(first.unwrap() < 0.2);

        // 4) 非有限/异常输入被收敛，不允许画到按钮外或产生 NaN。
        assert!(advance_apply_progress(f32::NAN, 255, Duration::ZERO, Duration::ZERO).is_finite());
    }

    #[test]
    fn constrained_editor_controller_scrolls_with_wheel_and_page_keys_then_resets_when_room_returns() {
        use std::fs;
        use std::sync::atomic::AtomicU64;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "claude-switch-ui-editor-scroll-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("settings.json"), r#"{"env":{}}"#).unwrap();
        let svc = AppService::with_paths(dir.join("settings.json"), dir.join("state.dat")).unwrap();
        let mut st = UiState::new(svc, 1.0);
        st.page = PAGE_EDIT;
        st.client_w = 1000.0;
        st.client_h = 480.0;
        st.compute_geometries();
        let at_top = st.edit_geo.clone().expect("editor geometry");
        assert!(at_top.max_scroll > 128.0, "fixture viewport must need more than two wheel notches of page scroll");
        let max_scroll = at_top.max_scroll;
        assert_eq!(st.edit_scroll, 0.0);
        assert!(at_top.footer.bottom() > st.client_h, "footer starts below constrained viewport");

        // 滚轮向下：只移动整张表单，原生输入框几何与命中矩形同步跟随。
        st.on_wheel(100.0, 100.0, -120);
        assert!((st.edit_scroll - 64.0).abs() < 0.01);
        let after_wheel = st.edit_geo.as_ref().unwrap();
        assert!((at_top.name.y - after_wheel.name.y - 64.0).abs() < 0.01);
        assert!((at_top.footer.bottom() - after_wheel.footer.bottom() - 64.0).abs() < 0.01);

        // End 直达底部：页脚进入视口，保存/取消命中随最终几何更新；向上滚轮可回到中途。
        assert!(st.page_key(VK_END));
        let bottom = st.edit_geo.clone().unwrap();
        assert!((st.edit_scroll - max_scroll).abs() < 0.01);
        assert!((bottom.footer.bottom() - (st.client_h - PAGE_TOP)).abs() < 0.03);
        assert_eq!(bottom.hit(bottom.save_btn.cx(), bottom.save_btn.cy(), &st.make_editor_vm()), Some(Hit::Save));
        st.on_wheel(100.0, 100.0, 120);
        assert!((st.edit_scroll - (max_scroll - 64.0)).abs() < 0.01);

        // 高度恢复到常规最小值后回弹为 0，编辑页重新整卡可见且不再响应整页滚动/翻页。
        st.client_h = 720.0;
        st.compute_geometries();
        assert_eq!(st.edit_scroll, 0.0);
        let regular = st.edit_geo.as_ref().unwrap();
        assert_eq!(regular.max_scroll, 0.0);
        st.on_wheel(100.0, 100.0, -120);
        assert_eq!(st.edit_scroll, 0.0);
        assert!(!st.page_key(VK_NEXT));
        drop(st);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn copy_success_clears_any_older_toast_before_showing_inline_confirmation() {
        use std::fs;
        use std::sync::atomic::AtomicU64;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        // 只构造隔离的 UiState 来验证展示状态；不调用真实剪贴板或任何用户配置。
        let dir = std::env::temp_dir().join(format!(
            "claude-switch-ui-copy-feedback-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("settings.json"), r#"{"env":{}}"#).unwrap();
        let svc = AppService::with_paths(dir.join("settings.json"), dir.join("state.dat")).unwrap();
        let mut st = UiState::new(svc, 1.0);
        for stale_tone in [Tone::Error, Tone::Warning, Tone::Info, Tone::Success] {
            st.toast_now(stale_tone, "stale toast from an earlier action");
            assert!(st.toast.is_some());
            st.show_copy_success();
            assert!(st.copied, "成功反馈应由按钮上的已复制状态承担");
            assert!(
                st.toast.is_none(),
                "旧的 {stale_tone:?} toast 不得与绿色已复制状态并存"
            );
        }
        drop(st);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn applying_feedback_state_machine_switches_to_green_then_idle_and_shows_failure_modal() {
        use std::fs;
        use std::sync::atomic::AtomicU64;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        // 完全隔离的临时路径：只用于构造 UiState/AppService，不触碰任何真实 Claude 配置。
        let dir = std::env::temp_dir().join(format!(
            "claude-switch-ui-apply-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let settings = dir.join("settings.json");
        let vault = dir.join("state.dat");
        fs::write(&settings, r#"{"env":{}}"#).unwrap();
        let mut svc = AppService::with_paths(settings, vault).unwrap();
        let pid = svc
            .save_provider(
                None,
                ProviderDraft {
                    name: "假数据供应商".into(),
                    base_url: "https://api.example.test".into(),
                    models_url: String::new(),
                    auth: AuthMode::Bearer,
                    api_key: "fake-test-token-not-real-0123456789".into(),
                    models: vec!["fake-model-a".into()],
                },
            )
            .unwrap();
        let mut st = UiState::new(svc, 1.0);
        st.selected_provider = Some(pid);
        st.selected_model = Some("fake-model-a".into());
        let idle = st.make_main_vm();
        assert_eq!(idle.apply_view, ApplyVisual::Idle);
        assert!(idle.enabled.apply && !idle.applying);

        let make_run = |finished: Option<Result<ApplyOutcome, ApplyError>>, shown: f32| ApplyInFlight {
            provider_id: pid,
            model: "fake-model-a".into(),
            origin: ApplyOrigin::Window,
            started: Instant::now() - Duration::from_secs(2),
            last_tick: Instant::now() - Duration::from_millis(16),
            shown,
            stage: Arc::new(AtomicU8::new(ApplyStage::Done.code())),
            slot: Arc::new(Mutex::new(None)),
            join: None,
            finished,
        };

        // 成功返回已就绪、进度已接近满格：一帧后进入绿色「应用成功」，期间其他写入口锁定。
        st.apply_in_flight = Some(make_run(
            Some(Ok(ApplyOutcome {
                already_active: false,
                record: None,
                key_trust: claude_switch::service::KeyTrustOutcome::NotAttempted,
            })),
            0.99,
        ));
        st.poll_apply();
        assert!(st.apply_in_flight.is_none());
        assert!(st.apply_success_until.is_some(), "green success state armed");
        let vm = st.make_main_vm();
        assert_eq!(vm.apply_view, ApplyVisual::Success);
        assert!(!vm.applying);
        assert!(!vm.enabled.apply, "成功态按钮自身不再接受重复点击");
        assert!(
            vm.enabled.refresh && vm.enabled.add && vm.enabled.edit && vm.enabled.delete && vm.enabled.test,
            "后台写入已结束，其他入口应恢复；只有应用按钮暂时保持成功反馈"
        );
        assert!(st.toast.is_none(), "成功反馈由按钮承担，不再弹旧的底部 toast");

        // 停留期到点：恢复普通 accent 主按钮，可再次应用。
        st.apply_success_until = Some(Instant::now() - Duration::from_millis(1));
        st.poll_apply();
        assert!(st.apply_success_until.is_none());
        let back = st.make_main_vm();
        assert_eq!(back.apply_view, ApplyVisual::Idle);
        assert!(back.enabled.apply);

        // 后台返回失败：立即退出进度态，弹窗原样显示真实原因，不使用成功绿。
        st.apply_in_flight = Some(make_run(
            Some(Err(ApplyError {
                message: "写入 settings.json 失败：拒绝访问".into(),
            })),
            0.4,
        ));
        st.poll_apply();
        assert!(st.apply_in_flight.is_none());
        assert!(st.apply_success_until.is_none());
        let modal = st.modal.as_ref().expect("failure modal shown");
        assert_eq!(modal.vm.title, apply_failed_title());
        assert_eq!(modal.vm.message, "写入 settings.json 失败：拒绝访问");
        assert!(modal.vm.danger);
        assert_eq!(modal.vm.buttons.len(), 1);
        assert_eq!(modal.vm.buttons[0].label, t("btn.got_it"));
        let after_fail = st.make_main_vm();
        assert_eq!(after_fail.apply_view, ApplyVisual::Idle);
        drop(st);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fetch_caption_follows_editor_mode_and_form_values() {
        // 新增空表单：与设计稿字面一致（{Base URL} 占位保留）
        assert_eq!(
            fetch_caption(false, "", ""),
            tf("editor.fetch_caption.new", &[("token", "{Base URL}")])
        );
        // 填入 Base URL 后展示真实地址，末尾斜杠去掉（避免 //v1/models）
        assert_eq!(
            fetch_caption(false, "", "https://api.example.com/anthropic///"),
            tf(
                "editor.fetch_caption.new",
                &[("token", "https://api.example.com/anthropic")]
            )
        );
        // 编辑已有供应商且未设模型列表地址
        assert_eq!(
            fetch_caption(true, "", "https://api.example.com/anthropic"),
            tf(
                "editor.fetch_caption.editing",
                &[("token", "https://api.example.com/anthropic")]
            )
        );
        assert_eq!(
            fetch_caption(true, "   ", ""),
            tf("editor.fetch_caption.editing", &[("token", "{Base URL}")])
        );
        // 单独设置了模型列表地址：无论新增/编辑、Base URL 是否为空，都提示请求该地址下的 /models
        assert_eq!(
            fetch_caption(false, "https://api.minimax.cn/v1", ""),
            t("editor.fetch_caption_custom")
        );
        assert_eq!(
            fetch_caption(true, "https://api.minimax.cn/v1", "https://api.example.com"),
            t("editor.fetch_caption_custom")
        );
        // 空闲状态不显示任何说明；只有开始拉取/得到结果后才出现状态行。
        assert!(i18n::TABLE_EN.iter().all(|(k, _)| *k != "editor.fetch_idle"));
        assert!(i18n::TABLE_ZH_CN.iter().all(|(k, _)| *k != "editor.fetch_idle"));
    }

    #[test]
    fn template_autofill_alone_is_not_manual_content() {
        // 空白新增草稿：默认 Bearer、五项全空，选第一个模板无需确认。
        assert!(!form_has_manual_content(
            None,
            AuthMode::Bearer,
            "",
            "",
            "",
            "",
            "",
            false
        ));

        // 每个模板刚自动填充后的状态（ApiKey 与 Bearer 模板都覆盖）都不算用户内容，
        // 因此不输入任何信息、直接点另一个模板不应弹确认。
        for id in ["anthropic", "deepseek", "minimax", "openrouter", "digitalocean"] {
            let tpl = templates::find(id).unwrap_or_else(|| panic!("missing template {id}"));
            assert!(
                !form_has_manual_content(
                    Some(tpl),
                    tpl.auth,
                    tpl.name,
                    tpl.base_url,
                    "",
                    "",
                    "",
                    false
                ),
                "模板 {id} 的自动填充被误判为用户输入"
            );
        }
        let deepseek = templates::find("deepseek").unwrap();
        let minimax = templates::find("minimax").unwrap();
        assert_eq!(deepseek.auth, AuthMode::ApiKey);
        assert_eq!(minimax.auth, AuthMode::Bearer);
    }

    #[test]
    fn manual_edits_or_credentials_after_template_still_require_confirmation() {
        let tpl = templates::find("deepseek").unwrap();
        let clean = |auth: AuthMode,
                     name: &str,
                     base_url: &str,
                     models_url: &str,
                     key_input: &str,
                     models_text: &str,
                     key_is_masked: bool| {
            form_has_manual_content(
                Some(tpl),
                auth,
                name,
                base_url,
                models_url,
                key_input,
                models_text,
                key_is_masked,
            )
        };
        assert!(!clean(AuthMode::ApiKey, tpl.name, tpl.base_url, "", "", "", false));
        // 任意手改预填字段、改认证、填 Key、填/拉取/兜底模型或额外列表地址 -> 有用户内容。
        assert!(clean(AuthMode::ApiKey, "我的 DeepSeek", tpl.base_url, "", "", "", false));
        assert!(clean(AuthMode::ApiKey, tpl.name, "https://example.com/anthropic", "", "", "", false));
        assert!(clean(AuthMode::ApiKey, tpl.name, tpl.base_url, "https://api.deepseek.com", "", "", false));
        assert!(clean(AuthMode::ApiKey, tpl.name, tpl.base_url, "", "sk-user-typed", "", false));
        assert!(clean(AuthMode::ApiKey, tpl.name, tpl.base_url, "", "", "deepseek-chat", false));
        assert!(clean(AuthMode::Bearer, tpl.name, tpl.base_url, "", "", "", false));
        assert!(clean(AuthMode::ApiKey, tpl.name, tpl.base_url, "", "", "", true));
        // 手改后恢复成模板原值：最终没有用户内容，无需确认。
        assert!(!clean(AuthMode::ApiKey, tpl.name, tpl.base_url, "", "", "", false));

        // 没套过模板时，任何手填字段或切到 API Key 都算已有内容。
        assert!(!form_has_manual_content(None, AuthMode::Bearer, "", "", "", "", "", false));
        for manual in [
            form_has_manual_content(None, AuthMode::Bearer, "自定义", "", "", "", "", false),
            form_has_manual_content(None, AuthMode::Bearer, "", "https://example.com", "", "", "", false),
            form_has_manual_content(None, AuthMode::Bearer, "", "", "https://example.com/v1", "", "", false),
            form_has_manual_content(None, AuthMode::Bearer, "", "", "", "sk-user-typed", "", false),
            form_has_manual_content(None, AuthMode::Bearer, "", "", "", "", "model-a", false),
            form_has_manual_content(None, AuthMode::ApiKey, "", "", "", "", "", false),
            form_has_manual_content(None, AuthMode::Bearer, "", "", "", "", "", true),
        ] {
            assert!(manual);
        }
    }
    #[test]
    fn startup_registration_action_never_enables_autostart_but_preserves_existing_state() {
        let st = |registered, enabled, disabled_by_user, approval_present| autostart::StartupStatus { registered, enabled, disabled_by_user, approval_present, command: None };
        assert_eq!(startup_registration_action(true, Some(&st(false, false, false, false))), StartupRegistrationAction::AlreadySettled);
        assert_eq!(startup_registration_action(false, None), StartupRegistrationAction::RetryLater);
        // Fresh install with no Run entry: settle the marker without writing autostart.
        assert_eq!(startup_registration_action(false, Some(&st(false, false, false, false))), StartupRegistrationAction::KeepRegistryState);
        // Existing opt-in (Settings toggle or the installer's autostart task).
        assert_eq!(startup_registration_action(false, Some(&st(true, true, false, false))), StartupRegistrationAction::KeepRegistryState);
        // Task Manager / Startup settings may keep the Run value but mark StartupApproved disabled.
        assert_eq!(startup_registration_action(false, Some(&st(true, false, true, true))), StartupRegistrationAction::KeepRegistryState);
        assert_eq!(startup_registration_action(false, Some(&st(false, false, true, true))), StartupRegistrationAction::KeepRegistryState, "explicit OS approval must never be overridden");
    }

    #[test]
    fn mask_preference_changes_only_display_and_copy_values_stay_raw() {
        let raw_tok = "fake-test-token-not-real-0123456789";
        let raw_key = "fake-api-key-not-real-9876543210";
        assert_eq!(detected_auth_value(Some(raw_tok), Some(raw_key)), Some(raw_tok));
        assert_eq!(detected_auth_value(Some(""), Some(raw_key)), Some(raw_key));
        assert_eq!(detected_auth_value(None, None), None);
        let masked = display_auth_value(Some(raw_tok), None, true);
        assert_eq!(masked, mask_key(raw_tok));
        assert!(!masked.contains(raw_tok));
        for legacy in ["ANTHROPIC_AUTH_TOKEN =", "ANTHROPIC_API_KEY ="] { assert!(!masked.contains(legacy)); }
        assert_eq!(display_auth_value(Some(raw_tok), None, false), raw_tok);
        assert_eq!(display_auth_value(None, Some(raw_key), true), mask_key(raw_key));
        assert_eq!(display_auth_value(None, Some(raw_key), false), raw_key);
        assert_eq!(display_auth_value(None, None, false), t("value.unset"));

        use std::fs;
        use std::sync::atomic::AtomicU64;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("claude-switch-ui-mask-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("settings.json"), r#"{"env":{}}"#).unwrap();
        let mut svc = AppService::with_paths(dir.join("settings.json"), dir.join("state.dat")).unwrap();
        let pid = svc.save_provider(None, ProviderDraft { name: "Fake provider".into(), base_url: "https://api.example.test".into(), models_url: String::new(), auth: AuthMode::Bearer, api_key: raw_key.into(), models: vec!["fake-model".into()] }).unwrap();
        let mut st = UiState::new(svc, 1.0);
        st.insp = insp_fixture(Some(DetectedConfig { base_url: Some("https://api.example.test/".into()), auth_token: Some(raw_tok.into()), ..detected_fixture(None, None, "fake-model") }));
        st.selected_provider = Some(pid);
        st.selected_model = Some("fake-model".into());
        st.mask_keys = true;
        let vm = st.make_main_vm();
        assert_eq!(vm.hero.auth_text, mask_key(raw_tok));
        assert_eq!(detected_auth_value(st.insp.detected.as_ref().unwrap().auth_token.as_deref(), None), Some(raw_tok), "copy source stays the complete underlying credential");
        assert_eq!(vm.details.as_ref().unwrap().masked_key, mask_key(raw_key));
        assert!(vm.hero.can_copy_key && vm.hero.can_copy_base);
        st.mask_keys = false;
        let vm = st.make_main_vm();
        assert_eq!(vm.hero.auth_text, raw_tok);
        assert_eq!(vm.details.as_ref().unwrap().masked_key, raw_key);
        assert_eq!(vm.hero.base_url, "https://api.example.test/");
        drop(st);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn catalog_wheel_scrolls_only_the_structured_viewport_and_clamps() {
        use std::fs;
        use std::sync::atomic::AtomicU64;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("claude-switch-ui-wheel-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("settings.json"), r#"{"env":{}}"#).unwrap();
        let svc = AppService::with_paths(dir.join("settings.json"), dir.join("state.dat")).unwrap();
        let mut st = UiState::new(svc, 2.0);
        st.client_w = 1252.0;
        st.client_h = 920.0;
        st.page = PAGE_EDIT;
        let models: Vec<String> = (0..40)
            .map(|i| match i % 4 {
                0 => format!("claude-test-{i:02}"),
                1 => format!("gpt-test-{i:02}"),
                2 => format!("qwen3-test-{i:02}"),
                _ => format!("acme/opaque-{i:02}"),
            })
            .collect();
        st.catalog = Some(CatalogState {
            selected: models.iter().cloned().collect(),
            fetched: models,
            ..Default::default()
        });
        st.compute_geometries();
        let area = st.edit_geo.as_ref().unwrap().catalog.as_ref().unwrap().viewport;
        let (x, y) = (area.cx(), area.cy());
        assert!(st.edit_geo.as_ref().unwrap().catalog.as_ref().unwrap().max_scroll > 300.0);
        assert!(st.edit_geo.as_ref().unwrap().models.contains(599.0, 521.0), "default 1252x920 catalog field: {:?}", st.edit_geo.as_ref().unwrap().models);
        st.on_wheel(599.0, 521.0, -120);
        let one_notch = st.catalog.as_ref().unwrap().scroll;
        assert!((one_notch - CATALOG_MODEL_H * 3.0).abs() < 0.01, "one wheel notch moves three rows, got {one_notch}");
        assert_eq!(st.edit_geo.as_ref().unwrap().catalog.as_ref().unwrap().scroll, one_notch);
        assert_eq!(st.edit_scroll, 0.0, "wheel inside the catalog never scrolls the whole editor");
        st.on_wheel(x, y, 120);
        assert!(st.catalog.as_ref().unwrap().scroll.abs() < 0.01);
        st.on_wheel(x, y, -120 * 100);
        let max_scroll = st.edit_geo.as_ref().unwrap().catalog.as_ref().unwrap().max_scroll;
        assert!((st.catalog.as_ref().unwrap().scroll - max_scroll).abs() < 0.01);
        st.on_wheel(x, y, 120 * 100);
        assert!(st.catalog.as_ref().unwrap().scroll.abs() < 0.01);
        // The groups include the numeric version family, not a catch-all for qwen3.
        let names: Vec<String> = st.make_catalog_vm().unwrap().groups.into_iter().map(|g| g.name).collect();
        assert!(names.iter().any(|n| n == "Qwen"));
        let qwen = st.make_catalog_vm().unwrap().groups.into_iter().find(|g| g.name == "Qwen").unwrap();
        assert_eq!(qwen.models.len(), 10);
        drop(st);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn deselect_all_clears_every_model_but_keeps_the_fetched_catalog_available() {
        use std::fs;
        use std::sync::atomic::AtomicU64;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("claude-switch-ui-deselect-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("settings.json"), r#"{"env":{}}"#).unwrap();
        let svc = AppService::with_paths(dir.join("settings.json"), dir.join("state.dat")).unwrap();
        let mut st = UiState::new(svc, 1.0);
        st.client_w = 1252.0;
        st.client_h = 920.0;
        st.page = PAGE_EDIT;
        st.editing_id = None;
        let fetched: Vec<String> = (0..36).map(|i| format!("fixture-model-{i:02}")).collect();
        let selected: HashSet<String> = fetched.iter().filter(|id| id.ends_with('0') || id.ends_with('7')).cloned().collect();
        assert_eq!(selected.len(), 7);
        st.catalog = Some(CatalogState {
            selected,
            fetched: fetched.clone(),
            extras: vec!["manual/kept-as-unchecked-extra".into()],
            query: "fixture".into(),
            scroll: 42.0,
            ..Default::default()
        });
        st.focus = Some(Focus::CatalogDeselectAll);
        st.fetch_status = "Fetched 36 models.".into();
        st.compute_geometries();
        let g = st.edit_geo.as_ref().unwrap();
        let btn = g.catalog_deselect_btn.expect("visible while all/part of the list is selected");
        let evm = st.make_editor_vm();
        assert_eq!(evm.catalog.as_ref().unwrap().selected, 7);
        assert!(g.hit(btn.cx(), btn.cy(), &evm) == Some(Hit::CatalogDeselectAll));
        assert_eq!(st.catalog_lines().len(), 7);

        st.deselect_all_catalog_models();

        let catalog = st.catalog.as_ref().unwrap();
        assert!(catalog.selected.is_empty(), "filtered/hidden checked ids are cleared too");
        assert_eq!(catalog.fetched, fetched, "no fetched row is discarded");
        assert_eq!(catalog.extras.len(), 1);
        assert_eq!(catalog.query, "fixture", "search text is preserved");
        assert!(st.catalog_lines().is_empty());
        assert_eq!(st.fetch_status, "Fetched 36 models.", "fetch result stays visible; no save lecture is added");
        assert_eq!(st.focus, Some(Focus::CatalogSearch), "disabled control hands keyboard focus back to the catalog");
        let evm = st.make_editor_vm();
        let cvm = evm.catalog.as_ref().unwrap();
        assert_eq!((cvm.selected, cvm.total), (0, 36), "rows remain visible and unchecked");
        let g = st.edit_geo.as_ref().unwrap();
        let btn = g.catalog_deselect_btn.expect("button stays in place when nothing is selected");
        assert_eq!(g.hit(btn.cx(), btn.cy(), &evm), None, "nothing-selected button is disabled");
        // Idempotent second invocation cannot change anything.
        st.deselect_all_catalog_models();
        assert!(st.catalog.as_ref().unwrap().selected.is_empty());
        assert!(st.editor_tab_list().iter().all(|t| *t != TabItem::SelfDrawn(Focus::CatalogDeselectAll)));

        // Re-checking one row works after clearing; enabling state gates the action while busy.
        st.catalog.as_mut().unwrap().selected.insert(fetched[3].clone());
        st.focus = Some(Focus::CatalogDeselectAll);
        assert!(st.editor_tab_list().iter().any(|t| *t == TabItem::SelfDrawn(Focus::CatalogDeselectAll)));
        st.fetch_status.clear(); // native model EDIT handle is null in this headless fixture; reset status separately
        drop(st);
        let _ = fs::remove_dir_all(&dir);
    }

    fn settings_test_state(scale: f32) -> (UiState, PathBuf) {
        use std::fs;
        use std::sync::atomic::AtomicU64;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("claude-switch-ui-settings-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("settings.json"), r#"{"env":{}}"#).unwrap();
        let svc = AppService::with_paths(dir.join("settings.json"), dir.join("state.dat")).unwrap();
        let mut st = UiState::new(svc, scale);
        st.client_w = 1252.0;
        st.client_h = 920.0;
        st.page = PAGE_MAIN;
        st.settings_open = true;
        // Synthetic, deterministic registry snapshot: headless fixtures never read or write
        // the real startup entry. Autostart on makes the subordinate tray row interactive.
        st.autostart_on = true;
        (st, dir)
    }

    /// Only a real sign-in launch (marker from the Run entry) with the preference checked and
    /// autostart enabled in the registry may start hidden. A manual double-click must always
    /// show the window, even when every stored switch is on.
    #[test]
    fn startup_hides_only_for_marked_sign_in_launch_with_preference_and_autostart_on() {
        assert!(should_start_in_tray(true, true, true));
        for minimize in [false, true] {
            for autostart in [false, true] {
                assert!(
                    !should_start_in_tray(false, minimize, autostart),
                    "manual launch must stay visible (pref={minimize}, autostart={autostart})"
                );
            }
        }
        assert!(!should_start_in_tray(true, true, false), "autostart off greys out and disables hidden sign-in startup");
        assert!(!should_start_in_tray(true, false, true), "unchecked tray option shows the window at sign-in");
        assert!(!should_start_in_tray(true, false, false));
        // The subordinate tray option and key masking stay on by default; autostart is opt-in
        // and only affects hiding when the registry confirms an enabled Run entry.
        let prefs = i18n::UiPrefs::default();
        assert!(prefs.minimize_to_tray && prefs.mask_keys);
        assert!(should_start_in_tray(true, prefs.minimize_to_tray, true));
        assert!(!should_start_in_tray(false, prefs.minimize_to_tray, true));
    }

    /// The daily tray lives for the whole process: restoring reveals or fronts the window
    /// without changing its placement, and close hides only until an explicit exit request.
    #[test]
    fn daily_tray_restore_and_close_semantics_are_independent_of_startup_preferences() {
        assert_eq!(tray_reveal(true, false), TrayReveal::Foreground, "a visible window is only brought forward");
        assert_eq!(tray_reveal(false, false), TrayReveal::ShowHidden, "hidden window is shown at its current placement");
        assert_eq!(tray_reveal(true, true), TrayReveal::RestoreMinimized, "normal minimise is restored, not merely shown");
        assert_eq!(tray_reveal(false, true), TrayReveal::RestoreMinimized, "hidden while minimised still restores");

        assert_eq!(close_disposition(true, false), CloseDisposition::HideToTray, "X hides while the tray owns the app");
        assert_eq!(close_disposition(true, true), CloseDisposition::CloseWindow, "tray Exit / session end really closes");
        assert_eq!(close_disposition(false, false), CloseDisposition::CloseWindow, "without a tray icon closing falls back to a real exit");
        assert_eq!(close_disposition(false, true), CloseDisposition::CloseWindow);
    }

    /// The tray row is directly under autostart, starts checked, toggles and persists through
    /// mouse and keyboard, and becomes completely inert (greyed) while autostart is off.
    #[test]
    fn tray_toggle_is_checked_by_default_persists_and_is_inert_when_autostart_is_off() {
        let (mut st, dir) = settings_test_state(1.0);
        let prefs_path = i18n::prefs_path_for_vault(st.service.vault_path());
        assert!(st.minimize_to_tray, "new state defaults the tray option to checked");
        let g = settings_layout(st.client_w, st.client_h, st.proxy.enabled);
        let (tx, ty) = (g.tray_toggle.cx(), g.tray_toggle.cy());
        assert!(g.tray_toggle.y > g.autostart_toggle.y && g.tray_toggle.bottom() < g.mask_toggle.y);

        // Pointer path while autostart is on: hover, press, release flips and saves.
        st.on_mouse_move(tx, ty);
        assert_eq!(st.hover, Some(Hit::SettingsTray));
        st.on_lbutton_down(tx, ty);
        assert_eq!(st.pressed, Some(Hit::SettingsTray));
        assert_eq!(st.settings_focus, SETTINGS_FOCUS_TRAY);
        st.on_lbutton_up(tx, ty);
        assert!(!st.minimize_to_tray, "click unchecks the tray option");
        assert!(!st.make_settings_vm().minimize_to_tray);
        assert!(!should_start_in_tray(true, st.minimize_to_tray, st.autostart_on));
        let saved = i18n::UiPrefs::load(&prefs_path);
        assert!(!saved.minimize_to_tray, "unchecking persists immediately");
        assert!(saved.mask_keys, "saving the tray choice keeps unrelated preferences");

        // Keyboard activation flips it back on and persists true.
        st.settings_focus = SETTINGS_FOCUS_TRAY;
        st.settings_focus_visible = true;
        st.settings_activate_focus();
        assert!(st.minimize_to_tray);
        assert!(i18n::UiPrefs::load(&prefs_path).minimize_to_tray);
        assert!(should_start_in_tray(true, st.minimize_to_tray, st.autostart_on));

        // Autostart off (as read back from the registry): the row stays visible with its
        // stored checked value but is greyed, not hoverable, not clickable, not focusable.
        st.autostart_on = false;
        st.hover = None;
        st.pressed = None;
        st.settings_focus_visible = false;
        st.settings_focus = SETTINGS_FOCUS_MASK;
        let vm = st.make_settings_vm();
        assert!(vm.minimize_to_tray && !vm.autostart_on, "stored choice remains visible under the greyed switch");
        assert!(!st.settings_focusable().contains(&SETTINGS_FOCUS_TRAY), "greyed tray row leaves the Tab order");
        st.on_mouse_move(tx, ty);
        assert_eq!(st.hover, None, "greyed tray row shows no hover state");
        st.on_lbutton_down(tx, ty);
        assert_eq!(st.pressed, None, "greyed tray row cannot be pressed");
        assert_eq!(st.settings_focus, SETTINGS_FOCUS_MASK, "clicking the greyed row does not even move focus onto it");
        st.on_lbutton_up(tx, ty);
        assert!(st.minimize_to_tray, "clicking the greyed row leaves the stored choice untouched");
        st.settings_focus = SETTINGS_FOCUS_TRAY;
        st.settings_activate_focus();
        st.toggle_minimize_to_tray();
        assert!(st.minimize_to_tray, "keyboard/direct activation is also inert while greyed");
        assert!(i18n::UiPrefs::load(&prefs_path).minimize_to_tray, "greyed state does not rewrite prefs");
        // The greyed neighbour still leaves its siblings interactive.
        st.settings_focus = SETTINGS_FOCUS_AUTOSTART;
        let g = settings_layout(st.client_w, st.client_h, st.proxy.enabled);
        st.on_mouse_move(g.mask_toggle.cx(), g.mask_toggle.cy());
        assert_eq!(st.hover, Some(Hit::SettingsMask));

        // Autostart back on: the previously stored choice is active again and clickable.
        st.autostart_on = true;
        st.on_mouse_move(tx, ty);
        assert_eq!(st.hover, Some(Hit::SettingsTray));
        st.on_lbutton_down(tx, ty);
        st.on_lbutton_up(tx, ty);
        assert!(!st.minimize_to_tray);
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Rendered pixels: enabled tray switch uses the accent/muted palette; disabled keeps the
    /// knob at the stored side but both tracks are neutral warm greys with no accent pixels.
    #[test]
    fn tray_toggle_renders_accent_when_enabled_and_greyed_when_autostart_is_off() {
        let (mut st, dir) = settings_test_state(1.0);
        let (cw, ch) = (1252usize, 920usize);
        st.focus = Some(Focus::Settings);
        let render = |st: &mut UiState| -> Vec<u32> {
            let mut c = Canvas::new(cw as i32, ch as i32, st.scale);
            st.render_frame(&mut c);
            unsafe { windows_sys::Win32::Graphics::Gdi::GdiFlush(); }
            c.pixels().to_vec()
        };
        let g = settings_layout(cw as f32, ch as f32, st.proxy.enabled);
        let r = g.tray_toggle;
        let rgb = |frame: &[u32], x: f32, y: f32| frame[y as usize * cw + x as usize] & 0x00FF_FFFF;
        let left_track = (r.x + 6.0, r.cy());
        let right_track = (r.right() - 6.0, r.cy());
        let right_knob = (r.right() - 11.0, r.cy());
        let left_knob = (r.x + 11.0, r.cy());

        // Enabled, checked (default): accent track on the left, white knob on the right.
        let enabled_on = render(&mut st);
        assert_eq!(rgb(&enabled_on, left_track.0, left_track.1), ACCENT & 0x00FF_FFFF);
        assert_eq!(rgb(&enabled_on, right_knob.0, right_knob.1), SURFACE & 0x00FF_FFFF);

        // Enabled, unchecked: muted track on the right, knob on the left.
        st.minimize_to_tray = false;
        let enabled_off = render(&mut st);
        assert_eq!(rgb(&enabled_off, right_track.0, right_track.1), MUTED & 0x00FF_FFFF);
        assert_eq!(rgb(&enabled_off, left_knob.0, left_knob.1), SURFACE & 0x00FF_FFFF);
        assert_ne!(rgb(&enabled_off, right_track.0, right_track.1), TOGGLE_DISABLED_OFF & 0x00FF_FFFF);

        // Autostart off, stored value still checked: no accent, neutral disabled-on track.
        st.autostart_on = false;
        st.minimize_to_tray = true;
        let disabled_on = render(&mut st);
        assert_eq!(rgb(&disabled_on, left_track.0, left_track.1), TOGGLE_DISABLED_ON & 0x00FF_FFFF);
        assert_eq!(rgb(&disabled_on, right_knob.0, right_knob.1), SURFACE & 0x00FF_FFFF);
        assert_ne!(rgb(&disabled_on, left_track.0, left_track.1), ACCENT & 0x00FF_FFFF);
        assert_ne!(TOGGLE_DISABLED_ON, ACCENT);

        // Autostart off, stored value unchecked: lighter disabled-off track, knob stays left.
        st.minimize_to_tray = false;
        let disabled_off = render(&mut st);
        assert_eq!(rgb(&disabled_off, right_track.0, right_track.1), TOGGLE_DISABLED_OFF & 0x00FF_FFFF);
        assert_eq!(rgb(&disabled_off, left_knob.0, left_knob.1), SURFACE & 0x00FF_FFFF);
        assert_ne!(TOGGLE_DISABLED_OFF, MUTED);
        assert_ne!(TOGGLE_DISABLED_ON, TOGGLE_DISABLED_OFF, "checked and unchecked stay distinguishable while greyed");
        // Hovering the greyed row renders exactly the same pixels as the neutral disabled frame.
        st.on_mouse_move(r.cx(), r.cy());
        assert_eq!(render(&mut st), disabled_off, "disabled toggle has no hover highlight");
        // Every pixel inside the greyed pill is neutral; the accent never leaks through.
        for y in r.y as usize..r.bottom() as usize {
            for x in r.x as usize..r.right() as usize {
                let px = disabled_off[y * cw + x] & 0x00FF_FFFF;
                assert!(px != ACCENT & 0x00FF_FFFF && px != ACCENT_HOVER & 0x00FF_FFFF && px != ACCENT_ACTIVE & 0x00FF_FFFF, "accent pixel at ({x},{y})");
            }
        }
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
fn proxy_controls_persist_choices_validate_before_testing_and_render_results() {
    let (mut st, dir) = settings_test_state(1.0);
    let path = proxy::proxy_path_for_vault(st.service.vault_path());
    assert_eq!(proxy::load_proxy(&path).unwrap(), None, "UiState alone performs no disk writes");
    assert!(!st.proxy.enabled && st.proxy.scheme == ProxyScheme::Http, "a fresh GUI starts direct");
    assert!(st.proxy.host.is_empty() && st.proxy.port == 0 && st.proxy_port_text.is_empty(), "no proxy address or port is prefilled");
    let initial = settings_layout(st.client_w, st.client_h, st.proxy.enabled);
    assert!(!initial.proxy_expanded && initial.panel.h == SETTINGS_H_COLLAPSED);
    assert_eq!(st.settings_focusable(), vec![SETTINGS_FOCUS_LANGUAGE, SETTINGS_FOCUS_AUTOSTART, SETTINGS_FOCUS_TRAY, SETTINGS_FOCUS_MASK, SETTINGS_FOCUS_PROXY_ENABLE, SETTINGS_FOCUS_UPDATE, SETTINGS_FOCUS_AUTO_UPDATE, SETTINGS_FOCUS_DONE], "disabled proxy controls stay out of the Tab order; Skip stays absent until a version is offered");

    // Opting in persists immediately and expands the blank detail card for the user to fill.
    st.on_proxy_enable_clicked();
    assert!(st.proxy.enabled);
    let opted_in = proxy::load_proxy(&path).unwrap().unwrap();
    assert!(opted_in.enabled && opted_in.scheme == ProxyScheme::Http && opted_in.host.is_empty() && opted_in.port == 0);
    assert!(opted_in.username.is_empty() && opted_in.password.is_empty());
    assert_eq!(st.settings_focusable(), (0..=SETTINGS_FOCUS_AUTO_UPDATE).chain(std::iter::once(SETTINGS_FOCUS_DONE)).collect::<Vec<_>>(), "all proxy controls, the active tray row and the launch-check opt-out are keyboard reachable when enabled");

    // Switching the master toggle off persists immediately, collapses the detail card and
// moves focus off a field that has just disappeared.
    st.settings_focus = SETTINGS_FOCUS_PROXY_HOST;
    let open = settings_layout(st.client_w, st.client_h, st.proxy.enabled);
    assert!(open.proxy_expanded && open.panel.h == SETTINGS_H);
    assert!(open.proxy_host.h > 0.0 && open.proxy_socks5_btn.w > 0.0);
    st.on_proxy_enable_clicked();
    assert_eq!(st.settings_focus, SETTINGS_FOCUS_PROXY_ENABLE);
    let closed = settings_layout(st.client_w, st.client_h, st.proxy.enabled);
    assert!(!closed.proxy_expanded && closed.panel.h == SETTINGS_H_COLLAPSED);
    assert_eq!(closed.proxy_host, Rect::default());
    assert_eq!(closed.proxy_socks5_btn, Rect::default());
    assert_eq!(closed.proxy_test_btn, Rect::default());
    assert_eq!(closed.proxy_toggle, open.proxy_toggle, "switch stays under the pointer");
    assert!(closed.done_btn.y < open.done_btn.y && closed.update_btn.y < open.update_btn.y);
    assert_eq!(st.make_settings_vm().proxy_test_text, "", "collapsed card carries no stale status");
    let saved = proxy::load_proxy(&path).unwrap().unwrap();
    assert!(!saved.enabled && saved.scheme == ProxyScheme::Http && saved.host.is_empty() && saved.port == 0);
    assert!(saved.username.is_empty() && saved.password.is_empty());
    assert!(!st.make_settings_vm().proxy_enabled);
    assert_eq!(st.settings_focusable(), vec![SETTINGS_FOCUS_LANGUAGE, SETTINGS_FOCUS_AUTOSTART, SETTINGS_FOCUS_TRAY, SETTINGS_FOCUS_MASK, SETTINGS_FOCUS_PROXY_ENABLE, SETTINGS_FOCUS_UPDATE, SETTINGS_FOCUS_AUTO_UPDATE, SETTINGS_FOCUS_DONE], "collapsed scheme, fields and test leave the Tab order");
    // Scheme and Test are inert while disabled.
    st.select_proxy_scheme(ProxyScheme::Socks5);
    st.on_proxy_test_clicked();
    assert_eq!(st.proxy.scheme, ProxyScheme::Http);
    assert!(st.proxy_test_in_flight.is_none() && st.proxy_test_text.is_empty());

    st.on_proxy_enable_clicked();
    assert!(st.proxy.enabled);
    let reopened = settings_layout(st.client_w, st.client_h, st.proxy.enabled);
    assert!(reopened.proxy_expanded && reopened.panel.h == SETTINGS_H && reopened == open, "re-enabling restores the full card and footer positions");
    st.select_proxy_scheme(ProxyScheme::Socks5);
    let saved = proxy::load_proxy(&path).unwrap().unwrap();
    assert!(saved.enabled && saved.scheme == ProxyScheme::Socks5);
    assert!(!st.make_settings_vm().proxy_test_busy);

    // Partial credentials are rejected locally with an inline error; no worker is started.
    // The headless fixture has no native EDIT controls, so supply a syntactically valid endpoint.
    st.proxy.host = "127.0.0.1".into();
    st.proxy.port = 7897;
    st.proxy.username = "fake-user".into();
    st.on_proxy_test_clicked();
    assert!(st.proxy_test_in_flight.is_none(), "invalid settings must not trigger network I/O");
    assert_eq!(st.proxy_test_tone, Tone::Error);
    assert_eq!(st.proxy_test_text, t("settings.proxy.error.credentials_partial"));
    st.proxy.username.clear();
    assert!(st.proxy.validate().is_ok());

    // Worker results map to localized inline status without being persisted anywhere.
    let slot: Arc<Mutex<Option<ProxyTestResult>>> = Arc::new(Mutex::new(None));
    st.proxy_test_in_flight = Some(ProxyTestInFlight { cancel: Arc::new(AtomicBool::new(false)), slot: slot.clone(), _join: None });
    let busy = st.make_settings_vm();
    assert!(busy.proxy_test_busy);
    assert_eq!(busy.proxy_test_text, t("settings.proxy.testing"));
    for (status, tone) in [
        (ProxyTestStatus::Reachable { http_status: 200 }, Tone::Success),
        (ProxyTestStatus::AuthFailed, Tone::Error),
        (ProxyTestStatus::Timeout, Tone::Warning),
        (ProxyTestStatus::Unreachable, Tone::Error),
        (ProxyTestStatus::Failed, Tone::Error),
        (ProxyTestStatus::Cancelled, Tone::Neutral),
    ] {
        if st.proxy_test_in_flight.is_none() {
            st.proxy_test_in_flight = Some(ProxyTestInFlight { cancel: Arc::new(AtomicBool::new(false)), slot: slot.clone(), _join: None });
        }
        *slot.lock().unwrap() = Some(ProxyTestResult { status: status.clone(), elapsed_ms: 528 });
        st.poll_proxy_test();
        let vm = st.make_settings_vm();
        assert!(st.proxy_test_in_flight.is_none());
        assert_eq!(vm.proxy_test_tone, tone, "{status:?}");
        let expected = match &status {
            ProxyTestStatus::Reachable { http_status } => tf("settings.proxy.reachable", &[("status", &http_status.to_string()), ("ms", "528")]),
            ProxyTestStatus::AuthFailed => t("settings.proxy.auth_failed").to_string(),
            ProxyTestStatus::Timeout => t("settings.proxy.timeout").to_string(),
            ProxyTestStatus::Unreachable => t("settings.proxy.unreachable").to_string(),
            ProxyTestStatus::Failed => t("settings.proxy.failed").to_string(),
            ProxyTestStatus::Cancelled => t("settings.proxy.cancelled").to_string(),
        };
        assert_eq!(vm.proxy_test_text, expected, "{status:?}");
    }
    st.cancel_proxy_test(true);
    assert!(st.proxy_test_text.is_empty() && st.proxy_test_tone == Tone::Neutral);
    drop(st);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Clicking a toggle with the mouse must not leave a ring that makes it look larger than its
/// siblings. Its track is always 40×22; only keyboard traversal reveals a 2px-outward ring.
#[test]
fn pointer_focused_toggle_keeps_track_size_and_keyboard_focus_reveals_ring() {
    let (mut st, dir) = settings_test_state(1.0);
    let (cw, ch): (usize, usize) = (1252, 920);
    st.focus = Some(Focus::Settings);
    st.proxy.enabled = true; // fresh state is disabled; this test turns an active proxy off
    let open = settings_layout(1252.0, 920.0, true);
    assert_eq!(open.proxy_toggle.right(), open.autostart_toggle.right());
    assert_eq!(open.proxy_toggle.right(), open.mask_toggle.right());
    assert_eq!((open.proxy_toggle.w, open.proxy_toggle.h), (40.0, 22.0));
    assert_eq!((open.mask_toggle.w, open.mask_toggle.h), (40.0, 22.0));
    assert_eq!((open.autostart_toggle.w, open.autostart_toggle.h), (40.0, 22.0));

    // Real mouse path: move onto the proxy switch, press and release. No native HWND exists in
    // this fixture, so the tween settles immediately; the flag is what painting depends on.
    st.on_mouse_move(open.proxy_toggle.cx(), open.proxy_toggle.cy());
    st.on_lbutton_down(open.proxy_toggle.cx(), open.proxy_toggle.cy());
    assert_eq!(st.settings_focus, SETTINGS_FOCUS_PROXY_ENABLE);
    assert!(!st.settings_focus_visible, "self-drawn pointer focus is not focus-visible");
    let pointer_vm = st.make_settings_vm();
    assert_eq!(pointer_vm.focus, Some(SETTINGS_FOCUS_PROXY_ENABLE));
    assert!(!pointer_vm.focus_visible);
    st.on_lbutton_up(open.proxy_toggle.cx(), open.proxy_toggle.cy());
    assert!(!st.proxy.enabled && !st.settings_focus_visible);
    let closed = settings_layout(1252.0, 920.0, false);
    assert_eq!(closed.proxy_toggle, open.proxy_toggle, "collapsing does not resize or move the switch");

    let render = |st: &mut UiState| -> Vec<u32> {
        let mut c = Canvas::new(cw as i32, ch as i32, st.scale);
        st.render_frame(&mut c);
        unsafe { windows_sys::Win32::Graphics::Gdi::GdiFlush(); }
        c.pixels().to_vec()
    };
    let pointer = render(&mut st);
    let t = closed.proxy_toggle;
    // Keyboard traversal brings focus-visible back to the very same switch.
    assert!(st.handle_pre_key(VK_TAB, false));
    assert!(st.settings_focus_visible);
    assert_eq!(st.settings_focus, SETTINGS_FOCUS_UPDATE);
    assert!(st.handle_pre_key(VK_TAB, true));
    assert!(st.settings_focus_visible);
    assert_eq!(st.settings_focus, SETTINGS_FOCUS_PROXY_ENABLE);
    let keyboard_vm = st.make_settings_vm();
    assert!(keyboard_vm.focus_visible);
    let keyboard = render(&mut st);

    let (mut count, mut outside_track, mut min_x, mut max_x, mut min_y, mut max_y) = (0usize, 0usize, cw, 0usize, ch, 0usize);
    for y in 0..ch {
        for x in 0..cw {
            let i = y * cw + x;
            if pointer[i] != keyboard[i] {
                count += 1;
                min_x = min_x.min(x); max_x = max_x.max(x);
                min_y = min_y.min(y); max_y = max_y.max(y);
                if (x as f32) < t.x.floor() || (x as f32) >= t.right().ceil() || (y as f32) < t.y.floor() || (y as f32) >= t.bottom().ceil() {
                    outside_track += 1;
                }
                // The ring may only paint immediately around the pill, never elsewhere in the dialog.
                assert!(x as f32 >= t.x - 3.0 && x as f32 <= t.right() + 3.0 && y as f32 >= t.y - 3.0 && y as f32 <= t.bottom() + 3.0, "unexpected ring pixel ({x},{y})");
            }
        }
    }
    assert!(count > 0, "keyboard focus must still draw a visible ring");
    assert!(outside_track > 0, "the keyboard ring extends outside the 40x22 track");
    assert!(min_x < t.x as usize && max_x >= t.right().ceil() as usize - 1, "ring spans both sides");
    assert!(min_y < t.y as usize && max_y >= t.bottom().ceil() as usize - 1, "ring spans top and bottom");
    // Deep inside the off-state track the pixels are identical: only the outer ring differs.
    let inside = (t.cy() as usize) * cw + (t.right() - 8.0) as usize;
    assert_eq!(pointer[inside], keyboard[inside], "pointer focus does not change the track fill or knob");
    // Returning to pointer modality removes the ring again, reproducing the exact first frame.
    st.settings_focus_visible = false;
    let pointer_again = render(&mut st);
    assert_eq!(pointer, pointer_again, "pointer-focused toggle frame carries no ring pixels");
    // Pressing Space is keyboard use: the ring returns and the switch can be re-enabled.
    assert!(st.handle_pre_key(VK_SPACE, false));
    assert!(st.proxy.enabled && st.settings_focus_visible);
    let after_space = st.make_settings_vm();
    assert_eq!(after_space.focus, Some(SETTINGS_FOCUS_PROXY_ENABLE));
    assert!(after_space.focus_visible);
    drop(st);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Collapsing the proxy card changes the dialog geometry, but the switch knob still travels
/// in its own small rectangle: the first frame rebuilds at collapsed height, each tick only
/// re-composites the pill, and the final frame equals the settled collapsed rendering.
    #[test]
    fn collapsed_proxy_toggle_animates_locally_and_matches_settled_frame() {
        let (mut st, dir) = settings_test_state(1.0);
        let (cw, ch) = (1252, 920);
        st.focus = Some(Focus::Settings);
        st.motion.reduced = false;
        st.proxy.enabled = false;
        st.invalidate();
        let t0 = Instant::now();
        // The persisted target is already OFF; the animation starts from the old ON knob position.
        st.motion.retarget_toggle(ToggleKind::Proxy, 1.0, 0.0, t0);
        st.paint_settings_retained_at(null_mut(), cw, ch, t0);
        assert!(!st.repaint_full && st.settings_retained && st.pending_damage.is_empty());
        let g = settings_layout(1252.0, 920.0, false);
        assert!(!g.proxy_expanded && g.panel.h == SETTINGS_H_COLLAPSED);
        assert_eq!(g.proxy_toggle.inset(-4.0, -4.0), st.toggle_damage_rect(ToggleKind::Proxy));
        let start = st.frame_surface.as_ref().unwrap().pixels().to_vec();
        let backdrop = st.settings_backdrop.as_ref().unwrap().pixels().as_ptr() as usize;

        let mid = t0 + motion::ms(60.0);
        assert!(st.motion.service_tweens(mid));
        let before = st.frame_surface.as_ref().unwrap().pixels().to_vec();
        st.invalidate_toggle_local(&ToggleKind::ALL);
        assert!(!st.repaint_full && !st.page_backdrop_dirty);
        assert_eq!(st.pending_damage.len(), ToggleKind::ALL.len());
        st.paint_settings_retained_at(null_mut(), cw, ch, mid);
        assert_eq!(st.settings_backdrop.as_ref().unwrap().pixels().as_ptr() as usize, backdrop, "collapsed dialog keeps the dimmed page cache");
        let during = st.frame_surface.as_ref().unwrap().pixels();
        let area = st.toggle_damage_rect(ToggleKind::Proxy);
        let (x0, y0) = ((area.x.floor().max(0.0)) as usize, (area.y.floor().max(0.0)) as usize);
        let (x1, y1) = (area.right().ceil().min(cw as f32) as usize, area.bottom().ceil().min(ch as f32) as usize);
        let mut inside = 0usize;
        let mut outside = 0usize;
        for y in 0..ch as usize {
            for x in 0..cw as usize {
                let i = y * cw as usize + x;
                if before[i] != during[i] {
                    if x >= x0 && x < x1 && y >= y0 && y < y1 { inside += 1; } else { outside += 1; }
                }
            }
        }
        assert!(inside > 0, "knob moves between frames inside the collapsed card");
        assert_eq!(outside, 0, "no pixel outside the proxy pill changes during travel");

        let end = t0 + motion::ms(motion::TOGGLE_MS + 1.0);
        assert!(st.motion.service_tweens(end));
        assert!(!st.motion.has_stored_tween());
        st.invalidate_toggle_local(&ToggleKind::ALL);
        st.paint_settings_retained_at(null_mut(), cw, ch, end);
        let finished = st.frame_surface.as_ref().unwrap().pixels().to_vec();
        let mut reference = Canvas::new(cw, ch, st.scale);
        st.render_frame(&mut reference);
        unsafe { windows_sys::Win32::Graphics::Gdi::GdiFlush(); }
        assert!(finished == reference.pixels(), "final collapsed frame equals a normal settled repaint");
        let mut first_change_to_settled = None;
        for y in 0..ch as usize {
            for x in 0..cw as usize {
                let i = y * cw as usize + x;
                if start[i] != finished[i] {
                    first_change_to_settled = Some((x, y));
                    break;
                }
            }
            if first_change_to_settled.is_some() { break; }
        }
        let (dx, dy) = first_change_to_settled.expect("starting ON pixels differ from settled OFF");
        assert!(dx >= x0 && dx < x1 && dy >= y0 && dy < y1, "only the pill differs; first change at ({dx},{dy}) vs {area:?}");
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The retained Settings compositor must be pixel-identical to a normal full repaint:
    /// neutral open, every hover target, every language-list row, pressed row, closing, and
    /// an overlay-only animation rebuild. It also proves hover moves never trigger a full paint.
    #[test]
    fn retained_settings_compositing_matches_full_repaint_for_hover_press_and_menu() {
        let (mut st, dir) = settings_test_state(1.25);
        let (cw, ch) = (1565, 1150);
        st.mask_keys = false;
        st.focus = Some(Focus::Settings);
        st.proxy.enabled = true; // fresh state is disabled; this test also covers the expanded proxy card
        let check = |st: &mut UiState, label: &str| {
            let mut reference = Canvas::new(cw, ch, st.scale);
            st.render_frame(&mut reference);
            unsafe { windows_sys::Win32::Graphics::Gdi::GdiFlush(); }
            let actual = st.frame_surface.as_ref().expect("retained frame").pixels();
            let expected = reference.pixels();
            let first = actual.iter().zip(expected).enumerate().find(|(_,(a,b))| a != b).map(|(i, (a, b))| (i % cw as usize, i / cw as usize, *a, *b));
            assert!(first.is_none(), "{label}: retained pixels differ from full repaint, first device pixel {first:?}");
        };
        st.paint_settings_retained(null_mut(), cw, ch);
        assert!(!st.repaint_full && st.settings_retained && !st.page_backdrop_dirty);
        check(&mut st, "initial neutral");
        let g = settings_layout(1252.0, 920.0, true);
        for (name, r) in [("language", g.language_select), ("autostart", g.autostart_toggle), ("tray", g.tray_toggle), ("mask", g.mask_toggle), ("update", g.update_btn), ("done", g.done_btn), ("close", g.close_btn)] {
            st.on_mouse_move(r.cx(), r.cy());
            assert!(!st.repaint_full, "{name}: hover must not request a full-page rebuild");
            assert!(!st.pending_damage.is_empty(), "{name}: hover must damage its own region");
            assert!(st.pending_damage.iter().all(|d| d.w < 240.0 && d.h < 130.0), "{name}: damage must stay local");
            st.paint_settings_retained(null_mut(), cw, ch);
            check(&mut st, name);
        }
        // Proxy card: toggle, both scheme segments (the wide full-rect hover is still only
        // local to the card), and Test. Fields are native EDIT children, not hover targets.
        for (name, r) in [
            ("proxy toggle", g.proxy_toggle),
            ("proxy socks5", g.proxy_socks5_btn),
            ("proxy http", g.proxy_http_btn),
            ("proxy test", g.proxy_test_btn),
        ] {
            st.on_mouse_move(r.cx(), r.cy());
            assert!(!st.repaint_full, "{name}: hover must not request a full-page rebuild");
            assert!(!st.pending_damage.is_empty(), "{name}: hover must damage its own region");
            // Moving between controls damages both the old and new regions; the widest proxy
            // target is one half of the segmented scheme control.
            assert!(st.pending_damage.iter().all(|d| d.w <= 260.0 && d.h < 130.0), "{name}: damage must stay local: {:?}", st.pending_damage);
            st.paint_settings_retained(null_mut(), cw, ch);
            check(&mut st, name);
        }
        // Pressed scheme segment and a proxy test result also compose identically in retained mode.
        st.on_lbutton_down(g.proxy_socks5_btn.cx(), g.proxy_socks5_btn.cy());
        st.paint_settings_retained(null_mut(), cw, ch);
        check(&mut st, "proxy socks5 pressed");
        st.pressed = None;
        st.proxy_test_text = tf("settings.proxy.reachable", &[("status", "200"), ("ms", "528")]);
        st.proxy_test_tone = Tone::Success;
        st.invalidate_overlay_only();
        st.paint_settings_retained(null_mut(), cw, ch);
        check(&mut st, "proxy test result");
        st.proxy_test_text.clear();
        st.proxy_test_tone = Tone::Neutral;
        st.invalidate();
        st.paint_settings_retained(null_mut(), cw, ch);
        check(&mut st, "proxy result cleared");
        st.on_mouse_move(g.language_select.cx(), g.language_select.cy());
        st.open_lang_menu();
        assert!(st.repaint_full && !st.page_backdrop_dirty, "opening the menu may only rebuild the overlay baseline");
        st.paint_settings_retained(null_mut(), cw, ch);
        check(&mut st, "menu open");
        let menu = st.lang_menu_layout().unwrap();
        for i in (0..menu.items.len()).rev() {
            let r = menu.items[i];
            st.on_mouse_move(r.x + r.w / 2.0, r.y + r.h / 2.0);
            assert!(!st.repaint_full && !st.pending_damage.is_empty(), "menu item {i}: highlight must be a local delta");
            st.paint_settings_retained(null_mut(), cw, ch);
            check(&mut st, &format!("menu item {i}"));
        }
        st.on_mouse_move(2.0, 2.0);
        assert!(!st.repaint_full && !st.pending_damage.is_empty());
        st.paint_settings_retained(null_mut(), cw, ch);
        check(&mut st, "outside menu");
        // Pressed state and timer-driven full overlay rebuild must agree with a normal paint too.
        st.on_lbutton_down(2.0, 2.0);
        st.paint_settings_retained(null_mut(), cw, ch);
        check(&mut st, "menu closed");
        st.open_lang_menu();
        st.on_lbutton_down(menu.items[2].x + menu.items[2].w / 2.0, menu.items[2].y + menu.items[2].h / 2.0);
        st.paint_settings_retained(null_mut(), cw, ch);
        check(&mut st, "menu item pressed");
        st.update_in_flight = None;
        st.invalidate_overlay_only();
        st.spin_angle = 63.0;
        st.paint_settings_retained(null_mut(), cw, ch);
        check(&mut st, "overlay-only rebuild");
        assert!(!st.page_backdrop_dirty);

        // Turning the proxy off is a structural change: the dialog, card, update row and footer
        // rebuild at their collapsed geometry, then compose exactly like a full repaint.
        st.proxy_test_text.clear();
        st.proxy_test_tone = Tone::Neutral;
        st.lang_menu_open = false;
        st.pressed = None;
        st.hover = None;
        st.invalidate_overlay_only();
        st.paint_settings_retained(null_mut(), cw, ch);
        check(&mut st, "clean dialog before collapse");
        st.on_proxy_enable_clicked();
        assert!(!st.proxy.enabled && st.repaint_full);
        st.paint_settings_retained(null_mut(), cw, ch);
        assert!(!st.repaint_full && st.settings_retained && !st.page_backdrop_dirty);
        check(&mut st, "proxy collapsed");
        let closed = settings_layout(1252.0, 920.0, false);
        assert!(closed.panel.h < g.panel.h && closed.proxy_host == Rect::default());
        // Start from no hovered control so each relocated target is a real highlight change.
        st.on_mouse_move(closed.panel.x - 12.0, closed.panel.y - 12.0);
        st.paint_settings_retained(null_mut(), cw, ch);
        check(&mut st, "pointer outside collapsed dialog");
        // Pointer-local highlights on the relocated controls still match a complete redraw.
        for (name, r) in [("collapsed update", closed.update_btn), ("collapsed done", closed.done_btn), ("collapsed toggle", closed.proxy_toggle)] {
            st.on_mouse_move(r.cx(), r.cy());
            assert!(!st.repaint_full, "{name}: hover after collapse must remain local");
            assert!(!st.pending_damage.is_empty(), "{name}: expected local damage for new hover {:?}", st.hover);
            st.paint_settings_retained(null_mut(), cw, ch);
            check(&mut st, name);
        }
        // Moving where an expanded-only control used to be never restores a hidden highlight.
        st.on_mouse_move(g.proxy_host.cx(), g.proxy_host.cy());
        st.paint_settings_retained(null_mut(), cw, ch);
        check(&mut st, "hover old field location while collapsed");
        // Re-enabling reopens the details and pushes the footer back down, again pixel-exact.
        st.on_mouse_move(closed.proxy_toggle.cx(), closed.proxy_toggle.cy());
        st.on_proxy_enable_clicked();
        assert!(st.proxy.enabled && st.repaint_full);
        st.paint_settings_retained(null_mut(), cw, ch);
        check(&mut st, "proxy expanded again");
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Toggle travel is drawn straight into the Canvas: the neutral Settings baseline stays
    /// cached, only the knob's damaged rectangles are re-composited per tick, no full rebuild
    /// flag is raised, and progress 0/mid/1 show on, intermediate, and off pixels respectively.
    #[test]
    fn settings_toggle_tick_repaints_only_local_damage_and_interpolates_in_canvas() {
        let (mut st, dir) = settings_test_state(2.0);
        let (cw, ch) = (2504, 1840);
        st.focus = Some(Focus::Settings);
        st.mask_keys = false;
        st.settings_retained = false;
        // Deterministic animation-enabled fixture, independent of the host Windows setting
        // (the toast composition test below already uses the same convention).
        // Wall-clock travel is asserted explicitly here; do not depend on the host's animation preference.
        st.motion.reduced = false;
        let t0 = Instant::now();
        // Start on the "on" pixel position even though the real target value is already off:
        // this is exactly the hand-off after flipping the persisted boolean.
        st.motion.retarget_toggle(ToggleKind::Mask, 1.0, 0.0, t0);
        st.invalidate();
        st.paint_settings_retained_at(null_mut(), cw, ch, t0);
        assert!(!st.repaint_full && st.settings_retained && !st.page_backdrop_dirty);
        assert!(st.pending_damage.is_empty(), "damage consumed by the local pass");
        let g = settings_layout(1252.0, 920.0, true);
        let toggle = g.mask_toggle;
        assert_eq!((toggle.w, toggle.h), (SETTINGS_TOGGLE_W, SETTINGS_TOGGLE_H));
        let start_pixels = st.frame_surface.as_ref().unwrap().pixels().to_vec();
        let pixels_of = |frame: &mut UiState| -> Vec<u32> {
            let mut reference = Canvas::new(cw, ch, frame.scale);
            frame.render_frame(&mut reference);
            unsafe { windows_sys::Win32::Graphics::Gdi::GdiFlush(); }
            reference.pixels().to_vec()
        };
        // A full render with the semantic value ON is the pixel reference for travel 1.0.
        // The persisted value stays OFF; only the in-flight visual value is ON at t0.
        st.mask_keys = true;
        let on_reference = pixels_of(&mut st);
        st.mask_keys = false;
        assert!(!st.mask_keys);
        let off_reference = pixels_of(&mut st);
        let first_diff = |a: &[u32], b: &[u32]| a.iter().zip(b).enumerate().find(|(_, (x, y))| x != y).map(|(i, _)| (i % cw as usize, i / cw as usize));
        if let Some((dx, dy)) = first_diff(&start_pixels, &on_reference) {
            let idx = dy * cw as usize + dx;
            panic!("at t0 live fx must draw the old ON pixels over the settled baseline: diff at ({dx},{dy}) start={:08X} on={:08X} off={:08X}", start_pixels[idx], on_reference[idx], off_reference[idx]);
        }
        assert_ne!(first_diff(&start_pixels, &off_reference), None);

        // A timer tick mid-flight queues only local rectangles and never asks for a rebuild.
        let before_pixels = st.frame_surface.as_ref().unwrap().pixels().to_vec();
        let mid = t0 + motion::ms(60.0);
        assert!(st.motion.service_tweens(mid));
        let stamp = st.settings_backdrop.as_ref().unwrap().pixels().as_ptr() as usize;
        st.invalidate_toggle_local(&ToggleKind::ALL);
        assert!(!st.repaint_full, "a tween tick must never request a full-window rebuild");
        assert!(!st.page_backdrop_dirty);
        assert_eq!(st.pending_damage.len(), ToggleKind::ALL.len(), "only the tiny toggle pills are damaged; idle proxy toggle is harmlessly included");
        for r in &st.pending_damage {
            assert!(r.w <= 52.0 && r.h <= 34.0, "toggle damage must stay local: {r:?}");
        }
        st.paint_settings_retained_at(null_mut(), cw, ch, mid);
        assert!(!st.repaint_full && st.pending_damage.is_empty());
        assert_eq!(st.settings_backdrop.as_ref().unwrap().pixels().as_ptr() as usize, stamp, "dimmed page cache is reused, never re-rendered");
        let mid_pixels = st.frame_surface.as_ref().unwrap().pixels();
        assert_ne!(first_diff(mid_pixels, &before_pixels), None, "mid-flight pixels move");
        assert_ne!(first_diff(mid_pixels, &on_reference), None, "mid-flight is not settled ON");
        assert_ne!(first_diff(mid_pixels, &off_reference), None, "mid-flight is not settled OFF");
        // Only the padded mask pill may differ from the previous presented frame; every other
        // pixel of the 2504x1840 surface is untouched by this tick.
        let area = st.toggle_damage_rect(ToggleKind::Mask);
        let ax0 = (area.x * 2.0).floor().max(0.0) as usize;
        let ay0 = (area.y * 2.0).floor().max(0.0) as usize;
        let ax1 = ((area.right() * 2.0).ceil() as usize).min(cw as usize);
        let ay1 = ((area.bottom() * 2.0).ceil() as usize).min(ch as usize);
        let mut changed_inside = 0;
        let mut changed_outside = 0;
        for y in 0..ch as usize {
            let row = &before_pixels[y * cw as usize..][..cw as usize];
            let now_row = &mid_pixels[y * cw as usize..][..cw as usize];
            for x in 0..cw as usize {
                if row[x] != now_row[x] {
                    if x >= ax0 && x < ax1 && y >= ay0 && y < ay1 {
                        changed_inside += 1;
                    } else {
                        changed_outside += 1;
                    }
                }
            }
        }
        assert!(changed_inside > 0, "knob/track pixels must actually travel inside the pill");
        assert_eq!(changed_outside, 0, "knob tick must not touch any pixel outside its local rectangle");

        // At the end the tween is dropped on the service tick, the prior tick still paints the
        // exact settled OFF pixels locally, and the clock can stop.
        let end = t0 + motion::ms(motion::TOGGLE_MS + 1.0);
        assert!(st.motion.service_tweens(end));
        assert!(!st.motion.has_stored_tween());
        assert!(!st.motion.has_active_tween(end));
        st.invalidate_toggle_local(&ToggleKind::ALL);
        st.paint_settings_retained_at(null_mut(), cw, ch, end);
        let final_pixels = st.frame_surface.as_ref().unwrap().pixels();
        assert_eq!(first_diff(final_pixels, &off_reference), None, "final local frame equals settled OFF rendering");
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Toast entrance at 200%: only the toast's padded pill rectangle is blended on each
    /// tick, everything outside it remains byte-identical to the cached underlay, the
    /// scratch layers are allocated once and reused, and the final local frame is
    /// pixel-identical to an ordinary settled render. No whole-window alpha blend exists.
    #[test]
    fn toast_entrance_blends_only_its_own_rectangle_and_settles_to_full_paint_pixels() {
        let (mut st, dir) = settings_test_state(2.0);
        st.settings_open = false;
        // Deterministic animation-enabled clock fixture; no Win32 call is made with this
        // non-null sentinel in the headless composition path (only KillTimer on cleanup).
        st.hwnd = 1usize as HWND;
        st.motion.reduced = false;
        let t0 = Instant::now();
        st.toast = Some(Toast {
            vm: ToastVm { tone: Tone::Info, text: "Local toast preview".into() },
            until: t0 + Duration::from_millis(TOAST_MS),
            entrance: Some(t0),
            arm_clock_on_first_paint: false,
        });
        st.invalidate();
        let (cw, ch) = (2504, 1840);
        let (tr, _) = st.toast_rects_for(&st.toast.as_ref().unwrap().vm);
        let area = UiState::toast_entrance_area(tr);
        let (x0, y0) = ((area.x * 2.0).floor() as usize, (area.y * 2.0).floor() as usize);
        let (x1, y1) = (((area.right() * 2.0).ceil() as usize).min(cw as usize), ((area.bottom() * 2.0).ceil() as usize).min(ch as usize));
        let inside = |x: usize, y: usize| x >= x0 && x < x1 && y >= y0 && y < y1;
        let area_pixels = (x1 - x0) * (y1 - y0);
        assert!(area_pixels * 10 < (cw as usize) * (ch as usize), "toast damage must be a small fraction of the frame: {area_pixels} px");
        let mut frame = Canvas::new(cw, ch, 2.0);

        // First presented frame after toast_now: full underlay once + local blend at t=60ms.
        let first_at = t0 + motion::ms(60.0);
        assert!(motion::progress(t0, motion::TOAST_IN_MS, first_at) > 0.0 && motion::progress(t0, motion::TOAST_IN_MS, first_at) < 1.0);
        st.paint_page_frame(&mut frame, cw, ch, first_at);
        st.repaint_full = false; // what paint() records after presenting
        assert!(st.toast_entrance_stored() && st.toast_buffers_valid(cw, ch));
        let under_ptr = st.toast_underlay.as_ref().unwrap().pixels().as_ptr() as usize;
        let layer_ptr = st.toast_layer.as_ref().unwrap().pixels().as_ptr() as usize;
        let first_pixels = frame.pixels().to_vec();
        let (mut inside_changed, mut outside_changed, mut alpha_changed) = (0usize, 0usize, 0usize);
        {
            let under = st.toast_underlay.as_ref().unwrap().pixels();
            for y in 0..ch as usize {
                let row = &first_pixels[y * cw as usize..][..cw as usize];
                let base = &under[y * cw as usize..][..cw as usize];
                for x in 0..cw as usize {
                    if row[x] != base[x] {
                        if inside(x, y) { inside_changed += 1; } else { outside_changed += 1; }
                    }
                    // GDI does not maintain the alpha byte; the CPU blend owns it and must
                    // leave exactly the destination byte it found on the DIB.
                    if (row[x] >> 24) != (base[x] >> 24) { alpha_changed += 1; }
                }
            }
        }
        assert!(inside_changed > 0, "entrance is visible inside its own rectangle");
        assert_eq!(outside_changed, 0, "pixels outside the toast rectangle equal the toast-less underlay");
        assert_eq!(alpha_changed, 0, "local blend must preserve the backing store's alpha byte");
        assert_eq!(st.settings_backdrop.as_ref().map(|c| c.pixels().as_ptr() as usize), None);

        // Second tick (t=140ms): reuse the same scratch allocations; never re-render the page.
        let second_at = t0 + motion::ms(140.0);
        st.paint_page_frame(&mut frame, cw, ch, second_at);
        assert_eq!(st.toast_underlay.as_ref().unwrap().pixels().as_ptr() as usize, under_ptr, "underlay is reused, not rebuilt");
        assert_eq!(st.toast_layer.as_ref().unwrap().pixels().as_ptr() as usize, layer_ptr, "target scratch is reused");
        assert!(st.toast_entrance_stored());
        let (mut moved_inside, mut moved_outside) = (0usize, 0usize);
        {
            let under = st.toast_underlay.as_ref().unwrap().pixels();
            let mid = frame.pixels();
            for y in 0..ch as usize {
                let now_row = &mid[y * cw as usize..][..cw as usize];
                let prev_row = &first_pixels[y * cw as usize..][..cw as usize];
                let base = &under[y * cw as usize..][..cw as usize];
                for x in 0..cw as usize {
                    if now_row[x] != base[x] && !inside(x, y) { moved_outside += 1; }
                    if now_row[x] != prev_row[x] {
                        if inside(x, y) { moved_inside += 1; } else { moved_outside += 1; }
                    }
                }
            }
        }
        assert!(moved_inside > 0, "toast advance changes its local pixels");
        assert_eq!(moved_outside, 0, "a timer tick must not alter a single pixel outside the toast rectangle");

        // Final tick at t=251ms: exact opaque target, entrance done, scratch released. A
        // subsequent ordinary paint is unnecessary because this frame already equals it.
        st.paint_page_frame(&mut frame, cw, ch, t0 + motion::ms(motion::TOAST_IN_MS + 1.0));
        assert!(!st.toast_entrance_stored(), "entrance finished");
        assert!(st.toast_underlay.is_none() && st.toast_layer.is_none(), "scratch layers released after entrance");
        let mut reference = Canvas::new(cw, ch, st.scale);
        st.render_frame(&mut reference);
        unsafe { windows_sys::Win32::Graphics::Gdi::GdiFlush(); }
        let first = frame.pixels().iter().zip(reference.pixels()).enumerate().find(|(_, (a, b))| a != b).map(|(i, _)| (i % cw as usize, i / cw as usize));
        assert_eq!(first, None, "final local frame must be pixel-identical to a settled full render");
        st.hide_toast();
        assert!(st.toast.is_none());
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn tools_test_installation(source: claude_tools::InstallSource, version: Option<&str>, binary: &str, on_path: bool, issue: Option<claude_tools::ProbeIssue>) -> claude_tools::ClaudeInstallation {
        claude_tools::ClaudeInstallation {
            source,
            version: version.map(str::to_string),
            binary_path: PathBuf::from(binary),
            launcher_path: None,
            on_path,
            issue,
        }
    }

    fn tools_test_status(installations: Vec<claude_tools::ClaudeInstallation>, active: Option<usize>) -> claude_tools::ClaudeStatus {
        claude_tools::ClaudeStatus { supported: true, installations, active }
    }

    #[test]
    fn tools_keyboard_cycles_live_targets_and_done_stays_usable_during_a_recheck() {
        let (mut st, dir) = settings_test_state(1.0);
        st.settings_open = false;
        st.tools_open = true;
        st.tools_status = Some(tools_test_status(vec![tools_test_installation(claude_tools::InstallSource::Native, Some("2.1.353"), r"C:\Users\alice\.local\bin\claude.exe", true, None)], Some(0)));
        st.tools_release_result = Some(claude_tools::ReleaseCheckResult {
            channel: claude_tools::CHANNEL,
            installed_version: "2.1.353".into(),
            latest_version: Some("2.1.353".into()),
            state: claude_tools::ReleaseState::UpToDate,
            http_status: Some(200),
            elapsed_ms: 5,
        });
        assert_eq!(st.make_tools_vm().focus, None, "opening by pointer shows no ring until a key is pressed");
        assert!(st.handle_pre_key(VK_TAB, false));
        assert!(st.tools_focus_visible);
        assert_eq!(st.make_tools_vm().focus, Some(1), "the first keyboard action reveals the ring on the reached target");
        assert_eq!(st.tools_focus, 1, "Tab -> second rail card (injector)");
        assert!(st.handle_pre_key(VK_TAB, true));
        assert_eq!(st.tools_focus, 0, "Shift+Tab reverses to the installer card");
        assert!(st.handle_pre_key(VK_LEFT, false));
        assert_eq!(st.tools_focus, 5, "Left wraps to Done past the three rail cards, Copy path and Recheck");
        assert!(st.handle_pre_key(VK_DOWN, false));
        assert_eq!(st.tools_focus, 0, "Down wraps to the first rail card");
        assert!(st.handle_pre_key(VK_RIGHT, false));
        assert_eq!(st.tools_focus, 1);
        assert!(st.handle_pre_key(VK_UP, false));
        assert_eq!(st.tools_focus, 0);

        // A background recheck removes Recheck from the live targets. With focus on Done, Enter
        // must still close the panel; a blocked key handler used to strand keyboard users here.
        st.tools_release_result = None;
        st.tools_focus = 4;
        st.tools_release = Some(ToolsReleaseJob { cancel: Arc::new(AtomicBool::new(false)), slot: Arc::new(Mutex::new(None)), join: None });
        assert!(st.handle_pre_key(VK_RETURN, false));
        assert!(!st.tools_open, "Done activates during update check");
        assert!(st.tools_release.is_none(), "closing releases the in-flight check job");
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tools_vm_distinguishes_absent_installed_path_repair_broken_and_install_failures() {
        let (mut st, dir) = settings_test_state(1.0);
        st.settings_open = false;
        st.tools_open = true;
        let native_bin = r"C:\Users\alice\.local\bin\claude.exe";
        let good_native = tools_test_installation(claude_tools::InstallSource::Native, Some("2.1.353"), native_bin, true, None);

        st.tools_status = Some(tools_test_status(vec![], None));
        assert!(matches!(st.make_tools_vm().phase, ToolsPhase::NotInstalled));
        let vm = st.make_tools_vm();
        assert_eq!(vm.catalog.len(), 3, "installer, settings injector and model-config export are registered");
        assert_eq!(vm.catalog[1].name, t("tools.inject.name"));
        assert_eq!(vm.catalog[1].summary, t("tools.inject.summary.error"), "missing sandbox settings is reported honestly");
        assert_eq!(vm.catalog[2].name, t("tools.export.name"));
        assert_eq!(vm.catalog[2].tagline, t("tools.export.tagline"));
        let export = vm.export.as_ref().expect("third tool VM");
        assert_eq!(vm.catalog[2].summary, export.summary);
        assert_eq!(vm.catalog[2].tone, export.summary_tone);
        let card = vm.active_tool().expect("the registry exposes the active card");
        assert_eq!(card.name, t("tools.name"));
        assert_eq!(card.tagline, t("tools.tagline"));
        assert_eq!(card.summary, t("tools.status.not_installed"));
        assert_eq!(card.tone, Tone::Neutral);
        assert_eq!(tools_layout(1252.0, 920.0, &vm).rail_items.len(), 3, "three registered tools reveal the rail");
        st.tools_selected = 7;
        assert_eq!(st.make_tools_vm().active_index(), 2, "a stale selection clamps to the last registered tool");
        st.tools_selected = 0;

        st.tools_status = Some(tools_test_status(vec![good_native.clone()], Some(0)));
        let vm = st.make_tools_vm();
        assert!(matches!(&vm.phase, ToolsPhase::Installed(i) if matches!(i.update, ToolsUpdateVm::Checking) && !i.path_repair), "no update metadata yet means checking, not up to date");
        assert_eq!(vm.active_tool().map(|c| c.summary.as_str()), Some(tf("tools.item.installed", &[("version", "2.1.353")]).as_str()));
        assert_eq!(vm.active_tool().map(|c| c.tone), Some(Tone::Success));
        st.tools_selected = 0;
        let release = |installed: &str, state: claude_tools::ReleaseState, latest: Option<&str>| Some(claude_tools::ReleaseCheckResult {
            channel: claude_tools::CHANNEL,
            installed_version: installed.to_string(),
            latest_version: latest.map(str::to_string),
            state,
            http_status: Some(200),
            elapsed_ms: 12,
        });
        st.tools_release_result = release("2.1.353", claude_tools::ReleaseState::UpToDate, Some("2.1.353"));
        assert!(matches!(&st.make_tools_vm().phase, ToolsPhase::Installed(i) if matches!(&i.update, ToolsUpdateVm::UpToDate { latest } if latest == "2.1.353")));
        st.tools_release_result = release("2.1.353", claude_tools::ReleaseState::UpdateAvailable { latest: "2.2.0".into() }, Some("2.2.0"));
        assert!(matches!(&st.make_tools_vm().phase, ToolsPhase::Installed(i) if matches!(&i.update, ToolsUpdateVm::Available { latest } if latest == "2.2.0")));
        st.tools_release_result = release("2.1.353", claude_tools::ReleaseState::Unknown { reason: claude_tools::ReleaseFailure::Http(503) }, None);
        assert!(matches!(&st.make_tools_vm().phase, ToolsPhase::Installed(i) if matches!(&i.update, ToolsUpdateVm::Unknown { detail } if detail == &tf("tools.update.reason.http", &[("status", "503")]))), "HTTP failures remain explicitly unknown");
        st.tools_release_result = release("2.0.0", claude_tools::ReleaseState::UpdateAvailable { latest: "3.0.0".into() }, Some("3.0.0"));
        assert!(matches!(&st.make_tools_vm().phase, ToolsPhase::Installed(i) if matches!(i.update, ToolsUpdateVm::Checking)), "metadata for a different installed version is never shown");
        st.tools_release_result = None;

        // Newly verified native install without a persistent PATH entry: warning plus explicit repair action.
        let off_path = tools_test_status(vec![tools_test_installation(claude_tools::InstallSource::Native, Some("2.1.353"), native_bin, false, None)], None);
        st.tools_status = Some(off_path);
        assert!(matches!(&st.make_tools_vm().phase, ToolsPhase::Installed(i) if i.path_repair && i.note.as_ref().is_some_and(|(_, tone)| *tone == Tone::Warning)));
        st.tools_just_installed = true;
        st.tools_path_added = true;
        st.tools_status = Some(tools_test_status(vec![good_native.clone()], Some(0)));
        let vm = st.make_tools_vm();
        assert!(matches!(&vm.phase, ToolsPhase::Installed(i) if i.just_installed && !i.path_repair && i.note.as_ref().is_some_and(|(_, tone)| *tone == Tone::Success)), "fresh install shows green success");
        assert!(tools_layout(1252.0, 920.0, &vm).primary_btn.is_none() && tools_layout(1252.0, 920.0, &vm).done_btn.is_some());
        st.tools_just_installed = false;
        st.tools_path_added = false;

        // Broken official native install can be explicitly repaired; npm/other installs are only reported.
        st.tools_status = Some(tools_test_status(vec![tools_test_installation(claude_tools::InstallSource::Native, None, native_bin, true, Some(claude_tools::ProbeIssue::NotFound))], Some(0)));
        let vm = st.make_tools_vm();
        assert!(matches!(&vm.phase, ToolsPhase::Broken(f) if f.retryable && f.message == t("tools.error.broken_native") && f.binary_path.as_deref() == Some(native_bin)));
        let g = tools_layout(1252.0, 920.0, &vm);
        assert!(g.primary_btn.is_some() && g.secondary_btn.is_some() && g.done_btn.is_none());
        st.tools_status = Some(tools_test_status(vec![tools_test_installation(claude_tools::InstallSource::Npm, None, r"C:\Users\alice\AppData\Roaming\npm\claude.cmd", true, Some(claude_tools::ProbeIssue::TimedOut))], Some(0)));
        let vm = st.make_tools_vm();
        assert!(matches!(&vm.phase, ToolsPhase::Broken(f) if !f.retryable && f.message == t("tools.error.broken")));
        let g = tools_layout(1252.0, 920.0, &vm);
        assert!(g.primary_btn.is_none() && g.secondary_btn.is_none() && g.done_btn.is_some());

        // Installer errors stay classified/localized and never leak raw installer output.
        st.tools_status = Some(tools_test_status(vec![], None));
        st.tools_install_error = Some(claude_tools::InstallError { kind: claude_tools::InstallErrorKind::InstallerFailed(Some(23)) });
        let vm = st.make_tools_vm();
        assert!(matches!(&vm.phase, ToolsPhase::InstallFailed(f) if f.retryable && f.binary_path.is_none() && f.message.contains("23")));
        let g = tools_layout(1252.0, 920.0, &vm);
        assert!(g.primary_btn.is_some() && g.secondary_btn.is_some());
        st.tools_install_error = Some(claude_tools::InstallError { kind: claude_tools::InstallErrorKind::ExistingInstallUnusable });
        assert!(matches!(&st.make_tools_vm().phase, ToolsPhase::InstallFailed(f) if !f.retryable && f.binary_path.is_none()));
        st.tools_install_error = None;

        // Committed installation cannot be dismissed while the worker is running.
        st.tools_install = Some(ToolsSlotJob { slot: Arc::new(Mutex::new(None)), join: None });
        assert!(matches!(st.make_tools_vm().phase, ToolsPhase::Installing));
        st.close_tools();
        assert!(st.tools_open, "closing is refused while install is in flight");
        st.tools_install = None;
        st.close_tools();
        assert!(!st.tools_open && st.tools_backdrop.is_none() && st.tools_baseline.is_none());
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn retained_tools_compositing_matches_full_repaint_for_snapshot_and_local_pointer_states() {
        let (mut st, dir) = settings_test_state(1.25);
        let (cw, ch) = (1565, 1150);
        st.settings_open = false;
        st.tools_open = true;
        st.tools_status = Some(tools_test_status(vec![tools_test_installation(claude_tools::InstallSource::Native, Some("2.1.353"), r"C:\Users\alice\.local\bin\claude.exe", true, None)], Some(0)));
        st.tools_release_result = Some(claude_tools::ReleaseCheckResult {
            channel: claude_tools::CHANNEL,
            installed_version: "2.1.353".to_string(),
            latest_version: Some("2.1.353".to_string()),
            state: claude_tools::ReleaseState::UpToDate,
            http_status: Some(200),
            elapsed_ms: 12,
        });
        st.tools_retained = false;
        st.invalidate();
        let check = |st: &mut UiState, label: &str| {
            let mut reference = Canvas::new(cw, ch, st.scale);
            st.render_frame(&mut reference);
            unsafe { windows_sys::Win32::Graphics::Gdi::GdiFlush(); }
            let actual = st.frame_surface.as_ref().expect("retained tools frame").pixels();
            let expected = reference.pixels();
            let first = actual.iter().zip(expected).enumerate().find(|(_, (a, b))| a != b).map(|(i, _)| (i % cw as usize, i / cw as usize));
            assert_eq!(first, None, "{label}: retained Tools pixels differ from full repaint");
        };
        st.paint_tools_retained(null_mut(), cw, ch);
        assert!(st.tools_retained && !st.repaint_full && !st.page_backdrop_dirty);
        check(&mut st, "installed neutral");
        let backdrop_ptr = st.tools_backdrop.as_ref().unwrap().pixels().as_ptr() as usize;
        let vm = st.make_tools_vm();
        let g = tools_layout(1252.0, 920.0, &vm);
        let copy = g.copy_btn.unwrap();
        let refresh = g.refresh_btn.unwrap();
        st.on_mouse_move(copy.cx(), copy.cy());
        assert_eq!(st.hover, Some(Hit::ToolsCopyPath));
        assert!(!st.repaint_full && st.pending_damage.iter().all(|r| r.w < 240.0 && r.h < 80.0));
        st.paint_tools_retained(null_mut(), cw, ch);
        check(&mut st, "copy hover");
        st.on_mouse_move(refresh.cx(), refresh.cy());
        assert_eq!(st.hover, Some(Hit::ToolsRefresh));
        st.paint_tools_retained(null_mut(), cw, ch);
        check(&mut st, "refresh hover");
        st.on_lbutton_down(copy.cx(), copy.cy());
        assert_eq!(st.pressed, Some(Hit::ToolsCopyPath));
        st.paint_tools_retained(null_mut(), cw, ch);
        check(&mut st, "copy pressed");
        st.on_mouse_move(2.0, 2.0);
        st.paint_tools_retained(null_mut(), cw, ch);
        check(&mut st, "outside with pressed cleared or retained");
        assert_eq!(st.tools_backdrop.as_ref().unwrap().pixels().as_ptr() as usize, backdrop_ptr, "local hover/press repaints reuse the dimmed page cache");
        st.on_lbutton_up(2.0, 2.0);
        st.close_tools();
        assert!(st.tools_backdrop.is_none() && st.tools_baseline.is_none() && !st.tools_retained, "closing releases both extra full-frame surfaces");
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn retained_injector_tooltip_matches_full_repaint_and_vanishes_on_leave() {
        use claude_switch::inject::{InjectorField as F, InjectorInspection, InjectorMeta, InjectorValue};
        let (mut st, dir) = settings_test_state(1.25);
        let (cw, ch) = (1565, 1150);
        st.settings_open = false;
        st.tools_open = true;
        st.tools_selected = 1;
        st.tools_status = Some(tools_test_status(vec![], None));
        st.tools_injector = Some(Ok(InjectorInspection {
            values: vec![
                (F::AutoCompactWindow, InjectorValue::Text("400000".into())),
                (F::DisableArtifact, InjectorValue::Text("1".into())),
                (F::DefaultMode, InjectorValue::Text("bypassPermissions".into())),
                (F::DisableNonessentialTraffic, InjectorValue::Absent),
            ],
            meta: InjectorMeta::default(),
        }));
        st.tools_retained = false;
        st.invalidate();
        let check = |st: &mut UiState, label: &str| {
            let mut reference = Canvas::new(cw, ch, st.scale);
            st.render_frame(&mut reference);
            unsafe { windows_sys::Win32::Graphics::Gdi::GdiFlush(); }
            let actual = st.frame_surface.as_ref().expect("retained tools frame").pixels();
            let expected = reference.pixels();
            let first = actual.iter().zip(expected).enumerate().find(|(_, (a, b))| a != b).map(|(i, _)| (i % cw as usize, i / cw as usize));
            assert_eq!(first, None, "{label}: retained pixels differ from full repaint");
        };
        st.paint_tools_retained(null_mut(), cw, ch);
        assert!(st.tools_retained && !st.repaint_full);
        check(&mut st, "injector neutral");
        let neutral = st.frame_surface.as_ref().unwrap().pixels().to_vec();
        let backdrop_ptr = st.tools_backdrop.as_ref().unwrap().pixels().as_ptr() as usize;

        let vm = st.make_tools_vm();
        let g = tools_layout(1252.0, 920.0, &vm);
        let status = g.injector.as_ref().unwrap().rows[2].status;
        st.on_mouse_move(status.cx(), status.cy());
        assert_eq!(st.hover, Some(Hit::ToolsInjectInfo(2)));
        assert!(!st.repaint_full, "showing a status tooltip stays on the local overlay path");
        assert!(!st.pending_damage.is_empty());
        assert_eq!(st.tools_backdrop.as_ref().unwrap().pixels().as_ptr() as usize, backdrop_ptr, "the dimmed page cache is reused");
        st.paint_tools_retained(null_mut(), cw, ch);
        check(&mut st, "injector status tooltip hover");
        let hovered = st.frame_surface.as_ref().unwrap().pixels();
        let changed = hovered.iter().zip(&neutral).filter(|(a, b)| a != b).count();
        assert!(changed > 500, "the full explanation is visibly painted over the neutral baseline");

        // Pressing the informative text is inert; the bubble remains and matches a full paint.
        st.on_lbutton_down(status.cx(), status.cy());
        st.paint_tools_retained(null_mut(), cw, ch);
        check(&mut st, "status pressed without action");
        st.on_lbutton_up(status.cx(), status.cy());
        assert!(st.tools_open && st.tools_reader.is_none() && st.modal.is_none());
        assert_eq!(st.tools_inject_staged, [None, None, None, None, None]);

        // Leaving restores every pixel from the retained neutral baseline (no ghost bubble).
        st.on_mouse_move(2.0, 2.0);
        assert_eq!(st.hover, None);
        assert!(!st.repaint_full);
        st.paint_tools_retained(null_mut(), cw, ch);
        check(&mut st, "injector tooltip dismissed");
        assert_eq!(st.frame_surface.as_ref().unwrap().pixels(), neutral.as_slice());
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tools_pointer_click_clears_keyboard_ring_from_unselected_tool_and_keyboard_restores_it() {
        let (mut st, dir) = settings_test_state(1.0);
        st.settings_open = false;
        st.tools_open = true;
        st.tools_status = Some(tools_test_status(vec![], None));
        st.tools_selected = 0;
        st.tools_focus = 0;
        st.refresh_injector(true);
        // Keyboard modality initially puts the visible focus ring on the selected installer.
        st.tools_focus_visible = true;
        st.invalidate();
        let vm = st.make_tools_vm();
        let g = tools_layout(st.client_w, st.client_h, &vm);
        assert_eq!(vm.active_index(), 0);
        assert_eq!(g.focused_hit(&vm), Some(Hit::ToolsItem(0)));
        assert_eq!(g.rail_items.len(), 3);

        // Pointer click the lower, unselected injector rail card through real mouse events.
        let target = g.rail_items[1];
        st.on_mouse_move(target.cx(), target.cy());
        st.on_lbutton_down(target.cx(), target.cy());
        assert!(!st.tools_focus_visible, "a pointer press switches away from keyboard focus-visible mode");
        st.on_lbutton_up(target.cx(), target.cy());
        assert_eq!(st.tools_selected, 1);
        let vm = st.make_tools_vm();
        let g = tools_layout(st.client_w, st.client_h, &vm);
        assert_eq!(vm.active_index(), 1);
        assert_eq!(vm.focus, None, "no focus ring is projected while using the pointer");
        assert_eq!(g.focused_hit(&vm), None, "the unselected installer cannot retain an outline");
        assert_eq!(st.tools_focus, 1, "logical focus follows the active injector card for later keyboard use");

        // Keyboard activation restores focus-visible on the selected card, not the old installer.
        assert!(st.handle_pre_key(VK_SPACE, false));
        assert!(st.tools_focus_visible);
        let vm = st.make_tools_vm();
        let g = tools_layout(st.client_w, st.client_h, &vm);
        assert_eq!(vm.focus, Some(1));
        assert_eq!(g.focused_hit(&vm), Some(Hit::ToolsItem(1)));
        assert_ne!(g.focused_hit(&vm), Some(Hit::ToolsItem(0)), "ring must never jump back to the unselected tool");
        // Tab walks the rail in order (injector -> export card) before reaching the first
        // injector control; it never jumps back to the unselected installer.
        assert!(st.handle_pre_key(VK_TAB, false));
        let vm = st.make_tools_vm();
        let g = tools_layout(st.client_w, st.client_h, &vm);
        assert_eq!(g.focused_hit(&vm), Some(Hit::ToolsItem(2)));
        assert!(st.handle_pre_key(VK_TAB, false));
        let vm = st.make_tools_vm();
        let g = tools_layout(st.client_w, st.client_h, &vm);
        assert_eq!(g.focused_hit(&vm), Some(Hit::ToolsInjectOpen(0)));
        // A later pointer press hides the keyboard ring again; releasing on blank space is inert.
        st.on_lbutton_down(2.0, 2.0);
        st.on_lbutton_up(2.0, 2.0);
        let vm = st.make_tools_vm();
        assert!(!st.tools_focus_visible && st.make_tools_vm().focus.is_none());
        assert_eq!(tools_layout(st.client_w, st.client_h, &vm).focused_hit(&vm), None);
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn injector_controller_stages_only_closed_presets_and_never_writes_without_confirmation() {
        use claude_switch::inject::InjectorField as F;
        let (mut st, dir) = settings_test_state(1.0);
        st.settings_open = false;
        st.tools_open = true;
        st.tools_status = Some(tools_test_status(vec![], None));
        st.refresh_injector(true);
        let vm = st.make_tools_vm();
        assert_eq!(vm.catalog.len(), 3);
        assert_eq!(vm.catalog[1].name, t("tools.inject.name"));
        assert_eq!(vm.catalog[1].summary, t("tools.inject.summary.idle"));
        assert_eq!(vm.catalog[1].tone, Tone::Neutral);
        assert_eq!(vm.active_index(), 0);
        let g = tools_layout(1252.0, 920.0, &vm);
        assert_eq!(g.rail_items.len(), 3, "additional real tools reveal the rail");

        // Switch to the injector through its rail card. Fresh state is all "do not inject".
        st.perform_click(Hit::ToolsItem(1));
        assert_eq!(st.tools_selected, 1);
        let vm = st.make_tools_vm();
        let inj = vm.injector.as_ref().unwrap();
        assert_eq!(st.tools_inject_staged, [None, None, None, None, None]);
        assert_eq!(inj.rows.len(), 5, "five active presets; the retired AutoCompactWindow key has no row");
        assert!(inj.rows.iter().all(|r| r.staged.is_none() && r.owned.is_none() && r.observed.is_absent()));
        assert!(!inj.dirty && !inj.can_apply && !inj.can_restore_all && inj.summary_tone == Tone::Neutral);
        assert_eq!(inj.message, t("inject.hint.scope"));
        for (i, key) in ["inject.field.artifact", "inject.field.mode", "inject.field.traffic", "inject.field.attribution", "inject.field.autoupdater"].iter().enumerate() {
            assert_eq!(inj.rows[i].title, t(key));
        }
        assert_eq!(inj.rows[0].raw_path, "env.CLAUDE_CODE_DISABLE_ARTIFACT");
        assert_eq!(inj.rows[1].raw_path, "permissions.defaultMode");
        assert_eq!(inj.rows[2].raw_path, "env.CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC");
        assert_eq!(inj.rows[3].raw_path, "attribution");
        assert_eq!(inj.rows[4].raw_path, "env.DISABLE_AUTOUPDATER");

        // Open defaultMode: seven options, focus starts on "do not inject", bypass is opt-in.
        st.perform_click(Hit::ToolsInjectOpen(1));
        assert_eq!(st.tools_inject_open, Some(1));
        assert_eq!(st.tools_focus, 0);
        let vm = st.make_tools_vm();
        let g = tools_layout(1252.0, 920.0, &vm);
        assert_eq!(g.focus_targets(&vm).len(), 7);
        let bypass_option = 1 + F::DefaultMode.allowed().iter().position(|v| *v == "bypassPermissions").unwrap();
        st.perform_click(Hit::ToolsInjectOption(1, bypass_option));
        assert_eq!(st.tools_inject_staged[1].as_deref(), Some("bypassPermissions"));
        assert!(st.tools_inject_open.is_none());
        let vm = st.make_tools_vm();
        let inj = vm.injector.as_ref().unwrap();
        assert!(inj.dirty && inj.can_apply && !inj.can_restore_all);
        assert_eq!(inj.message, t("inject.warn.bypass"));
        assert_eq!(inj.message_tone, Tone::Error);
        // Nothing has touched settings.json yet.
        assert_eq!(std::fs::read_to_string(dir.join("settings.json")).unwrap(), r#"{"env":{}}"#);

        // Apply with bypass staged writes directly like every other preset: no confirmation
        // modal, even though the backend still requires the explicit allow_bypass flag.
        st.perform_click(Hit::ToolsInjectApply);
        assert!(st.modal.is_none(), "bypassPermissions applies without a confirmation modal");
        let bypass_raw = std::fs::read_to_string(dir.join("settings.json")).unwrap();
        let written: serde_json::Value = serde_json::from_str(&bypass_raw).unwrap();
        assert_eq!(written["permissions"]["defaultMode"], "bypassPermissions");
        let vm = st.make_tools_vm();
        let inj = vm.injector.as_ref().unwrap();
        assert!(inj.has_owned && !inj.dirty);
        assert_eq!(inj.rows[1].owned.as_ref().map(|o| o.written.as_str()), Some("bypassPermissions"));
        assert_eq!(st.tools_inject_staged[1].as_deref(), Some("bypassPermissions"));
        assert_eq!(st.tools_inject_notice, Some(tf("inject.notice.applied", &[("count", "1")])));

        // Choosing safe canonical "default" removes the bypass warning; it is still opt-in.
        st.perform_click(Hit::ToolsInjectOpen(1));
        st.perform_click(Hit::ToolsInjectOption(1, 1));
        assert_eq!(st.tools_inject_staged[1].as_deref(), Some("default"));
        let vm = st.make_tools_vm();
        assert_eq!(vm.injector.as_ref().unwrap().message, t("inject.hint.scope"));
        assert!(vm.injector.as_ref().unwrap().can_apply);

        // A stage that would overwrite an existing external value also needs confirmation.
        st.perform_click(Hit::ToolsInjectOpen(2));
        st.perform_click(Hit::ToolsInjectOption(2, 1));
        // Test-only: pretend the live value is external "0" to verify the takeover gate.
        let mut synthetic = st.service.inspect_injector().unwrap();
        for (field, value) in synthetic.values.iter_mut() {
            if *field == F::DisableNonessentialTraffic { *value = InjectorValue::Text("0".into()); }
        }
        st.tools_injector = Some(Ok(synthetic));
        let vm = st.make_tools_vm();
        assert_eq!(vm.injector.as_ref().unwrap().message, t("inject.warn.takeover"));
        st.perform_click(Hit::ToolsInjectApply);
        assert_eq!(st.modal.as_ref().unwrap().action, ModalAction::InjectorConfirm { allow_takeover: true, allow_bypass: false });
        st.activate_modal(0);
        assert_eq!(std::fs::read_to_string(dir.join("settings.json")).unwrap(), bypass_raw, "cancel preserves the previous direct bypass write");

        // Dropdown dismissal/Escape never changes or applies a staged value.
        st.perform_click(Hit::ToolsInjectOpen(0));
        assert!(st.handle_pre_key(VK_ESCAPE, false));
        assert!(st.tools_open && st.tools_inject_open.is_none(), "Esc closes only the selector first");
        assert_eq!(st.tools_inject_staged[0], None);
        // Switching away clears transient selector/error/notice state; inspection stays available for the rail.
        st.perform_click(Hit::ToolsItem(0));
        assert_eq!(st.tools_selected, 0);
        assert!(st.tools_inject_open.is_none() && st.tools_inject_error.is_none() && st.tools_inject_notice.is_none());
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn injector_modal_paints_and_routes_input_above_the_tools_panel() {
        let (mut st, dir) = settings_test_state(1.0);
        st.settings_open = false;
        st.tools_open = true;
        st.tools_status = Some(tools_test_status(vec![], None));
        let vm = ModalVm {
            icon: Icon::Alert,
            danger: true,
            title: t("inject.confirm.title").to_string(),
            message: t("inject.warn.takeover").to_string(),
            buttons: vec![
                ModalButtonVm { label: t("btn.cancel").to_string(), icon: None, style: ButtonStyle::Ghost, focused: true },
                ModalButtonVm { label: t("inject.confirm.button").to_string(), icon: Some(Icon::Check), style: ButtonStyle::Primary, focused: false },
            ],
        };
        let make_modal = || ModalState {
            vm: vm.clone(),
            action: ModalAction::Error,
            focus: 0,
            hover: None,
            pressed: None,
        };
        st.modal = Some(make_modal());
        let (cw, ch) = (1252usize, 920usize);
        let render = |st: &mut UiState| -> Vec<u32> {
            let mut c = Canvas::new(cw as i32, ch as i32, st.scale);
            st.render_frame(&mut c);
            unsafe { windows_sys::Win32::Graphics::Gdi::GdiFlush(); }
            c.pixels().to_vec()
        };
        // Compare the modal panel pixels with the modal painted over the page alone. The panel
        // is opaque, so only paint order can make the Tools panel leak through it.
        let over_tools = render(&mut st);
        st.tools_open = false;
        let modal_only = render(&mut st);
        let g = modal_layout(cw as f32, ch as f32, &vm);
        let p = g.panel;
        let mut diff = None;
        // Inset past the 24 px rounded corners and 1 px border so only opaque modal pixels
        // inside the panel are compared; the area outside the panel intentionally differs.
        for y in (p.y.ceil() as usize + 26)..(p.bottom().floor() as usize - 26) {
            for x in (p.x.ceil() as usize + 26)..(p.right().floor() as usize - 26) {
                let i = y * cw + x;
                if over_tools[i] != modal_only[i] {
                    diff = Some((x, y, over_tools[i], modal_only[i]));
                    break;
                }
            }
            if diff.is_some() { break; }
        }
        assert_eq!(diff, None, "the modal panel must paint above the Tools panel");

        // Pointer and keyboard routing still belong to the modal while Tools stays open.
        st.tools_open = true;
        let b = g.button_rects[1];
        st.on_mouse_move(b.cx(), b.cy());
        assert_eq!(st.modal.as_ref().unwrap().hover, Some(1));
        st.on_lbutton_down(b.cx(), b.cy());
        assert_eq!(st.modal.as_ref().unwrap().pressed, Some(1));
        st.on_lbutton_up(b.cx(), b.cy());
        assert!(st.modal.is_none(), "modal button clicks win over the Tools panel");
        assert!(st.tools_open);
        st.modal = Some(make_modal());
        assert!(st.handle_pre_key(VK_ESCAPE, false));
        assert!(st.modal.is_none() && st.tools_open, "Esc dismisses the modal before closing Tools");
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn injector_errors_pass_through_verbatim_and_pending_keeps_its_localized_warning() {
        let pending_raw = "存在未完成的切换记录，请先检查 Claude 配置";
        let other = "保存注入记录失败：磁盘已满";
        i18n::with_lang(Lang::En, || {
            assert_eq!(injector_error_text(pending_raw), t("inject.warn.pending"));
            assert_eq!(injector_error_text(other), other, "unknown diagnostics are not rewritten or mislabelled");
        });
        i18n::with_lang(Lang::ZhCn, || {
            assert_eq!(injector_error_text(pending_raw), t("inject.warn.pending"));
            assert_eq!(injector_error_text(other), other);
        });
    }

    #[test]
    fn injector_success_notices_distinguish_file_edits_from_ownership_only_changes() {
        i18n::with_lang(Lang::ZhCn, || {
            // Explicit same-value adoption: managed, but no file byte changed.
            assert_eq!(injector_success_notice(0, false, false, true), t("inject.notice.adopted"));
            // Restoring only adopted/equal records releases ownership; do not claim a restore write.
            assert_eq!(injector_success_notice(0, true, true, false), t("inject.notice.released"));
            // A real restore still uses the restored wording and new-session hint.
            assert_eq!(injector_success_notice(1, true, true, false), t("inject.notice.restored"));
            // One modified field plus one adopted equal field reports exactly the one real edit.
            assert_eq!(injector_success_notice(1, false, false, true), tf("inject.notice.applied", &[("count", "1")]));
            // Defensive metadata-only fallback for non-adoption record changes.
            assert_eq!(injector_success_notice(0, false, false, false), t("inject.notice.recorded"));
            assert!(t("inject.notice.released").contains("无需改写"));
        });
    }

    #[test]
    fn injector_controller_enables_apply_for_one_existing_value_and_applies_bypass_directly() {
        use claude_switch::inject::InjectorField as F;
        let (mut st, dir) = settings_test_state(1.0);
        st.settings_open = false;
        st.tools_open = true;
        st.tools_status = Some(tools_test_status(vec![], None));
        // The real-world shape from the feedback: several fields already exist on disk, but
        // none belongs to the injector yet. The retired compact-window key is still present
        // in the file and must neither appear nor block adoption of the other fields.
        let original = "{\n  \"env\": {\n    \"CLAUDE_CODE_AUTO_COMPACT_WINDOW\": \"400000\",\n    \"CLAUDE_CODE_DISABLE_ARTIFACT\": \"1\"\n  },\n  \"permissions\": {\"defaultMode\": \"bypassPermissions\"}\n}\n";
        std::fs::write(dir.join("settings.json"), original).unwrap();
        st.refresh_injector(true);
        st.perform_click(Hit::ToolsItem(1));
        assert_eq!(st.tools_selected, 1);
        let vm = st.make_tools_vm();
        let inj = vm.injector.as_ref().unwrap();
        assert_eq!(inj.rows.len(), 5);
        assert!(inj.rows.iter().all(|r| r.field != F::AutoCompactWindow));
        assert_eq!(inj.rows[0].observed, InjectorValue::Text("1".into()));
        assert_eq!(inj.rows[1].observed, InjectorValue::Text("bypassPermissions".into()));
        assert_eq!(inj.rows[2].observed, InjectorValue::Absent);
        assert!(inj.rows.iter().all(|r| r.owned.is_none() && r.staged.is_none()));
        assert!(!inj.dirty && !inj.can_apply && !inj.has_owned && !inj.can_restore_all);
        // The raw value still appears, now next to its plain-language risk label.
        assert!(inj.rows[1].status.contains("\"bypassPermissions\""));
        assert!(inj.rows[1].status.contains(&injector_value_label(F::DefaultMode, "bypassPermissions")));

        // Select ONLY Disable Artifacts, whose existing value is already "1". This is an
        // explicit adoption: Apply lights up although no file byte will need to change.
        let artifact = 1 + F::DisableArtifact.allowed().iter().position(|v| *v == "1").unwrap();
        st.perform_click(Hit::ToolsInjectOpen(0));
        st.perform_click(Hit::ToolsInjectOption(0, artifact));
        assert_eq!(st.tools_inject_staged, [Some("1".into()), None, None, None, None]);
        let vm = st.make_tools_vm();
        let inj = vm.injector.as_ref().unwrap();
        assert!(inj.dirty && inj.can_apply && !inj.has_owned && !inj.can_restore_all);
        assert_eq!(inj.message, t("inject.hint.scope"), "adopting an equal value is not a destructive takeover warning");
        assert_eq!(inj.message_tone, Tone::Neutral);
        let g = tools_layout(1252.0, 920.0, &vm);
        let ig = g.injector.as_ref().unwrap();
        let apply = ig.apply_btn.unwrap();
        assert!(apply.y > ig.hint.unwrap().bottom() && apply.bottom() <= g.card.bottom(), "the enabled Apply is clearly inside the injector card");
        assert_eq!(g.hit(apply.cx(), apply.cy(), &vm), Some(Hit::ToolsInjectApply));
        assert_eq!(g.hit(ig.rows[1].status.cx(), ig.rows[1].status.cy(), &vm), Some(Hit::ToolsInjectInfo(1)));
        assert!(ig.restore_btn.is_none(), "nothing is managed yet, so no restore action is offered");
        // No application happened merely by staging or through the controller test.
        assert_eq!(std::fs::read_to_string(dir.join("settings.json")).unwrap(), original);
        assert!(st.service.inspect_injector().unwrap().meta.entries.is_empty());

        // Explicitly choosing the already-present bypassPermissions is also valid and is
        // adopted directly without a confirmation modal; the live file bytes stay untouched.
        let bypass = 1 + F::DefaultMode.allowed().iter().position(|v| *v == "bypassPermissions").unwrap();
        st.perform_click(Hit::ToolsInjectOpen(1));
        st.perform_click(Hit::ToolsInjectOption(1, bypass));
        let vm = st.make_tools_vm();
        let inj = vm.injector.as_ref().unwrap();
        assert!(inj.dirty && inj.can_apply);
        assert_eq!(inj.message, t("inject.warn.bypass"));
        assert_eq!(inj.message_tone, Tone::Error);
        st.perform_click(Hit::ToolsInjectApply);
        assert!(st.modal.is_none(), "existing bypassPermissions adopts without a confirmation modal");
        assert_eq!(std::fs::read_to_string(dir.join("settings.json")).unwrap(), original);
        let inspection = st.service.inspect_injector().unwrap();
        let bypass_owned = inspection.meta.owned(F::DefaultMode).expect("bypass adoption records ownership");
        assert_eq!(bypass_owned.written, "bypassPermissions");
        assert_eq!(bypass_owned.original.as_deref(), Some("bypassPermissions"));
        assert_eq!(st.tools_inject_notice, Some(t("inject.notice.adopted").to_string()));

        // Removing bypass from the staged set leaves only the one safe adoption staged; its
        // Apply stays enabled and requires no confirmation modal.
        st.perform_click(Hit::ToolsInjectOpen(1));
        st.perform_click(Hit::ToolsInjectOption(1, 0));
        assert_eq!(st.tools_inject_staged, [Some("1".into()), None, None, None, None]);
        let vm = st.make_tools_vm();
        let inj = vm.injector.as_ref().unwrap();
        assert!(inj.dirty && inj.can_apply && inj.message_tone == Tone::Neutral);
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn injector_controller_applies_and_restores_attribution_and_auto_updater_presets() {
        use claude_switch::inject::{InjectorField as F, InjectorValue, HIDDEN_ATTRIBUTION_JSON};
        let (mut st, dir) = settings_test_state(1.0);
        st.settings_open = false;
        st.tools_open = true;
        st.tools_status = Some(tools_test_status(vec![], None));
        let original = "{\n  \"env\": {\n    \"KEEP\": \"exact\"\n  }\n}\n";
        std::fs::write(dir.join("settings.json"), original).unwrap();
        st.refresh_injector(true);
        st.perform_click(Hit::ToolsItem(1));
        let vm = st.make_tools_vm();
        let inj = vm.injector.as_ref().unwrap();
        assert_eq!(inj.rows.len(), 5);
        assert_eq!(inj.rows[3].field, F::HideAttribution);
        assert_eq!(inj.rows[4].field, F::DisableAutoUpdater);
        assert_eq!(inj.rows[3].observed, InjectorValue::Absent);
        assert_eq!(inj.rows[4].observed, InjectorValue::Absent);
        assert_eq!(inj.rows[3].status, t("inject.status.absent.attribution"));
        assert_eq!(inj.rows[4].status, t("inject.status.absent.autoupdater"));

        // Row 3: the single object preset. Row 4: the single "1" auto-updater preset.
        assert_eq!(F::HideAttribution.allowed(), &[HIDDEN_ATTRIBUTION_JSON]);
        assert_eq!(F::DisableAutoUpdater.allowed(), &["1"]);
        st.perform_click(Hit::ToolsInjectOpen(3));
        assert_eq!(st.tools_inject_open, Some(3));
        let vm = st.make_tools_vm();
        let g = tools_layout(1252.0, 920.0, &vm);
        assert_eq!(g.focus_targets(&vm).len(), 2, "do not inject + hide attribution");
        st.perform_click(Hit::ToolsInjectOption(3, 1));
        assert_eq!(st.tools_inject_staged[3].as_deref(), Some(HIDDEN_ATTRIBUTION_JSON));
        st.perform_click(Hit::ToolsInjectOpen(4));
        st.perform_click(Hit::ToolsInjectOption(4, 1));
        assert_eq!(st.tools_inject_staged[4].as_deref(), Some("1"));
        let vm = st.make_tools_vm();
        let inj = vm.injector.as_ref().unwrap();
        assert!(inj.dirty && inj.can_apply);
        assert_eq!(inj.message, t("inject.hint.scope"), "absent fields are ordinary opt-in presets, not takeovers");
        assert_eq!(std::fs::read_to_string(dir.join("settings.json")).unwrap(), original);

        // Both absent: Apply writes immediately without a risk modal.
        st.perform_click(Hit::ToolsInjectApply);
        assert!(st.modal.is_none());
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("settings.json")).unwrap()).unwrap();
        assert_eq!(v["attribution"], serde_json::json!({"commit": "", "pr": "", "sessionUrl": false}));
        assert_eq!(v["env"]["DISABLE_AUTOUPDATER"], "1");
        assert_eq!(v["env"]["KEEP"], "exact");
        let vm = st.make_tools_vm();
        let inj = vm.injector.as_ref().unwrap();
        assert!(inj.has_owned && !inj.dirty);
        assert_eq!(inj.rows[3].observed, InjectorValue::Object(HIDDEN_ATTRIBUTION_JSON.into()));
        assert!(inj.rows[3].owned.as_ref().is_some_and(|o| o.written == HIDDEN_ATTRIBUTION_JSON));
        assert_eq!(inj.rows[4].observed, InjectorValue::Text("1".into()));
        assert_eq!(st.tools_inject_notice, Some(tf("inject.notice.applied", &[("count", "2")])));

        // Restore all returns the exact original bytes and live statuses.
        st.perform_click(Hit::ToolsInjectRestoreAll);
        assert_eq!(std::fs::read_to_string(dir.join("settings.json")).unwrap(), original);
        let vm = st.make_tools_vm();
        let inj = vm.injector.as_ref().unwrap();
        assert!(!inj.has_owned);
        assert_eq!(inj.rows[3].observed, InjectorValue::Absent);
        assert_eq!(inj.rows[4].observed, InjectorValue::Absent);
        assert_eq!(st.tools_inject_notice, Some(t("inject.notice.restored").to_string()));

        // A different existing attribution object is a takeover: warning first, explicit
        // confirmation required, and cancelling leaves the file untouched.
        let taken = "{\"attribution\":{\"commit\":\"keep me\"},\"env\":{}}";
        std::fs::write(dir.join("settings.json"), taken).unwrap();
        st.refresh_injector(true);
        st.perform_click(Hit::ToolsInjectOpen(3));
        let vm = st.make_tools_vm();
        let inj = vm.injector.as_ref().unwrap();
        assert_eq!(inj.rows[3].observed, InjectorValue::Object("{\"commit\":\"keep me\"}".into()));
        assert!(inj.rows[3].status.contains("{\"commit\":\"keep me\"}"), "canonical object shown unquoted: {}", inj.rows[3].status);
        st.perform_click(Hit::ToolsInjectOption(3, 1));
        let vm = st.make_tools_vm();
        assert_eq!(vm.injector.as_ref().unwrap().message, t("inject.warn.takeover"));
        st.perform_click(Hit::ToolsInjectApply);
        assert_eq!(st.modal.as_ref().unwrap().action, ModalAction::InjectorConfirm { allow_takeover: true, allow_bypass: false });
        st.activate_modal(0);
        assert!(st.modal.is_none());
        assert_eq!(std::fs::read_to_string(dir.join("settings.json")).unwrap(), taken);
        assert!(st.service.inspect_injector().unwrap().meta.entries.is_empty());
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn native_reader_encoding_geometry_and_native_fast_path_are_bounded() {
        // Windows EDIT expects CRLF; lone CR/LF are normalised only for display, and a NUL
        // cannot terminate the native string early. Raw Arc text remains byte-exact.
        let encoded = reader_display_utf16("A\n中\r\n😀\r\0Z");
        assert_eq!(String::from_utf16(&encoded).unwrap(), "A\r\n中\r\n😀\r\n␀Z");

        // Native layout must be O(1): no Canvas wrapping/line count over a large raw body.
        let huge = "{\"x\":\"".to_string() + &"abcdefghij".repeat(500_000) + "\"}";
        assert!(huge.len() > 5_000_000);
        let native_vm = SettingsReaderVm {
            path: r"C:\sandbox\settings.json".into(),
            text: Arc::new(huge),
            line_count: 1,
            native_text: true,
            ..Default::default()
        };
        for (w, h, scale) in [(1000.0f32, 720.0f32, 1.0f32), (1252.0, 920.0, 1.25), (1600.0, 1000.0, 2.0)] {
            let rg = settings_reader_layout(w, h, &native_vm);
            assert_eq!((rg.content_h, rg.max_scroll), (0.0, 0.0), "native EDIT owns layout; parent never wraps {w}x{h}");
            let (x, y, cw, ch) = reader_child_device_rect(&rg, scale);
            let left = rg.view.x * scale;
            let top = rg.view.y * scale;
            let right = rg.view.right() * scale;
            let bottom = rg.view.bottom() * scale;
            assert!(x as f32 > left && y as f32 > top && (x + cw) as f32 <= right && (y + ch) as f32 <= bottom, "child stays inside rounded painted viewport at {scale}x");
            assert!(cw >= 400 && ch >= 200);
            assert!(rg.close_btn.contains(rg.close_btn.cx(), rg.close_btn.cy()));
            assert!(rg.copy_btn.bottom() > rg.view.bottom(), "Copy all stays on the parent, outside native text hit area");
        }
        // Fallback still computes scrollable Canvas geometry when no native child exists.
        let fallback = SettingsReaderVm {
            text: Arc::new("line\n".repeat(200)),
            native_text: false,
            ..Default::default()
        };
        let fg = settings_reader_layout(1252.0, 920.0, &fallback);
        assert!(fg.max_scroll > 0.0 && fg.content_h > fg.view.h);
    }

    #[test]
    fn reader_controller_opens_exact_raw_text_read_only_and_releases_it_on_close() {
        let (mut st, dir) = settings_test_state(1.0);
        st.settings_open = false;
        st.tools_open = true;
        st.tools_status = Some(tools_test_status(vec![], None));
        st.tools_selected = 1;
        st.refresh_injector(true);
        let raw = format!("{{\r\n  \"env\": {{ \"ANTHROPIC_AUTH_TOKEN\": \"test-not-real-0123456789\" }},\r\n  \"padding\": \"{}\"\r\n}}\r\n", "x".repeat(9000));
        std::fs::write(dir.join("settings.json"), &raw).unwrap();
        st.perform_click(Hit::ToolsInjectViewer);
        let vm = st.make_tools_vm();
        let reader = vm.reader.as_ref().expect("reader open above tools");
        assert_eq!(reader.text.as_str(), raw.as_str(), "exact raw text, no masking or reserialisation");
        assert!(reader.load_error.is_none() && !reader.copied);
        let rg = settings_reader_layout(st.client_w, st.client_h, reader);
        assert!(rg.max_scroll > 0.0);
        assert_eq!(rg.focus_targets(reader), vec![Hit::ReaderCopyAll, Hit::ReaderClose]);
        assert_eq!(st.hit_at(rg.copy_btn.cx(), rg.copy_btn.cy()), Some(Hit::ReaderCopyAll));
        assert_eq!(st.hit_at(rg.close_btn.cx(), rg.close_btn.cy()), Some(Hit::ReaderClose));
        assert_eq!(st.hit_at(rg.view.cx(), rg.view.cy()), None, "text cannot be edited/activated");
        // Underlying Tools controls are unreachable while the reader is topmost.
        let tg = tools_layout(st.client_w, st.client_h, &vm);
        assert_eq!(st.hit_at(tg.close_btn.cx(), tg.close_btn.cy()), None);

        // Wheel and keyboard scroll only; no file mutation.
        let before = std::fs::read(dir.join("settings.json")).unwrap();
        st.on_wheel(rg.view.cx(), rg.view.cy(), -120);
        let after_wheel = st.tools_reader.as_ref().unwrap().scroll;
        assert!(after_wheel > 0.0);
        assert!(st.handle_pre_key(VK_HOME, false));
        assert_eq!(st.tools_reader.as_ref().unwrap().scroll, 0.0);
        assert!(st.handle_pre_key(VK_NEXT, false));
        assert!(st.tools_reader.as_ref().unwrap().scroll > 0.0);
        assert_eq!(std::fs::read(dir.join("settings.json")).unwrap(), before);

        // Real parent pointer events must address the topmost reader, not the Tools geometry
        // underneath. Hover/press Copy all without releasing outside; nothing is written yet.
        st.on_mouse_move(rg.copy_btn.cx(), rg.copy_btn.cy());
        assert_eq!(st.hover, Some(Hit::ReaderCopyAll));
        st.on_lbutton_down(rg.copy_btn.cx(), rg.copy_btn.cy());
        assert_eq!(st.pressed, Some(Hit::ReaderCopyAll));
        st.on_lbutton_up(2.0, 2.0);
        assert!(st.tools_reader.is_some() && st.hover.is_none(), "releasing outside cancels a button without closing or copying");
        assert!(!st.tools_reader.as_ref().unwrap().copied);
        // X receives hover and pressed states and closes on release; this is the exact path
        // that previously queried tools_layout and therefore never saw ReaderClose.
        st.on_mouse_move(rg.close_btn.cx(), rg.close_btn.cy());
        assert_eq!(st.hover, Some(Hit::ReaderClose));
        st.on_lbutton_down(rg.close_btn.cx(), rg.close_btn.cy());
        assert_eq!(st.pressed, Some(Hit::ReaderClose));
        st.on_lbutton_up(rg.close_btn.cx(), rg.close_btn.cy());
        assert!(st.tools_reader.is_none() && st.tools_open && st.tools_selected == 1);
        assert!(st.make_tools_vm().reader.is_none());
        // Missing file still opens a factual reader error state; Copy is disabled and closed via Esc.
        std::fs::remove_file(dir.join("settings.json")).unwrap();
        st.perform_click(Hit::ToolsInjectViewer);
        let vm = st.make_tools_vm();
        let reader = vm.reader.as_ref().unwrap();
        assert!(reader.text.is_empty() && reader.load_error.as_deref().is_some_and(|e| e.contains("未找到 Claude 配置文件")));
        let rg = settings_reader_layout(st.client_w, st.client_h, reader);
        assert!(!rg.copy_enabled && rg.focus_targets(reader) == vec![Hit::ReaderClose]);
        assert!(st.handle_pre_key(VK_ESCAPE, false));
        assert!(st.tools_reader.is_none() && st.tools_open, "Esc closes reader, not Tools");
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn export_test_add_provider(st: &mut UiState, name: &str, key: &str) -> u64 {
        st.service
            .save_provider(
                None,
                ProviderDraft {
                    name: name.into(),
                    base_url: "https://api.example.test".into(),
                    models_url: String::new(),
                    auth: AuthMode::Bearer,
                    api_key: key.into(),
                    models: vec![format!("{name}-model")],
                },
            )
            .unwrap()
    }

    fn export_test_wait(st: &mut UiState) {
        for _ in 0..2000 {
            if st.tools_export_job.is_none() && st.tools_import_job.is_none() {
                return;
            }
            st.poll_tools();
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("transfer worker did not finish");
    }

    #[test]
    fn export_controller_is_empty_inert_without_providers_and_reports_invalid_drafts() {
        let (mut st, dir) = settings_test_state(1.0);
        st.settings_open = false;
        st.tools_open = true;
        st.tools_status = Some(tools_test_status(vec![], None));
        st.perform_click(Hit::ToolsItem(2));
        assert_eq!(st.tools_selected, 2);
        let default_path = std::path::Path::new(&st.tools_export_path);
        let default_name = default_path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        assert!(claude_export::is_default_archive_file_name(default_name), "default is a local second-precision timestamped name under Documents: {}", st.tools_export_path);
        assert_eq!(default_path.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str()), Some("Documents"));
        assert_eq!(st.tools_export_auto_path.as_deref(), Some(st.tools_export_path.as_str()), "an untouched suggestion may rotate after a real export");
        assert!(st.tools_export_password.is_empty());

        // No visible providers: honest empty state, disabled primary, no file or worker.
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert_eq!((exp.provider_count, exp.password_set, exp.busy, exp.can_export), (0, false, false, false));
        assert_eq!(exp.summary, t("export.summary.empty"));
        assert_eq!(exp.summary_tone, Tone::Neutral);
        assert_eq!(exp.message, t("export.notice.no_providers"));
        assert_eq!(exp.message_tone, Tone::Warning);
        assert_eq!(vm.catalog.len(), 3);
        assert_eq!(vm.catalog[2].summary, exp.summary);
        assert_eq!(vm.catalog[2].tone, exp.summary_tone);
        let g = tools_layout(st.client_w, st.client_h, &vm);
        let submit = g.export.as_ref().unwrap().submit_btn.unwrap();
        assert_eq!(g.hit(submit.cx(), submit.cy(), &vm), None, "empty export button is inert");
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_export_job.is_none());
        assert_eq!(st.make_tools_vm().export.unwrap().summary, t("export.summary.empty"));

        // With a provider the idle VM warns about plaintext until a password is present.
        let fake_key = "sk-ant-test-not-real-export-ui-0123456789";
        let _id = export_test_add_provider(&mut st, "Work", fake_key);
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert_eq!((exp.provider_count, exp.password_set, exp.can_export), (1, false, true));
        assert_eq!(exp.summary, tf("export.summary.providers", &[("count", "1")]));
        assert_eq!(exp.summary_tone, Tone::Neutral);
        assert_eq!(exp.message, t("export.notice.unencrypted"));
        assert_eq!(exp.message_tone, Tone::Warning);

        // Whitespace path is rejected before any worker starts.
        st.tools_export_path = "   ".into();
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_export_job.is_none());
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert_eq!(exp.summary, t("export.summary.failed"));
        assert_eq!(exp.summary_tone, Tone::Error);
        assert_eq!(exp.message, t("export.error.empty_path"));
        assert_eq!(exp.message_tone, Tone::Error);
        assert_eq!(exp.summary, vm.catalog[2].summary);
        assert_eq!(exp.summary_tone, vm.catalog[2].tone);
        let written: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert!(!written.iter().any(|n| n.ends_with(".zip") || n.ends_with(".tmp")), "invalid drafts write nothing: {written:?}");

        // Typing in either field clears the stale failure and returns to the live security hint.
        st.tools_export_path = dir.join("ok.zip").to_string_lossy().into_owned();
        st.export_draft_changed();
        assert!(st.tools_export_notice.is_none());
        st.tools_export_password = "fake-pass-for-hint".into();
        st.export_draft_changed();
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert!(exp.password_set);
        assert_eq!(exp.summary_tone, Tone::Neutral);
        assert_eq!(exp.message, t("export.notice.encrypted"));
        assert_eq!(exp.message_tone, Tone::Success);
        assert!(!vm.export.as_ref().unwrap().busy);

        // Leaving the export workspace wipes the password and both drafts.
        st.tools_export_armed = Some(dir.join("ok.zip"));
        st.tools_export_notice = Some(("stale".into(), Tone::Error));
        st.perform_click(Hit::ToolsItem(1));
        assert_eq!(st.tools_selected, 1);
        assert!(st.tools_export_path.is_empty());
        assert!(st.tools_export_password.is_empty(), "password is zeroized and dropped on leave");
        assert!(st.tools_export_armed.is_none() && st.tools_export_notice.is_none());
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_controller_keyboard_walks_rail_fields_and_submit_and_blocks_closing_while_busy() {
        let (mut st, dir) = settings_test_state(1.0);
        st.settings_open = false;
        st.tools_open = true;
        st.tools_status = Some(tools_test_status(vec![], None));
        export_test_add_provider(&mut st, "Work", "sk-ant-test-not-real-export-ui-keyboard");
        st.perform_click(Hit::ToolsItem(2));
        st.tools_export_path = dir.join("keyboard.zip").to_string_lossy().into_owned();
        st.tools_focus = 2;
        st.tools_focus_visible = false;
        assert!(st.handle_pre_key(VK_TAB, false));
        assert!(st.tools_focus_visible);
        // After the rail cards come the two header mode segments, then the form.
        assert_eq!(tools_layout(st.client_w, st.client_h, &st.make_tools_vm()).focused_hit(&st.make_tools_vm()), Some(Hit::ToolsExportModeExport));
        for expected in [Hit::ToolsExportModeImport, Hit::ToolsExportPath, Hit::ToolsExportBrowse, Hit::ToolsExportPassword, Hit::ToolsExportSubmit] {
            assert!(st.handle_pre_key(VK_TAB, false));
            let vm = st.make_tools_vm();
            assert_eq!(tools_layout(st.client_w, st.client_h, &vm).focused_hit(&vm), Some(expected));
        }
        // Shift+Tab walks back through password and Browse without starting anything.
        assert!(st.handle_pre_key(VK_TAB, true));
        let vm = st.make_tools_vm();
        assert_eq!(tools_layout(st.client_w, st.client_h, &vm).focused_hit(&vm), Some(Hit::ToolsExportPassword));
        assert!(st.handle_pre_key(VK_TAB, false));
        // Enter on the focused primary action starts the real export.
        assert!(st.handle_pre_key(VK_RETURN, false));
        assert!(st.tools_export_job.is_some());
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert!(exp.busy && !exp.can_export);
        assert_eq!(exp.summary, t("export.summary.busy"));
        assert_eq!(exp.message, t("export.notice.busy"));
        let g = tools_layout(st.client_w, st.client_h, &vm);
        assert!(!g.close_enabled);
        assert!(g.focus_targets(&vm).is_empty(), "no control is focusable while export is in flight");
        assert_eq!(g.hit(g.close_btn.cx(), g.close_btn.cy(), &vm), None);
        st.perform_click(Hit::ToolsClose);
        st.perform_click(Hit::ToolsItem(0));
        assert!(st.tools_open && st.tools_selected == 2, "closing and switching are refused until the worker finishes");
        assert!(st.handle_pre_key(VK_ESCAPE, false));
        assert!(st.tools_open);
        export_test_wait(&mut st);
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert!(!exp.busy && exp.summary_tone == Tone::Success);
        assert!(dir.join("keyboard.zip").is_file());
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_controller_confirms_overwrite_and_writes_plain_and_aes_archives_end_to_end() {
        let (mut st, dir) = settings_test_state(1.0);
        st.settings_open = false;
        st.tools_open = true;
        st.tools_status = Some(tools_test_status(vec![], None));
        let fake_key = "sk-ant-test-not-real-export-ui-000";
        let fake_key_2 = "sk-ant-test-not-real-export-ui-111";
        export_test_add_provider(&mut st, "Work", fake_key);
        export_test_add_provider(&mut st, "Lab", fake_key_2);
        st.perform_click(Hit::ToolsItem(2));
        let target = dir.join("nested").join("models.zip");
        st.tools_export_path = target.to_string_lossy().into_owned();
        st.tools_export_password.clear();
        st.export_draft_changed();

        // 1) Nothing exists yet: one explicit click exports an unencrypted archive.
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_export_job.is_some());
        assert!(!target.exists() || st.tools_export_job.is_some());
        export_test_wait(&mut st);
        assert!(st.tools_export_job.is_none());
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert_eq!(vm.catalog[2].summary, t("export.summary.success"));
        assert_eq!(vm.catalog[2].tone, Tone::Success);
        let expected = tf("export.success.plain", &[("count", "2"), ("name", "models.zip")]);
        assert_eq!(exp.message, expected);
        assert_eq!(exp.message_tone, Tone::Warning, "a plaintext archive is done but stays visibly cautionary");
        assert!(st.tools_export_armed.is_none());
        let first_bytes = std::fs::read(&target).unwrap();
        {
            use std::io::Read as _;
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&first_bytes)).unwrap();
            let mut entry = zip.by_name("providers.json").unwrap();
            assert!(!entry.encrypted(), "blank password leaves the ZIP unencrypted");
            let mut json = String::new();
            entry.read_to_string(&mut json).unwrap();
            assert!(json.contains("Work") && json.contains("Lab"));
            assert!(json.contains(fake_key) && json.contains(fake_key_2));
            assert!(!json.contains("\"id\""), "internal provider ids never leave the vault");
        }

        // 2) Existing target: first click only arms confirmation and leaves the file untouched.
        st.tools_export_password = "fake-zip-password-123-中文".into();
        st.export_draft_changed();
        assert_eq!(make_tone(&st), (t("export.notice.encrypted").to_string(), Tone::Success));
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_export_job.is_none());
        assert_eq!(st.tools_export_armed.as_deref(), Some(target.as_path()));
        assert_eq!(std::fs::read(&target).unwrap(), first_bytes, "confirmation click never overwrites");
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert!(exp.overwrite_armed && exp.can_export);
        assert_eq!(exp.summary, t("export.summary.confirm"));
        assert_eq!(exp.summary_tone, Tone::Warning);
        assert_eq!(exp.message, tf("export.confirm.overwrite", &[("name", "models.zip")]));
        assert_eq!(exp.message_tone, Tone::Warning);
        assert_eq!(vm.catalog[2].summary, exp.summary);
        let g = tools_layout(st.client_w, st.client_h, &vm);
        let submit = g.export.as_ref().unwrap().submit_btn.unwrap();
        assert_eq!(g.hit(submit.cx(), submit.cy(), &vm), Some(Hit::ToolsExportSubmit));

        // Editing after arming lowers the confirmation; the next click asks once more.
        st.tools_export_password.push('x');
        st.export_draft_changed();
        assert!(st.tools_export_armed.is_none() && st.tools_export_notice.is_none());
        let vm = st.make_tools_vm();
        assert_eq!(vm.export.as_ref().unwrap().message, t("export.notice.encrypted"));
        assert_eq!(vm.export.as_ref().unwrap().summary_tone, Tone::Neutral);
        st.tools_export_password = "fake-zip-password-123-中文".into();
        st.export_draft_changed();
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_export_job.is_none(), "re-armed only, still not overwritten");
        assert_eq!(std::fs::read(&target).unwrap(), first_bytes);

        // 3) Explicit second click overwrites with AES-256. Close stays blocked until it ends.
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_export_job.is_some());
        st.perform_click(Hit::ToolsClose);
        assert!(st.tools_open);
        export_test_wait(&mut st);
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert_eq!(exp.message_tone, Tone::Success);
        assert!(exp.message.contains("AES-256"));
        assert_eq!(exp.message, tf("export.success.encrypted", &[("count", "2"), ("name", "models.zip")]));
        assert!(exp.password_set, "masked password stays available for an intentional repeat export until leave");
        let second_bytes = std::fs::read(&target).unwrap();
        assert_ne!(second_bytes, first_bytes);
        {
            use std::io::Read as _;
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&second_bytes)).unwrap();
            assert_eq!(zip.len(), 1);
            assert_eq!(zip.by_index_raw(0).unwrap().name(), "providers.json");
            assert!(zip.by_index_raw(0).unwrap().encrypted());
            assert!(zip.by_index(0).is_err(), "no unencrypted read of the protected entry");
            assert!(zip.by_index_decrypt(0, b"wrong-password").is_err());
            let mut entry = zip.by_index_decrypt(0, st.tools_export_password.as_bytes()).unwrap();
            assert!(entry.encrypted());
            let mut json = String::new();
            entry.read_to_string(&mut json).unwrap();
            assert!(json.contains("Work") && json.contains("Lab") && json.contains(fake_key_2));
        }
        let leftovers: Vec<_> = std::fs::read_dir(target.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(leftovers.len(), 1, "atomic export leaves no temporary sibling: {leftovers:?}");

        // Closing wipes the in-memory password and drafts; the exported archive stays on disk.
        st.perform_click(Hit::ToolsClose);
        assert!(!st.tools_open);
        assert!(st.tools_export_password.is_empty());
        assert!(st.tools_export_path.is_empty());
        assert!(st.tools_export_armed.is_none() && st.tools_export_notice.is_none());
        assert!(target.is_file());
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// CJK folders, file names and passphrases survive the controller's UTF-8 strings, the
    /// worker's PathBuf/std::fs path handling and the AES-256 password byte slice unchanged.
    #[test]
    fn export_controller_handles_chinese_folders_names_and_passwords() {
        let (mut st, dir) = settings_test_state(1.0);
        st.settings_open = false;
        st.tools_open = true;
        st.tools_status = Some(tools_test_status(vec![], None));
        let fake_key = "sk-ant-test-not-real-export-ui-cjk-000";
        export_test_add_provider(&mut st, "中文供应商", fake_key);
        st.perform_click(Hit::ToolsItem(2));
        // No extension typed: the controller resolves the same Chinese name with .zip.
        let names = ["导出备份", "季度配置", "供应商配置 导出.zip"];
        let target = dir.join(names[0]).join(names[1]).join(names[2]);
        st.tools_export_path = dir.join(names[0]).join(names[1]).join("供应商配置 导出").to_string_lossy().into_owned();
        st.tools_export_password.clear();
        st.export_draft_changed();
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_export_job.is_some(), "Chinese directory path is accepted and dispatched");
        export_test_wait(&mut st);
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert_eq!(vm.catalog[2].summary, t("export.summary.success"));
        assert_eq!(exp.message, tf("export.success.plain", &[("count", "1"), ("name", names[2])]));
        assert_eq!(exp.message_tone, Tone::Warning);
        let plain = std::fs::read(&target).unwrap_or_else(|e| panic!("Chinese archive missing at {}: {e}", target.display()));
        {
            use std::io::Read as _;
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&plain)).unwrap();
            let mut entry = zip.by_name("providers.json").unwrap();
            assert!(!entry.encrypted());
            let mut json = String::new();
            entry.read_to_string(&mut json).unwrap();
            let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed["providers"][0]["name"], "中文供应商");
            assert_eq!(parsed["providers"][0]["api_key"], fake_key);
        }
        // A Chinese passphrase encrypts the same-named archive after explicit overwrite.
        let passphrase = "假密码-咖啡工坊-AES256-勿用";
        st.tools_export_password = passphrase.to_string();
        st.export_draft_changed();
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_export_job.is_none(), "existing archive must be confirmed first");
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_export_job.is_some());
        export_test_wait(&mut st);
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert_eq!(exp.message, tf("export.success.encrypted", &[("count", "1"), ("name", names[2])]));
        assert_eq!(exp.message_tone, Tone::Success);
        let encrypted = std::fs::read(&target).unwrap();
        assert_ne!(encrypted, plain);
        {
            use std::io::Read as _;
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&encrypted)).unwrap();
            assert_eq!(zip.len(), 1);
            assert_eq!(zip.by_index_raw(0).unwrap().name(), "providers.json");
            assert!(zip.by_index(0).is_err());
            assert!(zip.by_index_decrypt(0, b"wrong-passphrase").is_err());
            let mut entry = zip.by_index_decrypt(0, passphrase.as_bytes()).unwrap();
            assert!(entry.encrypted());
            let mut json = String::new();
            entry.read_to_string(&mut json).unwrap();
            let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed["providers"][0]["name"], "中文供应商");
            assert_eq!(parsed["providers"][0]["api_key"], fake_key);
        }
        let siblings: Vec<_> = std::fs::read_dir(target.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(siblings.len(), 1, "no temporary files next to the Chinese archive: {siblings:?}");
        // The resolved Chinese path is what the success view received, not a lossy placeholder.
        assert!(target.file_name().unwrap().to_str().unwrap().ends_with("供应商配置 导出.zip"));
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Import lives in the same Tools card as export. This drives the controller through an
    /// encrypted Chinese-named archive it exported itself: password errors write nothing, the
    /// right passphrase restores the provider into the encrypted vault, and the busy worker
    /// locks the whole workspace. Claude's settings and switch history are never touched.
    #[test]
    fn import_controller_decrypts_own_export_with_chinese_paths_and_locks_workspace_while_busy() {
        let (mut st, dir) = settings_test_state(1.0);
        st.settings_open = false;
        st.tools_open = true;
        st.tools_status = Some(tools_test_status(vec![], None));
        let original_key = "sk-ant-test-not-real-import-ui-roundtrip-000";
        let id = export_test_add_provider(&mut st, "Work", original_key);
        let settings_before = std::fs::read(dir.join("settings.json")).unwrap();
        st.perform_click(Hit::ToolsItem(2));
        let folder = dir.join("中文目录").join("备份 归档");
        let target = folder.join("模型配置.zip");
        let passphrase = "假密码-导入导出-中文-AES256";
        st.tools_export_path = target.to_string_lossy().into_owned();
        st.tools_export_password = passphrase.into();
        st.export_draft_changed();
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_export_job.is_some());
        export_test_wait(&mut st);
        assert!(target.is_file(), "the controller produced a real encrypted archive at {}", target.display());
        assert_eq!(st.make_tools_vm().export.as_ref().unwrap().message_tone, Tone::Success);
        st.service.delete_provider(id).unwrap();
        assert!(st.service.providers().is_empty());
        let vault_before = std::fs::read(dir.join("state.dat")).unwrap();

        // Same card, other direction: neutral empty import state, independent drafts.
        st.perform_click(Hit::ToolsExportModeImport);
        assert_eq!(st.tools_export_mode, TransferMode::Import);
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert_eq!(exp.mode, TransferMode::Import);
        assert_eq!((exp.provider_count, exp.password_set, exp.busy, exp.can_export), (0, false, false, false));
        assert_eq!((exp.summary.as_str(), exp.summary_tone), (t("import.summary.ready"), Tone::Neutral));
        assert_eq!((exp.message.as_str(), exp.message_tone), (t("import.notice.pick"), Tone::Neutral));
        assert_eq!(vm.catalog.len(), 3, "import is a mode of the third tool, not a fourth card");
        assert_eq!((vm.catalog[2].summary.as_str(), vm.catalog[2].tone), (exp.summary.as_str(), Tone::Neutral));
        assert_eq!(st.tools_export_path, target.to_string_lossy());
        assert_eq!(st.tools_export_password, passphrase, "switching direction keeps the export draft");
        assert!(st.tools_import_path.is_empty() && st.tools_import_password.is_empty());

        // Submitting without a file is rejected before any worker starts.
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_import_job.is_none());
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert_eq!((exp.summary.as_str(), exp.summary_tone), (t("import.summary.failed"), Tone::Error));
        assert_eq!((exp.message.as_str(), exp.message_tone), (t("import.error.empty_path"), Tone::Error));
        assert!(st.service.providers().is_empty());

        // Typing the archive path clears the stale error and warns what the import will do.
        st.tools_import_path = target.to_string_lossy().into_owned();
        st.import_draft_changed();
        assert!(st.tools_import_notice.is_none());
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert!(exp.can_export && !exp.password_set && !exp.busy);
        assert_eq!((exp.summary.as_str(), exp.summary_tone), (t("import.summary.ready"), Tone::Neutral));
        assert_eq!((exp.message.as_str(), exp.message_tone), (t("import.notice.ready"), Tone::Info));

        // Encrypted archive with a blank password: busy lock first, then an editable failure.
        st.tools_import_password.clear();
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_import_job.is_some());
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert!(exp.busy && !exp.can_export && !exp.password_set);
        assert_eq!((exp.summary.as_str(), exp.summary_tone), (t("import.summary.busy"), Tone::Info));
        assert_eq!((exp.message.as_str(), exp.message_tone), (t("import.notice.busy"), Tone::Info));
        let g = tools_layout(st.client_w, st.client_h, &vm);
        assert!(!g.close_enabled);
        assert!(g.focus_targets(&vm).is_empty(), "no control is focusable while import is in flight");
        assert_eq!(g.hit(g.close_btn.cx(), g.close_btn.cy(), &vm), None);
        st.perform_click(Hit::ToolsClose);
        st.perform_click(Hit::ToolsItem(0));
        st.perform_click(Hit::ToolsExportModeExport);
        assert!(st.tools_open && st.tools_selected == 2 && st.tools_export_mode == TransferMode::Import, "closing, switching cards and changing mode are refused until the worker finishes");
        assert!(st.handle_pre_key(VK_ESCAPE, false));
        assert!(st.tools_open && st.tools_selected == 2);
        export_test_wait(&mut st);
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert!(!exp.busy && exp.can_export, "after a failure the controls unlock and the chosen file can be retried after entering a password");
        assert_eq!((exp.summary.as_str(), exp.summary_tone), (t("import.summary.failed"), Tone::Error));
        assert_eq!((exp.message.as_str(), exp.message_tone), (t("import.error.password_required"), Tone::Error));
        assert!(st.service.providers().is_empty());
        assert_eq!(std::fs::read(dir.join("state.dat")).unwrap(), vault_before, "a missing password writes nothing");

        // The two directions keep separate drafts, results and passwords.
        st.perform_click(Hit::ToolsExportModeExport);
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert_eq!(exp.mode, TransferMode::Export);
        assert!(exp.password_set, "the export direction still owns its own passphrase");
        assert_eq!(st.tools_export_password, passphrase);
        st.perform_click(Hit::ToolsExportModeImport);
        let exp_vm = st.make_tools_vm();
        let exp = exp_vm.export.as_ref().unwrap();
        assert_eq!(exp.mode, TransferMode::Import);
        assert_eq!(exp.message, t("import.error.password_required"), "the import failure stayed with the import draft");

        // Wrong password: localized, secret-free, and nothing is written.
        let wrong = "错误密码-假-不应出现";
        st.tools_import_password = wrong.into();
        st.import_draft_changed();
        let exp = st.make_tools_vm().export.unwrap();
        assert!(exp.password_set && exp.can_export && exp.summary_tone == Tone::Neutral, "typing clears the failure");
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_import_job.is_some());
        export_test_wait(&mut st);
        let exp = st.make_tools_vm().export.unwrap();
        assert_eq!((exp.summary.as_str(), exp.summary_tone), (t("import.summary.failed"), Tone::Error));
        assert_eq!((exp.message.as_str(), exp.message_tone), (t("import.error.wrong_password"), Tone::Error));
        assert!(!exp.message.contains(wrong) && !exp.message.contains(passphrase) && !exp.message.contains(original_key));
        assert!(st.service.providers().is_empty());
        assert_eq!(std::fs::read(dir.join("state.dat")).unwrap(), vault_before, "a wrong password leaves the vault byte-identical");

        // Correct passphrase: restore, persist encrypted, and report the encrypted source in green.
        st.tools_import_password = passphrase.into();
        st.import_draft_changed();
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_import_job.is_some());
        export_test_wait(&mut st);
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert!(!exp.busy && exp.can_export && exp.password_set);
        assert_eq!((exp.summary.as_str(), exp.summary_tone), (t("import.summary.success"), Tone::Success));
        assert_eq!(exp.message, tf("import.success.encrypted", &[("imported", "1"), ("skipped", "0"), ("renamed", "0")]));
        assert_eq!(exp.message_tone, Tone::Success);
        assert_eq!((vm.catalog[2].summary.as_str(), vm.catalog[2].tone), (t("import.summary.success"), Tone::Success));
        assert!(!exp.message.contains(passphrase) && !exp.message.contains(original_key));
        let providers = st.service.providers();
        assert_eq!(providers.len(), 1);
        assert_eq!((providers[0].name.as_str(), providers[0].base_url.as_str(), providers[0].auth), ("Work", "https://api.example.test", AuthMode::Bearer));
        assert_eq!(providers[0].api_key, original_key);
        assert_eq!(providers[0].models, vec!["Work-model".to_string()]);
        assert!(st.service.last_record().is_none() && !st.service.pending());
        assert_eq!(std::fs::read(dir.join("settings.json")).unwrap(), settings_before, "import never writes Claude's settings");
        let saved = std::fs::read(dir.join("state.dat")).unwrap();
        assert_ne!(saved, vault_before);
        assert!(!saved.windows(original_key.len()).any(|w| w == original_key.as_bytes()), "imported keys are saved encrypted, never as plaintext");
        let reloaded = AppService::with_paths(dir.join("settings.json"), dir.join("state.dat")).unwrap();
        assert_eq!(reloaded.providers().len(), 1);
        assert_eq!((reloaded.providers()[0].name.as_str(), reloaded.providers()[0].api_key.as_str()), ("Work", original_key));
        drop(reloaded);

        // Leaving the card drops both directions' drafts, passwords and results; re-entry is Export.
        st.perform_click(Hit::ToolsItem(1));
        assert_eq!(st.tools_selected, 1);
        assert_eq!(st.tools_export_mode, TransferMode::Export);
        assert!(st.tools_export_path.is_empty() && st.tools_import_path.is_empty());
        assert!(st.tools_export_password.is_empty() && st.tools_import_password.is_empty(), "both passwords are zeroized on leave");
        assert!(st.tools_export_notice.is_none() && st.tools_import_notice.is_none() && st.tools_export_armed.is_none());
        st.perform_click(Hit::ToolsItem(2));
        let exp = st.make_tools_vm().export.unwrap();
        assert_eq!(exp.mode, TransferMode::Export);
        assert_eq!((exp.provider_count, exp.password_set, exp.can_export), (1, false, true));
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Real controller outcomes for combined archives, plaintext ZIP, CLI JSON and a batch
    /// whose second entry is invalid: CLI merge rules, amber warnings for plaintext sources,
    /// idempotent re-import, and all-or-nothing validation against the actual vault file.
    #[test]
    fn import_controller_applies_merge_rules_warns_on_plaintext_and_never_partially_saves() {
        let (mut st, dir) = settings_test_state(1.0);
        st.settings_open = false;
        st.tools_open = true;
        st.tools_status = Some(tools_test_status(vec![], None));
        let original_key = "sk-ant-test-not-real-import-ui-base-000";
        export_test_add_provider(&mut st, "Work", original_key);
        let settings_before = std::fs::read(dir.join("settings.json")).unwrap();
        st.perform_click(Hit::ToolsItem(2));
        st.perform_click(Hit::ToolsExportModeImport);

        // One archive with an identical entry, a same-name/different-key entry and a new one.
        let base: Provider = st.service.providers()[0].clone();
        let different_key = "sk-ant-test-not-real-import-ui-different-000";
        let same_name_different_key = Provider {
            id: 0,
            name: base.name.clone(),
            base_url: base.base_url.clone(),
            models_url: base.models_url.clone(),
            auth: base.auth,
            api_key: different_key.into(),
            models: base.models.clone(),
            model_context_windows: Default::default(),
            model_output_tokens: Default::default(),
        };
        let other_key = "sk-ant-test-not-real-import-ui-other-000";
        let other = Provider {
            id: 0,
            name: "其他节点".into(),
            base_url: "https://other.example.test/anthropic".into(),
            models_url: None,
            auth: AuthMode::ApiKey,
            api_key: other_key.into(),
            models: vec!["other-opus".into(), "other-sonnet".into()],
            model_context_windows: Default::default(),
            model_output_tokens: Default::default(),
        };
        let json = claude_export::encode_visible(&[&base, &same_name_different_key, &other]).unwrap();
        let batch_pass = "假密码-组合导入-中文";
        let archive = claude_export::build_archive(&json, Some(batch_pass)).unwrap();
        let batch_path = dir.join("批次 组合加密.zip");
        std::fs::write(&batch_path, archive.as_slice()).unwrap();
        st.tools_import_path = batch_path.to_string_lossy().into_owned();
        st.tools_import_password = batch_pass.into();
        st.import_draft_changed();
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_import_job.is_some());
        export_test_wait(&mut st);
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert_eq!((exp.summary.as_str(), exp.summary_tone), (t("import.summary.success"), Tone::Success));
        assert_eq!(exp.message, tf("import.success.encrypted", &[("imported", "2"), ("skipped", "1"), ("renamed", "1")]));
        assert_eq!(exp.message_tone, Tone::Success);
        let providers = st.service.providers();
        assert_eq!(providers.len(), 3);
        assert_eq!((providers[0].name.as_str(), providers[0].api_key.as_str()), ("Work", original_key));
        assert_eq!((providers[1].name.as_str(), providers[1].api_key.as_str()), ("Work (2)", different_key));
        assert_eq!((providers[2].name.as_str(), providers[2].api_key.as_str(), providers[2].auth), ("其他节点", other_key, AuthMode::ApiKey));
        assert_eq!(providers[2].models, vec!["other-opus".to_string(), "other-sonnet".to_string()]);
        assert!(st.service.last_record().is_none());
        assert_eq!(std::fs::read(dir.join("settings.json")).unwrap(), settings_before);

        // An unencrypted ZIP still imports with a leftover password, but reports amber.
        let plain_key = "sk-ant-test-not-real-import-ui-plainzip-000";
        let plain = Provider {
            id: 0,
            name: "明文节点".into(),
            base_url: "https://plain.example.test/anthropic".into(),
            models_url: None,
            auth: AuthMode::Bearer,
            api_key: plain_key.into(),
            models: vec!["plain-model".into()],
            model_context_windows: Default::default(),
            model_output_tokens: Default::default(),
        };
        let plain_json = claude_export::encode_visible(&[&plain]).unwrap();
        let plain_archive = claude_export::build_archive(&plain_json, None).unwrap();
        let plain_zip_path = dir.join("旧版 未加密导出.zip");
        std::fs::write(&plain_zip_path, plain_archive.as_slice()).unwrap();
        let leftover = "用户残留密码-明文归档应忽略";
        st.tools_import_path = plain_zip_path.to_string_lossy().into_owned();
        st.tools_import_password = leftover.into();
        st.import_draft_changed();
        st.perform_click(Hit::ToolsExportSubmit);
        export_test_wait(&mut st);
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert!(exp.password_set, "a leftover password makes the source look protected; the result must warn it was not");
        assert_eq!((exp.summary.as_str(), exp.summary_tone), (t("import.summary.success"), Tone::Success));
        assert_eq!((exp.message.as_str(), exp.message_tone), (tf("import.success.plain_zip", &[("imported", "1"), ("skipped", "0"), ("renamed", "0")]).as_str(), Tone::Warning));
        assert!(!exp.message.contains(leftover) && !exp.message.contains(plain_key));
        assert_eq!(st.service.providers().len(), 4);
        assert_eq!((st.service.providers()[3].name.as_str(), st.service.providers()[3].api_key.as_str()), ("明文节点", plain_key));

        // CLI plaintext JSON is accepted by the same form and also carries the amber warning.
        let json_key = "sk-ant-test-not-real-import-ui-clijson-000";
        let json_only = Provider {
            id: 0,
            name: "JSON节点".into(),
            base_url: "https://json.example.test/anthropic".into(),
            models_url: None,
            auth: AuthMode::ApiKey,
            api_key: json_key.into(),
            models: vec!["json-model".into()],
            model_context_windows: Default::default(),
            model_output_tokens: Default::default(),
        };
        let cli_json = claude_export::encode_visible(&[&json_only]).unwrap();
        let json_path = dir.join("CLI 明文导出.json");
        std::fs::write(&json_path, cli_json.as_slice()).unwrap();
        st.tools_import_path = json_path.to_string_lossy().into_owned();
        st.import_draft_changed();
        st.perform_click(Hit::ToolsExportSubmit);
        export_test_wait(&mut st);
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert_eq!((exp.summary.as_str(), exp.summary_tone), (t("import.summary.success"), Tone::Success));
        assert_eq!(exp.message, tf("import.success.json", &[("imported", "1"), ("skipped", "0"), ("renamed", "0")]));
        assert_eq!(exp.message_tone, Tone::Warning);
        assert!(!exp.message.contains(leftover) && !exp.message.contains(json_key));
        assert_eq!(st.service.providers().len(), 5);
        assert_eq!((st.service.providers()[4].name.as_str(), st.service.providers()[4].auth), ("JSON节点", AuthMode::ApiKey));

        // Importing the same plaintext document again is a no-op on the encrypted vault.
        let vault_after_import = std::fs::read(dir.join("state.dat")).unwrap();
        assert!(!vault_after_import.windows(json_key.len()).any(|w| w == json_key.as_bytes()));
        st.perform_click(Hit::ToolsExportSubmit);
        export_test_wait(&mut st);
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert_eq!(exp.message, tf("import.success.json", &[("imported", "0"), ("skipped", "1"), ("renamed", "0")]));
        assert_eq!(exp.message_tone, Tone::Warning);
        assert_eq!((exp.summary.as_str(), exp.summary_tone), (t("import.summary.success"), Tone::Success));
        assert_eq!(st.service.providers().len(), 5);
        assert_eq!(std::fs::read(dir.join("state.dat")).unwrap(), vault_after_import, "an import that adds nothing does not rewrite the vault");

        // A valid first entry followed by an invalid second one: the whole batch is rejected,
        // the position is localized, and neither memory nor disk gains the first provider.
        let new_key = "sk-ant-test-not-real-import-ui-notwritten-000";
        let valid_first = Provider {
            id: 0,
            name: "不应写入".into(),
            base_url: "https://atomic.example.test/anthropic".into(),
            models_url: None,
            auth: AuthMode::Bearer,
            api_key: new_key.into(),
            models: vec!["should-not-exist-model".into()],
            model_context_windows: Default::default(),
            model_output_tokens: Default::default(),
        };
        let invalid_second = Provider {
            id: 0,
            name: String::new(),
            base_url: valid_first.base_url.clone(),
            models_url: valid_first.models_url.clone(),
            auth: valid_first.auth,
            api_key: valid_first.api_key.clone(),
            models: valid_first.models.clone(),
            model_context_windows: Default::default(),
            model_output_tokens: Default::default(),
        };
        let bad_json = claude_export::encode_visible(&[&valid_first, &invalid_second]).unwrap();
        let bad_path = dir.join("部分无效.json");
        std::fs::write(&bad_path, bad_json.as_slice()).unwrap();
        let vault_before_bad = std::fs::read(dir.join("state.dat")).unwrap();
        let listed_before_bad: Vec<String> = st.service.providers().iter().map(|p| p.name.clone()).collect();
        st.tools_import_path = bad_path.to_string_lossy().into_owned();
        st.import_draft_changed();
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_import_job.is_some());
        export_test_wait(&mut st);
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert!(!exp.busy && exp.can_export);
        assert_eq!((exp.summary.as_str(), exp.summary_tone), (t("import.summary.failed"), Tone::Error));
        assert_eq!((exp.message.as_str(), exp.message_tone), (tf("import.error.invalid_provider", &[("position", "2")]).as_str(), Tone::Error));
        assert!(!exp.message.contains(new_key) && !exp.message.contains(json_key));
        let listed_after_bad: Vec<String> = st.service.providers().iter().map(|p| p.name.clone()).collect();
        assert_eq!(listed_after_bad, listed_before_bad);
        assert!(!listed_after_bad.iter().any(|n| n == "不应写入"));
        assert_eq!(std::fs::read(dir.join("state.dat")).unwrap(), vault_before_bad, "a partly invalid batch never reaches disk");
        assert_eq!(std::fs::read(dir.join("settings.json")).unwrap(), settings_before);
        assert!(st.service.last_record().is_none());
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Mouse-free path through the same card: Tab reaches Export then Import, Enter activates
    /// the segment, and editing the import draft cannot change the export direction's state.
    #[test]
    fn transfer_controller_keyboard_switches_modes_and_directions_keep_separate_results() {
        let (mut st, dir) = settings_test_state(1.0);
        st.settings_open = false;
        st.tools_open = true;
        st.tools_status = Some(tools_test_status(vec![], None));
        st.perform_click(Hit::ToolsItem(2));
        st.tools_export_password = "导出方向独立密码-假".into();
        st.export_draft_changed();
        st.tools_focus = 2;
        st.tools_focus_visible = true;
        assert!(st.handle_pre_key(VK_TAB, false));
        let vm = st.make_tools_vm();
        assert_eq!(tools_layout(st.client_w, st.client_h, &vm).focused_hit(&vm), Some(Hit::ToolsExportModeExport));
        assert_eq!(vm.export.as_ref().unwrap().mode, TransferMode::Export);
        assert!(st.handle_pre_key(VK_TAB, false));
        let vm = st.make_tools_vm();
        assert_eq!(tools_layout(st.client_w, st.client_h, &vm).focused_hit(&vm), Some(Hit::ToolsExportModeImport));
        assert!(st.handle_pre_key(VK_RETURN, false));
        assert_eq!(st.tools_export_mode, TransferMode::Import);
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert_eq!(exp.mode, TransferMode::Import);
        assert_eq!((exp.summary.as_str(), exp.message.as_str(), exp.message_tone), (t("import.summary.ready"), t("import.notice.pick"), Tone::Neutral));
        assert_eq!(st.tools_export_password, "导出方向独立密码-假", "the export direction keeps its own draft while Import is shown");
        // Editing the import direction leaves the export password and overwrite state alone.
        st.tools_export_armed = Some(dir.join("armed.zip"));
        st.tools_import_notice = Some((t("import.error.empty_path").to_string(), Tone::Error));
        st.import_draft_changed();
        assert!(st.tools_import_notice.is_none());
        assert!(st.tools_export_armed.is_some(), "clearing an import error does not lower export's overwrite confirmation");
        assert_eq!(st.tools_export_password, "导出方向独立密码-假");
        // Enter on the focused Import segment again is a no-op; walking forward lands on Path.
        assert!(st.handle_pre_key(VK_RETURN, false));
        assert_eq!(st.tools_export_mode, TransferMode::Import);
        assert!(st.handle_pre_key(VK_TAB, false));
        let vm = st.make_tools_vm();
        assert_eq!(tools_layout(st.client_w, st.client_h, &vm).focused_hit(&vm), Some(Hit::ToolsExportPath), "Tab continues into the Import form's path field");
        let exp = vm.export.as_ref().unwrap();
        assert!(exp.mode == TransferMode::Import && !exp.can_export, "an empty import path cannot be submitted from the keyboard");
        // Closing and reopening always starts in Export with empty drafts.
        st.perform_click(Hit::ToolsClose);
        assert!(!st.tools_open);
        assert_eq!(st.tools_export_mode, TransferMode::Export);
        assert!(st.tools_export_password.is_empty() && st.tools_import_password.is_empty() && st.tools_export_armed.is_none());
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Generated export destinations use `ClaudeSwitch-export-YYYYMMDD-HHMMSS.zip`. A completed
/// export to the untouched suggestion rotates it to a fresh timestamp for the next export;
/// explicit file names are left exactly as chosen; a directory-only target is frozen to its
/// generated timestamped name before any existence check or worker starts.
    #[test]
    fn export_controller_timestamps_default_suggestions_rotate_and_keep_explicit_names() {
        let (mut st, dir) = settings_test_state(1.0);
        st.settings_open = false;
        st.tools_open = true;
        st.tools_status = Some(tools_test_status(vec![], None));
        export_test_add_provider(&mut st, "Work", "sk-ant-test-not-real-export-ui-timestamp-000");
        st.perform_click(Hit::ToolsItem(2));
        let original_default = PathBuf::from(&st.tools_export_path);
        let original_name = original_default.file_name().and_then(|n| n.to_str()).unwrap();
        assert!(claude_export::is_default_archive_file_name(original_name), "fresh default is timestamped: {}", st.tools_export_path);
        assert_eq!(original_default.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str()), Some("Documents"));
        assert_eq!(st.tools_export_auto_path.as_deref(), Some(st.tools_export_path.as_str()));
        assert!(!original_default.exists(), "suggesting a name creates nothing");

        // Keep the real export inside the test sandbox by pointing the untouched suggestion at
        // a generated name in the temp directory. No real Documents folder is ever written.
        let first = dir.join(claude_export::default_archive_file_name());
        let first_text = first.to_string_lossy().into_owned();
        let first_name = first.file_name().unwrap().to_str().unwrap().to_string();
        st.tools_export_path = first_text.clone();
        st.tools_export_auto_path = Some(first_text.clone());
        st.export_draft_changed();
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_export_job.is_some());
        export_test_wait(&mut st);
        assert!(first.is_file(), "the untouched generated suggestion is exported at that exact path");
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        assert_eq!((exp.summary.as_str(), exp.summary_tone), (t("export.summary.success"), Tone::Success));
        assert_eq!((exp.message.as_str(), exp.message_tone), (tf("export.success.plain", &[("count", "1"), ("name", &first_name)]).as_str(), Tone::Warning));
        let second_text = st.tools_export_path.clone();
        assert_ne!(second_text, first_text, "a real export to the generated default advances the suggestion");
        let second = PathBuf::from(&second_text);
        assert_eq!(second.parent(), Some(dir.as_path()));
        let second_name = second.file_name().unwrap().to_str().unwrap();
        assert!(claude_export::is_default_archive_file_name(second_name), "rotated name keeps the exact timestamp format: {second_name}");
        assert!(!second.exists(), "the next timestamped name is only suggested, not pre-created");
        assert_eq!(st.tools_export_auto_path.as_deref(), Some(second_text.as_str()));
        assert!(!exp.message.contains(second_name), "the completed result still names the file actually written");

        // Repeating Export immediately writes the next timestamped file, without an overwrite
        // prompt, even when both exports happen in the same wall-clock second.
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_export_job.is_some(), "the rotated suggestion is new, so the second export starts directly");
        export_test_wait(&mut st);
        assert!(second.is_file());
        let exp = st.make_tools_vm().export.unwrap();
        assert_eq!((exp.summary.as_str(), exp.summary_tone), (t("export.summary.success"), Tone::Success));
        assert_eq!(exp.message, tf("export.success.plain", &[("count", "1"), ("name", second_name)]));
        let third_text = st.tools_export_path.clone();
        assert_ne!(third_text, second_text);
        assert!(claude_export::is_default_archive_file_name(PathBuf::from(&third_text).file_name().unwrap().to_str().unwrap()));
        assert_eq!(st.tools_export_auto_path.as_deref(), Some(third_text.as_str()));

        // A user-chosen name (including Chinese) is neither timestamp-renamed nor rotated.
        let explicit = dir.join("我的备份.zip");
        let explicit_text = explicit.to_string_lossy().into_owned();
        st.tools_export_path = explicit_text.clone();
        st.tools_export_auto_path = None;
        st.export_draft_changed();
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_export_job.is_some());
        export_test_wait(&mut st);
        assert!(explicit.is_file());
        assert_eq!(st.tools_export_path, explicit_text, "explicit names stay exactly as entered after success");
        let exp = st.make_tools_vm().export.unwrap();
        assert_eq!((exp.summary.as_str(), exp.summary_tone), (t("export.summary.success"), Tone::Success));
        assert!(exp.message.contains("我的备份.zip") && !exp.message.contains("ClaudeSwitch-export-"), "the result names the explicit file, not a generated suggestion: {}", exp.message);

        // Typing only a directory (or a trailing separator) generates one timestamped name,
        // writes it, and shows that exact normalized path in the draft afterwards.
        let chosen_dir = dir.join("指定导出目录");
        std::fs::create_dir_all(&chosen_dir).unwrap();
        st.tools_export_path = format!("{}\\", chosen_dir.display());
        st.tools_export_auto_path = None;
        st.export_draft_changed();
        st.perform_click(Hit::ToolsExportSubmit);
        assert!(st.tools_export_job.is_some());
        export_test_wait(&mut st);
        let frozen = PathBuf::from(&st.tools_export_path);
        assert_eq!(frozen.parent(), Some(chosen_dir.as_path()));
        let frozen_name = frozen.file_name().unwrap().to_str().unwrap();
        assert!(claude_export::is_default_archive_file_name(frozen_name), "a directory target uses the timestamped naming rule: {frozen_name}");
        assert!(frozen.is_file(), "the archive was written at the timestamp frozen into the draft");
        let exp = st.make_tools_vm().export.unwrap();
        assert_eq!(exp.message, tf("export.success.plain", &[("count", "1"), ("name", frozen_name)]));
        assert_eq!(std::fs::read_dir(&chosen_dir).unwrap().count(), 1, "one archive and no temporary leftovers");
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn make_tone(st: &UiState) -> (String, Tone) {
        let vm = st.make_tools_vm();
        let exp = vm.export.as_ref().unwrap();
        (exp.message.clone(), exp.message_tone)
    }

    fn upgrade_result(version: &str) -> claude_switch::upgrade::CheckResult {
        claude_switch::upgrade::CheckResult {
            status: claude_switch::upgrade::UpgradeStatus::Available(claude_switch::upgrade::ReleaseInfo {
                version: version.to_string(),
                notes: "Faster provider switching\nSecond note line".to_string(),
                asset: claude_switch::upgrade::Asset {
                    platform: claude_switch::upgrade::PLATFORM.to_string(),
                    name: claude_switch::upgrade::installer_file_name(version),
                    size: 2_500_000,
                    sha256: "a".repeat(64),
                    url: claude_switch::upgrade::release_asset_url(version),
                },
            }),
            current_version: env!("CARGO_PKG_VERSION"),
            elapsed_ms: 12,
        }
    }

    #[test]
    fn upgrade_offer_second_click_opt_out_and_per_version_skip_are_reflected_in_ui_and_prefs() {
        let (mut st, dir) = settings_test_state(1.0);
        let prefs_path = i18n::prefs_path_for_vault(st.service.vault_path());
        assert!(st.auto_update_check && st.skipped_update_version.is_none());
        let initial = st.make_settings_vm();
        assert!(!initial.update_available && !initial.update_busy && !initial.update_skipped);
        assert_eq!(initial.update_action_text, t("settings.check_updates"));
        assert!(initial.auto_update_check);

        // First click result: notes and download size are shown; the primary action is now the
        // explicit second click, not an automatic download.
        st.update_result = Some(upgrade_result("1.2.0"));
        let offered = st.make_settings_vm();
        assert!(offered.update_available && !offered.update_busy && !offered.update_skipped);
        assert_eq!(offered.update_action_text, t("settings.update.install"));
        assert!(offered.update_text.contains("v1.2.0") && offered.update_text.contains("2.4") && offered.update_text.contains("Faster provider switching"), "{}", offered.update_text);
        let g = settings_layout(st.client_w, st.client_h, st.proxy.enabled);
        assert!(g.auto_update_check.w > 0.0 && g.skip_update.w > 0.0);
        assert_eq!(g.hit_with_upgrade_state(g.auto_update_check.cx(), g.auto_update_check.cy(), false, st.proxy.enabled, false, true, true), Some(Hit::SettingsAutoUpdate));
        assert_eq!(g.hit_with_upgrade_state(g.skip_update.cx(), g.skip_update.cy(), false, st.proxy.enabled, false, true, true), Some(Hit::SettingsSkip));
        assert_eq!(g.hit_with_upgrade_state(g.skip_update.cx(), g.skip_update.cy(), false, st.proxy.enabled, false, true, false), None, "hidden skip link is not interactive");
        assert!(st.settings_focusable().contains(&SETTINGS_FOCUS_SKIP_UPDATE));
        assert_eq!(st.auto_update_check, true, "merely displaying an available update never downloads or opts out");

        // Launch-check opt-out is persisted immediately and leaves the manual action available.
        st.toggle_auto_update_check();
        assert!(!st.auto_update_check && !st.make_settings_vm().auto_update_check);
        let saved = i18n::UiPrefs::load(&prefs_path);
        assert!(!saved.auto_update_check && saved.skipped_update_version.is_none());
        assert!(!st.update_check_allowed(false), "launch check must not start while opted out");
        assert!(st.update_check_allowed(true), "manual checks remain allowed while launch checks are off");
        assert!(st.update_result.is_some(), "toggling the opt-out does not discard an already offered version");
        st.toggle_auto_update_check();
        assert!(st.auto_update_check && st.update_check_allowed(false));
        assert!(i18n::UiPrefs::load(&prefs_path).auto_update_check);

        // Skip is stored by exact normalized version; it dismisses the offer and unlocks manual checks.
        st.toggle_skip_update_version();
        let skipped_vm = st.make_settings_vm();
        assert_eq!(st.skipped_update_version.as_deref(), Some("1.2.0"));
        assert!(!skipped_vm.update_available && st.update_result.is_none());
        assert_eq!(skipped_vm.update_action_text, t("settings.check_updates"));
        assert!(skipped_vm.update_text.contains("v1.2.0"), "{}", skipped_vm.update_text);
        assert!(!st.settings_focusable().contains(&SETTINGS_FOCUS_SKIP_UPDATE));
        assert_eq!(i18n::UiPrefs::load(&prefs_path).skipped_update_version.as_deref(), Some("1.2.0"));

        // The proactive check suppresses exactly the skipped version, without a toast.
        st.toast = None;
        st.finish_update_check(upgrade_result("1.2.0"), false);
        assert!(st.update_result.is_none() && st.toast.is_none());
        assert_eq!(st.update_notice.as_ref().map(|(_, tone)| *tone), Some(Tone::Neutral));
        // A newer version is offered normally with the one-time launch toast.
        st.finish_update_check(upgrade_result("1.3.0"), false);
        assert_eq!(st.update_result.as_ref().and_then(|r| r.available()).map(|i| i.version.as_str()), Some("1.3.0"));
        assert!(st.toast.is_some(), "new non-skipped version produces the launch notification");
        assert!(!st.make_settings_vm().update_skipped);

        // Manual check still offers the skipped version and lets the user undo the skip.
        st.finish_update_check(upgrade_result("1.2.0"), true);
        let manual = st.make_settings_vm();
        assert!(manual.update_available && manual.update_skipped);
        assert!(st.settings_focusable().contains(&SETTINGS_FOCUS_SKIP_UPDATE));
        assert_eq!(manual.update_action_text, t("settings.update.install"), "second click remains available for a manually requested skipped version");
        st.toggle_skip_update_version();
        assert!(st.skipped_update_version.is_none() && st.update_result.is_some());
        assert!(i18n::UiPrefs::load(&prefs_path).skipped_update_version.is_none());
        assert!(st.make_settings_vm().update_available && !st.make_settings_vm().update_skipped);

        // Background transport failures stay silent; explicit manual failures are visible.
        let failure = |status| claude_switch::upgrade::CheckResult { status, current_version: env!("CARGO_PKG_VERSION"), elapsed_ms: 1 };
        let before = st.toast.as_ref().map(|t| t.vm.text.clone());
        st.finish_update_check(failure(claude_switch::upgrade::UpgradeStatus::Timeout), false);
        let auto_vm = st.make_settings_vm();
        assert!(auto_vm.update_text.is_empty() && !auto_vm.update_available && auto_vm.update_action_text == t("settings.check_updates"));
        assert_eq!(st.toast.as_ref().map(|t| t.vm.text.clone()), before, "background timeout must not toast");
        st.finish_update_check(failure(claude_switch::upgrade::UpgradeStatus::Timeout), true);
        assert_eq!(st.make_settings_vm().update_text, t("settings.update.timeout"));

        // A malformed manifest is never presented as an actionable install.
        let bad = failure(claude_switch::upgrade::UpgradeStatus::InvalidManifest("schema"));
        st.finish_update_check(bad, true);
        let bad_vm = st.make_settings_vm();
        assert!(!bad_vm.update_available && bad_vm.update_action_text == t("settings.check_updates"));
        assert_eq!(bad_vm.update_text, t("settings.update.invalid"));
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tray_menu_marks_disk_truth_not_browsing_selection_and_refreshes_after_external_edit() {
        use std::fs;
        use std::sync::atomic::AtomicU64;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "claude-switch-tray-model-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let settings = dir.join("settings.json");
        let token_a = "fake-tray-token-alpha-not-real-0123456789";
        let token_b = "fake-tray-token-bravo-not-real-9876543210";
        fs::write(
            &settings,
            format!(r#"{{"env":{{"ANTHROPIC_BASE_URL":"https://alpha.example.test","ANTHROPIC_AUTH_TOKEN":"{token_a}","ANTHROPIC_MODEL":"alpha-large"}}}}"#),
        )
        .unwrap();
        let mut svc = AppService::with_paths(settings.clone(), dir.join("state.dat")).unwrap();
        let draft = |name: &str, url: &str, key: &str, models: &[&str]| ProviderDraft {
            name: name.into(),
            base_url: url.into(),
            models_url: String::new(),
            auth: AuthMode::Bearer,
            api_key: key.into(),
            models: models.iter().map(|m| (*m).to_string()).collect(),
        };
        let alpha = svc.save_provider(None, draft("Alpha", "https://alpha.example.test", token_a, &["alpha-small", "alpha-large"])).unwrap();
        let bravo = svc.save_provider(None, draft("Bravo", "https://bravo.example.test", token_b, &["bravo-large"])).unwrap();
        let mut st = UiState::new(svc, 1.0);
        // Browsing selection is deliberately on another provider; it must not steer tray marks.
        st.selected_provider = Some(bravo);
        st.selected_model = Some("bravo-large".into());
        let model = st.tray_menu_model();
        assert_eq!(model.providers.len(), 2);
        assert_eq!(model.providers[0].id, alpha);
        assert!(model.providers[0].current, "provider matching disk base URL/key is marked");
        assert_eq!(model.providers[0].current_model.as_deref(), Some("alpha-large"));
        assert!(!model.providers[1].current && model.providers[1].current_model.is_none());
        assert!(model.update_enabled, "idle tray offers Check for updates");
        assert_eq!(model.open_label, t("tray.open"));
        assert_eq!(model.tools_label, t("tray.tools"));
        let plan = tray::plan_menu(&model);
        let tray::TrayEntry::Submenu { checked, items, .. } = &plan[0] else { panic!("provider submenu") };
        assert!(*checked);
        assert!(!items[0].checked && items[1].checked, "only the actual primary model is checked");
        assert_eq!(items[1].action, Some(tray::TrayMenuAction::Apply { provider_id: alpha, model: "alpha-large".into() }));
        let tray::TrayEntry::Submenu { checked, items, .. } = &plan[1] else { panic!("second provider submenu") };
        assert!(!*checked && !items[0].checked);

        // Edit Claude's file behind the app's back: the next menu open must follow disk.
        fs::write(
            &settings,
            format!(r#"{{"env":{{"ANTHROPIC_BASE_URL":"https://bravo.example.test/","ANTHROPIC_AUTH_TOKEN":"{token_b}","ANTHROPIC_MODEL":"bravo-large"}}}}"#),
        )
        .unwrap();
        let refreshed = st.tray_menu_model();
        assert!(!refreshed.providers[0].current && refreshed.providers[0].current_model.is_none());
        assert!(refreshed.providers[1].current);
        assert_eq!(refreshed.providers[1].current_model.as_deref(), Some("bravo-large"));

        // A manual/custom configuration matching nothing saved gets no check mark at all.
        fs::write(&settings, r#"{"env":{"ANTHROPIC_BASE_URL":"https://manual.example.test","ANTHROPIC_AUTH_TOKEN":"fake-manual-token-not-real-0123456789","ANTHROPIC_MODEL":"alpha-large"}}"#).unwrap();
        let custom = st.tray_menu_model();
        assert!(custom.providers.iter().all(|p| !p.current && p.current_model.is_none()));
        drop(st);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tray_update_check_clears_its_origin_and_available_result_reveals_settings() {
        let (mut st, dir) = settings_test_state(1.0);
        st.settings_open = false;
        st.update_from_tray = true;
        let current = claude_switch::upgrade::CheckResult {
            status: claude_switch::upgrade::UpgradeStatus::UpToDate { latest: "0.0.1".into() },
            current_version: env!("CARGO_PKG_VERSION"),
            elapsed_ms: 3,
        };
        st.finish_update_check(current, true);
        assert!(!st.update_from_tray, "one-shot tray feedback flag is consumed");
        assert!(!st.settings_open, "an up-to-date notification does not steal focus into Settings");
        assert!(st.update_result.is_some());

        st.update_from_tray = true;
        st.finish_update_check(upgrade_result("9.9.9"), true);
        assert!(!st.update_from_tray);
        assert!(st.settings_open, "an available tray-discovered release reveals the existing download/install UI");
        assert_eq!(st.update_result.as_ref().and_then(|r| r.available()).map(|i| i.version.as_str()), Some("9.9.9"));
        // Tray checks deliberately ignore the persistent skipped version, as manual checks do.
        assert!(st.make_settings_vm().update_available);
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn installer_exit_request_waits_for_inflight_guarded_writer_before_closing() {
        let (mut st, dir) = settings_test_state(1.0);
        st.settings_open = false;
        st.apply_in_flight = Some(ApplyInFlight {
            provider_id: 1,
            model: "fake-model".into(),
            origin: ApplyOrigin::Tray,
            started: Instant::now(),
            last_tick: Instant::now(),
            shown: 0.25,
            stage: Arc::new(AtomicU8::new(ApplyStage::Writing.code())),
            slot: Arc::new(Mutex::new(None)),
            join: None,
            finished: None,
        });
        st.request_graceful_exit();
        assert!(st.exit_requested && st.exit_pending, "must not tear down while the guarded write is in flight");
        st.apply_in_flight = None;
        st.try_finish_graceful_exit();
        assert!(st.exit_requested, "the close is authorised only for real exit");
        assert!(!st.exit_pending, "pending exit completes as soon as the writer is idle");
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tray_origin_apply_reports_without_popping_modals_into_the_hidden_window() {
        let (mut st, dir) = settings_test_state(1.0);
        st.settings_open = false;
        let make_tray_run = |finished: Result<ApplyOutcome, ApplyError>| ApplyInFlight {
            provider_id: 77,
            model: "fake-tray-model".into(),
            origin: ApplyOrigin::Tray,
            started: Instant::now() - Duration::from_secs(2),
            last_tick: Instant::now() - Duration::from_millis(16),
            shown: 0.99,
            stage: Arc::new(AtomicU8::new(ApplyStage::Done.code())),
            slot: Arc::new(Mutex::new(None)),
            join: None,
            finished: Some(finished),
        };
        // Any failure from the tray path: no modal, no success green; the tray notification path is used instead.
        st.apply_in_flight = Some(make_tray_run(Err(ApplyError {
            message: "写入失败".into(),
        })));
        st.poll_apply();
        assert!(st.apply_in_flight.is_none());
        assert!(st.modal.is_none(), "a tray failure must not create an unseen modal dialog");
        assert!(st.apply_success_until.is_none());
        assert!(st.tray.is_none(), "headless fixture has no shell icon; notification is a safe no-op");

        // Success: the main-window button feedback still updates, and no modal appears.
        st.apply_in_flight = Some(make_tray_run(Ok(ApplyOutcome {
            already_active: false,
            record: None,
            key_trust: claude_switch::service::KeyTrustOutcome::NotAttempted,
        })));
        st.poll_apply();
        assert!(st.apply_in_flight.is_none());
        assert!(st.modal.is_none());
        assert!(st.apply_success_until.is_some(), "shared success state settles normally");
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
