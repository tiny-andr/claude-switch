//! ``Claude 模型切换器`` 的 Win32 原生主界面。
//!
//! 只使用 `windows-sys` 与 `claude_switch` 库：
//! - 主页面：当前 Claude 配置摘要 + 配置检查结果、供应商/模型列表与详情。
//! - 编辑页面（同窗口切页）：新增/编辑供应商表单。
//! - Key 检测在后台线程调用 `netcheck::check_key`，UI 线程用短周期 timer 回收结果。
//!
//! 所有明文 Key 只从输入框流向 `ProviderDraft`，绝不进入任何窗口文本。

#![allow(unsafe_op_in_unsafe_fn)]

use std::ffi::c_void;
use std::ptr::{self, null_mut};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::clipboard;
use crate::instance::MAIN_WINDOW_CLASS;
use claude_switch::guard;
use claude_switch::model::{
    mask_key, normalize_models_list_url, AuthMode, Provider, ProviderDraft,
};
use claude_switch::netcheck::{
    self, KeyCheckResult, KeyCheckStatus, ModelListResult, ModelListStatus,
};
use claude_switch::service::{AppService, AUTO_IMPORT_NAME};
use claude_switch::settings::{CheckLevel, ModelField, SettingsInspection};
use zeroize::Zeroizing;

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DeleteObject, InvalidateRect, SetBkColor, SetBkMode,
    SetTextColor, UpdateWindow, HBRUSH, HDC, HFONT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, EM_GETPASSWORDCHAR, EM_SETPASSWORDCHAR, ICC_STANDARD_CLASSES,
    INITCOMMONCONTROLSEX,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, GetKeyState, IsWindowEnabled, SetFocus, VK_ESCAPE, VK_SHIFT, VK_TAB,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClientRect, GetMessageW, GetSystemMetrics, GetWindowTextLengthW, GetWindowTextW,
    IsWindowVisible, KillTimer, LoadCursorW, LoadIconW, LoadImageW, MessageBoxW, PostQuitMessage,
    RegisterClassExW, SendMessageW, SetTimer, SetWindowPos, SetWindowTextW, ShowWindow,
    SystemParametersInfoW, TranslateMessage, MINMAXINFO, WNDCLASSEXW, MSG, IDC_ARROW,
    IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR, MB_ICONWARNING, MB_OK, MB_YESNO,
    IDYES, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_SHOW, WM_COMMAND, WM_CTLCOLOREDIT,
    WM_CLOSE, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED, WM_GETMINMAXINFO, WM_SETFONT,
    WM_SIZE, WM_TIMER, EN_SETFOCUS, BN_CLICKED, LBN_DBLCLK, LBN_SELCHANGE, LB_ADDSTRING,
    LB_GETCURSEL, LB_GETITEMDATA, LB_RESETCONTENT,
    LB_SETCURSEL, LB_SETITEMDATA, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL,
    CBS_DROPDOWNLIST, LBS_NOINTEGRALHEIGHT, LBS_NOTIFY, WS_CHILD, WS_EX_CLIENTEDGE,
    WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL, SIZE_MINIMIZED,
    ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_PASSWORD, ES_READONLY, ES_WANTRETURN,
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, SPI_GETWORKAREA, SM_CXSMICON, SM_CYSMICON,
};

// ---------------------------------------------------------------------------
// 常量
// ---------------------------------------------------------------------------

const PAGE_MAIN: u8 = 0;
const PAGE_EDIT: u8 = 1;

/// 窗口允许缩放的逻辑尺寸基准。默认客户区是 1060 × 700，最小尺寸与之相同；
/// 放大时保持顶部表单位置不变，把增量分配给弹性输入框、列表、文本区与底部锚点。
const BASE_CLIENT_W: i32 = 1060;
const BASE_CLIENT_H: i32 = 700;

const EDIT_KEY_HINT_NEW: &str =
    "必填：请粘贴 API Key；输入框为密码样式，不会显示明文。";
const EDIT_KEY_HINT_EXISTING: &str = "留空保留现有 Key";

const TIMER_CHECK_ID: usize = 1;
const TIMER_FETCH_ID: usize = 2;
const TIMER_COPY_ID: usize = 3;

const ID_BTN_REFRESH: usize = 101;
const ID_BTN_ADD: usize = 102;
const ID_BTN_EDIT: usize = 103;
const ID_BTN_DELETE: usize = 104;
const ID_BTN_TEST: usize = 105;
const ID_BTN_CANCEL_CHECK: usize = 106;
const ID_BTN_APPLY: usize = 107;
const ID_BTN_UNDO: usize = 108;
const ID_PROV_LIST: usize = 120;
const ID_MODEL_LIST: usize = 121;
const ID_EDIT_NAME: usize = 130;
const ID_EDIT_URL: usize = 131;
const ID_EDIT_AUTH: usize = 132;
const ID_EDIT_KEY: usize = 133;
const ID_EDIT_MODELS: usize = 134;
const ID_EDIT_MODELS_URL: usize = 135;
const ID_BTN_SAVE: usize = 140;
const ID_BTN_EDIT_CANCEL: usize = 141;
const ID_BTN_FETCH_MODELS: usize = 142;
const ID_BTN_COPY_KEY: usize = 143;

const SS_NOPREFIX: u32 = 0x0080;

// ---------------------------------------------------------------------------
// 状态
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Neutral,
    Info,
    Success,
    Warning,
    Error,
}

fn tone_color(t: Tone) -> u32 {
    // COLORREF = 0x00BBGGRR
    match t {
        Tone::Neutral => rgb(36, 36, 36),
        Tone::Info => rgb(0, 90, 158),
        Tone::Success => rgb(20, 118, 30),
        Tone::Warning => rgb(150, 95, 0),
        Tone::Error => rgb(190, 20, 20),
    }
}

const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}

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

struct UiState {
    hwnd: HWND,
    service: AppService,
    scale: f32,

    font_ui: HFONT,
    font_title: HFONT,
    font_edit_title: HFONT,
    font_section: HFONT,
    bg_brush: HBRUSH,
    white_brush: HBRUSH,

    // ---- 主页面 ----
    h_title: HWND,
    h_sec_config: HWND,
    h_summary: HWND,
    h_sec_supplier: HWND,
    h_lbl_prov: HWND,
    h_lbl_model: HWND,
    h_prov_list: HWND,
    h_model_list: HWND,
    h_details: HWND,
    h_btn_refresh: HWND,
    h_btn_add: HWND,
    h_btn_edit: HWND,
    h_btn_delete: HWND,
    h_btn_test: HWND,
    h_btn_cancel_check: HWND,
    h_btn_apply: HWND,
    h_btn_undo: HWND,
    h_lbl_guard: HWND,
    h_lbl_last: HWND,
    h_lbl_check: HWND,
    h_lbl_status: HWND,

    // ---- 编辑页面 ----
    h_edit_title: HWND,
    h_edit_name_lbl: HWND,
    h_edit_name: HWND,
    h_edit_url_lbl: HWND,
    h_edit_url: HWND,
    h_edit_models_url_lbl: HWND,
    h_edit_models_url: HWND,
    h_edit_auth_lbl: HWND,
    h_edit_auth: HWND,
    h_edit_key_lbl: HWND,
    h_edit_key: HWND,
    h_edit_key_hint: HWND,
    h_btn_copy_key: HWND,
    h_edit_models_lbl: HWND,
    h_edit_models: HWND,
    h_btn_fetch_models: HWND,
    h_edit_fetch_status: HWND,
    h_edit_error: HWND,
    h_edit_note: HWND,
    h_btn_save: HWND,
    h_btn_edit_cancel: HWND,

    main_ctl: Vec<HWND>,
    edit_ctl: Vec<HWND>,
    tab_main: Vec<HWND>,
    tab_edit: Vec<HWND>,

    page: u8,
    editing_id: Option<u64>,
    /// 编辑已有供应商且用户尚未点进 Key 输入框：框内只显示掩码，不是可提交的 Key。
    key_is_masked: bool,
    /// 页面切换会批量显示/隐藏控件；期间系统可能临时把焦点移到 Key 框，
    /// 这类程序化焦点变化不能当成用户点击输入，否则掩码会瞬间被清掉。
    suppress_key_mask_focus: bool,
    /// 新建编辑框时系统给 `ES_PASSWORD` 的默认掩码字符；显示已有掩码时暂时关闭。
    key_password_char: usize,
    selected_provider: Option<u64>,
    selected_model: Option<String>,

    check: Option<CheckInFlight>,
    last_check: Option<CheckShown>,
    fetch: Option<FetchInFlight>,

    status_tone: Tone,
    check_tone: Tone,
    fetch_tone: Tone,
    guard_tone: Tone,
}

static STATE: AtomicPtr<UiState> = AtomicPtr::new(ptr::null_mut());

// ---------------------------------------------------------------------------
// 小工具：UTF-16 / 窗口文本
// ---------------------------------------------------------------------------

fn to_wide(s: &str) -> Vec<u16> {
    let mut v: Vec<u16> = s.encode_utf16().collect();
    v.push(0);
    v
}

fn set_text(hwnd: HWND, text: &str) {
    if hwnd.is_null() {
        return;
    }
    let w = to_wide(text);
    unsafe {
        SetWindowTextW(hwnd, w.as_ptr());
    }
}

fn get_text(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let cap = (len as usize).min(1_048_576) + 1;
        let mut buf = vec![0u16; cap];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), cap as i32);
        if n <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

fn scv(scale: f32, v: i32) -> i32 {
    (v as f32 * scale).round() as i32
}

fn msg_box(hwnd: HWND, text: &str, title: &str, flags: u32) -> i32 {
    let t = to_wide(text);
    let c = to_wide(title);
    unsafe { MessageBoxW(hwnd, t.as_ptr(), c.as_ptr(), flags) }
}

/// 需要弹模态框的提示。由窗口过程在释放 `&mut UiState` 之后再显示，避免
/// MessageBox 的内嵌消息循环重入窗口过程时出现两个可变借用。
struct ModalRequest {
    hwnd: HWND,
    text: String,
    title: &'static str,
    flags: u32,
}

impl ModalRequest {
    fn show(self) {
        msg_box(self.hwnd, &self.text, self.title, self.flags);
    }
}

// ---------------------------------------------------------------------------
// 纯文本展示逻辑（可单测）
// ---------------------------------------------------------------------------

fn describe_auth(auth_token: Option<&str>, api_key: Option<&str>) -> String {
    let t = auth_token.filter(|s| !s.is_empty());
    let k = api_key.filter(|s| !s.is_empty());
    match (t, k) {
        (Some(t), None) => format!("ANTHROPIC_AUTH_TOKEN = {}", mask_key(t)),
        (None, Some(k)) => format!("ANTHROPIC_API_KEY = {}", mask_key(k)),
        (Some(t), Some(k)) => format!(
            "ANTHROPIC_AUTH_TOKEN = {}；ANTHROPIC_API_KEY = {}（同时设置，有歧义）",
            mask_key(t),
            mask_key(k)
        ),
        (None, None) => "未设置".to_string(),
    }
}

fn describe_slot_models(slots: &[ModelField]) -> String {
    // 槽位较多时一行会挤在一起；每个槽位固定独占一行，并说明“仅在已设置时更新”。
    let mut lines = Vec::with_capacity(slots.len() + 1);
    lines.push("可选槽位（已设置才同步替换）：".to_string());
    lines.extend(
        slots
            .iter()
            .map(|slot| format!("  {} = {}", slot.key, slot.value)),
    );
    lines.join("\n")
}

/// 「当前 Claude 配置」只读展示只列本工具可能修改的字段及其当前值；
/// 正常时不再平铺文件路径、供应商推断、完整检查列表或启动提示。
fn build_config_summary(insp: &SettingsInspection, pending: bool) -> String {
    use std::fmt::Write as _;
    let mut s = String::new();

    if pending {
        s.push_str("⚠ 有未完成的切换记录，切换与撤销已暂停；请先检查 Claude 配置。\n");
    }

    let Some(d) = &insp.detected else {
        if let Some(err) = &insp.error {
            let _ = write!(s, "读取 Claude 配置失败：{}", err.trim());
        } else if !insp.exists {
            s.push_str("未找到 Claude 配置文件");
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
                .unwrap_or("缺少必需字段或结构不完整");
            let _ = write!(s, "未检测到可用配置：{}", reason);
        }
        return s.replace('\n', "\r\n");
    };

    let base = d.base_url.as_deref().filter(|x| !x.is_empty());
    let _ = writeln!(s, "Base URL：{}", base.unwrap_or("未设置"));
    let _ = writeln!(
        s,
        "认证 Key：{}",
        describe_auth(d.auth_token.as_deref(), d.api_key.as_deref())
    );
    let _ = writeln!(
        s,
        "主模型：{}",
        d.primary_model
            .as_deref()
            .filter(|x| !x.is_empty())
            .unwrap_or("未设置")
    );
    if !d.slot_models.is_empty() {
        let _ = writeln!(s, "{}", describe_slot_models(&d.slot_models));
    }
    // Win32 多行 EDIT 只把 CRLF 当作换行；返回前统一为 CRLF，避免摘要在界面上串成一行。
    s.trim_end_matches('\n').replace('\n', "\r\n")
}

/// 供应商列表只展示用户创建/导入的条目；旧版启动自动导入的内部记录仍保留在库中
/// 供恢复和撤销使用，但不再混进可管理的供应商列表。
fn visible_providers(providers: &[Provider]) -> Vec<&Provider> {
    providers
        .iter()
        .filter(|provider| provider.name != AUTO_IMPORT_NAME)
        .collect()
}

