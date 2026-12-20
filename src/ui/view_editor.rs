//! 编辑页（「编辑供应商：…」/「新增供应商」）绘制。
//!
//! 契约：
//! - 只画编辑页自身：整窗奶油底与暖色晕光、卡片（含 hero / eyebrow / 标题）、三节表单的编号标题轨、
//!   输入框底与焦点环、label / hint、认证下拉框外观、复制按钮、模型目录 aside、footer 的错误 /
//!   说明 / 取消 / 保存按钮。解释性段落由标签和页脚单一来源承担，不在 hero/轨道里重复绘制。不调用 `clear` / `present`，不画 topbar / toast / modal
//!   （由控制器与 overlay 叠加），也不画浏览器式滚动条（原生桌面窗口，滚动由滚轮与
//!   PageUp/PageDown/Home/End 驱动）。
//! - 5 个原生 EDIT 子窗口（name / url / models_url / key / models）由控制器按 `EditorGeometry`
//!   叠加在本文件画好的圆角底与边框之上；本文件绝不绘制输入框内部的文本、占位符或光标。
//! - 所有矩形来自 `EditorGeometry`（已含滚动位移），业务文案来自 `EditorVm`；只有设计稿里的
//!   固定界面文案（字段标签、section 描述、按钮文字等）作为常量写在这里。

// 与 view_common.rs 一致：本模块的入口由控制器按页调用，单独编译或控制器尚未接线时
// 不把「未使用」当作本文件的缺陷（接线后这些条目都会被 paint_editor 使用）。
#![allow(dead_code)]

use super::icons::{self, Icon};
use super::paint::{Canvas, Family, Font, HAlign, VAlign, Weight};
use super::theme::*;
use super::view::*;
use super::view_common::*;
use claude_switch::i18n::{t, tf};

/// 输入框（原生 EDIT 下方）的填充色：`color-mix(in oklab, var(--bg) 48%, var(--surface))`。
/// 控制器在 `WM_CTLCOLOREDIT` 返回的底色必须与它一致（约 `#FDF9F3`）。
pub const INPUT_BG: u32 = mix(BG, SURFACE, 122);
/// 输入框外框圆角（逻辑 px）。painter 把圆角底和描边都画在 `g.name` 等矩形**内侧**：
/// 普通态 1px `BORDER`，聚焦态 1.5px `ACCENT` + 外扩 3px 的 3.5px 半透明光晕。
/// 因此原生 EDIT 应相对 `g.*` 矩形内缩定位（设计稿：单行 `.input { padding: 0 14px }`，
/// 多行 `.textarea { padding: 11px 14px }`，另加 1px 边框即文字起点相对外框 15px）。
pub const INPUT_RADIUS: f32 = 13.0;

const SECTION_NUMS: [&str; 3] = ["01", "02", "03"];
const SECTION_TITLE_KEYS: [&str; 3] = [
    "editor.section1.title",
    "editor.section2.title",
    "editor.section3.title",
];
const CARD_RADIUS: f32 = 24.0;

#[inline]
fn body(size: f32, weight: Weight) -> Font {
    Font::new(Family::Body, size, weight)
}

#[inline]
fn mono(size: f32, weight: Weight) -> Font {
    Font::new(Family::Mono, size, weight)
}

/// 在给定的矩形高度内最多能完整放下多少行（至少 1 行；高度不足一行时为 0）。
/// 0.5px 容差用于吸收 `lines * line_height` 的浮点误差，避免几何刚好按 N 行预留时
/// 被算成 N-1 行而误加省略号。
fn max_lines_for_height(height: f32, line_height: f32) -> usize {
    if !(height > 0.0) || !(line_height > 0.0) || !height.is_finite() || !line_height.is_finite() {
        return 0;
    }
    (((height + 0.5) / line_height).floor().max(0.0)) as usize
}

// ---------------------------------------------------------------------------
// 入口
// ---------------------------------------------------------------------------

/// 绘制整个编辑页。画布逻辑尺寸应为 `(g.width, g.height)`；所有坐标来自 `g`（已含滚动）。
pub fn paint_editor(c: &mut Canvas, vm: &EditorVm, g: &EditorGeometry) {
    if g.width <= 0.0 || g.height <= 0.0 {
        return;
    }

    // ---- A. 整窗页面底：奶油底 + 顶部的暖色径向晕光（铺满整个客户区，而不只是卡片） ----
    paint_page_wash(c, g.width, g.height);

    let card = g.card;
    if card.w <= 0.0 || card.h <= 0.0 {
        return;
    }

    // ---- 卡片投影（必须在圆角裁剪之前，且位于卡片下方） ----
    paint_card_shadow(c, card);

    // ---- 卡片本体：之后的一切内容都被裁剪在 24px 圆角内 ----
    c.push_round_clip(card, CARD_RADIUS);
    c.fill_round_rect(card, CARD_RADIUS, SURFACE);

    // ---- Hero ----
    draw_hero_backdrop(c, g.hero, 0.0, true);
    paint_hero_copy(c, vm, g);
    paint_template_trigger(c, vm, g);

    // ---- 表单主体 ----
    // 分隔线横跨表单内容宽：从首节左列起点到字段区右缘（全部由几何 rect 推导，
    // 不再假设卡片宽度或左右留白是某个固定值）。
    let inner_x = g.s1_head.x;
    let inner_w = (g.s1_fields.right() - inner_x).max(0.0);
    if inner_w > 0.0 {
        // CSS：.form-section { border-top: 1px solid var(--border-soft) }，首节无顶边。
        // 宽度为 body 内容宽（head + gap + fields），1px 实心条保证像素对齐。
        c.fill_rect(Rect::new(inner_x, g.sec2.y, inner_w, 1.0), BORDER_SOFT);
        c.fill_rect(Rect::new(inner_x, g.sec3.y, inner_w, 1.0), BORDER_SOFT);
    }
    draw_section_head(c, g.s1_head, 0);
    draw_section_head(c, g.s2_head, 1);
    draw_section_head(c, g.s3_head, 2);

    paint_fields(c, vm, g);
    paint_catalog(c, vm, g);
    paint_models_aside(c, vm, g);

    // ---- Footer ----
    paint_footer(c, vm, g);

    // 卡片 1px 描边（CSS .editor-card border: 1px solid var(--border-soft)）压在最上层，
    // 在圆角裁剪内恰好贴合外轮廓。
    c.stroke_round_rect(card, CARD_RADIUS, BORDER_SOFT, 1.0);
    c.pop_clip();
}

// ---------------------------------------------------------------------------
// 页面底与卡片外壳
// ---------------------------------------------------------------------------

/// 设计稿 `body` 的背景：`radial-gradient(1000px 460px at 84% -160px,
/// color-mix(in oklab, var(--surface-warm) 72%, transparent), transparent 68%), var(--bg)`。
/// 先铺满整个窗口（宽 × 高）的奶油底，再由外向内叠加 36 层同心椭圆（每层固定 alpha），
/// 累计透明度在中心处约为 0.72。晕光中心随窗口宽度移动，卡片左右与顶栏外的区域也会着色。
fn paint_page_wash(c: &mut Canvas, width: f32, height: f32) {
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    // 外壳已贴入霜面时保留它，只叠半透明暖晕；独立绘制/无外壳回退才铺不透明奶油底。
    if !c.has_base() {
        c.fill_rect(Rect::new(0.0, 0.0, width, height), BG);
    }
    const STEPS: usize = 24;
    const FADE_END: f32 = 0.68;
    const SEGMENTS: usize = 40;
    let cx = width * 0.84;
    let cy = -160.0f32;
    let rx = 1000.0f32;
    let ry = 460.0f32;
    // 1 - (1 - a)^STEPS = 0.72
    let step_alpha = 1.0 - (1.0f32 - 0.72).powf(1.0 / STEPS as f32);
    let a = (step_alpha * 255.0).round().clamp(1.0, 255.0) as u8;
    let col = argb(a, SURFACE_WARM);
    let mut pts: Vec<(f32, f32)> = Vec::with_capacity(SEGMENTS);
    for k in 0..STEPS {
        // 从最外层（68% 半径）向中心画。
        let t = FADE_END * (STEPS - k) as f32 / STEPS as f32;
        let ex = rx * t;
        let ey = ry * t;
        pts.clear();
        for j in 0..SEGMENTS {
            let ang = j as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
            pts.push((cx + ex * ang.cos(), cy + ey * ang.sin()));
        }
        c.fill_polygon(&pts, col);
    }
}

/// 卡片投影：`box-shadow: 0 26px 60px -42px color-mix(in srgb, var(--fg) 36%, transparent)`。
/// 用三层向下偏移、逐层收窄的半透明 FG 圆角矩形近似这枚大而柔和的暖色阴影。
fn paint_card_shadow(c: &mut Canvas, card: Rect) {
    if card.w <= 0.0 || card.h <= 0.0 {
        return;
    }
    // 与主界面相同：阴影只在卡片底边下方可见，只绘制底边附近的圆角窄带。
    for &(dy, inset, alpha) in &[(8.0f32, 3.0f32, 10u8), (16.0, 6.0, 9), (24.0, 10.0, 8)] {
        let w = card.w - inset * 2.0;
        if w <= 0.0 {
            continue;
        }
        let rad = (CARD_RADIUS - inset * 0.5).max(6.0).min(w * 0.5 - 0.01).max(0.0);
        let bottom = card.bottom() + dy;
        // 保留旧窄带的实际可见半径 min(rad,(rad+dy)/2)；带高取 2E·r（+极小余量吸收 f32 舍入），
        // 使底缘与卡片本体同为连续曲率圆角。多出的高度位于卡片下方、不可见。
        let visible_r = rad.min((rad + dy) * 0.5).min(w * 0.5);
        let band_h = (2.0 * super::paint::continuous_corner_reach(visible_r) + 0.01).max(1.0);
        c.fill_round_rect(
            Rect::new(card.x + inset, bottom - band_h, w, band_h),
            visible_r,
            argb(alpha, FG),
        );
    }
}

// ---------------------------------------------------------------------------
// Hero 文字
// ---------------------------------------------------------------------------

fn paint_hero_copy(c: &mut Canvas, vm: &EditorVm, g: &EditorGeometry) {
    let hero = g.hero;
    let pad_x = EDITOR_HERO_PAD_X.max(0.0);
    if hero.w <= pad_x * 2.0 || hero.h <= 0.0 {
        return;
    }
    let x = hero.x + pad_x;
    let w = hero.w - pad_x * 2.0;
    let row_top = g.eyebrow_y;
    let row_h = 17.5f32; // 12.5px * 1.4
    let mid = row_top + row_h / 2.0;

    // eyebrow 前置短横线：18×1.5，圆角 2，rgba(surface, .58)。
    c.fill_round_rect(
        Rect::new(x, mid - 0.75, 18.0, 1.5),
        2.0,
        on_dark(148),
    );

    // eyebrow 文案：12.5px Semibold，行高 1.4，字距 .1em，surface 88%。
    let eb_font = body(11.5, Weight::Medium);
    let eb_track = 12.5 * 0.1;
    let eb_x = x + 18.0 + 10.0;
    let eb_lh = c.line_height(eb_font);
    let eb_y = row_top + (row_h - eb_lh) / 2.0;
    let eb_w = c.tracked_text(t("editor.eyebrow"), eb_x, eb_y, eb_font, on_dark(224), eb_track);

    // readonly-pill「资料编辑」：透明底、1px surface 24% 边、padding 2px 9px、全圆角、
    // 11px Medium / 行高 1.5 / 字距 .08em / surface 80%。与 eyebrow 文案间距 10 + 2(margin-left)。
    let pill_font = body(11.0, Weight::Medium);
    let pill_track = 11.0 * 0.08;
    let pill_tw = tracked_width(c, t("editor.eyebrow_pill"), pill_font, pill_track);
    let pill_line_h = 11.0 * 1.5;
    let pill_w = pill_tw + 9.0 * 2.0 + 1.0 * 2.0;
    let pill_h = pill_line_h + 2.0 * 2.0 + 1.0 * 2.0;
    let pill_x = eb_x + eb_w + 10.0 + 2.0;
    let pill_y = mid - pill_h / 2.0;
    let pill = Rect::new(pill_x, pill_y, pill_w, pill_h);
    let pill_r = pill_h / 2.0;
    c.stroke_round_rect(pill, pill_r, on_dark(61), 1.0);
    let pill_lh = c.line_height(pill_font);
    let pill_ty = pill_y + 1.0 + 2.0 + (pill_line_h - pill_lh) / 2.0;
    c.tracked_text(
        t("editor.eyebrow_pill"),
        pill_x + 1.0 + 9.0,
        pill_ty,
        pill_font,
        on_dark(204),
        pill_track,
    );

    // 标题：vm.title（「编辑供应商：xxx」或「新增供应商」），Bold，行高 1.27。
    let title_font = body(g.title_font, Weight::Semibold);
    let title_lh = g.title_font * 1.27;
    // 标题可用高度到 hero 底部为止；换行超过几何预留时以省略号收尾。
    // 存储范围由页脚在 Save 旁说明一次，hero 不再重复引导语。
    let title_lines = max_lines_for_height(hero.bottom() - g.title_y, title_lh);
    c.paragraph(
        &vm.title,
        x,
        g.title_y,
        w,
        title_font,
        HERO_TEXT,
        title_lh,
        title_lines,
    );
}

