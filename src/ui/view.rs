//! 视图模型 + 几何布局 + 命中测试。纯数据计算，不调用 Win32，方便单元测试。
//!
//! 绘制层（`view_main.rs` / `view_editor.rs` / `view_overlay.rs`）只读取这里的
//! `MainVm` / `EditorVm` 与 `MainGeometry` / `EditorGeometry`，并把每个矩形当作
//! 最终逻辑坐标（已包含页面滚动与列表滚动）。

#![allow(dead_code)]

use super::icons::Icon;
use super::theme::*;
use claude_switch::i18n::{self, t, tf};
use claude_switch::proxy::ProxyScheme;

/// 右侧拉取卡片底部说明的默认文案；`EditorVm::fetch_caption` 为空时布局按它回退。
pub fn default_fetch_caption() -> &'static str {
    t("editor.fetch_caption_default")
}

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
    /// 拉取失败/被过滤为空后的一键填入模板推荐模型按钮。
    UseSuggestedModels,
    /// 新增页 Hero 右上角的模板选择触发器。
    TemplateSelect,
    /// 模板下拉弹层中的一项（下标对应 `templates::all()`）。
    TemplateItem(usize),
    CancelEdit,
    Save,
    ToastClose,
    ModalButton(usize),
    // Legacy toolbar variants kept for source compatibility; no geometry emits them anymore.
    Language,
    Autostart,
    /// 语言弹出菜单中的一项（下标对应 `Lang::ALL`）。
    LanguageItem(usize),
    Settings,
    CopyBaseUrl,
    CopyAuthKey,
    /// Right-click menu action for the selected model.
    ContextTest,
    SettingsClose,
    SettingsLanguage,
    SettingsAutostart,
    /// Subordinate "minimize to tray on start" row; only emitted while autostart is on.
    SettingsTray,
    SettingsMask,
    SettingsProxyToggle,
    SettingsProxySocks5,
    SettingsProxyHttp,
    SettingsProxyTest,
    SettingsUpdate,
    /// Footer checkbox controlling proactive upgrade checks at each launch.
    SettingsAutoUpdate,
    /// Footer link to skip the offered version (or undo the skip while it is offered manually).
    SettingsSkip,
    SettingsDone,
    /// Workbench header button immediately to the right of Settings.
    Tools,
    // Tool panel controls. `ToolsItem(i)` indexes the visible left-hand tool cards; the
    // rail is hidden while only one tool is registered.
    ToolsItem(usize),
    ToolsClose,
    ToolsCopyPath,
    ToolsRefresh,
    ToolsPrimary,
    ToolsDone,
    /// Injector: open/close the closed-preset selector of a field row.
    ToolsInjectOpen(usize),
    /// Injector: choose an option (row, option index where 0 = do not inject/restore).
    ToolsInjectOption(usize, usize),
    /// Injector: dismiss an open selector by clicking elsewhere.
    ToolsInjectDismiss,
    ToolsInjectApply,
    ToolsInjectRestoreAll,
    ToolsInjectViewer,
    /// Injector: hover-only target over a row's status text for its full explanation.
    ToolsInjectInfo(usize),
    /// Model-config transfer workspace: export/import segmented mode and the active form's
    /// native EDIT chassis, file picker and primary action.
    ToolsExportModeExport,
    ToolsExportModeImport,
    ToolsExportPath,
    ToolsExportBrowse,
    ToolsExportPassword,
    ToolsExportSubmit,
    /// Read-only settings.json reader: its only two controls.
    ReaderCopyAll,
    ReaderClose,
    /// Primary action of the connection-test dialog (cancel while running, close when done).
    TestResultButton,
    CatalogSearch,
    CatalogClear,
    CatalogToggleText,
    /// Clear every checked model in the fetched catalogue (keeps the fetched rows).
    CatalogDeselectAll,
    CatalogItem(usize),
}

impl Hit {
    pub fn is_row(self) -> bool {
        matches!(self, Hit::ProviderRow(_) | Hit::ModelRow(_))
    }

    /// 是否是顶部工具行控件（这类命中在模态弹层打开时依然有效，
    /// 且不参与普通按钮的悬停/按下高亮）。原生窗口按钮不属于客户区 Hit。
    pub fn is_caption(self) -> bool {
        matches!(self, Hit::Language | Hit::Autostart)
    }

    /// 是否是主界面里会改变焦点/触发业务操作的按钮（标题条按钮不算）。
    pub fn is_content_button(self) -> bool {
        !self.is_row()
            && !self.is_caption()
            && !matches!(self, Hit::ToastClose | Hit::LanguageItem(_) | Hit::TemplateItem(_) | Hit::ContextTest)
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
    /// 新增页 Hero 右上角的模板选择器（自绘）。
    EditTemplate,
    EditName,
    EditUrl,
    EditModelsUrl,
    EditAuth,
    EditKey,
    CopyKey,
    CopyBaseUrl,
    CopyAuthKey,
    Settings,
    Tools,
    CatalogSearch,
    CatalogToggleText,
    CatalogDeselectAll,
    EditModels,
    FetchModels,
    UseSuggestedModels,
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
    pub can_copy_base: bool,
    pub can_copy_key: bool,
    pub copied: Option<HeroCopyKind>,
    /// 已设置的模型槽位（key 小写 → value）。
    pub slots: Vec<(String, String)>,
    /// 需要展示在 hero 里的警告（未完成记录 / 配置不可读等）。
    pub warning: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeroCopyKind {
    BaseUrl,
    AuthKey,
}

#[derive(Clone, Debug, Default)]
pub struct ProviderRowVm {
    pub name: String,
    /// 头像里的首字符（空名称时由调用方填占位）。
    pub initial: String,
    /// 例如 "12 个模型"。
    pub meta: String,
    /// 是否是当前 Claude 配置实际对应的供应商。与「当前选中」相互独立：
    /// 用户浏览其他供应商时，真正的当前配置仍然保留「当前配置」标记。
    pub current: bool,
}

/// 主操作按钮「应用所选模型到 Claude」的反馈形态。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ApplyVisual {
    /// 普通可点击状态（或不可用），沿用 accent 主按钮。
    Idle,
    /// 后台正在应用：按钮底色变深，内部填充从左到右推进。
    Running {
        /// 已经展示的进度 0.0..=1.0。
        progress: f32,
        /// 轻微流光沿按钮循环的相位 0.0..1.0。
        sheen: f32,
    },
    /// 应用成功：绿色按钮 +「应用成功」。
    Success,
}

impl Default for ApplyVisual {
    fn default() -> Self {
        Self::Idle
    }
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
    pub settings: bool,
    pub tools: bool,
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
            settings: true,
            tools: true,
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
    /// 后台应用正在进行（期间列表/其他写操作锁定）。
    pub applying: bool,
    pub apply_view: ApplyVisual,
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
pub struct CatalogModelVm {
    pub id: String,
    pub checked: bool,
}

#[derive(Clone, Debug, Default)]
pub struct CatalogGroupVm {
    pub name: String,
    pub models: Vec<CatalogModelVm>,
    pub collapsed: bool,
}

/// Structured view of the last successful model fetch. The native textarea remains the
/// canonical saved text; toggles write through to it, and Edit as text is lossless.
#[derive(Clone, Debug, Default)]
pub struct CatalogVm {
    pub groups: Vec<CatalogGroupVm>,
    pub selected: usize,
    pub total: usize,
    pub query: String,
    pub text_mode: bool,
    pub search_focused: bool,
    pub scroll: f32,
    pub enabled: bool,
}

/// Conservative, deterministic grouping for APIs that return mostly bare IDs.
/// Explicit slash namespaces win; otherwise only well-known model families are grouped.
/// Everything unrecognised falls into the single "Other models" bucket.
pub fn catalog_group_for(id: &str) -> String {
    let trimmed = id.trim();
    if let Some((ns, rest)) = trimmed.split_once('/') {
        if !ns.is_empty() && !rest.is_empty() && ns.chars().count() <= 40 {
            return ns.to_string();
        }
    }
    let lower = trimmed.to_ascii_lowercase();
    // Family names may be followed by a separator or directly by a version digit
    // (`qwen3-coder-plus`, `phi4`), but not by arbitrary letters (`yield` is not `yi`).
    let starts = |p: &str| {
        lower == p
            || lower.strip_prefix(p).is_some_and(|rest| {
                rest.starts_with('-')
                    || rest.starts_with('_')
                    || rest.starts_with('.')
                    || rest.chars().next().is_some_and(|c| c.is_ascii_digit())
            })
    };
    let family = if starts("claude") { Some("Claude") }
        else if starts("gpt") || starts("chatgpt") || starts("codex") { Some("GPT") }
        else if lower.starts_with("o1") || lower.starts_with("o3") || lower.starts_with("o4") { Some("OpenAI o-series") }
        else if starts("gemini") || starts("gemma") { Some("Gemini") }
        else if starts("deepseek") { Some("DeepSeek") }
        else if starts("qwen") { Some("Qwen") }
        else if starts("llama") { Some("Llama") }
        else if starts("mistral") || starts("mixtral") || starts("codestral") || starts("pixtral") { Some("Mistral") }
        else if starts("grok") { Some("Grok") }
        else if starts("glm") { Some("GLM") }
        else if starts("kimi") || starts("moonshot") { Some("Kimi") }
        else if starts("doubao") { Some("Doubao") }
        else if starts("minimax") { Some("MiniMax") }
        else if starts("phi") { Some("Phi") }
        else if starts("command") { Some("Command") }
        else if starts("sonar") { Some("Sonar") }
        else if starts("ernie") { Some("ERNIE") }
        else if starts("yi") { Some("Yi") }
        else { None };
    family.map(str::to_string).unwrap_or_else(|| t("catalog.group.other").to_string())
}

#[derive(Clone, Debug, Default)]
pub struct EditorVm {
    pub title: String,
    /// 0 = Bearer 认证（AUTH_TOKEN），1 = API Key 认证（x-api-key）。
    pub auth_index: usize,
    pub key_hint: String,
    pub copied: bool,
    pub catalog: Option<CatalogVm>,
    pub fetch_label: String,
    pub fetching: bool,
    pub fetch_cancelling: bool,
    pub fetch_status: String,
    pub fetch_tone: Tone,
    /// 拉取失败/过滤为空后可一键填入的模板推荐模型按钮文案；`None` 时不显示。
    pub suggested_models_label: Option<String>,
    /// 右侧拉取卡片底部说明，由控制器按当前表单（模型列表地址 / 新增或编辑）生成。
    /// 为空（或仅空白）时几何按默认说明回退。
    pub fetch_caption: String,
    /// 新增页已选模板展示名；空字符串时画占位文案。编辑已有供应商时不显示模板选择器。
    pub template_label: String,
    /// 当前已应用模板在 `templates::all()` 中的下标（仅用于菜单勾选展示，不持久化）。
    pub template_selected: Option<usize>,
    pub template_open: bool,
    /// 仅新增页且无拉取/检测进行中时为 true。
    pub template_enabled: bool,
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
    i18n::estimate_text_width(s, size)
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

pub const LIST_GAP: f32 = control::LIST_GAP;
/// 供应商行改为两行布局：名称一行；下方是「N 个模型」或绿色的「当前配置」胶囊。
/// 这样当前配置标记不抢名称的横向空间，窄列也不会把供应商名挤短或让徽章压字。
pub const PROVIDER_ROW_H: f32 = control::ROW_PROVIDER;
pub const MODEL_ROW_H: f32 = control::ROW_MODEL;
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
pub const CAPTION_STRIP_H: f32 = i18n::CAPTION_STRIP_H;
/// 客户区顶部工具行的几何：只保留语言选择器与开机自启开关（逻辑坐标，贴客户区右缘）。
/// 原生标题栏的按钮、阴影、拖动和缩放不在这里模拟。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptionButtons {
    pub bar: Rect,
    /// 语言选择胶囊（窄于阈值时为 None）。
    pub language: Option<Rect>,
    /// 开机自启开关（位于语言选择胶囊左侧；与它同时显隐）。
    pub autostart: Option<Rect>,
}

impl CaptionButtons {
    pub fn new(width: f32) -> Self {
        let width = width.max(0.0);
        let bar = Rect::new(0.0, 0.0, width, CAPTION_STRIP_H);
        let layout = i18n::toolbar_layout(width, i18n::current_lang());
        let to_rect = |r: i18n::RectF| Rect::new(r.x, r.y, r.w, r.h);
        let language = layout.language.map(to_rect);
        let autostart = layout.autostart.map(to_rect);
        Self { bar, language, autostart }
    }

    /// 控件命中（只在客户区顶部工具行范围内）。
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        if !self.bar.contains(x, y) {
            return None;
        }
        if self.language.is_some_and(|r| r.contains(x, y)) {
            Some(Hit::Language)
        } else if self.autostart.is_some_and(|r| r.contains(x, y)) {
            Some(Hit::Autostart)
        } else {
            None
        }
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
pub const PAGE_PAD_X: f32 = space::S16;
pub const PAGE_TOP: f32 = space::S8;
/// 早期版本独立工具条的高度（仅保留给旧调用方/文档引用；新布局把徽章与刷新并入标题条）。
pub const TOPBAR_H: f32 = 32.0;
pub const TOPBAR_GAP: f32 = 8.0;
pub const HERO_GAP: f32 = space::S8;
pub const BOTTOM_PAD: f32 = space::S8;
pub const MIN_APP_W: f32 = 320.0;
pub const WB_HEAD_H: f32 = 44.0;
pub const HERO_PAD_X: f32 = space::S24;
/// 紧凑 Hero：上下内边距、eyebrow 行、标题/连接信息栅格、可选槽位的紧凑参数。
pub const HERO_PAD_TOP: f32 = space::S10;
pub const HERO_PAD_BOTTOM: f32 = space::S10;
pub const HERO_EYEBROW_H: f32 = 16.0;
pub const HERO_EYEBROW_GAP: f32 = space::S4;
pub const HERO_COL_GAP: f32 = space::S24;
pub const HERO_DETAIL_LABEL_W: f32 = 76.0;
/// 动态标签列宽：至少 HERO_DETAIL_LABEL_W，并容纳当前语言的两枚标签。
pub fn hero_detail_label_w() -> f32 {
    let base = est_width(t("field.base_url"), 11.0).ceil();
    let auth = est_width(t("hero.auth_key"), 11.0).ceil();
    (base.max(auth) + 10.0).max(HERO_DETAIL_LABEL_W)
}
pub const HERO_DETAIL_VALUE_GAP: f32 = 10.0;
pub const HERO_DETAIL_ROW_H: f32 = 18.0;
pub const HERO_DETAIL_GAP: f32 = 4.0;
pub const HERO_COPY_H: f32 = 24.0;
/// Both inline copy buttons reserve the wider of Copy/Copied so the value column never shifts.
pub fn hero_copy_width() -> f32 {
    let c = i18n::button_width(t("btn.copy"), Some(14.0), 9.0, 11.5, 5.0);
    let done = i18n::button_width(t("btn.copied"), Some(14.0), 9.0, 11.5, 5.0);
    c.max(done).max(62.0)
}
pub const HERO_STACK_GAP: f32 = space::S6;
pub const HERO_SLOTS_LABEL_W: f32 = 88.0;
/// 动态槽位左列宽：容纳当前语言的「可选槽位」标题与提示。
pub fn hero_slots_label_w() -> f32 {
    let title = est_width(t("hero.optional_slots"), 12.0).ceil();
    let hint = est_width(t("hero.optional_slots_hint"), 10.5).ceil();
    (title.max(hint) + 4.0).max(HERO_SLOTS_LABEL_W)
}
pub const HERO_SLOTS_MIN_W: f32 = 168.0;
pub const HERO_SLOTS_GAP: f32 = space::S16;
pub const HERO_SLOT_H: f32 = 33.0;
pub const HERO_SLOT_ROW_GAP: f32 = space::S8;
pub const HERO_SLOTS_DIVIDER_GAP: f32 = space::S8;
pub const HERO_SLOTS_TOP_GAP: f32 = space::S6;
/// 不含槽位的最小 Hero 高度（单行模型 + 连接信息 + 上下内边距）。
pub const HERO_MIN_H: f32 = 80.0;
pub const DECK_H: f32 = 72.0;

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
    /// 刷新按钮：放在 Hero 的「当前 Claude 配置 · 只读」右侧，不再是标题栏里的状态控件。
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
    /// Clipped value cells and fixed-right copy controls for Base URL and Auth Key.
    pub hero_base_value: Rect,
    pub hero_auth_value: Rect,
    pub hero_copy_base: Rect,
    pub hero_copy_auth: Rect,
    /// 槽位区域整体（None 表示没有槽位）。
    pub hero_slots: Option<Rect>,
    pub hero_slot_rects: Vec<Rect>,

    pub workbench: Rect,
    pub wb_head: Rect,
    pub settings_btn: Rect,
    /// Tools button sits immediately to the right of Settings with the same Soft capsule.
    pub tools_btn: Rect,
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
    pub apply_btn: Rect,
    pub deck_status: Rect,
}

fn btn_width(label: &str, icon: Option<f32>, pad_x: f32, font: f32, gap: f32) -> f32 {
    i18n::button_width(label, icon, pad_x, font, gap)
}

/// 主模型字号：随内容宽度温和放大（默认窗口约 31px，宽屏最高 36px）。
/// 早期版本用 50–76px 的展示大字，深色配置卡占据约四分之一窗口高度；现在改为紧凑的
/// 配置摘要条——模型名仍是视觉焦点，但把纵向空间还给真正承载操作的列表工作台。
pub fn hero_model_font(app_w: f32) -> f32 {
    (app_w * 0.026).clamp(24.0, 36.0)
}

/// 「刷新」胶囊的宽度（字体/图标/内边距与绘制层一致，最小 68）：主界面 Hero eyebrow 内使用。
pub fn caption_refresh_width() -> f32 {
    i18n::caption_refresh_width_for(i18n::current_lang())
}


/// Hero eyebrow 行中品牌导语与「只读」胶囊的布局估算：
/// 返回 `(文字左上 x, 导语实际推进宽, 只读胶囊宽)`。绘制层按真实字宽画文字与胶囊，
/// 几何层用同一组字号/字距估算，把刷新按钮紧随其后。
pub fn hero_eyebrow_metrics(inner_x: f32) -> (f32, f32, f32) {
    let label = t("hero.current_config");
    let tag = t("tag.read_only");
    let text_x = inner_x + 18.0 + 9.0;
    let text_w = est_width(label, 11.5) + 1.05 * label.chars().count() as f32;
    let pill_w = est_width(tag, 10.5) + 0.8 * 2.0 + 17.0;
    (text_x, text_w, pill_w)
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

        // No in-client toolbar: native DWM owns the title bar; content starts at the same
        // top rhythm as the editor card. Legacy topbar stays empty for layout API stability.
        g.topbar = Rect::new(0.0, 0.0, width, 0.0);
        let mut y = PAGE_TOP;

        // ---------------- Hero：紧凑的当前配置摘要条 ----------------
        let inner_x = app_x + HERO_PAD_X;
        let inner_w = app_w - HERO_PAD_X * 2.0;
        let mut hy = HERO_PAD_TOP; // 相对 hero 顶部
        g.hero_eyebrow_y = y + hy;
        // 刷新按钮紧跟 eyebrow 行里的「当前 Claude 配置」文字与「只读」胶囊之后。
        // 用与绘制相同的字宽估算口径计算紧随位置；间距留 12px，足以吸收 ClearType 字宽误差，
        // 不会盖住胶囊。按钮高 26px，与 eyebrow 同一垂直中心，仍远在 Hero 上/下边界之内。
        {
            let (eb_text_x, eb_w, pill_w) = hero_eyebrow_metrics(inner_x);
            let pill_right = eb_text_x + eb_w + 10.0 + pill_w;
            let refresh_w = caption_refresh_width().max(68.0);
            let refresh_h = 26.0f32;
            g.refresh_btn = Rect::new(
                (pill_right + 12.0).round(),
                g.hero_eyebrow_y + (HERO_EYEBROW_H - refresh_h) / 2.0,
                refresh_w,
                refresh_h,
            );
        }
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
        let label_w = hero_detail_label_w();
        // Values are single-line, ellipsized inside a flexible column. Copy controls have a
        // fixed width and fixed right edge, so even a very long URL/key can never push them out.
        let copy_w = hero_copy_width();
        let value_w = (right_w - label_w - HERO_DETAIL_VALUE_GAP - copy_w - HERO_DETAIL_GAP).max(60.0);
        let right_h = 2.0 * HERO_DETAIL_ROW_H + HERO_DETAIL_GAP;
        let grid_h = if stacked { left_h + HERO_STACK_GAP + right_h } else { left_h.max(right_h) };
        g.hero_grid = Rect::new(inner_x, y + grid_top, inner_w, grid_h);
        g.hero_stacked = stacked;
        g.hero_model_px = model_font;
        let details_top = y + detail_top_rel;
        g.hero_details = Rect::new(right_x, details_top, right_w, right_h);
        let value_x = right_x + label_w + HERO_DETAIL_VALUE_GAP;
        let copy_x = right_x + right_w - copy_w;
        let mid = details_top + HERO_DETAIL_ROW_H / 2.0;
        g.hero_base_value = Rect::new(value_x, details_top, value_w, HERO_DETAIL_ROW_H);
        g.hero_copy_base = Rect::new(copy_x, mid - HERO_COPY_H / 2.0, copy_w, HERO_COPY_H);
        let row2 = details_top + HERO_DETAIL_ROW_H + HERO_DETAIL_GAP;
        let mid2 = row2 + HERO_DETAIL_ROW_H / 2.0;
        g.hero_auth_value = Rect::new(value_x, row2, value_w, HERO_DETAIL_ROW_H);
        g.hero_copy_auth = Rect::new(copy_x, mid2 - HERO_COPY_H / 2.0, copy_w, HERO_COPY_H);
        hy = grid_top + grid_h;

        // 可选槽位：紧凑的单行键值小格。不再固定左侧 188px 标签列 + 205px 最小格宽，
        // 标签列只留 88px，常见 4 个槽位在默认窗口一行排开；更多槽位按可用宽度自动换行。
        if !vm.hero.slots.is_empty() {
            let slots_label_w = hero_slots_label_w();
            let avail = (inner_w - slots_label_w - 12.0).max(120.0);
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
                    inner_x + slots_label_w + 12.0 + col as f32 * (col_w + HERO_SLOTS_GAP),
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
        let add_w = btn_width(t("btn.add_provider"), Some(18.0), 16.0, 14.0, 8.0);
        let add_h = control::BUTTON;
        g.add_btn = Rect::new(
            wb_head.right() - control::WORKBENCH_INSET - add_w,
            wb_head.cy() - add_h / 2.0,
            add_w,
            add_h,
        );
        // Settings sits immediately to the right of the workbench title, with the same Soft
        // button geometry as Add provider. It is right-anchored by content, never by window edge.
        let title_text = t("main.title");
        // `est_width` 是 Regular 字重的粗略估算，而标题用 18px Semibold 逐字绘制；GDI 的
        // 小字号 hinting 还会让个别字宽随 DPI 略有变化。给实际字宽留出余量，否则宽窗口下
        // 六字中文标题也会被截成省略号，设置按钮便不再紧邻完整标题。
        let title_n = title_text.chars().count() as f32;
        let title_base = est_width(title_text, WORKBENCH_TITLE_PX);
        let wide_n = title_text.chars().filter(|c| (*c as u32) >= 0x2E80).count() as f32;
        let latin_base: String = title_text.chars().filter(|c| (*c as u32) < 0x2E80).collect();
        let title_reserved = title_base
            + est_width(&latin_base, WORKBENCH_TITLE_PX) * 0.15
            + wide_n * WORKBENCH_TITLE_PX * 0.065
            + 0.095 * title_n
            + 1.0;
        let settings_w = btn_width(t("btn.settings"), Some(18.0), 16.0, 14.0, 8.0);
        let tools_w = btn_width(t("btn.tools"), Some(18.0), 16.0, 14.0, 8.0);
        let hx = wb_head.x + control::WORKBENCH_INSET;
        // Reserve both capsules before "Add provider": [title] [Settings] [Tools] ... [Add].
        let max_settings_x = g.add_btn.x - space::S8 - tools_w - space::S8 - settings_w;
        let settings_x = (hx + title_reserved + space::S8).round().min(max_settings_x);
        g.settings_btn = Rect::new(settings_x, wb_head.cy() - add_h / 2.0, settings_w, add_h);
        g.tools_btn = Rect::new(settings_x + settings_w + space::S8, wb_head.cy() - add_h / 2.0, tools_w, add_h);
        let grid_top_y = wb_head.bottom();
        let grid_x0 = wb_x + 1.0;
        let grid_w0 = wb_w - 2.0;
        // 列宽随窗口流体分配：供应商 224–300、模型 260–420、详情吃剩余。
        let prov_w = (grid_w0 * 0.22).clamp(224.0, 300.0);
        let model_w = (grid_w0 * 0.26).clamp(260.0, 420.0);
        let details_w = (grid_w0 - prov_w - model_w).max(0.0);
        let inset = control::WORKBENCH_INSET;
        let inner_w = |w: f32| (w - inset * 2.0).max(0.0);
        let col_head_top = space::S8;
        let col_head_h = space::S20;
        let col_head_gap = space::S4;
        let col_head_inset = col_head_top + col_head_h + col_head_gap;
        let actions_gap_top = space::S6;
        let actions_h = control::BUTTON;
        let actions_gap_bottom = space::S8;

        // ---- 先量自然高度（窗口不够高时的最小布局） ----
        let n_prov = vm.providers.len();
        let n_model = vm.models.len();
        let prov_vp_nat = list_metrics(n_prov, PROVIDER_ROW_H, PROVIDER_LIST_MIN_H).1;
        let model_vp_nat = list_metrics(n_model, MODEL_ROW_H, MODEL_LIST_MIN_H).1;
        let details_body_w = inner_w(details_w);
        let details_body_nat = details_body_height(details_body_w, vm.details.as_ref());
        // 各列除视口外的固定占高必须与下方绘制的内边距、动作条使用同一组 token：
        // 供应商 = 列表底衬 4 + 间距 6 + 动作区 36 + 底 8 + list_top(8+20+4) = 86；
        // 模型 = 4 + 底 8 + list_top32 = 44；详情 = 标题区 8+20+4 + 底 8 = 40。
        let prov_chrome_h = col_head_inset + space::S4 + actions_gap_top + actions_h + actions_gap_bottom;
        let model_chrome_h = col_head_inset + space::S4 + space::S8;
        let details_chrome_h = col_head_inset + space::S8;
        let natural_grid_h = (prov_chrome_h + prov_vp_nat)
            .max(model_chrome_h + model_vp_nat)
            .max(details_chrome_h + details_body_nat);
        // ---- 纵向撑满：剩余高度全部给列表视口，让工作台一直铺到窗口底部 ----
        let avail_grid_h = height - (grid_top_y + DECK_H + 1.0 + BOTTOM_PAD);
        let grid_h = natural_grid_h.max(avail_grid_h);

        // 供应商列
        {
            let cap = if n_prov == 0 { 0.0 } else { (grid_h - prov_chrome_h).max(0.0) };
            let (natural, viewport, _) = list_metrics(n_prov, PROVIDER_ROW_H, cap);
            g.prov_natural_h = natural;
            g.prov_viewport_h = viewport;
            g.prov_scroll = clamp_list_scroll(vm.prov_scroll, n_prov, PROVIDER_ROW_H, viewport);
            let col = Rect::new(grid_x0, grid_top_y, prov_w, grid_h);
            g.providers_col = col;
            g.prov_head = Rect::new(col.x + inset, col.y + col_head_top, inner_w(col.w), col_head_h);
            let list_top = col.y + col_head_inset;
            g.prov_list = Rect::new(col.x + inset, list_top, inner_w(col.w), viewport + space::S4);
            for i in 0..n_prov {
                let row_y = list_top + space::S2 + i as f32 * (PROVIDER_ROW_H + LIST_GAP) - g.prov_scroll;
                g.prov_rows.push(Rect::new(col.x + inset, row_y, inner_w(col.w), PROVIDER_ROW_H));
            }
            let actions_top = g.prov_list.bottom() + actions_gap_top;
            g.library_actions = Rect::new(col.x + inset, actions_top, inner_w(col.w), actions_h);
            let edit_w = btn_width(t("btn.edit"), Some(16.0), 10.0, 13.0, 6.0);
            let del_w = btn_width(t("btn.delete"), Some(16.0), 10.0, 13.0, 6.0);
            let action_y = actions_top + (actions_h - control::BUTTON_COMPACT) / 2.0;
            g.edit_btn = Rect::new(col.x + inset, action_y, edit_w, control::BUTTON_COMPACT);
            g.delete_btn = Rect::new(g.edit_btn.right() + space::S2, action_y, del_w, control::BUTTON_COMPACT);
        }
        // 模型列
        {
            let cap = if n_model == 0 { 0.0 } else { (grid_h - model_chrome_h).max(0.0) };
            let (natural, viewport, _) = list_metrics(n_model, MODEL_ROW_H, cap);
            g.model_natural_h = natural;
            g.model_viewport_h = viewport;
            g.model_scroll = clamp_list_scroll(vm.model_scroll, n_model, MODEL_ROW_H, viewport);
            let col = Rect::new(grid_x0 + prov_w, grid_top_y, model_w, grid_h);
            g.models_col = col;
            g.model_head = Rect::new(col.x + inset, col.y + col_head_top, inner_w(col.w), col_head_h);
            let list_top = col.y + col_head_inset;
            g.model_list = Rect::new(col.x + inset, list_top, inner_w(col.w), viewport + space::S4);
            for i in 0..n_model {
                let row_y = list_top + space::S2 + i as f32 * (MODEL_ROW_H + LIST_GAP) - g.model_scroll;
                g.model_rows.push(Rect::new(col.x + inset, row_y, inner_w(col.w), MODEL_ROW_H));
            }
        }
        // 详情列
        {
            let col = Rect::new(grid_x0 + prov_w + model_w, grid_top_y, details_w, grid_h);
            g.details_col = col;
            g.details_head = Rect::new(col.x + inset, col.y + col_head_top, inner_w(col.w), col_head_h);
            let body_w = inner_w(col.w);
            let body_h = details_body_height(body_w, vm.details.as_ref());
            g.details_body = Rect::new(col.x + inset, col.y + col_head_inset, body_w, body_h);
        }
        g.wb_grid = Rect::new(grid_x0, grid_top_y, grid_w0, grid_h);

        // ---------------- 底栏 ----------------
        let deck_top = grid_top_y + grid_h;
        g.deck = Rect::new(wb_x + 1.0, deck_top, wb_w - 2.0, DECK_H);
        // 按钮（右对齐）
        let apply_label = t("btn.apply");
        let apply_w = btn_width(apply_label, Some(18.0), 20.0, 14.0, 8.0).max(120.0);
        let undo_w = btn_width(t("btn.undo"), Some(18.0), 14.0, 14.0, 8.0).max(120.0);
        let apply_h = control::BUTTON_PRIMARY;
        let small_h = control::BUTTON;
        let actions_right = g.deck.right() - control::WORKBENCH_INSET;
        let cy_deck = g.deck.cy();
        let action_gap = space::S6;
        g.apply_btn = Rect::new(actions_right - apply_w, cy_deck - apply_h / 2.0, apply_w, apply_h);
        g.undo_btn = Rect::new(g.apply_btn.x - action_gap - undo_w, cy_deck - small_h / 2.0, undo_w, small_h);
        let status_x = g.deck.x + control::WORKBENCH_INSET;
        g.deck_status = Rect::new(
            status_x,
            cy_deck - 31.0,
            (g.undo_btn.x - 22.0 - status_x).max(80.0),
            62.0,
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
            &mut self.apply_btn,
            &mut self.refresh_btn,
            &mut self.settings_btn,
            &mut self.tools_btn,
            &mut self.hero_base_value,
            &mut self.hero_auth_value,
            &mut self.hero_copy_base,
            &mut self.hero_copy_auth,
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
        if self.settings_btn.contains(x, y) && en.settings {
            return Some(Hit::Settings);
        }
        if self.tools_btn.contains(x, y) && en.tools {
            return Some(Hit::Tools);
        }
        if self.hero_copy_base.contains(x, y) && vm.hero.can_copy_base {
            return Some(Hit::CopyBaseUrl);
        }
        if self.hero_copy_auth.contains(x, y) && vm.hero.can_copy_key {
            return Some(Hit::CopyAuthKey);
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
            Focus::Apply => self.apply_btn,
            Focus::Settings => self.settings_btn,
            Focus::Tools => self.tools_btn,
            Focus::CopyBaseUrl => self.hero_copy_base,
            Focus::CopyAuthKey => self.hero_copy_auth,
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
    // 名称本身已经表明身份，不再预留单独的 dt「名称」行（原 16.5 行高 + 1 间距）。
    let mut h = name_lines * 25.65 + 6.0 + 16.5 + 12.0;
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
        None => t("details.models_url_unset").to_string(),
    };
    let models_w = if d.models_url.is_some() { width - 80.0 } else { width };
    h += 16.5 + 2.0 + est_lines(&models_text, models_w, 12.0 * 0.62) as f32 * 19.2;
    h
}

// ---------------------------------------------------------------------------
// 编辑页几何
// ---------------------------------------------------------------------------

/// 标题和模板触发器共享标题行；右侧触发器宽度从这里扣除，与已删除的引导段无关。
pub const EDITOR_TITLE_MAX_W: f32 = 620.0;
pub const EDITOR_HERO_PAD_X: f32 = space::S24;
pub const EDITOR_BODY_PAD_X: f32 = space::S24;
pub const SECTION_HEAD_W: f32 = 160.0;
pub const SECTION_GAP: f32 = space::S24;
pub const FIELD_GAP: f32 = space::S10;
pub const INPUT_H: f32 = control::INPUT;
/// 认证凭据区标签行里的「复制 Key」小胶囊高度（只占标签行，不挤输入框）。
pub const COPY_BTN_H: f32 = control::COPY;
pub const TEXTAREA_H: f32 = 176.0;
pub fn editor_note() -> &'static str {
    t("editor.note")
}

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
    /// 新增页 Hero 右上角的模板下拉触发器（编辑页为零矩形且不绘制）。
    pub tpl_select: Rect,
    pub eyebrow_y: f32,
    /// 标题顶部 y 与字号。
    pub title_y: f32,
    pub title_font: f32,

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
    /// Bottom toolbar under the model catalog (full field width).
    pub fetch_aside: Rect,
    pub fetch_btn: Rect,
    /// "Deselect all" sits immediately left of "Edit as text" while the structured list is shown.
    pub catalog_deselect_btn: Option<Rect>,
    pub catalog_toggle_btn: Option<Rect>,
    pub fetch_status: Option<Rect>,
    /// Template fallback button, inline after Fetch in the bottom toolbar.
    pub suggested_btn: Option<Rect>,
    pub aside_caption: Rect,
    pub catalog: Option<CatalogGeometry>,

    pub footer: Rect,
    pub error: Option<Rect>,
    pub note: Rect,
    pub cancel_btn: Rect,
    pub save_btn: Rect,
}

// ---------------------------------------------------------------------------
// Fetched catalog geometry (painted inside the model field, native EDIT hidden)
// ---------------------------------------------------------------------------

pub const CATALOG_HEADER_H: f32 = 44.0;
pub const CATALOG_GROUP_H: f32 = 30.0;
pub const CATALOG_MODEL_H: f32 = 28.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogRowKind {
    Group { group: usize, collapsed: bool },
    Model { group: usize, model: usize },
}

#[derive(Clone, Copy, Debug)]
pub struct CatalogRowGeometry {
    pub rect: Rect,
    pub kind: CatalogRowKind,
}

#[derive(Clone, Debug, Default)]
pub struct CatalogGeometry {
    pub area: Rect,
    pub search: Rect,
    pub clear: Option<Rect>,
    pub viewport: Rect,
    pub rows: Vec<CatalogRowGeometry>,
    pub content_h: f32,
    pub max_scroll: f32,
    pub scroll: f32,
    pub thumb: Option<Rect>,
}

impl CatalogGeometry {
    pub fn hit(&self, x: f32, y: f32, enabled: bool) -> Option<Hit> {
        if !enabled || !self.area.contains(x, y) { return None; }
        if let Some(c) = self.clear { if c.contains(x, y) { return Some(Hit::CatalogClear); } }
        if self.search.contains(x, y) { return Some(Hit::CatalogSearch); }
        if self.viewport.contains(x, y) {
            for (i, row) in self.rows.iter().enumerate() {
                if row.rect.contains(x, y) && row.rect.bottom() > self.viewport.y && row.rect.y < self.viewport.bottom() {
                    return Some(Hit::CatalogItem(i));
                }
            }
        }
        None
    }
}

/// Build visible group/model rows and scrollbar geometry from the current catalog model.
pub fn catalog_layout(area: Rect, vm: &CatalogVm) -> CatalogGeometry {
    let search = Rect::new(area.x + 10.0, area.y + 8.0, (area.w - 20.0).max(40.0), 28.0);
    let clear = (!vm.query.is_empty()).then(|| Rect::new(search.right() - 28.0, search.cy() - 11.0, 22.0, 22.0));
    let viewport = Rect::new(area.x + 1.0, area.y + CATALOG_HEADER_H, (area.w - 2.0).max(1.0), (area.h - CATALOG_HEADER_H - 1.0).max(0.0));
    // Measure first so even an absurd requested offset can be clamped before any coordinates
    // are formed (subtracting 1e9 then adding it back would lose all f32 precision).
    let mut total_h = 4.0f32;
    for group in &vm.groups {
        total_h += CATALOG_GROUP_H;
        if !group.collapsed { total_h += group.models.len() as f32 * CATALOG_MODEL_H; }
    }
    let content_h = total_h + 6.0;
    let max_scroll = (content_h - viewport.h).max(0.0);
    let scroll = vm.scroll.clamp(0.0, max_scroll);
    let mut rows = Vec::new();
    let mut cy = 4.0f32;
    for (gi, group) in vm.groups.iter().enumerate() {
        rows.push(CatalogRowGeometry { rect: Rect::new(area.x + 6.0, viewport.y + cy - scroll, (area.w - 12.0).max(20.0), CATALOG_GROUP_H), kind: CatalogRowKind::Group { group: gi, collapsed: group.collapsed } });
        cy += CATALOG_GROUP_H;
        if !group.collapsed {
            for (mi, _) in group.models.iter().enumerate() {
                rows.push(CatalogRowGeometry { rect: Rect::new(area.x + 10.0, viewport.y + cy - scroll, (area.w - 20.0).max(20.0), CATALOG_MODEL_H), kind: CatalogRowKind::Model { group: gi, model: mi } });
                cy += CATALOG_MODEL_H;
            }
        }
    }
    let thumb = if max_scroll > 0.5 && viewport.h > 8.0 {
        let track_h = viewport.h - 8.0;
        let th = (track_h * viewport.h / content_h).max(24.0).min(track_h);
        let ty = viewport.y + 4.0 + (track_h - th) * (scroll / max_scroll);
        Some(Rect::new(area.right() - 7.0, ty, 3.0, th))
    } else { None };
    CatalogGeometry { area, search, clear, viewport, rows, content_h, max_scroll, scroll, thumb }
}

/// 编辑页动态文字（标题、拉取状态、底部说明、校验错误）的最大展示行数。
/// 正常尺寸下自然排版优先；只有文字长到把卡片撑出窗口时，才从低优先级到高优先级逐行收紧，
/// 由绘制层在 rect 内用省略号收尾。硬上限避免超长粘贴让几何计算或布局无限增长。
#[derive(Clone, Copy, Debug)]
pub(crate) struct EditorLineLimits {
    title: usize,
    status: usize,
    caption: usize,
    error: usize,
}

impl EditorLineLimits {
    pub(crate) const HARD: Self = Self { title: 8, status: 32, caption: 32, error: 32 };
}

impl EditorGeometry {
    /// 常规视口优先整卡可见：先按自然行数排版；若动态文字使卡片高过视口，再逐步截短说明/状态/错误，
    /// 保证正常窗口（1000×720 起）整张表单始终在窗口内。
    ///
    /// 小屏工作区可能连原生标题栏之外都无法容纳 720 逻辑高；此时即使把动态文字收到最低行数，
    /// 固定的 Hero/标签/输入框仍放不下。此时保留自然文案并返回正的 `max_scroll`，由控制器移动
    /// 整张卡片与原生子窗口，让页脚与模型区可以通过滚轮或 PageUp/PageDown/Home/End 到达。
    pub fn new(width: f32, height: f32, vm: &EditorVm, requested_scroll: f32) -> Self {
        let (natural, used) = Self::layout(width, height, vm, requested_scroll, EditorLineLimits::HARD);
        if natural.max_scroll <= 0.0 {
            return natural;
        }
        let mut limits = used;
        loop {
            // 底部说明是辅助信息，先收紧；校验错误对用户最有行动价值，最后才截短。
            let reduced = if limits.caption > 1 {
                limits.caption -= 1;
                true
            } else if limits.title > 1 {
                limits.title -= 1;
                true
            } else if limits.status > 1 {
                limits.status -= 1;
                true
            } else if limits.error > 1 {
                limits.error -= 1;
                true
            } else {
                false
            };
            if !reduced {
                // 已经收到最低行数仍超出视口：说明是视口本身放不下固定表单，而不是动态文字太多。
                // 不再靠继续截字“适配”，保留自然文案并让整页滚动把页脚/模型区带进视口。
                return natural;
            }
            let fitted = Self::layout(width, height, vm, requested_scroll, limits).0;
            if fitted.max_scroll <= 0.0 {
                return fitted;
            }
        }
    }

