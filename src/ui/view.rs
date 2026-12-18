//! 视图模型 + 几何布局 + 命中测试。纯数据计算，不调用 Win32，方便单元测试。
//!
//! 绘制层（`view_main.rs` / `view_editor.rs` / `view_overlay.rs`）只读取这里的
//! `MainVm` / `EditorVm` 与 `MainGeometry` / `EditorGeometry`，并把每个矩形当作
//! 最终逻辑坐标（已包含页面滚动与列表滚动）。

#![allow(dead_code)]

use super::icons::Icon;
use super::theme::*;

/// 右侧拉取卡片底部说明的默认文案；`EditorVm::fetch_caption` 为空时布局按它回退。
const DEFAULT_FETCH_CAPTION: &str = "单次响应最多读取 1 MiB，最长等待 15 秒。";

// ---------------------------------------------------------------------------
// 语义色调
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Info,
    Success,
    Warning,
    Error,
}

impl Default for Tone {
    fn default() -> Self {
        Tone::Neutral
    }
}

impl Tone {
    /// 在浅色底上的文字颜色（对应 CSS `.tone-*` 的 color-mix）。
    pub fn text(self) -> u32 {
        match self {
            Tone::Neutral => FG2,
            Tone::Info => INFO_TEXT,
            Tone::Success => SUCCESS_TEXT,
            Tone::Warning => WARN_TEXT,
            Tone::Error => DANGER_TEXT,
        }
    }
    /// 在浅色底上的图标颜色。
    pub fn icon(self) -> u32 {
        match self {
            Tone::Neutral => MUTED,
            Tone::Info => ACCENT,
            Tone::Success => SUCCESS,
            Tone::Warning => WARN,
            Tone::Error => DANGER,
        }
    }
    /// 在 hero 深色底上的文字颜色。
    pub fn on_dark_text(self) -> u32 {
        match self {
            Tone::Error => 0xFFF3C9C0,
            Tone::Warning => 0xFFF6DDB4,
            Tone::Success => 0xFFCFE6C8,
            Tone::Info => 0xFFF1D9C3,
            Tone::Neutral => HERO_TEXT,
        }
    }
}

/// toast 图标（设计稿 showToast 的映射）。
pub fn toast_icon(tone: Tone) -> Icon {
    match tone {
        Tone::Success => Icon::CheckCircle,
        Tone::Warning | Tone::Error => Icon::Alert,
        _ => Icon::Info,
    }
}

// ---------------------------------------------------------------------------
// 命中区域 / 键盘焦点
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Refresh,
    AddProvider,
    ProviderRow(usize),
    EditProvider,
    DeleteProvider,
    ModelRow(usize),
    Undo,
    Test,
    Apply,
    AuthSelect,
    CopyKey,
    FetchModels,
    CancelEdit,
    Save,
    ToastClose,
    ModalButton(usize),
    /// 自绘标题条上的窗口控制按钮（无系统标题栏后由应用自己绘制与命中）。
    WinMinimize,
    WinMaximize,
    WinClose,
}

impl Hit {
    pub fn is_row(self) -> bool {
        matches!(self, Hit::ProviderRow(_) | Hit::ModelRow(_))
    }

    /// 是否是标题条上的窗口控制按钮（这类命中在模态弹层打开时依然有效，
    /// 且不参与普通按钮的悬停/按下高亮）。
    pub fn is_caption(self) -> bool {
        matches!(self, Hit::WinMinimize | Hit::WinMaximize | Hit::WinClose)
    }