// ---------------------------------------------------------------------------
// 供应商模板：Hero 右上角触发器 + 自绘下拉弹层
// ---------------------------------------------------------------------------

/// Hero 右上角模板触发器：深色 hero 上的半透明玻璃胶囊。只在新增页绘制。
fn paint_template_trigger(c: &mut Canvas, vm: &EditorVm, g: &EditorGeometry) {
    if vm.editing {
        return;
    }
    let r = g.tpl_select;
    if r.w <= 2.0 || r.h <= 2.0 {
        return;
    }
    let disabled = !vm.template_enabled;
    let open = vm.template_open && !disabled;
    let hovered = !disabled && vm.hover == Some(Hit::TemplateSelect);
    let pressed = !disabled && vm.pressed == Some(Hit::TemplateSelect);
    let focused = !disabled && (vm.focus == Some(Focus::EditTemplate) || open);
    let bg = if pressed {
        on_dark(56)
    } else if hovered || open {
        on_dark(40)
    } else {
        on_dark(26)
    };
    let border = if focused {
        on_dark(170)
    } else if hovered {
        on_dark(92)
    } else {
        on_dark(62)
    };
    if focused {
        let glow = Rect::new(r.x - 2.0, r.y - 2.0, r.w + 4.0, r.h + 4.0);
        c.stroke_round_rect(glow, 15.0, on_dark(34), 3.0);
    }
    c.fill_round_rect(r, 13.0, if disabled { on_dark(16) } else { bg });
    c.stroke_round_rect(r, 13.0, border, if focused { 1.5 } else { 1.0 });

    let placeholder = vm.template_label.trim().is_empty();
    let label = if placeholder {
        t("editor.template.placeholder")
    } else {
        vm.template_label.as_str()
    };
    let fg = if disabled {
        on_dark(130)
    } else if placeholder {
        on_dark(196)
    } else {
        HERO_TEXT
    };
    let text_x = r.x + 15.0;
    let text_w = (r.w - 15.0 - 42.0).max(0.0);
    if text_w > 0.0 {
        let font = if placeholder {
            body(13.5, Weight::Regular)
        } else {
            body(13.5, Weight::Medium)
        };
        c.text_ellipsis(
            label,
            Rect::new(text_x, r.y, text_w, r.h),
            font,
            fg,
            HAlign::Left,
            VAlign::Middle,
        );
    }
    let chevron = if disabled { on_dark(110) } else { on_dark(210) };
    icons::draw(
        c,
        Icon::ChevronDown,
        Rect::new(r.right() - 15.0 - 16.0, r.cy() - 8.0, 16.0, 16.0),
        chevron,
        1.8,
    );
}

pub const TEMPLATE_MENU_PAD: f32 = 6.0;
pub const TEMPLATE_MENU_HEADER_H: f32 = 26.0;
pub const TEMPLATE_MENU_ITEM_H: f32 = 36.0;
pub const TEMPLATE_MENU_MAX_H: f32 = 432.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemplateMenuEntry {
    Header(claude_switch::templates::TemplateGroup),
    Item(usize),
}

/// 模板下拉的条目序列：每个分组前插一条不可选的标题行。顺序与 `templates::all()` 一致。
pub fn template_menu_entries() -> Vec<TemplateMenuEntry> {
    use claude_switch::templates::{TemplateGroup, all};
    let mut out = Vec::with_capacity(all().len() + 3);
    let mut last: Option<TemplateGroup> = None;
    for (i, tpl) in all().iter().enumerate() {
        if last != Some(tpl.group) {
            out.push(TemplateMenuEntry::Header(tpl.group));
            last = Some(tpl.group);
        }
        out.push(TemplateMenuEntry::Item(i));
    }
    out
}

fn template_entry_h(entry: TemplateMenuEntry) -> f32 {
    match entry {
        TemplateMenuEntry::Header(_) => TEMPLATE_MENU_HEADER_H,
        TemplateMenuEntry::Item(_) => TEMPLATE_MENU_ITEM_H,
    }
}

#[derive(Clone, Debug)]
pub struct VisibleTemplateMenuEntry {
    pub rect: Rect,
    pub entry: TemplateMenuEntry,
}

/// 模板下拉弹层的最终几何：面板 + 当前滚动位置下完整可见的行。绘制与命中测试共用。
#[derive(Clone, Debug)]
pub struct TemplateMenuLayout {
    pub panel: Rect,
    pub visible: Vec<VisibleTemplateMenuEntry>,
    pub scroll: usize,
    pub max_scroll: usize,
    pub total_entries: usize,
    pub content_h: f32,
}

impl TemplateMenuLayout {
    /// 屏幕坐标命中的模板下标（仅可选条目）。
    pub fn item_at(&self, x: f32, y: f32) -> Option<usize> {
        self.visible.iter().find_map(|v| match v.entry {
            TemplateMenuEntry::Item(i) if v.rect.contains(x, y) => Some(i),
            _ => None,
        })
    }
}

/// 锚定在 Hero 模板触发器下方、右缘对齐的弹层布局。`scroll` 是首个可见条目下标
/// （可能指向标题行）；超出可容纳高度时自动钳制到 `max_scroll`。
pub fn template_menu_layout(
    trigger: Rect,
    window_w: f32,
    window_h: f32,
    scroll: usize,
) -> TemplateMenuLayout {
    let entries = template_menu_entries();
    let total_h: f32 = entries.iter().map(|e| template_entry_h(*e)).sum();
    let content_h = total_h + TEMPLATE_MENU_PAD * 2.0;
    let panel_w = trigger.w.max(380.0).min((window_w - 24.0).max(200.0));
    let right = trigger.right().min(window_w - 12.0);
    let x = (right - panel_w).clamp(12.0, (window_w - panel_w - 12.0).max(12.0));
    let below = trigger.bottom() + 6.0;
    let available = (window_h - below - 16.0).max(120.0);
    let panel_h = content_h.min(available).min(TEMPLATE_MENU_MAX_H);
    let inner_h = (panel_h - TEMPLATE_MENU_PAD * 2.0).max(0.0);
    let panel = Rect::new(x, below, panel_w, panel_h);

    // 反向累计，求能让后缀完整放进视口的最大起点。
    let mut acc = 0.0f32;
    let mut max_scroll = 0usize;
    for i in (0..entries.len()).rev() {
        let h = template_entry_h(entries[i]);
        if acc + h > inner_h + 0.5 {
            break;
        }
        acc += h;
        max_scroll = i;
    }
    // 极端矮窗口连一行都放不下时，允许滚动到最后一条。
    if acc == 0.0 && !entries.is_empty() {
        max_scroll = entries.len() - 1;
    }
    let scroll = scroll.min(max_scroll);
    let mut visible = Vec::new();
    let mut y = panel.y + TEMPLATE_MENU_PAD;
    for entry in entries.iter().skip(scroll) {
        let h = template_entry_h(*entry);
        if y + h > panel.bottom() - TEMPLATE_MENU_PAD + 0.5 {
            break;
        }
        visible.push(VisibleTemplateMenuEntry {
            rect: Rect::new(
                panel.x + TEMPLATE_MENU_PAD,
                y,
                (panel.w - TEMPLATE_MENU_PAD * 2.0).max(0.0),
                h,
            ),
            entry: *entry,
        });
        y += h;
    }
    TemplateMenuLayout {
        panel,
        visible,
        scroll,
        max_scroll,
        total_entries: entries.len(),
        content_h,
    }
}

/// 把滚动位置调整到让 `focus` 对应的模板条目完整可见。
pub fn template_scroll_for_focus(
    trigger: Rect,
    window_w: f32,
    window_h: f32,
    scroll: usize,
    focus: usize,
) -> usize {
    let entries = template_menu_entries();
    let Some(pos) = entries
        .iter()
        .position(|e| *e == TemplateMenuEntry::Item(focus))
    else {
        return scroll;
    };
    let mut layout = template_menu_layout(trigger, window_w, window_h, scroll);
    let mut s = layout.scroll;
    if pos < s {
        // 向上跳回时若焦点是某组第一项，把紧跟其前的分组标题一起带上，
        // 避免高亮行孤零零贴顶、丢失「模型厂商 / 套餐 / 云平台与网关」上下文。
        return if pos > 0 && matches!(entries[pos - 1], TemplateMenuEntry::Header(_)) {
            pos - 1
        } else {
            pos
        };
    }
    loop {
        let has = layout
            .visible
            .iter()
            .any(|v| v.entry == TemplateMenuEntry::Item(focus));
        if has || s >= layout.max_scroll {
            return s;
        }
        s += 1;
        layout = template_menu_layout(trigger, window_w, window_h, s);
        if s >= layout.max_scroll {
            return layout.scroll;
        }
    }
}

/// 绘制模板下拉弹层。必须画在父窗口自绘层的最上面；打开期间控制器的 `sync_children`
/// 会隐藏全部原生 EDIT 子窗口，避免它们盖住弹层。
pub fn paint_template_menu(
    c: &mut Canvas,
    layout: &TemplateMenuLayout,
    hover: Option<usize>,
    focused: Option<usize>,
    pressed: Option<usize>,
    selected: Option<usize>,
) {
    use claude_switch::templates::TemplateGroup;
    let p = layout.panel;
    if p.w <= 2.0 || p.h <= 2.0 {
        return;
    }
    for i in 0..4 {
        let off = 4.0 + i as f32 * 3.0;
        let sh = Rect::new(p.x + 1.0, p.y + off, p.w - 2.0, p.h);
        c.fill_round_rect(sh, 16.0, argb(16 - i as u8 * 3, FG));
    }
    c.fill_round_rect(p, 16.0, SURFACE);
    c.stroke_round_rect(p, 16.0, BORDER, 1.0);

    c.push_round_clip(p, 16.0);
    let item_font = body(13.5, Weight::Regular);
    let item_font_selected = body(13.5, Weight::Medium);
    let header_font = body(11.0, Weight::Semibold);
    for v in &layout.visible {
        match v.entry {
            TemplateMenuEntry::Header(group) => {
                let label = match group {
                    TemplateGroup::Vendor => t("editor.template.group.vendor"),
                    TemplateGroup::Plan => t("editor.template.group.plan"),
                    TemplateGroup::Gateway => t("editor.template.group.gateway"),
                };
                let r = v.rect;
                let header_lh = c.line_height(header_font);
                c.tracked_text(
                    label,
                    r.x + 12.0,
                    r.y + (r.h - header_lh) / 2.0,
                    header_font,
                    MUTED,
                    0.6,
                );
            }
            TemplateMenuEntry::Item(idx) => {
                let Some(tpl) = claude_switch::templates::all().get(idx) else {
                    continue;
                };
                let r = Rect::new(
                    v.rect.x + 4.0,
                    v.rect.y + 1.0,
                    (v.rect.w - 8.0).max(0.0),
                    v.rect.h - 2.0,
                );
                let hovered = hover == Some(idx);
                let is_focus = focused == Some(idx);
                if pressed == Some(idx) {
                    c.fill_round_rect(r, 9.0, WARM_ACTIVE);
                } else if hovered || is_focus {
                    c.fill_round_rect(r, 9.0, mix(SURFACE_WARM, SURFACE, 150));
                }
                let is_selected = selected == Some(idx);
                let check_x = r.x + 11.0;
                if is_selected {
                    icons::draw(
                        c,
                        Icon::Check,
                        Rect::new(check_x, r.cy() - 8.0, 16.0, 16.0),
                        ACCENT,
                        2.0,
                    );
                }
                let text_x = check_x + 16.0 + 8.0;
                let text_w = (r.right() - 12.0 - text_x).max(4.0);
                c.text_ellipsis(
                    tpl.name,
                    Rect::new(text_x, r.y, text_w, r.h),
                    if is_selected || is_focus {
                        item_font_selected
                    } else {
                        item_font
                    },
                    if is_selected || is_focus { FG } else { FG2 },
                    HAlign::Left,
                    VAlign::Middle,
                );
            }
        }
    }
    c.pop_clip();

    // 滚动条：仅内容超出视口时显示，细圆角轨道 + 按比例定位的滑块。
    let inner_h = (p.h - TEMPLATE_MENU_PAD * 2.0).max(0.0);
    if layout.max_scroll > 0 && layout.content_h > inner_h + 0.5 {
        let track = Rect::new(
            p.right() - 10.0,
            p.y + TEMPLATE_MENU_PAD + 4.0,
            4.0,
            (inner_h - 8.0).max(8.0),
        );
        c.fill_round_rect(track, 2.0, BORDER_SOFT);
        let thumb_h = (track.h * inner_h / layout.content_h).clamp(24.0, track.h);
        let frac = layout.scroll as f32 / layout.max_scroll as f32;
        let thumb_y = track.y + (track.h - thumb_h) * frac;
        c.fill_round_rect(
            Rect::new(track.x, thumb_y, track.w, thumb_h),
            2.0,
            mix(MUTED, BORDER, 90),
        );
    }
}