    pub(crate) fn layout(
        width: f32,
        height: f32,
        vm: &EditorVm,
        requested_scroll: f32,
        limits: EditorLineLimits,
    ) -> (Self, EditorLineLimits) {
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
        let inner_w = app_w - EDITOR_HERO_PAD_X - EDITOR_BODY_PAD_X;
        let inner_x = app_x + EDITOR_HERO_PAD_X;

        // 常规视口不滚动：高度充足时保持原设计间距；窗口变矮时在 720..880 之间连续收紧
        // 垂直留白、Hero/标题字号与拉取卡片内边距，最低 720 仍把整张卡片（包括底部取消/保存
        // 与拉取卡片说明）完整放进窗口。常规默认 920 高仍取原尺寸；受工作区限制更矮时
        // 自然排版溢出由 max_scroll/scroll 表达，控制器仅在这种受限视口滚动整页。
        let room = ((height - 720.0) / (880.0 - 720.0)).clamp(0.0, 1.0);
        let mix_room = |dense: f32, roomy: f32| dense + (roomy - dense) * room;

        // Hero 文字估算
        let roomy_title_font = (width * 0.021).clamp(24.0, 30.0);
        let title_font = mix_room(22.0, roomy_title_font);
        let title_lines_n = est_lines(&vm.title, inner_w, title_font * 0.96).clamp(1, limits.title);
        let title_lines = title_lines_n as f32;
        // 存储范围只在保存按钮旁说明一次；hero 只保留 eyebrow、标题与新增页模板触发器。
        let hero_pad_top = mix_room(space::S6, space::S12);
        let hero_gap_after_eyebrow = mix_room(space::S4, space::S6);
        let hero_pad_bottom = mix_room(space::S6, space::S10);
        let title_y = hero_pad_top + 17.5 + hero_gap_after_eyebrow;
        let hero_h = title_y + title_lines * title_font * 1.27 + hero_pad_bottom;

        // 先用自然坐标从 y=0 开始，最终整体平移到 base（正常不滚动；受限视口最多移出 PAGE_TOP 底部内边距）。
        let card_x = app_x;
        let _card_y = PAGE_TOP;
        // 先量出 footer 与各 section 的高度（只依赖 y 偏移的内部相对量）
        let fields_w = inner_w - SECTION_HEAD_W - SECTION_GAP;
        let fields_x = inner_x + SECTION_HEAD_W + SECTION_GAP;
        let sec1_pad_top = mix_room(space::S6, 14.0);
        let sec1_pad_bottom = mix_room(space::S6, space::S12);
        let sec23_pad_top = mix_room(space::S6, space::S12);
        let sec23_pad_bottom = mix_room(space::S6, space::S12);
        let label_to_input = mix_room(22.0, 24.0);
        let input_to_hint = mix_room(space::S2, 3.0);
        let field_row_gap = mix_room(space::S6, space::S10);

        // ---- 分区轨只保留编号与小标题；字段标签已说明每节用途。 ----
        let head_height = 20.5 + 17.0 * 1.4;

        // ---- 第一节：连接信息 ----
        let s1_head_h = head_height;
        let row_w = fields_w;
        // 供应商名称列至少 230px（空间足够时）：1000 宽窗口下让 17 字的名称提示保持单行；
        // 只按 58% 对半分时名称列只有 196px，会无谓多占 18.6px 高度，Base URL 仍分到 440px 以上。
        let min_name_w = if row_w >= 416.0 { 230.0 } else { 170.0 };
        let mut name_w = ((row_w - 16.0) * 0.58 / 2.0).max(170.0).max(min_name_w);
        if name_w > row_w - 16.0 - 170.0 {
            name_w = (row_w - 16.0 - 170.0).max(120.0);
        }
        let url_w = (row_w - 16.0 - name_w).max(0.0);
        // 先以相对 y 计算
        let s1_top_rel = 0.0;
        let s1_label_y = sec1_pad_top;
        let name_label_rel = s1_label_y;
        let name_rel = name_label_rel + label_to_input;
        // 名称由标签和示例占位说明，不再附加第二行解释，也没有独立 hint 盒。
        let name_group_h = label_to_input + INPUT_H;
        // url hint（保留 /v1 结尾限制）
        let url_hint_text = t("editor.url.hint");
        let url_hint_h = est_lines(url_hint_text, url_w, 12.0) as f32 * 18.6;
        let url_group_h = label_to_input + INPUT_H + input_to_hint + url_hint_h;
        let row1_h = name_group_h.max(url_group_h);
        let models_url_label_rel = s1_label_y + row1_h + field_row_gap;
        let models_url_rel = models_url_label_rel + label_to_input;
        let models_url_hint_text = t("editor.models_url.hint");
        let models_url_hint_rel = models_url_rel + INPUT_H + input_to_hint;
        let models_url_hint_h =
            est_lines(models_url_hint_text, fields_w, 12.0) as f32 * 18.6;
        let s1_fields_h = models_url_hint_rel + models_url_hint_h - s1_label_y;
        let s1_h = sec1_pad_top + s1_fields_h.max(s1_head_h) + sec1_pad_bottom;
        let s1_top = hero_h;
        let _ = s1_top_rel;

        // ---- 第二节：认证凭据 ----
        let s2_head_h = head_height;
        let s2_top_rel = s1_top + s1_h + 1.0;
        let s2_fields_top_rel = s2_top_rel + sec23_pad_top;
        let auth_w = 264.0f32.min((fields_w - 16.0) * 0.5).max(120.0);
        let key_w = (fields_w - 16.0 - auth_w).max(0.0);
        // 认证方式与 API Key 是同一行的两个字段：两枚标签共用一条基线，两只 44px 输入框
        // 顶边也严格相等。旧布局把「复制 Key」做成 44px 高并与标签同排，导致 API Key 标签
        // 下沉 11.5px、输入框整体比认证方式低 22.5px；现在复制按钮缩成标签行内的 24px 小胶囊，
        // 不再占据输入框所在行。
        let auth_label_rel = s2_fields_top_rel;
        let auth_rel = auth_label_rel + label_to_input;
        let key_label_rel = s2_fields_top_rel;
        let key_rel = key_label_rel + label_to_input;
        let key_label_row_rel =
            key_label_rel - (COPY_BTN_H - 19.5) / 2.0; // 24px 按钮与 19.5px 标签行垂直居中对齐
        let key_hint_rel = key_rel + INPUT_H + input_to_hint;
        let key_hint_h = est_lines(&vm.key_hint, key_w, 12.0) as f32 * 18.6;
        let s2_fields_h = key_hint_rel + key_hint_h - s2_fields_top_rel;
        let s2_h = sec23_pad_top + s2_fields_h.max(s2_head_h) + sec23_pad_bottom;

        // ---- 第三节：模型目录 ----
        let s3_head_h = head_height;
        let s3_top_rel = s2_top_rel + s2_h + 1.0;
        let s3_fields_top_rel = s3_top_rel + sec23_pad_top;
        let models_label_rel = s3_fields_top_rel;
        let models_layout_top_rel = models_label_rel + label_to_input;
        // Full-width model catalog with a compact action row BELOW it. Fetch no longer
        // steals a permanent right-hand column: both the native text fallback and the
        // structured catalog use the entire field width.
        let catalog_min_h = mix_room(106.0, 154.0);
        let toolbar_gap = mix_room(space::S6, space::S10);
        let toolbar_item_gap = space::S8;
        let fetch_w = [t("editor.fetch_models"), t("editor.fetch_cancel"), t("editor.fetch_cancelling")]
            .into_iter()
            .map(|l| btn_width(l, Some(18.0), 16.0, 14.0, 8.0))
            .fold(128.0f32, f32::max);
        let has_catalog = vm.catalog.is_some();
        let deselect_w = btn_width(t("catalog.deselect_all"), None, 12.0, 13.0, 6.0).max(84.0);
        let show_deselect = vm.catalog.as_ref().is_some_and(|c| !c.text_mode);
        let toggle_w = btn_width(t("catalog.edit_text"), Some(16.0), 12.0, 13.0, 6.0)
            .max(btn_width(t("catalog.show_list"), Some(16.0), 12.0, 13.0, 6.0))
            .max(112.0);
        let has_suggested_btn = vm.suggested_models_label.as_deref().is_some_and(|s| !s.trim().is_empty());
        let suggested_w = vm.suggested_models_label.as_deref()
            .map(|l| btn_width(l.trim(), Some(16.0), 12.0, 13.0, 7.0))
            .unwrap_or(0.0);
        // Horizontal order: Fetch | Deselect all | Edit as text | suggested fallback | status text -> right edge.
        let fetch_rel_x = fields_x;
        let mut next_x = fetch_rel_x + fetch_w + toolbar_item_gap;
        let deselect_rel_x = show_deselect.then_some(next_x);
        if show_deselect { next_x += deselect_w + toolbar_item_gap; }
        let toggle_rel_x = has_catalog.then_some(next_x);
        if has_catalog { next_x += toggle_w + toolbar_item_gap; }
        let suggested_rel_x = has_suggested_btn.then_some(next_x);
        if has_suggested_btn { next_x += suggested_w + toolbar_item_gap; }
        let status_rel_x = next_x.max(fetch_rel_x + fetch_w + space::S12);
        let status_w = (fields_x + fields_w - status_rel_x).max(24.0);
        const GDI_STATUS_WIDTH_FACTOR: f32 = 0.88;
        let status_lines = if vm.fetch_status.trim().is_empty() {
            0
        } else {
            est_lines(&vm.fetch_status, (status_w - 24.0).max(1.0) * GDI_STATUS_WIDTH_FACTOR, 13.0).min(limits.status)
        };
        let status_text_h = status_lines as f32 * 21.84;
        let toolbar_content_h = control::BUTTON.max(status_text_h);
        let caption_text = if vm.fetch_caption.trim().is_empty() { default_fetch_caption() } else { vm.fetch_caption.as_str() };
        const GDI_CAPTION_WIDTH_FACTOR: f32 = 0.78;
        let caption_gap = mix_room(space::S4, space::S6);
        let caption_lines = est_lines(caption_text, fields_w * GDI_CAPTION_WIDTH_FACTOR, 11.5).clamp(1, limits.caption);
        let caption_text_h = caption_lines as f32 * 17.825;
        // When the template fallback button is offered it takes the caption slot; the
        // caption is omitted instead of stacking more height into the compact form.
        let toolbar_h = toolbar_content_h + if has_suggested_btn { 0.0 } else { caption_gap + caption_text_h };
        let mut catalog_h = catalog_min_h;
        let mut s3_fields_h = models_label_rel + label_to_input + catalog_h + toolbar_gap + toolbar_h - s3_fields_top_rel;
        let mut s3_h = sec23_pad_top + s3_fields_h.max(s3_head_h) + sec23_pad_bottom;

        // ---- footer ----
        // footer 的按钮宽度
        let save_w = btn_width(t("btn.save_provider"), Some(18.0), 20.0, 14.0, 8.0).max(120.0);
        let cancel_w = btn_width(t("btn.cancel"), None, 16.0, 14.0, 8.0).max(62.0);
        let buttons_w = cancel_w + 8.0 + save_w;
        let feedback_w = (inner_w - buttons_w - 24.0).max(100.0);
        let err_lines = vm
            .edit_error
            .as_ref()
            .filter(|e| !e.trim().is_empty())
            .map(|e| est_lines(e, feedback_w - 24.0, 13.0).clamp(1, limits.error))
            .unwrap_or(0);
        let err_h = err_lines as f32 * 20.15 + if err_lines > 0 { 6.0 } else { 0.0 };
        let note_lines = est_lines(editor_note(), feedback_w - 21.0, 12.0) as f32;
        let note_h = note_lines * 19.2;
        let footer_content_h = (err_h + note_h).max(control::BUTTON_PRIMARY);
        let footer_pad_y = space::S10;
        let footer_h = 1.0 + footer_pad_y + footer_content_h + footer_pad_y;
        let natural_body_h = s3_top_rel + s3_h + 1.0 + footer_h;
        let doc_top = PAGE_TOP;
        // 正常内容时卡片顶边固定在客户区工具行下方，底边与窗口底部保持与主界面一致的
        // PAGE_TOP 安全边距；footer 不再紧跟第三节构成一张“内容高度卡片”。
        // 多出的高度全部给第三节的模型文本域/拉取区，表单上半部间距、字号和底部按钮高度不变。
        let viewport_card_h = (height - doc_top - PAGE_TOP).max(0.0);
        let card_h = natural_body_h.max(viewport_card_h);
        let extra_h = (card_h - natural_body_h).max(0.0);
        if extra_h > 0.0 {
            catalog_h += extra_h;
            s3_fields_h += extra_h;
            s3_h += extra_h;
        }
        let footer_top_rel = s3_top_rel + s3_h + 1.0;
        let toolbar_y_rel = models_layout_top_rel + catalog_h + toolbar_gap;
        let button_y_rel = toolbar_y_rel + (toolbar_content_h - control::BUTTON) / 2.0;
        let status_y_rel = toolbar_y_rel + (toolbar_content_h - status_text_h) / 2.0;
        let aside_caption_y = toolbar_y_rel + toolbar_content_h + caption_gap;

        // 只有自然内容连“视口底部再留 PAGE_TOP”都放不下时，才允许滚动/触发自动截短保护；
        // 正常 1000×720、1252×920、1920×1040 的视口填充不会产生滚动。受限视口即使收到的
        // requested_scroll 超出新的上限也在这里钳制，保证滚到底时页脚底边正好落在视口底部内边距。
        let visible_bottom = doc_top + natural_body_h;
        // content_height 记录内容真实需要的自然底边；card.bottom() 是铺到视口底部的可见外框。
        // 两者在正常窗口下不再相等，正是“footer 贴底、第三节吃掉多余高度”的几何来源。
        g.content_height = visible_bottom;
        let viewport_bottom = height - PAGE_TOP;
        g.max_scroll = (visible_bottom - viewport_bottom).max(0.0);
        g.scroll = requested_scroll.clamp(0.0, g.max_scroll);
        let base = doc_top - g.scroll;

        g.card = Rect::new(card_x, base, app_w, card_h);
        g.hero = Rect::new(card_x, base, app_w, hero_h);
        g.eyebrow_y = base + hero_pad_top;
        g.title_y = base + title_y;
        g.title_font = title_font;

        let s1b = base + s1_top;
        g.sec1 = Rect::new(card_x, s1b, app_w, s1_h);
        g.sec2 = Rect::new(card_x, base + s2_top_rel, app_w, s2_h);
        g.sec3 = Rect::new(card_x, base + s3_top_rel, app_w, s3_h);
        g.s1_head = Rect::new(inner_x, s1b + sec1_pad_top, SECTION_HEAD_W, s1_head_h);
        g.s1_fields = Rect::new(fields_x, s1b + s1_label_y, fields_w, s1_fields_h);
        g.s2_head = Rect::new(inner_x, base + s2_top_rel + sec23_pad_top, SECTION_HEAD_W, s2_head_h);
        g.s2_fields = Rect::new(fields_x, base + s2_fields_top_rel, fields_w, s2_fields_h);
        g.s3_head = Rect::new(inner_x, base + s3_top_rel + sec23_pad_top, SECTION_HEAD_W, s3_head_h);
        g.s3_fields = Rect::new(fields_x, base + s3_fields_top_rel, fields_w, s3_fields_h);

        g.name_label = Rect::new(fields_x, s1b + name_label_rel, name_w, 19.5);
        g.name = Rect::new(fields_x, s1b + name_rel, name_w, INPUT_H);
        g.url_label = Rect::new(fields_x + name_w + 16.0, s1b + name_label_rel, url_w, 19.5);
        g.url = Rect::new(fields_x + name_w + 16.0, s1b + name_rel, url_w, INPUT_H);
        g.url_hint = Rect::new(fields_x + name_w + 16.0, s1b + name_rel + INPUT_H + input_to_hint, url_w, url_hint_h.max(18.6));
        g.models_url_label = Rect::new(fields_x, s1b + models_url_label_rel, fields_w, 19.5);
        g.models_url = Rect::new(fields_x, s1b + models_url_rel, fields_w, INPUT_H);
        g.models_url_hint = Rect::new(fields_x, s1b + models_url_hint_rel, fields_w, models_url_hint_h.max(18.6));

        g.auth_label = Rect::new(fields_x, base + auth_label_rel, auth_w, 19.5);
        g.auth = Rect::new(fields_x, base + auth_rel, auth_w, INPUT_H);
        g.key_label_row = Rect::new(fields_x + auth_w + 16.0, base + key_label_row_rel, key_w, COPY_BTN_H);
        g.key_label = Rect::new(g.key_label_row.x, base + key_label_rel, (key_w - 100.0).max(60.0), 19.5);
        let copy_w = if vm.editing {
            btn_width(if vm.copied { t("btn.copied") } else { t("btn.copy_key") }, Some(14.0), 11.0, 12.0, 6.0)
        } else {
            0.0
        };
        g.copy_btn = if vm.editing {
            Rect::new(g.key_label_row.right() - copy_w, base + key_label_row_rel, copy_w, COPY_BTN_H)
        } else {
            Rect::new(g.key_label_row.right(), base + key_label_row_rel, 0.0, 0.0)
        };
        g.key = Rect::new(g.key_label_row.x, base + key_rel, key_w, INPUT_H);
        g.key_hint = Rect::new(g.key_label_row.x, base + key_hint_rel, key_w, key_hint_h.max(18.6));

        g.models_label = Rect::new(fields_x, base + models_label_rel, fields_w, 19.5);
        g.models = Rect::new(fields_x, base + models_layout_top_rel, fields_w, catalog_h);
        g.fetch_aside = Rect::new(fields_x, base + toolbar_y_rel, fields_w, toolbar_h);
        g.fetch_btn = Rect::new(fetch_rel_x, base + button_y_rel, fetch_w, control::BUTTON);
        g.catalog_deselect_btn = deselect_rel_x.map(|x| Rect::new(x, base + button_y_rel, deselect_w, control::BUTTON));
        g.catalog_toggle_btn = toggle_rel_x.map(|x| Rect::new(x, base + button_y_rel, toggle_w, control::BUTTON));
        g.fetch_status = (status_lines > 0).then(|| Rect::new(status_rel_x, base + status_y_rel, status_w, status_text_h));
        g.suggested_btn = suggested_rel_x.map(|x| Rect::new(x, base + toolbar_y_rel + (toolbar_content_h - 34.0) / 2.0, suggested_w, 34.0));
        g.aside_caption = Rect::new(fields_x, base + aside_caption_y, fields_w, caption_text_h);
        g.catalog = vm.catalog.as_ref().map(|c| catalog_layout(g.models, c));

        // 新增页 Hero 右上角的模板下拉触发器：宽 240–340，右缘与表单字段右缘对齐；
        // 左侧为标题预留最多 620px，并保持 24px 间隔。
        let tpl_w = (inner_w - EDITOR_TITLE_MAX_W - space::S24).clamp(240.0, 340.0);
        let tpl_y_rel = hero_pad_top + mix_room(space::S8, space::S12);
        g.tpl_select = Rect::new(inner_x + inner_w - tpl_w, base + tpl_y_rel, tpl_w, INPUT_H);

        g.footer = Rect::new(card_x, base + footer_top_rel, app_w, footer_h);
        let content_top = base + footer_top_rel + 1.0 + footer_pad_y;
        let mut fy = content_top;
        g.error = if err_h > 0.0 {
            let r = Rect::new(inner_x, fy, feedback_w, err_h - 6.0);
            fy += err_h;
            Some(r)
        } else {
            None
        };
        g.note = Rect::new(inner_x, fy, feedback_w, note_h);
        let btn_y = content_top + (footer_content_h - control::BUTTON_PRIMARY) / 2.0;
        g.save_btn = Rect::new(inner_x + inner_w - save_w, btn_y, save_w, control::BUTTON_PRIMARY);
        g.cancel_btn = Rect::new(
            g.save_btn.x - space::S8 - cancel_w,
            btn_y + (control::BUTTON_PRIMARY - control::BUTTON) / 2.0,
            cancel_w,
            control::BUTTON,
        );
        (
            g,
            EditorLineLimits {
                title: title_lines_n,
                status: status_lines.max(1),
                caption: caption_lines,
                error: err_lines.max(1),
            },
        )
    }