    /// 是否是主界面里会改变焦点/触发业务操作的按钮（标题条按钮不算）。
    pub fn is_content_button(self) -> bool {
        !self.is_row() && !self.is_caption() && !matches!(self, Hit::ToastClose)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Refresh,
    AddProvider,
    ProviderList,
    EditProvider,
    DeleteProvider,
    ModelList,
    Undo,
    Test,
    Apply,
    EditName,
    EditUrl,
    EditModelsUrl,
    EditAuth,
    EditKey,
    CopyKey,
    EditModels,
    FetchModels,
    CancelEdit,
    Save,
    ToastClose,
    ModalButton(usize),
}

// ---------------------------------------------------------------------------
// 视图模型
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct HeroVm {
    pub model: String,
    pub base_url: String,
    pub auth_text: String,
    /// 已设置的模型槽位（key 小写 → value）。
    pub slots: Vec<(String, String)>,
    /// 需要展示在 hero 里的警告（未完成记录 / 配置不可读等）。
    pub warning: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ProviderRowVm {
    pub name: String,
    /// 头像里的首字符（空名称时由调用方填占位）。
    pub initial: String,
    /// 例如 "12 个模型"。
    pub meta: String,
}

#[derive(Clone, Debug, Default)]
pub struct DetailsVm {
    pub name: String,
    pub id_text: String,
    pub base_url: String,
    pub messages_endpoint: String,
    pub auth_label: String,
    pub masked_key: String,
    /// `Some(url)` 时展示 `{url}/models` + "OpenAI 兼容"；None 时展示沿用提示。
    pub models_url: Option<String>,
    /// 当前供应商的模型数量（设计稿补齐的第 8 个字段「模型数」，空列表为 0）。
    pub model_count: usize,
}

#[derive(Clone, Debug, Default)]
pub struct EnabledVm {
    pub refresh: bool,
    pub add: bool,
    pub edit: bool,
    pub delete: bool,
    pub undo: bool,
    pub test: bool,
    pub apply: bool,
    pub check_cancel: bool,
    pub auth: bool,
    pub fetch: bool,
    pub copy: bool,
    pub save: bool,
    pub cancel: bool,
}

impl EnabledVm {
    pub fn all_enabled() -> Self {
        Self {
            refresh: true,
            add: true,
            edit: true,
            delete: true,
            undo: true,
            test: true,
            apply: true,
            check_cancel: true,
            auth: true,
            fetch: true,
            copy: true,
            save: true,
            cancel: true,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct MainVm {
    pub guard_tone: Tone,
    pub guard_badge: String,
    pub guard_text: String,
    pub last_text: String,
    pub check_text: String,
    pub check_tone: Tone,
    pub providers: Vec<ProviderRowVm>,
    pub provider_count_text: String,
    pub models: Vec<String>,
    pub model_count_text: String,
    pub selected_provider: Option<usize>,
    pub selected_model: Option<usize>,
    pub details: Option<DetailsVm>,
    pub hero: HeroVm,
    pub checking: bool,
    pub check_cancelling: bool,
    pub fetching: bool,
    pub enabled: EnabledVm,
    pub prov_scroll: f32,
    pub model_scroll: f32,
    pub hover: Option<Hit>,
    pub pressed: Option<Hit>,
    pub focus: Option<Focus>,
    /// 加载指示器的累计旋转角（度）。
    pub spin_angle: f32,
}

#[derive(Clone, Debug, Default)]
pub struct EditorVm {
    pub title: String,
    /// 0 = Bearer 认证（AUTH_TOKEN），1 = API Key 认证（x-api-key）。
    pub auth_index: usize,
    pub key_hint: String,
    pub copied: bool,
    pub fetch_label: String,
    pub fetching: bool,
    pub fetch_cancelling: bool,
    pub fetch_status: String,
    pub fetch_tone: Tone,
    /// 右侧拉取卡片底部说明，由控制器按当前表单（模型列表地址 / 新增或编辑）生成。
    /// 为空（或仅空白）时几何按默认说明回退。
    pub fetch_caption: String,
    pub edit_error: Option<String>,
    /// 是否在编辑已有供应商（决定复制按钮是否显示等）。
    pub editing: bool,
    pub enabled: EnabledVm,
    pub hover: Option<Hit>,
    pub pressed: Option<Hit>,
    pub focus: Option<Focus>,
    pub spin_angle: f32,
}

#[derive(Clone, Debug, Default)]
pub struct ToastVm {
    pub tone: Tone,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct ModalVm {
    pub icon: Icon,
    pub danger: bool,
    pub title: String,
    pub message: String,
    pub buttons: Vec<ModalButtonVm>,
}

#[derive(Clone, Debug, Default)]
pub struct ModalButtonVm {
    pub label: String,
    pub icon: Option<Icon>,
    pub style: ButtonStyle,
    pub focused: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ButtonStyle {
    #[default]
    Soft,
    Outline,
    Ghost,
    Primary,
    Danger,
}

// ---------------------------------------------------------------------------
// 文字测量估算（纯函数，供几何布局使用）
// ---------------------------------------------------------------------------

#[inline]
fn is_wide(c: char) -> bool {
    let u = c as u32;
    u >= 0x2E80 || (0x2018..=0x201F).contains(&u) || (0x2026 == u) || (0x2014 == u)
}

/// 粗略估算单行文本宽度（逻辑 px）。仅用于布局/按钮宽度，实际绘制由 Canvas 测量。
pub fn est_width(s: &str, size: f32) -> f32 {
    let mut w = 0.0f32;
    for c in s.chars() {
        w += match c {
            ' ' => 0.30,
            'i' | 'l' | 'I' | '!' | '.' | ',' | ':' | ';' | '\'' | '|' | '`' => 0.30,
            'j' | 't' | 'f' | 'r' | '(' | ')' | '[' | ']' | '-' | '/' | '\\' => 0.40,
            'm' | 'w' | 'M' | 'W' => 0.85,
            'A'..='Z' => 0.66,
            '0'..='9' => 0.58,
            c if is_wide(c) => 1.0,
            c if c.is_ascii() => 0.56,
            _ => 0.62,
        } * size;
    }
    w
}

/// 估算在 `max_w` 宽度内文本折行后的行数（至少 1 行；显式换行各自成段）。
pub fn est_lines(s: &str, max_w: f32, size: f32) -> usize {
    let max_w = max_w.max(size * 2.0);
    let mut total = 0usize;
    for para in s.split('\n') {
        let mut lines = 1usize;
        let mut w = 0.0f32;
        for c in para.chars() {
            let cw = est_width(&c.to_string(), size);
            if w + cw > max_w && w > 0.0 {
                lines += 1;
                w = 0.0;
            }
            w += cw;
        }
        total += lines;
    }
    total.max(1)
}

// ---------------------------------------------------------------------------
// 列表滚动度量
// ---------------------------------------------------------------------------

pub const LIST_GAP: f32 = 3.0;
pub const PROVIDER_ROW_H: f32 = 36.0;
pub const MODEL_ROW_H: f32 = 28.0;
/// 窗口较矮时的列表最小视口高度；窗口更高时视口会继续拉伸占满剩余高度。
pub const PROVIDER_LIST_MIN_H: f32 = 204.0;
pub const MODEL_LIST_MIN_H: f32 = 214.0;
pub const EMPTY_STATE_H: f32 = 132.0;

/// 返回 (内容自然高度, 视口高度, 最大滚动量)。
pub fn list_metrics(count: usize, row_h: f32, max_h: f32) -> (f32, f32, f32) {
    if count == 0 {
        return (EMPTY_STATE_H + 4.0, EMPTY_STATE_H + 4.0, 0.0);
    }
    let natural = count as f32 * row_h + (count as f32 - 1.0) * LIST_GAP + 4.0;
    let viewport = natural.min(max_h);
    (natural, viewport, (natural - viewport).max(0.0))
}

pub fn clamp_list_scroll(requested: f32, count: usize, row_h: f32, max_h: f32) -> f32 {
    let (_, _, max_scroll) = list_metrics(count, row_h, max_h);
    requested.clamp(0.0, max_scroll)
}

/// 让索引为 `idx` 的行进入视口所需的滚动量（键盘上下移动时用）。
pub fn scroll_to_row(current: f32, idx: usize, count: usize, row_h: f32, max_h: f32) -> f32 {
    let (_, _, max_scroll) = list_metrics(count, row_h, max_h);
    let top = 2.0 + idx as f32 * (row_h + LIST_GAP);
    let bottom = top + row_h;
    let mut s = current;
    if top - 2.0 < s {
        s = top - 2.0;
    } else if bottom + 2.0 > s + max_h {
        s = bottom + 2.0 - max_h;
    }
    s.clamp(0.0, max_scroll)
}

// ---------------------------------------------------------------------------
// 主页面几何
// ---------------------------------------------------------------------------

/// 自绘标题条（无系统标题栏）的逻辑高度：玻璃亮沿之内顶部的一条可拖动区域。
/// 左边是品牌标记 + 窗口标题，右边是最小化/最大化(还原)/关闭三个自绘按钮；
/// 除按钮外整条都能拖动窗口。主界面/编辑页的所有内容整体下移这么多（含滚动内容）。
pub const CAPTION_STRIP_H: f32 = 38.0;
/// 标题条右侧窗口按钮：宽 44、高 30，垂直居中，距右缘 8。
pub const CAPTION_BTN_W: f32 = 44.0;
pub const CAPTION_BTN_H: f32 = 30.0;
pub const CAPTION_BTN_RIGHT: f32 = 8.0;

/// 自绘标题条的几何：整条拖动区 + 三个窗口按钮（逻辑坐标，随窗口宽度贴右）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptionButtons {
    pub bar: Rect,
    pub minimize: Rect,
    pub maximize: Rect,
    pub close: Rect,
}

impl CaptionButtons {
    pub fn new(width: f32) -> Self {
        let width = width.max(0.0);
        let bar = Rect::new(0.0, 0.0, width, CAPTION_STRIP_H);
        let top = ((CAPTION_STRIP_H - CAPTION_BTN_H) / 2.0).round();
        let right = width - CAPTION_BTN_RIGHT;
        let close = Rect::new(right - CAPTION_BTN_W, top, CAPTION_BTN_W, CAPTION_BTN_H);
        let maximize = Rect::new(close.x - CAPTION_BTN_W, top, CAPTION_BTN_W, CAPTION_BTN_H);
        let minimize = Rect::new(maximize.x - CAPTION_BTN_W, top, CAPTION_BTN_W, CAPTION_BTN_H);
        Self { bar, minimize, maximize, close }
    }

    /// 按钮命中（只在标题条范围内，窗口很窄时按钮即便几何越界也不命中）。
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        if !self.bar.contains(x, y) {
            return None;
        }
        if self.close.contains(x, y) {
            Some(Hit::WinClose)
        } else if self.maximize.contains(x, y) {
            Some(Hit::WinMaximize)
        } else if self.minimize.contains(x, y) {
            Some(Hit::WinMinimize)
        } else {
            None
        }
    }

    /// 是否位于拖动区：在标题条内且不在任何窗口按钮上。
    pub fn is_drag_at(&self, x: f32, y: f32) -> bool {
        self.bar.contains(x, y) && self.hit(x, y).is_none()
    }
}

/// 用户拖动窗口边缘缩放时的最小逻辑尺寸（由 `WM_GETMINMAXINFO.ptMinTrackSize` 落实）。
///
/// 这是「主界面首屏不出现整页滚动」的下限，不是拍脑袋的防崩值：
/// - 宽 1000：内容宽 968，刚好越过 Hero 的上下堆叠断点（内容宽 < 960 时堆叠会额外增高）；
///   四槽位保持一行，模型与连接信息并排，三列工作台也不会挤到详情大量换行。
/// - 高 720：在最小宽度下，工作台自身的最小高度（列表最小视口 / 详情自然高度）加上标题条、
///   Hero 与底栏后，底栏仍完整留在首屏内。程序化创建 / 测试仍可用更小尺寸，靠整页滚动兜底。
pub const MIN_TRACK_W: f32 = 1000.0;
pub const MIN_TRACK_H: f32 = 720.0;

/// 桌面级布局：无固定内容宽度、无居中容器，全部内容随窗口宽高流体铺满。
pub const PAGE_PAD_X: f32 = 16.0;
pub const PAGE_TOP: f32 = 10.0;
/// 早期版本独立工具条的高度（仅保留给旧调用方/文档引用；新布局把徽章与刷新并入标题条）。
pub const TOPBAR_H: f32 = 32.0;
pub const TOPBAR_GAP: f32 = 8.0;
pub const HERO_GAP: f32 = 12.0;
pub const BOTTOM_PAD: f32 = 12.0;
pub const MIN_APP_W: f32 = 320.0;
pub const WB_HEAD_H: f32 = 60.0;
pub const HERO_PAD_X: f32 = 32.0;
/// 紧凑 Hero：上下内边距、eyebrow 行、标题/连接信息栅格、可选槽位的紧凑参数。
pub const HERO_PAD_TOP: f32 = 12.0;
pub const HERO_PAD_BOTTOM: f32 = 12.0;
pub const HERO_EYEBROW_H: f32 = 16.0;
pub const HERO_EYEBROW_GAP: f32 = 4.0;
pub const HERO_COL_GAP: f32 = 28.0;
pub const HERO_DETAIL_LABEL_W: f32 = 76.0;
pub const HERO_DETAIL_VALUE_GAP: f32 = 10.0;
pub const HERO_DETAIL_ROW_H: f32 = 18.0;
pub const HERO_DETAIL_GAP: f32 = 4.0;
pub const HERO_STACK_GAP: f32 = 7.0;
pub const HERO_SLOTS_LABEL_W: f32 = 88.0;
pub const HERO_SLOTS_MIN_W: f32 = 180.0;
pub const HERO_SLOTS_GAP: f32 = 18.0;
pub const HERO_SLOT_H: f32 = 33.0;
pub const HERO_SLOT_ROW_GAP: f32 = 8.0;
pub const HERO_SLOTS_DIVIDER_GAP: f32 = 10.0;
pub const HERO_SLOTS_TOP_GAP: f32 = 8.0;
/// 不含槽位的最小 Hero 高度（单行模型 + 连接信息 + 上下内边距）。
pub const HERO_MIN_H: f32 = 84.0;
pub const DECK_H: f32 = 86.0;

#[derive(Clone, Debug, Default)]
pub struct MainGeometry {
    pub width: f32,
    pub height: f32,
    pub app_x: f32,
    pub app_w: f32,
    pub content_height: f32,
    pub scroll: f32,
    pub max_scroll: f32,

    pub topbar: Rect,
    pub session_badge: Rect,
    pub refresh_btn: Rect,

    pub hero: Rect,
    /// 主内容起始行（eyebrow 顶部 y）。
    pub hero_eyebrow_y: f32,
    pub hero_warning: Option<Rect>,
    /// Hero 主区（eyebrow 下方的主模型 + 连接信息）整体矩形。
    pub hero_grid: Rect,
    /// 窄窗口下主模型与连接信息分两行堆叠（宽屏时左右并排）。
    pub hero_stacked: bool,
    /// 主模型实际字号（逻辑 px）：紧凑但保持 Georgia 展示感，宽屏封顶 36。
    pub hero_model_px: f32,
    /// 右侧（窄屏为下方）Base URL / 认证 Key 两行的区域。
    pub hero_details: Rect,
    /// 槽位区域整体（None 表示没有槽位）。
    pub hero_slots: Option<Rect>,
    pub hero_slot_rects: Vec<Rect>,

    pub workbench: Rect,
    pub wb_head: Rect,
    pub add_btn: Rect,
    pub wb_grid: Rect,
    pub providers_col: Rect,
    pub models_col: Rect,
    pub details_col: Rect,
    pub prov_head: Rect,
    pub prov_list: Rect,
    pub edit_btn: Rect,
    pub delete_btn: Rect,
    pub library_actions: Rect,
    pub prov_rows: Vec<Rect>,
    pub prov_scroll: f32,
    pub prov_viewport_h: f32,
    pub prov_natural_h: f32,
    pub model_head: Rect,
    pub model_list: Rect,
    pub model_rows: Vec<Rect>,
    pub model_scroll: f32,
    pub model_viewport_h: f32,
    pub model_natural_h: f32,
    pub details_head: Rect,
    pub details_body: Rect,

    pub deck: Rect,
    pub undo_btn: Rect,
    pub test_btn: Rect,
    pub apply_btn: Rect,
    pub deck_status: Rect,
}

fn btn_width(label: &str, icon: Option<f32>, pad_x: f32, font: f32, gap: f32) -> f32 {
    let text = est_width(label, font).ceil();
    let icon_w = icon.map(|i| i + gap).unwrap_or(0.0);
    (text + icon_w + pad_x * 2.0 + 2.0).ceil()
}

/// 主模型字号：随内容宽度温和放大（默认窗口约 31px，宽屏最高 36px）。
/// 早期版本用 50–76px 的展示大字，深色配置卡占据约四分之一窗口高度；现在改为紧凑的
/// 配置摘要条——模型名仍是视觉焦点，但把纵向空间还给真正承载操作的列表工作台。
pub fn hero_model_font(app_w: f32) -> f32 {
    (app_w * 0.026).clamp(24.0, 36.0)
}

/// 标题条内「刷新」胶囊的推荐宽度（字体/图标/内边距与绘制层一致，最小 64）。
pub fn caption_refresh_width() -> f32 {
    btn_width("刷新", Some(16.0), 12.0, 13.0, 6.0).max(64.0)
}

/// 标题条内会话徽章的最大宽度（最长文案「状态待确认 · 暂不可写入」+ 圆点与内边距）。
/// 标题可占宽度据此预留，窄窗口时标题先省略，绝不与右侧控件叠字。
pub fn caption_badge_reserve() -> f32 {
    (est_width("状态待确认 · 暂不可写入", 13.0).ceil() + 56.0).max(44.0)
}

/// 紧凑 Hero 何时改为上下堆叠：应用内容宽不足 960 逻辑 px 时，右侧连接信息移到模型名下方。
pub fn hero_stacked(app_w: f32) -> bool {
    app_w < 960.0
}

impl MainGeometry {
    pub fn new(width: f32, height: f32, vm: &MainVm, requested_scroll: f32) -> Self {
        let mut g = MainGeometry {
            width,
            height,
            ..Default::default()
        };
        // 通栏流体：不再有固定 1180 容器，窗口多宽内容就多宽（只留左右 16px 呼吸边）。
        let app_w = (width - PAGE_PAD_X * 2.0).max(MIN_APP_W);
        let app_x = ((width - app_w) / 2.0).max(0.0);
        g.app_x = app_x;
        g.app_w = app_w;

        // ---------------- 标题条内的状态/刷新（不再单独占一行） ----------------
        // 左侧是自绘品牌+标题、右侧是三个窗口按钮；会话守护徽章与刷新按钮嵌在两者之间，
        // 与标题条垂直居中。几何固定在窗口顶部，不随页面/列表滚动。
        g.topbar = Rect::new(0.0, 0.0, width, CAPTION_STRIP_H);
        let cb = CaptionButtons::new(width);
        let refresh_w = caption_refresh_width();
        let refresh_h = 28.0_f32.min(CAPTION_STRIP_H - 6.0);
        let controls_right = cb.minimize.x - 10.0;
        g.refresh_btn = Rect::new(
            controls_right - refresh_w,
            (CAPTION_STRIP_H - refresh_h) / 2.0,
            refresh_w,
            refresh_h,
        );
        // Semibold 13px 的 CJK 实际字宽比 est_width 略大，且 ClearType 有亚像素取整；
        // 预留 56px（圆点 8 + 间隙 9 + 左右内边距 18 + 余量）避免徽章被省略。
        let badge_h = 26.0_f32.min(CAPTION_STRIP_H - 6.0);
        let badge_w = (est_width(&vm.guard_badge, 13.0).ceil() + 56.0).max(44.0);
        g.session_badge = Rect::new(
            g.refresh_btn.x - 8.0 - badge_w,
            (CAPTION_STRIP_H - badge_h) / 2.0,
            badge_w,
            badge_h,
        );
        // 页面内容紧跟标题条：原独立的 32px 工具条 + 8px 间距已并入标题条，省下 40px 纵向空间。
        let mut y = CAPTION_STRIP_H + PAGE_TOP;

        // ---------------- Hero：紧凑的当前配置摘要条 ----------------
        let inner_x = app_x + HERO_PAD_X;
        let inner_w = app_w - HERO_PAD_X * 2.0;
        let mut hy = HERO_PAD_TOP; // 相对 hero 顶部
        g.hero_eyebrow_y = y + hy;
        hy += HERO_EYEBROW_H + HERO_EYEBROW_GAP;
        // 警告条（仅在存在未完成写入/读取失败时出现，会按内容增高）。
        let warning = vm.hero.warning.as_ref().filter(|w| !w.trim().is_empty()).map(|w| {
            let text_w = inner_w - 24.0 - 26.0;
            let lines = est_lines(w, text_w, 13.0) as f32;
            let h = 18.0 + 2.0 + lines * 19.5;
            let r = Rect::new(inner_x, y + hy, inner_w, h);
            hy += h + 10.0;
            r
        });
        g.hero_warning = warning;
        let grid_top = hy;
        let stacked = hero_stacked(app_w);
        let model_font = hero_model_font(app_w);
        let model_lh = model_font * 1.12;
        // 宽屏：左 52% 放主模型，右侧放连接信息；窄屏：连接信息落在模型下方。
        let left_w = if stacked {
            inner_w
        } else {
            ((inner_w - HERO_COL_GAP) * 0.52).max(260.0)
        };
        let right_w = if stacked {
            inner_w
        } else {
            (inner_w - HERO_COL_GAP - left_w).max(120.0)
        };
        let right_x = if stacked { inner_x } else { inner_x + left_w + HERO_COL_GAP };
        let model_lines = est_lines(&vm.hero.model, left_w, model_font * 0.62).max(1) as f32;
        let left_h = model_lines * model_lh;
        let detail_top_rel = if stacked { grid_top + left_h + HERO_STACK_GAP } else { grid_top };
        let value_w = (right_w - HERO_DETAIL_LABEL_W - HERO_DETAIL_VALUE_GAP).max(60.0);
        let base_lines = est_lines(&vm.hero.base_url, value_w, 11.5 * 0.64).max(1) as f32;
        let auth_lines = est_lines(&vm.hero.auth_text, value_w, 11.5 * 0.64).max(1) as f32;
        let right_h = (base_lines + auth_lines) * HERO_DETAIL_ROW_H + HERO_DETAIL_GAP;
        let grid_h = if stacked { left_h + HERO_STACK_GAP + right_h } else { left_h.max(right_h) };
        g.hero_grid = Rect::new(inner_x, y + grid_top, inner_w, grid_h);
        g.hero_stacked = stacked;
        g.hero_model_px = model_font;
        g.hero_details = Rect::new(right_x, y + detail_top_rel, right_w, right_h);
        hy = grid_top + grid_h;

        // 可选槽位：紧凑的单行键值小格。不再固定左侧 188px 标签列 + 205px 最小格宽，
        // 标签列只留 88px，常见 4 个槽位在默认窗口一行排开；更多槽位按可用宽度自动换行。
        if !vm.hero.slots.is_empty() {
            let avail = (inner_w - HERO_SLOTS_LABEL_W - 12.0).max(120.0);
            let cols = (((avail + HERO_SLOTS_GAP) / (HERO_SLOTS_MIN_W + HERO_SLOTS_GAP)).floor() as usize)
                .clamp(1, vm.hero.slots.len());
            let col_w = (avail - (cols as f32 - 1.0) * HERO_SLOTS_GAP) / cols as f32;
            let rows = (vm.hero.slots.len() + cols - 1) / cols;
            let block_h = rows as f32 * HERO_SLOT_H + (rows as f32 - 1.0) * HERO_SLOT_ROW_GAP;
            let divider_y = hy + HERO_SLOTS_DIVIDER_GAP;
            let slots_top = divider_y + HERO_SLOTS_TOP_GAP;
            g.hero_slots = Some(Rect::new(inner_x, y + slots_top, inner_w, block_h));
            for (i, _) in vm.hero.slots.iter().enumerate() {
                let col = i % cols;
                let row = i / cols;
                g.hero_slot_rects.push(Rect::new(
                    inner_x + HERO_SLOTS_LABEL_W + 12.0 + col as f32 * (col_w + HERO_SLOTS_GAP),
                    y + slots_top + row as f32 * (HERO_SLOT_H + HERO_SLOT_ROW_GAP),
                    col_w,
                    HERO_SLOT_H,
                ));
            }
            hy = slots_top + block_h;
        }
        let hero_h = (hy + HERO_PAD_BOTTOM).max(HERO_MIN_H);
        g.hero = Rect::new(app_x, y, app_w, hero_h);
        y += hero_h + HERO_GAP;

        // ---------------- Workbench ----------------
        let wb_x = app_x;
        let wb_w = app_w;
        let wb_head = Rect::new(wb_x + 1.0, y + 1.0, wb_w - 2.0, WB_HEAD_H);
        g.wb_head = wb_head;
        let add_w = btn_width("新增供应商", Some(18.0), 16.0, 14.0, 8.0);
        let add_h = 40.0;
        g.add_btn = Rect::new(
            wb_head.right() - 24.0 - add_w,
            wb_head.cy() - add_h / 2.0,
            add_w,
            add_h,
        );
        let grid_top_y = wb_head.bottom();
        let grid_x0 = wb_x + 1.0;
        let grid_w0 = wb_w - 2.0;
        // 列宽随窗口流体分配：供应商 220–300、模型 250–420、详情吃剩余。
        let prov_w = (grid_w0 * 0.20).clamp(220.0, 300.0);
        let model_w = (grid_w0 * 0.24).clamp(250.0, 420.0);
        let details_w = (grid_w0 - prov_w - model_w).max(0.0);

        // ---- 先量自然高度（窗口不够高时的最小布局） ----
        let n_prov = vm.providers.len();
        let n_model = vm.models.len();
        let prov_vp_nat = list_metrics(n_prov, PROVIDER_ROW_H, PROVIDER_LIST_MIN_H).1;
        let model_vp_nat = list_metrics(n_model, MODEL_ROW_H, MODEL_LIST_MIN_H).1;
        let details_body_w = (details_w - 52.0).max(0.0);
        let details_body_nat = details_body_height(details_body_w, vm.details.as_ref());
        // 各列除视口外的固定占高：
        // 供应商 = 顶 12 + 标题 20 + 间距 6 + 列表上下内衬 4 + 列表-动作间距 8 + 动作区 40 + 底 12 = 102；
        // 清单顶部到列顶：list_top(36)+viewport+4+8+40+12 = 100 + viewport。
        const PROV_CHROME_H: f32 = 100.0;
        const MODEL_CHROME_H: f32 = 52.0; // list_top(36) + 4 + pad 12
        const DETAILS_CHROME_H: f32 = 50.0; // 12 + 标题 20 + 6 + 底 12
        let natural_grid_h = (PROV_CHROME_H + prov_vp_nat)
            .max(MODEL_CHROME_H + model_vp_nat)
            .max(DETAILS_CHROME_H + details_body_nat);
        // ---- 纵向撑满：剩余高度全部给列表视口，让工作台一直铺到窗口底部 ----
        let avail_grid_h = height - (grid_top_y + DECK_H + 1.0 + BOTTOM_PAD);
        let grid_h = natural_grid_h.max(avail_grid_h);

        // 供应商列
        {
            let cap = if n_prov == 0 { 0.0 } else { (grid_h - PROV_CHROME_H).max(0.0) };
            let (natural, viewport, _) = list_metrics(n_prov, PROVIDER_ROW_H, cap);
            g.prov_natural_h = natural;
            g.prov_viewport_h = viewport;
            g.prov_scroll = clamp_list_scroll(vm.prov_scroll, n_prov, PROVIDER_ROW_H, viewport);
            let col = Rect::new(grid_x0, grid_top_y, prov_w, grid_h);
            g.providers_col = col;
            g.prov_head = Rect::new(col.x + 24.0, col.y + 12.0, (col.w - 48.0).max(0.0), 20.0);
            let list_top = col.y + 36.0;
            g.prov_list = Rect::new(
                col.x + 22.0,
                list_top,
                (col.w - 44.0).max(0.0),
                viewport + 4.0,
            );
            for i in 0..n_prov {
                let row_y = list_top + 2.0 + i as f32 * (PROVIDER_ROW_H + LIST_GAP) - g.prov_scroll;
                g.prov_rows
                    .push(Rect::new(col.x + 24.0, row_y, (col.w - 48.0).max(0.0), PROVIDER_ROW_H));
            }
            let actions_top = g.prov_list.bottom() + 8.0;
            g.library_actions = Rect::new(col.x + 24.0, actions_top, (col.w - 48.0).max(0.0), 40.0);
            let edit_w = btn_width("编辑", Some(16.0), 10.0, 13.0, 6.0);
            let del_w = btn_width("删除", Some(16.0), 10.0, 13.0, 6.0);
            g.edit_btn = Rect::new(col.x + 24.0, actions_top + 4.0, edit_w, 32.0);
            g.delete_btn = Rect::new(g.edit_btn.right() + 2.0, actions_top + 4.0, del_w, 32.0);
        }
        // 模型列
        {
            let cap = if n_model == 0 { 0.0 } else { (grid_h - MODEL_CHROME_H).max(0.0) };
            let (natural, viewport, _) = list_metrics(n_model, MODEL_ROW_H, cap);
            g.model_natural_h = natural;
            g.model_viewport_h = viewport;
            g.model_scroll = clamp_list_scroll(vm.model_scroll, n_model, MODEL_ROW_H, viewport);
            let col = Rect::new(grid_x0 + prov_w, grid_top_y, model_w, grid_h);
            g.models_col = col;
            g.model_head = Rect::new(col.x + 20.0, col.y + 12.0, (col.w - 40.0).max(0.0), 20.0);
            let list_top = col.y + 36.0;
            g.model_list = Rect::new(
                col.x + 20.0,
                list_top,
                (col.w - 40.0).max(0.0),
                viewport + 4.0,
            );
            for i in 0..n_model {
                let row_y = list_top + 2.0 + i as f32 * (MODEL_ROW_H + LIST_GAP) - g.model_scroll;
                g.model_rows
                    .push(Rect::new(col.x + 22.0, row_y, (col.w - 44.0).max(0.0), MODEL_ROW_H));
            }
        }
        // 详情列
        {
            let col = Rect::new(grid_x0 + prov_w + model_w, grid_top_y, details_w, grid_h);
            g.details_col = col;
            g.details_head = Rect::new(col.x + 24.0, col.y + 12.0, (col.w - 52.0).max(0.0), 20.0);
            let body_w = (col.w - 52.0).max(0.0);
            let body_h = details_body_height(body_w, vm.details.as_ref());
            g.details_body = Rect::new(col.x + 24.0, col.y + 38.0, body_w, body_h);
        }
        g.wb_grid = Rect::new(grid_x0, grid_top_y, grid_w0, grid_h);

        // ---------------- 底栏 ----------------
        let deck_top = grid_top_y + grid_h;
        g.deck = Rect::new(wb_x + 1.0, deck_top, wb_w - 2.0, DECK_H);
        // 按钮（右对齐）
        let apply_label = "应用所选模型到 Claude";
        let apply_w = btn_width(apply_label, Some(18.0), 20.0, 14.0, 8.0).max(120.0);
        let test_label = if vm.checking { "取消检测" } else { "测试所选 Key" };
        let test_w = btn_width(test_label, Some(18.0), 14.0, 14.0, 8.0).max(100.0);
        let undo_w = btn_width("撤销上次切换", Some(18.0), 14.0, 14.0, 8.0).max(120.0);
        let apply_h = 42.0;
        let small_h = 40.0;
        let actions_right = g.deck.right() - 24.0;
        let cy_deck = g.deck.cy();
        g.apply_btn = Rect::new(actions_right - apply_w, cy_deck - apply_h / 2.0, apply_w, apply_h);
        g.test_btn = Rect::new(g.apply_btn.x - 8.0 - test_w, cy_deck - small_h / 2.0, test_w, small_h);
        g.undo_btn = Rect::new(g.test_btn.x - 8.0 - undo_w, cy_deck - small_h / 2.0, undo_w, small_h);
        g.deck_status = Rect::new(
            g.deck.x + 28.0,
            cy_deck - 33.0,
            (g.undo_btn.x - 22.0 - (g.deck.x + 28.0)).max(80.0),
            66.0,
        );
        let wb_h = 1.0 + WB_HEAD_H + grid_h + DECK_H + 1.0;
        g.workbench = Rect::new(app_x, wb_head.y - 1.0, app_w, wb_h);
        let wb_top = g.workbench.y;

        g.content_height = wb_top + wb_h + BOTTOM_PAD;
        g.max_scroll = (g.content_height - height).max(0.0);
        g.scroll = requested_scroll.clamp(0.0, g.max_scroll);
        if g.scroll != 0.0 {
            g.shift(-g.scroll);
        }
        g
    }

    /// 把主界面几何整体纵向平移（供编辑页复用顶栏几何、使顶栏随整页滚动）。
    pub fn shift(&mut self, dy: f32) {
        // 顶栏（徽章/刷新）固定在标题条内，不随页面滚动；其余内容整体平移。
        for r in [
            &mut self.hero,
            &mut self.hero_grid,
            &mut self.workbench,
            &mut self.wb_head,
            &mut self.add_btn,
            &mut self.wb_grid,
            &mut self.providers_col,
            &mut self.models_col,
            &mut self.details_col,
            &mut self.prov_head,
            &mut self.prov_list,
            &mut self.edit_btn,
            &mut self.delete_btn,
            &mut self.library_actions,
            &mut self.model_head,
            &mut self.model_list,
            &mut self.details_head,
            &mut self.details_body,
            &mut self.deck,
            &mut self.undo_btn,
            &mut self.test_btn,
            &mut self.apply_btn,
            &mut self.deck_status,
        ] {
            r.y += dy;
        }
        self.hero_eyebrow_y += dy;
        self.hero_details.y += dy;
        if let Some(r) = &mut self.hero_warning {
            r.y += dy;
        }
        if let Some(r) = &mut self.hero_slots {
            r.y += dy;
        }
        for r in self.hero_slot_rects.iter_mut() {
            r.y += dy;
        }
        for r in self.prov_rows.iter_mut() {
            r.y += dy;
        }
        for r in self.model_rows.iter_mut() {
            r.y += dy;
        }
    }

    /// 列表行实际可见矩形（被列表视口裁剪）。
    pub fn visible_prov_row(&self, idx: usize) -> Option<Rect> {
        let r = *self.prov_rows.get(idx)?;
        let clipped = r.clamp_height(self.prov_list.y, self.prov_list.bottom());
        if clipped.h >= 1.0 { Some(clipped) } else { None }
    }

    pub fn visible_model_row(&self, idx: usize) -> Option<Rect> {
        let r = *self.model_rows.get(idx)?;
        let clipped = r.clamp_height(self.model_list.y, self.model_list.bottom());
        if clipped.h >= 1.0 { Some(clipped) } else { None }
    }

    /// 顶部导航命中（不随滚动裁剪）。
    pub fn top_hit(&self, x: f32, y: f32, vm: &MainVm) -> Option<Hit> {
        if self.refresh_btn.contains(x, y) && vm.enabled.refresh {
            return Some(Hit::Refresh);
        }
        None
    }

    /// 页面内容命中测试（逻辑坐标，已含滚动）。`y_off` 为滚动条修正由 `scroll` 处理。
    pub fn hit(&self, x: f32, y: f32, vm: &MainVm) -> Option<Hit> {
        // 列表优先（被裁剪视口限制）
        if self.prov_list.contains(x, y) {
            for (i, r) in self.prov_rows.iter().enumerate() {
                if self.visible_prov_row(i).is_some() && r.contains(x, y) {
                    return Some(Hit::ProviderRow(i));
                }
            }
            return None;
        }
        if self.model_list.contains(x, y) {
            for (i, r) in self.model_rows.iter().enumerate() {
                if self.visible_model_row(i).is_some() && r.contains(x, y) {
                    return Some(Hit::ModelRow(i));
                }
            }
            return None;
        }
        let en = &vm.enabled;
        if self.refresh_btn.contains(x, y) && en.refresh {
            return Some(Hit::Refresh);
        }
        if self.add_btn.contains(x, y) && en.add {
            return Some(Hit::AddProvider);
        }
        if self.edit_btn.contains(x, y) && en.edit {
            return Some(Hit::EditProvider);
        }
        if self.delete_btn.contains(x, y) && en.delete {
            return Some(Hit::DeleteProvider);
        }
        if self.undo_btn.contains(x, y) && en.undo {
            return Some(Hit::Undo);
        }
        if self.test_btn.contains(x, y) && en.test {
            return Some(Hit::Test);
        }
        if self.apply_btn.contains(x, y) && en.apply {
            return Some(Hit::Apply);
        }
        None
    }

    /// 键盘焦点环的矩形（主页面）。
    pub fn focus_rect(&self, f: Focus, vm: &MainVm) -> Option<Rect> {
        Some(match f {
            Focus::Refresh => self.refresh_btn,
            Focus::AddProvider => self.add_btn,
            Focus::EditProvider => self.edit_btn,
            Focus::DeleteProvider => self.delete_btn,
            Focus::Undo => self.undo_btn,
            Focus::Test => self.test_btn,
            Focus::Apply => self.apply_btn,
            Focus::ProviderList => {
                let idx = vm.selected_provider.unwrap_or(0);
                *self.prov_rows.get(idx)?
            }
            Focus::ModelList => {
                let idx = vm.selected_model.unwrap_or(0);
                *self.model_rows.get(idx)?
            }
            _ => return None,
        })
    }
}

/// 详情区块高度（纯估算，供几何与绘制共用）。
pub fn details_body_height(width: f32, d: Option<&DetailsVm>) -> f32 {
    let Some(d) = d else {
        return 132.0;
    };
    let name_lines = est_lines(&d.name, width - 12.0, 19.0) as f32;
    let mut h = 16.5 + 1.0 + name_lines * 25.65 + 6.0 + 16.5 + 12.0;
    // 2 列 grid，列间距 22
    let col_w = (width - 22.0) * 0.50;
    // wide 项：Base URL / Messages 端点 / 模型列表地址
    h += 16.5 + 2.0 + est_lines(&d.base_url, width, 12.0 * 0.62) as f32 * 19.2;
    h += 10.0;
    h += 16.5 + 2.0 + est_lines(&d.messages_endpoint, width, 12.0 * 0.62) as f32 * 19.2;
    h += 10.0;
    // 认证方式 | API Key
    let row_h = (16.5f32 + 2.0 + 13.5 * 1.55)
        .max(16.5f32 + 2.0 + (est_lines(&d.masked_key, col_w, 12.0 * 0.62) as f32) * 19.2);
    h += row_h;
    h += 10.0;
    // 模型数（半栏宽度，标签 11px + 值 13.5px，1.55 行高）
    h += 16.5 + 2.0 + 13.5 * 1.55;
    h += 10.0;
    let models_text = match &d.models_url {
        Some(u) => format!("{u}/models"),
        None => "未单独设置（沿用主 Base URL 的 /v1/models）".to_string(),
    };
    let models_w = if d.models_url.is_some() { width - 80.0 } else { width };
    h += 16.5 + 2.0 + est_lines(&models_text, models_w, 12.0 * 0.62) as f32 * 19.2;
    h
}

// ---------------------------------------------------------------------------
// 编辑页几何
// ---------------------------------------------------------------------------

/// 编辑页引导语的最大换行宽度（通栏表单里保持舒适的阅读行长）。
pub const EDITOR_LEAD_MAX_W: f32 = 620.0;
pub const EDITOR_HERO_PAD_X: f32 = 32.0;
pub const EDITOR_BODY_PAD_X: f32 = 32.0;
pub const SECTION_HEAD_W: f32 = 184.0;
pub const SECTION_GAP: f32 = 28.0;
pub const FIELD_GAP: f32 = 13.0;
pub const INPUT_H: f32 = 44.0;
/// 认证凭据区标签行里的「复制 Key」小胶囊高度（比 44px 的输入框矮，只占标签行）。
pub const COPY_BTN_H: f32 = 24.0;
pub const TEXTAREA_H: f32 = 176.0;
pub const EDITOR_LEAD: &str =
    "更新连接信息与模型目录。保存只写入本工具的供应商库，不会改动 Claude 配置。";
pub const EDITOR_NOTE: &str =
    "拉取结果只填入当前编辑框；保存只会更新本工具的供应商库，不会修改 Claude 配置。";

#[derive(Clone, Debug, Default)]
pub struct EditorGeometry {
    pub width: f32,
    pub height: f32,
    pub app_x: f32,
    pub app_w: f32,
    pub content_height: f32,
    pub scroll: f32,
    pub max_scroll: f32,

    pub card: Rect,
    pub hero: Rect,
    pub eyebrow_y: f32,
    /// 标题顶部 y 与字号。
    pub title_y: f32,
    pub title_font: f32,
    /// 引导语顶部 y。
    pub lead_y: f32,

    /// 三个表单 section 的完整矩形（含上下 padding）。
    pub sec1: Rect,
    pub sec2: Rect,
    pub sec3: Rect,
    pub s1_head: Rect,
    pub s1_fields: Rect,
    pub s2_head: Rect,
    pub s2_fields: Rect,
    pub s3_head: Rect,
    pub s3_fields: Rect,

    pub name_label: Rect,
    pub name: Rect,
    pub name_hint: Rect,
    pub url_label: Rect,
    pub url: Rect,
    pub url_hint: Rect,
    pub models_url_label: Rect,
    pub models_url: Rect,
    pub models_url_hint: Rect,

    pub auth_label: Rect,
    pub auth: Rect,
    pub key_label_row: Rect,
    pub key_label: Rect,
    pub copy_btn: Rect,
    pub key: Rect,
    pub key_hint: Rect,

    pub models_label: Rect,
    pub models: Rect,
    pub fetch_aside: Rect,
    pub fetch_btn: Rect,
    pub fetch_status: Option<Rect>,
    pub aside_caption: Rect,

    pub footer: Rect,
    pub error: Option<Rect>,
    pub note: Rect,
    pub cancel_btn: Rect,
    pub save_btn: Rect,
}

impl EditorGeometry {
    pub fn new(width: f32, height: f32, vm: &EditorVm, requested_scroll: f32) -> Self {
        let mut g = EditorGeometry {
            width,
            height,
            ..Default::default()
        };
        // 通栏流体：与主界面一致，app_x = 16、app_w = width - 32（无固定 1180 上限、不居中）。
        let app_w = (width - PAGE_PAD_X * 2.0).max(MIN_APP_W);
        let app_x = ((width - app_w) / 2.0).max(0.0);
        g.app_x = app_x;
        g.app_w = app_w;
        let inner_w = app_w - 64.0;
        let inner_x = app_x + 32.0;

        // Hero 文字估算
        let title_font = (width * 0.021).clamp(24.0, 30.0);
        let title_lines = est_lines(&vm.title, inner_w, title_font * 0.96) as f32;
        let lead_lines = est_lines(EDITOR_LEAD, EDITOR_LEAD_MAX_W.min(inner_w), 13.5) as f32;
        let hero_h = 17.0 + 17.5 + 8.0 + title_lines * title_font * 1.27 + 5.0 + lead_lines * 21.6 + 15.0;
        let title_y = 17.0 + 17.5 + 8.0;
        let lead_y = title_y + title_lines * title_font * 1.27 + 5.0;

        // 滚动后统一平移，所以先用自然坐标从 y=0 开始（页面顶部 padding 18 之后作为 card 顶部）。
        let card_x = app_x;
        let _card_y = PAGE_TOP;
        // 先量出 footer 与各 section 的高度（只依赖 y 偏移的内部相对量）
        let fields_w = inner_w - SECTION_HEAD_W - SECTION_GAP;
        let fields_x = inner_x + SECTION_HEAD_W + SECTION_GAP;

        // ---- 头部文字（用于估高） ----
        let head_height = |_h3: &str, p: &str| -> f32 {
            let p_lines = est_lines(p, SECTION_HEAD_W, 12.5) as f32;
            20.5 + 17.0 * 1.4 + 5.0 + p_lines * 20.625
        };

        // ---- 第一节：连接信息 ----
        let s1_head_p = "给供应商起个名字，并填写 Claude Code 要访问的兼容地址。";
        let s1_head_h = head_height("连接信息", s1_head_p);
        let row_w = fields_w;
        let mut name_w = ((row_w - 16.0) * 0.58 / 2.0).max(170.0);
        if name_w > row_w - 16.0 - 170.0 {
            name_w = (row_w - 16.0 - 170.0).max(120.0);
        }
        let url_w = (row_w - 16.0 - name_w).max(0.0);
        // 先以相对 y 计算
        let s1_top_rel = 0.0;
        let s1_label_y = 17.0f32; // 相对第一节顶部（padding 17 之后）
        let name_label_rel = s1_label_y;
        let name_rel = name_label_rel + 19.5 + 5.0;
        let name_hint_rel = name_rel + 44.0 + 4.0;
        let name_hint_h = est_lines("用于区分不同供应商，仅保存在本地。", name_w, 12.0) as f32 * 18.6;
        let name_group_h = 24.5 + 44.0 + 4.0 + name_hint_h;
        // url hint
        let url_hint_text = "勿以 /v1 结尾；Claude Code 会追加 /v1/messages。";
        let url_hint_h = est_lines(url_hint_text, url_w, 12.0) as f32 * 18.6;
        let url_group_h = 24.5 + 44.0 + 4.0 + url_hint_h;
        let row1_h = name_group_h.max(url_group_h);
        let models_url_label_rel = s1_label_y + row1_h + FIELD_GAP;
        let models_url_rel = models_url_label_rel + 24.5;
        let models_url_hint_text =
            "可填基址（如 https://api.minimax.cn/v1）或完整 /v1/models；只用于本工具拉取模型目录，不会写入 Claude 配置。";
        let models_url_hint_rel = models_url_rel + 44.0 + 4.0;
        let models_url_hint_h =
            est_lines(models_url_hint_text, fields_w, 12.0) as f32 * 18.6;
        let s1_fields_h = models_url_hint_rel + models_url_hint_h - s1_label_y;
        let s1_h = 17.0 + s1_fields_h.max(s1_head_h) + 15.0;
        let s1_top = hero_h;
        let _ = s1_top_rel;

        // ---- 第二节：认证凭据 ----
        let s2_head_p = "按供应商的 Anthropic 兼容文档，选择认证方式并填写对应凭据。";
        let s2_head_h = head_height("认证凭据", s2_head_p);
        let s2_top_rel = s1_top + s1_h + 1.0;
        let s2_fields_top_rel = s2_top_rel + 15.0;
        let auth_w = 264.0f32.min((fields_w - 16.0) * 0.5).max(120.0);
        let key_w = (fields_w - 16.0 - auth_w).max(0.0);
        // 认证方式与 API Key 是同一行的两个字段：两枚标签共用一条基线，两只 44px 输入框
        // 顶边也严格相等。旧布局把「复制 Key」做成 44px 高并与标签同排，导致 API Key 标签
        // 下沉 11.5px、输入框整体比认证方式低 22.5px；现在复制按钮缩成标签行内的 24px 小胶囊，
        // 不再占据输入框所在行。
        let auth_label_rel = s2_fields_top_rel;
        let auth_rel = auth_label_rel + 24.5;
        let key_label_rel = s2_fields_top_rel;
        let key_rel = key_label_rel + 24.5;
        let key_label_row_rel =
            key_label_rel - (COPY_BTN_H - 19.5) / 2.0; // 24px 按钮与 19.5px 标签行垂直居中对齐
        let key_hint_rel = key_rel + 44.0 + 4.0;
        let key_hint_h = est_lines(&vm.key_hint, key_w, 12.0) as f32 * 18.6;
        let s2_fields_h = key_hint_rel + key_hint_h - s2_fields_top_rel;
        let s2_h = 15.0 + s2_fields_h.max(s2_head_h) + 15.0;

        // ---- 第三节：模型目录 ----
        let s3_head_p = "手动维护，或从供应商接口拉取列表。第一行模型将作为该供应商的默认选择。";
        let s3_head_h = head_height("模型目录", s3_head_p);
        let s3_top_rel = s2_top_rel + s2_h + 1.0;
        let s3_fields_top_rel = s3_top_rel + 15.0;
        let models_label_rel = s3_fields_top_rel;
        let models_layout_top_rel = models_label_rel + 19.5 + 5.0;
        // 右侧拉取卡片随表单宽度略放大（240–360），其余全给模型目录文本域。
        let aside_w = (fields_w * 0.26).clamp(240.0, 360.0).min((fields_w - 16.0 - 120.0).max(0.0));
        let fetch_w = (fields_w - 16.0 - aside_w).max(120.0);
        let aside_x_rel = fields_x + fields_w - aside_w;
        // aside 内容高度
        let aside_pad = 15.0f32;
        let status_w = aside_w - aside_pad * 2.0 - 26.0;
        let status_lines = if vm.fetch_status.trim().is_empty() {
            0
        } else {
            est_lines(&vm.fetch_status, status_w, 13.0)
        };
        let status_h = if status_lines > 0 {
            13.0 + status_lines as f32 * 21.84
        } else {
            0.0
        };
        let caption_text = if vm.fetch_caption.trim().is_empty() {
            DEFAULT_FETCH_CAPTION
        } else {
            vm.fetch_caption.as_str()
        };
        let caption_lines = est_lines(caption_text, aside_w - aside_pad * 2.0, 11.5);
        let caption_h = 12.0 + caption_lines as f32 * 17.825;
        let aside_content = aside_pad + 44.0 + status_h + caption_h + aside_pad;
        let models_layout_h = aside_content.max(TEXTAREA_H);
        let fetch_btn_rel = models_layout_top_rel + aside_pad;
        let fetch_status_rel = Some(fetch_btn_rel + 44.0 + 13.0);
        let aside_caption_y = models_layout_top_rel + models_layout_h - aside_pad - caption_lines as f32 * 17.825;
        let s3_fields_h = models_label_rel + 24.5 + models_layout_h - s3_fields_top_rel;
        let s3_h = 15.0 + s3_fields_h.max(s3_head_h) + 15.0;

        // ---- footer ----
        // footer 的按钮宽度
        let save_w = btn_width("保存供应商", Some(18.0), 20.0, 14.0, 8.0).max(120.0);
        let cancel_w = btn_width("取消", None, 16.0, 14.0, 8.0).max(62.0);
        let buttons_w = cancel_w + 8.0 + save_w;
        let feedback_w = (inner_w - buttons_w - 24.0).max(100.0);
        let err_h = vm
            .edit_error
            .as_ref()
            .filter(|e| !e.trim().is_empty())
            .map(|e| est_lines(e, feedback_w - 24.0, 13.0) as f32 * 20.15 + 6.0)
            .unwrap_or(0.0);
        let note_lines = est_lines(EDITOR_NOTE, feedback_w - 21.0, 12.0) as f32;
        let note_h = note_lines * 19.2;
        let footer_content_h = (err_h + note_h).max(46.0);
        let footer_h = 1.0 + 12.0 + footer_content_h + 12.0;
        let footer_top_rel = s3_top_rel + s3_h + 1.0;

        // 自然总高
        let body_bottom_rel = footer_top_rel + footer_h;
        // 徽章/刷新已并入磨砂标题条；编辑页卡片直接从标题条下方 PAGE_TOP 开始。
        let doc_top = CAPTION_STRIP_H + PAGE_TOP;
        let content_h = doc_top + hero_h + body_bottom_rel + 20.0;
        g.content_height = content_h;
        g.max_scroll = (content_h - height).max(0.0);
        g.scroll = requested_scroll.clamp(0.0, g.max_scroll);
        // 文档坐标 → 屏幕坐标：y_screen = PAGE_TOP + rel - scroll（顶部间距 18 不滚动；为简单
        // 起见整页内容（含顶部 18px 间距）随滚动；卡片 y = PAGE_TOP - scroll。
        let base = doc_top - g.scroll;

        g.card = Rect::new(card_x, base, app_w, body_bottom_rel);
        g.hero = Rect::new(card_x, base, app_w, hero_h);
        g.eyebrow_y = base + 17.0;
        g.title_y = base + title_y;
        g.title_font = title_font;
        g.lead_y = base + lead_y;

        let s1b = base + s1_top;
        g.sec1 = Rect::new(card_x, s1b, app_w, s1_h);
        g.sec2 = Rect::new(card_x, base + s2_top_rel, app_w, s2_h);
        g.sec3 = Rect::new(card_x, base + s3_top_rel, app_w, s3_h);
        g.s1_head = Rect::new(inner_x, s1b + 17.0, SECTION_HEAD_W, s1_head_h);
        g.s1_fields = Rect::new(fields_x, s1b + s1_label_y, fields_w, s1_fields_h);
        g.s2_head = Rect::new(inner_x, base + s2_top_rel + 15.0, SECTION_HEAD_W, s2_head_h);
        g.s2_fields = Rect::new(fields_x, base + s2_fields_top_rel, fields_w, s2_fields_h);
        g.s3_head = Rect::new(inner_x, base + s3_top_rel + 15.0, SECTION_HEAD_W, s3_head_h);
        g.s3_fields = Rect::new(fields_x, base + s3_fields_top_rel, fields_w, s3_fields_h);

        g.name_label = Rect::new(fields_x, s1b + name_label_rel, name_w, 19.5);
        g.name = Rect::new(fields_x, s1b + name_rel, name_w, 44.0);
        g.name_hint = Rect::new(fields_x, s1b + name_hint_rel, name_w, name_hint_h.max(18.6));
        g.url_label = Rect::new(fields_x + name_w + 16.0, s1b + name_label_rel, url_w, 19.5);
        g.url = Rect::new(fields_x + name_w + 16.0, s1b + name_rel, url_w, 44.0);
        g.url_hint = Rect::new(fields_x + name_w + 16.0, s1b + name_rel + 44.0 + 4.0, url_w, url_hint_h.max(18.6));
        g.models_url_label = Rect::new(fields_x, s1b + models_url_label_rel, fields_w, 19.5);
        g.models_url = Rect::new(fields_x, s1b + models_url_rel, fields_w, 44.0);
        g.models_url_hint = Rect::new(fields_x, s1b + models_url_hint_rel, fields_w, models_url_hint_h.max(18.6));

        g.auth_label = Rect::new(fields_x, base + auth_label_rel, auth_w, 19.5);
        g.auth = Rect::new(fields_x, base + auth_rel, auth_w, 44.0);
        g.key_label_row = Rect::new(fields_x + auth_w + 16.0, base + key_label_row_rel, key_w, COPY_BTN_H);
        g.key_label = Rect::new(g.key_label_row.x, base + key_label_rel, (key_w - 100.0).max(60.0), 19.5);
        let copy_w = if vm.editing {
            btn_width(if vm.copied { "已复制" } else { "复制 Key" }, Some(14.0), 11.0, 12.0, 6.0)
        } else {
            0.0
        };
        g.copy_btn = if vm.editing {
            Rect::new(g.key_label_row.right() - copy_w, base + key_label_row_rel, copy_w, COPY_BTN_H)
        } else {
            Rect::new(g.key_label_row.right(), base + key_label_row_rel, 0.0, 0.0)
        };
        g.key = Rect::new(g.key_label_row.x, base + key_rel, key_w, 44.0);
        g.key_hint = Rect::new(g.key_label_row.x, base + key_hint_rel, key_w, key_hint_h.max(18.6));

        g.models_label = Rect::new(fields_x, base + models_label_rel, fields_w, 19.5);
        g.models = Rect::new(fields_x, base + models_layout_top_rel, fetch_w, models_layout_h);
        g.fetch_aside = Rect::new(aside_x_rel, base + models_layout_top_rel, aside_w, models_layout_h);
        g.fetch_btn = Rect::new(g.fetch_aside.x + aside_pad, base + fetch_btn_rel, aside_w - aside_pad * 2.0, 44.0);
        g.fetch_status = fetch_status_rel.map(|y| Rect::new(g.fetch_aside.x + aside_pad + 2.0, base + y, aside_w - aside_pad * 2.0 - 4.0, status_h));
        g.aside_caption = Rect::new(g.fetch_aside.x + aside_pad, base + aside_caption_y, aside_w - aside_pad * 2.0, caption_lines as f32 * 17.825);

        g.footer = Rect::new(card_x, base + footer_top_rel, app_w, footer_h);
        let content_top = base + footer_top_rel + 1.0 + 12.0;
        let mut fy = content_top;
        g.error = if err_h > 0.0 {
            let r = Rect::new(inner_x, fy, feedback_w, err_h - 6.0);
            fy += err_h;
            Some(r)
        } else {
            None
        };
        g.note = Rect::new(inner_x, fy, feedback_w, note_h);
        let btn_y = content_top + (footer_content_h - 46.0) / 2.0;
        g.save_btn = Rect::new(inner_x + inner_w - save_w, btn_y, save_w, 46.0);
        g.cancel_btn = Rect::new(g.save_btn.x - 8.0 - cancel_w, btn_y + 1.0, cancel_w, 44.0);
        g
    }

    /// 命中测试：编辑页的自绘控件。
    pub fn hit(&self, x: f32, y: f32, vm: &EditorVm) -> Option<Hit> {
        let en = &vm.enabled;
        if self.auth.contains(x, y) && en.auth {
            return Some(Hit::AuthSelect);
        }
        if vm.editing && self.copy_btn.contains(x, y) && en.copy {
            return Some(Hit::CopyKey);
        }
        if self.fetch_btn.contains(x, y) && en.fetch {
            return Some(Hit::FetchModels);
        }
        if self.cancel_btn.contains(x, y) && en.cancel {
            return Some(Hit::CancelEdit);
        }
        if self.save_btn.contains(x, y) && en.save {
            return Some(Hit::Save);
        }
        None
    }

    pub fn focus_rect(&self, f: Focus) -> Option<Rect> {
        Some(match f {
            Focus::EditAuth => self.auth,
            Focus::CopyKey => self.copy_btn,
            Focus::FetchModels => self.fetch_btn,
            Focus::CancelEdit => self.cancel_btn,
            Focus::Save => self.save_btn,
            _ => return None,
        })
    }
}

// ---------------------------------------------------------------------------
// 浮层布局（toast / modal）
// ---------------------------------------------------------------------------

pub const MODAL_MAX_W: f32 = 464.0;
pub const TOAST_MAX_W: f32 = 780.0;

/// 弹窗几何：(整体矩形, 图标矩形, 标题 y, 正文 y, 按钮矩形列表)。
#[derive(Clone, Debug, Default)]
pub struct ModalGeometry {
    pub panel: Rect,
    pub icon: Rect,
    pub title_y: f32,
    pub message_y: f32,
    pub button_rects: Vec<Rect>,
}

pub fn modal_layout(width: f32, height: f32, vm: &ModalVm) -> ModalGeometry {
    let w = MODAL_MAX_W.min((width - 32.0).max(200.0));
    let pad = 26.0f32;
    let inner_w = w - pad * 2.0;
    let title_lines = est_lines(&vm.title, inner_w, 20.0) as f32;
    let msg_lines = est_lines(&vm.message, inner_w, 14.0) as f32;
    let icon_h = 44.0 + 14.0;
    let title_h = title_lines * 28.0 + 8.0;
    let msg_h = msg_lines * 24.5;
    let mut btns = Vec::new();
    let mut bx = inner_w;
    for b in vm.buttons.iter().rev() {
        let bw = btn_width(&b.label, b.icon.map(|_| 18.0_f32), match b.style {
            ButtonStyle::Primary => 20.0,
            ButtonStyle::Danger => 16.0,
            _ => 16.0,
        }, 14.0, 8.0).max(60.0);
        bx -= bw;
        btns.push((bx, bw));
        bx -= 8.0;
    }
    btns.reverse();
    let h = pad + icon_h + title_h + msg_h + 22.0 + 44.0 + 22.0;
    let x0 = ((width - w) / 2.0).round();
    let y0 = ((height - h) / 2.0).round().max(8.0);
    let button_top = y0 + pad + icon_h + title_h + msg_h + 22.0;
    ModalGeometry {
        panel: Rect::new(x0, y0, w, h),
        icon: Rect::new(x0 + pad, y0 + pad, 44.0, 44.0),
        title_y: y0 + pad + icon_h,
        message_y: y0 + pad + icon_h + title_h,
        button_rects: btns
            .into_iter()
            .map(|(x, bw)| Rect::new(x0 + pad + x, button_top, bw, 44.0))
            .collect(),
    }
}

/// toast 几何。`avoid` 为需要避开的原生编辑框矩形（编辑器页），toast 会向上抬升以免被其遮挡。
pub fn toast_layout(width: f32, height: f32, vm: &ToastVm, avoid: &[Rect]) -> (Rect, Rect) {
    let w = TOAST_MAX_W.min((width - 32.0).max(200.0));
    let text_w = w - 16.0 - 18.0 - 10.0 - 44.0 - 6.0;
    let lines = est_lines(&vm.text, text_w, 13.5) as f32;
    let h = 24.0 + 2.0 + lines * 21.6;
    let mut y = height - 24.0 - h;
    loop {
        let mut moved = false;
        for r in avoid {
            let overlap_x = r.right() > (width - w) / 2.0 && r.x < (width + w) / 2.0;
            let overlap_y = r.bottom() > y && r.y < y + h;
            if overlap_x && overlap_y && r.y - 8.0 - h >= 8.0 {
                y = r.y - 8.0 - h;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    let x = ((width - w) / 2.0).round();
    let toast = Rect::new(x, y, w, h);
    let close = Rect::new(toast.right() - 6.0 - 44.0, toast.cy() - 22.0, 44.0, 44.0);
    (toast, close)
}

// ---------------------------------------------------------------------------
// 单元测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_main_vm() -> MainVm {
        MainVm {
            guard_tone: Tone::Success,
            guard_badge: "会话空闲 · 可切换".into(),
            guard_text: "运行中 Claude 会话：空闲".into(),
            last_text: "暂无切换记录".into(),
            check_text: "尚未检测所选 Key".into(),
            check_tone: Tone::Neutral,
            providers: (0..5)
                .map(|i| ProviderRowVm {
                    name: format!("供应商{i}"),
                    initial: "供".into(),
                    meta: "3 个模型".into(),
                })
                .collect(),
            provider_count_text: "5 家".into(),
            models: (0..8).map(|i| format!("model-{i}")).collect(),
            model_count_text: "8 个".into(),
            selected_provider: Some(0),
            selected_model: Some(0),
            details: Some(DetailsVm {
                name: "供应商0".into(),
                id_text: "p-1".into(),
                base_url: "https://api.example.com/anthropic".into(),
                messages_endpoint: "https://api.example.com/anthropic/v1/messages".into(),
                auth_label: "Bearer 认证（AUTH_TOKEN）".into(),
                masked_key: "sk-…abcd".into(),
                models_url: None,
                model_count: 0,
            }),
            hero: HeroVm {
                model: "claude-sonnet-5-5".into(),
                base_url: "https://api.example.com/anthropic".into(),
                auth_text: "ANTHROPIC_AUTH_TOKEN = sk-…abcd".into(),
                slots: vec![("opus".into(), "claude-opus-5-5".into())],
                warning: None,
            },
            enabled: EnabledVm::all_enabled(),
            ..Default::default()
        }
    }

    #[test]
    fn content_is_fluid_full_width() {
        let vm = sample_main_vm();
        let g = MainGeometry::new(1400.0, 900.0, &vm, 0.0);
        assert!((g.app_w - (1400.0 - PAGE_PAD_X * 2.0)).abs() < 0.01);
        assert!((g.app_x - PAGE_PAD_X).abs() < 0.01);
        assert!((g.hero.w - g.app_w).abs() < 0.01);
        assert!((g.hero.x - g.app_x).abs() < 0.01);
        assert!((g.workbench.w - g.app_w).abs() < 0.01);
        assert!((g.workbench.x - g.app_x).abs() < 0.01);
        // 标题条内的徽章/刷新横跨整个窗口顶栏（不再局限于内容列）。
        assert!((g.topbar.w - 1400.0).abs() < 0.01);
        assert!((g.topbar.h - CAPTION_STRIP_H).abs() < 0.01);
        // 更宽的窗口内容等比例变宽（无 1180 上限）
        let g2 = MainGeometry::new(1920.0, 1040.0, &vm, 0.0);
        assert!((g2.app_w - (1920.0 - 32.0)).abs() < 0.01);
        assert!(g2.app_w > g.app_w);
        assert!(g2.providers_col.w > g.providers_col.w);
        assert!(g2.models_col.h > g.models_col.h);
        let g3 = MainGeometry::new(1000.0, 700.0, &vm, 0.0);
        assert!((g3.app_w - 968.0).abs() < 0.01);
        assert!((g3.app_x - 16.0).abs() < 0.01);
        // 徽章与刷新嵌在标题条右侧、三个窗口按钮左边，纵向居中且不越出标题条。
        let cb = CaptionButtons::new(g3.width);
        assert!(g3.refresh_btn.right() <= cb.minimize.x - 10.0 + 0.01);
        assert!(g3.session_badge.right() <= g3.refresh_btn.x);
        assert!(g3.refresh_btn.y >= 0.0 && g3.refresh_btn.bottom() <= CAPTION_STRIP_H);
        assert!(g3.session_badge.y >= 0.0 && g3.session_badge.bottom() <= CAPTION_STRIP_H);
        assert!(g3.refresh_btn.h <= 32.0 && g3.session_badge.h <= 32.0);
    }

    #[test]
    fn workbench_columns_sum_to_container_and_fill_height() {
        let vm = sample_main_vm();
        let g = MainGeometry::new(1280.0, 900.0, &vm, 0.0);
        assert!((g.providers_col.w - 0.20 * 1246.0).abs() < 0.01);
        assert!((g.models_col.w - 0.24 * 1246.0).abs() < 0.01);
        let sum = g.providers_col.w + g.models_col.w + g.details_col.w;
        assert!((sum - g.wb_grid.w).abs() < 0.01);
        // 紧凑配置摘要条：含 1 个可选槽位约 135px（旧版 ≥200px），把高度还给列表。
        assert!(g.hero.h >= HERO_MIN_H && g.hero.h <= 160.0, "hero.h={}", g.hero.h);
        assert!(g.hero.bottom() + HERO_GAP <= g.workbench.y + 0.01);
        // 顶部总占用（标题条 + 间距 + Hero）明显小于重构前的 38+10+32+8+206 ≈ 294。
        assert!(g.workbench.y < 250.0, "workbench.y={}", g.workbench.y);
        // 工作台底边 = deck 底边 + 1px 卡片底边
        assert!(g.workbench.bottom() >= g.deck.bottom() - 0.01);
        assert!(g.workbench.bottom() <= g.deck.bottom() + 1.01);
        // deck 是工作台卡片内部 1px 内缩的底栏
        assert!((g.workbench.right() - g.deck.right() - 1.0).abs() < 0.01);
        // 默认窗口高度下无需整页滚动：工作台铺到窗口底部，仅留 BOTTOM_PAD
        assert!(g.max_scroll.abs() < 0.01);
        assert!((g.workbench.bottom() + BOTTOM_PAD - 900.0).abs() < 0.5);
        // 三列等高、列表高度随窗口拉伸
        assert!((g.providers_col.h - g.wb_grid.h).abs() < 0.01);
        assert!((g.models_col.h - g.wb_grid.h).abs() < 0.01);
        assert!((g.details_col.h - g.wb_grid.h).abs() < 0.01);
        // rows 仍保留全部行，紧凑高度
        assert_eq!(g.prov_rows.len(), 5);
        assert_eq!(g.model_rows.len(), 8);
        assert!((g.prov_rows[0].h - PROVIDER_ROW_H).abs() < 0.01);
        assert!((g.model_rows[0].h - MODEL_ROW_H).abs() < 0.01);
        // 窗口更高 → 内容超出视口的列表视口更高
        let mut many = sample_main_vm();
        many.providers = (0..30)
            .map(|i| ProviderRowVm {
                name: format!("供应商{i}"),
                initial: "供".into(),
                meta: "3 个模型".into(),
            })
            .collect();
        many.models = (0..30).map(|i| format!("模型-{i}")).collect();
        let g_many = MainGeometry::new(1280.0, 800.0, &many, 0.0);
        let tall = MainGeometry::new(1280.0, 1100.0, &many, 0.0);
        assert!(tall.prov_viewport_h > g_many.prov_viewport_h);
        assert!(tall.model_viewport_h > g_many.model_viewport_h);
    }

    #[test]
    fn minimum_track_size_keeps_main_actions_visible() {
        // 复现“缩小后看不到底部按钮”的内容形态：长主模型名与 Base URL、四个可选槽位、
        // 足够长的连接档案（Base URL / Messages / 认证 / 模型目录说明均可能换行）。
        let mut vm = sample_main_vm();
        vm.hero.model = "deepseek-v4.1-flash".into();
        vm.hero.base_url = "https://opencode.ai/inference/go/anthropic".into();
        vm.hero.auth_text = "ANTHROPIC_AUTH_TOKEN = oc_sk_7a4****************".into();
        vm.hero.slots = [
            "anthropic_default_opus_model",
            "anthropic_default_sonnet_model",
            "anthropic_default_haiku_model",
            "claude_code_subagent_model",
        ]
        .into_iter()
        .map(|k| (k.into(), "deepseek-v4.1-flash".into()))
        .collect();
        vm.details = Some(DetailsVm {
            name: "minimax".into(),
            id_text: "供应商 ID · 2".into(),
            base_url: "https://api.minimax.cn/anthropic".into(),
            messages_endpoint: "https://api.minimax.cn/anthropic/v1/messages".into(),
            auth_label: "API Key".into(),
            masked_key: "sk-••••••••••••••••".into(),
            models_url: None,
            model_count: 2,
        });

        let g = MainGeometry::new(MIN_TRACK_W, MIN_TRACK_H, &vm, 0.0);
        // 最小宽度仍用宽屏 Hero：连接信息在模型右侧，四个槽位一行排开，不是高而窄的堆叠形态。
        assert!(!g.hero_stacked, "minimum width must stay above the stacked-Hero breakpoint");
        assert_eq!(g.hero_slot_rects.len(), 4);
        assert!(g.hero_slot_rects.iter().all(|r| (r.y - g.hero_slot_rects[0].y).abs() < 0.01));
        // 主界面在最小尺寸下无整页溢出：底栏和三个主操作都完整处在首屏内，保留底部留白。
        assert!(g.max_scroll.abs() < 0.01, "max_scroll={}", g.max_scroll);
        assert!(g.workbench.bottom() <= g.height - BOTTOM_PAD + 0.01);
        for (name, r) in [
            ("撤销", g.undo_btn),
            ("测试", g.test_btn),
            ("应用", g.apply_btn),
        ] {
            assert!(r.y >= g.deck.y && r.bottom() <= g.deck.bottom(), "{name} outside deck: {r:?}");
            assert!(r.x >= g.deck.x && r.right() <= g.deck.right(), "{name} outside deck width: {r:?}");
            assert!(r.bottom() <= g.height, "{name} below minimum viewport: bottom={} h={}", r.bottom(), g.height);
            assert!(g.hit(r.cx(), r.cy(), &vm).is_some(), "{name} must stay clickable at the minimum size");
        }
        // 旧下限确实会把同一份内容挤出窗口；这也是此次提高下限的依据。
        let old = MainGeometry::new(760.0, 560.0, &vm, 0.0);
        assert!(old.max_scroll > 100.0);
        assert!(old.deck.bottom() > old.height);
    }

    #[test]
    fn list_scroll_is_clamped_and_rows_clipped() {
        let mut vm = sample_main_vm();
        vm.providers = (0..40)
            .map(|i| ProviderRowVm {
                name: format!("供应商{i}"),
                initial: "供".into(),
                meta: "3 个模型".into(),
            })
            .collect();
        vm.prov_scroll = 9999.0;
        let g = MainGeometry::new(1280.0, 900.0, &vm, 0.0);
        let natural = 40.0 * PROVIDER_ROW_H + 39.0 * LIST_GAP + 4.0;
        assert!((g.prov_natural_h - natural).abs() < 0.01);
        let max_scroll = natural - g.prov_viewport_h;
        assert!(max_scroll > 0.0);
        assert!((g.prov_scroll - max_scroll).abs() < 0.01);
        assert!(g.visible_prov_row(0).is_none());
        assert!(g.visible_prov_row(39).is_some());
        // 视口外不可命中
        let r0 = g.prov_rows[0];
        assert_eq!(g.hit(r0.cx(), r0.cy(), &vm), None);
        // 默认窗口一屏能看到足够多的行（紧凑密度）
        let rows_visible = (0..40).filter(|&i| g.visible_prov_row(i).is_some()).count();
        assert!(rows_visible >= 8, "visible providers = {rows_visible}");
        let tall = MainGeometry::new(1280.0, 1100.0, &vm, 0.0);
        let rows_tall = (0..40).filter(|&i| tall.visible_prov_row(i).is_some()).count();
        assert!(rows_tall > rows_visible, "tall={rows_tall} vs {rows_visible}");
    }

    #[test]
    fn hit_testing_respects_scroll_and_enabled_state() {
        let mut vm = sample_main_vm();
        let g = MainGeometry::new(1280.0, 760.0, &vm, 0.0);
        let b = g.add_btn;
        assert_eq!(g.hit(b.cx(), b.cy(), &vm), Some(Hit::AddProvider));
        vm.enabled.add = false;
        assert_eq!(g.hit(b.cx(), b.cy(), &vm), None);
        let _ = g.top_hit(g.refresh_btn.cx(), g.refresh_btn.cy(), &vm);
        let row = g.visible_prov_row(0).unwrap();
        assert_eq!(g.hit(row.cx(), row.cy(), &vm), Some(Hit::ProviderRow(0)));
        let m = g.visible_model_row(1).unwrap();
        assert_eq!(g.hit(m.cx(), m.cy(), &vm), Some(Hit::ModelRow(1)));
    }

    #[test]
    fn page_scroll_shifts_content() {
        let mut vm = sample_main_vm();
        vm.providers.clear();
        let g0 = MainGeometry::new(1100.0, 500.0, &vm, 0.0);
        assert!(g0.max_scroll > 0.0);
        let g1 = MainGeometry::new(1100.0, 500.0, &vm, 200.0);
        assert!((g0.add_btn.y - g1.add_btn.y - 200.0).abs() < 0.01);
        assert!((g1.scroll - 200.0).abs() < 0.01);
    }

    #[test]
    fn hero_wraps_long_model_and_slots() {
        let mut vm = sample_main_vm();
        let short = MainGeometry::new(1280.0, 900.0, &vm, 0.0).hero.h;
        vm.hero.model = "very-long-model-name-for-testing-wrap-with-many-characters-1234567890".into();
        let long = MainGeometry::new(1280.0, 900.0, &vm, 0.0).hero.h;
        assert!(long >= short);
        vm.hero.slots = (0..7).map(|i| (format!("slot{i}"), format!("value-{i}"))).collect();
        let g = MainGeometry::new(1280.0, 900.0, &vm, 0.0);
        assert_eq!(g.hero_slot_rects.len(), 7);
        // 第 5 个槽位应换到第二行
        assert!(g.hero_slot_rects[5].y > g.hero_slot_rects[0].y);
        assert!(g.hero_slots.unwrap().bottom() <= g.hero.bottom());
    }

    #[test]
    fn hero_warning_increases_height() {
        let mut vm = sample_main_vm();
        let base = MainGeometry::new(1280.0, 900.0, &vm, 0.0);
        vm.hero.warning = Some("有未完成的切换记录，切换与撤销已暂停；请先检查 Claude 配置。".into());
        let g = MainGeometry::new(1280.0, 900.0, &vm, 0.0);
        assert!(g.hero.h > base.hero.h);
        assert!(g.hero_warning.unwrap().bottom() <= g.hero_grid.y);
    }

    fn sample_editor_vm() -> EditorVm {
        EditorVm {
            title: "编辑供应商：主力工作台".into(),
            auth_index: 0,
            key_hint: "留空保留现有 Key".into(),
            fetch_label: "拉取模型列表".into(),
            fetch_status: "点击按钮后，才会按当前连接信息请求模型目录。".into(),
            fetch_tone: Tone::Neutral,
            fetch_caption: String::new(),
            editing: true,
            enabled: EnabledVm::all_enabled(),
            ..Default::default()
        }
    }

    #[test]
    fn editor_is_fluid_full_width() {
        let vm = sample_editor_vm();
        let g = EditorGeometry::new(1400.0, 900.0, &vm, 0.0);
        assert!((g.app_w - (1400.0 - PAGE_PAD_X * 2.0)).abs() < 0.01);
        assert!((g.app_x - PAGE_PAD_X).abs() < 0.01);
        assert!((g.hero.x - PAGE_PAD_X).abs() < 0.01);
        assert!((g.hero.w - g.app_w).abs() < 0.01);
        assert!((g.card.w - g.app_w).abs() < 0.01);
        // 底栏横贯整张卡片（按钮的内容内边距为左右 32）
        assert!((g.footer.w - g.app_w).abs() < 0.01);
        assert!((g.footer.x - g.card.x).abs() < 0.01);
        // 更宽窗口：输入框等比变宽，右侧拉取卡片封顶 360
        let g2 = EditorGeometry::new(1920.0, 1040.0, &vm, 0.0);
        assert!(g2.models.w > g.models.w);
        assert!(g2.key.w > g.key.w);
        assert!((g2.fetch_aside.w - 360.0).abs() < 0.01);
        assert!(g2.fetch_aside.w >= 240.0 - 0.01);
        // 小窗口仍保持三列最小宽度、不重叠
        let g3 = EditorGeometry::new(1060.0, 640.0, &vm, 0.0);
        assert!((g3.fetch_aside.w - 240.0).abs() < 0.01);
        assert!(g3.name.right() <= g3.url.x);
        assert!(g3.models.right() <= g3.fetch_aside.x + 0.01);
        assert!(g3.auth.right() <= g3.key_label_row.x + 0.01);
        assert!(g3.sec1.bottom() <= g3.sec2.y + 0.01);
        assert!(g3.sec2.bottom() <= g3.sec3.y + 0.01);
        assert!(g3.sec3.bottom() <= g3.footer.y + 0.01);
        // 徽章/刷新并入标题条，编辑卡片直接从标题条下方 PAGE_TOP 开始。
        assert!((g.card.y - (CAPTION_STRIP_H + PAGE_TOP)).abs() < 0.01);
    }

    #[test]
    fn editor_sections_stack_without_overlap() {
        let vm = sample_editor_vm();
        let g = EditorGeometry::new(1280.0, 900.0, &vm, 0.0);
        assert!(g.sec1.bottom() <= g.sec2.y + 0.01);
        assert!(g.sec2.bottom() <= g.sec3.y + 0.01);
        assert!(g.sec3.bottom() <= g.footer.y + 0.01);
        assert!((g.footer.bottom() - g.card.bottom()).abs() < 0.01);
        assert!(g.name.right() <= g.url.x);
        assert!(g.auth.right() <= g.key_label_row.x);
        assert!(g.models.right() <= g.fetch_aside.x);
        assert!(g.fetch_btn.bottom() <= g.fetch_aside.bottom());
        assert!(g.aside_caption.bottom() <= g.fetch_aside.bottom() + 0.01);
        assert!(g.copy_btn.right() <= g.key_label_row.right() + 0.01);
        assert!(g.copy_btn.x >= g.key_label.right() - 0.01);
        assert!(g.cancel_btn.right() <= g.save_btn.x);
        assert!(g.save_btn.right() <= g.footer.right() - 31.0);
    }

    #[test]
    fn auth_and_api_key_fields_share_baseline_and_copy_button_stays_in_label_row() {
        let vm = sample_editor_vm();
        for (w, h) in [(1252.0, 920.0), (1000.0, 720.0), (1600.0, 1000.0)] {
            let g = EditorGeometry::new(w, h, &vm, 0.0);
            // 两枚标签同一基线；两只 44px 输入框同一顶边、同高。
            assert!((g.auth_label.y - g.key_label.y).abs() < 0.01);
            assert!((g.auth.y - g.key.y).abs() < 0.01, "auth={:?} key={:?}", g.auth, g.key);
            assert!((g.auth.h - g.key.h).abs() < 0.01 && g.auth.h == 44.0);
            // 「复制 Key」缩为标签行内的小胶囊：不与输入框重叠，也不再把 API Key 整列推低。
            assert_eq!(g.copy_btn.h, COPY_BTN_H);
            assert!(g.copy_btn.bottom() <= g.key.y);
            assert!(g.copy_btn.y >= g.s2_fields.y - 2.5);
            assert!(g.copy_btn.x >= g.key_label.right());
            assert!(g.copy_btn.right() <= g.key.right() + 0.01);
        }
    }

    #[test]
    fn editor_without_editing_hides_copy() {
        let mut vm = sample_editor_vm();
        vm.editing = false;
        let g = EditorGeometry::new(1280.0, 900.0, &vm, 0.0);
        assert_eq!(g.copy_btn.w, 0.0);
        assert_eq!(g.hit(g.copy_btn.x, g.copy_btn.y, &vm), None);
        let a = g.auth;
        assert_eq!(g.hit(a.cx(), a.cy(), &vm), Some(Hit::AuthSelect));
    }

    #[test]
    fn editor_scroll_and_hit_testing() {
        let vm = sample_editor_vm();
        let g0 = EditorGeometry::new(1060.0, 640.0, &vm, 0.0);
        let g1 = EditorGeometry::new(1060.0, 640.0, &vm, 120.0);
        assert!((g0.cancel_btn.y - g1.cancel_btn.y - 120.0).abs() < 0.01);
        let c = g1.cancel_btn;
        assert_eq!(g1.hit(c.cx(), c.cy(), &vm), Some(Hit::CancelEdit));
        let max = EditorGeometry::new(1060.0, 640.0, &vm, 99999.0).scroll;
        assert!(max > 0.0);
    }

    #[test]
    fn editor_error_and_long_fetch_status_grow_layout() {
        let mut vm = sample_editor_vm();
        let g0 = EditorGeometry::new(1280.0, 900.0, &vm, 0.0);
        // 单行错误不撑高 footer（仍满足最小 46 高）；多行错误才增长
        vm.edit_error = Some("供应商名称不能为空".repeat(8));
        vm.fetch_status = "第 1 行是一个很长的错误信息，用来验证拉取状态换行后 aside 会变高而不会溢出。".repeat(3);
        let g1 = EditorGeometry::new(1280.0, 900.0, &vm, 0.0);
        assert!(g1.footer.h > g0.footer.h);
        assert!(g1.fetch_aside.h > g0.fetch_aside.h);
        assert!(g1.aside_caption.bottom() <= g1.fetch_aside.bottom() + 0.01);
        assert!(g1.models.h == g1.fetch_aside.h);
    }

    #[test]
    fn editor_caption_drives_aside_height_and_blank_falls_back() {
        let mut vm = sample_editor_vm();
        // 空串 / 纯空白与显式默认说明产生同一布局（回退常量）。
        let blank = EditorGeometry::new(1280.0, 900.0, &vm, 0.0);
        vm.fetch_caption = "  \n\t ".into();
        let whitespace = EditorGeometry::new(1280.0, 900.0, &vm, 0.0);
        vm.fetch_caption = DEFAULT_FETCH_CAPTION.into();
        let explicit_default = EditorGeometry::new(1280.0, 900.0, &vm, 0.0);
        for g in [&whitespace, &explicit_default] {
            assert_eq!(g.aside_caption, blank.aside_caption);
            assert_eq!(g.fetch_aside, blank.fetch_aside);
        }

        // 实际配置生成的更长说明会撑高 aside，说明区仍贴底且与模型输入框等高。
        vm.fetch_caption = "将按当前填写的模型列表地址请求模型目录；这是随表单变化的说明，用来验证底部说明变长时右侧卡片会自适应高度。".repeat(6);
        let grown = EditorGeometry::new(1280.0, 900.0, &vm, 0.0);
        assert!(grown.aside_caption.h > blank.aside_caption.h);
        assert!(grown.fetch_aside.h > blank.fetch_aside.h);
        assert!(grown.aside_caption.w > 0.0);
        assert!(grown.aside_caption.bottom() <= grown.fetch_aside.bottom() + 0.01);
        assert!(grown.fetch_btn.bottom() <= grown.fetch_aside.bottom());
        assert!(grown.models.h == grown.fetch_aside.h);
        assert!(grown.aside_caption.bottom() <= grown.sec3.bottom());
    }

    #[test]
    fn modal_and_toast_layout_stay_inside_window() {
        let vm = ModalVm {
            icon: Icon::Alert,
            danger: true,
            title: "确认删除".into(),
            message: "将永久删除供应商「X」及其 3 个模型。\n此操作不可撤销。".into(),
            buttons: vec![
                ModalButtonVm { label: "取消".into(), icon: None, style: ButtonStyle::Soft, focused: false },
                ModalButtonVm { label: "确认删除".into(), icon: Some(Icon::Trash), style: ButtonStyle::Danger, focused: true },
            ],
        };
        let g = modal_layout(1000.0, 700.0, &vm);
        assert!(g.panel.x >= 0.0 && g.panel.right() <= 1000.0);
        assert!(g.panel.y >= 0.0 && g.panel.bottom() <= 700.0);
        assert_eq!(g.button_rects.len(), 2);
        assert!(g.button_rects[0].right() <= g.button_rects[1].x);
        assert!(g.button_rects[1].right() <= g.panel.right() - 25.0);
        assert!(g.button_rects[0].y > g.message_y);

        let t = ToastVm { tone: Tone::Success, text: "已复制 Key".into() };
        let (r, close) = toast_layout(1000.0, 700.0, &t, &[]);
        assert!((r.right() - 24.0 <= 1000.0) && r.bottom() <= 700.0 - 23.0);
        assert!(close.right() <= r.right() && close.x >= r.x);
        // 避开编辑框
        let avoid = Rect::new(400.0, 640.0, 200.0, 44.0);
        let (r2, _) = toast_layout(1000.0, 700.0, &t, &[avoid]);
        assert!(r2.bottom() <= avoid.y - 7.9);
    }

    #[test]
    fn tone_defaults_and_estimation_helpers() {
        assert_eq!(Tone::default(), Tone::Neutral);
        assert!(est_lines("你好世界", 25.0, 10.0) >= 2);
        assert!(est_width("Claude", 14.0) > 30.0);
        assert!(est_width("中文", 14.0) > 27.0);
    }

    #[test]
    fn hover_must_be_recomputed_against_scrolled_rows() {
        // 回归：滚轮滚动列表后 hover 若仍保留滚动前的行索引，高亮会随行滑走，
        // 落到指针根本不在的其他行。滚动后必须用新几何重新命中指针位置。
        let mut vm = sample_main_vm();
        vm.providers = (0..20)
            .map(|i| ProviderRowVm {
                name: format!("供应商{i}"),
                initial: "供".into(),
                meta: "3 个模型".into(),
            })
            .collect();
        let g0 = MainGeometry::new(1280.0, 620.0, &vm, 0.0);
        let r2 = g0.visible_prov_row(2).expect("row 2 visible before scrolling");
        let (px, py) = (r2.x + 24.0, r2.y + r2.h * 0.5);
        assert_eq!(g0.hit(px, py, &vm), Some(Hit::ProviderRow(2)));

        // 向下滚 2 格（120px）后，再按新几何对同一静止指针位置求命中
        let scrolled = clamp_list_scroll(
            g0.prov_scroll + 120.0,
            vm.providers.len(),
            PROVIDER_ROW_H,
            g0.prov_viewport_h,
        );
        assert!(scrolled > g0.prov_scroll + 1.0);
        let mut vm1 = vm.clone();
        vm1.prov_scroll = scrolled;
        let g1 = MainGeometry::new(1280.0, 620.0, &vm1, 0.0);
        let hit = g1.hit(px, py, &vm1).expect("pointer still over a visible row");
        let idx = match hit {
            Hit::ProviderRow(i) => i,
            other => panic!("unexpected hit under pointer: {other:?}"),
        };
        assert_ne!(idx, 2, "stale pre-scroll hover index would highlight a different row");
        let nr = g1.visible_prov_row(idx).expect("hit row must be the visible one");
        assert!(nr.contains(px, py));
        assert!(g1.prov_rows[idx].contains(px, py));
        // 净滚动归零后，同一指针位置又必须命中原来的第 3 行
        let mut vm0 = vm.clone();
        vm0.prov_scroll = 0.0;
        let back = MainGeometry::new(1280.0, 620.0, &vm0, 0.0);
        assert_eq!(back.hit(px, py, &vm0), Some(Hit::ProviderRow(2)));

        // 模型列表同理：滚动后同行位置应对应新索引
        let mut vm_m = sample_main_vm();
        vm_m.models = (0..20).map(|i| format!("model-{i}")).collect();
        let m0 = MainGeometry::new(1280.0, 620.0, &vm_m, 0.0);
        let mr = m0.visible_model_row(1).expect("model row 1 visible");
        let (mx, my) = (mr.x + 40.0, mr.y + mr.h * 0.5);
        assert_eq!(m0.hit(mx, my, &vm_m), Some(Hit::ModelRow(1)));
        let mscrolled = clamp_list_scroll(
            m0.model_scroll + 96.0,
            vm_m.models.len(),
            MODEL_ROW_H,
            m0.model_viewport_h,
        );
        let mut vm_m1 = vm_m.clone();
        vm_m1.model_scroll = mscrolled;
        let m1 = MainGeometry::new(1280.0, 620.0, &vm_m1, 0.0);
        match m1.hit(mx, my, &vm_m1) {
            Some(Hit::ModelRow(i)) => assert_ne!(i, 1),
            other => panic!("expected model row under pointer, got {other:?}"),
        }
    }
    #[test]
    fn compact_hero_is_responsive_and_keeps_connection_info_separate() {
        let vm = sample_main_vm();
        let wide = MainGeometry::new(1280.0, 900.0, &vm, 0.0);
        assert!(!wide.hero_stacked);
        assert!(wide.hero_details.x >= wide.hero_grid.x + wide.hero_grid.w * 0.5);
        assert!(wide.hero_details.bottom() <= wide.hero.bottom());
    }

    #[test]
    fn narrow_window_stacks_hero_details_below_model_and_grows_slots() {
        let mut vm = sample_main_vm();
        vm.hero.slots = (0..5).map(|i| (format!("slot{i}"), format!("value-{i}"))).collect();
        let g = MainGeometry::new(720.0, 720.0, &vm, 0.0);
        assert!(g.hero_stacked);
        assert!(g.hero_details.y >= g.hero_grid.y + g.hero_model_px * 1.12);
        assert!(g.hero_details.bottom() <= g.hero.bottom());
        // 所有槽位矩形都在 Hero 内，且按列自动换行、互不重叠。
        let area = g.hero_slots.unwrap();
        for (i, r) in g.hero_slot_rects.iter().enumerate() {
            assert!(r.x >= area.x && r.right() <= area.right() + 0.01 && r.y >= area.y && r.bottom() <= area.bottom() + 0.01);
            assert!(r.x >= area.x + HERO_SLOTS_LABEL_W, "slot {i} must leave room for its caption");
            for other in &g.hero_slot_rects[i + 1..] {
                let overlap = r.x < other.right() - 0.01 && other.x < r.right() - 0.01 && r.y < other.bottom() - 0.01 && other.y < r.bottom() - 0.01;
                assert!(!overlap, "slot rects overlap: {r:?} vs {other:?}");
            }
        }
        assert!(g.hero.h > wide_height(&vm), "more slots / narrow layout may grow but never shrink below the compact baseline");
    }

    fn wide_height(vm: &MainVm) -> f32 {
        MainGeometry::new(1280.0, 900.0, vm, 0.0).hero.h
    }

}