/// 逐字符测量带字距单行文字的宽度（与 `Canvas::tracked_text` 的推进规则一致）。
fn tracked_width(c: &mut Canvas, s: &str, font: Font, tracking: f32) -> f32 {
    let mut total = 0.0f32;
    let mut count = 0usize;
    let mut buf = [0u8; 4];
    for ch in s.chars() {
        let part: &str = ch.encode_utf8(&mut buf);
        total += c.text_width(part, font);
        count += 1;
    }
    if count > 1 {
        total += tracking * (count - 1) as f32;
    }
    total
}

// ---------------------------------------------------------------------------
// 三节左列说明
// ---------------------------------------------------------------------------

/// 左列：section-num 行（14×1 短横线 + Mono 11 Medium 编号）→ h3（17 Semibold）。
/// 标题本身已说明该节任务，不再绘制重复的描述段落。
fn draw_section_head(c: &mut Canvas, head: Rect, index: usize) {
    if index >= SECTION_NUMS.len() || head.w <= 0.0 || head.h <= 0.0 {
        return;
    }

    // 编号行：顶 = head.y，行高 16.5（11px * 1.5）。
    let num_row_h = 16.5f32;
    let num_mid = head.y + num_row_h / 2.0;
    // 前置 14×1 横线，background: var(--border)。
    c.fill_rect(Rect::new(head.x, num_mid - 0.5, 14.0, 1.0), BORDER);
    // 编号：Mono 11 Medium，字距 .06em，muted；gap 8。
    let num_font = mono(11.0, Weight::Medium);
    let num_track = 11.0 * 0.06;
    let num_lh = c.line_height(num_font);
    let num_y = head.y + (num_row_h - num_lh) / 2.0;
    c.tracked_text(
        SECTION_NUMS[index],
        head.x + 14.0 + 8.0,
        num_y,
        num_font,
        MUTED,
        num_track,
    );

    // 编号行 margin-bottom 4 + 行高 16.5 → h3 顶 = head.y + 20.5；17px Bold / 行高 23.8 / FG。
    let h3_y = head.y + 20.5;
    let h3_r = Rect::new(head.x, h3_y, head.w, 23.8);
    c.text(
        t(SECTION_TITLE_KEYS[index]),
        h3_r,
        body(17.0, Weight::Semibold),
        FG,
        HAlign::Left,
        VAlign::Middle,
    );

    }

// ---------------------------------------------------------------------------
// 表单字段
// ---------------------------------------------------------------------------

fn draw_field_label(c: &mut Canvas, r: Rect, text: &str) {
    if r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    // 13px Semibold，行高 19.5，FG；在几何给出的 label 行框内垂直居中。
    c.text(
        text,
        r,
        body(13.0, Weight::Medium),
        FG,
        HAlign::Left,
        VAlign::Middle,
    );
}

/// 12px Regular，行高 18.6，自动换行。`color` 为 MUTED；`vm.key_hint` 用 FG2。
fn draw_hint(c: &mut Canvas, r: Rect, text: &str, color: u32) {
    if r.w <= 0.0 || r.h <= 0.0 || text.is_empty() {
        return;
    }
    // 只在几何为这段提示预留的高度内换行；超出时最后一行省略号，不侵入下一个字段。
    let max_lines = max_lines_for_height(r.h, 18.6);
    c.paragraph(
        text,
        r.x,
        r.y,
        r.w,
        body(12.0, Weight::Regular),
        color,
        18.6,
        max_lines,
    );
}

/// 5 个原生 EDIT 下方的输入框外观：圆角 13 底 `INPUT_BG`；聚焦时先画外扩 3px 的 3.5px
/// 半透明光晕，再画 1.5px ACCENT 内描边；否则 1px BORDER 内描边。
fn draw_input_frame(c: &mut Canvas, r: Rect, radius: f32, focused: bool) {
    if r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    if focused {
        let glow = Rect::new(r.x - 3.0, r.y - 3.0, r.w + 6.0, r.h + 6.0);
        c.stroke_round_rect(glow, radius + 3.0, FOCUS_RING, 3.5);
    }
    c.fill_round_rect(r, radius, INPUT_BG);
    if focused {
        c.stroke_round_rect(r, radius, ACCENT, 1.5);
    } else {
        c.stroke_round_rect(r, radius, BORDER, 1.0);
    }
}

fn paint_fields(c: &mut Canvas, vm: &EditorVm, g: &EditorGeometry) {
    let focus = vm.focus;

    // ---- 01 连接信息 ----
    draw_field_label(c, g.name_label, t("editor.label.name"));
    draw_input_frame(c, g.name, INPUT_RADIUS, focus == Some(Focus::EditName));
    // 名称字段没有额外 hint：标签与示例占位已足够说明，存储范围见页脚。

    draw_field_label(c, g.url_label, t("field.base_url"));
    draw_input_frame(c, g.url, INPUT_RADIUS, focus == Some(Focus::EditUrl));
    draw_hint(c, g.url_hint, t("editor.url.hint"), MUTED);

    draw_field_label(c, g.models_url_label, t("editor.label.models_url"));
    draw_input_frame(
        c,
        g.models_url,
        INPUT_RADIUS,
        focus == Some(Focus::EditModelsUrl),
    );
    draw_hint(c, g.models_url_hint, t("editor.models_url.hint"), MUTED);

    // ---- 02 认证凭据 ----
    draw_field_label(c, g.auth_label, t("field.auth_mode"));
    paint_auth_select(c, vm, g);

    draw_field_label(c, g.key_label, t("field.api_key"));
    paint_copy_button(c, vm, g);
    draw_input_frame(c, g.key, INPUT_RADIUS, focus == Some(Focus::EditKey));
    draw_hint(c, g.key_hint, &vm.key_hint, FG2);

    // ---- 03 模型目录 ----
    draw_field_label(c, g.models_label, t("editor.label.models"));
    draw_input_frame(c, g.models, INPUT_RADIUS, focus == Some(Focus::EditModels) || focus == Some(Focus::CatalogSearch));
}

/// 认证方式下拉框外观（自绘，无原生子窗口；点击整框由控制器命中 `Hit::AuthSelect`）。
fn paint_auth_select(c: &mut Canvas, vm: &EditorVm, g: &EditorGeometry) {
    let r = g.auth;
    if r.w <= 2.0 || r.h <= 2.0 {
        return;
    }
    let disabled = !vm.enabled.auth;
    let hovered = !disabled && vm.hover == Some(Hit::AuthSelect);
    let pressed = !disabled && vm.pressed == Some(Hit::AuthSelect);
    let focused = !disabled && vm.focus == Some(Focus::EditAuth);
    let op = |col: u32| -> u32 {
        if disabled {
            apply_opacity(col, SURFACE, 0.42)
        } else {
            col
        }
    };

    let bg = if pressed {
        WARM_ACTIVE
    } else if hovered {
        mix(SURFACE_WARM, SURFACE, 120)
    } else {
        INPUT_BG
    };
    let border = if focused {
        ACCENT
    } else if hovered {
        // CSS：hover 边 color-mix(border, fg 26%) → 约 #a89d90。
        mix(FG, BORDER, 66)
    } else {
        BORDER
    };
    let fg = op(FG);
    let chevron = op(MUTED);

    if focused {
        let glow = Rect::new(r.x - 3.0, r.y - 3.0, r.w + 6.0, r.h + 6.0);
        c.stroke_round_rect(glow, INPUT_RADIUS + 3.0, FOCUS_RING, 3.5);
    }
    c.fill_round_rect(r, INPUT_RADIUS, op(bg));
    if focused {
        c.stroke_round_rect(r, INPUT_RADIUS, ACCENT, 1.5);
    } else {
        c.stroke_round_rect(r, INPUT_RADIUS, op(border), 1.0);
    }

    // 文案由 vm.auth_index 决定；x + 14，右侧为 chevron 留 38px，单行省略。
    let label = if vm.auth_index == 0 {
        t("auth.bearer")
    } else {
        t("auth.api_key")
    };
    let text_w = (r.w - 14.0 - 38.0).max(0.0);
    if text_w > 0.0 {
        c.text_ellipsis(
            label,
            Rect::new(r.x + 14.0, r.y, text_w, r.h),
            body(14.0, Weight::Regular),
            fg,
            HAlign::Left,
            VAlign::Middle,
        );
    }

    // CSS：.select-wrap .icon { right: 13px; width: 16px; height: 16px }，垂直居中，颜色 muted。
    let ic = Rect::new(r.right() - 13.0 - 16.0, r.y + (r.h - 16.0) / 2.0, 16.0, 16.0);
    icons::draw(c, Icon::ChevronDown, ic, chevron, 1.8);
}

/// 「复制 Key / 已复制」小按钮（仅 `vm.editing` 时几何给出非零矩形）。
/// 自绘：与字段标签同行的紧凑胶囊（高 24、圆角 8）、底 BG / 边 BORDER_SOFT / 字 FG2；
/// 图标恒为 Copy 14px（设计稿 JS 只换文案，不换图标）；已复制态切到 success 派生色。
/// hover / pressed / focus / disabled 全部按 vm 状态。
fn paint_copy_button(c: &mut Canvas, vm: &EditorVm, g: &EditorGeometry) {
    if !vm.editing {
        return;
    }
    let r = g.copy_btn;
    if r.w <= 2.0 || r.h <= 2.0 {
        return;
    }
    let disabled = !vm.enabled.copy;
    let hovered = !disabled && vm.hover == Some(Hit::CopyKey);
    let pressed = !disabled && vm.pressed == Some(Hit::CopyKey);
    let focused = vm.focus == Some(Focus::CopyKey);

    let (bg, border, fg) = if vm.copied {
        // is-copied：字 SUCCESS_TEXT；边 mix(SUCCESS, BORDER_SOFT, 76)；底 mix(SUCCESS, SURFACE, 20)。
        // hover 稍亮（success 分量略增），pressed 再重一档。
        let (bg, border) = if pressed {
            (mix(SUCCESS, SURFACE, 58), mix(SUCCESS, BORDER_SOFT, 128))
        } else if hovered {
            (mix(SUCCESS, SURFACE, 34), mix(SUCCESS, BORDER_SOFT, 102))
        } else {
            (mix(SUCCESS, SURFACE, 20), mix(SUCCESS, BORDER_SOFT, 76))
        };
        (bg, border, SUCCESS_TEXT)
    } else if pressed {
        (WARM_ACTIVE, BORDER, FG)
    } else if hovered {
        (SURFACE_WARM, BORDER, FG)
    } else {
        (BG, BORDER_SOFT, FG2)
    };

    // 禁用：整枚控件（底 / 边 / 字 / 图标）42% 合成到卡片 SURFACE 上。
    let op = |col: u32| -> u32 {
        if disabled {
            apply_opacity(col, SURFACE, 0.42)
        } else {
            col
        }
    };
    let (bg, border, fg) = (op(bg), op(border), op(fg));

    c.fill_round_rect(r, 8.0, bg);
    c.stroke_round_rect(r, 8.0, border, 1.0);

    let label = if vm.copied { t("btn.copied") } else { t("btn.copy_key") };
    let font = body(12.0, Weight::Medium);
    let tw = c.text_width(label, font);
    let icon = 14.0f32;
    let gap = 6.0f32;
    let content_w = icon + gap + tw;
    // 与 draw_button 相同的居中策略：至少保留 10px（pad 11 - 1）左内边距。
    let start_x = r.x + 10.0f32.max((r.w - content_w) / 2.0);
    icons::draw(
        c,
        Icon::Copy,
        Rect::new(start_x, r.cy() - icon / 2.0, icon, icon),
        fg,
        1.8,
    );
    c.text(
        label,
        Rect::new(start_x + icon + gap, r.y, (r.w - (start_x - r.x) - icon - gap).max(tw + 4.0), r.h),
        font,
        fg,
        HAlign::Left,
        VAlign::Middle,
    );

    if focused {
        draw_focus_ring(c, r, 8.0, FOCUS_RING);
    }
}