fn build_provider_details(p: &Provider) -> String {
    let models_list = match p.models_url.as_deref() {
        Some(url) if !url.is_empty() => format!("{url}/models（OpenAI 兼容）"),
        _ => "未单独设置（沿用主 Base URL 的 /v1/models）".to_string(),
    };
    format!(
        "供应商 ID：{}\r\n名称：{}\r\nBase URL：{}\r\n模型列表地址：{}\r\n认证方式：{}\r\nAPI Key：{}\r\n模型数：{}\r\nMessages 端点：{}",
        p.id,
        p.name,
        p.base_url,
        models_list,
        p.auth.label(),
        p.masked_key(),
        p.models.len(),
        p.messages_endpoint()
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
fn resolve_saved_api_key(
    existing_key: Option<&str>,
    key_is_masked: bool,
    field_text: &str,
) -> String {
    let typed = submitted_key_input(key_is_masked, field_text).trim();
    if typed.is_empty() {
        existing_key.unwrap_or_default().to_string()
    } else {
        typed.to_string()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LayoutRect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

const fn lr(x: i32, y: i32, w: i32, h: i32) -> LayoutRect {
    LayoutRect { x, y, w, h }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MainLayout {
    title: LayoutRect,
    refresh: LayoutRect,
    sec_config: LayoutRect,
    summary: LayoutRect,
    sec_supplier: LayoutRect,
    lbl_prov: LayoutRect,
    lbl_model: LayoutRect,
    prov_list: LayoutRect,
    model_list: LayoutRect,
    details: LayoutRect,
    btn_add: LayoutRect,
    btn_edit: LayoutRect,
    btn_delete: LayoutRect,
    btn_test: LayoutRect,
    btn_cancel_check: LayoutRect,
    btn_apply: LayoutRect,
    btn_undo: LayoutRect,
    lbl_guard: LayoutRect,
    lbl_last: LayoutRect,
    lbl_check: LayoutRect,
    lbl_status: LayoutRect,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct EditLayout {
    title: LayoutRect,
    name_lbl: LayoutRect,
    name: LayoutRect,
    url_lbl: LayoutRect,
    url: LayoutRect,
    models_url_lbl: LayoutRect,
    models_url: LayoutRect,
    auth_lbl: LayoutRect,
    auth: LayoutRect,
    key_lbl: LayoutRect,
    key: LayoutRect,
    key_hint: LayoutRect,
    btn_copy_key: LayoutRect,
    models_lbl: LayoutRect,
    models: LayoutRect,
    btn_fetch_models: LayoutRect,
    fetch_status: LayoutRect,
    error: LayoutRect,
    note: LayoutRect,
    btn_save: LayoutRect,
    btn_edit_cancel: LayoutRect,
}

/// 逻辑像素布局（96 DPI 基准）。基准尺寸下与历史固定坐标逐项相同；窗口放大时
/// 右侧按钮/底部状态保持边距，供应商/模型/详情三列及所有输入区、列表按增量伸展。
fn main_layout(w: i32, h: i32) -> MainLayout {
    let ew = w - BASE_CLIENT_W;
    let eh = h - BASE_CLIENT_H;
    let c1_extra = ew * 3 / 10;
    let c2_extra = ew * 3 / 10;
    let c3_extra = ew - c1_extra - c2_extra;
    let c1_w = 310 + c1_extra;
    let c2_w = 310 + c2_extra;
    let c3_w = 376 + c3_extra;
    let c2_x = 342 + c1_extra;
    let c3_x = 664 + c1_extra + c2_extra;
    let list_h = 206 + eh;
    let actions_y = 530 + eh;
    let guard_y = 574 + eh;
    let last_y = 596 + eh;
    let check_y = 618 + eh;
    let status_y = 640 + eh;
    let content_w = 1020 + ew;
    MainLayout {
        title: lr(20, 12, 600, 30),
        refresh: lr(900 + ew, 14, 140, 30),
        sec_config: lr(20, 52, 400, 22),
        summary: lr(20, 78, content_w, 184),
        sec_supplier: lr(20, 268, 400, 22),
        lbl_prov: lr(20, 294, 300, 18),
        lbl_model: lr(c2_x, 294, 300, 18),
        prov_list: lr(20, 314, c1_w, list_h),
        model_list: lr(c2_x, 314, c2_w, list_h),
        details: lr(c3_x, 314, c3_w, list_h),
        btn_add: lr(20, actions_y, 100, 32),
        btn_edit: lr(126, actions_y, 70, 32),
        btn_delete: lr(202, actions_y, 70, 32),
        btn_test: lr(288, actions_y, 120, 32),
        btn_cancel_check: lr(414, actions_y, 92, 32),
        btn_apply: lr(514, actions_y, 200, 32),
        btn_undo: lr(720, actions_y, 120, 32),
        lbl_guard: lr(20, guard_y, content_w, 20),
        lbl_last: lr(20, last_y, content_w, 20),
        lbl_check: lr(20, check_y, content_w, 20),
        lbl_status: lr(20, status_y, content_w, 48),
    }
}

/// 编辑页布局。高度增量只给模型输入框和拉取状态区，底部错误/说明/保存按钮贴底；
/// 宽度增量给各输入区，右侧提示、拉取按钮与状态区随中部列同步右移。
fn edit_layout(w: i32, h: i32) -> EditLayout {
    let ew = w - BASE_CLIENT_W;
    let eh = h - BASE_CLIENT_H;
    let bottom = 580 + eh;
    let note_y = 606 + eh;
    let buttons_y = 638 + eh;
    let field_h = 190 + eh;
    let side_h = 148 + eh;
    let right_x = 680 + ew;
    EditLayout {
        title: lr(20, 10, 1000 + ew, 38),
        name_lbl: lr(20, 60, 400, 20),
        name: lr(20, 82, 520 + ew, 26),
        url_lbl: lr(20, 116, 800, 20),
        url: lr(20, 138, 800 + ew, 26),
        models_url_lbl: lr(20, 172, 1020 + ew, 20),
        models_url: lr(20, 194, 800 + ew, 26),
        auth_lbl: lr(20, 234, 300, 20),
        // COMBOBOX 窗口高度包含展开后的下拉列表，必须保留历史 180 而不是可见 26。
        auth: lr(20, 256, 320 + ew, 180),
        key_lbl: lr(20, 302, 310, 20),
        key: lr(20, 324, 520 + ew, 26),
        key_hint: lr(548 + ew, 316, 472, 38),
        btn_copy_key: lr(340, 292, 120, 28),
        models_lbl: lr(20, 360, 500, 20),
        models: lr(20, 382, 640 + ew, field_h),
        btn_fetch_models: lr(right_x, 380, 160, 34),
        fetch_status: lr(right_x, 424, 364, side_h),
        error: lr(20, bottom, 1020 + ew, 22),
        note: lr(20, note_y, 1020 + ew, 20),
        btn_save: lr(20, buttons_y, 130, 34),
        btn_edit_cancel: lr(160, buttons_y, 90, 34),
    }
}

fn parse_models_text(text: &str) -> Vec<String> {
    text.split(['\n', '\r'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn tone_for_check(status: KeyCheckStatus) -> Tone {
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

// ---------------------------------------------------------------------------
// GDI 资源
// ---------------------------------------------------------------------------

unsafe fn make_font(px: i32, weight: u32) -> HFONT {
    let face: Vec<u16> = "Microsoft YaHei UI\0".encode_utf16().collect();
    CreateFontW(
        -px,
        0,
        0,
        0,
        weight as i32,
        0,
        0,
        0,
        1,  // DEFAULT_CHARSET
        0,  // OUT_DEFAULT_PRECIS
        0,  // CLIP_DEFAULT_PRECIS
        5,  // CLEARTYPE_QUALITY
        0,  // DEFAULT_PITCH | FF_DONTCARE
        face.as_ptr(),
    )
}

unsafe fn gdi_init(state: &mut UiState) {
    let s = state.scale;
    state.font_ui = make_font(scv(s, 16), 400);
    state.font_title = make_font(scv(s, 26), 700);
    // 编辑页标题含动态供应商名，并且离下方表单更近：比首页标题小一号、留足行高，
    // 避免 26px 粗体在 30px 高的静态控件里看起来顶格、下缘被裁切。
    state.font_edit_title = make_font(scv(s, 22), 700);
    state.font_section = make_font(scv(s, 18), 700);
    state.bg_brush = CreateSolidBrush(rgb(246, 247, 249));
    state.white_brush = CreateSolidBrush(rgb(255, 255, 255));
}

unsafe fn gdi_cleanup(state: &mut UiState) {
    if !state.font_ui.is_null() {
        DeleteObject(state.font_ui);
        state.font_ui = null_mut();
    }
    if !state.font_title.is_null() {
        DeleteObject(state.font_title);
        state.font_title = null_mut();
    }
    if !state.font_edit_title.is_null() {
        DeleteObject(state.font_edit_title);
        state.font_edit_title = null_mut();
    }
    if !state.font_section.is_null() {
        DeleteObject(state.font_section);
        state.font_section = null_mut();
    }
    if !state.bg_brush.is_null() {
        DeleteObject(state.bg_brush);
        state.bg_brush = null_mut();
    }
    if !state.white_brush.is_null() {
        DeleteObject(state.white_brush);
        state.white_brush = null_mut();
    }
}

// ---------------------------------------------------------------------------
// 创建控件
// ---------------------------------------------------------------------------

unsafe fn create_child(
    parent: HWND,
    ex: u32,
    class: &str,
    text: &str,
    style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: usize,
) -> HWND {
    let c = to_wide(class);
    let t = to_wide(text);
    CreateWindowExW(
        ex,
        c.as_ptr(),
        t.as_ptr(),
        style,
        x,
        y,
        w,
        h,
        parent,
        id as *mut c_void,
        GetModuleHandleW(ptr::null()),
        ptr::null(),
    )
}

#[allow(clippy::too_many_arguments)]
unsafe fn add_ctl(
    state: &mut UiState,
    is_main: bool,
    ex: u32,
    class: &str,
    text: &str,
    style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: usize,
    font: HFONT,
) -> HWND {
    let s = state.scale;
    let hh = create_child(
        state.hwnd,
        ex,
        class,
        text,
        style,
        scv(s, x),
        scv(s, y),
        scv(s, w),
        scv(s, h),
        id,
    );
    if !font.is_null() && !hh.is_null() {
        SendMessageW(hh, WM_SETFONT, font as usize, 1);
    }
    if is_main {
        state.main_ctl.push(hh);
    } else {
        state.edit_ctl.push(hh);
    }
    hh
}

unsafe fn build_controls(state: &mut UiState) {
    let f_ui = state.font_ui;
    let f_title = state.font_title;
    let f_edit_title = state.font_edit_title;
    let f_sec = state.font_section;

    // ---------------- 主页面 ----------------
    state.h_title = add_ctl(
        state, true, 0, "STATIC", "Claude 模型切换器",
        WS_CHILD | WS_VISIBLE | SS_NOPREFIX, 20, 12, 600, 30, 0, f_title,
    );
    state.h_btn_refresh = add_ctl(
        state, true, 0, "BUTTON", "刷新（重新检测）",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        900, 14, 140, 30, ID_BTN_REFRESH, f_ui,
    );
    state.h_sec_config = add_ctl(
        state, true, 0, "STATIC", "① 当前 Claude 配置",
        WS_CHILD | WS_VISIBLE | SS_NOPREFIX, 20, 52, 400, 22, 0, f_sec,
    );
    state.h_summary = add_ctl(
        state, true, WS_EX_CLIENTEDGE, "EDIT", "",
        WS_CHILD | WS_VISIBLE | WS_VSCROLL
            | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32,
        20, 78, 1020, 184, 0, f_ui,
    );
    state.h_sec_supplier = add_ctl(
        state, true, 0, "STATIC", "② 供应商与模型",
        WS_CHILD | WS_VISIBLE | SS_NOPREFIX, 20, 268, 400, 22, 0, f_sec,
    );
    state.h_lbl_prov = add_ctl(
        state, true, 0, "STATIC", "供应商列表",
        WS_CHILD | WS_VISIBLE | SS_NOPREFIX, 20, 294, 300, 18, 0, f_ui,
    );
    state.h_lbl_model = add_ctl(
        state, true, 0, "STATIC", "模型列表（所选供应商）",
        WS_CHILD | WS_VISIBLE | SS_NOPREFIX, 342, 294, 300, 18, 0, f_ui,
    );
    state.h_prov_list = add_ctl(
        state, true, WS_EX_CLIENTEDGE, "LISTBOX", "",
        WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_TABSTOP
            | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32,
        20, 314, 310, 206, ID_PROV_LIST, f_ui,
    );
    state.h_model_list = add_ctl(
        state, true, WS_EX_CLIENTEDGE, "LISTBOX", "",
        WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_TABSTOP
            | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32,
        342, 314, 310, 206, ID_MODEL_LIST, f_ui,
    );
    state.h_details = add_ctl(
        state, true, WS_EX_CLIENTEDGE, "EDIT", "",
        WS_CHILD | WS_VISIBLE | WS_VSCROLL
            | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32,
        664, 314, 376, 206, 0, f_ui,
    );

    state.h_btn_add = add_ctl(
        state, true, 0, "BUTTON", "新增供应商",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        20, 530, 100, 32, ID_BTN_ADD, f_ui,
    );
    state.h_btn_edit = add_ctl(
        state, true, 0, "BUTTON", "编辑",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        126, 530, 70, 32, ID_BTN_EDIT, f_ui,
    );
    state.h_btn_delete = add_ctl(
        state, true, 0, "BUTTON", "删除",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        202, 530, 70, 32, ID_BTN_DELETE, f_ui,
    );
    state.h_btn_test = add_ctl(
        state, true, 0, "BUTTON", "测试所选 Key",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        288, 530, 120, 32, ID_BTN_TEST, f_ui,
    );
    state.h_btn_cancel_check = add_ctl(
        state, true, 0, "BUTTON", "取消检测",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        414, 530, 92, 32, ID_BTN_CANCEL_CHECK, f_ui,
    );
    state.h_btn_apply = add_ctl(
        state, true, 0, "BUTTON", "应用所选模型到 Claude",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        514, 530, 200, 32, ID_BTN_APPLY, f_ui,
    );
    state.h_btn_undo = add_ctl(
        state, true, 0, "BUTTON", "撤销上次切换",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        720, 530, 120, 32, ID_BTN_UNDO, f_ui,
    );

    state.h_lbl_guard = add_ctl(
        state, true, 0, "STATIC", "运行中 Claude 会话：—",
        WS_CHILD | WS_VISIBLE | SS_NOPREFIX, 20, 574, 1020, 20, 0, f_ui,
    );
    state.h_lbl_last = add_ctl(
        state, true, 0, "STATIC", "上次切换：—",
        WS_CHILD | WS_VISIBLE | SS_NOPREFIX, 20, 596, 1020, 20, 0, f_ui,
    );
    state.h_lbl_check = add_ctl(
        state, true, 0, "STATIC", "Key 检测：尚未检测。",
        WS_CHILD | WS_VISIBLE | SS_NOPREFIX, 20, 618, 1020, 20, 0, f_ui,
    );
    state.h_lbl_status = add_ctl(
        state, true, 0, "STATIC", "就绪。",
        WS_CHILD | WS_VISIBLE | SS_NOPREFIX, 20, 640, 1020, 48, 0, f_ui,
    );

    // ---------------- 编辑页面（初始隐藏） ----------------
    let hidden = WS_CHILD;
    state.h_edit_title = add_ctl(
        state, false, 0, "STATIC", "新增供应商",
        hidden | SS_NOPREFIX, 20, 10, 1000, 38, 0, f_edit_title,
    );
    state.h_edit_name_lbl = add_ctl(
        state, false, 0, "STATIC", "供应商名称",
        hidden | SS_NOPREFIX, 20, 60, 400, 20, 0, f_ui,
    );
    state.h_edit_name = add_ctl(
        state, false, WS_EX_CLIENTEDGE, "EDIT", "",
        hidden | WS_TABSTOP | ES_AUTOHSCROLL as u32,
        20, 82, 520, 26, ID_EDIT_NAME, f_ui,
    );
    state.h_edit_url_lbl = add_ctl(
        state, false, 0, "STATIC", "Base URL（勿以 /v1 结尾；Claude Code 会追加 /v1/messages）",
        hidden | SS_NOPREFIX, 20, 116, 800, 20, 0, f_ui,
    );
    state.h_edit_url = add_ctl(
        state, false, WS_EX_CLIENTEDGE, "EDIT", "",
        hidden | WS_TABSTOP | ES_AUTOHSCROLL as u32,
        20, 138, 800, 26, ID_EDIT_URL, f_ui,
    );
    state.h_edit_models_url_lbl = add_ctl(
        state, false, 0, "STATIC",
        "模型列表地址（OpenAI 兼容，可选；如 https://api.minimax.cn/v1 或完整 /v1/models，留空则用上方 Base URL）",
        hidden | SS_NOPREFIX, 20, 172, 1020, 20, 0, f_ui,
    );
    state.h_edit_models_url = add_ctl(
        state, false, WS_EX_CLIENTEDGE, "EDIT", "",
        hidden | WS_TABSTOP | ES_AUTOHSCROLL as u32,
        20, 194, 800, 26, ID_EDIT_MODELS_URL, f_ui,
    );
    state.h_edit_auth_lbl = add_ctl(
        state, false, 0, "STATIC", "认证方式",
        hidden | SS_NOPREFIX, 20, 234, 300, 20, 0, f_ui,
    );
    state.h_edit_auth = add_ctl(
        state, false, 0, "COMBOBOX", "",
        hidden | WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32,
        20, 256, 320, 180, ID_EDIT_AUTH, f_ui,
    );
    state.h_edit_key_lbl = add_ctl(
        state, false, 0, "STATIC", "API Key（密码框，输入不显示明文）",
        hidden | SS_NOPREFIX, 20, 302, 310, 20, 0, f_ui,
    );
    state.h_edit_key = add_ctl(
        state, false, WS_EX_CLIENTEDGE, "EDIT", "",
        hidden | WS_TABSTOP | (ES_PASSWORD | ES_AUTOHSCROLL) as u32,
        20, 324, 520, 26, ID_EDIT_KEY, f_ui,
    );
    state.h_edit_key_hint = add_ctl(
        state, false, 0, "STATIC", "",
        hidden | SS_NOPREFIX, 548, 316, 472, 38, 0, f_ui,
    );
    state.h_btn_copy_key = add_ctl(
        state, false, 0, "BUTTON", "复制 Key",
        hidden | WS_TABSTOP | BS_PUSHBUTTON as u32,
        340, 292, 120, 28, ID_BTN_COPY_KEY, f_ui,
    );
    state.h_edit_models_lbl = add_ctl(
        state, false, 0, "STATIC", "模型 ID（每行一个；第一行为默认选择）",
        hidden | SS_NOPREFIX, 20, 360, 500, 20, 0, f_ui,
    );
    state.h_edit_models = add_ctl(
        state, false, WS_EX_CLIENTEDGE, "EDIT", "",
        hidden | WS_TABSTOP | WS_VSCROLL
            | (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32,
        20, 382, 640, 190, ID_EDIT_MODELS, f_ui,
    );
    state.h_btn_fetch_models = add_ctl(
        state, false, 0, "BUTTON", "拉取模型列表",
        hidden | WS_TABSTOP | BS_PUSHBUTTON as u32,
        680, 380, 160, 34, ID_BTN_FETCH_MODELS, f_ui,
    );
    state.h_edit_fetch_status = add_ctl(
        state, false, 0, "STATIC", "",
        hidden | SS_NOPREFIX, 680, 424, 364, 148, 0, f_ui,
    );
    state.h_edit_error = add_ctl(
        state, false, 0, "STATIC", "",
        hidden | SS_NOPREFIX, 20, 580, 1020, 22, 0, f_ui,
    );
    state.h_edit_note = add_ctl(
        state, false, 0, "STATIC", "拉取结果只填入当前编辑框；保存只会更新本工具的供应商库，不会修改 Claude 配置。",
        hidden | SS_NOPREFIX, 20, 606, 1020, 20, 0, f_ui,
    );
    state.h_btn_save = add_ctl(
        state, false, 0, "BUTTON", "保存供应商",
        hidden | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        20, 638, 130, 34, ID_BTN_SAVE, f_ui,
    );
    state.h_btn_edit_cancel = add_ctl(
        state, false, 0, "BUTTON", "取消",
        hidden | WS_TABSTOP | BS_PUSHBUTTON as u32,
        160, 638, 90, 34, ID_BTN_EDIT_CANCEL, f_ui,
    );

    // 认证方式下拉：0 = Bearer，1 = ApiKey
    let a0 = to_wide(AuthMode::Bearer.label());
    let a1 = to_wide(AuthMode::ApiKey.label());
    SendMessageW(state.h_edit_auth, CB_ADDSTRING, 0, a0.as_ptr() as isize);
    SendMessageW(state.h_edit_auth, CB_ADDSTRING, 0, a1.as_ptr() as isize);
    SendMessageW(state.h_edit_auth, CB_SETCURSEL, 0, 0);

    // Tab 顺序（我们在消息循环里自己处理 WM_KEYDOWN VK_TAB）
    state.tab_main = vec![
        state.h_prov_list,
        state.h_model_list,
        state.h_btn_refresh,
        state.h_btn_add,
        state.h_btn_edit,
        state.h_btn_delete,
        state.h_btn_test,
        state.h_btn_cancel_check,
        state.h_btn_apply,
        state.h_btn_undo,
    ];
    state.tab_edit = vec![
        state.h_edit_name,
        state.h_edit_url,
        state.h_edit_models_url,
        state.h_edit_auth,
        state.h_edit_key,
        state.h_btn_copy_key,
        state.h_edit_models,
        state.h_btn_fetch_models,
        state.h_btn_save,
        state.h_btn_edit_cancel,
    ];

    let default_password_char =
        SendMessageW(state.h_edit_key, EM_GETPASSWORDCHAR, 0, 0) as usize;
    state.key_password_char = if default_password_char == 0 {
        '*' as usize
    } else {
        default_password_char
    };
    layout_controls(state, BASE_CLIENT_W, BASE_CLIENT_H);
}

// ---------------------------------------------------------------------------
// 刷新 / 渲染
// ---------------------------------------------------------------------------

fn set_status(state: &mut UiState, tone: Tone, text: &str) {
    state.status_tone = tone;
    set_text(state.h_lbl_status, text);
    unsafe {
        InvalidateRect(state.h_lbl_status, ptr::null(), 1);
    }
}

fn set_fetch_status(state: &mut UiState, tone: Tone, text: &str) {
    state.fetch_tone = tone;
    set_text(state.h_edit_fetch_status, text);
    unsafe {
        InvalidateRect(state.h_edit_fetch_status, ptr::null(), 1);
    }
}

fn render_check_label(state: &mut UiState) {
    let (text, tone) = if let Some(inf) = state.check.as_ref() {
        if inf.cancel.load(Ordering::Relaxed) {
            ("Key 检测：正在取消…".to_string(), Tone::Info)
        } else {
            (
                format!(
                    "Key 检测：检测中…（发送 hi，超时 15 秒）— {} / {}",
                    inf.provider_name, inf.model
                ),
                Tone::Info,
            )
        }
    } else if let Some(c) = state.last_check.as_ref() {
        let is_current = state.selected_provider == Some(c.provider_id)
            && state.selected_model.as_deref() == Some(c.model.as_str());
        let prefix = if is_current {
            "Key 检测："
        } else {
            "上次检测（非当前选择）："
        };
        (
            format!("{}{}（{} / {}）", prefix, c.summary, c.provider_name, c.model),
            tone_for_check(c.status),
        )
    } else {
        (
            "Key 检测：尚未检测。选择供应商与模型后点击“测试所选 Key”。".to_string(),
            Tone::Neutral,
        )
    };
    state.check_tone = tone;
    set_text(state.h_lbl_check, &text);
    unsafe {
        InvalidateRect(state.h_lbl_check, ptr::null(), 1);
    }
}

fn refresh_guard(state: &mut UiState) {
    let rep = guard::find_running_claude();
    let (text, tone) = guard_status_line(&rep);
    state.guard_tone = tone;
    set_text(state.h_lbl_guard, &text);
    unsafe {
        InvalidateRect(state.h_lbl_guard, ptr::null(), 1);
    }
}

/// 主界面会话状态行：必须把「空闲但进程仍在」与「回复中」「无法确认」区分开。
fn guard_status_line(rep: &guard::GuardReport) -> (String, Tone) {
    use guard::SessionActivity;
    match rep.activity {
        SessionActivity::Idle if rep.processes.is_empty() => (
            String::from("运行中 Claude 会话：空闲（未检测到正在运行的 Claude 会话）"),
            Tone::Success,
        ),
        SessionActivity::Idle => {
            let mut pids: Vec<u32> = rep.processes.iter().map(|process| process.pid).collect();
            pids.sort_unstable();
            pids.dedup();
            let pids = pids
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join("、");
            (
                format!(
                    "运行中 Claude 会话：空闲（{} 个会话均未在回复，PID {}）；可切换或撤销。",
                    rep.processes.len(),
                    pids
                ),
                Tone::Success,
            )
        }
        SessionActivity::Busy => {
            let mut pids: Vec<u32> = rep
                .sessions
                .iter()
                .filter(|session| session.activity == SessionActivity::Busy)
                .map(|session| session.pid)
                .collect();
            if pids.is_empty() {
                pids = rep.processes.iter().map(|process| process.pid).collect();
            }
            pids.sort_unstable();
            pids.dedup();
            let pids = pids
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join("、");
            (
                format!(
                    "运行中 Claude 会话：正在回复/忙碌中（PID {pids}）；请等当前回复结束后再切换或撤销。"
                ),
                Tone::Error,
            )
        }
        SessionActivity::Unknown => {
            let detail = if rep.warnings.is_empty() {
                "进程或会话状态不可信".to_string()
            } else {
                rep.warnings.join("；")
            };
            (
                format!("运行中 Claude 会话：无法确认是否空闲（{detail}）；切换与撤销会被拒绝。"),
                Tone::Warning,
            )
        }
    }
}

fn render_last_record(state: &mut UiState) {
    let text = match state.service.last_record() {
        Some(r) => format!(
            "上次切换：{} / {}（{}）",
            r.provider_name, r.model, r.created_at
        ),
        None => "上次切换：无（没有可撤销的切换）".to_string(),
    };
    set_text(state.h_lbl_last, &text);
}

fn update_details(state: &mut UiState) {
    let text = match state.selected_provider.and_then(|id| state.service.provider(id)) {
        Some(p) => build_provider_details(p),
        None => "未选择供应商。\n可点击“新增供应商”创建第一个供应商。".to_string(),
    };
    set_text(state.h_details, &text);
}

fn rebuild_model_list(state: &mut UiState) {
    let list = state.h_model_list;
    unsafe {
        SendMessageW(list, LB_RESETCONTENT, 0, 0);
    }
    let models: Vec<String> = match state
        .selected_provider
        .and_then(|id| state.service.provider(id))
    {
        Some(p) => p.models.clone(),
        None => Vec::new(),
    };
    if models.is_empty() {
        state.selected_model = None;
        return;
    }
    let prev = state.selected_model.clone();
    let mut pick = 0usize;
    for (i, m) in models.iter().enumerate() {
        let w = to_wide(m);
        unsafe {
            SendMessageW(list, LB_ADDSTRING, 0, w.as_ptr() as isize);
        }
        if prev.as_deref() == Some(&m[..]) {
            pick = i;
        }
    }
    unsafe {
        SendMessageW(list, LB_SETCURSEL, pick, 0);
    }
    state.selected_model = Some(models[pick].clone());
}

fn rebuild_provider_list(state: &mut UiState) {
    let list = state.h_prov_list;
    let prev = state.selected_provider;
    unsafe {
        SendMessageW(list, LB_RESETCONTENT, 0, 0);
    }
    let snapshot: Vec<(u64, String, usize)> = visible_providers(state.service.providers())
        .into_iter()
        .map(|p| (p.id, p.name.clone(), p.models.len()))
        .collect();
    let mut pick: i32 = -1;
    for (i, (id, name, count)) in snapshot.iter().enumerate() {
        let label = format!("{}（{} 个模型）", name, count);
        let w = to_wide(&label);
        unsafe {
            SendMessageW(list, LB_ADDSTRING, 0, w.as_ptr() as isize);
            SendMessageW(list, LB_SETITEMDATA, i, *id as isize);
        }
        if prev == Some(*id) {
            pick = i as i32;
        }
    }
    if pick < 0 && !snapshot.is_empty() {
        pick = 0;
    }
    if pick >= 0 {
        unsafe {
            SendMessageW(list, LB_SETCURSEL, pick as usize, 0);
        }
        state.selected_provider = Some(snapshot[pick as usize].0);
    } else {
        state.selected_provider = None;
    }
    rebuild_model_list(state);
    update_details(state);
    render_check_label(state);
}

/// 读取供应商列表当前选中的条目并刷新依赖它的模型列表/详情/按钮状态。
/// 返回是否确实选中了一个供应商。
fn select_provider_from_control(state: &mut UiState) -> bool {
    let idx = unsafe { SendMessageW(state.h_prov_list, LB_GETCURSEL, 0, 0) };
    if idx >= 0 {
        let data = unsafe { SendMessageW(state.h_prov_list, LB_GETITEMDATA, idx as usize, 0) };
        state.selected_provider = Some(data as u64);
    } else {
        state.selected_provider = None;
    }
    state.selected_model = None;
    rebuild_model_list(state);
    update_details(state);
    render_check_label(state);
    update_control_states(state);
    idx >= 0
}

/// 只有供应商列表的“双击”通知才进入编辑；单击选择、检测/拉取进行中都不打开。
fn provider_double_click_opens_editor(notification: u32, checking: bool, fetching: bool) -> bool {
    notification == LBN_DBLCLK && !checking && !fetching
}

fn update_control_states(state: &mut UiState) {
    let checking = state.check.is_some();
    let fetching = state.fetch.is_some();
    let has_provider = state.selected_provider.is_some();
    let has_model = state
        .selected_model
        .as_deref()
        .map(|m| !m.is_empty())
        .unwrap_or(false);
    let has_last = state.service.last_record().is_some();

    let set = |h: HWND, on: bool| {
        if !h.is_null() {
            unsafe {
                EnableWindow(h, i32::from(on));
            }
        }
    };
    set(state.h_btn_add, !checking);
    set(state.h_btn_edit, !checking && has_provider);
    set(state.h_btn_delete, !checking && has_provider);
    set(state.h_btn_test, !checking && has_provider && has_model);
    set(state.h_btn_cancel_check, checking);
    set(state.h_btn_apply, !checking && has_provider && has_model);
    set(state.h_btn_undo, !checking && has_last);
    set(state.h_btn_refresh, !checking);
    set(state.h_prov_list, !checking);
    set(state.h_model_list, !checking);
    set(state.h_edit_name, !checking && !fetching);
    set(state.h_edit_url, !checking && !fetching);
    set(state.h_edit_models_url, !checking && !fetching);
    set(state.h_edit_auth, !checking && !fetching);
    set(state.h_edit_key, !checking && !fetching);
    set(state.h_edit_models, !checking && !fetching);
    set(
        state.h_btn_fetch_models,
        !checking && state.page == PAGE_EDIT,
    );
    let can_copy = !checking && state.page == PAGE_EDIT && state.editing_id.is_some();
    set(state.h_btn_copy_key, can_copy);
    unsafe {
        ShowWindow(
            state.h_btn_copy_key,
            if can_copy { SW_SHOW } else { SW_HIDE },
        );
    }
    set(state.h_btn_save, !checking && !fetching);
    set(state.h_btn_edit_cancel, !checking && !fetching);
}

/// 重新读取 Claude 配置 + 供应商列表 + 上次记录 + guard 状态。
fn refresh_view(state: &mut UiState) {
    let insp = state.service.inspect_claude();
    let summary = build_config_summary(&insp, state.service.pending());
    set_text(state.h_summary, &summary);
    rebuild_provider_list(state);
    render_last_record(state);
    refresh_guard(state);
    render_check_label(state);
    update_control_states(state);
}

// ---------------------------------------------------------------------------
// 页面切换 / Tab
// ---------------------------------------------------------------------------

fn show_page(state: &mut UiState, page: u8) {
    state.page = page;
    state.suppress_key_mask_focus = true;
    if page == PAGE_EDIT {
        for h in state.main_ctl.iter() {
            unsafe {
                ShowWindow(*h, SW_HIDE);
            }
        }
        for h in state.edit_ctl.iter() {
            unsafe {
                ShowWindow(*h, SW_SHOW);
            }
        }
    } else {
        for h in state.edit_ctl.iter() {
            unsafe {
                ShowWindow(*h, SW_HIDE);
            }
        }
        for h in state.main_ctl.iter() {
            unsafe {
                ShowWindow(*h, SW_SHOW);
            }
        }
    }
    update_control_states(state);
    // 在显示/启用状态稳定后再设置初始焦点，避免被批量 ShowWindow 抢走。
    unsafe {
        SetFocus(if page == PAGE_EDIT {
            state.h_edit_name
        } else {
            state.h_prov_list
        });
    }
    state.suppress_key_mask_focus = false;
}

fn do_tab(state: &mut UiState) {
    let shift = unsafe { (GetKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0 };
    let page = state.page;
    let order: &Vec<HWND> = if page == PAGE_EDIT {
        &state.tab_edit
    } else {
        &state.tab_main
    };
    if order.is_empty() {
        return;
    }
    let cur = unsafe { GetFocus() };
    let mut idx = order.iter().position(|h| *h == cur);
    // 复制按钮仅编辑已有供应商时可用；按 Tab 时跳过隐藏或禁用的控件。
    for _ in 0..order.len() {
        idx = if shift {
            match idx {
                Some(0) | None => Some(order.len() - 1),
                Some(i) => Some(i - 1),
            }
        } else {
            match idx {
                Some(i) => Some((i + 1) % order.len()),
                None => Some(0),
            }
        };
        let Some(i) = idx else { break };
        let candidate = order[i];
        let usable = unsafe {
            IsWindowVisible(candidate) != 0 && IsWindowEnabled(candidate) != 0
        };
        if usable {
            unsafe {
                SetFocus(candidate);
            }
            return;
        }
    }
}

/// 恢复真实密码输入模式并清空 Key 框。任何离开编辑页或重新打开供应商的路径
/// 都必须经过这里，避免掩码文案残留在真实输入框里。
fn reset_key_input(state: &mut UiState) {
    state.key_is_masked = false;
    unsafe {
        SendMessageW(
            state.h_edit_key,
            EM_SETPASSWORDCHAR,
            state.key_password_char,
            0,
        );
    }
    set_text(state.h_edit_key, "");
}

/// 已有供应商的 Key 只在用户点进输入框前以“掩码字符串 + 明文样式”展示。
/// 显示内容来自 `Provider::masked_key()`，真实 Key 从不为展示而写入控件。
fn show_masked_existing_key(state: &mut UiState, masked: &str) {
    state.key_is_masked = true;
    unsafe {
        SendMessageW(state.h_edit_key, EM_SETPASSWORDCHAR, 0, 0);
    }
    set_text(state.h_edit_key, masked);
}

/// 用户第一次点击/Tab 聚焦 Key 框时清掉掩码，恢复密码字符与真实输入态；
/// 此时并不动供应商库里的旧 Key。只有之后保存时输入了非空内容才会替换。
fn key_mask_should_clear_on_focus(key_is_masked: bool, suppress_programmatic_focus: bool) -> bool {
    key_is_masked && !suppress_programmatic_focus
}

fn clear_key_mask_on_focus(state: &mut UiState) {
    if !key_mask_should_clear_on_focus(state.key_is_masked, state.suppress_key_mask_focus) {
        return;
    }
    state.key_is_masked = false;
    set_text(state.h_edit_key, "");
    unsafe {
        SendMessageW(
            state.h_edit_key,
            EM_SETPASSWORDCHAR,
            state.key_password_char,
            0,
        );
    }
}

fn clear_editor_fields(state: &mut UiState) {
    set_text(state.h_edit_name, "");
    set_text(state.h_edit_url, "");
    set_text(state.h_edit_models_url, "");
    reset_key_input(state);
    set_text(state.h_edit_models, "");
    set_text(state.h_edit_key_hint, "");
    set_text(state.h_edit_error, "");
    set_text(state.h_btn_fetch_models, "拉取模型列表");
    set_text(state.h_btn_copy_key, "复制 Key");
    unsafe {
        KillTimer(state.hwnd, TIMER_COPY_ID);
    }
    set_fetch_status(state, Tone::Neutral, "");
    unsafe {
        SendMessageW(state.h_edit_auth, CB_SETCURSEL, 0, 0);
    }
}

fn leave_editor(state: &mut UiState) {
    if state.fetch.is_some() {
        return;
    }
    clear_editor_fields(state);
    state.editing_id = None;
    show_page(state, PAGE_MAIN);
}

fn open_editor_new(state: &mut UiState) {
    clear_editor_fields(state);
    state.editing_id = None;
    set_text(state.h_edit_title, "新增供应商");
    set_text(state.h_edit_key_hint, EDIT_KEY_HINT_NEW);
    show_page(state, PAGE_EDIT);
}

fn open_editor_existing(state: &mut UiState) {
    let Some(id) = state.selected_provider else {
        return;
    };
    let Some(p) = state.service.provider(id) else {
        return;
    };
    let name = p.name.clone();
    let url = p.base_url.clone();
    let models_url = p.models_url.clone().unwrap_or_default();
    let auth_idx: usize = match p.auth {
        AuthMode::Bearer => 0,
        AuthMode::ApiKey => 1,
    };
    let masked = p.masked_key();
    let models = p.models.join("\r\n");
    clear_editor_fields(state);
    state.editing_id = Some(id);
    set_text(state.h_edit_title, &format!("编辑供应商：{}", name));
    set_text(state.h_edit_name, &name);
    set_text(state.h_edit_url, &url);
    set_text(state.h_edit_models_url, &models_url);
    set_text(state.h_edit_models, &models);
    set_text(state.h_edit_key_hint, EDIT_KEY_HINT_EXISTING);
    show_masked_existing_key(state, &masked);
    unsafe {
        SendMessageW(state.h_edit_auth, CB_SETCURSEL, auth_idx, 0);
    }
    show_page(state, PAGE_EDIT);
}

// ---------------------------------------------------------------------------
// 操作
// ---------------------------------------------------------------------------

fn on_refresh_clicked(state: &mut UiState) {
    refresh_view(state);
    set_status(state, Tone::Info, "已刷新：重新读取 Claude 配置、供应商库与运行中会话状态。");
}

fn on_add_clicked(state: &mut UiState) {
    if state.check.is_some() || state.fetch.is_some() {
        return;
    }
    open_editor_new(state);
}

fn on_edit_clicked(state: &mut UiState) {
    if state.check.is_some() || state.fetch.is_some() {
        return;
    }
    open_editor_existing(state);
}

/// 复制的是供应商库中「已保存」的 Key，而不是输入框中尚未保存的内容。
fn on_copy_key_clicked(state: &mut UiState) {
    if state.check.is_some() {
        return;
    }
    let Some(id) = state.editing_id else {
        set_text(state.h_edit_error, "请先保存供应商，再复制已保存的 Key。");
        return;
    };
    let Some(provider) = state.service.provider(id) else {
        set_text(state.h_edit_error, "该供应商已不存在，无法复制 Key。");
        update_control_states(state);
        return;
    };
    // 临时副本用后清零；写剪贴板失败也只显示固定错误文案，绝不回显 Key。
    let saved_key = Zeroizing::new(provider.api_key.clone());
    match clipboard::copy_secret_text(state.hwnd, &saved_key) {
        Ok(()) => {
            set_text(state.h_edit_error, "");
            set_text(state.h_btn_copy_key, "已复制");
            unsafe {
                SetTimer(state.hwnd, TIMER_COPY_ID, 1600, None);
            }
        }
        Err(msg) => {
            set_text(state.h_edit_error, &format!("复制失败：{}", msg));
            set_text(state.h_btn_copy_key, "复制 Key");
            unsafe {
                KillTimer(state.hwnd, TIMER_COPY_ID);
            }
        }
    }
}

/// 为拉取模型列表组装临时 Provider：编辑已有供应商且 Key 输入框留空时复用已保存的 Key，
/// 输入了新 Key 则优先使用新 Key；新增供应商时必须填写 Key。结果不会直接保存。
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
        return Err("API Key / Token 不能为空，请先填写 Key。".to_string());
    };
    if api_key.trim().is_empty() {
        return Err("API Key / Token 不能为空，请先填写 Key。".to_string());
    }
    let models_url = normalize_models_list_url(&models_url)?;
    Ok(Provider {
        id: editing.map(|p| p.id).unwrap_or(0),
        name: editing
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "（未保存供应商）".to_string()),
        base_url,
        models_url,
        auth,
        api_key,
        models: Vec::new(),
    })
}

fn on_fetch_models_clicked(state: &mut UiState) {
    if state.page != PAGE_EDIT {
        return;
    }
    if state.fetch.is_some() {
        if let Some(inf) = state.fetch.as_ref() {
            inf.cancel.store(true, Ordering::SeqCst);
        }
        set_text(state.h_btn_fetch_models, "正在取消…");
        set_fetch_status(state, Tone::Info, "正在取消拉取，请稍候…");
        return;
    }

    let base_url = get_text(state.h_edit_url);
    let models_url = get_text(state.h_edit_models_url);
    let auth = match unsafe { SendMessageW(state.h_edit_auth, CB_GETCURSEL, 0, 0) } {
        1 => AuthMode::ApiKey,
        _ => AuthMode::Bearer,
    };
    let key_field_text = get_text(state.h_edit_key);
    let key_input = submitted_key_input(state.key_is_masked, &key_field_text).to_string();
    let editing_owned = match state.editing_id {
        Some(id) => match state.service.provider(id) {
            Some(p) => Some(p.clone()),
            None => {
                set_fetch_status(state, Tone::Error, "无法拉取：该供应商已不存在。");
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
            set_fetch_status(state, Tone::Error, &format!("无法拉取：{reason}"));
            return;
        }
    };

    let cancel = Arc::new(AtomicBool::new(false));
    let slot: Arc<Mutex<Option<ModelListResult>>> = Arc::new(Mutex::new(None));
    let c2 = cancel.clone();
    let s2 = slot.clone();
    let p2 = provider.clone();
    let spawned = std::thread::Builder::new()
        .name("claude-models-fetch".to_string())
        .spawn(move || {
            let res = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                netcheck::fetch_models(&p2, &c2)
            })) {
                Ok(r) => r,
                Err(_) => ModelListResult {
                    status: ModelListStatus::ProtocolError,
                    http_status: None,
                    elapsed_ms: 0,
                    summary: "拉取线程异常终止，请重试".to_string(),
                    models: Vec::new(),
                },
            };
            if let Ok(mut g) = s2.lock() {
                *g = Some(res);
            }
        });

    match spawned {
        Ok(handle) => {
            state.fetch = Some(FetchInFlight {
                cancel,
                slot,
                join: Some(handle),
            });
            set_text(state.h_btn_fetch_models, "取消拉取");
            set_fetch_status(
                state,
                Tone::Info,
                "正在拉取模型列表…（最多等待 15 秒；可点击“取消拉取”，期间输入框和保存暂时锁定）",
            );
            unsafe {
                SetTimer(state.hwnd, TIMER_FETCH_ID, 100, None);
            }
            update_control_states(state);
        }
        Err(e) => {
            set_fetch_status(state, Tone::Error, &format!("无法启动拉取线程：{e}"));
        }
    }
}

fn finish_fetch(state: &mut UiState, res: ModelListResult) {
    let Some(inf) = state.fetch.take() else {
        return;
    };
    unsafe {
        KillTimer(state.hwnd, TIMER_FETCH_ID);
    }
    if let Some(j) = inf.join {
        let _ = j.join();
    }
    set_text(state.h_btn_fetch_models, "拉取模型列表");
    match res.status {
        ModelListStatus::Success => {
            set_text(state.h_edit_models, &res.models.join("\r\n"));
            set_fetch_status(
                state,
                Tone::Success,
                &format!(
                    "{} 已替换左侧模型列表；点击“保存供应商”后才会写入供应商库。",
                    res.summary
                ),
            );
        }
        ModelListStatus::Empty => {
            set_fetch_status(
                state,
                Tone::Warning,
                &format!(
                    "{} 左侧列表未改动；可稍后重试或继续手动填写。",
                    res.summary
                ),
            );
        }
        ModelListStatus::Cancelled => {
            set_fetch_status(
                state,
                Tone::Neutral,
                &format!("{} 左侧列表未改动。", res.summary),
            );
        }
        _ => {
            set_fetch_status(
                state,
                Tone::Error,
                &format!(
                    "{} 左侧列表未改动；可修改后重试或继续手动填写。",
                    res.summary
                ),
            );
        }
    }
    update_control_states(state);
}

fn poll_fetch(state: &mut UiState) {
    let taken = match state.fetch.as_ref() {
        None => {
            unsafe {
                KillTimer(state.hwnd, TIMER_FETCH_ID);
            }
            return;
        }
        Some(inf) => match inf.slot.lock() {
            Ok(mut g) => g.take(),
            Err(_) => None,
        },
    };
    if let Some(res) = taken {
        finish_fetch(state, res);
    }
}

/// 处理删除点击。确认框必须在不持有 `&mut UiState` 时显示，因此分三段：
/// 读取待删除项 → 模态确认 → 重新借用后执行删除。
unsafe fn handle_delete_clicked(raw: *mut UiState) {
    let prepared = {
        let state = &mut *raw;
        if state.check.is_some() || state.fetch.is_some() {
            return;
        }
        let Some(id) = state.selected_provider else {
            return;
        };
        let Some(p) = state.service.provider(id) else {
            return;
        };
        let name = p.name.clone();
        let count = p.models.len();
        let prompt = format!(
            "确定要删除供应商“{}”吗？\n将同时删除它的 {} 个模型配置，且无法恢复。\n\n此操作只修改本工具的加密供应商库，不会修改 Claude 配置。",
            name, count
        );
        (state.hwnd, id, name, prompt)
    };
    let (hwnd, id, name, prompt) = prepared;
    let ret = msg_box(hwnd, &prompt, "确认删除", MB_YESNO | MB_ICONWARNING);
    if ret != IDYES {
        return;
    }
    let modal = {
        let state = &mut *raw;
        match state.service.delete_provider(id) {
            Ok(()) => {
                state.selected_provider = None;
                state.selected_model = None;
                refresh_view(state);
                set_status(state, Tone::Success, &format!("已删除供应商：{}", name));
                None
            }
            Err(e) => {
                let text = format!("删除失败：{}", e);
                set_status(state, Tone::Error, &text);
                Some(ModalRequest {
                    hwnd: state.hwnd,
                    text,
                    title: "Claude 模型切换器",
                    flags: MB_OK | MB_ICONWARNING,
                })
            }
        }
    };
    if let Some(req) = modal {
        req.show();
    }
}

fn on_editor_save(state: &mut UiState) -> Option<ModalRequest> {
    if state.fetch.is_some() {
        return None;
    }
    let name = get_text(state.h_edit_name);
    let base_url = get_text(state.h_edit_url);
    let models_url = get_text(state.h_edit_models_url);
    let auth = match unsafe { SendMessageW(state.h_edit_auth, CB_GETCURSEL, 0, 0) } {
        1 => AuthMode::ApiKey,
        _ => AuthMode::Bearer,
    };
    let key_input = get_text(state.h_edit_key);
    let models_text = get_text(state.h_edit_models);
    let models = parse_models_text(&models_text);

    let existing_key = if let Some(id) = state.editing_id {
        let Some(existing) = state.service.provider(id) else {
            let t = "保存失败：该供应商已不存在。".to_string();
            set_text(state.h_edit_error, &t);
            return None;
        };
        Some(existing.api_key.clone())
    } else {
        None
    };
    let api_key =
        resolve_saved_api_key(existing_key.as_deref(), state.key_is_masked, &key_input);

    let draft = ProviderDraft {
        name: name.clone(),
        base_url,
        models_url,
        auth,
        api_key,
        models,
    };

    let editing = state.editing_id;
    match state.service.save_provider(editing, draft) {
        Ok(saved_id) => {
            state.editing_id = None;
            state.selected_provider = Some(saved_id);
            state.selected_model = None;
            clear_editor_fields(state);
            show_page(state, PAGE_MAIN);
            refresh_view(state);
            set_status(state, Tone::Success, &format!("已保存供应商：{}", name));
            None
        }
        Err(e) => {
            let t = format!("保存失败：{}", e);
            set_text(state.h_edit_error, &t);
            Some(ModalRequest {
                hwnd: state.hwnd,
                text: t,
                title: "无法保存供应商",
                flags: MB_OK | MB_ICONWARNING,
            })
        }
    }
}

fn on_test_clicked(state: &mut UiState) {
    if state.check.is_some() {
        return;
    }
    let Some(pid) = state.selected_provider else {
        set_status(state, Tone::Warning, "请先选择供应商与模型。");
        return;
    };
    let Some(model) = state.selected_model.clone() else {
        set_status(state, Tone::Warning, "请先选择要检测的模型。");
        return;
    };
    let Some(provider) = state.service.provider(pid).cloned() else {
        set_status(state, Tone::Warning, "所选供应商不存在。");
        return;
    };
    let provider_name = provider.name.clone();

    let cancel = Arc::new(AtomicBool::new(false));
    let slot: Arc<Mutex<Option<KeyCheckResult>>> = Arc::new(Mutex::new(None));
    let c2 = cancel.clone();
    let s2 = slot.clone();
    let p2 = provider.clone();
    let m2 = model.clone();
    let spawned = std::thread::Builder::new()
        .name("claude-key-check".to_string())
        .spawn(move || {
            let res = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                netcheck::check_key(&p2, &m2, &c2)
            })) {
                Ok(r) => r,
                Err(_) => KeyCheckResult {
                    status: KeyCheckStatus::ProtocolError,
                    http_status: None,
                    elapsed_ms: 0,
                    summary: "检测线程异常终止，请重试".to_string(),
                    reply_preview: None,
                },
            };
            if let Ok(mut g) = s2.lock() {
                *g = Some(res);
            }
        });

    match spawned {
        Ok(handle) => {
            state.check = Some(CheckInFlight {
                provider_id: pid,
                provider_name,
                model,
                cancel,
                slot,
                join: Some(handle),
            });
            unsafe {
                SetTimer(state.hwnd, TIMER_CHECK_ID, 100, None);
            }
            render_check_label(state);
            update_control_states(state);
            set_status(state, Tone::Info, "Key 检测已开始（后台进行，不阻塞界面）。");
        }
        Err(e) => {
            set_status(state, Tone::Error, &format!("无法启动检测线程：{}", e));
        }
    }
}

fn finish_check(state: &mut UiState, res: KeyCheckResult) {
    let Some(inf) = state.check.take() else {
        return;
    };
    unsafe {
        KillTimer(state.hwnd, TIMER_CHECK_ID);
    }
    if let Some(j) = inf.join {
        let _ = j.join();
    }
    let status = res.status;
    let summary = res.summary.clone();
    state.last_check = Some(CheckShown {
        provider_id: inf.provider_id,
        provider_name: inf.provider_name,
        model: inf.model,
        status,
        summary,
    });
    render_check_label(state);
    update_control_states(state);
    if status == KeyCheckStatus::Cancelled {
        set_status(state, Tone::Neutral, "已取消 Key 检测。");
    }
}

fn poll_check(state: &mut UiState) {
    let taken = match state.check.as_ref() {
        None => {
            unsafe {
                KillTimer(state.hwnd, TIMER_CHECK_ID);
            }
            return;
        }
        Some(inf) => match inf.slot.lock() {
            Ok(mut g) => g.take(),
            Err(_) => None,
        },
    };
    if let Some(res) = taken {
        finish_check(state, res);
    }
}

fn on_cancel_check_clicked(state: &mut UiState) {
    if let Some(inf) = state.check.as_ref() {
        inf.cancel.store(true, Ordering::SeqCst);
        render_check_label(state);
    }
}

fn on_apply_clicked(state: &mut UiState) -> Option<ModalRequest> {
    if state.check.is_some() {
        return None;
    }
    let Some(pid) = state.selected_provider else {
        set_status(state, Tone::Warning, "请先选择供应商与模型。");
        return None;
    };
    let Some(model) = state.selected_model.clone() else {
        set_status(state, Tone::Warning, "请先选择要应用的模型。");
        return None;
    };
    let res = state.service.apply(pid, &model);
    let modal = match res {
        Ok(outcome) => {
            if outcome.already_active {
                set_status(
                    state,
                    Tone::Info,
                    "当前 Claude 配置已是该供应商 / 模型，无需切换。",
                );
            } else if let Some(rec) = &outcome.record {
                set_status(
                    state,
                    Tone::Success,
                    &format!(
                        "已切换：{} / {}。请新开 Claude 会话；运行中的旧会话不会被更改。",
                        rec.provider_name, rec.model
                    ),
                );
            } else {
                set_status(state, Tone::Info, "没有需要切换的字段。");
            }
            None
        }
        Err(e) => {
            let text = format!("切换失败：{}", e);
            set_status(state, Tone::Error, &text);
            Some(ModalRequest {
                hwnd: state.hwnd,
                text,
                title: "无法应用所选模型",
                flags: MB_OK | MB_ICONWARNING,
            })
        }
    };
    refresh_view(state);
    modal
}

fn on_undo_clicked(state: &mut UiState) -> Option<ModalRequest> {
    if state.check.is_some() {
        return None;
    }
    let modal = match state.service.undo_last() {
        Ok(rec) => {
            set_status(
                state,
                Tone::Success,
                &format!(
                    "已撤销上次切换（{} / {}）。已恢复到切换前的配置。请新开 Claude 会话。",
                    rec.provider_name, rec.model
                ),
            );
            None
        }
        Err(e) => {
            let text = format!("撤销失败：{}", e);
            set_status(state, Tone::Error, &text);
            Some(ModalRequest {
                hwnd: state.hwnd,
                text,
                title: "无法撤销上次切换",
                flags: MB_OK | MB_ICONWARNING,
            })
        }
    };
    refresh_view(state);
    modal
}

// ---------------------------------------------------------------------------
// 窗口过程
// ---------------------------------------------------------------------------

/// 处理 WM_COMMAND。每个分支只在调用处理函数期间借用 `UiState`；任何会进入
/// MessageBox 内嵌消息循环的请求都先返回 `ModalRequest`，待借用结束后再显示。
unsafe fn handle_command(raw: *mut UiState, id: usize, code: u32) {
    let modal = match id {
        ID_BTN_REFRESH if code == BN_CLICKED => {
            on_refresh_clicked(&mut *raw);
            None
        }
        ID_BTN_ADD if code == BN_CLICKED => {
            on_add_clicked(&mut *raw);
            None
        }
        ID_BTN_EDIT if code == BN_CLICKED => {
            on_edit_clicked(&mut *raw);
            None
        }
        ID_BTN_DELETE if code == BN_CLICKED => {
            handle_delete_clicked(raw);
            None
        }
        ID_BTN_TEST if code == BN_CLICKED => {
            on_test_clicked(&mut *raw);
            None
        }
        ID_BTN_CANCEL_CHECK if code == BN_CLICKED => {
            on_cancel_check_clicked(&mut *raw);
            None
        }
        ID_BTN_APPLY if code == BN_CLICKED => on_apply_clicked(&mut *raw),
        ID_BTN_UNDO if code == BN_CLICKED => on_undo_clicked(&mut *raw),
        ID_BTN_SAVE if code == BN_CLICKED => on_editor_save(&mut *raw),
        ID_BTN_FETCH_MODELS if code == BN_CLICKED => {
            on_fetch_models_clicked(&mut *raw);
            None
        }
        ID_BTN_COPY_KEY if code == BN_CLICKED => {
            on_copy_key_clicked(&mut *raw);
            None
        }
        ID_EDIT_KEY if code == EN_SETFOCUS => {
            clear_key_mask_on_focus(&mut *raw);
            None
        }
        ID_BTN_EDIT_CANCEL if code == BN_CLICKED => {
            leave_editor(&mut *raw);
            None
        }
        ID_PROV_LIST if code == LBN_SELCHANGE || code == LBN_DBLCLK => {
            let state = &mut *raw;
            let open_editor = provider_double_click_opens_editor(
                code,
                state.check.is_some(),
                state.fetch.is_some(),
            );
            let selected = select_provider_from_control(state);
            if open_editor && selected {
                on_edit_clicked(state);
            }
            None
        }
        ID_MODEL_LIST if code == LBN_SELCHANGE => {
            let state = &mut *raw;
            let idx = SendMessageW(state.h_model_list, LB_GETCURSEL, 0, 0);
            let models: Vec<String> = state
                .selected_provider
                .and_then(|id| state.service.provider(id))
                .map(|p| p.models.clone())
                .unwrap_or_default();
            state.selected_model = if idx >= 0 {
                models.get(idx as usize).cloned()
            } else {
                None
            };
            render_check_label(state);
            update_control_states(state);
            None
        }
        _ => None,
    };
    if let Some(req) = modal {
        req.show();
    }
}

unsafe fn place_ctl(scale: f32, hwnd: HWND, rect: LayoutRect) {
    if hwnd.is_null() {
        return;
    }
    SetWindowPos(
        hwnd,
        null_mut(),
        scv(scale, rect.x),
        scv(scale, rect.y),
        scv(scale, rect.w),
        scv(scale, rect.h),
        SWP_NOZORDER | SWP_NOACTIVATE,
    );
}

/// 按当前客户区逻辑尺寸重新摆放两页所有控件；隐藏页也同步更新，切页后位置正确。
unsafe fn layout_controls(state: &UiState, logical_w: i32, logical_h: i32) {
    let w = logical_w.max(BASE_CLIENT_W);
    let h = logical_h.max(BASE_CLIENT_H);
    let s = state.scale;
    let m = main_layout(w, h);
    for (hwnd, rect) in [
        (state.h_title, m.title),
        (state.h_btn_refresh, m.refresh),
        (state.h_sec_config, m.sec_config),
        (state.h_summary, m.summary),
        (state.h_sec_supplier, m.sec_supplier),
        (state.h_lbl_prov, m.lbl_prov),
        (state.h_lbl_model, m.lbl_model),
        (state.h_prov_list, m.prov_list),
        (state.h_model_list, m.model_list),
        (state.h_details, m.details),
        (state.h_btn_add, m.btn_add),
        (state.h_btn_edit, m.btn_edit),
        (state.h_btn_delete, m.btn_delete),
        (state.h_btn_test, m.btn_test),
        (state.h_btn_cancel_check, m.btn_cancel_check),
        (state.h_btn_apply, m.btn_apply),
        (state.h_btn_undo, m.btn_undo),
        (state.h_lbl_guard, m.lbl_guard),
        (state.h_lbl_last, m.lbl_last),
        (state.h_lbl_check, m.lbl_check),
        (state.h_lbl_status, m.lbl_status),
    ] {
        place_ctl(s, hwnd, rect);
    }

    let e = edit_layout(w, h);
    for (hwnd, rect) in [
        (state.h_edit_title, e.title),
        (state.h_edit_name_lbl, e.name_lbl),
        (state.h_edit_name, e.name),
        (state.h_edit_url_lbl, e.url_lbl),
        (state.h_edit_url, e.url),
        (state.h_edit_models_url_lbl, e.models_url_lbl),
        (state.h_edit_models_url, e.models_url),
        (state.h_edit_auth_lbl, e.auth_lbl),
        (state.h_edit_auth, e.auth),
        (state.h_edit_key_lbl, e.key_lbl),
        (state.h_edit_key, e.key),
        (state.h_edit_key_hint, e.key_hint),
        (state.h_btn_copy_key, e.btn_copy_key),
        (state.h_edit_models_lbl, e.models_lbl),
        (state.h_edit_models, e.models),
        (state.h_btn_fetch_models, e.btn_fetch_models),
        (state.h_edit_fetch_status, e.fetch_status),
        (state.h_edit_error, e.error),
        (state.h_edit_note, e.note),
        (state.h_btn_save, e.btn_save),
        (state.h_btn_edit_cancel, e.btn_edit_cancel),
    ] {
        place_ctl(s, hwnd, rect);
    }
}

unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let raw = STATE.load(Ordering::Acquire);
    if raw.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    match msg {
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as usize;
            let code = ((wparam >> 16) & 0xFFFF) as u32;
            handle_command(raw, id, code);
            0
        }
        WM_TIMER => {
            if wparam == TIMER_CHECK_ID {
                poll_check(&mut *raw);
            } else if wparam == TIMER_FETCH_ID {
                poll_fetch(&mut *raw);
            } else if wparam == TIMER_COPY_ID {
                let state = &mut *raw;
                set_text(state.h_btn_copy_key, "复制 Key");
                KillTimer(hwnd, TIMER_COPY_ID);
            }
            0
        }
        WM_CTLCOLORSTATIC => {
            let state = &mut *raw;
            let hdc = wparam as HDC;
            let ctl = lparam as HWND;
            if ctl == state.h_summary || ctl == state.h_details {
                SetBkColor(hdc, rgb(255, 255, 255));
                SetBkMode(hdc, 2); // OPAQUE
                return state.white_brush as isize;
            }
            SetBkMode(hdc, 1); // TRANSPARENT
            if ctl == state.h_lbl_status {
                SetTextColor(hdc, tone_color(state.status_tone));
            } else if ctl == state.h_lbl_check {
                SetTextColor(hdc, tone_color(state.check_tone));
            } else if ctl == state.h_lbl_guard {
                SetTextColor(hdc, tone_color(state.guard_tone));
            } else if ctl == state.h_edit_error {
                SetTextColor(hdc, tone_color(Tone::Error));
            } else if ctl == state.h_edit_fetch_status {
                SetTextColor(hdc, tone_color(state.fetch_tone));
            }
            state.bg_brush as isize
        }
        WM_CTLCOLOREDIT => {
            let state = &mut *raw;
            let hdc = wparam as HDC;
            SetBkColor(hdc, rgb(255, 255, 255));
            state.white_brush as isize
        }
        WM_DPICHANGED => {
            let rc = &*(lparam as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                rc.left,
                rc.top,
                rc.right - rc.left,
                rc.bottom - rc.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            0
        }
        WM_GETMINMAXINFO => {
            // 最小尺寸是本次启动算出的基准客户区；最大/还原尺寸继续用系统默认值。
            let state = &*raw;
            DefWindowProcW(hwnd, msg, wparam, lparam);
            let mmi = &mut *(lparam as *mut MINMAXINFO);
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: scv(state.scale, BASE_CLIENT_W),
                bottom: scv(state.scale, BASE_CLIENT_H),
            };
            AdjustWindowRectEx(&mut rc, WS_OVERLAPPEDWINDOW, 0, 0);
            mmi.ptMinTrackSize.x = rc.right - rc.left;
            mmi.ptMinTrackSize.y = rc.bottom - rc.top;
            0
        }
        WM_SIZE => {
            if wparam != SIZE_MINIMIZED as usize {
                let state = &*raw;
                if !state.main_ctl.is_empty() {
                    let mut rc = RECT::default();
                    if GetClientRect(hwnd, &mut rc) != 0 && rc.right > 0 && rc.bottom > 0 {
                        let logical_w = (rc.right as f32 / state.scale).round() as i32;
                        let logical_h = (rc.bottom as f32 / state.scale).round() as i32;
                        layout_controls(state, logical_w, logical_h);
                    }
                }
            }
            0
        }
        WM_CLOSE => {
            {
                let state = &mut *raw;
                if let Some(inf) = state.check.as_ref() {
                    inf.cancel.store(true, Ordering::SeqCst);
                }
                if let Some(inf) = state.fetch.as_ref() {
                    inf.cancel.store(true, Ordering::SeqCst);
                }
            }
            // DestroyWindow 会同步发送 WM_DESTROY 重入窗口过程，必须在借用结束之后调用。
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            let state = &mut *raw;
            if let Some(inf) = state.check.take() {
                inf.cancel.store(true, Ordering::SeqCst);
                if let Some(j) = inf.join {
                    let _ = j.join();
                }
            }
            if let Some(inf) = state.fetch.take() {
                inf.cancel.store(true, Ordering::SeqCst);
                if let Some(j) = inf.join {
                    let _ = j.join();
                }
            }
            KillTimer(hwnd, TIMER_CHECK_ID);
            KillTimer(hwnd, TIMER_FETCH_ID);
            KillTimer(hwnd, TIMER_COPY_ID);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ---------------------------------------------------------------------------
// 入口
// ---------------------------------------------------------------------------

fn compute_scale() -> f32 {
    unsafe {
        let dpi = GetDpiForSystem();
        let mut s = if dpi == 0 { 1.0_f32 } else { dpi as f32 / 96.0 };
        let mut wa = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            &mut wa as *mut RECT as *mut c_void,
            0,
        ) != 0
        {
            let ww = wa.right - wa.left;
            let wh = wa.bottom - wa.top;
            if ww > 0 && wh > 0 {
                let style = WS_OVERLAPPEDWINDOW;
                let mut rc = RECT {
                    left: 0,
                    top: 0,
                    right: (BASE_CLIENT_W as f32 * s) as i32,
                    bottom: (BASE_CLIENT_H as f32 * s) as i32,
                };
                AdjustWindowRectEx(&mut rc, style, 0, 0);
                let ow = rc.right - rc.left;
                let oh = rc.bottom - rc.top;
                if ow > 0 && oh > 0 && (ow > ww || oh > wh) {
                    let f = (ww as f32 / ow as f32).min(wh as f32 / oh as f32);
                    s = ((s * f * 0.98) * 100.0).floor() / 100.0;
                }
            }
        }
        s.clamp(0.45, 3.0)
    }
}

/// 运行主界面消息循环；关窗后返回。
pub fn run_ui() -> Result<(), String> {
    let service = AppService::new_default().map_err(|e| format!("初始化服务失败：{}", e))?;
    let scale = compute_scale();
    let mut state = UiState::new(service, scale);

    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES,
        };
        InitCommonControlsEx(&icc);

        gdi_init(&mut state);

        let hinst: HINSTANCE = GetModuleHandleW(ptr::null());
        let class_name = to_wide(MAIN_WINDOW_CLASS);
        // 窗口类和可执行文件共用资源 ID 1 的内嵌 Claude 图标；资源缺失时退回系统图标。
        let app_icon = {
            let embedded = LoadIconW(hinst, 1 as *const u16);
            if embedded.is_null() {
                LoadIconW(hinst, IDI_APPLICATION)
            } else {
                embedded
            }
        };
        let app_icon_small = {
            let embedded = LoadImageW(
                hinst,
                1 as *const u16,
                IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_DEFAULTCOLOR,
            );
            if embedded.is_null() {
                app_icon
            } else {
                embedded
            }
        };
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: app_icon,
            hCursor: LoadCursorW(hinst, IDC_ARROW),
            hbrBackground: state.bg_brush,
            lpszMenuName: ptr::null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: app_icon_small,
        };
        if RegisterClassExW(&wc) == 0 {
            gdi_cleanup(&mut state);
            return Err(format!(
                "注册窗口类失败（Win32 错误 {}）",
                std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
            ));
        }

        let style = WS_OVERLAPPEDWINDOW;
        let client_w = scv(scale, BASE_CLIENT_W);
        let client_h = scv(scale, BASE_CLIENT_H);
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: client_w,
            bottom: client_h,
        };
        AdjustWindowRectEx(&mut rc, style, 0, 0);
        let ow = rc.right - rc.left;
        let oh = rc.bottom - rc.top;
        let mut wa = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut RECT as *mut c_void, 0);
        let wx = wa.left + ((wa.right - wa.left - ow) / 2).max(0);
        let wy = wa.top + ((wa.bottom - wa.top - oh) / 2).max(0);

        let raw = Box::into_raw(Box::new(state));
        STATE.store(raw, Ordering::Release);

        let title = to_wide("Claude 模型切换器");
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            style,
            wx,
            wy,
            ow,
            oh,
            null_mut(),
            null_mut(),
            hinst,
            ptr::null(),
        );
        if hwnd.is_null() {
            STATE.store(ptr::null_mut(), Ordering::Release);
            let mut s = Box::from_raw(raw);
            gdi_cleanup(&mut s);
            return Err(format!(
                "创建主窗口失败（Win32 错误 {}）",
                std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
            ));
        }
        {
            let state = &mut *raw;
            state.hwnd = hwnd;
            build_controls(state);
            refresh_view(state);
            set_status(state, Tone::Neutral, "就绪。请选择供应商与模型。");
        }
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        {
            let state = &mut *raw;
            SetFocus(state.h_prov_list);
        }

        let mut msg = MSG::default();
        let mut loop_result: Result<(), String> = Ok(());
        loop {
            let r = GetMessageW(&mut msg, null_mut(), 0, 0);
            if r == 0 {
                break;
            }
            if r < 0 {
                loop_result = Err("窗口消息循环失败".to_string());
                break;
            }
            if msg.message == windows_sys::Win32::UI::WindowsAndMessaging::WM_KEYDOWN {
                let vk = msg.wParam as u32;
                if vk == VK_TAB as u32 {
                    do_tab(&mut *raw);
                    continue;
                }
                if vk == VK_ESCAPE as u32 {
                    if (*raw).page == PAGE_EDIT && (*raw).fetch.is_none() {
                        leave_editor(&mut *raw);
                    }
                    continue;
                }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        STATE.store(ptr::null_mut(), Ordering::Release);
        let mut state_box = Box::from_raw(raw);
        gdi_cleanup(&mut state_box);
        drop(state_box);
        loop_result
    }
}

