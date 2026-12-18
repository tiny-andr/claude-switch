//! 编辑页（「编辑供应商：…」/「新增供应商」）绘制。
//!
//! 契约：
//! - 只画编辑页自身：整窗奶油底与暖色晕光、卡片（含 hero / 标题 / lead）、三节表单的左列说明、
//!   输入框底与焦点环、label / hint、认证下拉框外观、复制按钮、模型目录 aside、footer 的错误 /
//!   说明 / 取消 / 保存按钮。不调用 `clear` / `present`，不画 topbar / toast / modal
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

/// 输入框（原生 EDIT 下方）的填充色：`color-mix(in oklab, var(--bg) 48%, var(--surface))`。
/// 控制器在 `WM_CTLCOLOREDIT` 返回的底色必须与它一致（约 `#FDF9F3`）。
pub const INPUT_BG: u32 = mix(BG, SURFACE, 122);
/// 输入框外框圆角（逻辑 px）。painter 把圆角底和描边都画在 `g.name` 等矩形**内侧**：
/// 普通态 1px `BORDER`，聚焦态 1.5px `ACCENT` + 外扩 3px 的 3.5px 半透明光晕。
/// 因此原生 EDIT 应相对 `g.*` 矩形内缩定位（设计稿：单行 `.input { padding: 0 14px }`，
/// 多行 `.textarea { padding: 11px 14px }`，另加 1px 边框即文字起点相对外框 15px）。
pub const INPUT_RADIUS: f32 = 13.0;

const EYEBROW_TEXT: &str = "供应商与模型";
const EYEBROW_PILL: &str = "资料编辑";

const SECTION_NUMS: [&str; 3] = ["01", "02", "03"];
const SECTION_TITLES: [&str; 3] = ["连接信息", "认证凭据", "模型目录"];
const SECTION_DESCS: [&str; 3] = [
    "给供应商起个名字，并填写 Claude Code 要访问的兼容地址。",
    "按供应商的 Anthropic 兼容文档，选择认证方式并填写对应凭据。",
    "手动维护，或从供应商接口拉取列表。第一行模型将作为该供应商的默认选择。",
];

const LABEL_NAME: &str = "供应商名称";
const LABEL_URL: &str = "Base URL";
const LABEL_MODELS_URL: &str = "模型列表地址（OpenAI 兼容，可选）";
const LABEL_AUTH: &str = "认证方式";
const LABEL_KEY: &str = "API Key";
const LABEL_MODELS: &str = "模型 ID（每行一个；第一行为默认选择）";

const AUTH_BEARER: &str = "Bearer 认证（AUTH_TOKEN）";
const AUTH_API_KEY: &str = "API Key 认证（x-api-key）";

const NAME_HINT: &str = "用于区分不同供应商，仅保存在本地。";
const URL_HINT: &str = "勿以 /v1 结尾；Claude Code 会追加 /v1/messages。";
const MODELS_URL_HINT: &str =
    "可填基址（如 https://api.minimax.cn/v1）或完整 /v1/models；只用于本工具拉取模型目录，不会写入 Claude 配置。";

const COPY_LABEL: &str = "复制 Key";
const COPIED_LABEL: &str = "已复制";

const FETCH_CAPTION: &str = "单次响应最多读取 1 MiB，最长等待 15 秒。";

const BTN_CANCEL: &str = "取消";
const BTN_SAVE: &str = "保存供应商";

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