// ---------------------------------------------------------------------------
// 模型目录右侧拉取卡片
// ---------------------------------------------------------------------------

fn paint_models_aside(c: &mut Canvas, vm: &EditorVm, g: &EditorGeometry) {
    let row = g.fetch_aside;
    if row.w <= 2.0 || row.h <= 2.0 { return; }
    // Actions sit below the full-width catalog on the card surface, not in a sidebar.
    let under = SURFACE;
    let b = g.fetch_btn;
    if b.w > 2.0 && b.h > 2.0 {
        let st = BtnState::under(under).disabled(!vm.enabled.fetch).hover(vm.hover == Some(Hit::FetchModels)).pressed(vm.pressed == Some(Hit::FetchModels)).focused(vm.focus == Some(Focus::FetchModels));
        if vm.fetching {
            draw_button(c, b, ButtonStyle::Soft, None, &vm.fetch_label, 14.0, 16.0, 8.0, 16.0, 13.0, &st);
            let font = body(14.0, Weight::Medium);
            let tw = c.text_width(&vm.fetch_label, font);
            let text_x = b.x + 15.0f32.max((b.w - tw) / 2.0);
            let sr = Rect::new(text_x - 8.0 - 16.0, b.cy() - 8.0, 16.0, 16.0);
            let col = if vm.enabled.fetch { FG2 } else { apply_opacity(FG2, under, 0.42) };
            icons::draw_spinner(c, sr, col, 1.8, vm.spin_angle);
        } else {
            draw_button(c, b, ButtonStyle::Outline, Some(Icon::Cloud), &vm.fetch_label, 14.0, 18.0, 8.0, 16.0, 13.0, &st);
        }
    }
    // Deselect all sits left of Edit as text. It clears the checked set but keeps every
    // fetched row available for re-selection; with nothing checked it stays visible, disabled.
    if let (Some(db), Some(cat)) = (g.catalog_deselect_btn, vm.catalog.as_ref()) {
        let st = BtnState::under(under)
            .disabled(!cat.enabled || cat.selected == 0)
            .hover(vm.hover == Some(Hit::CatalogDeselectAll))
            .pressed(vm.pressed == Some(Hit::CatalogDeselectAll))
            .focused(vm.focus == Some(Focus::CatalogDeselectAll));
        draw_button(c, db, ButtonStyle::Soft, None, t("catalog.deselect_all"), 13.0, 16.0, 6.0, 12.0, 13.0, &st);
    }
    // Edit as text / Back to list, only once a fetched catalog exists.
    if let (Some(tb), Some(cat)) = (g.catalog_toggle_btn, vm.catalog.as_ref()) {
        let st = BtnState::under(under).disabled(!vm.enabled.fetch).hover(vm.hover == Some(Hit::CatalogToggleText)).pressed(vm.pressed == Some(Hit::CatalogToggleText)).focused(vm.focus == Some(Focus::CatalogToggleText));
        let (label, icon) = if cat.text_mode { (t("catalog.show_list"), Icon::Inbox) } else { (t("catalog.edit_text"), Icon::Pencil) };
        draw_button(c, tb, ButtonStyle::Soft, Some(icon), label, 13.0, 16.0, 6.0, 12.0, 13.0, &st);
    }
    if let Some(sr) = g.fetch_status {
        if sr.w > 24.0 && sr.h > 0.0 && !vm.fetch_status.trim().is_empty() {
            icons::draw(c, toast_icon(vm.fetch_tone), Rect::new(sr.x, sr.y + 4.0, 16.0, 16.0), vm.fetch_tone.icon(), 1.8);
            let text_w = (sr.w - 24.0).max(0.0);
            if text_w > 0.0 {
                let max_lines = max_lines_for_height(sr.h, 21.84);
                c.paragraph(&vm.fetch_status, sr.x + 24.0, sr.y, text_w, body(13.0, Weight::Regular), vm.fetch_tone.text(), 21.84, max_lines);
            }
        }
    }
    if let (Some(label), Some(b)) = (vm.suggested_models_label.as_deref(), g.suggested_btn) {
        if !label.trim().is_empty() && b.w > 2.0 && b.h > 2.0 {
            let st = BtnState::under(under).disabled(!vm.enabled.fetch).hover(vm.hover == Some(Hit::UseSuggestedModels)).pressed(vm.pressed == Some(Hit::UseSuggestedModels)).focused(vm.focus == Some(Focus::UseSuggestedModels));
            draw_button(c, b, ButtonStyle::Outline, Some(Icon::Check), label, 13.0, 16.0, 7.0, 12.0, 12.0, &st);
            return;
        }
    }
    let cap = g.aside_caption;
    if cap.w > 0.0 && cap.h > 0.0 {
        let max_lines = max_lines_for_height(cap.h, 17.825);
        c.paragraph(fetch_caption_text(vm), cap.x, cap.y, cap.w, body(11.5, Weight::Regular), FG2, 17.825, max_lines);
    }
}

fn catalog_chevron(c: &mut Canvas, x: f32, cy: f32, collapsed: bool, color: u32) {
    if collapsed {
        c.polyline(&[(x, cy - 4.5), (x + 4.5, cy), (x, cy + 4.5)], color, 1.7, false);
    } else {
        c.polyline(&[(x, cy - 2.0), (x + 4.5, cy + 2.5), (x + 9.0, cy - 2.0)], color, 1.7, false);
    }
}

/// Searchable, collapsible, checkable view of the fetched list, painted across the full
/// model field. Long catalogues scroll vertically with the wheel or keys; horizontal space
/// is spent on IDs and grouping instead of a raw multiline selection.
fn paint_catalog(c: &mut Canvas, vm: &EditorVm, g: &EditorGeometry) {
    let (Some(cvm), Some(cg)) = (vm.catalog.as_ref(), g.catalog.as_ref()) else { return; };
    if cvm.text_mode || cg.area.w <= 2.0 || cg.area.h <= 2.0 { return; }
    let area = cg.area;
    c.push_round_clip(area.inset(1.0, 1.0), INPUT_RADIUS - 1.0);
    let op = |col: u32| if cvm.enabled { col } else { apply_opacity(col, INPUT_BG, 0.50) };

    // Search header. The field itself is 28px tall inside the rounded catalog surface.
    let sr = cg.search;
    let focused = cvm.search_focused && cvm.enabled;
    let sh = cvm.enabled && (vm.hover == Some(Hit::CatalogSearch) || cvm.search_focused);
    c.fill_round_rect(sr, 9.0, if sh { SURFACE } else { mix(SURFACE, INPUT_BG, 180) });
    c.stroke_round_rect(sr, 9.0, if focused { ACCENT } else if sh { mix(FG, BORDER, 44) } else { BORDER_SOFT }, if focused { 1.4 } else { 1.0 });
    let mag = MUTED;
    c.stroke_circle(sr.x + 15.0, sr.cy() - 0.5, 4.3, op(mag), 1.5);
    c.polyline(&[(sr.x + 18.2, sr.cy() + 2.7), (sr.x + 21.6, sr.cy() + 6.1)], op(mag), 1.6, false);

    let count_font = body(11.5, Weight::Regular);
    let count = tf("catalog.selection_count", &[("selected", cvm.selected.to_string().as_str()), ("total", cvm.total.to_string().as_str())]);
    let count_w = c.text_width(&count, count_font);
    let clear_w = if cg.clear.is_some() { 26.0 } else { 0.0 };
    let count_right = sr.right() - 10.0 - clear_w;
    if count_w + 12.0 < sr.w * 0.55 {
        c.text(&count, Rect::new(count_right - count_w - 2.0, sr.y, count_w + 4.0, sr.h), count_font, op(MUTED), HAlign::Right, VAlign::Middle);
    }
    let text_x = sr.x + 28.0;
    let text_w = (count_right - count_w - 10.0 - text_x).max(20.0);
    let input_font = body(12.5, Weight::Regular);
    if cvm.query.is_empty() {
        c.text_ellipsis(t("catalog.search_placeholder"), Rect::new(text_x, sr.y, text_w, sr.h), input_font, op(MUTED), HAlign::Left, VAlign::Middle);
        if focused {
            c.fill_rect(Rect::new(text_x, sr.cy() - 8.0, 1.4, 16.0), ACCENT);
        }
    } else {
        c.text_ellipsis(&cvm.query, Rect::new(text_x, sr.y, text_w, sr.h), input_font, op(FG), HAlign::Left, VAlign::Middle);
        if focused {
            let qw = c.text_width(&cvm.query, input_font).min(text_w - 3.0).max(0.0);
            c.fill_rect(Rect::new(text_x + qw + 1.0, sr.cy() - 8.0, 1.4, 16.0), ACCENT);
        }
    }
    if let Some(cr) = cg.clear {
        if vm.hover == Some(Hit::CatalogClear) || vm.pressed == Some(Hit::CatalogClear) {
            c.fill_round_rect(cr, 7.0, if vm.pressed == Some(Hit::CatalogClear) { SURFACE_WARM } else { BORDER_SOFT });
        }
        icons::draw(c, Icon::X, Rect::new(cr.cx() - 6.0, cr.cy() - 6.0, 12.0, 12.0), op(if vm.hover == Some(Hit::CatalogClear) { FG } else { MUTED }), 1.8);
    }
    c.fill_rect(Rect::new(area.x + 1.0, area.y + CATALOG_HEADER_H - 1.0, area.w - 2.0, 1.0), BORDER_SOFT);

    if cvm.groups.is_empty() {
        let msg = tf("catalog.no_matches", &[("query", cvm.query.as_str())]);
        let vr = cg.viewport;
        c.text_ellipsis(&msg, Rect::new(vr.x + 18.0, vr.y + (vr.h - 24.0) / 2.0, vr.w - 36.0, 24.0), body(12.5, Weight::Regular), op(MUTED), HAlign::Center, VAlign::Middle);
    } else {
        c.push_clip(cg.viewport);
        for (i, rg) in cg.rows.iter().enumerate() {
            if rg.rect.bottom() <= cg.viewport.y || rg.rect.y >= cg.viewport.bottom() { continue; }
            let hovered = cvm.enabled && vm.hover == Some(Hit::CatalogItem(i));
            let pressed = cvm.enabled && vm.pressed == Some(Hit::CatalogItem(i));
            match rg.kind {
                CatalogRowKind::Group { group, collapsed } => {
                    if hovered || pressed { c.fill_round_rect(rg.rect.inset(1.0, 1.0), 8.0, op(if pressed { mix(SURFACE_WARM, WARM_ACTIVE, 90) } else { mix(SURFACE_WARM, INPUT_BG, 105) })); }
                    let cy = rg.rect.cy();
                    catalog_chevron(c, rg.rect.x + 13.0, cy, collapsed, op(FG2));
                    if let Some(grp) = cvm.groups.get(group) {
                        let count = grp.models.len().to_string();
                        let cf = mono(11.0, Weight::Regular);
                        let cw = c.text_width(&count, cf);
                        c.text(&count, Rect::new(rg.rect.right() - cw - 12.0, rg.rect.y, cw + 4.0, rg.rect.h), cf, op(MUTED), HAlign::Right, VAlign::Middle);
                        c.text_ellipsis(&grp.name, Rect::new(rg.rect.x + 30.0, rg.rect.y, rg.rect.w - 30.0 - cw - 26.0, rg.rect.h), body(12.5, Weight::Semibold), op(FG2), HAlign::Left, VAlign::Middle);
                    }
                }
                CatalogRowKind::Model { group, model } => {
                    let Some(m) = cvm.groups.get(group).and_then(|g| g.models.get(model)) else { continue; };
                    if hovered || pressed {
                        c.fill_round_rect(rg.rect.inset(0.0, 1.0), 8.0, op(if pressed { WARM_ACTIVE } else { mix(SURFACE_WARM, INPUT_BG, 105) }));
                    }
                    let cb = Rect::new(rg.rect.x + 22.0, rg.rect.cy() - 8.0, 16.0, 16.0);
                    if m.checked {
                        c.fill_round_rect(cb, 4.5, op(ACCENT));
                        icons::draw(c, Icon::Check, Rect::new(cb.x + 2.0, cb.y + 2.0, 12.0, 12.0), op(ACCENT_ON), 2.1);
                    } else {
                        c.fill_round_rect(cb, 4.5, op(SURFACE));
                        c.stroke_round_rect(cb, 4.5, op(if hovered { mix(FG, BORDER, 55) } else { BORDER }), 1.25);
                    }
                    let tx = cb.right() + 10.0;
                    let tw = (rg.rect.right() - 12.0 - tx).max(20.0);
                    c.text_ellipsis(&m.id, Rect::new(tx, rg.rect.y, tw, rg.rect.h), mono(12.5, Weight::Regular), op(if m.checked { FG } else { FG2 }), HAlign::Left, VAlign::Middle);
                }
            }
        }
        c.pop_clip();
    }
    if let Some(th) = cg.thumb {
        c.fill_round_rect(Rect::new(th.x, cg.viewport.y + 4.0, th.w, (cg.viewport.h - 8.0).max(0.0)), 1.5, mix(BORDER, INPUT_BG, 120));
        c.fill_round_rect(th, 1.5, mix(MUTED, BORDER, 110));
    }
    c.pop_clip();
}