impl UiState {
    fn new(service: AppService, scale: f32) -> Self {
        Self {
            hwnd: null_mut(),
            service,
            scale,
            font_ui: null_mut(),
            font_title: null_mut(),
            font_edit_title: null_mut(),
            font_section: null_mut(),
            bg_brush: null_mut(),
            white_brush: null_mut(),
            h_title: null_mut(),
            h_sec_config: null_mut(),
            h_summary: null_mut(),
            h_sec_supplier: null_mut(),
            h_lbl_prov: null_mut(),
            h_lbl_model: null_mut(),
            h_prov_list: null_mut(),
            h_model_list: null_mut(),
            h_details: null_mut(),
            h_btn_refresh: null_mut(),
            h_btn_add: null_mut(),
            h_btn_edit: null_mut(),
            h_btn_delete: null_mut(),
            h_btn_test: null_mut(),
            h_btn_cancel_check: null_mut(),
            h_btn_apply: null_mut(),
            h_btn_undo: null_mut(),
            h_lbl_guard: null_mut(),
            h_lbl_last: null_mut(),
            h_lbl_check: null_mut(),
            h_lbl_status: null_mut(),
            h_edit_title: null_mut(),
            h_edit_name_lbl: null_mut(),
            h_edit_name: null_mut(),
            h_edit_url_lbl: null_mut(),
            h_edit_url: null_mut(),
            h_edit_models_url_lbl: null_mut(),
            h_edit_models_url: null_mut(),
            h_edit_auth_lbl: null_mut(),
            h_edit_auth: null_mut(),
            h_edit_key_lbl: null_mut(),
            h_edit_key: null_mut(),
            h_edit_key_hint: null_mut(),
            h_btn_copy_key: null_mut(),
            h_edit_models_lbl: null_mut(),
            h_edit_models: null_mut(),
            h_btn_fetch_models: null_mut(),
            h_edit_fetch_status: null_mut(),
            h_edit_error: null_mut(),
            h_edit_note: null_mut(),
            h_btn_save: null_mut(),
            h_btn_edit_cancel: null_mut(),
            main_ctl: Vec::new(),
            edit_ctl: Vec::new(),
            tab_main: Vec::new(),
            tab_edit: Vec::new(),
            page: PAGE_MAIN,
            editing_id: None,
            key_is_masked: false,
            suppress_key_mask_focus: false,
            key_password_char: 0,
            selected_provider: None,
            selected_model: None,
            check: None,
            last_check: None,
            fetch: None,
            status_tone: Tone::Neutral,
            check_tone: Tone::Neutral,
            fetch_tone: Tone::Neutral,
            guard_tone: Tone::Neutral,
        }
    }
}