/// Hero 引导语的换行宽度：与 `EditorGeometry` 的估行口径一致——
/// `EDITOR_LEAD_MAX_W.min(hero 内容宽)`。宽屏下封顶在 620px，不被拉成横跨整张卡片的一行；
/// 窄窗口下退化为 hero 内容宽，继续随窗口收缩。
fn hero_lead_width(hero: Rect) -> f32 {
    let pad_x = EDITOR_HERO_PAD_X.max(0.0);
    let inner_w = (hero.w - pad_x * 2.0).max(0.0);
    EDITOR_LEAD_MAX_W.min(inner_w)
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
        let top = card.bottom() - rad;
        c.fill_round_rect(
            Rect::new(card.x + inset, top, w, (card.bottom() + dy - top).max(1.0)),
            rad,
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
    let eb_w = c.tracked_text(EYEBROW_TEXT, eb_x, eb_y, eb_font, on_dark(224), eb_track);

    // readonly-pill「资料编辑」：透明底、1px surface 24% 边、padding 2px 9px、全圆角、
    // 11px Medium / 行高 1.5 / 字距 .08em / surface 80%。与 eyebrow 文案间距 10 + 2(margin-left)。
    let pill_font = body(11.0, Weight::Medium);
    let pill_track = 11.0 * 0.08;
    let pill_tw = tracked_width(c, EYEBROW_PILL, pill_font, pill_track);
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
        EYEBROW_PILL,
        pill_x + 1.0 + 9.0,
        pill_ty,
        pill_font,
        on_dark(204),
        pill_track,
    );

    // 标题：vm.title（「编辑供应商：xxx」或「新增供应商」），Bold，行高 1.27。
    let title_font = body(g.title_font, Weight::Semibold);
    let title_lh = g.title_font * 1.27;
    // 标题可用高度到引导语顶部为止；换行超过几何预留时以省略号收尾，不压住引导语。
    let title_lines = max_lines_for_height(g.lead_y - g.title_y, title_lh);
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

    // 引导语：EDITOR_LEAD，13.5px Regular，行高 21.6，surface 78%。
    // 换行宽度必须与 `EditorGeometry` 估行同源：EDITOR_LEAD_MAX_W.min(内容宽)，
    // 这样宽屏下不会被拉成横跨整张卡片的一行，行数也与几何预留高度一致。
    let lead_w = hero_lead_width(hero);
    let lead_lines = max_lines_for_height(hero.bottom() - g.lead_y, 21.6);
    c.paragraph(
        EDITOR_LEAD,
        x,
        g.lead_y,
        lead_w,
        body(13.5, Weight::Regular),
        on_dark(199),
        21.6,
        lead_lines,
    );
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

/// 左列：section-num 行（14×1 短横线 + Mono 11 Medium 编号）→ h3（17 Bold）→ 描述段落（12.5 Regular）。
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
        SECTION_TITLES[index],
        h3_r,
        body(17.0, Weight::Semibold),
        FG,
        HAlign::Left,
        VAlign::Middle,
    );

    // h3 下 margin-top 5：12.5px Regular / 行高 20.625 / muted，按传入的 head.w 自动换行
    //（左列宽度由几何决定；h3 与编号行同样只依赖 head 的位置与宽度）。
    //
    // 这里必须画完整段落，不能按 head.h 截断：几何用平均字宽估算行数，12.5px 中文在
    // 184px 左列里实际会占 3 行（61.875px），而 head.h 只预留 2 行（41.25px）。左列下方
    // 没有别的绘制，section 的高度由右侧字段列决定（各目标尺寸下都远高于 3 行说明），
    // 因此多出的这一行仍落在本节空白内，不会碰到下一节分隔线。
    let p_y = h3_y + 23.8 + 5.0;
    c.paragraph(
        SECTION_DESCS[index],
        head.x,
        p_y,
        head.w,
        body(12.5, Weight::Regular),
        MUTED,
        20.625,
        usize::MAX,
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
    draw_field_label(c, g.name_label, LABEL_NAME);
    draw_input_frame(c, g.name, INPUT_RADIUS, focus == Some(Focus::EditName));
    draw_hint(c, g.name_hint, NAME_HINT, MUTED);

    draw_field_label(c, g.url_label, LABEL_URL);
    draw_input_frame(c, g.url, INPUT_RADIUS, focus == Some(Focus::EditUrl));
    draw_hint(c, g.url_hint, URL_HINT, MUTED);

    draw_field_label(c, g.models_url_label, LABEL_MODELS_URL);
    draw_input_frame(
        c,
        g.models_url,
        INPUT_RADIUS,
        focus == Some(Focus::EditModelsUrl),
    );
    draw_hint(c, g.models_url_hint, MODELS_URL_HINT, MUTED);

    // ---- 02 认证凭据 ----
    draw_field_label(c, g.auth_label, LABEL_AUTH);
    paint_auth_select(c, vm, g);

    draw_field_label(c, g.key_label, LABEL_KEY);
    paint_copy_button(c, vm, g);
    draw_input_frame(c, g.key, INPUT_RADIUS, focus == Some(Focus::EditKey));
    draw_hint(c, g.key_hint, &vm.key_hint, FG2);

    // ---- 03 模型目录 ----
    draw_field_label(c, g.models_label, LABEL_MODELS);
    draw_input_frame(c, g.models, INPUT_RADIUS, focus == Some(Focus::EditModels));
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
        AUTH_BEARER
    } else {
        AUTH_API_KEY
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

    let label = if vm.copied { COPIED_LABEL } else { COPY_LABEL };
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
    let aside = g.fetch_aside;
    if aside.w <= 2.0 || aside.h <= 2.0 {
        return;
    }
    // CSS：底 color-mix(surface-warm 48%, surface)，边 border-soft，圆角 16。
    let aside_bg = mix(SURFACE_WARM, SURFACE, 122);
    c.fill_round_rect(aside, 16.0, aside_bg);
    c.stroke_round_rect(aside, 16.0, BORDER_SOFT, 1.0);

    // ---- 拉取 / 取消拉取按钮 ----
    let b = g.fetch_btn;
    if b.w > 2.0 && b.h > 2.0 {
        let st = BtnState::under(aside_bg)
            .disabled(!vm.enabled.fetch)
            .hover(vm.hover == Some(Hit::FetchModels))
            .pressed(vm.pressed == Some(Hit::FetchModels))
            .focused(vm.focus == Some(Focus::FetchModels));
        if vm.fetching {
            // 忙碌态：Soft（is-active），隐藏云图标，图标位画 16px 加载环；文案取 vm.fetch_label
            //（「取消拉取」/「正在取消…」）。不可取消时按钮整体降为禁用透明度。
            draw_button(
                c,
                b,
                ButtonStyle::Soft,
                None,
                &vm.fetch_label,
                14.0,
                16.0,
                8.0,
                16.0,
                13.0,
                &st,
            );
            // draw_button 无图标时把文字单独居中；这里按它的 start_x 公式反推文字起点，
            // 把加载环贴在文字左侧（icon16 + gap8），视觉上与带图标时一致。
            let font = body(14.0, Weight::Medium);
            let tw = c.text_width(&vm.fetch_label, font);
            let text_x = b.x + 15.0f32.max((b.w - tw) / 2.0);
            let sr = Rect::new(text_x - 8.0 - 16.0, b.cy() - 8.0, 16.0, 16.0);
            let col = if vm.enabled.fetch {
                FG2
            } else {
                apply_opacity(FG2, aside_bg, 0.42)
            };
            icons::draw_spinner(c, sr, col, 1.8, vm.spin_angle);
        } else {
            // 常态：Outline，白底卡面，Cloud 18 + vm.fetch_label（「拉取模型列表」）。
            draw_button(
                c,
                b,
                ButtonStyle::Outline,
                Some(Icon::Cloud),
                &vm.fetch_label,
                14.0,
                18.0,
                8.0,
                16.0,
                13.0,
                &st,
            );
        }
    }

    // ---- 拉取状态行 ----
    if let Some(sr) = g.fetch_status {
        if sr.w > 24.0 && sr.h > 0.0 && !vm.fetch_status.trim().is_empty() {
            // 图标形状随 tone：success → CheckCircle，warning/danger → Alert，info/neutral → Info；
            // 颜色取 tone.icon()（Neutral → MUTED，Info → ACCENT，…）。
            let icon_col = vm.fetch_tone.icon();
            icons::draw(
                c,
                toast_icon(vm.fetch_tone),
                Rect::new(sr.x, sr.y + 4.0, 16.0, 16.0),
                icon_col,
                1.8,
            );
            let text_w = (sr.w - 24.0).max(0.0);
            if text_w > 0.0 {
                // 长状态（供应商返回的错误、超时说明等）在状态 rect 内换行；
                // 实际字形比几何估算多折行时按 rect 高度截断并加省略号，不压到底部说明。
                let max_lines = max_lines_for_height(sr.h, 21.84);
                c.paragraph(
                    &vm.fetch_status,
                    sr.x + 24.0,
                    sr.y,
                    text_w,
                    body(13.0, Weight::Regular),
                    vm.fetch_tone.text(),
                    21.84,
                    max_lines,
                );
            }
        }
    }

    // ---- 底部说明（几何已按底部对齐算好 y；段落行高 17.825）----
    // 文案由控制器按当前表单生成；空/纯空白才回退设计稿默认说明，且与几何估行同源。
    let cap = g.aside_caption;
    if cap.w > 0.0 && cap.h > 0.0 {
        let max_lines = max_lines_for_height(cap.h, 17.825);
        c.paragraph(
            fetch_caption_text(vm),
            cap.x,
            cap.y,
            cap.w,
            body(11.5, Weight::Regular),
            FG2,
            17.825,
            max_lines,
        );
    }
}