/// 拉取卡片底部说明的展示文案。
///
/// `EditorVm::fetch_caption` 非空时原样使用（不裁剪首尾空白，避免与几何估行不一致）；
/// 为空或仅空白时回退到设计稿默认说明 [`FETCH_CAPTION`]（与 `EditorGeometry` 的
/// `trim().is_empty()` 判定保持同一规则）。
fn fetch_caption_text(vm: &EditorVm) -> &str {
    if vm.fetch_caption.trim().is_empty() {
        t("editor.fetch_caption_default")
    } else {
        vm.fetch_caption.as_str()
    }
}

// ---------------------------------------------------------------------------
// Footer：错误 / 说明 / 取消 / 保存
// ---------------------------------------------------------------------------

fn paint_footer(c: &mut Canvas, vm: &EditorVm, g: &EditorGeometry) {
    let footer = g.footer;
    if footer.w <= 0.0 || footer.h <= 0.0 {
        return;
    }
    // CSS：background color-mix(bg 72%, surface) = mix(BG, SURFACE, 184)；顶边 1px border-soft 整宽。
    let footer_bg = mix(BG, SURFACE, 184);
    c.fill_rect(footer, footer_bg);
    c.fill_rect(
        Rect::new(g.card.x + 1.0, footer.y, (g.card.w - 2.0).max(0.0), 1.0),
        BORDER_SOFT,
    );

    // 校验错误行：Alert 16 DANGER + 文案 13 Semibold / 20.15 / DANGER_TEXT。
    if let Some(er) = g.error {
        if er.w > 24.0 && er.h > 0.0 {
            if let Some(msg) = vm.edit_error.as_deref().filter(|s| !s.trim().is_empty()) {
                icons::draw(
                    c,
                    Icon::Alert,
                    Rect::new(er.x, er.y + 3.0, 16.0, 16.0),
                    DANGER,
                    1.8,
                );
                let max_lines = max_lines_for_height(er.h, 20.15);
                c.paragraph(
                    msg,
                    er.x + 24.0,
                    er.y,
                    er.w - 24.0,
                    body(13.0, Weight::Medium),
                    DANGER_TEXT,
                    20.15,
                    max_lines,
                );
            }
        }
    }

    // 固定说明：Shield 14 MUTED + gap 7 + EDITOR_NOTE 12 Regular / 19.2 / MUTED。
    let note = g.note;
    if note.w > 21.0 && note.h > 0.0 {
        icons::draw(
            c,
            Icon::Shield,
            Rect::new(note.x, note.y + (19.2 - 14.0) / 2.0, 14.0, 14.0),
            MUTED,
            1.8,
        );
        let max_lines = max_lines_for_height(note.h, 19.2);
        c.paragraph(
            editor_note(),
            note.x + 21.0,
            note.y,
            note.w - 21.0,
            body(12.0, Weight::Regular),
            MUTED,
            19.2,
            max_lines,
        );
    }

    let en = &vm.enabled;

    // 取消：Ghost，无图标，14 Semibold，pad 16，圆角 16，under = footer 底色。
    let cancel = g.cancel_btn;
    if cancel.w > 0.0 && cancel.h > 0.0 {
        let st = BtnState::under(footer_bg)
            .disabled(!en.cancel)
            .hover(vm.hover == Some(Hit::CancelEdit))
            .pressed(vm.pressed == Some(Hit::CancelEdit))
            .focused(vm.focus == Some(Focus::CancelEdit));
        draw_button(
            c,
            cancel,
            ButtonStyle::Ghost,
            None,
            t("btn.cancel"),
            14.0,
            16.0,
            8.0,
            16.0,
            16.0,
            &st,
        );
    }

    // 保存：Primary（编辑页唯一实心 accent 按钮），Check 18 + 「保存供应商」，
    // 14 Semibold，pad 20，圆角 16，高 46，under = footer 底色。
    let save = g.save_btn;
    if save.w > 0.0 && save.h > 0.0 {
        let st = BtnState::under(footer_bg)
            .disabled(!en.save)
            .hover(vm.hover == Some(Hit::Save))
            .pressed(vm.pressed == Some(Hit::Save))
            .focused(vm.focus == Some(Focus::Save));
        draw_button(
            c,
            save,
            ButtonStyle::Primary,
            Some(Icon::Check),
            t("btn.save_provider"),
            14.0,
            18.0,
            8.0,
            20.0,
            16.0,
            &st,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fetch_caption_empty_or_blank_falls_back_to_default() {
        let mut vm = EditorVm::default();
        assert_eq!(fetch_caption_text(&vm), t("editor.fetch_caption_default"));
        for blank in ["   ", "\t", "\n", " \t\r\n "] {
            vm.fetch_caption = blank.to_string();
            assert_eq!(
                fetch_caption_text(&vm),
                t("editor.fetch_caption_default"),
                "仅空白的 fetch_caption 必须回退默认说明：{blank:?}"
            );
        }
    }

    #[test]
    fn fetch_caption_non_empty_uses_vm_text_verbatim() {
        let mut vm = EditorVm::default();
        for custom in [
            "模型目录来自当前填写的模型列表地址，仅本次拉取使用。",
            "单次响应最多读取 2 MiB，最长等待 30 秒。",
        ] {
            vm.fetch_caption = custom.to_string();
            assert_eq!(fetch_caption_text(&vm), custom);
        }
        // 非空白文本不裁剪：绘制与几何估行必须使用同一份原文。
        vm.fetch_caption = "  带空白的实际说明  ".to_string();
        assert_eq!(fetch_caption_text(&vm), "  带空白的实际说明  ");
    }

    // ---- 流体布局 / 真实离屏 Canvas 渲染 ----

    fn sample_vm() -> EditorVm {
        EditorVm {
            title: "编辑供应商：主力工作台".into(),
            auth_index: 0,
            key_hint: "留空保留现有 Key".into(),
            fetch_label: "拉取模型列表".into(),
            // 空闲编辑页不显示状态；状态只在拉取开始或返回结果后出现。
            fetch_status: String::new(),
            fetch_tone: Tone::Neutral,
            editing: true,
            enabled: EnabledVm::all_enabled(),
            ..Default::default()
        }
    }

    /// 用真实 GDI+ 离屏画布按逻辑尺寸 `w × h`、缩放 `scale` 渲染整页编辑视图。
    fn paint_offscreen(w: f32, h: f32, scale: f32, vm: &EditorVm, scroll: f32) -> EditorGeometry {
        let g = EditorGeometry::new(w, h, vm, scroll);
        let mut c = Canvas::new((w * scale).round() as i32, (h * scale).round() as i32, scale);
        c.clear(BG);
        paint_editor(&mut c, vm, &g);
        g
    }

    #[test]
    fn paints_fluid_full_width_layout_at_target_sizes() {
        // 1252×920、1920×1040（宽屏）与 960×700（窄窗）：卡片都必须通栏到窗口左右各 16px。
        for (w, h) in [(1252.0f32, 920.0f32), (1920.0, 1040.0), (960.0, 700.0)] {
            let vm = sample_vm();
            let g = paint_offscreen(w, h, 1.0, &vm, 0.0);
            assert!((g.app_x - 16.0).abs() < 0.01, "{w}×{h}: app_x={}", g.app_x);
            assert!((g.app_w - (w - 32.0)).abs() < 0.01, "{w}×{h}: app_w={}", g.app_w);
            assert!((g.card.x - 16.0).abs() < 0.01, "{w}×{h}: card.x={}", g.card.x);
            assert!((g.card.w - (w - 32.0)).abs() < 0.01, "{w}×{h}: card.w={}", g.card.w);
            assert!((g.card.right() - (w - 16.0)).abs() < 0.01, "{w}×{h}: card.right={}", g.card.right());
            assert!((g.hero.x - g.card.x).abs() < 0.01, "{w}×{h}: hero 必须与卡片左缘对齐");
            assert!((g.hero.w - g.card.w).abs() < 0.01, "{w}×{h}: hero 必须与卡片同宽");
            assert!((g.hero.right() - g.card.right()).abs() < 0.01);
            // 内容（编号标题轨 + 字段区）始终在卡片 24px 内边距以内，不横向溢出。
            assert!(g.s1_head.x >= g.card.x + EDITOR_HERO_PAD_X - 0.01, "{w}×{h}: s1_head 越过左侧内边距");
            assert!((g.s1_fields.x - (g.s1_head.right() + SECTION_GAP)).abs() < 0.01, "{w}×{h}: 字段区与标题轨间距不符");
            assert!(g.s1_fields.right() <= g.card.right() - EDITOR_BODY_PAD_X + 0.01, "{w}×{h}: 字段区越过右侧内边距");
            assert!(g.s2_fields.right() <= g.card.right() - EDITOR_BODY_PAD_X + 0.01);
            assert!(g.s3_fields.right() <= g.card.right() - EDITOR_BODY_PAD_X + 0.01);
            // 三节内的字段都落在各自 fields 列内（没有旧固定宽度残留导致的越界）。
            assert!(g.name.x >= g.s1_fields.x - 0.01 && g.url.right() <= g.s1_fields.right() + 0.01);
            assert!(g.models_url.right() <= g.s1_fields.right() + 0.01);
            assert!(g.auth.x >= g.s2_fields.x - 0.01 && g.key.right() <= g.s2_fields.right() + 0.01);
            assert!(g.models.right() <= g.s3_fields.right() + 0.01);
            assert!(g.fetch_aside.right() <= g.s3_fields.right() + 0.01);
            // footer 的按钮不越出卡片右侧内边距。
            assert!(g.save_btn.right() <= g.card.right() - EDITOR_BODY_PAD_X + 0.01, "{w}×{h}: 保存按钮越界");
            assert!(g.cancel_btn.x >= g.card.x + EDITOR_BODY_PAD_X - 0.01);
            assert!((g.name.h - INPUT_H).abs() < 0.01 && (g.auth.h - INPUT_H).abs() < 0.01);
            assert!((g.fetch_btn.h - control::BUTTON).abs() < 0.01);
            assert!((g.save_btn.h - control::BUTTON_PRIMARY).abs() < 0.01 && (g.cancel_btn.h - control::BUTTON).abs() < 0.01);
        }
    }

    #[test]
    fn wide_window_expands_form_fields_instead_of_capping_content() {
        let vm = sample_vm();
        let g_narrow = EditorGeometry::new(1252.0, 920.0, &vm, 0.0);
        let g_wide = EditorGeometry::new(1920.0, 1040.0, &vm, 0.0);
        // 不是居中定宽容器：宽屏左缘仍在 16px，宽度继续增长。
        assert!((g_wide.card.x - 16.0).abs() < 0.01);
        assert!(g_wide.card.w - g_narrow.card.w >= 667.0);
        // 字段区真正吃满新增宽度：名称、URL、模型列表地址、模型 textarea、aside 都变宽。
        assert!(g_wide.name.w > g_narrow.name.w + 100.0, "name.w {} -> {}", g_narrow.name.w, g_wide.name.w);
        assert!(g_wide.url.w > g_narrow.url.w + 100.0, "url.w {} -> {}", g_narrow.url.w, g_wide.url.w);
        assert!(g_wide.models_url.w > g_narrow.models_url.w + 300.0);
        assert!(g_wide.models.w > g_narrow.models.w + 300.0);
        assert!(g_wide.fetch_aside.w > g_narrow.fetch_aside.w);
        // 编号标题轨保持固定宽度，不随窗口被拉伸。
        assert!((g_wide.s1_head.w - g_narrow.s1_head.w).abs() < 0.01);
        assert!((g_wide.s1_head.w - SECTION_HEAD_W).abs() < 0.01);
        // 窄窗下字段列仍为正宽，未折叠成负值。
        let g_small = EditorGeometry::new(960.0, 700.0, &vm, 0.0);
        assert!(g_small.url.w > 100.0 && g_small.models.w > 100.0 && g_small.fetch_aside.w >= 200.0);
        assert!(g_small.auth.w > 100.0 && g_small.key.w > 100.0);
    }

    #[test]
    fn compact_hero_and_rails_omit_repeated_explanations() {
        let vm = sample_vm();
        for w in [1000.0f32, 1252.0, 1920.0, 3840.0] {
            let g = EditorGeometry::new(w, 920.0, &vm, 0.0);
            let title_lh = g.title_font * 1.27;
            assert!(g.title_y + title_lh <= g.hero.bottom() + 0.01, "{w}: 单行标题应完整落在 Hero 内");
            // 删除引导段后 Hero 只含 eyebrow、标题和上下留白，不再为额外段落预留高度。
            assert_eq!(g.eyebrow_y, g.hero.y + 12.0);
            assert!(g.title_y - g.eyebrow_y <= 17.5 + 6.0 + 0.01);
            assert!(g.hero.h < 100.0, "{w}: hero.h={}", g.hero.h);
            for head in [g.s1_head, g.s2_head, g.s3_head] {
                assert!((head.w - SECTION_HEAD_W).abs() < 0.01);
                assert!((head.h - (20.5 + 17.0 * 1.4)).abs() < 0.01, "轨道只容纳编号行和 h3");
            }
        }
    }

    #[test]
    fn paints_offscreen_at_hidpi_scales_without_panicking() {
        let vm = sample_vm();
        for (w, h, scale) in [(1252.0f32, 920.0f32, 1.5f32), (1920.0, 1040.0, 1.25), (960.0, 700.0, 2.0)] {
            let g = paint_offscreen(w, h, scale, &vm, 0.0);
            assert!((g.card.w - (w - 32.0)).abs() < 0.01, "{w}×{h}@{scale}: 逻辑几何不应受 DPI 影响");
        }
    }

    #[test]
    fn paints_long_error_status_and_caption_at_every_target_size() {
        for (w, h) in [(1252.0f32, 920.0f32), (1920.0, 1040.0), (960.0, 700.0)] {
            let mut vm = sample_vm();
            vm.title = format!("编辑供应商：{}", "非常长的供应商名称".repeat(8));
            vm.edit_error = Some(format!(
                "保存失败：供应商名称不能为空；Base URL 必须是有效的 http(s) 地址，且模型列表至少需要一个模型。{}",
                "详细错误信息很长，需要在 footer 左侧说明列内自动换行。".repeat(4)
            ));
            vm.fetch_status = format!(
                "拉取失败：上游返回 429 Too Many Requests，Retry-After: 30；{}",
                "这是很长的状态文案，需要在右侧拉取卡片内自动换行或按可用高度截断。".repeat(6)
            );
            vm.fetch_tone = Tone::Error;
            vm.fetch_caption = format!(
                "沿用主 Base URL：将请求 https://api.example.com/very/long/path/with/many/segments/v1/models，{}",
                "自动翻页最多 20 页；说明文字很长时应在卡片底部换行且不溢出。".repeat(5)
            );
            vm.fetch_label = "正在取消…".into();
            vm.fetching = true;
            vm.copied = true;
            vm.hover = Some(Hit::FetchModels);
            vm.pressed = Some(Hit::FetchModels);
            vm.focus = Some(Focus::FetchModels);
            vm.spin_angle = 135.0;

            let g = paint_offscreen(w, h, 1.0, &vm, 0.0);
            let er = g.error.expect("长错误必须产生 error rect");
            assert!(er.w > 0.0 && er.h > 0.0, "{w}×{h}: error rect 为空");
            // 错误条 / 说明列位于按钮组左侧，互不重叠，且都在 footer 内。
            assert!(er.right() <= g.cancel_btn.x - 23.0, "{w}×{h}: error 压住按钮");
            assert!(g.note.right() <= g.cancel_btn.x - 23.0, "{w}×{h}: note 压住按钮");
            assert!(g.note.y >= er.bottom() - 0.01, "{w}×{h}: note 与 error 重叠");
            assert!(g.note.bottom() <= g.footer.bottom() + 0.01, "{w}×{h}: note 溢出 footer");
            assert!(g.cancel_btn.bottom() <= g.footer.bottom() + 0.01);
            assert!(g.save_btn.bottom() <= g.footer.bottom() + 0.01);
            assert!(g.cancel_btn.right() <= g.save_btn.x + 0.01, "{w}×{h}: 取消与保存按钮重叠");
            // aside 内部：按钮、状态、底部说明依次向下排列，说明贴底且不越出 aside。
            assert!(g.fetch_btn.bottom() <= g.fetch_aside.bottom() + 0.01);
            if let Some(sr) = g.fetch_status {
                assert!(sr.x >= g.fetch_aside.x - 0.01 && sr.right() <= g.fetch_aside.right() + 0.01);
                // 状态 rect 只包文字行高，与底部说明之间另有显式间距；不再靠 rect 偷偷
                // 含留白来容纳字形，长状态的截断只发生在 aside 内部，不会压住按钮或说明。
                assert!(sr.bottom() <= g.aside_caption.y + 0.01, "{w}×{h}: 状态 rect 溢出到说明区");
                // Fetch, its optional companion buttons and status share one bottom row.
                assert!(sr.x >= g.fetch_btn.right() + 0.01, "{w}×{h}: status must not overlap Fetch");
                assert!(sr.right() <= g.fetch_aside.right() + 0.01);
                let lines = max_lines_for_height(sr.h, 21.84);
                let text_bottom = sr.y + lines as f32 * 21.84;
                assert!(text_bottom <= g.aside_caption.y + 0.01, "{w}×{h}: 状态文本溢出到说明区");
            }
            assert!(g.aside_caption.x >= g.fetch_aside.x - 0.01);
            assert!(g.aside_caption.right() <= g.fetch_aside.right() + 0.01);
            assert!(g.aside_caption.bottom() <= g.fetch_aside.bottom() + 0.01);
            // The action row is below the catalog, sharing its full width.
            assert!(g.models.bottom() <= g.fetch_aside.y + 0.01);
            assert!((g.fetch_aside.x - g.models.x).abs() < 0.01 && (g.fetch_aside.w - g.models.w).abs() < 0.01);

            // 即使极端长文案，动态截短后整卡仍在视口内；传入任意历史滚动量也被钳为 0。
            let g_end = paint_offscreen(w, h, 1.0, &vm, 1.0e9);
            assert_eq!(g_end.scroll, 0.0, "{w}×{h}: 编辑页固定版式不应保留滚动偏移");
            assert!(g_end.footer.bottom() <= h + 0.01, "{w}×{h}: footer 必须留在视口内");
            assert!(g_end.aside_caption.bottom() <= h + 0.01 && g_end.fetch_btn.bottom() <= h + 0.01);
            assert!(g_end.save_btn.bottom() <= h + 0.01 && g_end.cancel_btn.bottom() <= h + 0.01);
            assert!(g_end.footer.y < g_end.footer.y + g_end.footer.h);
        }
    }

    #[test]
    fn paints_all_focus_hover_pressed_busy_and_disabled_states() {
        let mut vm = sample_vm();
        for focus in [
            None,
            Some(Focus::EditName),
            Some(Focus::EditUrl),
            Some(Focus::EditModelsUrl),
            Some(Focus::EditAuth),
            Some(Focus::EditKey),
            Some(Focus::CopyKey),
            Some(Focus::EditModels),
            Some(Focus::FetchModels),
            Some(Focus::CancelEdit),
            Some(Focus::Save),
        ] {
            vm.focus = focus;
            paint_offscreen(1252.0, 920.0, 1.0, &vm, 0.0);
        }
        // 悬停 / 按下 / 已复制 / 忙碌（可取消与不可取消）分别覆盖各自绘制分支。
        for (hit, focus) in [
            (Hit::AuthSelect, Focus::EditAuth),
            (Hit::CopyKey, Focus::CopyKey),
            (Hit::FetchModels, Focus::FetchModels),
            (Hit::CancelEdit, Focus::CancelEdit),
            (Hit::Save, Focus::Save),
        ] {
            vm.focus = Some(focus);
            vm.hover = Some(hit);
            vm.pressed = None;
            paint_offscreen(1252.0, 920.0, 1.0, &vm, 0.0);
            vm.hover = None;
            vm.pressed = Some(hit);
            paint_offscreen(1252.0, 920.0, 1.0, &vm, 0.0);
        }
        vm.hover = None;
        vm.pressed = None;
        vm.copied = true;
        vm.auth_index = 1;
        vm.fetching = true;
        vm.fetch_label = "取消拉取".into();
        vm.enabled.fetch = false;
        vm.enabled.copy = false;
        paint_offscreen(1252.0, 920.0, 1.0, &vm, 0.0);
        vm.fetching = false;
        vm.fetch_label = "拉取模型列表".into();
        vm.fetch_status.clear();
        vm.copied = false;
        paint_offscreen(1252.0, 920.0, 1.0, &vm, 0.0);
        // 新增供应商：不显示复制按钮；全部禁用 + 空状态。
        vm.editing = false;
        vm.enabled = EnabledVm::default();
        vm.key_hint.clear();
        vm.fetch_caption = " \t\n ".into();
        let g = paint_offscreen(1252.0, 920.0, 1.0, &vm, 0.0);
        assert_eq!(g.copy_btn.w, 0.0);
        // 空/纯空白状态与说明：绘制走占位/回退分支。
        vm.fetch_status = "   ".into();
        paint_offscreen(1252.0, 920.0, 1.0, &vm, 0.0);
        // 长认证方式文案在窄 rect 内走省略号分支（auth_index 只有 0/1 两种固定文案，
        // 这里通过极窄 aside 无关的 auth rect 仍保持几何由 g 决定）。
        vm.auth_index = 0;
        paint_offscreen(1252.0, 920.0, 1.0, &vm, 0.0);
    }

    #[test]
    fn max_lines_for_height_rounds_down_with_tolerance() {
        assert_eq!(max_lines_for_height(0.0, 20.0), 0);
        assert_eq!(max_lines_for_height(-5.0, 20.0), 0);
        assert_eq!(max_lines_for_height(f32::NAN, 20.0), 0);
        assert_eq!(max_lines_for_height(10.0, 0.0), 0);
        assert_eq!(max_lines_for_height(19.4, 20.0), 0);
        // 0.5px 容差：19.9 虽略矮于一行，仍按一行处理，避免几何浮点误差误加省略号。
        assert_eq!(max_lines_for_height(19.9, 20.0), 1);
        assert_eq!(max_lines_for_height(20.0, 20.0), 1);
        assert_eq!(max_lines_for_height(39.6, 19.8), 2);
        assert_eq!(max_lines_for_height(3.0 * 21.84 + 13.0, 21.84), 3);
        assert_eq!(max_lines_for_height(4.0 * 17.825, 17.825), 4);
    }

    #[test]
    fn default_copy_is_not_truncated_and_stays_within_its_layout() {
        // 带 max_lines 保护的自绘段落用真实 GDI 测量确认正常文案在各目标尺寸下没有被
        // 几何低估而提前出现省略号（测量高度 <= 几何预留高度）。Hero 引导语、轨道说明、
        // 名称 hint 与空闲状态已移除，其余可见说明仍逐项测量。
        let mut issues: Vec<String> = Vec::new();
        for (w, h) in [(1000.0f32, 720.0f32), (1252.0, 920.0), (1920.0, 1040.0), (960.0, 700.0)] {
            let vm = sample_vm();
            let g = EditorGeometry::new(w, h, &vm, 0.0);
            let mut c = Canvas::new(w as i32, h as i32, 1.0);
            let title_lh = g.title_font * 1.27;
            let title_need = c.measure_paragraph(
                &vm.title,
                g.hero.w - EDITOR_HERO_PAD_X * 2.0,
                body(g.title_font, Weight::Semibold),
                title_lh,
            );
            let title_avail = g.hero.bottom() - g.title_y;
            if title_need > title_avail + 0.01 {
                issues.push(format!(
                    "{w}×{h}: 标题需要 {title_need}，可用 {title_avail}"
                ));
            }
            for (head, title) in [g.s1_head, g.s2_head, g.s3_head]
                .into_iter()
                .zip(["editor.section1.title", "editor.section2.title", "editor.section3.title"])
            {
                let need = c.measure_paragraph(t(title), head.w, body(17.0, Weight::Semibold), 23.8);
                if head.y + 20.5 + need > head.bottom() + 0.01 {
                    issues.push(format!("{w}×{h}: {title} 超出编号标题轨"));
                }
            }
            for (name, r, text) in [
                ("url_hint", g.url_hint, t("editor.url.hint")),
                ("models_url_hint", g.models_url_hint, t("editor.models_url.hint")),
                ("key_hint", g.key_hint, vm.key_hint.as_str()),
            ] {
                let need = c.measure_paragraph(text, r.w, body(12.0, Weight::Regular), 18.6);
                if need > r.h + 0.01 {
                    issues.push(format!("{w}×{h}: {name} 需要 {need}，预留 {}", r.h));
                }
            }
            assert!(g.fetch_status.is_none(), "{w}×{h}: 空闲时不应绘制状态块");
            if let Some(sr) = g.fetch_status {
                let need = c.measure_paragraph(
                    &vm.fetch_status,
                    sr.w - 24.0,
                    body(13.0, Weight::Regular),
                    21.84,
                );
                // 状态 rect 现在只包住文字实际行高，图标/行距间隙由几何在 rect 上方留出。
                if need > sr.h + 0.01 {
                    issues.push(format!("{w}×{h}: 状态需要 {need}，预留 {}", sr.h));
                }
            }
            let cap = g.aside_caption;
            let cap_need = c.measure_paragraph(
                fetch_caption_text(&vm),
                cap.w,
                body(11.5, Weight::Regular),
                17.825,
            );
            if cap_need > cap.h + 0.01 {
                issues.push(format!(
                    "{w}×{h}: aside 说明需要 {cap_need}，预留 {}",
                    cap.h
                ));
            }
            let note = g.note;
            let note_need = c.measure_paragraph(
                editor_note(),
                note.w - 21.0,
                body(12.0, Weight::Regular),
                19.2,
            );
            if note_need > note.h + 0.01 {
                issues.push(format!(
                    "{w}×{h}: footer 说明需要 {note_need}，预留 {}",
                    note.h
                ));
            }
        }
        assert!(issues.is_empty(), "真实 GDI 测量超出几何预留：\n{}", issues.join("\n"));
    }

    fn localized_compact_editor_vm(lang: claude_switch::i18n::Lang, editing: bool) -> EditorVm {
        use claude_switch::i18n::{interpolate, t_for};
        let title_key = if editing { "editor.title.edit" } else { "editor.title.new" };
        let title = interpolate(
            t_for(lang, title_key),
            &[("name", if lang == claude_switch::i18n::Lang::En { "Main workspace" } else { "主力工作台" })],
        );
        let fetch_caption = if editing {
            interpolate(t_for(lang, "editor.fetch_caption.editing"), &[("token", "https://api.example.com/anthropic")])
        } else {
            interpolate(t_for(lang, "editor.fetch_caption.new"), &[("token", "{Base URL}")])
        };
        EditorVm {
            title,
            auth_index: 0,
            key_hint: t_for(lang, if editing { "editor.key_hint.existing" } else { "editor.key_hint.new" }).into(),
            fetch_label: t_for(lang, "editor.fetch_models").into(),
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
    fn real_gdi_compact_editor_copy_fits_without_ellipsis_in_en_and_zh() {
        use claude_switch::i18n::{self, Lang};
        let mut issues = Vec::new();
        for lang in [Lang::En, Lang::ZhCn] {
            // 仅在本测试线程覆盖 Body 字体族与文案，再用真实 GDI+ 离屏绘制/测量。
            // 不改进程全局语言，避免并行测试读到临时切换后的语言。
            i18n::with_lang(lang, || {
            for editing in [false, true] {
                let mut vm = localized_compact_editor_vm(lang, editing);
                for error in [None, Some(i18n::t_for(lang, "editor.error.key_required"))] {
                    vm.edit_error = error.map(str::to_string);
                    for (w, h) in [(1000.0f32, 720.0f32), (1252.0, 920.0), (1920.0, 1040.0)] {
                        let (natural, _) = EditorGeometry::layout(w, h, &vm, 0.0, EditorLineLimits::HARD);
                        if natural.max_scroll > 0.0 {
                            issues.push(format!("{lang:?} editing={editing} error={} {w}×{h}: 自然排版需要额外 {:.2}px", vm.edit_error.is_some(), natural.max_scroll));
                        }
                        let g = paint_offscreen(w, h, 1.0, &vm, 0.0);
                        assert_eq!(g.max_scroll, 0.0);
                        let mut c = Canvas::new(w as i32, h as i32, 1.0);
                        let inner_w = g.hero.w - EDITOR_HERO_PAD_X * 2.0;
                        let title_lh = g.title_font * 1.27;
                        let title_w = c.text_width(&vm.title, body(g.title_font, Weight::Semibold));
                        if !editing && title_w > g.tpl_select.x - (g.hero.x + EDITOR_HERO_PAD_X) - space::S24 + 0.01 {
                            issues.push(format!("{lang:?} {w}×{h}: 标题 ({title_w:.1}) 与模板触发器碰撞"));
                        }
                        let title_need = c.measure_paragraph(&vm.title, inner_w, body(g.title_font, Weight::Semibold), title_lh);
                        if title_need > g.hero.bottom() - g.title_y + 0.01 {
                            issues.push(format!("{lang:?} editing={editing} {w}×{h}: 标题需要 {title_need:.2} > {}", g.hero.bottom() - g.title_y));
                        }
                        // 标题需要的高度已包含行距；几何只在其后追加底部留白，不超过即不被截断。
                        for (name, r, text) in [
                            ("url_hint", g.url_hint, t("editor.url.hint")),
                            ("models_url_hint", g.models_url_hint, t("editor.models_url.hint")),
                            ("key_hint", g.key_hint, vm.key_hint.as_str()),
                        ] {
                            let need = c.measure_paragraph(text, r.w, body(12.0, Weight::Regular), 18.6);
                            if need > r.h + 0.01 {
                                issues.push(format!("{lang:?} editing={editing} {w}×{h}: {name} 实际需要 {need:.2}，几何 {}，会省略", r.h));
                            }
                        }
                        let cap_need = c.measure_paragraph(fetch_caption_text(&vm), g.aside_caption.w, body(11.5, Weight::Regular), 17.825);
                        if cap_need > g.aside_caption.h + 0.01 {
                            issues.push(format!("{lang:?} editing={editing} {w}×{h}: fetch caption 需要 {cap_need:.2}，几何 {}", g.aside_caption.h));
                        }
                        let note_need = c.measure_paragraph(editor_note(), g.note.w - 21.0, body(12.0, Weight::Regular), 19.2);
                        if note_need > g.note.h + 0.01 {
                            issues.push(format!("{lang:?} {w}×{h}: footer note 需要 {note_need:.2}，几何 {}", g.note.h));
                        }
                        if let Some(err) = vm.edit_error.as_deref() {
                            let er = g.error.expect("校验错误必须可见");
                            let need = c.measure_paragraph(err, er.w - 24.0, body(13.0, Weight::Medium), 20.15);
                            if need > er.h + 0.01 {
                                issues.push(format!("{lang:?} editing={editing} {w}×{h}: 必填错误需要 {need:.2}，几何 {}", er.h));
                            }
                        }
                    }
                }
            }
            });
        }
        assert!(issues.is_empty(), "真实 GDI 紧凑编辑页截断/溢出：\n{}", issues.join("\n"));
    }

    #[test]
    fn dynamic_fetch_states_fit_naturally_and_measure_within_geometry_at_minimum_size() {
        use claude_switch::i18n::{self, Lang, interpolate, t_for};
        let summary_ok = "已拉取 24 个模型（1 页，HTTP 200，312 ms）";
        let summary_empty = "接口调用成功，但未返回任何模型（HTTP 200，312 ms）";
        let summary_timeout = "拉取超时：在限定时间内未完成模型列表拉取，请检查网络或稍后重试（312 ms）";
        let mut issues = Vec::new();
        for lang in [Lang::En, Lang::ZhCn] {
            i18n::with_lang(lang, || {
            for editing in [false, true] {
                let mut states: Vec<(&str, Option<String>, String, Tone)> = vec![
                    ("running", None, t_for(lang, "editor.fetch_running").to_string(), Tone::Info),
                    ("success", None, interpolate(t_for(lang, "editor.fetch_success"), &[("summary", summary_ok)]), Tone::Success),
                    ("empty", None, interpolate(t_for(lang, "editor.fetch_empty"), &[("summary", summary_empty)]), Tone::Warning),
                    ("failed", None, interpolate(t_for(lang, "editor.fetch_failed"), &[("summary", summary_timeout)]), Tone::Error),
                ];
                if !editing {
                    // 模板筛选只作用于新增草稿；部分支持模板失败后还同时显示「填入推荐模型」。
                    states.push(("filtered", None, interpolate(t_for(lang, "editor.fetch_success_filtered"), &[("summary", summary_ok), ("kept", "18"), ("total", "24")]), Tone::Success));
                    states.push(("no_confirmed", Some(t_for(lang, "editor.use_suggested_models").replace("{n}", "12")), interpolate(t_for(lang, "editor.fetch_no_confirmed"), &[("summary", summary_ok), ("total", "24")]), Tone::Warning));
                }
                for (state, suggested, status, tone) in states {
                    let mut vm = localized_compact_editor_vm(lang, editing);
                    vm.fetching = state == "running";
                    vm.fetch_status = status;
                    vm.fetch_tone = tone;
                    vm.suggested_models_label = suggested;
                    for (w, h) in [(1000.0f32, 720.0f32), (1252.0, 920.0), (1920.0, 1040.0)] {
                        let (natural, _) = EditorGeometry::layout(w, h, &vm, 0.0, EditorLineLimits::HARD);
                        let g = EditorGeometry::new(w, h, &vm, 0.0);
                        let room = ((h - 720.0) / 160.0).clamp(0.0, 1.0);
                        let floor = 106.0 + (154.0 - 106.0) * room;
                        if natural.max_scroll > 0.0 {
                            issues.push(format!("{lang:?} editing={editing} {state} {w}×{h}: 自然排版溢出 {:.2}px", natural.max_scroll));
                        }
                        if g.card != natural.card {
                            issues.push(format!("{lang:?} editing={editing} {state} {w}×{h}: 自动截短被触发"));
                        }
                        if g.models.h < floor - 0.01 {
                            issues.push(format!("{lang:?} editing={editing} {state} {w}×{h}: 文本域 {} 低于下限 {floor}", g.models.h));
                        }
                        paint_offscreen(w, h, 1.0, &vm, 0.0);
                        let mut c = Canvas::new(w as i32, h as i32, 1.0);
                        let sr = g.fetch_status.expect("活动状态应有可见 rect");
                        let need = c.measure_paragraph(&vm.fetch_status, sr.w - 24.0, body(13.0, Weight::Regular), 21.84);
                        if need > sr.h + 0.01 {
                            issues.push(format!("{lang:?} editing={editing} {state} {w}×{h}: 实际状态需要 {need:.2}px ≈{:.1} 行，几何仅 {}px ({:.1} 行)", need / 21.84, sr.h, sr.h / 21.84));
                        }
                        if g.card.bottom() > h + 0.01 || g.footer.bottom() > h {
                            issues.push(format!("{lang:?} editing={editing} {state} {w}×{h}: 底边溢出 card={} footer={}", g.card.bottom(), g.footer.bottom()));
                        }
                        // 模板兜底按钮占用底部槽位时不再绘制 caption；其余状态用真实 GDI 测量说明是否完整。
                        if g.suggested_btn.is_none() {
                            let cap = c.measure_paragraph(fetch_caption_text(&vm), g.aside_caption.w, body(11.5, Weight::Regular), 17.825);
                            if cap > g.aside_caption.h + 0.01 {
                                issues.push(format!("{lang:?} editing={editing} {state} {w}×{h}: 底部说明需要 {cap:.2}px，几何仅 {}px", g.aside_caption.h));
                            }
                        }
                        if w == 1000.0 && h == 720.0 && lang == Lang::En && !editing && state == "no_confirmed" {
                            // 最紧正常状态：真实 GDI 和保守估行均已覆盖，自然排版无需触发截断保护。
                            assert!((natural.content_height - 636.60).abs() < 0.03, "worst natural bottom={}", natural.content_height);
                            assert!(720.0 - natural.content_height >= 12.0);
                            // 视口填充：自然内容没有变高，但卡片铺到视口底部，多出的高度交给文本域，
                            // footer 因而固定在底部而不是跟着内容悬在上方。
                            assert!((g.card.bottom() - (720.0 - PAGE_TOP)).abs() < 0.03);
                            assert!(g.models.h >= floor - 0.01);
                            // The full-width toolbar leaves more room for status text: real GDI measurement above confirms it fits.
                            assert!(sr.h >= 2.0 * 21.84 - 0.01, "status should retain multiple readable lines");
                        }
                    }
                }
            }
            });
        }
        assert!(issues.is_empty(), "动态拉取状态的几何/GDI 检查失败：\n{}", issues.join("\n"));
    }

    // ---- 供应商模板：Hero 触发器的几何/命中、分组下拉布局与离屏绘制 ----

    #[test]
    fn template_menu_lists_three_groups_and_hit_tests_only_item_rows() {
        use claude_switch::templates::{all, TemplateGroup};
        let entries = template_menu_entries();
        let headers: Vec<TemplateGroup> = entries
            .iter()
            .filter_map(|e| match *e {
                TemplateMenuEntry::Header(g) => Some(g),
                _ => None,
            })
            .collect();
        assert_eq!(headers, vec![TemplateGroup::Vendor, TemplateGroup::Plan, TemplateGroup::Gateway]);
        let items: Vec<usize> = entries
            .iter()
            .filter_map(|e| match *e {
                TemplateMenuEntry::Item(i) => Some(i),
                _ => None,
            })
            .collect();
        assert_eq!(items, (0..all().len()).collect::<Vec<_>>());
        assert_eq!(items.len(), 45);
        assert!(all()
            .iter()
            .all(|tpl| tpl.fallback_models.iter().all(|id| !id.trim().is_empty())));

        let trigger = Rect::new(888.0, 96.0, 300.0, 44.0);
        let layout = template_menu_layout(trigger, 1252.0, 920.0, 0);
        assert_eq!(layout.total_entries, entries.len());
        assert!(layout.max_scroll > 0, "45 条带分组标题必须超出最大高度并可滚动");
        assert!(layout.panel.x >= 12.0 && layout.panel.right() <= 1240.0 + 0.01);
        assert!(layout.panel.y > trigger.bottom());
        assert!(layout.panel.h <= TEMPLATE_MENU_MAX_H + 0.01);
        assert!(layout.panel.right() <= trigger.right() + 0.01);
        assert!(!layout.visible.is_empty());

        let mut seen_items = Vec::new();
        let mut seen_headers = 0;
        for v in &layout.visible {
            let r = v.rect;
            assert!(r.x >= layout.panel.x - 0.01 && r.right() <= layout.panel.right() + 0.01);
            assert!(r.y >= layout.panel.y - 0.01 && r.bottom() <= layout.panel.bottom() + 0.01);
            let center = (r.x + r.w / 2.0, r.y + r.h / 2.0);
            match v.entry {
                TemplateMenuEntry::Header(_) => {
                    seen_headers += 1;
                    assert_eq!(layout.item_at(center.0, center.1), None, "分组标题不可选");
                }
                TemplateMenuEntry::Item(i) => {
                    seen_items.push(i);
                    assert_eq!(layout.item_at(center.0, center.1), Some(i));
                }
            }
        }
        assert_eq!(seen_headers, 1, "首屏从第一组标题开始");
        assert_eq!(seen_items.first().copied(), Some(0));
        // 触发器本身、面板外沿都不命中任何模板条目。
        assert_eq!(layout.item_at(trigger.x + trigger.w / 2.0, trigger.y + trigger.h / 2.0), None);
        assert_eq!(layout.item_at(layout.panel.x - 2.0, layout.panel.y + 20.0), None);
    }

    #[test]
    fn template_scroll_for_focus_keeps_every_keyboard_target_fully_visible() {
        let n = claude_switch::templates::all().len();
        for (w, h) in [(1252.0f32, 920.0f32), (1000.0, 720.0), (1252.0, 480.0)] {
            let trigger = Rect::new((w - 32.0 - 300.0).max(0.0), 96.0, 300.0, 44.0);
            // 逐项跳转（Home/End/PageDown）：从顶部开始。
            for focus in 0..n {
                let scroll = template_scroll_for_focus(trigger, w, h, 0, focus);
                let layout = template_menu_layout(trigger, w, h, scroll);
                assert_eq!(layout.scroll, scroll);
                assert!(
                    layout.visible.iter().any(|v| v.entry == TemplateMenuEntry::Item(focus)),
                    "{w}×{h}: 焦点 {focus}（scroll={scroll}）未完整显示"
                );
                for v in &layout.visible {
                    assert!(v.rect.y >= layout.panel.y - 0.01);
                    assert!(v.rect.bottom() <= layout.panel.bottom() + 0.01);
                }
            }
            // 连续方向键下移：沿用上一次滚动位置，不丢焦点、不无界增长。
            let mut scroll = 0usize;
            for focus in 0..n {
                scroll = template_scroll_for_focus(trigger, w, h, scroll, focus);
                let layout = template_menu_layout(trigger, w, h, scroll);
                assert!(scroll <= layout.max_scroll);
                assert!(
                    layout.visible.iter().any(|v| v.entry == TemplateMenuEntry::Item(focus)),
                    "{w}×{h}: 连续下移到 {focus} 时不可见"
                );
            }
            let end_scroll = template_scroll_for_focus(trigger, w, h, 0, n - 1);
            assert_eq!(end_scroll, template_menu_layout(trigger, w, h, end_scroll).max_scroll);
            // 从底部回到第一项：必须回到首屏（可保留首组标题在其上方），而不是停在旧位置。
            let top_scroll = template_scroll_for_focus(trigger, w, h, end_scroll, 0);
            assert_eq!(top_scroll, 0, "{w}×{h}: 回到第一项应同时恢复其分组标题");
            let top = template_menu_layout(trigger, w, h, top_scroll);
            assert!(top.visible.iter().any(|v| v.entry == TemplateMenuEntry::Item(0)));
            assert_eq!(top.visible.first().map(|v| v.entry), Some(TemplateMenuEntry::Header(claude_switch::templates::TemplateGroup::Vendor)));
        }
    }

    #[test]
    fn template_trigger_sits_in_hero_right_without_overlapping_title() {
        for (w, h) in [(1252.0f32, 920.0f32), (1920.0, 1040.0), (1000.0, 720.0)] {
            let mut vm = sample_vm();
            vm.editing = false;
            vm.template_enabled = true;
            vm.title = "新增供应商".into();
            let g = EditorGeometry::new(w, h, &vm, 0.0);
            let r = g.tpl_select;
            assert!((240.0..=340.0).contains(&r.w));
            assert!((r.h - INPUT_H).abs() < 0.01);
            assert!(r.y >= g.hero.y && r.bottom() <= g.hero.bottom(), "{w}×{h}: 触发器超出 Hero");
            assert!((r.right() - (g.card.right() - EDITOR_BODY_PAD_X)).abs() < 0.01, "{w}×{h}: 右缘未对齐输入区");
            assert!(
                r.x >= g.hero.x + EDITOR_HERO_PAD_X + EDITOR_TITLE_MAX_W + space::S24 - 0.01,
                "{w}×{h}: 触发器侵入左侧标题保留区域"
            );
            assert_eq!(g.hit(r.x + r.w / 2.0, r.y + r.h / 2.0, &vm), Some(Hit::TemplateSelect));
            // 编辑已有供应商：同一块 Hero 位置不再响应，也不绘制。
            vm.editing = true;
            assert_eq!(g.hit(r.x + r.w / 2.0, r.y + r.h / 2.0, &vm), None);
            // 新增页但检测/拉取中：触发器禁用。
            vm.editing = false;
            vm.template_enabled = false;
            assert_eq!(g.hit(r.x + r.w / 2.0, r.y + r.h / 2.0, &vm), None);
        }
    }

    #[test]
    fn suggested_models_button_sits_in_toolbar_and_respects_enabled_state() {
        for (w, h) in [(1252.0f32, 920.0f32), (1920.0, 1040.0), (1000.0, 720.0)] {
            let mut vm = sample_vm();
            vm.editing = false;
            vm.template_enabled = true;
            vm.template_label = "DeepSeek".into();
            vm.enabled = EnabledVm::all_enabled();
            let plain = EditorGeometry::new(w, h, &vm, 0.0);
            assert_eq!(plain.suggested_btn, None, "未显示兜底按钮时不分配命中区域");
            vm.suggested_models_label = Some("填入 68 个推荐模型".into());
            let g = EditorGeometry::new(w, h, &vm, 0.0);
            let b = g.suggested_btn.expect("兜底按钮应有几何");
            assert!(b.x >= g.fetch_aside.x && b.right() <= g.fetch_aside.right() + 0.01);
            assert!(b.y >= g.fetch_aside.y && b.bottom() <= g.fetch_aside.bottom() + 0.01);
            assert!(b.x >= g.fetch_btn.right() + 0.01, "{w}×{h}: 兜底按钮压住拉取按钮");
            assert!(b.right() <= g.fetch_aside.right() + 0.01);
            if let Some(sr) = g.fetch_status {
                assert!(b.right() <= sr.x + 0.01, "{w}×{h}: 兜底按钮压住状态文案");
            }
            assert!(g.fetch_aside.h <= plain.fetch_aside.h + 0.01, "{w}×{h}: inline fallback replaces caption and must not grow the card");
            assert!(g.models.bottom() <= g.fetch_aside.y + 0.01);
            let mid = (b.x + b.w / 2.0, b.y + b.h / 2.0);
            assert_eq!(g.hit(mid.0, mid.1, &vm), Some(Hit::UseSuggestedModels));
            vm.enabled.fetch = false;
            assert_eq!(g.hit(mid.0, mid.1, &vm), None, "检测/拉取忙碌时兜底按钮不可点");
        }
    }

    #[test]
    fn template_trigger_fallback_button_and_open_menu_paint_offscreen() {
        use claude_switch::templates;
        for (w, h, scale) in [(1252.0f32, 920.0f32, 1.5f32), (1920.0, 1040.0, 1.0), (1000.0, 720.0, 2.0)] {
            let tpl = templates::find("deepseek").expect("DeepSeek 模板");
            let mut vm = sample_vm();
            vm.editing = false;
            vm.template_enabled = true;
            vm.template_open = true;
            vm.template_label = tpl.name.into();
            vm.template_selected = Some(templates::all().iter().position(|x| x.id == tpl.id).unwrap());
            vm.focus = Some(Focus::EditTemplate);
            vm.hover = Some(Hit::TemplateItem(2));
            vm.pressed = Some(Hit::TemplateItem(2));
            vm.enabled = EnabledVm::all_enabled();
            let g = EditorGeometry::new(w, h, &vm, 0.0);
            let layout = template_menu_layout(g.tpl_select, w, h, 0);
            let mut c = Canvas::new((w * scale).round() as i32, (h * scale).round() as i32, scale);
            c.clear(BG);
            paint_editor(&mut c, &vm, &g);
            paint_template_menu(
                &mut c,
                &layout,
                Some(2),
                Some(2),
                Some(2),
                vm.template_selected,
            );
            // 滚到最底部再画一次，覆盖分组标题/选中勾/滚动条缩略块等分支。
            let bottom = template_menu_layout(g.tpl_select, w, h, layout.max_scroll);
            paint_template_menu(&mut c, &bottom, Some(44), Some(44), None, Some(44));
            // 兜底按钮（Outline + Check 图标）也走一遍真实绘制。
            vm.suggested_models_label = Some(t("editor.use_suggested_models").replace("{n}", "68"));
            vm.hover = Some(Hit::UseSuggestedModels);
            vm.pressed = None;
            let g2 = EditorGeometry::new(w, h, &vm, 0.0);
            paint_editor(&mut c, &vm, &g2);
        }
    }

}