// ---------------------------------------------------------------------------
// 纯逻辑单测（不创建窗口）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use claude_switch::settings::{ConfigCheck, DetectedConfig, ModelField};
    use std::path::PathBuf;

    fn sample_detected(token: &str) -> DetectedConfig {
        DetectedConfig {
            file_path: PathBuf::from("C:\\Users\\x\\.claude\\settings.json"),
            exists: true,
            base_url: Some("https://example.com/anthropic".to_string()),
            auth_token: Some(token.to_string()),
            api_key: None,
            primary_model: Some("model-a".to_string()),
            top_level_model: Some("model-top".to_string()),
            slot_models: vec![ModelField {
                key: "ANTHROPIC_DEFAULT_OPUS_MODEL".to_string(),
                value: "model-a".to_string(),
            }],
            other_env_model_keys: vec![ModelField {
                key: "SMALL_FAST_MODEL".to_string(),
                value: "model-b".to_string(),
            }],
        }
    }

    #[test]
    fn config_summary_lists_only_switchable_fields_and_never_plaintext_key() {
        let raw = "sk-secret-0123456789-abcdefghij";
        let insp = SettingsInspection {
            path: PathBuf::from("C:\\Users\\x\\.claude\\settings.json"),
            exists: true,
            detected: Some(sample_detected(raw)),
            error: None,
            checks: vec![ConfigCheck {
                level: CheckLevel::Ok,
                title: "配置格式".to_string(),
                detail: "解析成功".to_string(),
            }],
        };
        let out = build_config_summary(&insp, false);
        let expected = [
            "Base URL：https://example.com/anthropic".to_string(),
            format!("认证 Key：ANTHROPIC_AUTH_TOKEN = {}", mask_key(raw)),
            "主模型：model-a".to_string(),
            "可选槽位（已设置才同步替换）：".to_string(),
            "  ANTHROPIC_DEFAULT_OPUS_MODEL = model-a".to_string(),
        ];
        assert_eq!(out.lines().collect::<Vec<_>>(), expected);
        assert_eq!(out.matches("\r\n").count(), 4, "摘要应使用 Win32 可换行的 CRLF");
        assert!(!out.contains(raw), "summary leaked plaintext key");
        for omitted in [
            "settings.json",
            "配置检查",
            "[正常]",
            "顶层 model",
            "其他模型变量",
            "当前供应商",
            "提示：",
        ] {
            assert!(!out.contains(omitted), "unexpected text {omitted:?}: {out}");
        }
    }

    #[test]
    fn config_summary_lists_every_optional_slot_on_its_own_line() {
        let mut detected = sample_detected("sk-secret-0123456789-abcdefghij");
        detected.slot_models = vec![
            ModelField {
                key: "ANTHROPIC_DEFAULT_OPUS_MODEL".to_string(),
                value: "model-a".to_string(),
            },
            ModelField {
                key: "ANTHROPIC_DEFAULT_SONNET_MODEL".to_string(),
                value: "model-b".to_string(),
            },
            ModelField {
                key: "ANTHROPIC_DEFAULT_HAIKU_MODEL".to_string(),
                value: "model-a".to_string(),
            },
            ModelField {
                key: "CLAUDE_CODE_SUBAGENT_MODEL".to_string(),
                value: "model-b".to_string(),
            },
        ];
        let insp = SettingsInspection {
            path: PathBuf::from("C:\\Users\\x\\.claude\\settings.json"),
            exists: true,
            detected: Some(detected),
            error: None,
            checks: vec![],
        };
        let out = build_config_summary(&insp, false);
        let lines: Vec<&str> = out.lines().collect();
        for expected in [
            "可选槽位（已设置才同步替换）：",
            "  ANTHROPIC_DEFAULT_OPUS_MODEL = model-a",
            "  ANTHROPIC_DEFAULT_SONNET_MODEL = model-b",
            "  ANTHROPIC_DEFAULT_HAIKU_MODEL = model-a",
            "  CLAUDE_CODE_SUBAGENT_MODEL = model-b",
        ] {
            assert!(lines.contains(&expected), "missing line {expected:?}: {out}");
        }
        for line in lines {
            assert!(!line.contains('；'), "slots must not share a line: {line}");
            assert!(!line.contains('、'), "keys must not be grouped: {line}");
            assert!(!line.contains("均为"), "equal values must not be collapsed: {line}");
        }
    }

    #[test]
    fn only_double_click_on_an_enabled_provider_list_opens_editor() {
        assert!(provider_double_click_opens_editor(LBN_DBLCLK, false, false));
        assert!(!provider_double_click_opens_editor(LBN_SELCHANGE, false, false));
        assert!(!provider_double_click_opens_editor(LBN_DBLCLK, true, false));
        assert!(!provider_double_click_opens_editor(LBN_DBLCLK, false, true));
    }

    #[test]
    fn describe_auth_masks_and_handles_empty() {
        let raw = "sk-012345678901234567890123";
        let s = describe_auth(Some(raw), None);
        assert_eq!(s, format!("ANTHROPIC_AUTH_TOKEN = {}", mask_key(raw)));
        assert!(!s.contains(raw));
        assert_eq!(describe_auth(None, None), "未设置");
        let api_raw = "x-api-key-0123456789012345";
        let api_only = describe_auth(None, Some(api_raw));
        assert_eq!(api_only, format!("ANTHROPIC_API_KEY = {}", mask_key(api_raw)));
        let both = describe_auth(Some(raw), Some(api_raw));
        assert!(both.contains("ANTHROPIC_AUTH_TOKEN"));
        assert!(both.contains("ANTHROPIC_API_KEY"));
        assert!(both.contains("同时设置，有歧义"));
        assert!(!both.contains(raw));
    }

    #[test]
    fn parse_models_text_splits_lines() {
        assert_eq!(
            parse_models_text(" model-a \r\n model-b\n\n  \nmodel-a"),
            vec!["model-a", "model-b", "model-a"]
        );
        assert!(parse_models_text("  \r\n ").is_empty());
    }

    #[test]
    fn error_and_missing_summaries_are_short_but_explain_the_blocker() {
        let insp = SettingsInspection {
            path: PathBuf::from("C:\\x\\settings.json"),
            exists: true,
            detected: None,
            error: Some("JSON 解析失败".to_string()),
            checks: vec![ConfigCheck {
                level: CheckLevel::Error,
                title: "解析".to_string(),
                detail: "JSON 解析失败".to_string(),
            }],
        };
        let out = build_config_summary(&insp, true);
        assert_eq!(
            out.split("\r\n").collect::<Vec<_>>(),
            vec![
                "⚠ 有未完成的切换记录，切换与撤销已暂停；请先检查 Claude 配置。",
                "读取 Claude 配置失败：JSON 解析失败",
            ]
        );
        assert!(!out.contains("[错误]"));
        assert!(!out.contains("配置检查"));

        let missing = SettingsInspection {
            path: PathBuf::from("C:\\x\\settings.json"),
            exists: false,
            detected: None,
            error: None,
            checks: vec![ConfigCheck {
                level: CheckLevel::Warning,
                title: "配置文件".to_string(),
                detail: "尚未找到 settings.json".to_string(),
            }],
        };
        assert_eq!(
            build_config_summary(&missing, false),
            "未找到 Claude 配置文件"
        );

        let unusable = SettingsInspection {
            path: PathBuf::from("C:\\x\\settings.json"),
            exists: true,
            detected: None,
            error: None,
            checks: vec![
                ConfigCheck {
                    level: CheckLevel::Error,
                    title: "配置格式".to_string(),
                    detail: "env 必须是 JSON 对象".to_string(),
                },
                ConfigCheck {
                    level: CheckLevel::Info,
                    title: "说明".to_string(),
                    detail: "这条普通检查不应出现在摘要".to_string(),
                },
            ],
        };
        let out = build_config_summary(&unusable, false);
        assert_eq!(out, "未检测到可用配置：env 必须是 JSON 对象");
        assert!(!out.contains("普通检查"));
    }

    #[test]
    fn provider_list_hides_only_internal_auto_import_record() {
        let provider = |id: u64, name: &str| Provider {
            id,
            name: name.to_string(),
            base_url: "https://example.invalid".to_string(),
            models_url: None,
            auth: AuthMode::Bearer,
            api_key: "sk-test-only-0123456789abcdefghij".to_string(),
            models: vec!["model-a".to_string()],
        };
        let providers = vec![
            provider(1, AUTO_IMPORT_NAME),
            provider(2, "MiniMax"),
            provider(3, "当前 Claude 配置（手工）"),
        ];
        let visible_ids: Vec<u64> = visible_providers(&providers)
            .iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(visible_ids, vec![2, 3]);
    }

    #[test]
    fn fetch_provider_reuses_saved_key_only_when_existing_and_input_blank() {
        let existing = Provider {
            id: 7,
            name: "已有供应商".to_string(),
            base_url: "https://old.example.invalid/anthropic".to_string(),
            models_url: Some("https://models.example.invalid/v1".to_string()),
            auth: AuthMode::Bearer,
            api_key: "sk-saved-fetch-key-0123456789abcdefgh".to_string(),
            models: vec!["old-model".to_string()],
        };

        let reused = build_fetch_provider(
            Some(&existing),
            "https://new.example.invalid/anthropic".to_string(),
            " https://models.example.invalid/v1/models/ ".to_string(),
            AuthMode::ApiKey,
            "   ",
        )
        .expect("existing provider should reuse saved key");
        assert_eq!(reused.id, 7);
        assert_eq!(reused.name, "已有供应商");
        assert_eq!(reused.base_url, "https://new.example.invalid/anthropic");
        assert_eq!(
            reused.models_url.as_deref(),
            Some("https://models.example.invalid/v1")
        );
        assert_eq!(reused.auth, AuthMode::ApiKey);
        assert_eq!(reused.api_key, existing.api_key);
        assert!(reused.models.is_empty());

        let replaced = build_fetch_provider(
            Some(&existing),
            "https://new.example.invalid/anthropic".to_string(),
            String::new(),
            AuthMode::Bearer,
            "  sk-typed-fetch-key-0123456789abcdef  ",
        )
        .expect("typed key should override");
        assert_eq!(replaced.api_key, "sk-typed-fetch-key-0123456789abcdef");
        assert_eq!(replaced.models_url, None, "空白列表地址＝沿用主 Base URL");

        let invalid_url = build_fetch_provider(
            None,
            "https://new.example.invalid/anthropic".to_string(),
            "ftp://models.example.invalid/v1".to_string(),
            AuthMode::Bearer,
            "sk-typed-fetch-key-0123456789abcdef",
        )
        .expect_err("invalid model-list URL must fail before any network request");
        assert!(invalid_url.contains("模型列表地址"), "{invalid_url}");
        assert!(!invalid_url.contains("sk-typed"), "{invalid_url}");

        let missing = build_fetch_provider(
            None,
            "https://new.example.invalid/anthropic".to_string(),
            String::new(),
            AuthMode::Bearer,
            "  ",
        )
        .expect_err("new provider requires a typed key before fetching");
        assert!(missing.contains("API Key"));
    }

    #[test]
    fn provider_details_show_optional_model_list_source_without_exposing_key() {
        let provider = Provider {
            id: 3,
            name: "多模型供应商".to_string(),
            base_url: "https://api.minimax.cn/anthropic".to_string(),
            models_url: Some("https://api.minimax.cn/v1".to_string()),
            auth: AuthMode::ApiKey,
            api_key: "sk-details-secret-0123456789abcdef".to_string(),
            models: vec!["MiniMax-M4".to_string(), "MiniMax-M2".to_string()],
        };
        let details = build_provider_details(&provider);
        assert!(details.contains("模型列表地址：https://api.minimax.cn/v1/models（OpenAI 兼容）"), "{details}");
        assert!(details.contains("Messages 端点：https://api.minimax.cn/anthropic/v1/messages"), "{details}");
        assert!(!details.contains(&provider.api_key));

        let mut inherited = provider.clone();
        inherited.models_url = None;
        let details = build_provider_details(&inherited);
        assert!(details.contains("模型列表地址：未单独设置（沿用主 Base URL 的 /v1/models）"), "{details}");
        // 详情只读：配置 Claude 时仍使用 Anthropic 主 Base URL。
        assert_eq!(inherited.messages_endpoint(), "https://api.minimax.cn/anthropic/v1/messages");
    }

    fn guard_report(
        processes: &[u32],
        sessions: &[(u32, guard::SessionActivity)],
        activity: guard::SessionActivity,
        warnings: &[&str],
    ) -> guard::GuardReport {
        guard::GuardReport {
            processes: processes
                .iter()
                .map(|pid| guard::ClaudeProcess {
                    pid: *pid,
                    name: "claude.exe".to_string(),
                    path: None,
                })
                .collect(),
            scan_complete: true,
            sessions: sessions
                .iter()
                .map(|(pid, activity)| guard::AgentSession { pid: *pid, activity: *activity })
                .collect(),
            activity,
            warnings: warnings.iter().map(|warning| warning.to_string()).collect(),
        }
    }

    #[test]
    fn guard_status_line_distinguishes_empty_idle_busy_and_unknown() {
        use guard::SessionActivity;

        let (text, tone) = guard_status_line(&guard_report(&[], &[], SessionActivity::Idle, &[]));
        assert!(text.contains("未检测到正在运行的 Claude 会话"), "{text}");
        assert_eq!(tone, Tone::Success);

        let (text, tone) = guard_status_line(&guard_report(
            &[30, 10],
            &[(30, SessionActivity::Idle), (10, SessionActivity::Idle)],
            SessionActivity::Idle,
            &[],
        ));
        assert!(text.contains("空闲") && text.contains("PID 10、30"), "{text}");
        assert!(!text.contains("正在回复/忙碌中"), "{text}");
        assert_eq!(tone, Tone::Success);

        let (text, tone) = guard_status_line(&guard_report(
            &[10, 20],
            &[(10, SessionActivity::Idle), (20, SessionActivity::Busy)],
            SessionActivity::Busy,
            &[],
        ));
        assert!(text.contains("正在回复/忙碌中") && text.contains("PID 20"), "{text}");
        assert_eq!(tone, Tone::Error);

        let (text, tone) = guard_status_line(&guard_report(
            &[10],
            &[],
            SessionActivity::Unknown,
            &["claude agents --json 未返回 PID 10 的会话状态"],
        ));
        assert!(text.contains("无法确认是否空闲"), "{text}");
        assert!(text.contains("未返回 PID 10"), "{text}");
        assert!(text.contains("会被拒绝"), "{text}");
        assert_eq!(tone, Tone::Warning);

        let (text, _) = guard_status_line(&guard_report(&[], &[], SessionActivity::Unknown, &[]));
        assert!(text.contains("状态不可信"), "{text}");
    }

    #[test]
    fn masked_existing_key_is_never_submitted_and_only_typed_input_replaces_it() {
        let old = "sk-existing-real-key-0123456789abcdefgh";
        let masked = Provider {
            id: 9,
            name: "已有".to_string(),
            base_url: "https://example.invalid/anthropic".to_string(),
            models_url: None,
            auth: AuthMode::Bearer,
            api_key: old.to_string(),
            models: vec!["m".to_string()],
        }
        .masked_key();

        // 还没点进密码框（框里只是掩码展示）：无论保存还是拉取都只认旧 Key。
        assert_eq!(submitted_key_input(true, &masked), "");
        assert_eq!(resolve_saved_api_key(Some(old), true, &masked), old);
        // 点进密码框后掩码被清掉，但用户没输入就保存：旧 Key 保持不变。
        assert_eq!(submitted_key_input(false, ""), "");
        assert_eq!(resolve_saved_api_key(Some(old), false, ""), old);
        assert_eq!(resolve_saved_api_key(Some(old), false, " \t\r\n "), old);
        // 只有真实输入了非空内容，保存时才用新值替换；新值仍是密码输入框内容。
        assert_eq!(submitted_key_input(false, " sk-new "), " sk-new ");
        assert_eq!(
            resolve_saved_api_key(Some(old), false, "  sk-new-key-0123456789  "),
            "sk-new-key-0123456789"
        );
        // 新增供应商没有旧 Key 可回退，空输入不能被解析成掩码或占位符。
        assert_eq!(resolve_saved_api_key(None, true, &masked), "");
        assert_eq!(resolve_saved_api_key(None, false, ""), "");
        assert_eq!(
            resolve_saved_api_key(None, false, " sk-brand-new "),
            "sk-brand-new"
        );
        assert_eq!(EDIT_KEY_HINT_EXISTING, "留空保留现有 Key");
        assert!(!EDIT_KEY_HINT_EXISTING.contains('\n'));
        assert!(!EDIT_KEY_HINT_EXISTING.contains(masked.as_str()));
    }

    #[test]
    fn programmatic_page_switch_focus_never_clears_the_masked_key() {
        // 只有真正可清空的掩码态才响应聚焦；页面切换期间的临时焦点必须忽略。
        assert!(!key_mask_should_clear_on_focus(false, false));
        assert!(!key_mask_should_clear_on_focus(true, true));
        assert!(key_mask_should_clear_on_focus(true, false));
    }

    #[test]
    fn control_layout_at_baseline_is_identical_to_the_previous_fixed_geometry() {
        let m = main_layout(BASE_CLIENT_W, BASE_CLIENT_H);
        assert_eq!(
            [
                m.title,
                m.refresh,
                m.sec_config,
                m.summary,
                m.sec_supplier,
                m.lbl_prov,
                m.lbl_model,
                m.prov_list,
                m.model_list,
                m.details,
                m.btn_add,
                m.btn_edit,
                m.btn_delete,
                m.btn_test,
                m.btn_cancel_check,
                m.btn_apply,
                m.btn_undo,
                m.lbl_guard,
                m.lbl_last,
                m.lbl_check,
                m.lbl_status,
            ],
            [
                lr(20, 12, 600, 30),
                lr(900, 14, 140, 30),
                lr(20, 52, 400, 22),
                lr(20, 78, 1020, 184),
                lr(20, 268, 400, 22),
                lr(20, 294, 300, 18),
                lr(342, 294, 300, 18),
                lr(20, 314, 310, 206),
                lr(342, 314, 310, 206),
                lr(664, 314, 376, 206),
                lr(20, 530, 100, 32),
                lr(126, 530, 70, 32),
                lr(202, 530, 70, 32),
                lr(288, 530, 120, 32),
                lr(414, 530, 92, 32),
                lr(514, 530, 200, 32),
                lr(720, 530, 120, 32),
                lr(20, 574, 1020, 20),
                lr(20, 596, 1020, 20),
                lr(20, 618, 1020, 20),
                lr(20, 640, 1020, 48),
            ]
        );

        let e = edit_layout(BASE_CLIENT_W, BASE_CLIENT_H);
        assert_eq!(
            [
                e.title,
                e.name_lbl,
                e.name,
                e.url_lbl,
                e.url,
                e.models_url_lbl,
                e.models_url,
                e.auth_lbl,
                e.auth,
                e.key_lbl,
                e.key,
                e.key_hint,
                e.btn_copy_key,
                e.models_lbl,
                e.models,
                e.btn_fetch_models,
                e.fetch_status,
                e.error,
                e.note,
                e.btn_save,
                e.btn_edit_cancel,
            ],
            [
                lr(20, 10, 1000, 38),
                lr(20, 60, 400, 20),
                lr(20, 82, 520, 26),
                lr(20, 116, 800, 20),
                lr(20, 138, 800, 26),
                lr(20, 172, 1020, 20),
                lr(20, 194, 800, 26),
                lr(20, 234, 300, 20),
                lr(20, 256, 320, 180),
                lr(20, 302, 310, 20),
                lr(20, 324, 520, 26),
                lr(548, 316, 472, 38),
                lr(340, 292, 120, 28),
                lr(20, 360, 500, 20),
                lr(20, 382, 640, 190),
                lr(680, 380, 160, 34),
                lr(680, 424, 364, 148),
                lr(20, 580, 1020, 22),
                lr(20, 606, 1020, 20),
                lr(20, 638, 130, 34),
                lr(160, 638, 90, 34),
            ]
        );
    }

    #[test]
    fn enlarged_window_expands_inputs_lists_and_anchors_without_overlap() {
        let (w, h) = (1600, 1000);
        let ew = w - BASE_CLIENT_W;
        let eh = h - BASE_CLIENT_H;
        let base_main = main_layout(BASE_CLIENT_W, BASE_CLIENT_H);
        let m = main_layout(w, h);

        assert_eq!(m.title, base_main.title, "顶部标题保持原尺寸和位置");
        assert_eq!(m.btn_apply.y, base_main.btn_apply.y + eh);
        assert_eq!(m.btn_apply.x, base_main.btn_apply.x);
        assert_eq!(m.refresh.x + m.refresh.w, w - 20);
        assert_eq!(m.summary.w, w - 40, "配置摘要吃掉全部宽度增量");
        assert_eq!(m.details.x + m.details.w, w - 20);
        for (prov, model, details) in [(m.prov_list, m.model_list, m.details)] {
            assert_eq!(prov.y, 314);
            assert_eq!(prov.h, 206 + eh);
            assert_eq!(details.y, 314);
            assert_eq!(details.h, 206 + eh);
            assert!(prov.x + prov.w < model.x, "列间保留 12px 间隔");
            assert!(model.x + model.w < details.x, "列间保留 12px 间隔");
        }
        assert!(m.prov_list.w > base_main.prov_list.w);
        assert!(m.model_list.w > base_main.model_list.w);
        assert!(m.details.w > base_main.details.w);
        assert_eq!(m.prov_list.h, 206 + eh);
        assert_eq!(m.model_list.h, 206 + eh);
        assert_eq!(m.details.h, 206 + eh);
        assert_eq!(m.lbl_prov.x, m.prov_list.x);
        assert_eq!(m.lbl_model.x, m.model_list.x);
        assert_eq!(m.lbl_guard.y, base_main.lbl_guard.y + eh);
        assert_eq!(m.lbl_status.y, base_main.lbl_status.y + eh);
        assert_eq!(m.lbl_status.y + m.lbl_status.h, h - 12);
        assert!(m.summary.x + m.summary.w < w);
        assert!(m.details.y + m.details.h < m.btn_add.y);

        let base_edit = edit_layout(BASE_CLIENT_W, BASE_CLIENT_H);
        let e = edit_layout(w, h);
        assert_eq!(e.title.y, base_edit.title.y);
        assert_eq!(e.title.w, base_edit.title.w + ew);
        for (expanded, base) in [
            (e.name.w, base_edit.name.w),
            (e.url.w, base_edit.url.w),
            (e.models_url.w, base_edit.models_url.w),
            (e.auth.w, base_edit.auth.w),
            (e.key.w, base_edit.key.w),
            (e.models.w, base_edit.models.w),
        ] {
            assert_eq!(expanded, base + ew);
        }
        assert_eq!(e.models.h, base_edit.models.h + eh);
        assert_eq!(e.key.y, base_edit.key.y);
        assert_eq!(e.key.x + e.key.w + 8, e.key_hint.x);
        assert_eq!(e.key_hint.w, base_edit.key_hint.w);
        assert_eq!(e.key_hint.x + e.key_hint.w, w - 40);
        assert_eq!(e.fetch_status.w, base_edit.fetch_status.w);
        assert_eq!(e.fetch_status.x + e.fetch_status.w, w - 16);
        assert_eq!(e.fetch_status.y, e.btn_fetch_models.y + 44);
        assert_eq!(e.fetch_status.y + e.fetch_status.h, e.models.y + e.models.h);
        assert_eq!(e.btn_fetch_models.w, base_edit.btn_fetch_models.w);
        assert_eq!(e.btn_fetch_models.x, base_edit.btn_fetch_models.x + ew);
        assert_eq!(e.btn_fetch_models.x + e.btn_fetch_models.w, w - 220);
        assert_eq!(e.note.x, 20);
        assert_eq!(e.note.w, w - 40);
        assert_eq!(e.btn_save.y, base_edit.btn_save.y + eh);
        assert_eq!(e.btn_edit_cancel.y, base_edit.btn_edit_cancel.y + eh);
        assert_eq!(e.models.y + e.models.h + 8, e.error.y);
        assert!(e.btn_save.y + e.btn_save.h <= h - 12);
        assert!(e.fetch_status.x + e.fetch_status.w < w);
        assert!(e.auth.w >= base_edit.auth.w, "认证方式下拉同步加宽");
        assert!(e.auth.h == 180, "保持 Win32 COMBOBOX 下拉展开高度");
    }
}