    /// 命中测试：编辑页的自绘控件。
    pub fn hit(&self, x: f32, y: f32, vm: &EditorVm) -> Option<Hit> {
        let en = &vm.enabled;
        if let (Some(cat), Some(cvm)) = (self.catalog.as_ref(), vm.catalog.as_ref()) {
            if let Some(h) = cat.hit(x, y, cvm.enabled) { return Some(h); }
        }
        if let (Some(r), Some(cvm)) = (self.catalog_deselect_btn, vm.catalog.as_ref()) {
            if r.contains(x, y) && en.fetch && cvm.enabled && cvm.selected > 0 {
                return Some(Hit::CatalogDeselectAll);
            }
        }
        if let Some(r) = self.catalog_toggle_btn {
            if r.contains(x, y) && en.auth { return Some(Hit::CatalogToggleText); }
        }
        if self.auth.contains(x, y) && en.auth {
            return Some(Hit::AuthSelect);
        }
        if vm.editing && self.copy_btn.contains(x, y) && en.copy {
            return Some(Hit::CopyKey);
        }
        if self.fetch_btn.contains(x, y) && en.fetch {
            return Some(Hit::FetchModels);
        }
        if let Some(r) = self.suggested_btn {
            if r.contains(x, y) && en.fetch {
                return Some(Hit::UseSuggestedModels);
            }
        }
        if !vm.editing && vm.template_enabled && self.tpl_select.contains(x, y) {
            return Some(Hit::TemplateSelect);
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
            Focus::EditTemplate => self.tpl_select,
            Focus::EditAuth => self.auth,
            Focus::CopyKey => self.copy_btn,
            Focus::FetchModels => self.fetch_btn,
            Focus::CatalogSearch => self.catalog.as_ref()?.search,
            Focus::CatalogToggleText => self.catalog_toggle_btn?,
            Focus::CatalogDeselectAll => self.catalog_deselect_btn?,
            Focus::UseSuggestedModels => self.suggested_btn?,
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
/// 弹窗排版：标题从 20px 收到 18px，正文 13.5px，行距 22px。提示信息不再用大字号压屏，
/// 正文按完整内容测量高度且不设行数截断（见 view_overlay::paint_modal）。
pub use super::theme::{MODAL_BODY_LH, MODAL_TITLE_LH, MODAL_TITLE_PX};
pub const MODAL_BODY_PX: f32 = 13.5;

/// 弹窗正文的保守估行：中文字符与全角标点约 1em，ASCII 按较宽的 YaHei 字宽上限估算。
/// 只用于给面板预留足够高度；实际绘制时由 Canvas 用真实字宽自动折行，不再截断。
fn modal_message_lines(s: &str, max_w: f32) -> usize {
    let max_w = max_w.max(MODAL_BODY_PX * 2.0);
    let mut total = 0usize;
    for para in s.split('\n') {
        let mut lines = 1usize;
        let mut w = 0.0f32;
        for c in para.chars() {
            let em = match c {
                ' ' => 0.34,
                'i' | 'l' | 'I' | 'j' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' => 0.34,
                'm' | 'w' | 'M' | 'W' => 0.92,
                'A'..='Z' => 0.76,
                '0'..='9' => 0.64,
                c if is_wide(c) => 1.0,
                _ => 0.68,
            };
            let cw = em * MODAL_BODY_PX;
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
    let pad = 22.0f32;
    let icon_size = 40.0f32;
    let icon_gap = 12.0f32;
    let button_h = control::BUTTON;
    let section_gap = 18.0f32;
    let inner_w = w - pad * 2.0;
    let title_lines = est_lines(&vm.title, inner_w, MODAL_TITLE_PX) as f32;
    let msg_lines = modal_message_lines(&vm.message, inner_w) as f32;
    let icon_h = icon_size + icon_gap;
    let title_h = title_lines * MODAL_TITLE_LH + space::S6;
    let msg_h = msg_lines * MODAL_BODY_LH;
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
        bx -= space::S8;
    }
    btns.reverse();
    let h = pad + icon_h + title_h + msg_h + section_gap + button_h + section_gap;
    let x0 = ((width - w) / 2.0).round();
    let y0 = ((height - h) / 2.0).round().max(8.0);
    let button_top = y0 + pad + icon_h + title_h + msg_h + section_gap;
    ModalGeometry {
        panel: Rect::new(x0, y0, w, h),
        icon: Rect::new(x0 + pad, y0 + pad, icon_size, icon_size),
        title_y: y0 + pad + icon_h,
        message_y: y0 + pad + icon_h + title_h,
        button_rects: btns
            .into_iter()
            .map(|(x, bw)| Rect::new(x0 + pad + x, button_top, bw, button_h))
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
// 设置弹窗、连接测试弹窗、模型行右键菜单
// ---------------------------------------------------------------------------

/// Keyboard focus order inside Settings. Self-drawn controls and the four native proxy inputs
/// share one list so Tab / Shift+Tab walks the whole dialog in visual order.
pub const SETTINGS_FOCUS_LANGUAGE: usize = 0;
pub const SETTINGS_FOCUS_AUTOSTART: usize = 1;
/// Directly below autostart; skipped by Tab and inert while `autostart_on` is false.
pub const SETTINGS_FOCUS_TRAY: usize = 2;
pub const SETTINGS_FOCUS_MASK: usize = 3;
pub const SETTINGS_FOCUS_PROXY_ENABLE: usize = 4;
pub const SETTINGS_FOCUS_PROXY_SCHEME: usize = 5;
pub const SETTINGS_FOCUS_PROXY_HOST: usize = 6;
pub const SETTINGS_FOCUS_PROXY_PORT: usize = 7;
pub const SETTINGS_FOCUS_PROXY_USERNAME: usize = 8;
pub const SETTINGS_FOCUS_PROXY_PASSWORD: usize = 9;
pub const SETTINGS_FOCUS_PROXY_TEST: usize = 10;
pub const SETTINGS_FOCUS_UPDATE: usize = 11;
pub const SETTINGS_FOCUS_AUTO_UPDATE: usize = 12;
pub const SETTINGS_FOCUS_SKIP_UPDATE: usize = 13;
pub const SETTINGS_FOCUS_DONE: usize = 14;
pub const SETTINGS_FOCUS_COUNT: usize = 15;

#[derive(Clone, Debug, Default)]
pub struct SettingsVm {
    pub autostart_on: bool,
    /// Stored choice for starting hidden in the tray. Kept visible (greyed) when autostart is off.
    pub minimize_to_tray: bool,
    pub mask_keys: bool,
    pub proxy_enabled: bool,
    pub proxy_scheme: ProxyScheme,
    pub proxy_test_busy: bool,
    pub proxy_test_text: String,
    pub proxy_test_tone: Tone,
    pub update_busy: bool,
    pub update_text: String,
    pub update_tone: Tone,
    /// Label for the primary upgrade action: check, download & install, or a progress label.
    pub update_action_text: String,
    /// A newer release is ready for the second click (download, verify, install).
    pub update_available: bool,
    /// Persistent opt-out for the proactive check performed at every launch.
    pub auto_update_check: bool,
    /// The currently offered version is already in the user's skip list.
    pub update_skipped: bool,
    pub focus: Option<usize>,
    /// Focus-visible modality: false after pointer interaction on self-drawn controls, so only
    /// the actual 40×22 switch silhouette is shown; keyboard traversal and native text fields
    /// set it true to draw their focus rings.
    pub focus_visible: bool,
    pub hover: Option<Hit>,
    pub pressed: Option<Hit>,
    pub spin_angle: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SettingsGeometry {
    pub panel: Rect,
    pub icon: Rect,
    pub title_y: f32,
    pub close_btn: Rect,
    pub group: Rect,
    /// General preferences, top to bottom: language, autostart, tray-on-start, mask keys.
    pub rows: [Rect; 4],
    pub language_select: Rect,
    pub autostart_toggle: Rect,
    /// Subordinate to `autostart_toggle`: disabled and non-interactive while that switch is off.
    pub tray_toggle: Rect,
    pub mask_toggle: Rect,
    /// Whether the proxy detail controls below the switch are expanded. When collapsed,
    /// `proxy_card` is only header-high and every detail rect below is `Rect::default()`.
    pub proxy_expanded: bool,
    /// Proxy card below the general preferences group.
    pub proxy_card: Rect,
    pub proxy_toggle: Rect,
    pub proxy_socks5_btn: Rect,
    pub proxy_http_btn: Rect,
    pub proxy_host_label: Rect,
    pub proxy_port_label: Rect,
    pub proxy_host: Rect,
    pub proxy_port: Rect,
    pub proxy_username_label: Rect,
    pub proxy_password_label: Rect,
    pub proxy_username: Rect,
    pub proxy_password: Rect,
    pub proxy_test_btn: Rect,
    pub proxy_test_result: Rect,
    pub update_btn: Rect,
    pub update_result: Rect,
    /// Footer checkbox (box + label): disable/enable checks at launch without hiding manual check.
    pub auto_update_check: Rect,
    /// Footer link reserving room for the widest Skip/Offer again label; only interactive when offered.
    pub skip_update: Rect,
    pub version: Rect,
    pub done_btn: Rect,
}

pub const SETTINGS_W: f32 = 560.0;
/// General group rows: language, launch at sign-in, minimize to tray on start, mask keys.
pub const SETTINGS_ROW_COUNT: usize = 4;
pub const SETTINGS_ROW_H: f32 = 54.0;
/// 640px for the original three general rows and everything below, plus the subordinate
/// tray row directly under autostart. Still fits the 1000×720 minimum client area.
pub const SETTINGS_H: f32 = 694.0;
pub const SETTINGS_TOGGLE_W: f32 = 40.0;
pub const SETTINGS_TOGGLE_H: f32 = 22.0;
pub const SETTINGS_PROXY_CARD_H: f32 = 282.0;
/// Header + switch only. `13px` top/bottom balance around the 34px title/description block.
pub const SETTINGS_PROXY_CARD_COLLAPSED_H: f32 = 60.0;
pub const SETTINGS_PROXY_FIELD_H: f32 = 36.0;
/// The dialog keeps its top anchored so the switch stays under the pointer while the card,
/// update button and footer fold upward by the same height.
pub const SETTINGS_H_COLLAPSED: f32 =
    SETTINGS_H - (SETTINGS_PROXY_CARD_H - SETTINGS_PROXY_CARD_COLLAPSED_H);

/// Settings surface. With `proxy_enabled` the lower card holds the outbound proxy switch,
/// scheme segment, four fields and inline test result. When it is off, everything below the
/// header row is collapsed: the card shrinks to `SETTINGS_PROXY_CARD_COLLAPSED_H`, update and
/// footer controls move up, and the bottom of the dialog rises while the top stays put.
pub fn settings_layout(width: f32, height: f32, proxy_enabled: bool) -> SettingsGeometry {
    let w = SETTINGS_W.min((width - 32.0).max(280.0));
    let max_h = if proxy_enabled { SETTINGS_H } else { SETTINGS_H_COLLAPSED };
    let h = max_h.min((height - 24.0).max(200.0));
    let x = ((width - w) / 2.0).round();
    let y = ((height - SETTINGS_H) / 2.0).round().max(8.0);
    let pad = space::S24;
    let inner_x = x + pad;
    let inner_w = w - pad * 2.0;
    let close_btn = Rect::new(x + w - pad - 8.0 - 32.0, y + pad - 4.0, 32.0, 32.0);
    let title_y = y + pad + 1.0;
    let icon = Rect::new(inner_x, title_y, 22.0, 24.0);
    let group = Rect::new(inner_x, y + 68.0, inner_w, SETTINGS_ROW_H * SETTINGS_ROW_COUNT as f32);
    let mut rows = [Rect::default(); SETTINGS_ROW_COUNT];
    for (i, row) in rows.iter_mut().enumerate() {
        *row = Rect::new(group.x, group.y + i as f32 * SETTINGS_ROW_H, group.w, SETTINGS_ROW_H);
    }
    let lang_w = 188.0f32.min((inner_w * 0.42).max(140.0));
    let ctrl_x = group.right() - space::S12;
    let language_select = Rect::new(ctrl_x - lang_w, rows[0].cy() - control::BUTTON_COMPACT / 2.0, lang_w, control::BUTTON_COMPACT);
    let toggle_at = |right_top: Rect| Rect::new(right_top.x - SETTINGS_TOGGLE_W, right_top.y, SETTINGS_TOGGLE_W, SETTINGS_TOGGLE_H);
    let autostart_toggle = toggle_at(Rect::new(ctrl_x, rows[1].cy() - SETTINGS_TOGGLE_H / 2.0, 0.0, 0.0));
    let tray_toggle = toggle_at(Rect::new(ctrl_x, rows[2].cy() - SETTINGS_TOGGLE_H / 2.0, 0.0, 0.0));
    let mask_toggle = toggle_at(Rect::new(ctrl_x, rows[3].cy() - SETTINGS_TOGGLE_H / 2.0, 0.0, 0.0));

    // Proxy card geometry is shared by the painter, native EDIT placement and hit testing.
    let proxy_expanded = proxy_enabled;
    let proxy_card_h = if proxy_expanded { SETTINGS_PROXY_CARD_H } else { SETTINGS_PROXY_CARD_COLLAPSED_H };
    let proxy_card = Rect::new(inner_x, group.bottom() + 12.0, inner_w, proxy_card_h);
    let px = proxy_card.x + 16.0;
    let pw = proxy_card.w - 32.0;
    let proxy_toggle = Rect::new(proxy_card.right() - 12.0 - SETTINGS_TOGGLE_W, proxy_card.y + 15.0, SETTINGS_TOGGLE_W, SETTINGS_TOGGLE_H);
    let half = pw / 2.0;
    let proxy_socks5_btn = Rect::new(px, proxy_card.y + 62.0, half, 32.0);
    let proxy_http_btn = Rect::new(px + half, proxy_card.y + 62.0, half, 32.0);
    let label_h = 16.0;
    let port_w = 112.0;
    let field_gap = 10.0;
    let host_w = pw - port_w - field_gap;
    let row1_label_y = proxy_card.y + 102.0;
    let row1_y = proxy_card.y + 121.0;
    let proxy_host_label = Rect::new(px, row1_label_y, host_w, label_h);
    let proxy_port_label = Rect::new(px + host_w + field_gap, row1_label_y, port_w, label_h);
    let proxy_host = Rect::new(px, row1_y, host_w, SETTINGS_PROXY_FIELD_H);
    let proxy_port = Rect::new(px + host_w + field_gap, row1_y, port_w, SETTINGS_PROXY_FIELD_H);
    let cred_w = (pw - field_gap) / 2.0;
    let row2_label_y = proxy_card.y + 168.0;
    let row2_y = proxy_card.y + 187.0;
    let proxy_username_label = Rect::new(px, row2_label_y, cred_w, label_h);
    let proxy_password_label = Rect::new(px + cred_w + field_gap, row2_label_y, cred_w, label_h);
    let proxy_username = Rect::new(px, row2_y, cred_w, SETTINGS_PROXY_FIELD_H);
    let proxy_password = Rect::new(px + cred_w + field_gap, row2_y, cred_w, SETTINGS_PROXY_FIELD_H);
    let test_idle = t("settings.proxy.test");
    let test_busy = t("settings.proxy.testing");
    let test_w = btn_width(test_idle, None, 16.0, 13.0, 8.0)
        .max(btn_width(test_busy, None, 16.0, 13.0, 8.0))
        .max(104.0);
    let test_h = 34.0;
    let test_y = proxy_card.y + 235.0;
    let proxy_test_btn = Rect::new(px, test_y, test_w, test_h);
    let proxy_test_result = Rect::new(proxy_test_btn.right() + 10.0, test_y - 2.0, (px + pw - proxy_test_btn.right() - 10.0).max(40.0), test_h + 4.0);

    // Reserve room for the WIDEST label, not whichever string is lexicographically larger:
    // "Check for updates" is wider than "Checking…" even though ' ' sorts before 'i'.
    // Icon/gap/padding here must match the paint call (Refresh 18, gap 8, Medium 14, pad 16).
    let upd_idle = t("settings.check_updates");
    let upd_busy = t("settings.checking_updates");
    let upd_install = t("settings.update.install");
    let upd_progress = t("settings.update.downloading").replace("{percent}", "100");
    let upd_w = btn_width(upd_idle, Some(18.0), 16.0, 14.0, 8.0)
        .max(btn_width(upd_busy, Some(18.0), 16.0, 14.0, 8.0))
        .max(btn_width(upd_install, Some(18.0), 16.0, 14.0, 8.0))
        .max(btn_width(&upd_progress, Some(18.0), 16.0, 14.0, 8.0))
        .max(148.0);
    let update_btn = Rect::new(inner_x, proxy_card.bottom() + 14.0, upd_w, control::BUTTON);
    let update_result = Rect::new(update_btn.right() + 12.0, update_btn.y - 3.0, (inner_x + inner_w - update_btn.right() - 12.0).max(40.0), update_btn.h + 6.0);
    let footer_y = y + h - 16.0 - control::BUTTON_PRIMARY;
    let version = Rect::new(inner_x, footer_y, 104.0, control::BUTTON_PRIMARY);
    let done_w = btn_width(t("settings.done"), None, 16.0, 14.0, 8.0).max(76.0);
    let done_btn = Rect::new(inner_x + inner_w - done_w, footer_y, done_w, control::BUTTON_PRIMARY);
    // Upgrade opt-out controls share the footer with the version label and Done button. At
    // the supported ≥1000px logical width they fit with room to spare; on unusually narrow
    // forced layouts the checkbox/link are omitted rather than overlapping Done.
    let footer_control_y = footer_y + (control::BUTTON_PRIMARY - 24.0) / 2.0;
    let upgrade_extras_fit = inner_w >= 430.0;
    let auto_update_check = if upgrade_extras_fit {
        Rect::new(inner_x + 110.0, footer_control_y, 150.0, 24.0)
    } else { Rect::default() };
    let skip_update = if upgrade_extras_fit {
        Rect::new(done_btn.x - 10.0 - 124.0, footer_control_y, 124.0, 24.0)
    } else { Rect::default() };
    let mut g = SettingsGeometry {
        panel: Rect::new(x, y, w, h), icon, title_y, close_btn, group, rows, language_select, autostart_toggle, tray_toggle, mask_toggle,
        proxy_expanded, proxy_card, proxy_toggle, proxy_socks5_btn, proxy_http_btn, proxy_host_label, proxy_port_label, proxy_host, proxy_port,
        proxy_username_label, proxy_password_label, proxy_username, proxy_password, proxy_test_btn, proxy_test_result,
        update_btn, update_result, auto_update_check, skip_update, version, done_btn,
    };
    if !proxy_expanded {
        for r in [
            &mut g.proxy_socks5_btn, &mut g.proxy_http_btn,
            &mut g.proxy_host_label, &mut g.proxy_port_label, &mut g.proxy_host, &mut g.proxy_port,
            &mut g.proxy_username_label, &mut g.proxy_password_label, &mut g.proxy_username, &mut g.proxy_password,
            &mut g.proxy_test_btn, &mut g.proxy_test_result,
        ] {
            *r = Rect::default();
        }
    }
    g
}

impl SettingsGeometry {
    /// Legacy hit test: proxy controls are enabled and the proxy test button is idle.
    pub fn hit(&self, x: f32, y: f32, update_busy: bool) -> Option<Hit> {
        self.hit_with_proxy(x, y, update_busy, true, false)
    }

    pub fn hit_with_proxy(&self, x: f32, y: f32, update_busy: bool, proxy_enabled: bool, proxy_busy: bool) -> Option<Hit> {
        self.hit_with_state(x, y, update_busy, proxy_enabled, proxy_busy, true)
    }

    /// Complete hit test. `tray_enabled` mirrors the autostart switch: when false the
    /// subordinate tray row is greyed out and consumes no pointer input at all.
    pub fn hit_with_state(&self, x: f32, y: f32, update_busy: bool, proxy_enabled: bool, proxy_busy: bool, tray_enabled: bool) -> Option<Hit> {
        self.hit_with_upgrade_state(x, y, update_busy, proxy_enabled, proxy_busy, tray_enabled, false)
    }

    /// Live Settings hit test. `skip_visible` is true only while a newer installable release
    /// is offered; the launch-check preference remains adjustable even during a manual check.
    #[allow(clippy::too_many_arguments)]
    pub fn hit_with_upgrade_state(&self, x: f32, y: f32, update_busy: bool, proxy_enabled: bool, proxy_busy: bool, tray_enabled: bool, skip_visible: bool) -> Option<Hit> {
        if !self.panel.contains(x, y) { return None; }
        if self.close_btn.contains(x, y) { return Some(Hit::SettingsClose); }
        if self.language_select.contains(x, y) { return Some(Hit::SettingsLanguage); }
        if self.autostart_toggle.inset(-6.0, -8.0).contains(x, y) { return Some(Hit::SettingsAutostart); }
        if self.tray_toggle.inset(-6.0, -8.0).contains(x, y) {
            return tray_enabled.then_some(Hit::SettingsTray);
        }
        if self.mask_toggle.inset(-6.0, -8.0).contains(x, y) { return Some(Hit::SettingsMask); }
        if self.proxy_toggle.inset(-6.0, -8.0).contains(x, y) { return Some(Hit::SettingsProxyToggle); }
        if proxy_enabled && self.proxy_expanded {
            if self.proxy_socks5_btn.contains(x, y) { return Some(Hit::SettingsProxySocks5); }
            if self.proxy_http_btn.contains(x, y) { return Some(Hit::SettingsProxyHttp); }
            if self.proxy_test_btn.contains(x, y) && !proxy_busy { return Some(Hit::SettingsProxyTest); }
        }
        if self.auto_update_check.w > 0.0 && self.auto_update_check.contains(x, y) { return Some(Hit::SettingsAutoUpdate); }
        if skip_visible && self.skip_update.w > 0.0 && self.skip_update.contains(x, y) { return Some(Hit::SettingsSkip); }
        if self.update_btn.contains(x, y) && !update_busy { return Some(Hit::SettingsUpdate); }
        if self.done_btn.contains(x, y) { return Some(Hit::SettingsDone); }
        None
    }

    pub fn focus_rect(&self, focus: Option<usize>) -> Option<Rect> {
        self.focus_rect_with_tray(focus, true)
    }

    /// Focus bounds for the live dialog. The tray row has no keyboard stop or focus ring
    /// while autostart is off, matching its greyed-out, non-interactive state.
    pub fn focus_rect_with_tray(&self, focus: Option<usize>, tray_enabled: bool) -> Option<Rect> {
        match focus? {
            SETTINGS_FOCUS_LANGUAGE => Some(self.language_select),
            SETTINGS_FOCUS_AUTOSTART => Some(self.autostart_toggle.inset(-4.0, -4.0)),
            SETTINGS_FOCUS_TRAY if !tray_enabled => None,
            SETTINGS_FOCUS_TRAY => Some(self.tray_toggle.inset(-4.0, -4.0)),
            SETTINGS_FOCUS_MASK => Some(self.mask_toggle.inset(-4.0, -4.0)),
            SETTINGS_FOCUS_PROXY_ENABLE => Some(self.proxy_toggle.inset(-4.0, -4.0)),
            // Collapsed proxy details have no focus ring or keyboard stop.
            SETTINGS_FOCUS_PROXY_SCHEME | SETTINGS_FOCUS_PROXY_HOST | SETTINGS_FOCUS_PROXY_PORT
            | SETTINGS_FOCUS_PROXY_USERNAME | SETTINGS_FOCUS_PROXY_PASSWORD | SETTINGS_FOCUS_PROXY_TEST
                if !self.proxy_expanded => None,
            // The ring is drawn on whichever segment is selected, so the focus bounds cover
            // the whole segmented track.
            SETTINGS_FOCUS_PROXY_SCHEME => {
                let a = self.proxy_socks5_btn;
                let b = self.proxy_http_btn;
                let x = a.x.min(b.x);
                let y = a.y.min(b.y);
                Some(Rect::new(x, y, a.right().max(b.right()) - x, a.bottom().max(b.bottom()) - y))
            }
            SETTINGS_FOCUS_PROXY_HOST => Some(self.proxy_host),
            SETTINGS_FOCUS_PROXY_PORT => Some(self.proxy_port),
            SETTINGS_FOCUS_PROXY_USERNAME => Some(self.proxy_username),
            SETTINGS_FOCUS_PROXY_PASSWORD => Some(self.proxy_password),
            SETTINGS_FOCUS_PROXY_TEST => Some(self.proxy_test_btn),
            SETTINGS_FOCUS_UPDATE => Some(self.update_btn),
            SETTINGS_FOCUS_AUTO_UPDATE if self.auto_update_check.w > 0.0 => Some(self.auto_update_check),
            SETTINGS_FOCUS_SKIP_UPDATE if self.skip_update.w > 0.0 => Some(self.skip_update),
            SETTINGS_FOCUS_DONE => Some(self.done_btn),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Tools panel: Claude Code install / local status / latest-channel update hint
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub enum ToolsUpdateVm {
    #[default]
    Checking,
    UpToDate { latest: String },
    Available { latest: String },
    /// Localized explanation of why no trustworthy answer was obtained.
    Unknown { detail: String },
}

#[derive(Clone, Debug, Default)]
pub struct ToolsInstalledVm {
    pub version: String,
    pub binary_path: String,
    /// Localized source label, e.g. "npm installation".
    pub source_label: String,
    pub update: ToolsUpdateVm,
    /// Optional success/path/multiple-install note and its semantic tone.
    pub note: Option<(String, Tone)>,
    pub just_installed: bool,
    /// Official native install exists and runs, but its bin directory is missing from user PATH.
    pub path_repair: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ToolsFailureVm {
    /// Localized, already-classified message; never raw installer output.
    pub message: String,
    pub binary_path: Option<String>,
    pub retryable: bool,
}

#[derive(Clone, Debug, Default)]
pub enum ToolsPhase {
    #[default]
    Scanning,
    Unsupported,
    NotInstalled,
    Installing,
    Installed(ToolsInstalledVm),
    /// A new installation attempt failed before a runnable binary was verified.
    InstallFailed(ToolsFailureVm),
    /// An existing installation was found but is not usable. Never overwritten.
    Broken(ToolsFailureVm),
}

impl ToolsPhase {
    pub fn busy(&self) -> bool {
        matches!(self, Self::Scanning | Self::Installing)
    }
}

/// One card in the Tools rail. Registering another tool appends one entry here and one
/// matching detail branch; order is the top-to-bottom display order.
#[derive(Clone, Debug, Default)]
pub struct ToolCatalogItemVm {
    pub name: String,
    pub tagline: String,
    /// Short one-line status for the rail card, e.g. "Installed · 2.1.353".
    pub summary: String,
    pub tone: Tone,
}

#[derive(Clone, Debug)]
pub struct InjectorRowVm {
    pub field: claude_switch::inject::InjectorField,
    pub title: String,
    /// Exact JSON location, e.g. `env.CLAUDE_CODE_DISABLE_ARTIFACT` or `permissions.defaultMode`.
    pub raw_path: String,
    pub observed: claude_switch::inject::InjectorValue,
    pub owned: Option<claude_switch::inject::InjectorOwnership>,
    /// Staged selection: `None` means do not inject / restore the captured original.
    pub staged: Option<String>,
    pub status: String,
    pub tone: Tone,
}

#[derive(Clone, Debug, Default)]
pub struct InjectorVm {
    pub rows: Vec<InjectorRowVm>,
    pub open_row: Option<usize>,
    pub summary: String,
    pub summary_tone: Tone,
    pub dirty: bool,
    pub can_apply: bool,
    pub has_owned: bool,
    pub can_restore_all: bool,
    /// Contextual scope hint, warning, error or success notice under the rows.
    pub message: String,
    pub message_tone: Tone,
}

#[derive(Clone, Debug)]
pub struct InjectorRowGeometry {
    pub row: Rect,
    pub title: Rect,
    pub raw_path: Rect,
    pub select: Rect,
    pub status: Rect,
}

#[derive(Clone, Debug, Default)]
pub struct InjectorGeometry {
    pub rows: Vec<InjectorRowGeometry>,
    pub options_panel: Option<Rect>,
    pub options: Vec<Rect>,
    /// Option indices shown in `options` (parallel); used for labels and focus.
    pub option_indices: Vec<usize>,
    pub hint: Option<Rect>,
    pub hint_lines: usize,
    pub viewer_btn: Option<Rect>,
    pub restore_btn: Option<Rect>,
    pub apply_btn: Option<Rect>,
}

/// Direction of the third tool's single form. Export is the default; Import reuses the same
/// header, fields, result lane and bottom action with import wording and colors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransferMode {
    #[default]
    Export,
    Import,
}

/// Desktop model-config transfer workspace (export or import). The path and password
/// themselves live in the controller and its native EDIT children; the view model only carries
/// what painting and layout need, so no secret is copied into a repaint snapshot.
#[derive(Clone, Debug, Default)]
pub struct ExportVm {
    pub mode: TransferMode,
    pub provider_count: usize,
    /// A non-empty password is present; its value is deliberately not part of this VM.
    pub password_set: bool,
    pub busy: bool,
    pub overwrite_armed: bool,
    /// True when at least one provider exists and no export is already running.
    pub can_export: bool,
    pub summary: String,
    pub summary_tone: Tone,
    pub message: String,
    pub message_tone: Tone,
}

#[derive(Clone, Debug, Default)]
pub struct ExportGeometry {
    /// Two equal segments right-aligned in the header, centred on the icon tile. The outcome
    /// pill is not part of this header cluster; it sits on the action bar (`ToolsGeometry::status_pill`).
    pub mode_track: Rect,
    pub mode_export_btn: Rect,
    pub mode_import_btn: Rect,
    pub path_label: Rect,
    /// Full painted input chassis; the native path EDIT sits inset inside it.
    pub path_input: Rect,
    /// Native Save-dialog trigger, aligned with the path input on its right.
    pub browse_btn: Option<Rect>,
    pub password_label: Rect,
    pub password_hint: Rect,
    /// Full painted input chassis; the native masked password EDIT sits inset inside it.
    pub password_input: Rect,
    /// Status/security message lane under the fields (icon in the leading 23 px).
    pub message: Rect,
    pub message_lines: usize,
    pub action_sep: Option<Rect>,
    pub submit_btn: Option<Rect>,
}

/// Raw settings reader. `text` is an Arc so repainting does not duplicate a possibly large
/// sensitive file; the controller drops it as soon as the window closes.
#[derive(Clone, Debug, Default)]
pub struct SettingsReaderVm {
    pub path: String,
    pub text: std::sync::Arc<String>,
    pub load_error: Option<String>,
    /// Copy feedback failure for this open reader only; never contains file contents.
    pub copy_error: Option<String>,
    /// Native read-only multiline EDIT is showing this text in the running GUI. The Canvas
    /// then leaves the text body blank and skips wrapping/line layout entirely; the native
    /// control owns selection, Ctrl+C, the caret and scrolling. False in pure view tests and
    /// as a fallback when no child window can be created.
    pub native_text: bool,
    /// Raw line count cached when opened, so repainting copy feedback never rescans a large file.
    pub line_count: usize,
    pub scroll: f32,
    pub copied: bool,
    pub hover: Option<Hit>,
    pub pressed: Option<Hit>,
}

#[derive(Clone, Debug, Default)]
pub struct SettingsReaderGeometry {
    pub panel: Rect,
    pub tile: Rect,
    pub title_y: f32,
    pub path_y: f32,
    pub warning_box: Rect,
    pub warning_y: f32,
    pub view: Rect,
    pub line_h: f32,
    pub content_h: f32,
    pub max_scroll: f32,
    pub scroll: f32,
    pub copy_btn: Rect,
    pub copy_enabled: bool,
    pub close_btn: Rect,
    pub meta_y: f32,
}

#[derive(Clone, Debug, Default)]
pub struct ToolsVm {
    /// Registered tools. A single entry hides the rail and lets the detail use the whole surface.
    pub catalog: Vec<ToolCatalogItemVm>,
    /// Selected catalog index, clamped when a partially built VM carries a stale index.
    pub selected: usize,
    /// Detail state of the Claude Code installer.
    pub phase: ToolsPhase,
    /// Present in the production VM as the second registered tool. Old synthetic fixtures
    /// that only exercise the installer leave this `None` and keep the full-width surface.
    pub injector: Option<InjectorVm>,
    /// Present in the production VM as the third registered tool (model-config import/export).
    pub export: Option<ExportVm>,
    /// Topmost read-only raw settings window, if open.
    pub reader: Option<SettingsReaderVm>,
    pub hover: Option<Hit>,
    pub pressed: Option<Hit>,
    /// Index into `ToolsGeometry::focus_targets`.
    pub focus: Option<usize>,
    pub spin_angle: f32,
    pub copied: bool,
}

impl ToolsVm {
    pub fn active_index(&self) -> usize {
        if self.catalog.is_empty() { 0 } else { self.selected.min(self.catalog.len() - 1) }
    }

    pub fn active_tool(&self) -> Option<&ToolCatalogItemVm> {
        self.catalog.get(self.active_index())
    }
}

pub fn tools_status_label(phase: &ToolsPhase) -> &'static str {
    match phase {
        ToolsPhase::Scanning => t("tools.status.scanning"),
        ToolsPhase::Unsupported => t("tools.status.unsupported"),
        ToolsPhase::NotInstalled => t("tools.status.not_installed"),
        ToolsPhase::Installing => t("tools.status.installing"),
        ToolsPhase::Installed(v) if v.just_installed => t("tools.status.just_installed"),
        ToolsPhase::Installed(_) => t("tools.status.installed"),
        ToolsPhase::InstallFailed(_) => t("tools.status.failed"),
        ToolsPhase::Broken(_) => t("tools.status.broken"),
    }
}

/// Semantic tone shared by the header pill and the rail card's status dot.
pub fn tools_phase_tone(phase: &ToolsPhase) -> Tone {
    match phase {
        ToolsPhase::Scanning | ToolsPhase::Installing => Tone::Info,
        ToolsPhase::Installed(_) => Tone::Success,
        ToolsPhase::InstallFailed(_) | ToolsPhase::Broken(_) => Tone::Warning,
        ToolsPhase::NotInstalled | ToolsPhase::Unsupported => Tone::Neutral,
    }
}

/// Rail summary: healthy installations add the detected version; every other state uses
/// the same short label as the header pill.
pub fn tools_summary_label(phase: &ToolsPhase) -> String {
    if let ToolsPhase::Installed(inst) = phase {
        let version = inst.version.trim();
        if !version.is_empty() {
            return tf("tools.item.installed", &[("version", version)]);
        }
    }
    tools_status_label(phase).to_string()
}

fn tools_path_char_width(ch: char) -> f32 {
    if ch == '\t' { 4.0 * 7.3 } else if (ch as u32) >= 0x2E80 { 12.2 } else if ch.is_control() { 0.0 } else { 7.3 }
}

/// Wrap a filesystem path for the mono 12 px path box. Separators stay attached to the
/// segment before them, so a wrap lands after `\` or `/` instead of splitting a folder or
/// package name (`claude-code`) mid-word. Segments longer than a whole line still hard-wrap
/// by character. Pure and shared by layout and painting so the measured line count is exact.
pub fn tools_path_wrap(path: &str, width: f32) -> Vec<String> {
    let width = width.max(48.0);
    let mut lines: Vec<String> = Vec::new();
    for paragraph in path.split('\n') {
        if paragraph.is_empty() {
            lines.push(String::new());
            continue;
        }
        // Break opportunities follow a path separator (or whitespace); each token carries
        // its own conservative width.
        let mut tokens: Vec<(String, f32)> = Vec::new();
        let mut token = String::new();
        let mut token_w = 0.0f32;
        for ch in paragraph.chars() {
            token.push(ch);
            token_w += tools_path_char_width(ch);
            if matches!(ch, '\\' | '/' | ' ') {
                tokens.push((std::mem::take(&mut token), token_w));
                token_w = 0.0;
            }
        }
        if !token.is_empty() {
            tokens.push((token, token_w));
        }
        let mut line = String::new();
        let mut line_w = 0.0f32;
        for (token, token_w) in tokens {
            if line_w + token_w <= width {
                line.push_str(&token);
                line_w += token_w;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                line_w = 0.0;
            }
            if token_w <= width {
                line = token;
                line_w = token_w;
                continue;
            }
            // A single folder/package segment wider than the text column: fall back to
            // character wrapping for that segment only.
            for ch in token.chars() {
                let cw = tools_path_char_width(ch);
                if line_w + cw > width && !line.is_empty() {
                    lines.push(std::mem::take(&mut line));
                    line_w = 0.0;
                }
                line.push(ch);
                line_w += cw;
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }
    if lines.is_empty() { lines.push(String::new()); }
    lines
}

/// Conservative wrapped-line count for a filesystem path drawn with the mono font at 12 px.
pub fn tools_path_lines(path: &str, width: f32) -> usize {
    tools_path_wrap(path, width).len()
}

/// Single-tool surface: wide enough to give the workspace room while leaving clear margins
/// at the smallest supported window. The catalog rail only appears from the second tool on.
pub const TOOLS_W: f32 = 800.0;
pub const TOOLS_CATALOG_W: f32 = 968.0;
/// Stable outer height; content settles inside the fixed workspace instead of resizing the
/// dialog when the installer moves between scanning, installing and installed.
pub const TOOLS_H: f32 = 680.0;
/// Wide enough for the full English "Claude Code Installer" name at rail weight/size.
pub const TOOLS_RAIL_W: f32 = 240.0;
pub const TOOLS_RAIL_GAP: f32 = 20.0;
pub const TOOLS_RAIL_ITEM_H: f32 = 68.0;
pub const TOOLS_RAIL_ITEM_GAP: f32 = 8.0;
pub const TOOLS_PATH_MAX_LINES: usize = 3;

#[derive(Clone, Debug, Default)]
pub struct ToolsGeometry {
    pub panel: Rect,
    pub icon: Rect,
    pub title_y: f32,
    pub close_btn: Rect,
    pub close_enabled: bool,
    /// Left-hand tool cards, present only when at least two tools are registered.
    pub rail_title: Option<Rect>,
    pub rail_items: Vec<Rect>,
    /// Right-hand workspace (or the full surface while only one tool exists).
    pub card: Rect,
    pub tile: Rect,
    pub name_y: f32,
    pub tagline_y: f32,
    pub status_pill: Rect,
    pub divider_y: f32,

    pub body: Option<Rect>,
    pub detail: Option<Rect>,
    pub info_box: Option<Rect>,
    pub info_line1: Option<Rect>,
    pub info_line2: Option<Rect>,

    /// Installed metadata shares one baseline row: label, version value, right-aligned source.
    pub version_label: Option<Rect>,
    pub version_value: Option<Rect>,
    pub source_label: Option<Rect>,
    pub path_label: Option<Rect>,
    pub path_box: Option<Rect>,
    pub path_text: Option<Rect>,
    pub copy_btn: Option<Rect>,
    pub note: Option<Rect>,
    pub note_lines: usize,

    pub update_sep: Option<Rect>,
    pub update_row: Option<Rect>,
    pub update_detail: Option<Rect>,
    pub update_detail_lines: usize,
    pub refresh_btn: Option<Rect>,
    /// Whether the refresh button can be clicked (false while a check is in flight).
    pub refresh_enabled: bool,

    pub primary_btn: Option<Rect>,
    pub secondary_btn: Option<Rect>,
    pub done_btn: Option<Rect>,
    /// Present when the second tool (settings injector) is the active workspace.
    pub injector: Option<InjectorGeometry>,
    /// Present when the third tool (model-config import/export) is the active workspace.
    pub export: Option<ExportGeometry>,
}

/// Closed, localized label for one preset value. The raw JSON string is always shown next
/// to the friendly name so the user can verify exactly what will be written.
pub fn injector_value_label(field: claude_switch::inject::InjectorField, value: &str) -> String {
    use claude_switch::inject::InjectorField as F;
    let key = match (field, value) {
        (F::AutoCompactWindow, "200000") => "inject.value.200000",
        (F::AutoCompactWindow, "400000") => "inject.value.400000",
        (F::AutoCompactWindow, "600000") => "inject.value.600000",
        (F::AutoCompactWindow, "800000") => "inject.value.800000",
        (F::AutoCompactWindow, "1000000") => "inject.value.1000000",
        (F::DisableArtifact, "1") => "inject.value.artifact1",
        (F::DisableNonessentialTraffic, "1") => "inject.value.traffic1",
        (F::DefaultMode, "default") => "inject.value.default",
        (F::DefaultMode, "acceptEdits") => "inject.value.acceptedits",
        (F::DefaultMode, "plan") => "inject.value.plan",
        (F::DefaultMode, "auto") => "inject.value.auto",
        (F::DefaultMode, "dontAsk") => "inject.value.dontask",
        (F::DefaultMode, "bypassPermissions") => "inject.value.bypasspermissions",
        _ => return value.to_string(),
    };
    t(key).to_string()
}

/// Label for the staged/current choice. Option 0 is always None: for an unowned field it
/// means leave the file untouched; for an owned field it stages restoration of the saved
/// original (which may itself be absence).
pub fn injector_option_label(field: claude_switch::inject::InjectorField, option: Option<&str>, owned: bool) -> String {
    match option {
        Some(value) => injector_value_label(field, value),
        None if owned => t("inject.option.restore").to_string(),
        None if field == claude_switch::inject::InjectorField::DefaultMode => t("inject.option.none_mode").to_string(),
        None => t("inject.option.none").to_string(),
    }
}

fn tools_button_width(label: &str, icon: Option<f32>, pad: f32, font: f32, gap: f32, min: f32) -> f32 {
    btn_width(label, icon, pad, font, gap).max(min)
}

impl ToolsGeometry {
    /// Enabled controls in keyboard focus order. Disabled/hidden controls never appear.
    pub fn focus_targets(&self, vm: &ToolsVm) -> Vec<(Hit, Rect)> {
        let mut out = Vec::new();
        // Rail cards lead the focus order so keyboard users can switch tools before acting.
        if let Some(inj) = &self.injector {
            // An open selector traps keyboard focus inside its option list.
            if let (Some(row), Some(_panel)) = (vm.injector.as_ref().and_then(|i| i.open_row), inj.options_panel) {
                if row < inj.rows.len() && !vm.reader.is_some() {
                    for (k, option_index) in inj.option_indices.iter().enumerate() {
                        if let Some(r) = inj.options.get(k) {
                            out.push((Hit::ToolsInjectOption(row, *option_index), *r));
                        }
                    }
                    return out;
                }
            }
        }
        // An in-flight transfer (export or import) locks the dialog — no tool or mode switching,
        // typing or closing — so no inert control stays in the keyboard focus order while it runs.
        let export_locked = self.export.is_some() && vm.export.as_ref().is_some_and(|v| v.busy);
        if !export_locked {
            for (i, r) in self.rail_items.iter().enumerate() {
                out.push((Hit::ToolsItem(i), *r));
            }
        }
        if let Some(inj) = &self.injector {
            if vm.reader.is_none() {
                for (i, r) in inj.rows.iter().enumerate() {
                    out.push((Hit::ToolsInjectOpen(i), r.select));
                }
                if let Some(r) = inj.apply_btn {
                    if vm.injector.as_ref().is_some_and(|v| v.can_apply) {
                        out.push((Hit::ToolsInjectApply, r));
                    }
                }
                if let Some(r) = inj.restore_btn {
                    if vm.injector.as_ref().is_some_and(|v| v.can_restore_all) {
                        out.push((Hit::ToolsInjectRestoreAll, r));
                    }
                }
                if let Some(r) = inj.viewer_btn {
                    out.push((Hit::ToolsInjectViewer, r));
                }
            }
            return out;
        }
        if let Some(eg) = &self.export {
            if vm.reader.is_none() {
                // While a transfer is in flight the native fields, mode segments and primary
                // action all leave the focus order (the controller also refuses to switch).
                if !vm.export.as_ref().is_some_and(|v| v.busy) {
                    out.push((Hit::ToolsExportModeExport, eg.mode_export_btn));
                    out.push((Hit::ToolsExportModeImport, eg.mode_import_btn));
                    out.push((Hit::ToolsExportPath, eg.path_input));
                    if let Some(r) = eg.browse_btn {
                        out.push((Hit::ToolsExportBrowse, r));
                    }
                    out.push((Hit::ToolsExportPassword, eg.password_input));
                }
                if let Some(r) = eg.submit_btn {
                    if vm.export.as_ref().is_some_and(|v| v.can_export) {
                        out.push((Hit::ToolsExportSubmit, r));
                    }
                }
            }
            return out;
        }
        if matches!(vm.phase, ToolsPhase::Installed(_)) {
            if let Some(r) = self.copy_btn { out.push((Hit::ToolsCopyPath, r)); }
            if self.refresh_enabled {
                if let Some(r) = self.refresh_btn { out.push((Hit::ToolsRefresh, r)); }
            }
        }
        if let Some(r) = self.primary_btn { out.push((Hit::ToolsPrimary, r)); }
        if let Some(r) = self.secondary_btn { out.push((Hit::ToolsDone, r)); }
        if let Some(r) = self.done_btn { out.push((Hit::ToolsDone, r)); }
        out
    }

    pub fn focused_hit(&self, vm: &ToolsVm) -> Option<Hit> {
        let targets = self.focus_targets(vm);
        let i = vm.focus?.min(targets.len().saturating_sub(1));
        targets.get(i).map(|(h, _)| *h)
    }

    pub fn hit(&self, x: f32, y: f32, vm: &ToolsVm) -> Option<Hit> {
        if let Some(inj) = &self.injector {
            if vm.reader.is_some() {
                return None;
            }
            if vm.injector.as_ref().and_then(|i| i.open_row).is_some() {
                if let Some((hit, _)) = self.focus_targets(vm).into_iter().find(|(_, r)| r.contains(x, y)) {
                    return Some(hit);
                }
                return self.panel.contains(x, y).then_some(Hit::ToolsInjectDismiss);
            }
            if let Some((hit, _)) = self.focus_targets(vm).into_iter().find(|(_, r)| r.contains(x, y)) {
                return Some(hit);
            }
            // The full status explanation is available on hover; it is not an action or a
            // keyboard focus stop. Only the visible rows of this active injector qualify.
            if self.panel.contains(x, y) {
                if let Some(i) = inj.rows.iter().position(|r| r.status.contains(x, y)) {
                    if i < vm.injector.as_ref().map_or(0, |v| v.rows.len()) {
                        return Some(Hit::ToolsInjectInfo(i));
                    }
                }
            }
            // Disabled Apply/Restore still belong to the dialog visually but are inert.
            if inj.apply_btn.is_some_and(|r| r.contains(x, y))
                || inj.restore_btn.is_some_and(|r| r.contains(x, y))
            {
                return None;
            }
            if !self.panel.contains(x, y) {
                return None;
            }
            if self.close_enabled && self.close_btn.contains(x, y) {
                return Some(Hit::ToolsClose);
            }
            return None;
        }
        if self.export.is_some() {
            if vm.reader.is_some() {
                return None;
            }
            if let Some((hit, _)) = self.focus_targets(vm).into_iter().find(|(_, r)| r.contains(x, y)) {
                return Some(hit);
            }
            if !self.panel.contains(x, y) {
                return None;
            }
            if self.close_enabled && self.close_btn.contains(x, y) {
                return Some(Hit::ToolsClose);
            }
            // A disabled Export button still belongs to the dialog visually but is inert.
            return None;
        }
        if !self.panel.contains(x, y) {
            return None;
        }
        if self.close_enabled && self.close_btn.contains(x, y) {
            return Some(Hit::ToolsClose);
        }
        self.focus_targets(vm)
            .into_iter()
            .find_map(|(hit, r)| r.contains(x, y).then_some(hit))
    }
}

fn tools_update_detail(update: &ToolsUpdateVm, installed: &str) -> String {
    match update {
        ToolsUpdateVm::Checking => t("tools.update.detail.checking").to_string(),
        ToolsUpdateVm::UpToDate { .. } => tf("tools.update.detail.up_to_date", &[("version", installed)]),
        ToolsUpdateVm::Available { .. } => tf("tools.update.detail.available", &[("version", installed)]),
        ToolsUpdateVm::Unknown { detail } => detail.clone(),
    }
}

/// Centred tool workspace. One registered tool hides the navigation rail and uses the whole
/// width; from the second tool on, compact cards stack down a left rail beside the selected
/// tool's detail. The outer height is constant for a given window so state changes never make
/// the dialog jump. All coordinates are logical pixels shared by painting and hit testing.
pub fn tools_layout(width: f32, height: f32, vm: &ToolsVm) -> ToolsGeometry {
    let show_rail = vm.catalog.len() > 1;
    let preferred_w = if show_rail { TOOLS_CATALOG_W } else { TOOLS_W };
    let w = preferred_w.min((width - 32.0).max(300.0));
    let h = TOOLS_H.min((height - 24.0).max(280.0));
    let x = ((width - w) / 2.0).round();
    let y = ((height - h) / 2.0).round().max(8.0);
    let pad = space::S24;
    let inner_x = x + pad;
    let inner_w = w - pad * 2.0;

    let mut g = ToolsGeometry::default();
    g.panel = Rect::new(x, y, w, h);
    let title_y = y + pad + 1.0;
    g.icon = Rect::new(inner_x, title_y, 22.0, 24.0);
    g.title_y = title_y;
    g.close_btn = Rect::new(x + w - pad - 8.0 - 32.0, y + pad - 4.0, 32.0, 32.0);
    g.close_enabled = !matches!(vm.phase, ToolsPhase::Scanning | ToolsPhase::Installing);

    let footer_h = control::BUTTON_PRIMARY;
    let footer_y = y + h - 16.0 - footer_h;
    let card_y = y + 68.0;
    let card_bottom = footer_y - 16.0;
    let card_x = inner_x + if show_rail { TOOLS_RAIL_W + TOOLS_RAIL_GAP } else { 0.0 };
    let card_w = inner_x + inner_w - card_x;
    g.card = Rect::new(card_x, card_y, card_w, (card_bottom - card_y).max(120.0));

    if show_rail {
        g.rail_title = Some(Rect::new(inner_x + 4.0, card_y + 2.0, TOOLS_RAIL_W - 8.0, 18.0));
        let mut top = card_y + 30.0;
        for _ in &vm.catalog {
            let r = Rect::new(inner_x, top, TOOLS_RAIL_W, TOOLS_RAIL_ITEM_H);
            if r.bottom() > card_bottom + 0.01 {
                break;
            }
            g.rail_items.push(r);
            top += TOOLS_RAIL_ITEM_H + TOOLS_RAIL_ITEM_GAP;
        }
    }

    let cx = card_x + 24.0;
    let cw = card_w - 48.0;
    if let Some(inj) = vm.injector.as_ref().filter(|_| vm.injector.is_some() && vm.selected == 1) {
        g.close_enabled = true;
        g.tile = Rect::new(cx, card_y + 24.0, 48.0, 48.0);
        g.name_y = card_y + 22.0;
        g.tagline_y = card_y + 48.0;
        let pill_label = &inj.summary;
        let pill_w = tools_button_width(pill_label, None, 12.0, 12.5, 0.0, 66.0);
        // Measure with the actual translator width estimate (Chinese summary is wider).
        let pill_w = pill_w.max(est_width(pill_label, 12.5).ceil() + 26.0);
        g.status_pill = Rect::new(card_x + card_w - 24.0 - pill_w, g.tile.cy() - 12.0, pill_w, 24.0);
        g.divider_y = card_y + 96.0;
        // The injector owns the whole workspace card, including its actions. Its card runs to
        // the bottom of the dialog; no installer-style global footer is rendered for it.
        g.card.h = (y + h - 20.0 - g.card.y).max(120.0);

        let mut ig = InjectorGeometry::default();
        let row_h = 72.0f32;
        let gap = 6.0f32;
        // Wide enough for the longest closed label in English and Chinese (including the raw
        // bypassPermissions mapping and its high-risk wording).
        let control_w = 300.0f32;
        let mut top = g.divider_y + 14.0;
        for (i, row) in inj.rows.iter().enumerate() {
            let r = Rect::new(cx, top, cw, row_h);
            let select = Rect::new(r.right() - 10.0 - control_w, r.y + 6.0, control_w, 32.0);
            let left_x = r.x + 12.0;
            let left_w = (select.x - 10.0 - left_x).max(80.0);
            ig.rows.push(InjectorRowGeometry {
                row: r,
                title: Rect::new(left_x, r.y + 5.0, left_w, 21.0),
                raw_path: Rect::new(left_x, r.y + 31.0, left_w, 17.0),
                select,
                // The ownership / conflict line has its own full-width lane beneath both
                // columns, so even verbose translations are rarely shortened.
                status: Rect::new(r.x + 12.0, r.y + 50.0, cw - 24.0, 18.0),
            });
            // The open selector belongs to one row only.
            if inj.open_row == Some(i) {
                let count = 1 + row.field.allowed().len();
                // Compact 25 px rows keep even the seven-value permission menu inside the
                // workspace card below its control, clear of both header and footer actions.
                let option_h = 25.0;
                let list_pad = 3.0;
                let list_h = count as f32 * option_h + list_pad * 2.0;
                // Prefer opening below, but never sprawl across the action footer: flip above the
                // control when the list would leave the workspace card. The popup is free to
                // overlay neighbouring rows (standard dropdown behaviour), not chrome actions.
                let below = select.bottom() + 4.0;
                let oy = if below + list_h <= g.card.bottom() - 8.0 {
                    below
                } else {
                    (select.y - 4.0 - list_h).max(g.card.y + 8.0)
                };
                let panel = Rect::new(select.x, oy, select.w, list_h);
                ig.options_panel = Some(panel);
                for k in 0..count {
                    ig.option_indices.push(k);
                    ig.options.push(Rect::new(panel.x + 4.0, panel.y + list_pad + k as f32 * option_h, panel.w - 8.0, option_h));
                }
            }
            top += row_h + gap;
        }
        let rows_bottom = ig.rows.last().map(|r| r.row.bottom()).unwrap_or(g.divider_y + 14.0);
        let hint_top = rows_bottom + 12.0;
        let hint_w = cw - 4.0;
        let hint_lines = est_lines(&inj.message, hint_w, 12.0).clamp(1, 3);
        let hint_h = hint_lines as f32 * 18.0;
        let available = (g.card.bottom() - 8.0 - hint_top).max(hint_h);
        ig.hint = Some(Rect::new(cx + 2.0, hint_top, hint_w, hint_h.min(available)));
        ig.hint_lines = hint_lines;

        // Actions sit inside the injector workspace on their own bottom-aligned bar: the
        // read-only viewer stays left, while restore/apply refer only to injector records.
        // The installer branch below keeps its own separate footer.
        let action_y = g.card.bottom() - 16.0 - footer_h;
        let mut right = g.card.right() - 24.0;
        let apply_w = tools_button_width(t("inject.action.apply"), None, 18.0, 14.0, 8.0, 118.0);
        ig.apply_btn = Some(Rect::new(right - apply_w, action_y, apply_w, footer_h));
        right -= apply_w + 8.0;
        if inj.has_owned {
            let restore_w = tools_button_width(t("inject.action.restore"), None, 16.0, 14.0, 8.0, 104.0);
            ig.restore_btn = Some(Rect::new(right - restore_w, action_y, restore_w, footer_h));
        }
        // The viewer label carries a 16 px lock at a 7 px gap, exactly as drawn below. Account
        // for both in the hit rectangle/width: the Chinese label plus icon is wider than the
        // English estimate would suggest at 125% DPI.
        let viewer_w = tools_button_width(t("inject.action.viewer"), Some(16.0), 14.0, 13.5, 7.0, 132.0);
        ig.viewer_btn = Some(Rect::new(cx, action_y, viewer_w, footer_h));
        g.injector = Some(ig);
        return g;
    }

    if let Some(exp) = vm.export.as_ref().filter(|_| vm.selected == 2) {
        // The export workspace keeps the shared dialog size and owns the full-height card, with
        // its primary action pinned to the same bottom bar position as the injector.
        g.close_enabled = !exp.busy;
        g.tile = Rect::new(cx, card_y + 24.0, 48.0, 48.0);
        g.name_y = card_y + 22.0;
        g.tagline_y = card_y + 48.0;
        // The recessed two-segment mode switch is the header's only right-hand control. With
        // no pill stacked beneath it any more it centres on the icon tile, and its left edge
        // alone bounds the title/tagline lane (still over 400px at the smallest window).
        let seg_text = est_width(t("export.mode.export"), 13.0).max(est_width(t("export.mode.import"), 13.0)).ceil();
        let seg_w = (seg_text + 32.0).max(62.0);
        let track_w = seg_w * 2.0;
        let mode_track = Rect::new(card_x + card_w - 24.0 - track_w, g.tile.cy() - 15.0, track_w, 30.0);
        g.divider_y = card_y + 96.0;
        g.card.h = (y + h - 20.0 - g.card.y).max(120.0);

        let mut eg = ExportGeometry::default();
        eg.mode_track = mode_track;
        eg.mode_export_btn = Rect::new(mode_track.x, mode_track.y, seg_w, mode_track.h);
        eg.mode_import_btn = Rect::new(mode_track.x + seg_w, mode_track.y, seg_w, mode_track.h);
        let label_h = 20.0f32;
        let input_h = control::INPUT;
        // Compact vertical rhythm: the result lane below the password field is the only
        // elastic area, and it must hold a complete result even for a 255-unit file name.
        let top = g.divider_y + 16.0;
        eg.path_label = Rect::new(cx, top, cw, label_h);
        let browse_w = tools_button_width(t("export.action.browse"), None, 14.0, 13.0, 8.0, 96.0);
        eg.browse_btn = Some(Rect::new(cx + cw - browse_w, top + 28.0, browse_w, input_h));
        eg.path_input = Rect::new(cx, top + 28.0, (cw - browse_w - 10.0).max(80.0), input_h);

        let password_top = eg.path_input.bottom() + 18.0;
        let pw_label = t("export.field.password");
        let pw_label_w = (est_width(pw_label, 13.0).ceil() + 10.0).min(cw * 0.6).max(48.0);
        eg.password_label = Rect::new(cx, password_top, pw_label_w, label_h);
        eg.password_hint = Rect::new(cx + pw_label_w, password_top, (cw - pw_label_w).max(40.0), label_h);
        eg.password_input = Rect::new(cx, password_top + 28.0, cw, input_h);

        let action_y = g.card.bottom() - 16.0 - footer_h;
        let sep_y = action_y - 14.0;
        let message_top = eg.password_input.bottom() + 14.0;
        // The result lane is elastic: hand the paragraph every line that still clears the
        // bottom action bar. Width estimates underestimate real GDI advances for mixed
        // CJK/Latin (and word wrapping leaves ragged tails), so sizing this rect from an
        // estimate silently ellipsized results. An empty box paints nothing, and a long
        // result now wraps in full — up to a 255-unit file name in either script.
        let line_h = 19.0f32;
        let max_lines = (((sep_y - 8.0 - message_top) / line_h).floor() as usize).max(1);
        eg.message = Rect::new(cx, message_top, cw, max_lines as f32 * line_h);
        eg.message_lines = max_lines;

        eg.action_sep = Some(Rect::new(cx, sep_y, cw, 1.0));
        let widest = ["export.action.export", "export.action.overwrite", "export.action.exporting", "import.action.import", "import.action.importing"]
            .into_iter()
            .map(|key| tools_button_width(t(key), None, 18.0, 14.0, 8.0, 112.0))
            .fold(0.0f32, f32::max);
        let submit = Rect::new(card_x + card_w - 24.0 - widest, action_y, widest, footer_h);
        eg.submit_btn = Some(submit);
        // The outcome pill lives on the bottom action bar, tucked just left of the primary
        // button and vertically centred on it. It keeps its measured width (padding included);
        // only a copy longer than the whole free lane would be capped and ellipsized.
        let pill_label = &exp.summary;
        let pill_w = tools_button_width(pill_label, None, 12.0, 12.5, 0.0, 66.0)
            .max(est_width(pill_label, 12.5).ceil() + 26.0);
        let pill_right = submit.x - space::S12;
        let pill_w = pill_w.min((pill_right - cx).max(40.0));
        g.status_pill = Rect::new(pill_right - pill_w, action_y + (footer_h - 24.0) / 2.0, pill_w, 24.0);
        g.export = Some(eg);
        return g;
    }

    g.tile = Rect::new(cx, card_y + 24.0, 48.0, 48.0);
    g.name_y = card_y + 22.0;
    g.tagline_y = card_y + 48.0;
    let pill_label = tools_status_label(&vm.phase);
    let pill_w = tools_button_width(pill_label, None, 12.0, 12.5, 0.0, 66.0);
    g.status_pill = Rect::new(card_x + card_w - 24.0 - pill_w, g.tile.cy() - 12.0, pill_w, 24.0);
    g.divider_y = card_y + 96.0;
    let content_top = g.divider_y + 24.0;

    let mut footer: Vec<(&'static str, bool)> = Vec::new(); // (label, is_primary_action)
    // Short non-installed states centre their block in the space under the divider; `Some`
    // carries the natural bottom edge before centring.
    let mut centered_last: Option<f32> = None;

    match &vm.phase {
        ToolsPhase::Scanning => {
            let text = t("tools.scanning.body");
            let lines = est_lines(text, cw, 13.5).clamp(1, 4);
            let r = Rect::new(cx, content_top, cw, lines as f32 * 21.0);
            g.body = Some(r);
            centered_last = Some(r.bottom());
        }
        ToolsPhase::Unsupported => {
            let text = t("tools.unsupported.body");
            let lines = est_lines(text, cw, 13.5).clamp(1, 4);
            let r = Rect::new(cx, content_top, cw, lines as f32 * 21.0);
            g.body = Some(r);
            centered_last = Some(r.bottom());
            footer.push((t("tools.done"), false));
        }
        ToolsPhase::NotInstalled => {
            let text = t("tools.not_installed.body");
            let lines = est_lines(text, cw, 13.5).clamp(1, 4);
            let body = Rect::new(cx, content_top, cw, lines as f32 * 21.0);
            g.body = Some(body);
            let info_top = body.bottom() + 18.0;
            let info_w = cw - 32.0;
            let line1 = t("tools.not_installed.info_source");
            let line2 = t("tools.not_installed.info_location");
            let n1 = est_lines(line1, info_w, 12.5).clamp(1, 2);
            let n2 = est_lines(line2, info_w, 12.5).clamp(1, 3);
            let info_h = 16.0 + n1 as f32 * 18.0 + 6.0 + n2 as f32 * 18.0 + 16.0;
            let ib = Rect::new(cx, info_top, cw, info_h);
            g.info_box = Some(ib);
            g.info_line1 = Some(Rect::new(ib.x + 16.0, ib.y + 16.0, info_w, n1 as f32 * 18.0));
            g.info_line2 = Some(Rect::new(ib.x + 16.0, ib.y + 16.0 + n1 as f32 * 18.0 + 6.0, info_w, n2 as f32 * 18.0));
            centered_last = Some(ib.bottom());
            footer.push((t("tools.close"), false));
            footer.push((t("tools.install.button"), true));
        }
        ToolsPhase::Installing => {
            let title = t("tools.installing.title");
            let tlines = est_lines(title, cw, 14.0).clamp(1, 2);
            let body = Rect::new(cx, content_top, cw, tlines as f32 * 22.0);
            g.body = Some(body);
            let detail = format!("{}\n{}", t("tools.installing.body"), t("tools.installing.no_cancel"));
            let dlines = est_lines(&detail, cw, 12.5).clamp(2, 5);
            let detail = Rect::new(cx, body.bottom() + 9.0, cw, dlines as f32 * 19.0);
            g.detail = Some(detail);
            centered_last = Some(detail.bottom());
        }
        ToolsPhase::InstallFailed(f) | ToolsPhase::Broken(f) => {
            let lines = est_lines(&f.message, cw, 13.5).clamp(1, 4);
            let body = Rect::new(cx, content_top, cw, lines as f32 * 21.0);
            g.body = Some(body);
            let mut last = body.bottom();
            if let Some(path) = f.binary_path.as_deref() {
                let top = last + 14.0;
                // Broken existing installs show the actual binary path in a quiet mono box.
                let lines = tools_path_lines(path, cw - 32.0).clamp(1, TOOLS_PATH_MAX_LINES);
                let ib = Rect::new(cx, top, cw, lines as f32 * 18.0 + 28.0);
                g.info_box = Some(ib);
                g.info_line1 = Some(Rect::new(ib.x + 16.0, ib.y + 14.0, cw - 32.0, lines as f32 * 18.0));
                last = ib.bottom();
            }
            centered_last = Some(last);
            if f.retryable {
                footer.push((t("tools.close"), false));
                footer.push((t("tools.retry.button"), true));
            } else {
                footer.push((t("tools.done"), false));
            }
        }
        ToolsPhase::Installed(inst) => {
            // One metadata row: label, strong mono version, provenance aligned to the right.
            let row_y = g.divider_y + 22.0;
            let row_h = 30.0;
            let label = t("tools.version.label");
            let label_w = est_width(label, 12.0).ceil() + 2.0;
            g.version_label = Some(Rect::new(cx, row_y, label_w, row_h));
            let source = tf("tools.source_label", &[("source", &inst.source_label)]);
            let source_w = (est_width(&source, 12.0).ceil() + 8.0).max(64.0).min(cw);
            let source_x = (cx + cw - source_w).max(cx);
            g.source_label = Some(Rect::new(source_x, row_y, source_w, row_h));
            let value_x = cx + label_w + 12.0;
            let value_w = (source_x - 16.0 - value_x).max(48.0);
            g.version_value = Some(Rect::new(value_x, row_y, value_w, row_h));

            g.path_label = Some(Rect::new(cx, row_y + row_h + 18.0, cw, 18.0));
            let copy_label = if vm.copied { t("tools.path.copied") } else { t("tools.path.copy") };
            let copy_label_alt = if vm.copied { t("tools.path.copy") } else { t("tools.path.copied") };
            // Width is independent of the transient copied label, so the path never reflows on click.
            let copy_w = tools_button_width(copy_label, Some(16.0), 12.0, 13.0, 6.0, 82.0)
                .max(tools_button_width(copy_label_alt, Some(16.0), 12.0, 13.0, 6.0, 82.0));
            let path_text_w = (cw - 38.0 - copy_w).max(80.0);
            let plines = tools_path_lines(&inst.binary_path, path_text_w).clamp(1, TOOLS_PATH_MAX_LINES);
            let box_top = g.path_label.unwrap().bottom() + 8.0;
            let box_h = (plines as f32 * 18.0 + 24.0).max(48.0);
            let pb = Rect::new(cx, box_top, cw, box_h);
            g.path_box = Some(pb);
            g.copy_btn = Some(Rect::new(pb.right() - 12.0 - copy_w, pb.y + (pb.h - control::BUTTON_COMPACT) / 2.0, copy_w, control::BUTTON_COMPACT));
            let text_h = plines as f32 * 18.0;
            g.path_text = Some(Rect::new(pb.x + 16.0, pb.y + (pb.h - text_h) / 2.0, path_text_w, text_h));
            let mut cursor = pb.bottom();
            if let Some((note, _)) = &inst.note {
                let nlines = est_lines(note, cw - 24.0, 12.0).clamp(1, 3);
                let nr = Rect::new(cx, cursor + 10.0, cw, nlines as f32 * 18.0);
                g.note = Some(nr);
                g.note_lines = nlines;
                cursor = nr.bottom();
            }

            // The update check is the workspace's lower status band. It stays at a stable
            // distance from the card bottom; wrapped notes may push it down, never outside.
            let refresh_label = t("tools.update.recheck");
            let refresh_w = tools_button_width(refresh_label, Some(15.0), 12.0, 13.0, 6.0, 88.0);
            let detail = tools_update_detail(&inst.update, &inst.version);
            let detail_w = (cw - 27.0).max(80.0);
            let dlines = est_lines(&detail, detail_w, 12.5).clamp(1, 3);
            let update_block_h = 16.0 + 27.0 + dlines as f32 * 19.0;
            let sep_y = (cursor + 16.0).max(g.card.bottom() - 22.0 - update_block_h);
            g.update_sep = Some(Rect::new(cx, sep_y, cw, 1.0));
            let row_top = sep_y + 16.0;
            let rb = Rect::new(cx + cw - refresh_w, row_top - 4.0, refresh_w, control::BUTTON_COMPACT);
            g.refresh_btn = Some(rb);
            g.refresh_enabled = !matches!(inst.update, ToolsUpdateVm::Checking);
            g.update_row = Some(Rect::new(cx + 27.0, row_top, (cw - 27.0 - refresh_w - 10.0).max(80.0), 24.0));
            g.update_detail = Some(Rect::new(cx + 27.0, row_top + 27.0, detail_w, dlines as f32 * 19.0));
            g.update_detail_lines = dlines;
            if inst.path_repair {
                footer.push((t("tools.close"), false));
                footer.push((t("tools.path.add"), true));
            } else {
                footer.push((t("tools.done"), false));
            }
        }
    }

    if let Some(last) = centered_last {
        let area_top = g.divider_y + 1.0;
        let area_bottom = g.card.bottom();
        let block_h = (last - content_top).max(0.0);
        let dy = ((area_bottom - area_top - block_h) / 2.0).max(0.0) - (content_top - area_top);
        if dy > 0.0 {
            for r in [&mut g.body, &mut g.detail, &mut g.info_box, &mut g.info_line1, &mut g.info_line2] {
                if let Some(rect) = r.as_mut() { rect.y += dy; }
            }
        }
    }

    // Footer: Done is the primary action when no install/retry is offered; otherwise the
    // primary install/retry sits at the far right with a quiet Close to its left.
    let has_primary_action = footer.iter().any(|(_, p)| *p);
    let mut right = inner_x + inner_w;
    if has_primary_action {
        // footer is [secondary, primary]; the primary action is placed first (rightmost).
        let primary_label = footer.last().map(|x| x.0).unwrap_or("");
        let pw = tools_button_width(primary_label, None, 20.0, 14.0, 8.0, 132.0);
        let pr = Rect::new(right - pw, footer_y, pw, footer_h);
        g.primary_btn = Some(pr);
        right = pr.x - space::S8;
        let sec_label = footer.first().map(|x| x.0).unwrap_or("");
        let sw = tools_button_width(sec_label, None, 16.0, 14.0, 8.0, 76.0);
        g.secondary_btn = Some(Rect::new(right - sw, footer_y, sw, footer_h));
    } else if let Some((label, _)) = footer.first() {
        let dw = tools_button_width(label, None, 16.0, 14.0, 8.0, 86.0);
        g.done_btn = Some(Rect::new(right - dw, footer_y, dw, footer_h));
    }
    g
}

pub const READER_W: f32 = 840.0;
pub const READER_H: f32 = 640.0;
pub const READER_LINE_H: f32 = 20.0;

/// Dedicated read-only raw settings window geometry. Copy all and X are the only painted
/// buttons. In the running GUI the text viewport hosts a native read-only EDIT (selection,
/// Ctrl+C and scrolling are its built-ins); the Canvas fallback and pure geometry tests use
/// the scroll fields below.
pub fn settings_reader_layout(width: f32, height: f32, vm: &SettingsReaderVm) -> SettingsReaderGeometry {
    let w = READER_W.min((width - 48.0).max(320.0));
    let h = READER_H.min((height - 40.0).max(280.0));
    let x = ((width - w) / 2.0).round();
    let y = ((height - h) / 2.0).round().max(8.0);
    let pad = space::S24;
    let inner_x = x + pad;
    let inner_w = w - pad * 2.0;
    let tile = Rect::new(inner_x, y + 24.0, 44.0, 44.0);
    let title_y = y + 20.0;
    let path_y = y + 48.0;
    let warning_box = Rect::new(inner_x, y + 78.0, inner_w, 32.0);
    let footer_y = y + h - 16.0 - control::BUTTON_PRIMARY;
    let view = Rect::new(inner_x, warning_box.bottom() + 14.0, inner_w, (footer_y - 14.0 - (warning_box.bottom() + 14.0)).max(48.0));
    let content_h = if vm.native_text {
        // Native EDIT owns the visible line layout and scrollbar. Never wrap or measure the
        // raw body on the UI thread for layout once it is displayed by that control.
        0.0
    } else if vm.load_error.is_some() {
        0.0
    } else if vm.text.is_empty() {
        READER_LINE_H + 24.0
    } else {
        raw_visual_lines(&vm.text, (view.w - 32.0).max(40.0)) as f32 * READER_LINE_H + 24.0
    };
    let max_scroll = (content_h - view.h).max(0.0);
    let copy_label = if vm.copied { t("reader.copied") } else { t("reader.copy") };
    let copy_w = tools_button_width(copy_label, Some(16.0), 16.0, 14.0, 7.0, 112.0)
        .max(tools_button_width(t("reader.copy"), Some(16.0), 16.0, 14.0, 7.0, 112.0));
    let copy_btn = Rect::new(inner_x + inner_w - copy_w, footer_y, copy_w, control::BUTTON_PRIMARY);
    let close_btn = Rect::new(x + w - pad - 10.0 - 32.0, y + 20.0, 32.0, 32.0);
    SettingsReaderGeometry {
        panel: Rect::new(x, y, w, h),
        tile,
        title_y,
        path_y,
        warning_box,
        warning_y: warning_box.cy() - 9.0,
        view,
        line_h: READER_LINE_H,
        content_h,
        max_scroll,
        scroll: vm.scroll.clamp(0.0, max_scroll),
        copy_btn,
        copy_enabled: vm.load_error.is_none() && !vm.text.is_empty(),
        close_btn,
        meta_y: footer_y + control::BUTTON_PRIMARY / 2.0 - 9.0,
    }
}

impl SettingsReaderGeometry {
    pub fn hit(&self, x: f32, y: f32, _vm: &SettingsReaderVm) -> Option<Hit> {
        if !self.panel.contains(x, y) {
            return None;
        }
        if self.close_btn.contains(x, y) {
            return Some(Hit::ReaderClose);
        }
        if self.copy_enabled && self.copy_btn.contains(x, y) {
            return Some(Hit::ReaderCopyAll);
        }
        None
    }

    pub fn focused_hit(&self, vm: &SettingsReaderVm, focus: usize) -> Hit {
        let targets = self.focus_targets(vm);
        targets.get(focus % targets.len().max(1)).copied().unwrap_or(Hit::ReaderClose)
    }

    pub fn focus_targets(&self, _vm: &SettingsReaderVm) -> Vec<Hit> {
        let mut out = Vec::new();
        if self.copy_enabled {
            out.push(Hit::ReaderCopyAll);
        }
        out.push(Hit::ReaderClose);
        out
    }
}

#[derive(Clone, Debug, Default)]
pub struct TestResultVm {
    pub provider: String,
    pub model: String,
    pub running: bool,
    pub cancelling: bool,
    pub tone: Tone,
    /// Raw protocol status (HTTP code + elapsed) or the waiting message while in flight.
    pub status_line: String,
    /// Existing classification text; secondary to the unmodified upstream body.
    pub diagnostic: String,
    /// Upstream response body exactly as received (lossy UTF-8 only for invalid bytes), if any.
    pub raw: Option<String>,
    pub raw_truncated: bool,
    pub hover: Option<Hit>,
    pub pressed: Option<Hit>,
    pub spin_angle: f32,
}

#[derive(Clone, Debug, Default)]
pub struct TestResultGeometry {
    pub panel: Rect,
    pub icon: Rect,
    pub title_y: f32,
    pub subtitle_y: f32,
    pub status_bar: Rect,
    pub raw_label_y: f32,
    pub raw_view: Rect,
    pub raw_line_h: f32,
    pub raw_content_h: f32,
    pub raw_max_scroll: f32,
    pub scroll: f32,
    pub trunc_note_y: f32,
    pub button: Rect,
}

pub const TEST_RESULT_W: f32 = 720.0;
pub const TEST_RAW_LINE_H: f32 = 19.0;

/// Conservative visual-line count for raw monospace text; only used to clamp scrolling.
pub fn raw_visual_lines(text: &str, width: f32) -> usize {
    let w = width.max(40.0);
    let mut total = 0usize;
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let mut used = 0.0f32;
        let mut rows = 1usize;
        for ch in line.chars() {
            let cw = if ch == '\t' { 4.0 * 7.4 } else if (ch as u32) >= 0x2E80 { 12.2 } else if ch.is_control() { 0.0 } else { 7.4 };
            if used + cw > w && used > 0.0 { rows += 1; used = 0.0; }
            used += cw;
        }
        total += rows;
    }
    total.max(1)
}

pub fn test_result_layout(width: f32, height: f32, vm: &TestResultVm, requested_scroll: f32) -> TestResultGeometry {
    let w = TEST_RESULT_W.min((width - 32.0).max(300.0));
    let h = 520.0f32.min((height - 40.0).max(250.0));
    let x = ((width - w) / 2.0).round();
    let y = ((height - h) / 2.0).round().max(8.0);
    let pad = space::S24;
    let inner_x = x + pad;
    let inner_w = w - pad * 2.0;
    let icon = Rect::new(inner_x, y + pad, 40.0, 40.0);
    let title_y = y + pad + 1.0;
    let subtitle_y = title_y + 22.0;
    let status_bar = Rect::new(inner_x, y + pad + 52.0, inner_w, 38.0);
    let raw_label_y = status_bar.bottom() + 16.0;
    let btn_label = if vm.running { t("btn.cancel_check") } else { t("btn.close") };
    let btn_w = btn_width(btn_label, None, 16.0, 14.0, 8.0).max(86.0);
    let footer_y = y + h - 16.0 - control::BUTTON_PRIMARY;
    let raw_top = raw_label_y + 23.0;
    let note_h = if vm.raw_truncated { 17.0 } else { 0.0 };
    let raw_h = (footer_y - 14.0 - raw_top - note_h).max(40.0);
    let raw_view = Rect::new(inner_x, raw_top, inner_w, raw_h);
    let some_raw = vm.raw.as_deref();
    let raw_content_h = some_raw.map_or(0.0, |s| raw_visual_lines(s, inner_w - 28.0) as f32 * TEST_RAW_LINE_H + 24.0);
    let raw_max_scroll = (raw_content_h - raw_view.h).max(0.0);
    let scroll = requested_scroll.clamp(0.0, raw_max_scroll);
    TestResultGeometry {
        panel: Rect::new(x, y, w, h), icon, title_y, subtitle_y, status_bar, raw_label_y, raw_view,
        raw_line_h: TEST_RAW_LINE_H, raw_content_h, raw_max_scroll, scroll,
        trunc_note_y: raw_view.bottom() + 2.0,
        button: Rect::new(inner_x + inner_w - btn_w, footer_y, btn_w, control::BUTTON_PRIMARY),
    }
}

#[derive(Clone, Debug, Default)]
pub struct ContextMenuGeometry {
    pub panel: Rect,
    pub item: Rect,
}

/// One-action context menu anchored at the pointer, clamped to the live client rectangle.
pub fn context_menu_layout(anchor_x: f32, anchor_y: f32, width: f32, height: f32, label: &str) -> ContextMenuGeometry {
    let text_w = est_width(label, 13.0);
    let w = (18.0 + 8.0 + text_w + 28.0).max(196.0);
    let h = 42.0;
    let x = anchor_x.min(width - w - 8.0).max(8.0);
    let raw_y = if anchor_y + h + 8.0 <= height { anchor_y } else { anchor_y - h };
    let y = raw_y.clamp(8.0, (height - h - 8.0).max(8.0));
    let panel = Rect::new(x.round(), y.round(), w, h);
    ContextMenuGeometry { panel, item: panel.inset(3.0, 3.0) }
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
                    current: false,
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
                can_copy_base: true,
                can_copy_key: true,
                copied: None,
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
        // The in-client toolbar is retired: the legacy topbar is empty and content starts at PAGE_TOP.
        assert_eq!(g.topbar.h, 0.0);
        assert!((g.hero.y - PAGE_TOP).abs() < 0.01);
        // 更宽的窗口内容等比例变宽（无 1180 上限）
        let g2 = MainGeometry::new(1920.0, 1040.0, &vm, 0.0);
        assert!((g2.app_w - (1920.0 - 32.0)).abs() < 0.01);
        assert!(g2.app_w > g.app_w);
        // 供应商列在 1400 宽已达 300px 封顶；更宽时模型列继续按 26% 增长，详情列吃掉其余增量。
        assert!((g.providers_col.w - 300.0).abs() < 0.01);
        assert!(g2.models_col.w > g.models_col.w);
        assert!(g2.details_col.w > g.details_col.w);
        assert!(g2.models_col.h > g.models_col.h);
        let g3 = MainGeometry::new(1000.0, 700.0, &vm, 0.0);
        assert!((g3.app_w - 968.0).abs() < 0.01);
        assert!((g3.app_x - 16.0).abs() < 0.01);
        // 刷新按钮已从标题条搬到 Hero eyebrow 行：紧跟「当前 Claude 配置 · 只读」胶囊，
        // 与这一行同一垂直中心，且完全位于 Hero 内部；标题条只剩窗口控制，不再有状态徽标。
        assert!(g3.refresh_btn.y >= g3.hero.y && g3.refresh_btn.bottom() <= g3.hero.bottom());
        assert!(g3.refresh_btn.y >= PAGE_TOP);
        assert!(g3.refresh_btn.right() < g3.hero.right());
        assert!((g3.refresh_btn.cy() - (g3.hero_eyebrow_y + HERO_EYEBROW_H / 2.0)).abs() < 0.01);
        let (label_x, label_w, pill_w) = hero_eyebrow_metrics(g3.hero.x + HERO_PAD_X);
        let pill_right = label_x + label_w + 10.0 + pill_w;
        assert!(g3.refresh_btn.x >= pill_right + 12.0 - 0.51);
        assert!(g3.refresh_btn.x <= pill_right + 13.0);
        assert!(g3.refresh_btn.h <= 28.0 && g3.refresh_btn.w <= caption_refresh_width() + 0.01);
    }

    #[test]
    fn workbench_columns_sum_to_container_and_fill_height() {
        let vm = sample_main_vm();
        let g = MainGeometry::new(1280.0, 900.0, &vm, 0.0);
        assert!((g.providers_col.w - 0.22 * 1246.0).abs() < 0.01);
        assert!((g.models_col.w - 0.26 * 1246.0).abs() < 0.01);
        assert!((g.hero.h - 127.0).abs() < 0.05, "单槽位也按紧凑 Hero 排布: {}", g.hero.h);
        assert!((g.add_btn.h - control::BUTTON).abs() < 0.01);
        assert!((g.undo_btn.h - control::BUTTON).abs() < 0.01 && (g.apply_btn.h - control::BUTTON_PRIMARY).abs() < 0.01);
        assert!((g.deck.h - 72.0).abs() < 0.01 && (g.wb_head.h - 44.0).abs() < 0.01);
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
                current: false,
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
                current: false,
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
        let requested = g0.max_scroll.min(200.0);
        assert!(requested > 0.0);
        let g1 = MainGeometry::new(1100.0, 500.0, &vm, requested);
        assert!((g0.add_btn.y - g1.add_btn.y - requested).abs() < 0.01);
        assert!((g1.scroll - requested).abs() < 0.01);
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
        // 更窄的槽位间距允许每行放更多格；7 个槽位仍必须换行，且最后一行完全落在 Hero 内。
        assert!(g.hero_slot_rects.last().unwrap().y > g.hero_slot_rects[0].y);
        assert!(g.hero_slots.unwrap().bottom() <= g.hero.bottom());
        assert!(g.hero_slot_rects.iter().all(|r| r.x >= g.hero.x && r.right() <= g.hero.right() + 0.01));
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
            // 空闲页没有状态块；只有 running/结果才填充。
            fetch_status: String::new(),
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
        // Wider windows grow inputs and the full-width catalog; Fetch lives below, not beside it.
        let g2 = EditorGeometry::new(1920.0, 1040.0, &vm, 0.0);
        assert!(g2.models.w > g.models.w);
        assert!(g2.key.w > g.key.w);
        assert!((g2.fetch_aside.w - g2.models.w).abs() < 0.01);
        assert!((g2.fetch_aside.x - g2.models.x).abs() < 0.01);
        assert!(g2.fetch_aside.y >= g2.models.bottom());
        // Small windows keep minimum field widths without overlap.
        let g3 = EditorGeometry::new(1060.0, 640.0, &vm, 0.0);
        assert!((g3.fetch_aside.w - g3.models.w).abs() < 0.01);
        assert!(g3.name.right() <= g3.url.x);
        assert!(g3.fetch_aside.y >= g3.models.bottom() - 0.01);
        assert!(g3.auth.right() <= g3.key_label_row.x + 0.01);
        assert!(g3.sec1.bottom() <= g3.sec2.y + 0.01);
        assert!(g3.sec2.bottom() <= g3.sec3.y + 0.01);
        assert!(g3.sec3.bottom() <= g3.footer.y + 0.01);
        // The toolbar is gone: the editor card also starts directly at PAGE_TOP.
        assert!((g.card.y - PAGE_TOP).abs() < 0.01);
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
        assert!((g.models.right() - g.fetch_aside.right()).abs() < 0.01);
        assert!(g.models.bottom() <= g.fetch_aside.y + 0.01);
        assert!(g.fetch_btn.bottom() <= g.fetch_aside.bottom());
        assert!(g.aside_caption.bottom() <= g.fetch_aside.bottom() + 0.01);
        assert!(g.copy_btn.right() <= g.key_label_row.right() + 0.01);
        assert!(g.copy_btn.x >= g.key_label.right() - 0.01);
        assert!(g.cancel_btn.right() <= g.save_btn.x);
        assert!(g.save_btn.right() <= g.footer.right() - EDITOR_BODY_PAD_X + 0.01);
        assert!((g.footer.right() - EDITOR_BODY_PAD_X - g.save_btn.right()).abs() < 0.01);
    }

    #[test]
    fn auth_and_api_key_fields_share_baseline_and_copy_button_stays_in_label_row() {
        let vm = sample_editor_vm();
        for (w, h) in [(1252.0, 920.0), (1000.0, 720.0), (1600.0, 1000.0)] {
            let g = EditorGeometry::new(w, h, &vm, 0.0);
            // 两枚标签同一基线；两只紧凑输入框同一顶边、同高，且都读取 control::INPUT。
            assert!((g.auth_label.y - g.key_label.y).abs() < 0.01);
            assert!((g.auth.y - g.key.y).abs() < 0.01, "auth={:?} key={:?}", g.auth, g.key);
            assert!((g.auth.h - g.key.h).abs() < 0.01 && g.auth.h == control::INPUT);
            assert_eq!(control::INPUT, 38.0);
            assert_eq!(g.name.h, control::INPUT);
            assert_eq!(g.url.h, control::INPUT);
            assert_eq!(g.models_url.h, control::INPUT);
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
    fn editor_fits_fixed_height_without_page_scroll_and_keeps_actions_clickable() {
        let mut vm = sample_editor_vm();
        for editing in [false, true] {
            vm.editing = editing;
            vm.title = if editing { "编辑供应商：主力工作台".into() } else { "新增供应商".into() };
            vm.key_hint = if editing {
                "留空保留现有 Key".into()
            } else {
                t("editor.key_hint.new").to_string()
            };
            // 覆盖真实下限、中间高度、默认以及更大窗口、宽屏。空闲时没有状态块；
            // 新文案与控件高度让整张卡自然落在视口内，不依赖省略行数。
            for (w, h) in [
                (1000.0f32, 720.0f32),
                (1000.0, 760.0),
                (1000.0, 800.0),
                (1000.0, 850.0),
                (1252.0, 720.0),
                (1252.0, 800.0),
                (1252.0, 920.0),
                (1280.0, 900.0),
                (1600.0, 1000.0),
                (1920.0, 1040.0),
            ] {
                let g = EditorGeometry::new(w, h, &vm, 0.0);
                assert_eq!(g.max_scroll, 0.0, "{w}×{h} editing={editing}: editor must not need page scroll");
                assert_eq!(g.scroll, 0.0);
                assert!(
                    g.card.bottom() <= h + 0.01,
                    "{w}×{h} editing={editing}: card bottom {} outside viewport",
                    g.card.bottom()
                );
                // 编辑页与主界面一致：正常内容时卡片铺到窗口底部安全边距，footer 贴底。
                assert!(
                    (g.card.bottom() - (h - PAGE_TOP)).abs() < 0.01,
                    "{w}×{h} editing={editing}: card bottom {} must fill viewport bottom {}",
                    g.card.bottom(),
                    h - PAGE_TOP
                );
                assert!((g.footer.bottom() - g.card.bottom()).abs() < 0.01, "footer must stay attached to the card bottom");
                assert!(g.models.h >= 106.0 && g.models.bottom() <= g.fetch_aside.y + 0.01, "extra height goes to the full-width catalog above its toolbar");
                assert!(g.card.y >= PAGE_TOP - 0.01, "{w}×{h}: card must stay inside page top padding");
                assert!(g.footer.bottom() <= h + 0.01 && g.save_btn.bottom() <= h + 0.01);
                assert!(g.fetch_aside.bottom() <= h + 0.01 && g.fetch_btn.bottom() <= g.fetch_aside.bottom() + 0.01);
                // 字段之间、字段与下一节之间、section与footer之间不重叠。
                assert!(g.name.bottom() <= g.models_url_label.y + 0.01);
                assert!(g.models_url_hint.bottom() <= g.sec2.y + 0.01, "{w}×{h}: s1 hint overlaps s2");
                assert!(g.key_hint.bottom() <= g.sec3.y + 0.01, "{w}×{h}: s2 hint overlaps s3");
                assert!(g.models.bottom() <= g.footer.y + 0.01);
                assert!(g.auth.bottom() <= g.key_hint.y + 0.01);
                assert!(g.s2_fields.bottom() <= g.sec3.y + 0.01);
                // 底栏动作与字段都能正常命中。
                let c = g.cancel_btn;
                assert_eq!(g.hit(c.cx(), c.cy(), &vm), Some(Hit::CancelEdit));
                let s = g.save_btn;
                assert_eq!(g.hit(s.cx(), s.cy(), &vm), Some(Hit::Save));
                let f = g.fetch_btn;
                assert_eq!(g.hit(f.cx(), f.cy(), &vm), Some(Hit::FetchModels));
                let a = g.auth;
                assert_eq!(g.hit(a.cx(), a.cy(), &vm), Some(Hit::AuthSelect));
            }
        }
        // 默认 1252×920 采用紧凑共享 token，但仍保留大字号标题与模型编辑区。
        vm.editing = false;
        let regular = EditorGeometry::new(1252.0, 920.0, &vm, 0.0);
        assert_eq!(regular.name.h, control::INPUT);
        assert_eq!(regular.auth.h, control::INPUT);
        // The catalog receives all spare card height above its compact bottom toolbar.
        assert!((regular.models.h - 334.48).abs() < 0.03, "regular models.h={}", regular.models.h);
        assert!((regular.card.bottom() - 912.0).abs() < 0.01);
        let title_lh = regular.title_font * 1.27;
        let predicted_hero = space::S12 + 17.5 + space::S6 + title_lh + space::S10;
        assert!((regular.hero.h - predicted_hero).abs() < 0.05, "regular hero={} expected={predicted_hero}", regular.hero.h);
        assert_eq!(regular.title_font, (1252.0f32 * 0.021).clamp(24.0, 30.0), "标题字号保持原有层级");
        assert!((regular.fetch_btn.h - control::BUTTON).abs() < 0.01);
        assert!((regular.save_btn.h - control::BUTTON_PRIMARY).abs() < 0.01 && (regular.cancel_btn.h - control::BUTTON).abs() < 0.01);
        assert!(regular.fetch_status.is_none(), "空闲时没有状态块");
        // 紧凑下限仍保留足够大的原生输入框与模型文本域，同时整页自然适配而不截断。
        let dense = EditorGeometry::new(1000.0, 720.0, &vm, 0.0);
        assert!(dense.title_font >= 22.0 && dense.title_font < regular.title_font);
        assert!(dense.hero.h < regular.hero.h);
        // At the dense boundary the catalog still gets 210.94px, well above its natural floor.
        assert!((dense.models.h - 210.94).abs() < 0.03, "dense models.h={}", dense.models.h);
        assert!(dense.models.h >= 140.0);
        assert_eq!(dense.name.h, control::INPUT);
        assert_eq!(dense.auth.h, control::INPUT);
        assert!((dense.card.bottom() - 712.0).abs() < 0.01, "dense layout fills viewport: {}", dense.card.bottom());
        assert_eq!(dense.max_scroll, 0.0);
    }

    #[test]
    fn constrained_editor_viewport_keeps_full_copy_and_scrolls_to_reachable_footer() {
        let mut vm = sample_editor_vm();
        // 1080p 高缩放/小屏工作区加原生标题栏后，实际可用逻辑高度可能不足 720。
        vm.edit_error = Some("保存失败：请修正名称后重试。".into());
        let (w, h) = (1000.0f32, 560.0f32);
        let (natural, _) = EditorGeometry::layout(w, h, &vm, 0.0, EditorLineLimits::HARD);
        assert!(natural.max_scroll > 20.0, "fixture must overflow: {}", natural.max_scroll);
        let top = EditorGeometry::new(w, h, &vm, 0.0);
        // 视口本身容纳不了固定表单时，不应把自然文案截到最低行数来假装适配。
        assert_eq!(top.content_height, natural.content_height);
        assert!((top.max_scroll - natural.max_scroll).abs() < 0.01);
        assert_eq!(top.scroll, 0.0);
        assert!((top.card.y - PAGE_TOP).abs() < 0.01);
        assert!(top.footer.bottom() > h, "at rest the footer is below the constrained viewport");

        let half = EditorGeometry::new(w, h, &vm, top.max_scroll / 2.0);
        assert!((half.scroll - top.max_scroll / 2.0).abs() < 0.01);
        assert!((top.name.y - half.name.y - half.scroll).abs() < 0.01, "all form content moves together");

        let bottom = EditorGeometry::new(w, h, &vm, top.max_scroll + 500.0);
        assert!((bottom.scroll - top.max_scroll).abs() < 0.01);
        assert!((bottom.footer.bottom() - (h - PAGE_TOP)).abs() < 0.03);
        assert!(bottom.card.bottom() <= h - PAGE_TOP + 0.03);
        assert!(bottom.hero.y < 0.0, "scrolled hero passes above the viewport clip");
        assert!(bottom.save_btn.y >= 0.0 && bottom.save_btn.bottom() <= h);
        assert_eq!(bottom.hit(bottom.save_btn.cx(), bottom.save_btn.cy(), &vm), Some(Hit::Save));
        assert_eq!(bottom.hit(bottom.cancel_btn.cx(), bottom.cancel_btn.cy(), &vm), Some(Hit::CancelEdit));
        assert!(bottom.models.h >= 106.0, "catalog keeps its natural dense floor while the viewport scrolls");
    }

    #[test]
    fn editor_long_dynamic_copy_is_bounded_to_viewport_instead_of_scrolling() {
        // 极端但合法的输入：长供应商名、多行校验错误、超长拉取失败与说明同时出现。
        // 正常原生尺寸下整卡（含底部保存/取消、右侧按钮/状态/说明）仍在窗口内，
        // 多余的动态文字由各 rect 的行数限制收起，而不是把 footer 推出窗口等人来滚。
        let mut vm = sample_editor_vm();
        vm.title = format!("编辑供应商：{}", "很长的供应商名称".repeat(18));
        vm.key_hint = t("editor.key_hint.new").into();
        vm.editing = false;
        vm.fetch_tone = Tone::Error;
        vm.fetch_status = format!(
            "拉取失败：上游返回 429 Too Many Requests，Retry-After: 30；{}",
            "这是很长的状态文案，需要在右侧拉取卡片内自动换行并按可用高度截断。".repeat(24)
        );
        vm.fetch_caption = format!(
            "沿用主 Base URL：将请求 https://api.example.com/very/long/path/with/many/segments/v1/models，{}",
            "自动翻页最多 20 页；说明文字很长时应在卡片底部换行且不溢出。".repeat(20)
        );
        vm.edit_error = Some(format!(
            "保存失败：供应商名称不能为空；Base URL 必须是有效的 http(s) 地址，且模型列表至少需要一个模型。{}",
            "详细错误信息很长，需要在 footer 左侧说明列内自动换行。".repeat(30)
        ));
        for (w, h) in [
            (1000.0f32, 720.0f32),
            (1000.0, 760.0),
            (1000.0, 800.0),
            (1000.0, 850.0),
            (1252.0, 720.0),
            (1252.0, 800.0),
            (1252.0, 840.0),
            (1252.0, 920.0),
            (1280.0, 900.0),
            (1600.0, 1000.0),
            (1920.0, 1040.0),
        ] {
            let g = EditorGeometry::new(w, h, &vm, 0.0);
            assert_eq!(g.max_scroll, 0.0, "{w}×{h}: dynamic copy must not make the editor scroll");
            assert!(g.card.bottom() <= h + 0.01, "{w}×{h}: card bottom {} outside {h}", g.card.bottom());
            assert!(g.footer.y >= g.sec3.bottom() - 0.01);
            assert!(g.models_url_hint.bottom() <= g.sec2.y + 0.01);
            assert!(g.key_hint.bottom() <= g.sec3.y + 0.01);
            // Bottom toolbar: status sits to the right of Fetch, caption below the whole row.
            let sr = g.fetch_status.expect("non-empty status keeps its rect");
            assert!(sr.x >= g.fetch_btn.right() + 0.01, "{w}×{h}: status overlaps fetch button");
            assert!(sr.right() <= g.fetch_aside.right() + 0.01, "{w}×{h}: status exceeds toolbar");
            assert!(sr.h >= 21.84 - 0.01, "{w}×{h}: at least one status line remains visible");
            assert!(sr.bottom() <= g.aside_caption.y + 0.01, "{w}×{h}: status overlaps caption");
            assert!(g.aside_caption.h >= 17.825 - 0.01, "{w}×{h}: at least one caption line remains visible");
            assert!(g.aside_caption.bottom() <= g.fetch_aside.bottom() + 0.01);
            assert!(g.fetch_aside.bottom() <= h + 0.01 && g.fetch_btn.bottom() <= h + 0.01);
            assert!(g.fetch_aside.bottom() <= g.footer.y + 0.01);
            // 校验错误优先于辅助说明被保留；极端长度至少保留一行并带省略号，不压住固定说明。
            let er = g.error.expect("validation error keeps its rect");
            assert!(er.h >= 20.15 - 0.01 && er.bottom() <= g.note.y + 0.01);
            assert!(g.note.bottom() <= h + 0.01 && g.note.h >= 19.2 - 0.01);
            let save = g.save_btn;
            assert_eq!(g.hit(save.cx(), save.cy(), &vm), Some(Hit::Save));
            let cancel = g.cancel_btn;
            assert_eq!(g.hit(cancel.cx(), cancel.cy(), &vm), Some(Hit::CancelEdit));
            let fetch = g.fetch_btn;
            assert_eq!(g.hit(fetch.cx(), fetch.cy(), &vm), Some(Hit::FetchModels));
        }

        // 高度宽裕时普通的多行校验错误仍应完整占用所需行数，而不是一律截成固定行数。
        let mut normal = sample_editor_vm();
        let base = EditorGeometry::new(1252.0, 920.0, &normal, 0.0);
        normal.edit_error = Some("名称不能为空，请输入 1–60 个字符。".into());
        let one_line = EditorGeometry::new(1252.0, 920.0, &normal, 0.0);
        assert_eq!(one_line.error.unwrap().h, 20.15);
        // 无错误时页脚以 38px 主按钮为最小内容高度；出现校验错误时错误行与说明仍共同撑高页脚。
        let note_only = 1.0 + space::S10 + control::BUTTON_PRIMARY + space::S10;
        assert!((base.footer.h - note_only).abs() < 0.01, "base footer={}", base.footer.h);
        assert!(one_line.footer.h > base.footer.h, "校验错误不应被最小高度裁掉");
        assert_eq!(one_line.max_scroll, 0.0);
        normal.edit_error = Some("保存失败：请检查以下项目后重试。\n供应商名称不能为空。\nBase URL 必须以 http:// 或 https:// 开头。\n至少填写一个模型。".into());
        let four_lines = EditorGeometry::new(1252.0, 920.0, &normal, 0.0);
        let er = four_lines.error.unwrap();
        assert!(er.h > one_line.error.unwrap().h * 2.0, "roomy editor should show the full multi-line validation error");
        assert_eq!(four_lines.max_scroll, 0.0);
        assert!(four_lines.card.bottom() <= 920.01);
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
        // 同一视口里卡片与第三节目录高度由视口固定；动态文字增多时 footer 变高，
        // 拉伸的第三节目录相应让出空间（仍不低于自然下限），不会把 footer 推出窗口。
        assert!((g1.card.bottom() - g0.card.bottom()).abs() < 0.01);
        assert!(g1.models.h < g0.models.h, "more footer/status height is absorbed by the flexible catalog area");
        assert!(g1.models.bottom() <= g1.fetch_aside.y + 0.01);
        assert!(g1.fetch_aside.bottom() <= g1.footer.y + 0.01);
        assert!(g1.aside_caption.bottom() <= g1.fetch_aside.bottom() + 0.01);
    }

    #[test]
    fn editor_caption_drives_aside_height_and_blank_falls_back() {
        let mut vm = sample_editor_vm();
        // 空串 / 纯空白与显式默认说明产生同一布局（回退常量）。
        let blank = EditorGeometry::new(1280.0, 900.0, &vm, 0.0);
        vm.fetch_caption = "  \n\t ".into();
        let whitespace = EditorGeometry::new(1280.0, 900.0, &vm, 0.0);
        vm.fetch_caption = default_fetch_caption().into();
        let explicit_default = EditorGeometry::new(1280.0, 900.0, &vm, 0.0);
        for g in [&whitespace, &explicit_default] {
            assert_eq!(g.aside_caption, blank.aside_caption);
            assert_eq!(g.fetch_aside, blank.fetch_aside);
        }

        // 实际配置生成的更长说明会撑高 aside，说明区仍贴底且与模型输入框等高。
        vm.fetch_caption = "将按当前填写的模型列表地址请求模型目录；这是随表单变化的说明，用来验证底部说明变长时右侧卡片会自适应高度。".repeat(6);
        let grown = EditorGeometry::new(1280.0, 900.0, &vm, 0.0);
        assert!(grown.aside_caption.h > blank.aside_caption.h);
        // 卡片铺满同一视口，旁栏不再因说明变长而把窗口撑高；说明向下占用原本的拉伸空间，
        // 它自己仍贴底，文本域和旁栏继续等高，整个第三节仍在 footer 上方。
        assert!((grown.card.bottom() - blank.card.bottom()).abs() < 0.01);
        // 说明始终锚在旁栏底部内边距上方：变高时向下延伸的是上边界，底边保持贴底。
        assert!(grown.aside_caption.y < blank.aside_caption.y);
        assert!((grown.aside_caption.bottom() - blank.aside_caption.bottom()).abs() < 0.01);
        assert!(grown.aside_caption.w > 0.0);
        assert!(grown.aside_caption.bottom() <= grown.fetch_aside.bottom() + 0.01);
        assert!(grown.fetch_btn.bottom() <= grown.fetch_aside.bottom());
        assert!(grown.models.h < blank.models.h);
        assert!(grown.models.bottom() <= grown.fetch_aside.y + 0.01);
        assert!(grown.aside_caption.bottom() <= grown.sec3.bottom());
        assert!(grown.fetch_aside.bottom() <= grown.footer.y + 0.01);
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
        assert!((g.button_rects[1].right() - (g.panel.right() - 22.0)).abs() < 0.01);
        assert!((g.button_rects[1].h - control::BUTTON).abs() < 0.01);
        assert!(g.button_rects[0].y > g.message_y);
        assert!((g.icon.w - 40.0).abs() < 0.01 && (g.icon.h - 40.0).abs() < 0.01);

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
    fn apply_failure_modal_keeps_full_friendly_copy_without_truncation() {
        use super::super::paint::{Canvas, Family, Font, Weight};
        let vm = ModalVm {
            icon: Icon::Alert,
            danger: true,
            title: i18n::t_for(i18n::Lang::ZhCn, "modal.apply_failed.title").into(),
            message: i18n::t_for(i18n::Lang::ZhCn, "modal.apply_failed.session_busy").into(),
            buttons: vec![ModalButtonVm {
                label: "知道了".into(),
                icon: None,
                style: ButtonStyle::Primary,
                focused: true,
            }],
        };
        // 默认、最小以及程序化更窄的窗口都完整显示；多个有效缩放档位下用真实字体重新量行，
        // 确认正文实际占用高度不超过面板预留，更不会走带省略号的截断分支。
        for (w, h) in [(1252.0f32, 920.0f32), (1000.0, 720.0), (640.0, 520.0)] {
            let g = modal_layout(w, h, &vm);
            assert!(g.panel.x >= 0.0 && g.panel.right() <= w);
            assert!(g.panel.y >= 0.0 && g.panel.bottom() <= h);
            let button = g.button_rects[0];
            assert_eq!(button.h, control::BUTTON);
            assert!((button.right() - (g.panel.right() - 22.0)).abs() < 0.01);
            for scale in [1.0f32, 1.25, 1.333, 1.5, 1.75] {
                let pw = (w * scale).round() as i32;
                let ph = (h * scale).round() as i32;
                let mut c = Canvas::new(pw, ph, scale);
                let (lw, _) = c.logical_size();
                let inner_w = (g.panel.w - 44.0).min(lw - 44.0);
                let body_font = Font::new(Family::Body, MODAL_BODY_PX, Weight::Regular);
                let measured = c.measure_paragraph(&vm.message, inner_w, body_font, MODAL_BODY_LH);
                let allowed = (button.y - 18.0) - g.message_y;
                assert!(
                    measured <= allowed + 0.01,
                    "w={w} scale={scale}: measured={measured} allowed={allowed} panel={:?}",
                    g.panel
                );
                assert!(measured >= MODAL_BODY_LH, "正文至少一行");
                // 标题也用真实字体渲染宽度确认不会越出面板内边距。
                let title_font = Font::new(Family::Body, MODAL_TITLE_PX, Weight::Semibold);
                assert!(c.text_width(&vm.title, title_font) <= inner_w);
                assert!(c.text_width("知道了", Font::new(Family::Body, 14.0, Weight::Medium)) <= button.w);
            }
        }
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
                current: false,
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

    #[test]
    fn toolbar_language_and_autostart_hit_only_their_painted_capsules() {
        for width in [700.0f32, 820.0, 1000.0, 1280.0] {
            let cb = CaptionButtons::new(width);
            let sel = cb.language.expect("selector visible");
            assert_eq!(cb.hit(sel.cx(), sel.cy()), Some(Hit::Language));
            // 原生标题栏负责窗口按钮，客户区工具行贴右 16px 结束，不再给伪按钮留空位。
            assert!((sel.right() - (width - 16.0)).abs() < 0.01);
            let toggle = cb.autostart.expect("autostart toggle visible");
            assert_eq!(cb.hit(toggle.cx(), toggle.cy()), Some(Hit::Autostart));
            assert_eq!(cb.hit(toggle.x + 1.0, toggle.cy()), Some(Hit::Autostart));
            assert_eq!(cb.hit(toggle.right() - 1.0, toggle.cy()), Some(Hit::Autostart));
            assert!(toggle.right() <= sel.x - 8.0 + 0.01);
            assert!(toggle.x > cb.bar.x);
            assert!(Hit::Autostart.is_caption());
            assert!(Hit::Language.is_caption());
            // 工具行的空白处不是控件；它由客户区内容处理，不再是自绘拖动柄。
            assert_eq!(cb.hit(500.0, 19.0), None);
            assert_eq!(cb.hit(sel.cx(), CAPTION_STRIP_H + 1.0), None);
        }
        // Below ~700 px the selector and its companion toggle disappear.
        let cb = CaptionButtons::new(699.0);
        assert!(cb.language.is_none());
        assert!(cb.autostart.is_none());
        assert_eq!(cb.hit(500.0, 19.0), None);
        // Popup item rects match hit tests and select the corresponding locale index.
        let width = 1280.0;
        let selector = i18n::language_selector_rect(width, i18n::current_lang()).unwrap();
        let menu = i18n::language_menu_layout(width, 900.0, selector);
        for (i, item) in menu.items.iter().enumerate() {
            let idx = menu.item_at(item.cx(), item.cy()).expect("item hit");
            assert_eq!(idx, i);
            assert_eq!(i18n::Lang::ALL[idx], i18n::Lang::ALL[i]);
            assert!(menu.contains(item.cx(), item.cy()));
        }
        assert_eq!(menu.item_at(menu.panel.x - 4.0, menu.panel.y - 4.0), None);
    }

    fn compact_main_vm(slots: usize) -> MainVm {
        let mut vm = sample_main_vm();
        vm.providers = (0..40)
            .map(|i| ProviderRowVm {
                name: format!("Provider {i}"),
                initial: "P".into(),
                meta: "12 models".into(),
                current: i == 2,
            })
            .collect();
        vm.models = (0..40).map(|i| format!("claude-model-{i:02}")).collect();
        vm.hero.model = "claude-sonnet-5-5".into();
        vm.hero.base_url = "https://api.example.com/anthropic".into();
        vm.hero.auth_text = "ANTHROPIC_AUTH_TOKEN = sk-…abcd".into();
        vm.hero.slots = (0..slots)
            .map(|i| (format!("slot_{i}"), "claude-model-01".into()))
            .collect();
        vm
    }

    fn fully_visible_rows(g: &MainGeometry) -> (usize, usize) {
        let providers = (0..g.prov_rows.len())
            .filter(|&i| g.visible_prov_row(i).is_some_and(|r| r.h >= PROVIDER_ROW_H - 0.01))
            .count();
        let models = (0..g.model_rows.len())
            .filter(|&i| g.visible_model_row(i).is_some_and(|r| r.h >= MODEL_ROW_H - 0.01))
            .count();
        (providers, models)
    }

    #[test]
    fn compact_main_geometry_matches_density_targets_and_token_sources() {
        assert_eq!(PROVIDER_ROW_H, control::ROW_PROVIDER);
        assert_eq!(MODEL_ROW_H, control::ROW_MODEL);
        assert_eq!(LIST_GAP, control::LIST_GAP);
        assert_eq!(INPUT_H, control::INPUT);
        assert_eq!(COPY_BTN_H, control::COPY);
        let vm4 = compact_main_vm(4);
        // 默认、原生下限、宽屏：四项槽位均一行排开。
        let def = MainGeometry::new(1252.0, 920.0, &vm4, 0.0);
        assert!((def.hero.y - PAGE_TOP).abs() < 0.01 && (def.hero.h - 127.0).abs() < 0.05, "hero={:?}", def.hero);
        assert!((def.wb_head.y - 144.0).abs() < 0.01 && (def.wb_grid.y - 188.0).abs() < 0.01);
        assert!((def.wb_grid.h - 651.0).abs() < 0.05);
        assert!((def.providers_col.w - 267.96).abs() < 0.05, "providers={}", def.providers_col.w);
        assert!((def.models_col.w - 316.68).abs() < 0.05, "models={}", def.models_col.w);
        assert!((def.details_col.w - 633.36).abs() < 0.05, "details={}", def.details_col.w);
        assert!((def.prov_rows[0].w - 235.96).abs() < 0.05);
        assert!((def.model_rows[0].w - 284.68).abs() < 0.05);
        assert!((def.details_body.w - 601.36).abs() < 0.05);
        assert_eq!(fully_visible_rows(&def), (12, 21));
        assert_eq!((def.prov_viewport_h, def.model_viewport_h), (565.0, 607.0));
        assert_eq!(def.max_scroll, 0.0);
        assert!(def.deck.bottom() <= 920.0 - BOTTOM_PAD + 0.01);
        assert!((def.apply_btn.h - control::BUTTON_PRIMARY).abs() < 0.01);
        assert!((def.undo_btn.h - control::BUTTON).abs() < 0.01);
        assert!((def.add_btn.h - control::BUTTON).abs() < 0.01);
        assert!((def.deck_status.x - (def.deck.x + control::WORKBENCH_INSET)).abs() < 0.01);
        assert!((def.apply_btn.right() - (def.deck.right() - control::WORKBENCH_INSET)).abs() < 0.01);
        assert!((def.deck_status.h - 62.0).abs() < 0.01 && (3.0 * 18.6 + 2.0 * 3.0) <= def.deck_status.h);
        // 最小窗口：三列仍保持最小宽度，且操作区完全可见。
        let min = MainGeometry::new(1000.0, 720.0, &vm4, 0.0);
        assert!((min.hero.h - 127.0).abs() < 0.05);
        assert!((min.wb_grid.y - 188.0).abs() < 0.01 && (min.wb_grid.h - 451.0).abs() < 0.05);
        assert!((min.providers_col.w - 224.0).abs() < 0.05 && (min.models_col.w - 260.0).abs() < 0.05);
        assert!((min.details_col.w - 482.0).abs() < 0.05 && (min.details_body.w - 450.0).abs() < 0.05);
        assert_eq!(fully_visible_rows(&min), (8, 14));
        assert_eq!(min.max_scroll, 0.0);
        assert!(min.deck.bottom() <= 720.0 - BOTTOM_PAD + 0.01);
        // 宽屏：宽度封顶仍保留给详情列，字体锚点随窗口变大。
        let wide = MainGeometry::new(1920.0, 1040.0, &vm4, 0.0);
        assert!((wide.hero.h - 127.32).abs() < 0.05 && (wide.wb_grid.y - 188.32).abs() < 0.05);
        assert!((wide.wb_grid.h - 770.68).abs() < 0.05);
        assert!((wide.providers_col.w - 300.0).abs() < 0.05 && (wide.models_col.w - 420.0).abs() < 0.05);
        assert!((wide.details_col.w - 1166.0).abs() < 0.05);
        assert_eq!(fully_visible_rows(&wide), (15, 26));
        assert_eq!(wide.max_scroll, 0.0);
        // 无槽位的自然高度更小；容量区间与研究报告一致。
        let vm0 = compact_main_vm(0);
        assert!((MainGeometry::new(1252.0, 920.0, &vm0, 0.0).hero.h - 80.0).abs() < 0.05);
        assert_eq!(fully_visible_rows(&MainGeometry::new(1252.0, 920.0, &vm0, 0.0)), (14, 23));
        assert_eq!(fully_visible_rows(&MainGeometry::new(1000.0, 720.0, &vm0, 0.0)), (9, 16));
        // 点击几何与绘制胶囊共用中心；焦点框也跟随 token 槽位。
        for (rows, expected_h) in [(&def.prov_rows, control::ROW_PROVIDER), (&def.model_rows, control::ROW_MODEL)] {
            for r in rows.iter().take(3) {
                assert!((r.h - expected_h).abs() < 0.01);
                assert!(r.h > 0.0 && r.w > 0.0);
            }
        }
        let r = def.visible_prov_row(0).unwrap();
        assert_eq!(def.hit(r.cx(), r.cy(), &vm4), Some(Hit::ProviderRow(0)));
        let m = def.visible_model_row(0).unwrap();
        assert_eq!(def.hit(m.cx(), m.cy(), &vm4), Some(Hit::ModelRow(0)));
    }

    fn localized_editor_vm(lang: i18n::Lang, editing: bool) -> EditorVm {
        let title_key = if editing { "editor.title.edit" } else { "editor.title.new" };
        let title = i18n::interpolate(
            i18n::t_for(lang, title_key),
            &[("name", if lang == i18n::Lang::En { "Main workspace" } else { "主力工作台" })],
        );
        let fetch_caption = if editing {
            i18n::interpolate(
                i18n::t_for(lang, "editor.fetch_caption.editing"),
                &[("token", "https://api.example.com/anthropic")],
            )
        } else {
            i18n::interpolate(
                i18n::t_for(lang, "editor.fetch_caption.new"),
                &[("token", "{Base URL}")],
            )
        };
        EditorVm {
            title,
            auth_index: 0,
            key_hint: i18n::t_for(lang, if editing { "editor.key_hint.existing" } else { "editor.key_hint.new" }).into(),
            fetch_label: i18n::t_for(lang, "editor.fetch_models").into(),
            fetch_status: String::new(),
            fetch_tone: Tone::Neutral,
            fetch_caption,
            template_enabled: !editing,
            editing,
            enabled: EnabledVm::all_enabled(),
            ..Default::default()
        }
    }

    #[test]
    fn compact_editor_naturally_fits_en_and_zh_without_using_the_truncation_guard() {
        for lang in [i18n::Lang::En, i18n::Lang::ZhCn] {
            for editing in [false, true] {
                let vm = localized_editor_vm(lang, editing);
                for (w, h) in [
                    (1000.0f32, 720.0f32), (1000.0, 760.0), (1000.0, 800.0), (1000.0, 850.0),
                    (1252.0, 720.0), (1252.0, 800.0), (1252.0, 920.0), (1252.0, 1040.0), (1920.0, 1040.0),
                ] {
                    let (natural, used) = EditorGeometry::layout(w, h, &vm, 0.0, EditorLineLimits::HARD);
                    let g = EditorGeometry::new(w, h, &vm, 0.0);
                    assert!(natural.max_scroll <= 0.0, "{lang:?} editing={editing} {w}×{h}: natural overflow {} (caption {}, title {}, status {}, error {})", natural.max_scroll, used.caption, used.title, used.status, used.error);
                    assert_eq!(g.card, natural.card, "{lang:?} editing={editing} {w}×{h}: guard must not alter normal copy");
                    assert_eq!(g.max_scroll, 0.0);
                    assert!(g.fetch_status.is_none(), "空闲无状态块");
                    assert!(g.title_y + g.title_font * 1.27 <= g.hero.bottom() + 0.01);
                    let room = ((h - 720.0) / 160.0).clamp(0.0, 1.0);
                    let floor = 140.0 + (TEXTAREA_H - 140.0) * room;
                    assert!(g.models.h >= floor - 0.01, "文本域不得低于编辑下限: {}", g.models.h);
                    assert!((g.name.h - control::INPUT).abs() < 0.01 && (g.key.h - control::INPUT).abs() < 0.01);
                    assert!((g.save_btn.h - control::BUTTON_PRIMARY).abs() < 0.01 && (g.cancel_btn.h - control::BUTTON).abs() < 0.01);
                    assert!(g.tpl_select.y >= g.hero.y && g.tpl_select.bottom() <= g.hero.bottom() + 0.01);
                    let expected_fields = if w == 1000.0 { 736.0 } else if w == 1252.0 { 988.0 } else { 1840.0 - SECTION_HEAD_W - SECTION_GAP };
                    assert!((g.s1_fields.w - expected_fields).abs() < 0.05, "{w}: fields={}", g.s1_fields.w);
                    // content_height 是自然内容底边；card.bottom() 是铺到视口底部的可见外框，
                    // models.h = 自然下限 + 视口多出的高度（全部交给目录/旁栏）。
                    assert!((g.card.bottom() - (h - PAGE_TOP)).abs() < 0.03 || (h - PAGE_TOP) < g.content_height);
                    if w == 1252.0 && h == 920.0 {
                        assert!((g.hero.h - 78.89).abs() < 0.03);
                        assert!((g.content_height - 731.52).abs() < 0.03);
                        assert!((g.card.bottom() - 912.0).abs() < 0.03);
                        assert!((g.footer.h - 59.0).abs() < 0.03);
                        assert!((g.models.h - 334.48).abs() < 0.03, "models.h={}", g.models.h);
                    }
                    if w == 1000.0 && h == 720.0 {
                        assert!((g.hero.h - 61.44).abs() < 0.03);
                        assert!((g.content_height - 607.07).abs() < 0.03, "dense natural bottom={}", g.content_height);
                        assert!((g.card.bottom() - 712.0).abs() < 0.03);
                        assert!((g.models.h - 210.94).abs() < 0.03, "models.h={}", g.models.h);
                    }
                    if w == 1920.0 && h == 1040.0 {
                        assert!((g.content_height - 736.23).abs() < 0.03);
                        assert!((g.card.bottom() - 1032.0).abs() < 0.03);
                        assert!((g.models.h - 449.77).abs() < 0.03, "models.h={}", g.models.h);
                    }
                    assert!(g.models.h >= floor - 0.01);
                    assert!((g.footer.bottom() - g.card.bottom()).abs() < 0.01);
                }
            }
        }
    }


    #[test]
    fn settings_dialog_is_compact_grouped_and_every_control_is_reachable() {
        for (w, h) in [(1000.0f32, 720.0f32), (1252.0, 920.0), (1920.0, 1040.0)] {
            let g = settings_layout(w, h, true);
            assert!(g.panel.x >= 0.0 && g.panel.right() <= w && g.panel.y >= 8.0 && g.panel.bottom() <= h);
            assert!(g.panel.w <= SETTINGS_W && g.panel.h <= SETTINGS_H);
            assert!(g.proxy_expanded);
            assert_eq!((g.panel.h, g.proxy_card.h), (SETTINGS_H, SETTINGS_PROXY_CARD_H));
            assert_eq!(g.rows.len(), 4);
            assert_eq!(g.rows[0].bottom(), g.rows[1].y);
            assert_eq!(g.rows[1].bottom(), g.rows[2].y);
            assert_eq!(g.rows[2].bottom(), g.rows[3].y, "tray row sits directly beneath autostart and above mask keys");
            for row in g.rows { assert!(row.x >= g.panel.x && row.right() <= g.panel.right()); }
            assert!(g.language_select.right() <= g.group.right() - space::S12 + 0.01);
            assert!(g.autostart_toggle.right() == g.mask_toggle.right());
            assert_eq!((g.tray_toggle.w, g.tray_toggle.h), (g.autostart_toggle.w, g.autostart_toggle.h), "subordinate switch matches its siblings");
            assert_eq!(g.tray_toggle.right(), g.autostart_toggle.right());
            assert_eq!(g.tray_toggle.x, g.autostart_toggle.x);
            assert!(g.tray_toggle.y > g.autostart_toggle.bottom() && g.tray_toggle.bottom() < g.mask_toggle.y);
            assert_eq!(g.proxy_card.y, g.group.bottom() + 12.0);
            assert!(g.proxy_toggle.right() == g.proxy_card.right() - 12.0);
            assert!(g.proxy_toggle.right() == g.mask_toggle.right());
            for r in [g.proxy_socks5_btn, g.proxy_http_btn, g.proxy_host, g.proxy_port, g.proxy_username, g.proxy_password, g.proxy_test_btn, g.proxy_test_result] {
                assert!(r.x >= g.proxy_card.x && r.right() <= g.proxy_card.right() + 0.01, "{r:?} inside proxy card");
                assert!(r.y >= g.proxy_card.y && r.bottom() <= g.proxy_card.bottom(), "{r:?} inside proxy card vertically");
            }
            assert!(g.proxy_socks5_btn.right() <= g.proxy_http_btn.x + 0.01);
            assert!(g.proxy_host.right() <= g.proxy_port.x);
            assert!(g.proxy_username.right() <= g.proxy_password.x);
            assert!(g.proxy_test_btn.right() <= g.proxy_test_result.x);
            assert!(g.update_btn.y >= g.proxy_card.bottom() && g.update_btn.bottom() < g.done_btn.y);
            assert!(g.update_result.x >= g.update_btn.right() + 12.0 - 0.01 && g.update_result.right() <= g.panel.right());
            assert!(g.version.right() <= g.done_btn.x && g.done_btn.bottom() < g.panel.bottom());
            for (pt, expected) in [
                ((g.close_btn.cx(), g.close_btn.cy()), Hit::SettingsClose),
                ((g.language_select.cx(), g.language_select.cy()), Hit::SettingsLanguage),
                ((g.autostart_toggle.cx(), g.autostart_toggle.cy()), Hit::SettingsAutostart),
                ((g.tray_toggle.cx(), g.tray_toggle.cy()), Hit::SettingsTray),
                ((g.mask_toggle.cx(), g.mask_toggle.cy()), Hit::SettingsMask),
                ((g.proxy_toggle.cx(), g.proxy_toggle.cy()), Hit::SettingsProxyToggle),
                ((g.proxy_socks5_btn.cx(), g.proxy_socks5_btn.cy()), Hit::SettingsProxySocks5),
                ((g.proxy_http_btn.cx(), g.proxy_http_btn.cy()), Hit::SettingsProxyHttp),
                ((g.proxy_test_btn.cx(), g.proxy_test_btn.cy()), Hit::SettingsProxyTest),
                ((g.update_btn.cx(), g.update_btn.cy()), Hit::SettingsUpdate),
                ((g.done_btn.cx(), g.done_btn.cy()), Hit::SettingsDone),
            ] { assert_eq!(g.hit(pt.0, pt.1, false), Some(expected)); }
            assert_eq!(g.hit(g.update_btn.cx(), g.update_btn.cy(), true), None, "busy update check cannot be restarted");
            // Disabling the proxy leaves its switch reachable but disables scheme and test.
            assert_eq!(g.hit_with_proxy(g.proxy_toggle.cx(), g.proxy_toggle.cy(), false, false, false), Some(Hit::SettingsProxyToggle));
            assert_eq!(g.hit_with_proxy(g.proxy_socks5_btn.cx(), g.proxy_socks5_btn.cy(), false, false, false), None);
            assert_eq!(g.hit_with_proxy(g.proxy_test_btn.cx(), g.proxy_test_btn.cy(), false, false, false), None);
            assert_eq!(g.hit_with_proxy(g.proxy_test_btn.cx(), g.proxy_test_btn.cy(), false, true, true), None, "in-flight proxy test cannot be restarted");
            // Autostart off greys the tray row: no hit target, no keyboard stop, no focus ring.
            let (tx, ty) = (g.tray_toggle.cx(), g.tray_toggle.cy());
            assert_eq!(g.hit_with_state(tx, ty, false, true, false, false), None, "greyed tray row ignores clicks");
            assert_eq!(g.hit_with_state(tx, ty, false, true, false, true), Some(Hit::SettingsTray));
            assert_eq!(g.focus_rect_with_tray(Some(SETTINGS_FOCUS_TRAY), false), None);
            assert_eq!(g.focus_rect_with_tray(Some(SETTINGS_FOCUS_TRAY), true), Some(g.tray_toggle.inset(-4.0, -4.0)));
            // Neighbouring rows remain interactive regardless of autostart.
            assert_eq!(g.hit_with_state(g.autostart_toggle.cx(), g.autostart_toggle.cy(), false, true, false, false), Some(Hit::SettingsAutostart));
            assert_eq!(g.hit_with_state(g.mask_toggle.cx(), g.mask_toggle.cy(), false, true, false, false), Some(Hit::SettingsMask));
            for (index, r) in [
                (SETTINGS_FOCUS_TRAY, g.tray_toggle),
                (SETTINGS_FOCUS_PROXY_ENABLE, g.proxy_toggle),
                (SETTINGS_FOCUS_PROXY_SCHEME, g.proxy_socks5_btn),
                (SETTINGS_FOCUS_PROXY_HOST, g.proxy_host),
                (SETTINGS_FOCUS_PROXY_PORT, g.proxy_port),
                (SETTINGS_FOCUS_PROXY_USERNAME, g.proxy_username),
                (SETTINGS_FOCUS_PROXY_PASSWORD, g.proxy_password),
                (SETTINGS_FOCUS_PROXY_TEST, g.proxy_test_btn),
                (SETTINGS_FOCUS_UPDATE, g.update_btn),
                (SETTINGS_FOCUS_DONE, g.done_btn),
            ] {
                let fr = g.focus_rect(Some(index)).unwrap();
                let r = if index == SETTINGS_FOCUS_PROXY_ENABLE || index == SETTINGS_FOCUS_TRAY {
                    r.inset(-4.0, -4.0)
                } else if index == SETTINGS_FOCUS_PROXY_SCHEME {
                    // The ring follows the selected half; bounds cover both segments.
                    Rect::new(r.x, r.y, g.proxy_http_btn.right() - g.proxy_socks5_btn.x, r.h)
                } else {
                    r
                };
                assert_eq!((fr.x, fr.y, fr.w, fr.h), (r.x, r.y, r.w, r.h), "focus rect {index}");
            }
            assert_eq!(g.focus_rect(Some(SETTINGS_FOCUS_COUNT)), None);
        }
    }

    #[test]
    fn proxy_off_collapses_every_detail_control_and_folds_following_rows_up() {
        let fold = SETTINGS_PROXY_CARD_H - SETTINGS_PROXY_CARD_COLLAPSED_H;
        for (w, h) in [(1000.0f32, 720.0f32), (1252.0, 920.0), (1920.0, 1040.0)] {
            let open = settings_layout(w, h, true);
            let closed = settings_layout(w, h, false);
            assert!(open.proxy_expanded && !closed.proxy_expanded);
            // Top stays anchored under the pointer; only the bottom and rows below fold.
            assert_eq!(closed.panel.y, open.panel.y);
            assert_eq!(closed.panel.x, open.panel.x);
            assert_eq!(closed.panel.w, open.panel.w);
            assert_eq!(closed.panel.h, SETTINGS_H_COLLAPSED);
            assert!((open.panel.h - closed.panel.h - fold).abs() < 0.01);
            assert!(closed.panel.bottom() <= h);
            assert_eq!(closed.proxy_card.x, open.proxy_card.x);
            assert_eq!(closed.proxy_card.y, open.proxy_card.y);
            assert_eq!(closed.proxy_card.w, open.proxy_card.w);
            assert_eq!(closed.proxy_card.h, SETTINGS_PROXY_CARD_COLLAPSED_H);
            // Header copy, toggle and the general preference group do not move.
            assert_eq!(closed.proxy_toggle, open.proxy_toggle);
            assert_eq!(closed.group, open.group);
            assert_eq!(closed.title_y, open.title_y);
            for (title, desc, toggle) in [(closed.proxy_card.y + 8.0, closed.proxy_card.y + 27.0, closed.proxy_toggle)] {
                assert!(title >= closed.proxy_card.y && desc + 16.0 <= closed.proxy_card.bottom());
                assert!(toggle.y >= closed.proxy_card.y && toggle.bottom() <= closed.proxy_card.bottom());
            }
            // Everything beneath the header is absent from both geometry and hit testing.
            for r in [
                closed.proxy_socks5_btn, closed.proxy_http_btn,
                closed.proxy_host_label, closed.proxy_port_label, closed.proxy_host, closed.proxy_port,
                closed.proxy_username_label, closed.proxy_password_label, closed.proxy_username, closed.proxy_password,
                closed.proxy_test_btn, closed.proxy_test_result,
            ] {
                assert_eq!(r, Rect::default(), "collapsed proxy detail rect must be empty");
            }
            for hidden in [
                open.proxy_socks5_btn, open.proxy_http_btn, open.proxy_host, open.proxy_port,
                open.proxy_username, open.proxy_password, open.proxy_test_btn,
            ] {
                // The old positions may now belong to a genuinely visible control that folded up
                // (the update button covers the former scheme row), but never to a hidden proxy detail.
                for enabled_arg in [false, true] {
                    let hit = closed.hit_with_proxy(hidden.cx(), hidden.cy(), false, enabled_arg, false);
                    assert!(!matches!(hit, Some(Hit::SettingsProxySocks5 | Hit::SettingsProxyHttp | Hit::SettingsProxyTest)), "{hidden:?} resolved to hidden proxy detail {hit:?}");
                }
            }
            assert_eq!(closed.hit_with_proxy(closed.proxy_toggle.cx(), closed.proxy_toggle.cy(), false, false, false), Some(Hit::SettingsProxyToggle));
            assert_eq!(closed.hit(closed.update_btn.cx(), closed.update_btn.cy(), false), Some(Hit::SettingsUpdate));
            assert_eq!(closed.hit(closed.done_btn.cx(), closed.done_btn.cy(), false), Some(Hit::SettingsDone));
            // Following rows move up by exactly the removed card height and still fit above the bottom.
            assert!((open.update_btn.y - closed.update_btn.y - fold).abs() < 0.01);
            assert!((open.update_result.y - closed.update_result.y - fold).abs() < 0.01);
            assert!((open.version.y - closed.version.y - fold).abs() < 0.01);
            assert!((open.done_btn.y - closed.done_btn.y - fold).abs() < 0.01);
            assert!(closed.update_btn.y >= closed.proxy_card.bottom());
            assert!(closed.update_result.right() <= closed.panel.right());
            assert!(closed.done_btn.bottom() < closed.panel.bottom());
            assert!(closed.version.right() <= closed.done_btn.x);
            // Hidden details are not keyboard focus stops either.
            for index in [
                SETTINGS_FOCUS_PROXY_SCHEME, SETTINGS_FOCUS_PROXY_HOST, SETTINGS_FOCUS_PROXY_PORT,
                SETTINGS_FOCUS_PROXY_USERNAME, SETTINGS_FOCUS_PROXY_PASSWORD, SETTINGS_FOCUS_PROXY_TEST,
            ] {
                assert_eq!(closed.focus_rect(Some(index)), None, "focus rect {index} must collapse");
            }
            assert_eq!(closed.focus_rect(Some(SETTINGS_FOCUS_PROXY_ENABLE)), Some(closed.proxy_toggle.inset(-4.0, -4.0)));
            assert_eq!(closed.focus_rect(Some(SETTINGS_FOCUS_UPDATE)), Some(closed.update_btn));
            assert_eq!(closed.focus_rect(Some(SETTINGS_FOCUS_DONE)), Some(closed.done_btn));
            // Expanding restores the original geometry bit for bit.
            assert_eq!(settings_layout(w, h, true), open);
        }
        // Even a viewport shorter than the expanded dialog still fits the collapsed one whole.
        for h in [SETTINGS_H_COLLAPSED + 24.0, 600.0] {
            let small = settings_layout(1252.0, h, false);
            assert_eq!(small.panel.h, SETTINGS_H_COLLAPSED);
            assert!(small.panel.y >= 8.0 && small.panel.bottom() <= h);
            assert!(small.update_btn.bottom() < small.done_btn.y && small.done_btn.bottom() < small.panel.bottom());
        }
    }

    #[test]
    fn settings_button_sits_after_title_with_add_provider_geometry_and_no_overlap() {
        for w in [1000.0f32, 1252.0, 1920.0] {
            let vm = sample_main_vm();
            let g = MainGeometry::new(w, 900.0, &vm, 0.0);
            let title = t("main.title");
            let min_x = g.wb_head.x + control::WORKBENCH_INSET + est_width(title, WORKBENCH_TITLE_PX);
            assert!(g.settings_btn.x >= min_x, "settings must follow the title at width {w}");
            assert!((g.tools_btn.x - g.settings_btn.right() - space::S8).abs() < 0.01, "Tools sits immediately right of Settings at width {w}");
            assert!(g.tools_btn.right() + space::S8 <= g.add_btn.x + 0.01, "Tools never collides with Add provider at width {w}");
            assert!(g.tools_btn.w >= t("btn.tools").len() as f32 * 4.0, "Tools capsule reserves room for its label");
            assert!((g.tools_btn.y - g.add_btn.y).abs() < 0.01 && (g.tools_btn.h - g.add_btn.h).abs() < 0.01);
            assert_eq!(g.hit(g.tools_btn.cx(), g.tools_btn.cy(), &vm), Some(Hit::Tools));
            let mut locked = vm.clone();
            locked.enabled.tools = false;
            assert_eq!(g.hit(g.tools_btn.cx(), g.tools_btn.cy(), &locked), None, "Tools cannot be opened while unavailable");
            assert_eq!(g.hit(g.settings_btn.cx(), g.settings_btn.cy(), &vm), Some(Hit::Settings));
            // Deck has only Undo and Apply; the old Test slot is gone.
            assert!((g.apply_btn.x - g.undo_btn.right() - space::S6).abs() < 0.01);
            assert!(g.deck_status.right() <= g.undo_btn.x - 20.0);
            assert_eq!(g.hit(g.undo_btn.cx(), g.undo_btn.cy(), &vm), Some(Hit::Undo));
            assert_eq!(g.hit(g.apply_btn.cx(), g.apply_btn.cy(), &vm), Some(Hit::Apply));
        }
    }

    fn sample_tools_installed() -> ToolsInstalledVm {
        ToolsInstalledVm {
            version: "2.1.353".into(),
            binary_path: r"C:\Users\admin\.local\bin\claude.exe".into(),
            source_label: t("tools.source.native").into(),
            update: ToolsUpdateVm::UpToDate { latest: "2.1.353".into() },
            note: None,
            just_installed: false,
            path_repair: false,
        }
    }

    /// Synthetic catalog entries exercise the rail layout before a second real tool exists.
    fn sample_tools_catalog() -> Vec<ToolCatalogItemVm> {
        vec![
            ToolCatalogItemVm { name: t("tools.name").into(), tagline: t("tools.tagline").into(), summary: t("tools.item.installed").replace("{version}", "2.1.353"), tone: Tone::Success },
            ToolCatalogItemVm { name: "Second tool".into(), tagline: "A second workspace".into(), summary: t("tools.status.not_installed").into(), tone: Tone::Neutral },
            ToolCatalogItemVm { name: "Third tool".into(), tagline: "A third workspace".into(), summary: t("tools.status.scanning").into(), tone: Tone::Info },
            ToolCatalogItemVm { name: "Fourth tool".into(), tagline: "A fourth workspace".into(), summary: t("tools.status.failed").into(), tone: Tone::Warning },
        ]
    }

    #[test]
    fn tools_button_stays_between_settings_and_add_in_both_languages() {
        use claude_switch::i18n::Lang;
        for lang in [Lang::En, Lang::ZhCn] {
            i18n::with_lang(lang, || {
                for w in [1000.0f32, 1252.0, 1920.0] {
                    let vm = sample_main_vm();
                    let g = MainGeometry::new(w, 900.0, &vm, 0.0);
                    let title = t("main.title");
                    let min_x = g.wb_head.x + control::WORKBENCH_INSET + est_width(title, WORKBENCH_TITLE_PX);
                    assert!(g.settings_btn.x >= min_x, "{lang:?} {w}: settings follows title");
                    assert!((g.tools_btn.x - g.settings_btn.right() - space::S8).abs() < 0.01, "{lang:?} {w}: adjacent Tools");
                    assert!(g.tools_btn.right() + space::S8 <= g.add_btn.x + 0.01, "{lang:?} {w}: Tools clears Add provider");
                    assert_eq!(g.tools_btn.y, g.settings_btn.y);
                    assert_eq!(g.tools_btn.h, g.settings_btn.h);
                    assert_eq!(g.hit(g.tools_btn.cx(), g.tools_btn.cy(), &vm), Some(Hit::Tools));
                    assert_eq!(g.focus_rect(Focus::Tools, &vm), Some(g.tools_btn));
                }
            });
        }
    }

    #[test]
    fn tools_panel_states_fit_supported_windows_and_every_control_is_reachable() {
        use claude_switch::i18n::Lang;
        for lang in [Lang::En, Lang::ZhCn] {
            i18n::with_lang(lang, || {
                let installed = sample_tools_installed();
                let mut available = installed.clone();
                available.update = ToolsUpdateVm::Available { latest: "2.2.0".into() };
                let mut checking = installed.clone();
                checking.update = ToolsUpdateVm::Checking;
                let mut unknown = installed.clone();
                unknown.update = ToolsUpdateVm::Unknown { detail: t("tools.update.reason.network").into() };
                let mut fresh = installed.clone();
                fresh.just_installed = true;
                fresh.note = Some((t("tools.note.install_complete_path").into(), Tone::Success));
                let mut missing_path = installed.clone();
                missing_path.path_repair = true;
                missing_path.note = Some((t("tools.note.path_missing").into(), Tone::Warning));
                let mut long_path = installed.clone();
                long_path.binary_path = format!(r"C:\Users\测试用户\一个很长的目录名称\另一个用于验证换行与布局的目录\{}\node_modules\@anthropic-ai\claude-code\bin\claude.exe", "very-long-segment-".repeat(8));
                let mut multiple = installed.clone();
                multiple.note = Some((t("tools.note.multiple").into(), Tone::Info));

                let phases = vec![
                    ToolsPhase::Scanning,
                    ToolsPhase::Unsupported,
                    ToolsPhase::NotInstalled,
                    ToolsPhase::Installing,
                    ToolsPhase::Installed(installed.clone()),
                    ToolsPhase::Installed(available),
                    ToolsPhase::Installed(checking),
                    ToolsPhase::Installed(unknown),
                    ToolsPhase::Installed(fresh),
                    ToolsPhase::Installed(missing_path),
                    ToolsPhase::Installed(long_path),
                    ToolsPhase::Installed(multiple),
                    ToolsPhase::InstallFailed(ToolsFailureVm { message: t("tools.error.path_update").into(), binary_path: None, retryable: true }),
                    ToolsPhase::InstallFailed(ToolsFailureVm { message: t("tools.error.scan_failed").into(), binary_path: None, retryable: false }),
                    ToolsPhase::Broken(ToolsFailureVm { message: t("tools.error.broken").into(), binary_path: Some(r"C:\Users\alice\AppData\Roaming\npm\node_modules\@anthropic-ai\claude-code\bin\claude.exe".into()), retryable: false }),
                    ToolsPhase::Broken(ToolsFailureVm { message: t("tools.error.broken_native").into(), binary_path: Some(r"C:\Users\alice\.local\bin\claude.exe".into()), retryable: true }),
                ];
                for (w, h) in [(1000.0f32, 720.0f32), (1252.0, 920.0), (1920.0, 1040.0)] {
                    for phase in &phases {
                        let name = format!("{lang:?} {w}x{h} {phase:?}");
                        let mut vm = ToolsVm { phase: phase.clone(), ..Default::default() };
                        let g = tools_layout(w, h, &vm);
                        let p = g.panel;
                        assert!(p.x >= 0.0 && p.right() <= w + 0.01 && p.y >= 8.0 && p.bottom() <= h - 8.0 + 0.01, "{name}: panel {p:?}");
                        for r in [g.icon, g.close_btn, g.tile, g.status_pill, g.card] {
                            assert!(r.x >= p.x && r.right() <= p.right() + 0.01 && r.y >= p.y && r.bottom() <= p.bottom() + 0.01, "{name}: {r:?} outside {p:?}");
                        }
                        assert!(g.status_pill.x >= g.tile.right() + 14.0 + 80.0 + 12.0, "{name}: header labels need room beside the tile and status pill");
                        assert!(g.status_pill.right() <= g.card.right() - 24.0 + 0.01);
                        assert_eq!((p.w, p.h), (TOOLS_W, TOOLS_H), "{name}: single tool keeps one stable surface size");
                        assert!(g.rail_items.is_empty() && g.rail_title.is_none(), "{name}: rail stays hidden for one tool");
                        // Every content rectangle stays inside the workspace card, including
                        // wrapped notes, long paths and multi-line update explanations.
                        for r in [
                            g.body, g.detail, g.info_box, g.info_line1, g.info_line2,
                            g.version_label, g.version_value, g.source_label, g.path_label,
                            g.path_box, g.path_text, g.copy_btn, g.note,
                            g.update_sep, g.update_row, g.update_detail, g.refresh_btn,
                        ].into_iter().flatten() {
                            assert!(r.x >= g.card.x && r.right() <= g.card.right() + 0.01, "{name}: content {r:?} leaves card horizontally");
                            assert!(r.bottom() <= g.card.bottom() + 0.01, "{name}: content {r:?} spills past card bottom {:?}", g.card);
                            assert!(r.y >= g.card.y && r.bottom() <= g.card.bottom() + 0.01, "{name}: content {r:?} outside card vertically");
                        }
                        let targets = g.focus_targets(&vm);
                        let interactive = g.primary_btn.is_some() || g.secondary_btn.is_some() || g.done_btn.is_some() || matches!(phase, ToolsPhase::Installed(_));
                        assert_eq!(!targets.is_empty(), interactive, "{name}: interactive controls match focus targets");
                        for (hit, r) in &targets {
                            assert!(r.x >= p.x && r.right() <= p.right() + 0.01 && r.y > g.card.y && r.bottom() <= p.bottom() - 8.0, "{name}: {hit:?} {r:?} outside {p:?}");
                            let footer_action = matches!(hit, Hit::ToolsPrimary | Hit::ToolsDone);
                            assert!(!footer_action || r.y > g.card.bottom(), "{name}: footer action {hit:?} must sit below the card");
                            assert!(footer_action || r.bottom() <= g.card.bottom() + 0.01, "{name}: inline action {hit:?} must sit inside the card");
                            assert_eq!(g.hit(r.cx(), r.cy(), &vm), Some(*hit), "{name}: hit {hit:?}");
                        }
                        // Distinct targets never overlap, including the two footer actions.
                        for (i, (_, a)) in targets.iter().enumerate() {
                            for (_, b) in targets.iter().skip(i + 1) {
                                assert!(!(a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()), "{name}: overlapping {a:?} {b:?}");
                            }
                        }
                        if let Some(r) = g.copy_btn {
                            assert_eq!(g.hit(r.cx(), r.cy(), &vm), Some(Hit::ToolsCopyPath), "{name}: copy path");
                            assert!(r.right() <= g.path_box.unwrap().right(), "{name}: copy stays inside path box");
                        }
                        assert_eq!(g.hit(g.close_btn.cx(), g.close_btn.cy(), &vm), g.close_enabled.then_some(Hit::ToolsClose), "{name}: close state");
                        // A forced focus index beyond the live targets resolves through the shared clamp.
                        vm.focus = Some(usize::MAX);
                        assert_eq!(g.focused_hit(&vm), targets.last().map(|x| x.0), "{name}: focus resolves safely");
                        assert_eq!(g.hit(2.0, 2.0, &vm), None, "{name}: outside panel is not interactive");
                    }
                }
            });
        }
    }

    #[test]
    fn tools_installed_checking_disables_recheck_and_path_repair_swaps_the_footer() {
        let mut inst = sample_tools_installed();
        inst.update = ToolsUpdateVm::Checking;
        let mut vm = ToolsVm { phase: ToolsPhase::Installed(inst.clone()), ..Default::default() };
        let g = tools_layout(1252.0, 920.0, &vm);
        let refresh = g.refresh_btn.unwrap();
        assert!(!g.refresh_enabled);
        assert_eq!(g.hit(refresh.cx(), refresh.cy(), &vm), None);
        assert!(g.focus_targets(&vm).iter().all(|(h, _)| *h != Hit::ToolsRefresh));
        assert_eq!(g.focus_targets(&vm).iter().map(|x| x.0).collect::<Vec<_>>(), vec![Hit::ToolsCopyPath, Hit::ToolsDone]);
        assert!(g.primary_btn.is_none() && g.secondary_btn.is_none() && g.done_btn.is_some());

        inst.update = ToolsUpdateVm::Available { latest: "2.2.0".into() };
        let g = tools_layout(1252.0, 920.0, &ToolsVm { phase: ToolsPhase::Installed(inst.clone()), ..Default::default() });
        assert!(g.refresh_enabled && g.refresh_btn.is_some());
        assert_eq!(g.focus_targets(&ToolsVm { phase: ToolsPhase::Installed(inst.clone()), ..Default::default() }).iter().map(|x| x.0).collect::<Vec<_>>(), vec![Hit::ToolsCopyPath, Hit::ToolsRefresh, Hit::ToolsDone]);

        inst.path_repair = true;
        vm.phase = ToolsPhase::Installed(inst);
        let g = tools_layout(1252.0, 920.0, &vm);
        assert!(g.done_btn.is_none() && g.primary_btn.is_some() && g.secondary_btn.is_some());
        assert_eq!(g.focus_targets(&vm).iter().map(|x| x.0).collect::<Vec<_>>(), vec![Hit::ToolsCopyPath, Hit::ToolsRefresh, Hit::ToolsPrimary, Hit::ToolsDone]);
        let p = g.primary_btn.unwrap();
        let s = g.secondary_btn.unwrap();
        assert!(s.right() < p.x && p.right() <= g.panel.right() - 24.0);
        assert_eq!(g.hit(p.cx(), p.cy(), &vm), Some(Hit::ToolsPrimary));
        assert_eq!(g.hit(s.cx(), s.cy(), &vm), Some(Hit::ToolsDone));
    }

    #[test]
    fn tools_path_line_estimate_wraps_and_clamps_cleanly() {
        assert_eq!(tools_path_lines("", 120.0), 1);
        assert!(tools_path_lines(&"a".repeat(100), 120.0) > 3);
        assert!(tools_path_lines("中文目录".repeat(10).as_str(), 120.0) > 1);
        let vm = ToolsVm { phase: ToolsPhase::Installed(ToolsInstalledVm { binary_path: "x".repeat(600), ..sample_tools_installed() }), ..Default::default() };
        let g = tools_layout(1000.0, 720.0, &vm);
        assert_eq!(g.path_text.unwrap().h, TOOLS_PATH_MAX_LINES as f32 * 18.0);
        // Breaks land after folder separators instead of inside a folder or package name.
        let npm = r"C:\Users\Administrator\AppData\Roaming\npm\node_modules\@anthropic-ai\claude-code\bin\claude.exe";
        for width in [426.0f32, 568.0] {
            let lines = tools_path_wrap(npm, width);
            assert_eq!(lines.len(), 2, "{width}: {lines:?}");
            assert_eq!(lines.concat(), npm, "wrapping never drops or adds path characters");
            assert!(lines[0].ends_with('\\'), "{width}: first line ends at a folder boundary: {lines:?}");
            assert!(lines[1].starts_with("claude-code\\") || lines[1].starts_with("@anthropic-ai\\"), "{width}: package name stays intact: {lines:?}");
            assert!(lines.iter().all(|line| line.chars().map(tools_path_char_width).sum::<f32>() <= width + 0.01));
            assert!(lines[1].ends_with("\\bin\\claude.exe"));
        }
        // An unbroken segment wider than the column still falls back to character wrapping.
        let long = format!("C:\\tools\\{}\\claude.exe", "very-long-segment-".repeat(8));
        let lines = tools_path_wrap(&long, 180.0);
        assert!(lines.len() > 3 && lines.concat() == long);
        assert!(lines.iter().all(|line| line.chars().map(tools_path_char_width).sum::<f32>() <= 180.01));
        assert_eq!(tools_path_lines(&long, 180.0), tools_path_wrap(&long, 180.0).len());
    }

    #[test]
    fn tools_single_tool_uses_full_width_and_keeps_version_and_source_on_one_row() {
        use claude_switch::i18n::Lang;
        for lang in [Lang::En, Lang::ZhCn] {
            i18n::with_lang(lang, || {
                let vm = ToolsVm {
                    catalog: vec![ToolCatalogItemVm {
                        name: t("tools.name").into(),
                        tagline: t("tools.tagline").into(),
                        summary: t("tools.item.installed").replace("{version}", "2.1.353"),
                        tone: Tone::Success,
                    }],
                    phase: ToolsPhase::Installed(sample_tools_installed()),
                    ..Default::default()
                };
                for (w, h) in [(1000.0f32, 720.0f32), (1252.0, 920.0), (1920.0, 1040.0)] {
                    let g = tools_layout(w, h, &vm);
                    assert_eq!((g.panel.w, g.panel.h), (TOOLS_W, TOOLS_H), "{lang:?} {w}: expanded stable surface");
                    assert_eq!(g.rail_items.len(), 0, "one tool hides the rail");
                    assert_eq!(g.rail_title, None);
                    assert_eq!(g.card.x, g.panel.x + 24.0, "single workspace starts at the left inset");
                    assert!((g.card.right() - (g.panel.right() - 24.0)).abs() < 0.01);
                    let label = g.version_label.unwrap();
                    let value = g.version_value.unwrap();
                    let source = g.source_label.unwrap();
                    assert!(label.x >= g.card.x + 23.99 && label.right() < value.x, "{lang:?} {w}: label precedes version");
                    assert!((value.x - label.right() - 12.0).abs() < 0.01, "{lang:?} {w}: fixed breathing room after the label");
                    assert!(value.right() + 16.0 <= source.x + 0.01, "{lang:?} {w}: version and source never collide");
                    assert!((source.right() - (g.card.right() - 24.0)).abs() < 1.0, "{lang:?} {w}: source hugs the right content edge");
                    assert_eq!(label.y, value.y);
                    assert_eq!(value.y, source.y);
                    assert_eq!((label.h, value.h, source.h), (30.0, 30.0, 30.0));
                    // The two-line source still fits beside the version in both shipped languages.
                    assert!(source.w >= est_width(&tf("tools.source_label", &[("source", &t("tools.source.native"))]), 12.0));
                    assert!(g.divider_y > g.tile.bottom() + 20.0, "roomy header keeps a clear gap above the divider");
                }
            });
        }
        i18n::with_lang(Lang::ZhCn, || assert_eq!(t("tools.name"), "Claude Code 安装器"));
        i18n::with_lang(Lang::En, || assert_eq!(t("tools.name"), "Claude Code Installer"));
    }

    #[test]
    fn tools_catalog_rail_stacks_cards_beside_the_workspace_and_stays_reachable() {
        use claude_switch::i18n::Lang;
        for lang in [Lang::En, Lang::ZhCn] {
            i18n::with_lang(lang, || {
                let catalog = sample_tools_catalog();
                let mut vm = ToolsVm {
                    catalog: catalog.clone(),
                    selected: 1,
                    phase: ToolsPhase::Installed(sample_tools_installed()),
                    ..Default::default()
                };
                assert_eq!(vm.active_tool().map(|t| t.name.as_str()), Some("Second tool"));
                vm.selected = usize::MAX;
                assert_eq!(vm.active_index(), catalog.len() - 1, "stale selection clamps to the last registered tool");
                assert_eq!(vm.active_tool().map(|t| t.name.as_str()), Some("Fourth tool"));
                vm.selected = 1;
                for (w, h) in [(1000.0f32, 720.0f32), (1252.0, 920.0), (1920.0, 1040.0)] {
                    let g = tools_layout(w, h, &vm);
                    assert_eq!((g.panel.w, g.panel.h), (TOOLS_CATALOG_W, TOOLS_H), "{lang:?} {w}: catalog surface");
                    assert!(g.panel.x >= 0.0 && g.panel.right() <= w + 0.01);
                    let title = g.rail_title.expect("catalog shows the rail heading");
                    assert_eq!(g.rail_items.len(), catalog.len(), "every registered tool gets a card while it fits");
                    assert!(title.y >= g.card.y && title.bottom() <= g.rail_items[0].y, "heading sits above the first card");
                    for (i, r) in g.rail_items.iter().enumerate() {
                        assert_eq!((r.x, r.w, r.h), (g.panel.x + 24.0, TOOLS_RAIL_W, TOOLS_RAIL_ITEM_H));
                        assert!(r.y >= g.card.y && r.bottom() <= g.card.bottom() + 0.01, "rail card {i} stays inside the body");
                        if i > 0 {
                            assert!((r.y - g.rail_items[i - 1].bottom() - TOOLS_RAIL_ITEM_GAP).abs() < 0.01, "cards stack downward with a fixed gap");
                        }
                        assert_eq!(g.hit(r.cx(), r.cy(), &vm), Some(Hit::ToolsItem(i)), "card {i} is clickable");
                        assert_eq!(g.hit(r.x + 2.0, r.y + 2.0, &vm), Some(Hit::ToolsItem(i)), "whole card is the target");
                    }
                    assert!((g.card.x - g.rail_items[0].right() - TOOLS_RAIL_GAP).abs() < 0.01, "workspace clears the rail by one gap");
                    assert!((g.card.right() - (g.panel.right() - 24.0)).abs() < 0.01);
                    assert!(g.hit(g.rail_items[0].x - 4.0, g.rail_items[0].cy(), &vm).is_none(), "outside the rail cards is inert");
                    let targets = g.focus_targets(&vm);
                    let hits: Vec<Hit> = targets.iter().map(|x| x.0).collect();
                    let mut expected: Vec<Hit> = (0..catalog.len()).map(Hit::ToolsItem).collect();
                    expected.extend([Hit::ToolsCopyPath, Hit::ToolsRefresh, Hit::ToolsDone]);
                    assert_eq!(hits, expected, "rail cards lead keyboard focus, then workspace controls");
                    for (i, (hit, r)) in targets.iter().take(catalog.len()).enumerate() {
                        assert_eq!(hit, &Hit::ToolsItem(i));
                        assert_eq!(g.hit(r.cx(), r.cy(), &vm), Some(Hit::ToolsItem(i)));
                    }
                    // Not one rail card overlaps another or the detail card.
                    for (i, a) in g.rail_items.iter().enumerate() {
                        for b in g.rail_items.iter().skip(i + 1).chain(std::iter::once(&g.card)) {
                            assert!(!(a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()), "{lang:?} {w}: overlap {a:?} {b:?}");
                        }
                    }
                }
            });
        }
    }

    #[test]
    fn tools_catalog_summary_and_tone_track_the_detail_phase() {
        use claude_switch::i18n::Lang;
        i18n::with_lang(Lang::ZhCn, || {
            let installed = ToolsPhase::Installed(sample_tools_installed());
            assert_eq!(tools_summary_label(&installed), "已安装 · 2.1.353");
            assert_eq!(tools_phase_tone(&installed), Tone::Success);
            let mut unversioned = sample_tools_installed();
            unversioned.version.clear();
            let unversioned = ToolsPhase::Installed(unversioned);
            assert_eq!(tools_summary_label(&unversioned), t("tools.status.installed"));
            assert_eq!(tools_summary_label(&ToolsPhase::NotInstalled), t("tools.status.not_installed"));
            assert_eq!(tools_summary_label(&ToolsPhase::Scanning), t("tools.status.scanning"));
            for (phase, tone) in [
                (ToolsPhase::Scanning, Tone::Info),
                (ToolsPhase::Installing, Tone::Info),
                (ToolsPhase::Installed(sample_tools_installed()), Tone::Success),
                (ToolsPhase::NotInstalled, Tone::Neutral),
                (ToolsPhase::Unsupported, Tone::Neutral),
                (ToolsPhase::InstallFailed(ToolsFailureVm::default()), Tone::Warning),
                (ToolsPhase::Broken(ToolsFailureVm::default()), Tone::Warning),
            ] {
                assert_eq!(tools_phase_tone(&phase), tone);
            }
        });
        i18n::with_lang(Lang::En, || {
            assert_eq!(tools_summary_label(&ToolsPhase::Installed(sample_tools_installed())), "Installed · 2.1.353");
        });
    }

    #[test]
    fn hero_copy_buttons_stay_fixed_right_and_long_values_only_shrink_the_value_column() {
        for (w, h) in [(990.0f32, 720.0f32), (1000.0, 720.0), (1252.0, 920.0), (1920.0, 1040.0)] {
            let mut vm = sample_main_vm();
            vm.hero.can_copy_base = true;
            vm.hero.can_copy_key = true;
            vm.hero.base_url = format!("https://api.example.test/{}", "very-long-path-segment/".repeat(30));
            vm.hero.auth_text = format!("sk-ant-{}", "x".repeat(400));
            let g = MainGeometry::new(w, h, &vm, 0.0);
            assert_eq!(g.hero_copy_base.right(), g.hero_details.right());
            assert_eq!(g.hero_copy_auth.right(), g.hero_details.right());
            assert!((g.hero_copy_base.x - g.hero_copy_auth.x).abs() < 0.01);
            assert!(g.hero_copy_base.w >= 62.0 && (g.hero_copy_base.w - g.hero_copy_auth.w).abs() < 0.01);
            assert!(g.hero_base_value.x > g.hero_details.x && g.hero_auth_value.x == g.hero_base_value.x);
            assert!(g.hero_base_value.right() + HERO_DETAIL_GAP <= g.hero_copy_base.x + 0.01);
            assert!(g.hero_auth_value.right() + HERO_DETAIL_GAP <= g.hero_copy_auth.x + 0.01);
            assert!(g.hero_copy_base.bottom() <= g.hero.bottom() && g.hero_copy_auth.bottom() <= g.hero.bottom());
            assert_eq!(g.hit(g.hero_copy_base.cx(), g.hero_copy_base.cy(), &vm), Some(Hit::CopyBaseUrl));
            assert_eq!(g.hit(g.hero_copy_auth.cx(), g.hero_copy_auth.cy(), &vm), Some(Hit::CopyAuthKey));
            vm.hero.can_copy_base = false;
            vm.hero.can_copy_key = false;
            assert_eq!(g.hit(g.hero_copy_base.cx(), g.hero_copy_base.cy(), &vm), None);
            assert_eq!(g.hit(g.hero_copy_auth.cx(), g.hero_copy_auth.cy(), &vm), None);
        }
    }

    #[test]
    fn context_menu_and_raw_result_stay_inside_live_client_bounds() {
        for (ax, ay) in [(0.0, 0.0), (1250.0, 918.0), (600.0, 500.0)] {
            let g = context_menu_layout(ax, ay, 1252.0, 920.0, t("menu.test_model"));
            assert!(g.panel.x >= 8.0 && g.panel.y >= 8.0 && g.panel.right() <= 1252.0 - 8.0 + 0.01 && g.panel.bottom() <= 920.0 - 8.0 + 0.01);
            assert!(g.item.x > g.panel.x && g.item.right() < g.panel.right());
            assert!(g.item.w >= est_width(t("menu.test_model"), 13.0) + 36.0);
        }
        let raw = format!("{{\"type\":\"error\",\"error\":{{\"message\":\"{}\"}}}}\n{}", "detail ".repeat(250), "line\n".repeat(120));
        let mut vm = TestResultVm { provider: "Fake Provider".into(), model: "fake-model".into(), tone: Tone::Error, status_line: "HTTP 401 · 73 ms".into(), diagnostic: "auth failed".into(), raw: Some(raw.clone()), raw_truncated: true, ..Default::default() };
        for (w, h) in [(1000.0f32, 720.0f32), (1252.0, 920.0), (1920.0, 1040.0)] {
            let g = test_result_layout(w, h, &vm, 1.0e9);
            assert!(g.panel.x >= 0.0 && g.panel.right() <= w && g.panel.y >= 8.0 && g.panel.bottom() <= h);
            assert!(g.raw_view.bottom() <= g.trunc_note_y && g.trunc_note_y <= g.button.y);
            assert!(g.raw_max_scroll > 0.0 && (g.scroll - g.raw_max_scroll).abs() < 0.01);
            let top = test_result_layout(w, h, &vm, -50.0);
            assert_eq!(top.scroll, 0.0);
            assert_eq!(vm.raw.as_deref(), Some(raw.as_str()), "layout never rewrites the captured body");
        }
        vm.raw = None;
        vm.raw_truncated = false;
        vm.running = true;
        let running = test_result_layout(1000.0, 720.0, &vm, 0.0);
        assert_eq!(running.raw_max_scroll, 0.0);
        assert!(running.button.bottom() <= running.panel.bottom());
    }

    #[test]
    fn catalog_groups_namespaces_and_known_families_without_splitting_unknown_ids() {
        assert_eq!(catalog_group_for("anthropic/claude-sonnet-4"), "anthropic");
        assert_eq!(catalog_group_for("Qwen/Qwen3-32B"), "Qwen");
        assert_eq!(catalog_group_for("claude-opus-4-1"), "Claude");
        assert_eq!(catalog_group_for("gpt-4o-mini"), "GPT");
        assert_eq!(catalog_group_for("o3-mini"), "OpenAI o-series");
        assert_eq!(catalog_group_for("deepseek-r1-distill"), "DeepSeek");
        assert_eq!(catalog_group_for("gemini-2.5-flash"), "Gemini");
        assert_eq!(catalog_group_for("qwen3-coder-plus"), "Qwen");
        assert_eq!(catalog_group_for("qwen-max-latest"), "Qwen");
        assert_eq!(catalog_group_for("phi4-reasoning"), "Phi");
        let other = t("catalog.group.other");
        assert_eq!(catalog_group_for("mystery-model-42"), other);
        assert_eq!(catalog_group_for("another-opaque-id"), other);
        assert_eq!(catalog_group_for("yield-model"), other, "letters after a family name are not a version boundary");
        assert_eq!(catalog_group_for("qwenizer-custom"), other);
    }

    #[test]
    fn catalog_layout_keeps_rows_hit_targets_scroll_and_collapse_consistent() {
        let models: Vec<CatalogModelVm> = (0..40).map(|i| CatalogModelVm { id: format!("claude-test-model-{i:02}"), checked: i % 2 == 0 }).collect();
        let mut vm = CatalogVm {
            groups: vec![
                CatalogGroupVm { name: "Claude".into(), models, collapsed: false },
                CatalogGroupVm { name: "GPT".into(), models: vec![CatalogModelVm { id: "gpt-test".into(), checked: true }], collapsed: false },
            ],
            selected: 21, total: 41, query: String::new(), text_mode: false, search_focused: true, scroll: 0.0, enabled: true,
        };
        let area = Rect::new(224.0, 300.0, 700.0, 220.0);
        let g = catalog_layout(area, &vm);
        assert_eq!(g.rows.len(), 2 + 40 + 1);
        assert!(g.max_scroll > 0.0 && g.thumb.is_some());
        assert_eq!(g.hit(g.search.cx(), g.search.cy(), true), Some(Hit::CatalogSearch));
        assert_eq!(g.hit(g.rows[0].rect.cx(), g.rows[0].rect.cy(), true), Some(Hit::CatalogItem(0)));
        assert_eq!(g.hit(g.rows[1].rect.cx(), g.rows[1].rect.cy(), true), Some(Hit::CatalogItem(1)));
        assert_eq!(g.rows[0].kind, CatalogRowKind::Group { group: 0, collapsed: false });
        assert_eq!(g.hit(g.rows[1].rect.cx(), g.rows[1].rect.cy(), false), None, "disabled catalogs do not hit");
        // A large scroll is clamped; the final model row becomes reachable inside the viewport.
        vm.scroll = 1.0e9;
        let bottom = catalog_layout(area, &vm);
        assert!((bottom.scroll - bottom.max_scroll).abs() < 0.01);
        let last = bottom.rows.last().unwrap();
        assert!(last.rect.bottom() <= bottom.viewport.bottom() + 0.01 && last.rect.bottom() > bottom.viewport.bottom() - CATALOG_MODEL_H, "last={:?} viewport={:?} scroll={} max={} content={}", last.rect, bottom.viewport, bottom.scroll, bottom.max_scroll, bottom.content_h);
        assert_eq!(bottom.hit(last.rect.cx(), last.rect.bottom() - 2.0, true), Some(Hit::CatalogItem(bottom.rows.len() - 1)));
        // Collapse hides child rows but keeps the group header and its count row hittable.
        vm.scroll = 0.0;
        vm.groups[0].collapsed = true;
        let collapsed = catalog_layout(area, &vm);
        assert_eq!(collapsed.rows.len(), 3);
        assert_eq!(collapsed.rows[0].kind, CatalogRowKind::Group { group: 0, collapsed: true });
        assert!(collapsed.max_scroll == 0.0 || collapsed.max_scroll < g.max_scroll);
        // Query mode exposes a clear control which wins the hit test over the field underneath.
        vm.query = "gpt".into();
        let q = catalog_layout(area, &vm);
        let clear = q.clear.expect("non-empty query shows clear button");
        assert!(q.search.contains(clear.x, clear.y));
        assert_eq!(q.hit(clear.cx(), clear.cy(), true), Some(Hit::CatalogClear));
        assert_eq!(q.hit(q.search.x + 5.0, q.search.cy(), true), Some(Hit::CatalogSearch));

        // Editor places the action row below a full-width catalog at dense and regular sizes.
        let evm = sample_editor_vm();
        let eg = EditorGeometry::new(1000.0, 720.0, &evm, 0.0);
        assert!(eg.models.w > eg.fetch_btn.w + 3.0, "catalog uses the full width, not the old narrow textarea");
        assert!(eg.fetch_btn.y >= eg.models.bottom() && (eg.fetch_aside.w - eg.models.w).abs() < 0.01);
    }

    #[test]
    fn settings_update_button_reserves_the_wider_idle_or_busy_label() {
        use crate::ui::paint::{Canvas, Family, Font, Weight};
        use claude_switch::i18n::Lang;
        for lang in [Lang::En, Lang::ZhCn] {
            i18n::with_lang(lang, || {
                for (w, h) in [(1000.0, 720.0), (1252.0, 920.0), (1920.0, 1040.0)] {
                    let g = settings_layout(w, h, true);
                    for scale in [1.0f32, 1.25, 1.5, 1.75, 2.0] {
                        let mut c = Canvas::new(64, 64, scale);
                        let f = Font::new(Family::Body, 14.0, Weight::Medium);
                        for key in ["settings.check_updates", "settings.checking_updates"] {
                            let tw = c.text_width(t(key), f) as f32;
                            // Refresh icon 18 + gap 8 + symmetric 15px minimum side insets at 2x.
                            let needed = 18.0 + 8.0 + tw + 30.0;
                            assert!(g.update_btn.w + 0.01 >= needed, "{lang:?} {w}x{h} scale {scale}: button {} too narrow for {key} (text {tw}, needs {needed})", g.update_btn.w);
                            assert!(g.update_btn.right() <= g.panel.right() - space::S24 + 0.01, "update button must stay inside the dialog");
                        }
                    }
                }
            });
        }
    }

    fn catalog_editor_vm(selected: usize, total: usize, text_mode: bool, enabled: bool) -> EditorVm {
        EditorVm {
            fetch_label: t("editor.fetch_models").into(),
            fetch_status: "Fetched 9 models across 1 page (HTTP 200).".into(),
            fetch_tone: Tone::Success,
            enabled: EnabledVm::all_enabled(),
            catalog: Some(CatalogVm {
                groups: vec![CatalogGroupVm {
                    name: "Qwen".into(),
                    models: (0..total).map(|i| CatalogModelVm { id: format!("qwen-test-{i:03}"), checked: i < selected }).collect(),
                    collapsed: false,
                }],
                selected,
                total,
                text_mode,
                enabled,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn deselect_all_sits_between_fetch_and_edit_as_text_and_is_disabled_when_empty() {
        use claude_switch::i18n::Lang;
        for lang in [Lang::En, Lang::ZhCn] {
            i18n::with_lang(lang, || {
                for (w, h) in [(1000.0, 720.0), (1252.0, 920.0), (1920.0, 1040.0)] {
                    let mut vm = catalog_editor_vm(3, 9, false, true);
                    let g = EditorGeometry::new(w, h, &vm, 0.0);
                    let deselect = g.catalog_deselect_btn.expect("deselect control in structured mode");
                    let toggle = g.catalog_toggle_btn.expect("edit-as-text control");
                    assert!(g.fetch_btn.right() <= deselect.x, "{lang:?} {w}x{h}");
                    assert!(deselect.right() <= toggle.x, "{lang:?} {w}x{h}: deselect must be left of Edit as text");
                    assert!((deselect.h - toggle.h).abs() < 0.01 && (deselect.y - toggle.y).abs() < 0.01);
                    assert_eq!(g.hit(deselect.cx(), deselect.cy(), &vm), Some(Hit::CatalogDeselectAll));
                    assert_eq!(g.hit(toggle.cx(), toggle.cy(), &vm), Some(Hit::CatalogToggleText));
                    let sr = g.fetch_status.expect("successful fetch shows its status");
                    assert!(deselect.right() <= sr.x + 0.01 && sr.right() <= g.fetch_aside.right() + 0.01);
                    assert_eq!(g.focus_rect(Focus::CatalogDeselectAll), Some(deselect));
                    // Empty selection: still visibly present, but neither hover-hit nor actionable.
                    vm.catalog.as_mut().unwrap().selected = 0;
                    let g0 = EditorGeometry::new(w, h, &vm, 0.0);
                    assert_eq!(g0.catalog_deselect_btn, Some(deselect));
                    assert_eq!(g0.hit(deselect.cx(), deselect.cy(), &vm), None);
                    // Busy/fetching catalogs lock the control too.
                    let vm_busy = catalog_editor_vm(3, 9, false, false);
                    assert_eq!(g.hit(deselect.cx(), deselect.cy(), &vm_busy), None);
                    // Text mode uses the native multiline editor: no deselect button or gap.
                    vm.catalog.as_mut().unwrap().selected = 3;
                    vm.catalog.as_mut().unwrap().text_mode = true;
                    let gt = EditorGeometry::new(w, h, &vm, 0.0);
                    assert_eq!(gt.catalog_deselect_btn, None);
                    assert!((gt.catalog_toggle_btn.unwrap().x - deselect.x).abs() < 0.01, "Back to list takes the freed slot");
                    assert_ne!(gt.hit(deselect.cx(), deselect.cy(), &vm), Some(Hit::CatalogDeselectAll));
                }
            });
        }
    }

}