/// 拉取卡片底部说明的展示文案。
///
/// `EditorVm::fetch_caption` 非空时原样使用（不裁剪首尾空白，避免与几何估行不一致）；
/// 为空或仅空白时回退到设计稿默认说明 [`FETCH_CAPTION`]（与 `EditorGeometry` 的
/// `trim().is_empty()` 判定保持同一规则）。
fn fetch_caption_text(vm: &EditorVm) -> &str {
    if vm.fetch_caption.trim().is_empty() {
        FETCH_CAPTION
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
            EDITOR_NOTE,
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
            BTN_CANCEL,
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
            BTN_SAVE,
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
        assert_eq!(fetch_caption_text(&vm), FETCH_CAPTION);
        for blank in ["   ", "\t", "\n", " \t\r\n "] {
            vm.fetch_caption = blank.to_string();
            assert_eq!(
                fetch_caption_text(&vm),
                FETCH_CAPTION,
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
            fetch_status: "点击按钮后，才会按当前连接信息请求模型目录。".into(),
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
            // 内容（左列说明 + 字段区）始终在卡片 32px 内边距以内，不横向溢出。
            assert!(g.s1_head.x >= g.card.x + 32.0 - 0.01, "{w}×{h}: s1_head 越过左侧内边距");
            assert!(g.s1_fields.x >= g.s1_head.right() - 0.01, "{w}×{h}: 字段区压住左列说明");
            assert!(g.s1_fields.right() <= g.card.right() - 32.0 + 0.01, "{w}×{h}: 字段区越过右侧内边距");
            assert!(g.s2_fields.right() <= g.card.right() - 32.0 + 0.01);
            assert!(g.s3_fields.right() <= g.card.right() - 32.0 + 0.01);
            // 三节内的字段都落在各自 fields 列内（没有旧固定宽度残留导致的越界）。
            assert!(g.name.x >= g.s1_fields.x - 0.01 && g.url.right() <= g.s1_fields.right() + 0.01);
            assert!(g.models_url.right() <= g.s1_fields.right() + 0.01);
            assert!(g.auth.x >= g.s2_fields.x - 0.01 && g.key.right() <= g.s2_fields.right() + 0.01);
            assert!(g.models.right() <= g.s3_fields.right() + 0.01);
            assert!(g.fetch_aside.right() <= g.s3_fields.right() + 0.01);
            // footer 的按钮不越出卡片右侧内边距。
            assert!(g.save_btn.right() <= g.card.right() - 32.0 + 0.01, "{w}×{h}: 保存按钮越界");
            assert!(g.cancel_btn.x >= g.card.x + 32.0 - 0.01);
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
        // 左列说明保持设计宽度，不随窗口被拉伸。
        assert!((g_wide.s1_head.w - g_narrow.s1_head.w).abs() < 0.01);
        assert!((g_wide.s1_head.w - 184.0).abs() < 0.01);
        // 窄窗下字段列仍为正宽，未折叠成负值。
        let g_small = EditorGeometry::new(960.0, 700.0, &vm, 0.0);
        assert!(g_small.url.w > 100.0 && g_small.models.w > 100.0 && g_small.fetch_aside.w >= 200.0);
        assert!(g_small.auth.w > 100.0 && g_small.key.w > 100.0);
    }

    #[test]
    fn lead_copy_is_capped_and_tracks_available_width() {
        let vm = sample_vm();
        for w in [960.0f32, 1252.0, 1920.0, 3840.0] {
            let g = EditorGeometry::new(w, 1040.0, &vm, 0.0);
            let lead_w = hero_lead_width(g.hero);
            let expected = EDITOR_LEAD_MAX_W.min(g.hero.w - EDITOR_HERO_PAD_X * 2.0);
            assert!((lead_w - expected).abs() < 0.01, "{w}: lead_w={lead_w} expected={expected}");
            // 宽屏（≥1920）下引导语宽度不超过 hero 的一半，不横跨整张卡片。
            if w >= 1920.0 {
                assert!(lead_w <= g.hero.w * 0.5 + 0.01, "{w}: lead 过宽 {lead_w} / hero {}", g.hero.w);
            }
            // 任何宽度下都不超出 hero 的文字内容区。
            assert!(lead_w <= g.hero.w - EDITOR_HERO_PAD_X * 2.0 + 0.01);
        }
        // 窄于封顶值 + 两侧留白时，换行宽度退化为 hero 内容宽，与几何估行一致。
        let tiny = Rect::new(16.0, 0.0, 500.0, 160.0);
        let expected = 500.0 - EDITOR_HERO_PAD_X * 2.0;
        assert!((hero_lead_width(tiny) - expected).abs() < 0.01);
        assert!(hero_lead_width(tiny) < EDITOR_LEAD_MAX_W);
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
                assert!(sr.y >= g.fetch_btn.bottom() + 0.01);
                let lines = max_lines_for_height(sr.h, 21.84);
                let text_bottom = sr.y + lines as f32 * 21.84;
                assert!(text_bottom <= g.aside_caption.y + 0.01, "{w}×{h}: 状态文本溢出到说明区");
            }
            assert!(g.aside_caption.x >= g.fetch_aside.x - 0.01);
            assert!(g.aside_caption.right() <= g.fetch_aside.right() + 0.01);
            assert!(g.aside_caption.bottom() <= g.fetch_aside.bottom() + 0.01);
            assert!(g.fetch_aside.right() <= g.models.x + 0.01 || g.models.right() <= g.fetch_aside.x + 0.01);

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
        // 带 max_lines 保护的自绘段落用真实 GDI 测量确认正常文案在三个目标尺寸下没有被
        // 几何低估而提前出现省略号（测量高度 <= 几何预留高度）；左列三节说明不截断，
        // 另行确认其完整高度仍落在各自 section 内、不碰下一节。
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
            if title_need > g.lead_y - g.title_y + 0.01 {
                issues.push(format!(
                    "{w}×{h}: 标题需要 {title_need}，几何只预留 {}",
                    g.lead_y - g.title_y
                ));
            }
            let lead_need = c.measure_paragraph(
                EDITOR_LEAD,
                hero_lead_width(g.hero),
                body(13.5, Weight::Regular),
                21.6,
            );
            if lead_need > g.hero.bottom() - g.lead_y + 0.01 {
                issues.push(format!(
                    "{w}×{h}: 引导语需要 {lead_need}，几何只预留 {}",
                    g.hero.bottom() - g.lead_y
                ));
            }
            for (i, (head, sec)) in [g.s1_head, g.s2_head, g.s3_head]
                .into_iter()
                .zip([g.sec1, g.sec2, g.sec3])
                .enumerate()
            {
                let need = c.measure_paragraph(
                    SECTION_DESCS[i],
                    head.w,
                    body(12.5, Weight::Regular),
                    20.625,
                );
                let p_y = head.y + 20.5 + 23.8 + 5.0;
                assert!(
                    p_y + need <= sec.bottom() + 0.01,
                    "{w}×{h}: 第 {} 节说明完整高度 {need} 溢出 section（余量 {}）",
                    i + 1,
                    sec.bottom() - p_y
                );
            }
            for (name, r, text) in [
                ("name_hint", g.name_hint, NAME_HINT),
                ("url_hint", g.url_hint, URL_HINT),
                ("models_url_hint", g.models_url_hint, MODELS_URL_HINT),
                ("key_hint", g.key_hint, vm.key_hint.as_str()),
            ] {
                let need = c.measure_paragraph(text, r.w, body(12.0, Weight::Regular), 18.6);
                if need > r.h + 0.01 {
                    issues.push(format!("{w}×{h}: {name} 需要 {need}，预留 {}", r.h));
                }
            }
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
                EDITOR_NOTE,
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
}
