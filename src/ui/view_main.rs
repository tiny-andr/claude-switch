//! 主页面绘制：Claude 模型切换器（「咖啡工坊」风格）。
//!
//! 入口 [`paint_main`] 负责整页自绘（背景、顶栏、Hero 当前配置卡、三栏工作台、
//! 底部 command deck）。所有文案来自 [`MainVm`]，所有坐标来自
//! [`MainGeometry`]；按钮、焦点环、hero 背景复用 `view_common`，保证与
//! 编辑页一致。本模块不调用 `clear`/`present`，也不绘制 toast / modal / 原生 EDIT。
//! 这是原生桌面窗口：不画浏览器式滚动条（滚动由滚轮与 PageUp/PageDown/Home/End 驱动）。

use super::icons::{self, Icon};
use super::paint::{self, Canvas, Family, Font, HAlign, VAlign, Weight};
use super::theme::*;
use super::view::{
    hero_slots_label_w, hero_stacked, ApplyVisual, ButtonStyle, DetailsVm, Focus, Hit,
    HeroCopyKind, MainGeometry, MainVm, ProviderRowVm, Tone, HERO_COL_GAP, HERO_DETAIL_ROW_H,
    HERO_EYEBROW_H, HERO_PAD_X, HERO_SLOT_H, HERO_SLOTS_TOP_GAP, HERO_STACK_GAP,
};
use claude_switch::i18n::{t, tf, tnf};
use super::view_common::{apply_opacity, draw_button, draw_focus_ring, draw_hero_backdrop, on_dark, BtnState};

const HERO_RADIUS: f32 = 24.0;
const WB_RADIUS: f32 = 24.0;

/// command deck 的背景：在卡片 SURFACE 上叠一层 72% 的页面底色。
fn deck_bg() -> u32 {
    mix(BG, SURFACE, 184)
}

// ---------------------------------------------------------------------------
// 入口
// ---------------------------------------------------------------------------

/// 绘制主页面全部内容。
pub fn paint_main(c: &mut Canvas, vm: &MainVm, g: &MainGeometry) {
    paint_page_background(c, g);

    // Hero 卡：柔和落影 + 深咖渐变底（由 view_common 绘制），内容裁剪在圆角内。
    draw_card_shadow(c, g.hero, HERO_RADIUS, &[(8.0, 10.0, 8), (16.0, 16.0, 7), (24.0, 22.0, 5)], FG);
    draw_hero_backdrop(c, g.hero, HERO_RADIUS, false);
    c.push_round_clip(g.hero, HERO_RADIUS);
    paint_hero_content(c, vm, g);
    c.pop_clip();

    // 会话徽章与刷新按钮由 render_frame 统一画在磨砂标题条内（不属于滚动页面）。

    // 工作台卡片：柔影 + 圆角 SURFACE。
    draw_card_shadow(
        c,
        g.workbench,
        WB_RADIUS,
        &[(8.0, 6.0, 10), (16.0, 10.0, 9), (24.0, 14.0, 8), (30.0, 18.0, 4)],
        FG,
    );
    paint_workbench(c, vm, g);
}

// ---------------------------------------------------------------------------
// 通用文字 / 阴影辅助
// ---------------------------------------------------------------------------

/// 字体的自然单元格高度；Display（Georgia）遇到 CJK 回退时取与 Body 的较大值，
/// 避免多行主模型名称的行盒偏小。
fn natural_height(c: &mut Canvas, font: Font, s: &str) -> f32 {
    let mut h = c.line_height(font);
    if !s.is_ascii() && matches!(font.family, Family::Display) {
        h = h.max(c.line_height(Font::new(Family::Body, font.px(), Weight::Regular)));
    }
    h
}

/// 单行带字距文字：`top`/`line_h` 是 CSS 行盒，文字在行盒内垂直居中。
/// 返回带字距的推进宽度（含最后一个字符后的字距，与 CSS letter-spacing 一致）。
fn tracked_line(
    c: &mut Canvas,
    s: &str,
    x: f32,
    top: f32,
    line_h: f32,
    font: Font,
    color: u32,
    tracking: f32,
) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    let nat = natural_height(c, font, s);
    c.tracked_text(s, x, top + (line_h - nat) / 2.0, font, color, tracking)
}

/// 带字距的实测行宽（含 tracking 的推进）。
fn line_advance(c: &mut Canvas, s: &str, font: Font, tracking: f32) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    let n = s.chars().count() as f32;
    c.text_width(s, font) + tracking * n.max(1.0)
}

/// 单行截断的带字距文字（可保留半透明色）。`Canvas::text_ellipsis` 的半透明路径
/// 以黑底临时位图做 AlphaBlend，会在大字号/深色 hero 上留下矩形底，因此 hero 内
/// 的 surface 半透明单行文本统一走 `tracked_text`，超宽时自行截断并补省略号。
fn tracked_fit(c: &mut Canvas, s: &str, font: Font, max_w: f32, tracking: f32) -> String {
    if s.is_empty() || line_advance(c, s, font, tracking) <= max_w {
        return s.to_string();
    }
    let ell = "…";
    let ell_w = c.text_width(ell, font) + tracking;
    let budget = (max_w - ell_w).max(0.0);
    let mut out = String::new();
    let mut used = 0.0f32;
    for ch in s.chars() {
        let mut buf = [0u8; 4];
        let piece = ch.encode_utf8(&mut buf);
        let w = c.text_width(piece, font) + tracking;
        if used + w > budget + 0.01 {
            break;
        }
        used += w;
        out.push(ch);
    }
    out.push('…');
    out
}

/// 支持字距的多行段落（替代 `Canvas::paragraph`，以便 glyph 级字距与逐行垂直居中）。
/// 返回 `(绘制行数, 最后一行宽度)`。`max_lines` 传 `usize::MAX` 表示不限；
/// 超过上限时最后一行用 ellipsis 截断。
fn tracked_paragraph(
    c: &mut Canvas,
    s: &str,
    x: f32,
    y: f32,
    width: f32,
    font: Font,
    color: u32,
    line_h: f32,
    tracking: f32,
    max_lines: usize,
) -> (usize, f32) {
    if s.is_empty() || max_lines == 0 || width <= 0.0 {
        return (0, 0.0);
    }
    let mut lines = wrap_measured(c, s, width, font, tracking);
    let truncated = lines.len() > max_lines;
    if truncated {
        lines.truncate(max_lines);
    }
    if lines.is_empty() {
        return (0, 0.0);
    }
    let total = lines.len();
    let mut last_w = 0.0f32;
    for (i, line) in lines.iter().enumerate() {
        let top = y + i as f32 * line_h;
        let w = line_advance(c, line, font, tracking);
        last_w = w;
        if truncated && i + 1 == total {
            let shown = format!("{line}…");
            let nr = Rect::new(x, top, width, line_h);
            c.text_ellipsis(&shown, nr, font, color, HAlign::Left, VAlign::Middle);
        } else {
            let nat = natural_height(c, font, line);
            c.tracked_text(line, x, top + (line_h - nat) / 2.0, font, color, tracking);
        }
    }
    (total, last_w)
}

/// 按 Canvas 的真实字宽（含字距）折行；hero 先据此量出实际行数，再决定可画几行。
fn wrap_measured(c: &mut Canvas, s: &str, width: f32, font: Font, tracking: f32) -> Vec<String> {
    if s.is_empty() || !(width > 0.0) {
        return Vec::new();
    }
    let mut measure = |line: &str| -> f32 {
        if line.is_empty() {
            return 0.0;
        }
        let n = line.chars().count() as f32;
        c.text_width(line, font) + tracking * (n - 1.0).max(0.0)
    };
    paint::wrap_lines(s, width, usize::MAX, &mut measure)
}

/// 向下偏移的叠层柔影（模拟 CSS 的较大 blur 阴影；只从卡片下缘溢出可见部分）。
///
/// 阴影层完全位于不透明卡片之下，只有卡片底边以下的 dy 像素可见。早期实现每层都填满
/// 整张卡片大小的圆角矩形，GDI+ 为看不见的 95% 面积做抗锯齿合成（工作台 4 层约 10ms/帧）。
/// 现在每层只画「卡片底边往上一段圆角到阴影底边」的窄带：底边位置与底部圆角半径不变，
/// 可见阴影逐像素一致，绘制面积从整卡高度降到约 25–45px。
fn draw_card_shadow(c: &mut Canvas, r: Rect, radius: f32, layers: &[(f32, f32, u8)], tone: u32) {
    for &(dy, inset, alpha) in layers {
        let w = (r.w - 2.0 * inset).max(1.0);
        let rad = (radius - inset * 0.5).max(6.0).min(w * 0.5 - 0.01).max(0.0);
        let bottom = r.bottom() + dy;
        // 旧版窄带高 rad+dy，fill 的半径 clamp 实际生效的是 min(rad, (rad+dy)/2)；保留这个
        // 底部可见半径，避免顺手改变阴影浓度分布。连续曲率圆角的上下两角都要占 E·r，
        // 整条轮廓至少需要 2E·r 高：把带顶抬到阴影底边之上 2E·r，多出的上部始终被不透明卡片
        // 盖住，可见的底缘与卡片外轮廓使用同一套连续曲率。+0.01 吸收 f32 舍入，防止刚好贴合时
        // 被判为“不宽松”而退回圆弧。
        let visible_r = rad.min((rad + dy) * 0.5).min(w * 0.5);
        let band_h = (2.0 * paint::continuous_corner_reach(visible_r) + 0.01).max(1.0);
        let band = Rect::new(r.x + inset, bottom - band_h, w, band_h);
        c.fill_round_rect(band, visible_r, argb(alpha, tone));
    }
}

// ---------------------------------------------------------------------------
// A. 页面背景
// ---------------------------------------------------------------------------

fn paint_page_background(c: &mut Canvas, g: &MainGeometry) {
    // 外壳已把霜面底图贴进画布时保留它，只叠加半透明暖晕；独立调用（单测/无外壳回退）
    // 才用不透明奶油底。
    if !c.has_base() {
        c.clear(BG);
    }
    let vp = Rect::new(0.0, 0.0, g.width.max(0.0), g.height.max(0.0));
    if vp.w <= 0.0 || vp.h <= 0.0 {
        return;
    }
    c.push_clip(vp);

    // ---- 整窗宽的顶部暖色晕光 ----
    // 不再围绕固定 1180 容器：中心、椭圆半径都随窗口宽度放大，横跨整个右半屏。
    // Canvas 无径向渐变 API，用同心椭圆以固定增量 alpha 叠出等效渐变（与编辑页一致）。
    // 累积 alpha 公式在减少层数后保持峰值不变；GDI+ 每层都是独立抗锯齿填充，
    // 44×72 点的同心椭圆在每次重绘里约占 3–4ms，24×48 点视觉等价（峰谷差 <1/255 的过渡带更平滑）。
    const STEPS: usize = 24;
    const FADE_END: f32 = 0.68;
    const PEAK: f32 = 0.72;
    const SEGMENTS: usize = 48;
    let cx = g.width * 0.86;
    let rx = (g.width * 0.78).max(760.0);
    let ry = (g.width * 0.37).clamp(460.0, 980.0);
    let cy = -ry * 0.35;
    let step_alpha = 1.0 - (1.0 - PEAK).powf(1.0 / STEPS as f32);
    let a = (step_alpha * 255.0).round().clamp(1.0, 255.0) as u8;
    let col = argb(a, SURFACE_WARM);
    let mut pts: Vec<(f32, f32)> = Vec::with_capacity(SEGMENTS);
    for k in 0..STEPS {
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

    // ---- 淡装饰弧线 ----
    // 主弧线与 hero 右上角的咖啡环同心、半径更大，从卡片外缘延伸到工具条背景；
    // 工作台右下再落一组更淡的弧线，在窗口边缘露出。它们都锚定在 g 的卡片矩形上，
    // 因而随页面滚动自然移出视口；上面的整窗晕光固定在视口顶部，不随滚动跳动。
    let hero = g.hero;
    if hero.w > 0.0 && hero.h > 0.0 {
        let hx = hero.right() - 87.0;
        let hy = hero.y + 27.0;
        for &(radius, alpha) in &[(332.0f32, 18u8), (386.0, 11), (452.0, 7)] {
            c.stroke_circle(hx, hy, radius, argb(alpha, ACCENT), 1.0);
        }
    }
    let wb = g.workbench;
    if wb.w > 0.0 && wb.h > 0.0 {
        let wx = wb.right() - 56.0;
        let wy = wb.bottom() - 56.0;
        for &(radius, alpha) in &[(196.0f32, 13u8), (252.0, 9), (316.0, 6)] {
            c.stroke_circle(wx, wy, radius, argb(alpha, ACCENT), 1.0);
        }
    }
    c.pop_clip();
}

// ---------------------------------------------------------------------------
// B. 顶栏
// ---------------------------------------------------------------------------

fn badge_palette(tone: Tone) -> (u32, u32, u32, u32, u32) {
    // (圆点, 底, 边, 文字, 光晕)
    match tone {
        Tone::Error => (
            DANGER,
            mix(DANGER, SURFACE, 15),
            mix(DANGER, BORDER_SOFT, 61),
            0xFF84322E,
            argb(41, DANGER),
        ),
        Tone::Warning => (
            WARN,
            mix(WARN, SURFACE, 18),
            mix(WARN, BORDER_SOFT, 71),
            0xFF7C5327,
            argb(46, WARN),
        ),
        _ => (SUCCESS, SURFACE, BORDER_SOFT, FG2, argb(41, SUCCESS)),
    }
}

/// Hero eyebrow 行右侧的「刷新」按钮（深咖底上的半透明暖光胶囊）。
///
/// 会话状态徽标已从标题栏移除；刷新按钮挪到「当前 Claude 配置 · 只读」之后。
/// 颜色直接叠在深色 Hero 上：常态用很轻的磨砂提亮 + 暖白文字；悬停/按下逐级提亮；
/// Key 检测期间显示旋转指示并禁用；应用写入期间随其他操作锁定变暗。
fn paint_refresh_button(c: &mut Canvas, vm: &MainVm, g: &MainGeometry) {
    let r = g.refresh_btn;
    if r.w <= 1.0 || r.h <= 1.0 {
        return;
    }
    const FONT_SIZE: f32 = 13.0;
    const ICON_SIZE: f32 = 16.0;
    const GAP: f32 = 6.0;
    const PAD_X: f32 = 11.0;
    let label_font = Font::new(Family::Body, FONT_SIZE, Weight::Medium);
    let radius = r.h / 2.0;
    let checking = vm.checking;
    let enabled = vm.enabled.refresh && !checking;
    let hover = enabled && vm.hover == Some(Hit::Refresh);
    let pressed = enabled && vm.pressed == Some(Hit::Refresh);

    let (bg, border, fg) = if checking {
        // 检测中：刷新动作不可用，但保留可见的旋转反馈。
        (on_dark(13), on_dark(46), 0xFFD9D0C6)
    } else if !vm.enabled.refresh {
        (on_dark(8), on_dark(24), 0xFF9D938A)
    } else if pressed {
        (on_dark(50), on_dark(112), HERO_TEXT)
    } else if hover {
        (on_dark(34), on_dark(92), HERO_TEXT)
    } else {
        (on_dark(19), on_dark(58), 0xFFF3ECE3)
    };
    c.fill_round_rect(r, radius, bg);
    c.stroke_round_rect(r, radius, border, 1.0);

    let label = t("btn.refresh");
    let tw = c.text_width(label, label_font);
    let content_w = ICON_SIZE + GAP + tw;
    let start_x = r.x + (PAD_X - 1.0).max((r.w - content_w) / 2.0);
    if checking {
        let sr = Rect::new(start_x, r.cy() - ICON_SIZE / 2.0, ICON_SIZE, ICON_SIZE);
        icons::draw_spinner(c, sr, 0xFFF0D9C1, 1.8, vm.spin_angle);
    } else {
        let ir = Rect::new(start_x, r.cy() - ICON_SIZE / 2.0, ICON_SIZE, ICON_SIZE);
        icons::draw(c, Icon::Refresh, ir, fg, 1.8);
    }
    let tr = Rect::new(start_x + ICON_SIZE + GAP, r.y, tw + 4.0, r.h);
    c.text(label, tr, label_font, fg, HAlign::Left, VAlign::Middle);
    if vm.focus == Some(Focus::Refresh) && enabled {
        // 深咖底上用暖金浅色焦点环，保持清晰又不突兀。
        draw_focus_ring(c, r, radius, argb(190, 0xFFF4D8A8));
    }
}

// ---------------------------------------------------------------------------
// C. Hero 当前配置卡
// ---------------------------------------------------------------------------

fn paint_hero_content(c: &mut Canvas, vm: &MainVm, g: &MainGeometry) {
    let hero = g.hero;
    let inner_x = hero.x + HERO_PAD_X;

    // ---- eyebrow 行：「当前 Claude 配置」+ 只读小胶囊 ----
    let eb_y = g.hero_eyebrow_y;
    let eb_h = HERO_EYEBROW_H;
    // 前导线：18×1.5，圆角，surface 58%。
    c.fill_round_rect(Rect::new(inner_x, eb_y + eb_h / 2.0 - 0.75, 18.0, 1.5), 0.75, on_dark(148));
    let eb_font = Font::new(Family::Body, 11.5, Weight::Medium);
    let eb_x = inner_x + 18.0 + 9.0;
    let eb_w = tracked_line(c, t("hero.current_config"), eb_x, eb_y, eb_h, eb_font, on_dark(222), 1.05);
    let pill_font = Font::new(Family::Body, 10.5, Weight::Medium);
    let pill_tw = line_advance(c, t("tag.read_only"), pill_font, 0.8);
    let pill_w = pill_tw + 17.0;
    let pill_h = 19.0f32;
    let pill = Rect::new(eb_x + eb_w + 10.0, eb_y + (eb_h - pill_h) / 2.0, pill_w, pill_h);
    c.fill_round_rect(pill, pill_h / 2.0, on_dark(20));
    c.stroke_round_rect(pill, pill_h / 2.0, on_dark(61), 1.0);
    tracked_line(c, t("tag.read_only"), pill.x + 8.5, pill.y, pill.h, pill_font, on_dark(215), 0.8);

    // 刷新按钮紧跟在只读胶囊右侧，位于同一条 eyebrow 行上。
    paint_refresh_button(c, vm, g);

    // ---- 可选槽位提示条（未完成写入等警告） ----
    if let (Some(r), Some(warning)) = (g.hero_warning, vm.hero.warning.as_deref()) {
        if !warning.is_empty() && r.w > 20.0 && r.h > 10.0 {
            c.fill_round_rect(r, 12.0, mix(WARN, FG, 41));
            c.stroke_round_rect(r, 12.0, argb(117, WARN), 1.0);
            let ir = Rect::new(r.x + 12.0, r.y + 10.5, 16.0, 16.0);
            icons::draw(c, Icon::Alert, ir, 0xFFE9B872, 1.8);
            let wf = Font::new(Family::Body, 13.0, Weight::Regular);
            let tw = (r.w - 48.0).max(20.0);
            let max_warn_lines = (((r.h - 20.0).max(0.0) / 19.5) + 0.01).floor().max(1.0) as usize;
            c.paragraph(warning, r.x + 36.0, r.y + 10.0, tw, wf, on_dark(236), 19.5, max_warn_lines);
        }
    }

    let grid = g.hero_grid;
    if grid.w <= 80.0 || grid.h <= 1.0 {
        return;
    }
    let stacked = g.hero_stacked || hero_stacked(g.app_w);
    let left_w = if stacked { grid.w } else { g.hero_details.x - grid.x - HERO_COL_GAP };
    let model_top = grid.y;

    // ---- 左列（窄屏为上方）：主模型，Georgia 展示体但字号克制 ----
    let design_px = g.hero_model_px.max(12.0);
    let design_lh = design_px * 1.12;
    let lines_at = |c: &mut Canvas, px: f32| -> usize {
        let font = Font::new(Family::Display, px, Weight::Regular);
        wrap_measured(c, &vm.hero.model, left_w.max(40.0), font, -0.018 * px).len().max(1)
    };
    let design_lines = lines_at(c, design_px);
    let mut model_px = design_px;
    let mut model_lines = design_lines;
    if design_lines > 1 {
        // 只差一点就能单行放下时最多缩到 86%，避免模型名末尾被挤到孤行。
        let min_px = (design_px * 0.86).max(20.0).min(design_px);
        if lines_at(c, min_px) == 1 {
            let (mut lo, mut hi) = (min_px, design_px);
            for _ in 0..16 {
                let mid = (lo + hi) / 2.0;
                if lines_at(c, mid) <= 1 {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            model_px = lo;
            model_lines = 1;
        }
    }
    let model_lh = model_px * 1.12;
    let allowed_lines = (((grid.h - if stacked { g.hero_details.h + HERO_STACK_GAP } else { 0.0 }).max(model_lh)) / model_lh + 0.02)
        .floor()
        .max(1.0) as usize;
    let shown_lines = model_lines.min(allowed_lines.max(1));
    // 几何里按设计字号预留了 model_lines 行；实际若因缩小字号变成单行，直接顶对齐即可。
    let _ = design_lh;
    let model_font = Font::new(Family::Display, model_px, Weight::Regular);
    let model_track = -0.018 * model_px;
    tracked_paragraph(
        c,
        &vm.hero.model,
        grid.x,
        model_top,
        left_w,
        model_font,
        HERO_TEXT,
        model_lh,
        model_track,
        shown_lines,
    );

    // ---- 右侧（窄屏为下方）：Base URL / Auth Key，值单行截断，Copy 固定在右缘 ----
    let d = g.hero_details;
    if d.w > 60.0 && d.h > 1.0 {
        let label_font = Font::new(Family::Body, 11.0, Weight::Medium);
        let value_font = Font::new(Family::Mono, 11.5, Weight::Regular);
        let label_track = 0.33f32;
        for (i, (label, value, value_rect, copy_rect, kind)) in [
            (t("field.base_url"), vm.hero.base_url.as_str(), g.hero_base_value, g.hero_copy_base, HeroCopyKind::BaseUrl),
            (t("hero.auth_key"), vm.hero.auth_text.as_str(), g.hero_auth_value, g.hero_copy_auth, HeroCopyKind::AuthKey),
        ].into_iter().enumerate() {
            let _ = i;
            tracked_line(c, label, d.x, value_rect.y, HERO_DETAIL_ROW_H, label_font, on_dark(168), label_track);
            let shown = tracked_fit(c, value, value_font, value_rect.w, 0.0);
            tracked_line(c, &shown, value_rect.x, value_rect.y, HERO_DETAIL_ROW_H, value_font, on_dark(244), 0.0);
            let enabled = match kind { HeroCopyKind::BaseUrl => vm.hero.can_copy_base, HeroCopyKind::AuthKey => vm.hero.can_copy_key };
            let copied = vm.hero.copied == Some(kind);
            let hit = match kind { HeroCopyKind::BaseUrl => Hit::CopyBaseUrl, HeroCopyKind::AuthKey => Hit::CopyAuthKey };
            let focus = match kind { HeroCopyKind::BaseUrl => Focus::CopyBaseUrl, HeroCopyKind::AuthKey => Focus::CopyAuthKey };
            paint_hero_copy(c, copy_rect, copied, enabled, vm.hover == Some(hit), vm.pressed == Some(hit), vm.focus == Some(focus));
        }
    }

    // ---- 可选槽位：左侧小标题 + 右侧紧凑键值格 ----
    if let Some(area) = g.hero_slots {
        // 顶部分隔线：位于槽位区上方 HERO_SLOTS_TOP_GAP。
        c.fill_rect(
            Rect::new(area.x, area.y - HERO_SLOTS_TOP_GAP - 0.5, area.w, 1.0),
            on_dark(33),
        );
        let f_strong = Font::new(Family::Body, 12.0, Weight::Medium);
        let strong_lh = 17.0f32;
        tracked_line(c, t("hero.optional_slots"), area.x, area.y, strong_lh, f_strong, on_dark(224), 0.0);
        let f_small = Font::new(Family::Body, 10.5, Weight::Regular);
        let small_lh = 15.0f32;
        let small_y = area.y + strong_lh + 1.0;
        let label_avail = hero_slots_label_w();
        let hint = t("hero.optional_slots_hint");
        if c.text_width(hint, f_small) <= label_avail {
            tracked_line(c, hint, area.x, small_y, small_lh, f_small, on_dark(150), 0.0);
        } else {
            let sr = Rect::new(area.x, small_y, label_avail, small_lh);
            c.text_ellipsis(hint, sr, f_small, on_dark(150), HAlign::Left, VAlign::Middle);
        }

        let f_key = Font::new(Family::Mono, 10.0, Weight::Regular);
        let f_val = Font::new(Family::Mono, 11.5, Weight::Regular);
        for (i, (key, value)) in vm.hero.slots.iter().enumerate() {
            let Some(r) = g.hero_slot_rects.get(i).copied() else { break };
            if r.w <= 1.0 {
                continue;
            }
            let key_track = 0.08f32;
            let key_lh = 14.0f32;
            let shown_key = tracked_fit(c, key, f_key, r.w, key_track);
            tracked_line(c, &shown_key, r.x, r.y, key_lh, f_key, on_dark(162), key_track);
            let val_top = r.y + 15.0;
            let shown_val = tracked_fit(c, value, f_val, r.w, 0.0);
            tracked_line(c, &shown_val, r.x, val_top, HERO_SLOT_H - 15.0, f_val, on_dark(238), 0.0);
        }
    }
}

/// Inline dark-surface copy control. Its rect is fixed-width and right-anchored in geometry;
/// only the label/icon changes for the 1.5 s copied confirmation, so the value never reflows.
fn paint_hero_copy(c: &mut Canvas, r: Rect, copied: bool, enabled: bool, hover: bool, pressed: bool, focused: bool) {
    if r.w <= 1.0 || r.h <= 1.0 { return; }
    const GREEN: u32 = 0xFFA8E6AE;
    let (bg, border, fg) = if copied {
        (argb(38, GREEN), argb(146, GREEN), GREEN)
    } else if !enabled {
        (on_dark(9), on_dark(24), on_dark(104))
    } else if pressed {
        (on_dark(72), on_dark(124), HERO_TEXT)
    } else if hover {
        (on_dark(46), on_dark(96), HERO_TEXT)
    } else {
        (on_dark(24), on_dark(62), on_dark(232))
    };
    let radius = 8.0f32;
    c.fill_round_rect(r, radius, bg);
    c.stroke_round_rect(r, radius, border, 1.0);
    let font = Font::new(Family::Body, 11.5, Weight::Medium);
    let label = if copied { t("btn.copied") } else { t("btn.copy") };
    let tw = c.text_width(label, font);
    let icon = 14.0f32;
    let gap = 5.0f32;
    let start = r.x + ((r.w - icon - gap - tw) / 2.0).max(7.0);
    icons::draw(c, if copied { Icon::Check } else { Icon::Copy }, Rect::new(start, r.cy() - icon / 2.0, icon, icon), fg, 1.8);
    c.text(label, Rect::new(start + icon + gap, r.y, tw + 3.0, r.h), font, fg, HAlign::Left, VAlign::Middle);
    if focused && enabled { draw_focus_ring(c, r, radius, argb(190, 0xFFF4D8A8)); }
}

// ---------------------------------------------------------------------------
// D. Workbench 容器
// ---------------------------------------------------------------------------

fn paint_workbench(c: &mut Canvas, vm: &MainVm, g: &MainGeometry) {
    let wb = g.workbench;
    c.fill_round_rect(wb, WB_RADIUS, SURFACE);

    // command deck 的底色铺在卡片底部圆角内（裁剪到工作台圆角后再填矩形）。
    let d_bg = deck_bg();
    c.push_round_clip(wb, WB_RADIUS);
    c.fill_rect(g.deck, d_bg);
    c.pop_clip();

    paint_wb_head(c, vm, g);

    // 三栏上边线 + 两条竖分隔线。
    let grid = g.wb_grid;
    c.fill_rect(Rect::new(grid.x, grid.y, grid.w, 1.0), BORDER_SOFT);
    // 竖线按相邻两列的真实边界落笔（拉伸后 g.wb_grid 与三列同高，分隔线贯穿整张卡片）。
    let sep_prov_models = g.providers_col.right().clamp(grid.x, grid.right());
    let sep_models_details = g.models_col.right().clamp(grid.x, grid.right());
    for sep in [sep_prov_models, sep_models_details] {
        if sep > grid.x && sep < grid.right() {
            c.fill_rect(Rect::new(sep, grid.y, 1.0, grid.h), BORDER_SOFT);
        }
    }

    paint_providers(c, vm, g);
    paint_models(c, vm, g);
    paint_details(c, vm, g);
    paint_deck(c, vm, g, d_bg);

    // 外框 1px 描边压在内容之上，保证 deck 底色不会盖住边框。
    c.stroke_round_rect(wb, WB_RADIUS, BORDER_SOFT, 1.0);
}

fn paint_wb_head(c: &mut Canvas, vm: &MainVm, g: &MainGeometry) {
    let head = g.wb_head;
    let hx = head.x + control::WORKBENCH_INSET;
    let h2_lh = WORKBENCH_TITLE_LH;
    let h2 = Font::new(Family::Body, WORKBENCH_TITLE_PX, Weight::Semibold);
    // 单行标题与右侧新增按钮共用同一条垂直中线；操作由按钮自身说明，不再加第二行导语。
    let ty = head.cy() - h2_lh / 2.0;
    let avail = (g.settings_btn.x - space::S8 - hx).max(0.0);

    let title = t("main.title");
    if avail > 1.0 {
        let title_w = line_advance(c, title, h2, 0.095);
        if title_w <= avail + 0.01 {
            tracked_line(c, title, hx, ty, h2_lh, h2, FG, 0.095);
        } else {
            let shown = tracked_fit(c, title, h2, avail, 0.095);
            tracked_line(c, &shown, hx, ty, h2_lh, h2, FG, 0.095);
        }
    }

    // Settings: same Soft capsule as Add provider, immediately right of the title.
    let mut ss = BtnState::under(SURFACE);
    ss.disabled = !vm.enabled.settings;
    ss.hover = vm.hover == Some(Hit::Settings) && !ss.disabled;
    ss.pressed = vm.pressed == Some(Hit::Settings) && !ss.disabled;
    ss.focused = vm.focus == Some(Focus::Settings);
    draw_button(c, g.settings_btn, ButtonStyle::Soft, Some(Icon::Settings), t("btn.settings"), 14.0, 18.0, 8.0, 16.0, 16.0, &ss);

    // Tools: same Soft capsule immediately to the right of Settings.
    let mut ts = BtnState::under(SURFACE);
    ts.disabled = !vm.enabled.tools;
    ts.hover = vm.hover == Some(Hit::Tools) && !ts.disabled;
    ts.pressed = vm.pressed == Some(Hit::Tools) && !ts.disabled;
    ts.focused = vm.focus == Some(Focus::Tools);
    draw_button(c, g.tools_btn, ButtonStyle::Soft, Some(Icon::Tools), t("btn.tools"), 14.0, 18.0, 8.0, 16.0, 16.0, &ts);

    // 新增供应商：Soft 胶囊。
    let mut st = BtnState::under(SURFACE);
    st.disabled = !vm.enabled.add;
    st.hover = vm.hover == Some(Hit::AddProvider) && !st.disabled;
    st.pressed = vm.pressed == Some(Hit::AddProvider) && !st.disabled;
    st.focused = vm.focus == Some(Focus::AddProvider);
    draw_button(
        c,
        g.add_btn,
        ButtonStyle::Soft,
        Some(Icon::Plus),
        t("btn.add_provider"),
        14.0,
        18.0,
        8.0,
        16.0,
        16.0,
        &st,
    );
}

/// 列头左侧标题（Bold 12.5，字距 .07em）在给定 rect 内垂直居中；窄列超宽时省略截断。
fn draw_column_title(c: &mut Canvas, rect: Rect, title: &str) {
    if rect.w <= 1.0 || rect.h <= 1.0 {
        return;
    }
    let f = Font::new(Family::Body, 12.0, Weight::Medium);
    let shown = tracked_fit(c, title, f, rect.w, 0.80);
    tracked_line(c, &shown, rect.x, rect.y, rect.h, f, FG2, 0.875);
}

/// 列头：左侧标题 + 右侧计数（Mono 11.5，MUTED，右对齐）。
/// 标题可用宽度先扣除实测的计数宽度与 8px 间距，220–300px 的窄列也不会互相压字。
fn draw_column_header(c: &mut Canvas, rect: Rect, title: &str, count: &str) {
    if rect.w <= 1.0 || rect.h <= 1.0 {
        return;
    }
    let f = Font::new(Family::Mono, 11.5, Weight::Regular);
    let count_w = if count.is_empty() { 0.0 } else { c.text_width(count, f) };
    let title_gap = if count.is_empty() { 0.0 } else { 8.0 };
    let title_w = (rect.w - count_w - title_gap).max(0.0);
    if title_w > 1.0 {
        let ft = Font::new(Family::Body, 12.0, Weight::Medium);
        let shown = tracked_fit(c, title, ft, title_w, 0.80);
        tracked_line(c, &shown, rect.x, rect.y, rect.h, ft, MUTED, 0.80);
    }
    if !count.is_empty() {
        let cr = Rect::new(rect.x, rect.y, rect.w, rect.h);
        c.text_ellipsis(count, cr, f, MUTED, HAlign::Right, VAlign::Middle);
    }
}

// ---------------------------------------------------------------------------
// 供应商列
// ---------------------------------------------------------------------------

fn paint_providers(c: &mut Canvas, vm: &MainVm, g: &MainGeometry) {
    let head = g.prov_head;
    // 列头计数按设计规范由当前库实时生成：`${n} 家`，右对齐到列右缘。
    draw_column_header(c, head, t("main.providers_header"), &tnf("main.providers_count", vm.providers.len(), &[]));

    let list = g.prov_list;
    if vm.providers.is_empty() {
        draw_empty_state(
            c,
            list,
            Icon::Inbox,
            t("main.empty_providers_title"),
            t("main.empty_providers_body"),
        );
    } else {
        c.push_clip(list);
        for (i, p) in vm.providers.iter().enumerate() {
            // g.prov_rows 保留全部行的语义（下标即真实索引）；可见性交给几何层的视口裁剪，
            // 这里再自行检查一次相交，绝不把视口外的行画到列头/动作区上。
            let Some(&row) = g.prov_rows.get(i) else { continue };
            if g.visible_prov_row(i).is_none() {
                continue;
            }
            if row.bottom() <= list.y || row.y >= list.bottom() {
                continue;
            }
            paint_provider_row(c, vm, i, p, row);
        }
        c.pop_clip();
    }

    // library-actions：顶部分隔线 + 编辑/删除。编辑按钮始终可见，不再重复提示双击快捷键。
    let act = g.library_actions;
    if act.w > 0.0 {
        c.fill_rect(Rect::new(act.x, act.y, act.w, 1.0), BORDER_SOFT);
    }

    // 编辑
    {
        let mut st = BtnState::under(SURFACE);
        st.disabled = !vm.enabled.edit;
        st.hover = vm.hover == Some(Hit::EditProvider) && !st.disabled;
        st.pressed = vm.pressed == Some(Hit::EditProvider) && !st.disabled;
        st.focused = vm.focus == Some(Focus::EditProvider);
        draw_button(c, g.edit_btn, ButtonStyle::Ghost, Some(Icon::Pencil), t("btn.edit"), 13.0, 16.0, 6.0, 10.0, 10.0, &st);
    }
    // 删除
    {
        let mut st = BtnState::under(SURFACE);
        st.disabled = !vm.enabled.delete;
        st.hover = vm.hover == Some(Hit::DeleteProvider) && !st.disabled;
        st.pressed = vm.pressed == Some(Hit::DeleteProvider) && !st.disabled;
        st.focused = vm.focus == Some(Focus::DeleteProvider);
        draw_button(c, g.delete_btn, ButtonStyle::Ghost, Some(Icon::Trash), t("btn.delete"), 13.0, 16.0, 6.0, 10.0, 10.0, &st);
    }
    }

fn paint_provider_row(c: &mut Canvas, vm: &MainVm, i: usize, p: &ProviderRowVm, row: Rect) {
    let selected = vm.selected_provider == Some(i);
    let current = p.current;
    // 设计稿 .provider-row:disabled { opacity: .42 }，检测期间整行禁用（含悬停/按下态）。
    let disabled = vm.checking;
    let dim = |col: u32| -> u32 { if disabled { apply_opacity(col, SURFACE, 0.42) } else { col } };
    let hover = !disabled && !selected && vm.hover == Some(Hit::ProviderRow(i));
    let pressed = !disabled && vm.pressed == Some(Hit::ProviderRow(i));

    // 两行内容（名称 + 次要信息/当前配置胶囊）居中放在 38px 高的圆角底里；点击槽位由几何层决定。
    // 选中态是暖咖色；当前配置是独立的浅鼠尾草绿状态，两者重叠时保持选中暖底 + 绿色胶囊。
    let bg_h = control::ROW_PROVIDER_BG;
    let bg_r = Rect::new(row.x, row.cy() - bg_h / 2.0, row.w, bg_h);
    if selected {
        let bg = if pressed { mix(0xFFE0CBAE, SURFACE_WARM, 150) } else { SURFACE_WARM };
        c.fill_round_rect(bg_r, 11.0, dim(bg));
        c.stroke_round_rect(bg_r, 11.0, dim(BORDER), 1.0);
    } else if current {
        let bg = if pressed {
            mix(CURRENT_ROW_BORDER, CURRENT_ROW_BG, 170)
        } else if hover {
            mix(CURRENT_ROW_BORDER, CURRENT_ROW_BG, 86)
        } else {
            CURRENT_ROW_BG
        };
        c.fill_round_rect(bg_r, 11.0, dim(bg));
        c.stroke_round_rect(bg_r, 11.0, dim(CURRENT_ROW_BORDER), 1.0);
    } else if pressed {
        c.fill_round_rect(bg_r, 11.0, dim(mix(0xFFE0CBAE, SURFACE, 160)));
    } else if hover {
        c.fill_round_rect(bg_r, 11.0, dim(mix(SURFACE_WARM, SURFACE, 140)));
    }

    // monogram 24×24，圆角 8：选中深咖底反白字；当前配置用淡绿底 + 深绿字；其余奶油底。
    let av_size = control::AVATAR;
    let av = Rect::new(row.x + 8.0, row.cy() - av_size / 2.0, av_size, av_size);
    if selected {
        c.fill_round_rect(av, 8.0, dim(FG));
        c.stroke_round_rect(av, 8.0, dim(FG), 1.0);
    } else if current {
        c.fill_round_rect(av, 8.0, dim(CURRENT_AVATAR_BG));
        c.stroke_round_rect(av, 8.0, dim(CURRENT_PILL_BORDER), 1.0);
    } else {
        c.fill_round_rect(av, 8.0, dim(BG));
        c.stroke_round_rect(av, 8.0, dim(BORDER_SOFT), 1.0);
    }
    if !p.initial.is_empty() {
        let f_av = Font::new(Family::Body, 12.0, Weight::Medium);
        let color = dim(if selected {
            SURFACE
        } else if current {
            CURRENT_TEXT
        } else {
            FG2
        });
        let mut ar = av;
        ar.y -= 0.5;
        c.text(&p.initial, ar, f_av, color, HAlign::Center, VAlign::Middle);
    }

    let cy = row.cy();
    let check_cx = bg_r.right() - 17.0;
    let check_d = 16.0f32;
    let text_x = av.right() + 9.0;
    let text_right = check_cx - check_d / 2.0 - 8.0;
    let avail = (text_right - text_x).max(0.0);

    // 第一行：供应商名称。次要信息移到第二行后，名称独占全部可用宽度，不再和数量互相挤压。
    if avail > 1.0 {
        let name_r = Rect::new(text_x, bg_r.y + 1.0, avail, 18.0);
        c.text_ellipsis(
            &p.name,
            name_r,
            Font::new(Family::Body, 13.0, Weight::Regular),
            dim(FG),
            HAlign::Left,
            VAlign::Middle,
        );
    }

    // 第二行：当前配置显示绿色状态胶囊；其他行保留中性的模型数量说明。
    let sub_y = bg_r.y + 19.0;
    if current {
        let label = t("provider.current_badge");
        let f = Font::new(Family::Body, 11.0, Weight::Medium);
        let tw = c.text_width(label, f);
        let pad_l = 8.0f32;
        let dot_d = 5.0f32;
        let gap = 4.0f32;
        let pad_r = 9.0f32;
        let pill_w = pad_l + dot_d + gap + tw + pad_r;
        if avail >= pill_w {
            let pill_h = 17.0;
            let pill = Rect::new(text_x, sub_y, pill_w, pill_h);
            c.fill_round_rect(pill, 9.0, dim(CURRENT_PILL_BG));
            c.stroke_round_rect(pill, 9.0, dim(CURRENT_PILL_BORDER), 1.0);
            let dot_cx = pill.x + pad_l + dot_d / 2.0;
            c.fill_circle(dot_cx, pill.cy(), dot_d / 2.0, dim(CURRENT_DOT));
            let tr = Rect::new(
                pill.x + pad_l + dot_d + gap,
                pill.y,
                tw + 2.0,
                pill.h,
            );
            c.text(label, tr, f, dim(CURRENT_TEXT), HAlign::Left, VAlign::Middle);
        }
    } else if !p.meta.is_empty() && avail > 1.0 {
        let meta_color = if selected || hover || pressed { FG2 } else { MUTED };
        let meta_r = Rect::new(text_x, bg_r.y + 20.5, avail, 15.0);
        c.text_ellipsis(
            &p.meta,
            meta_r,
            Font::new(Family::Body, 11.0, Weight::Regular),
            dim(meta_color),
            HAlign::Left,
            VAlign::Middle,
        );
    }

    // 右端 16px 选中指示：实心圆 + 反白 check / 未选中细描边圆环。
    // 它只表示「当前正在查看/选中的供应商」，当前配置由左侧绿色胶囊单独表达。
    if selected {
        c.fill_circle(check_cx, cy, 8.0, dim(FG));
        let cr = Rect::new(check_cx - 5.0, cy - 5.0, 10.0, 10.0);
        icons::draw(c, Icon::Check, cr, dim(0xFFFFFFFF), 2.2);
    } else {
        let ring = if hover || pressed {
            MUTED
        } else if current {
            CURRENT_PILL_BORDER
        } else {
            BORDER
        };
        c.stroke_circle(check_cx, cy, 7.25, dim(ring), 1.5);
    }
}

/// 空状态：Inbox 24 + 粗体标题 + 最多两行居中说明；整组在 area 内垂直居中。
fn draw_empty_state(c: &mut Canvas, area: Rect, icon: Icon, title: &str, body: &str) {
    if area.w <= 24.0 || area.h <= 12.0 {
        return;
    }
    let max_text_w = (area.w - 16.0).max(24.0);
    let f_body = Font::new(Family::Body, 12.0, Weight::Regular);
    let body_lh = 18.6f32;
    let lines: Vec<String> = {
        let mut measure = |line: &str| -> f32 { c.text_width(line, f_body) };
        paint::wrap_lines(body, max_text_w, 2, &mut measure)
    };
    let n_lines = lines.len().max(1) as f32;
    let strong_lh = 20.15f32;
    let total = 28.0 + 4.0 + strong_lh + 4.0 + n_lines * body_lh;
    let top = area.cy() - total / 2.0;

    let ir = Rect::new(area.cx() - 12.0, top, 24.0, 24.0);
    icons::draw(c, icon, ir, MUTED, 1.8);

    let f_strong = Font::new(Family::Body, 13.0, Weight::Medium);
    let strong_y = top + 28.0 + 4.0;
    let sr = Rect::new(area.x + 8.0, strong_y, area.w - 16.0, strong_lh);
    c.text(title, sr, f_strong, FG2, HAlign::Center, VAlign::Middle);

    let body_y = strong_y + strong_lh + 4.0;
    for (i, line) in lines.iter().enumerate() {
        let lr = Rect::new(area.x + 8.0, body_y + i as f32 * body_lh, area.w - 16.0, body_lh);
        c.text(line, lr, f_body, MUTED, HAlign::Center, VAlign::Middle);
    }
}

// ---------------------------------------------------------------------------
// 模型列
// ---------------------------------------------------------------------------

fn paint_models(c: &mut Canvas, vm: &MainVm, g: &MainGeometry) {
    let head = g.model_head;
    // `${n} 个`；未选供应商时为单个破折号「—」。
    let count_text = match vm.selected_provider {
        Some(_) => tnf("main.models_count", vm.models.len(), &[]),
        None => "—".to_string(),
    };
    draw_column_header(c, head, t("main.models_header"), &count_text);

    let list = g.model_list;
    if vm.models.is_empty() {
        if vm.selected_provider.is_none() {
            draw_empty_state(c, list, Icon::Inbox, t("main.models_empty_wait_title"), t("main.models_empty_wait_body"));
        } else {
            draw_empty_state(c, list, Icon::Inbox, t("main.models_empty_title"), t("main.models_empty_body"));
        }
        return;
    }

    let f = Font::new(Family::Mono, 12.5, Weight::Regular);
    c.push_clip(list);
    for (i, model) in vm.models.iter().enumerate() {
        // g.model_rows 同样是全量 Vec（下标即真实索引），可见性由视口裁剪决定。
        let Some(&row) = g.model_rows.get(i) else { continue };
        if g.visible_model_row(i).is_none() {
            continue;
        }
        if row.bottom() <= list.y || row.y >= list.bottom() {
            continue;
        }
        let selected = vm.selected_model == Some(i);
        // 设计稿 .model-row:disabled { opacity: .42 }，检测期间整行禁用。
        let disabled = vm.checking;
        let dim = |col: u32| -> u32 { if disabled { apply_opacity(col, SURFACE, 0.42) } else { col } };
        let hover = !disabled && !selected && vm.hover == Some(Hit::ModelRow(i));
        let pressed = !disabled && vm.pressed == Some(Hit::ModelRow(i));
        // 26px 单行槽位：24px 高圆角底居中，radius 8；字号与指示图形不变。
        let bg_h = control::ROW_MODEL_BG;
        let bg_r = Rect::new(row.x, row.cy() - bg_h / 2.0, row.w, bg_h);
        if selected {
            let bg = if pressed { mix(0xFFE0CBAE, SURFACE_WARM, 150) } else { SURFACE_WARM };
            c.fill_round_rect(bg_r, 8.0, dim(bg));
            c.stroke_round_rect(bg_r, 8.0, dim(BORDER), 1.0);
        } else if pressed {
            c.fill_round_rect(bg_r, 8.0, dim(mix(0xFFE0CBAE, SURFACE, 160)));
        } else if hover {
            c.fill_round_rect(bg_r, 8.0, dim(mix(SURFACE_WARM, SURFACE, 140)));
        }
        let color = if selected || pressed { FG } else { FG2 };
        let cy = row.cy();
        let cx = bg_r.right() - 10.0 - 7.0;
        let text_x = bg_r.x + 10.0;
        let text_w = (cx - 7.0 - 8.0 - text_x).max(0.0);
        if text_w > 0.0 {
            let tr = Rect::new(text_x, bg_r.y, text_w, bg_r.h);
            c.text_ellipsis(model, tr, f, dim(color), HAlign::Left, VAlign::Middle);
        }
        // 右侧 14px 选中指示：保留原「实心圆 + 反白 check」画法，未选中为同尺寸细圆环。
        if selected {
            c.fill_circle(cx, cy, 7.0, dim(FG));
            let cr = Rect::new(cx - 4.5, cy - 4.5, 9.0, 9.0);
            icons::draw(c, Icon::Check, cr, dim(0xFFFFFFFF), 2.2);
        } else {
            let ring = if hover || pressed { MUTED } else { BORDER };
            c.stroke_circle(cx, cy, 6.25, dim(ring), 1.5);
        }
    }
    c.pop_clip();
}

// ---------------------------------------------------------------------------
// 详情列（连接档案）
// ---------------------------------------------------------------------------

fn paint_details(c: &mut Canvas, vm: &MainVm, g: &MainGeometry) {
    let head = g.details_head;

    // 右侧只读标签：Lock 13 + gap5 +「只读」11.5 Medium .03em MUTED。
    // 先量标签组宽度，标题只在剩余宽度内截断，两者永不重叠。
    let tag_font = Font::new(Family::Body, 11.5, Weight::Medium);
    let tag_track = 0.345f32;
    let tag_w = line_advance(c, t("tag.read_only"), tag_font, tag_track);
    let group_w = 13.0 + 5.0 + tag_w;
    let show_tag = head.w >= group_w + 4.0;
    let gx = head.right() - group_w;
    let title_w = if show_tag { (gx - 8.0 - head.x).max(0.0) } else { head.w };
    if title_w > 1.0 {
        draw_column_title(c, Rect::new(head.x, head.y, title_w, head.h), t("main.details_title"));
    }
    if show_tag {
        let lock_r = Rect::new(gx, head.cy() - 6.5, 13.0, 13.0);
        icons::draw(c, Icon::Lock, lock_r, MUTED, 1.8);
        tracked_line(c, t("tag.read_only"), gx + 18.0, head.y, head.h, tag_font, MUTED, tag_track);
    }

    let body = g.details_body;
    let Some(d) = vm.details.as_ref() else {
        draw_empty_state(
            c,
            body,
            Icon::Inbox,
            t("main.details_empty_title"),
            t("main.details_empty_body"),
        );
        return;
    };
    if body.w <= 8.0 || body.h <= 8.0 {
        return;
    }

    // 内容裁剪在档案主体内，极端长文本也不会压到底部 deck。
    c.push_clip(body);
    paint_details_content(c, d, body);
    c.pop_clip();
}

/// 详情档案标题的名称可用宽度：总宽减去右上 ID 胶囊与两者间的最小净距。
/// 所有名称行共用这个保守宽度；即使胶囊因极端窄窗被截短，也不会与名称相交。
fn details_headline_name_width(body_w: f32, chip_w: f32) -> f32 {
    (body_w - chip_w - space::S12).max(1.0)
}

fn paint_details_content(c: &mut Canvas, d: &DetailsVm, body: Rect) {
    let x = body.x;
    let w = body.w;

    // ---- headline：名称 + id-chip ----
    let chip_font = Font::new(Family::Mono, 11.0, Weight::Regular);
    let chip_text = tf("details.provider_id", &[("id", d.id_text.as_str())]);
    let chip_tw = c.text_width(&chip_text, chip_font);
    let chip_h = 22.5f32;
    let chip_w = (chip_tw + 20.0).min((w * 0.62).max(72.0)).min(w.max(0.0));
    let chip = Rect::new(body.right() - chip_w, body.y + 2.0, chip_w, chip_h);

    // 大号供应商名称直接作为档案首行；它已自明身份，不再占用一个「名称」字段标签。
    // 首行与右侧 ID 胶囊处于同一高度带，名称的折行宽度必须先让出胶囊与间距，
    // 否则长名称进入胶囊范围后会被不透明胶囊底遮住。
    let name_font = Font::new(Family::Body, 19.0, Weight::Medium);
    let name_lh = 25.65f32;
    let name_y = body.y;
    let name_w = details_headline_name_width(w, chip_w);
    let (name_lines, _) = tracked_paragraph(
        c,
        &d.name,
        x,
        name_y,
        name_w,
        name_font,
        FG,
        name_lh,
        0.0,
        usize::MAX,
    );
    let name_lines = name_lines.max(1) as f32;
    let name_bottom = name_y + name_lines * name_lh;

    // id-chip：胶囊底 BG + BORDER_SOFT，Mono 11 FG2。
    if chip_w > 12.0 {
        c.fill_round_rect(chip, chip_h / 2.0, BG);
        c.stroke_round_rect(chip, chip_h / 2.0, BORDER_SOFT, 1.0);
        let inner = Rect::new(chip.x + 10.0, chip.y, (chip.w - 20.0).max(0.0), chip.h);
        if chip_tw <= inner.w {
            c.text(&chip_text, Rect::new(chip.x, chip.y, chip.w, chip.h), chip_font, FG2, HAlign::Center, VAlign::Middle);
        } else {
            c.text_ellipsis(&chip_text, inner, chip_font, FG2, HAlign::Left, VAlign::Middle);
        }
    }

    // ---- 详细字段 dl ----
    let dl_top = name_bottom + 12.0;
    let col_w = ((w - 22.0) / 2.0).max(20.0);
    let col2_x = x + col_w + 22.0;

    let dt_font = Font::new(Family::Body, 11.0, Weight::Medium);
    let dt_lh = 16.5f32;
    let dt_track = 0.66f32;
    let dt_mb = 2.0f32; // dt line-height 1.5 -> 16.5 + mb2
    let dd_font = Font::new(Family::Body, 13.5, Weight::Regular);
    let dd_lh = 20.925f32;
    let code_font = Font::new(Family::Mono, 12.0, Weight::Regular);
    let code_lh = 19.2f32;
    let item_gap = 10.0f32;

    let mut y = dl_top;

    // 1) Base URL（跨两列）
    tracked_line(c, t("field.base_url"), x, y, dt_lh, dt_font, MUTED, dt_track);
    let dd_y = y + dt_lh + dt_mb;
    let (nb, _) = tracked_paragraph(
        c,
        &d.base_url,
        x,
        dd_y,
        w,
        code_font,
        FG,
        code_lh,
        0.0,
        usize::MAX,
    );
    y = dd_y + nb.max(1) as f32 * code_lh + item_gap;

    // 2) Messages 端点（跨两列）
    tracked_line(c, t("field.messages_endpoint"), x, y, dt_lh, dt_font, MUTED, dt_track);
    let dd_y = y + dt_lh + dt_mb;
    let (nm, _) = tracked_paragraph(
        c,
        &d.messages_endpoint,
        x,
        dd_y,
        w,
        code_font,
        FG,
        code_lh,
        0.0,
        usize::MAX,
    );
    y = dd_y + nm.max(1) as f32 * code_lh + item_gap;

    // 3) 认证方式 | API Key（同一行两列）
    tracked_line(c, t("field.auth_mode"), x, y, dt_lh, dt_font, MUTED, dt_track);
    tracked_line(c, t("field.api_key"), col2_x, y, dt_lh, dt_font, MUTED, dt_track);
    let dd_y = y + dt_lh + dt_mb;
    let (na, _) = tracked_paragraph(
        c,
        &d.auth_label,
        x,
        dd_y,
        col_w,
        dd_font,
        FG,
        dd_lh,
        0.0,
        usize::MAX,
    );
    let left_h = na.max(1) as f32 * dd_lh;
    let key_r = Rect::new(col2_x, dd_y, col_w, dd_lh);
    c.text_ellipsis(&d.masked_key, key_r, code_font, FG, HAlign::Left, VAlign::Middle);
    y = dd_y + left_h.max(code_lh) + item_gap;

    // 4) 模型数（半栏宽，左列；13.5 Regular / 1.55 FG）
    tracked_line(c, t("field.model_count"), x, y, dt_lh, dt_font, MUTED, dt_track);
    let dd_y = y + dt_lh + dt_mb;
    let count_text = d.model_count.to_string();
    let count_r = Rect::new(x, dd_y, col_w, dd_lh);
    c.text(&count_text, count_r, dd_font, FG, HAlign::Left, VAlign::Middle);
    y = dd_y + dd_lh + item_gap;

    // 5) 模型列表地址（跨两列；Some 时跟 OpenAI 兼容 inline-tag）
    tracked_line(c, t("field.models_url"), x, y, dt_lh, dt_font, MUTED, dt_track);
    let dd_y = y + dt_lh + dt_mb;
    match d.models_url.as_deref().filter(|s| !s.is_empty()) {
        Some(base) => {
            let url = format!("{base}/models");
            let tag_text = t("details.openai_compatible");
            let tag_font = Font::new(Family::Body, 11.0, Weight::Medium);
            let tag_tw = c.text_width(tag_text, tag_font);
            let tag_w = tag_tw + 14.0;
            let tag_h = 19.6f32;
            let tag_gap = 6.0f32;
            let code_w = (w - tag_w - tag_gap).max(40.0);
            let (nl, last_w) = tracked_paragraph(
                c,
                &url,
                x,
                dd_y,
                code_w,
                code_font,
                FG2,
                code_lh,
                0.0,
                usize::MAX,
            );
            let n = nl.max(1) as f32;
            // inline-tag 紧跟在最后一行 code 之后，与其同一行垂直居中。
            let tag_x = (x + last_w + tag_gap).min(x + w - tag_w).max(x);
            let last_line_top = dd_y + (n - 1.0) * code_lh;
            let tag_y = last_line_top + (code_lh - tag_h) / 2.0;
            let tag = Rect::new(tag_x, tag_y, tag_w, tag_h);
            c.fill_round_rect(tag, 6.0, BG);
            c.stroke_round_rect(tag, 6.0, BORDER_SOFT, 1.0);
            let tr = Rect::new(tag.x, tag.y, tag.w, tag.h);
            c.text(tag_text, tr, tag_font, FG2, HAlign::Center, VAlign::Middle);
        }
        None => {
            tracked_paragraph(
                c,
                t("details.models_url_unset"),
                x,
                dd_y,
                w,
                dd_font,
                FG2,
                dd_lh,
                0.0,
                usize::MAX,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// E. Command deck
// ---------------------------------------------------------------------------

fn paint_deck(c: &mut Canvas, vm: &MainVm, g: &MainGeometry, d_bg: u32) {
    let deck = g.deck;
    // 顶边分隔线（deck 底色已在 paint_workbench 中填好）。
    c.fill_rect(Rect::new(deck.x, deck.y, deck.w, 1.0), BORDER_SOFT);

    // ---- 状态栈：三行，垂直整体居中 ----
    let st = g.deck_status;
    let line_h = 18.6f32; // 12.5 * 1.488：紧凑底栏的三行节奏，字号仍为 12.5
    let gap = 3.0f32;
    let stack_h = 3.0 * line_h + 2.0 * gap;
    // 以 deck_status 矩形的中心为基准（不再假设旧的固定 deck 高度）。
    let top = st.cy() - stack_h / 2.0;
    let sx = st.x;
    let sw = st.w.max(0.0);
    let text_x = sx + 15.0 + 8.0;
    let text_w = (sw - 23.0).max(0.0);
    let f_primary = Font::new(Family::Body, 12.5, Weight::Medium);
    let f_line = Font::new(Family::Body, 12.5, Weight::Regular);

    // 行 1：守护状态（Shield，tone 色图标，600 字重 FG）。
    {
        let ly = top;
        icons::draw(c, Icon::Shield, Rect::new(sx, ly + 2.0, 15.0, 15.0), vm.guard_tone.icon(), 1.8);
        if text_w > 0.0 {
            let r = Rect::new(text_x, ly, text_w, line_h);
            c.text_ellipsis(&vm.guard_text, r, f_primary, FG, HAlign::Left, VAlign::Middle);
        }
    }
    // 行 2：上次切换（History，MUTED 图标，FG2 文字）。
    {
        let ly = top + line_h + gap;
        icons::draw(c, Icon::History, Rect::new(sx, ly + 2.0, 15.0, 15.0), MUTED, 1.8);
        if text_w > 0.0 {
            let r = Rect::new(text_x, ly, text_w, line_h);
            c.text_ellipsis(&vm.last_text, r, f_line, FG2, HAlign::Left, VAlign::Middle);
        }
    }
    // 行 3：Key 检测（Key，check_tone 图标色与文字色）。
    {
        let ly = top + 2.0 * (line_h + gap);
        icons::draw(c, Icon::Key, Rect::new(sx, ly + 2.0, 15.0, 15.0), vm.check_tone.icon(), 1.8);
        if text_w > 0.0 {
            let r = Rect::new(text_x, ly, text_w, line_h);
            c.text_ellipsis(&vm.check_text, r, f_line, vm.check_tone.text(), HAlign::Left, VAlign::Middle);
        }
    }

    // ---- 撤销上次切换：Ghost ----
    {
        let mut bs = BtnState::under(d_bg);
        // 设计稿：检测期间撤销按钮同样禁用。
        bs.disabled = !vm.enabled.undo || vm.checking;
        bs.hover = vm.hover == Some(Hit::Undo) && !bs.disabled;
        bs.pressed = vm.pressed == Some(Hit::Undo) && !bs.disabled;
        bs.focused = vm.focus == Some(Focus::Undo);
        draw_button(
            c,
            g.undo_btn,
            ButtonStyle::Ghost,
            Some(Icon::Undo),
            t("btn.undo"),
            14.0,
            18.0,
            8.0,
            14.0,
            16.0,
            &bs,
        );
    }

    // ---- 应用所选模型到 Claude：Primary，文字在前、箭头在后 ----
    paint_apply_button(c, vm, g, d_bg);
}

fn paint_apply_button(c: &mut Canvas, vm: &MainVm, g: &MainGeometry, d_bg: u32) {
    match vm.apply_view {
        ApplyVisual::Running { progress, sheen } => paint_apply_progress(c, g.apply_btn, progress, sheen),
        ApplyVisual::Success => paint_apply_success(c, g.apply_btn),
        ApplyVisual::Idle => paint_apply_idle(c, vm, g.apply_btn, d_bg),
    }
}

fn paint_apply_idle(c: &mut Canvas, vm: &MainVm, r: Rect, d_bg: u32) {
    // 设计稿：checking || !hasProvider || !hasModel 时应用按钮禁用（透明 .42）。
    let disabled = !vm.enabled.apply || vm.checking;
    let pressed = !disabled && vm.pressed == Some(Hit::Apply);
    let hover = !disabled && vm.hover == Some(Hit::Apply);
    let focused = vm.focus == Some(Focus::Apply);
    let radius = 16.0f32;

    let bg = if disabled {
        apply_opacity(ACCENT, d_bg, 0.42)
    } else if pressed {
        ACCENT_ACTIVE
    } else if hover {
        ACCENT_HOVER
    } else {
        ACCENT
    };
    c.fill_round_rect(r, radius, bg);

    let fg = if disabled { apply_opacity(ACCENT_ON, d_bg, 0.42) } else { ACCENT_ON };
    let f = Font::new(Family::Body, 14.0, Weight::Medium);
    let text = t("btn.apply");
    let tw = c.text_width(text, f);
    let gap = 8.0f32;
    let arrow_w = 18.0f32;
    let content_w = tw + gap + arrow_w;
    let pad_x = 20.0f32;
    let start_x = r.x + (pad_x - 1.0).max((r.w - content_w) / 2.0);

    let tr = Rect::new(start_x, r.y, tw + 4.0, r.h);
    c.text(text, tr, f, fg, HAlign::Left, VAlign::Middle);
    let ar = Rect::new(start_x + tw + gap, r.cy() - arrow_w / 2.0, arrow_w, arrow_w);
    icons::draw(c, Icon::ArrowRight, ar, fg, 1.9);

    if focused {
        draw_focus_ring(c, r, radius, 0x991C5F8A);
    }
}

/// 进行中的主按钮：深咖底，进度从左侧圆角边界向右填充成暖琥珀色。
///
/// 光效只做两层且刻意很轻：填充前沿的柔和亮尖（高斯衰减），以及一条低透明度暖白高光
/// 沿着已填充区域缓慢扫过。全部绘制都裁剪在按钮自身的 16px 圆角内；末尾仍保持白字可读。
fn paint_apply_progress(c: &mut Canvas, r: Rect, progress: f32, sheen: f32) {
    let radius = 16.0f32;
    let p = if progress.is_finite() { progress.clamp(0.0, 1.0) } else { 0.0 };
    c.fill_round_rect(r, radius, APPLY_TRACK_DARK);

    c.push_round_clip(r, radius);

    // ---- 进度填充：沿整条按钮宽度从左到右的暖琥珀线性渐变，裁到已完成的宽度 ----
    let fill_w = r.w * p;
    if fill_w > 0.01 {
        c.push_clip(Rect::new(r.x, r.y, fill_w, r.h));
        c.fill_horizontal_gradient(r, &[(0.0, APPLY_FILL_LEFT), (1.0, APPLY_FILL_RIGHT)]);
        c.pop_clip();
    }

    // ---- 前沿柔光：GDI+ 多色标渐变一次成形，高斯衰减平滑无条带 ----
    if fill_w > 0.02 {
        let tip_x = r.x + fill_w;
        // 向已填充一侧的回光（在琥珀填充上提亮），18px 内按 sigma=6 高斯衰减。
        const TRAIL_W: f32 = 18.0;
        let mut stops = Vec::with_capacity(19);
        for i in 0..=18 {
            let d = TRAIL_W - i as f32;
            let a = 32.0 * (-(d * d) / (2.0 * 6.0 * 6.0)).exp();
            stops.push((i as f32 / 18.0, argb(a.round().clamp(0.0, 255.0) as u8, APPLY_GLOW)));
        }
        c.fill_horizontal_gradient(Rect::new(tip_x - TRAIL_W, r.y, TRAIL_W, r.h), &stops);
        // 向未填充一侧的轻微溢光（落在深底上），8px 内更快衰减，避免像第二条进度。
        const AHEAD_W: f32 = 8.0;
        let mut ahead = Vec::with_capacity(9);
        for i in 0..=8 {
            let d = i as f32;
            let a = 30.0 * (-(d * d) / (2.0 * 2.5 * 2.5)).exp();
            ahead.push((i as f32 / 8.0, argb(a.round().clamp(0.0, 255.0) as u8, APPLY_GLOW)));
        }
        c.fill_horizontal_gradient(Rect::new(tip_x, r.y, AHEAD_W, r.h), &ahead);
    }

    // ---- 缓慢流光：一条很淡的暖白高光带只扫过已填充部分 ----
    if fill_w > 0.5 {
        let phase = if sheen.is_finite() { sheen.rem_euclid(1.0) } else { 0.0 };
        const BAND_W: f32 = 64.0;
        let band_left = r.x - BAND_W + (r.w + BAND_W * 2.0) * phase;
        if band_left < r.x + fill_w && band_left + BAND_W > r.x {
            // sin 包络在两端平滑归零，峰值只有约 8% 的暖白；一次渐变绘制，无细条接缝。
            const N: usize = 24;
            let mut stops = Vec::with_capacity(N + 1);
            for i in 0..=N {
                let t = i as f32 / N as f32;
                let a = 21.0 * (std::f32::consts::PI * t).sin();
                stops.push((t, argb(a.round().clamp(0.0, 255.0) as u8, 0xFFFFF1DD)));
            }
            c.push_clip(Rect::new(r.x, r.y, fill_w, r.h));
            c.fill_horizontal_gradient(Rect::new(band_left, r.y, BAND_W, r.h), &stops);
            c.pop_clip();
        }
    }

    c.pop_clip();

    // 文案保持原动作名称：按钮形状和文字不变，改变的是它自身的底色与光效。
    let f = Font::new(Family::Body, 14.0, Weight::Medium);
    let text = t("btn.apply");
    let tw = c.text_width(text, f);
    let gap = 8.0f32;
    let arrow_w = 18.0f32;
    let content_w = tw + gap + arrow_w;
    let pad_x = 20.0f32;
    let start_x = r.x + (pad_x - 1.0).max((r.w - content_w) / 2.0);
    let tr = Rect::new(start_x, r.y, tw + 4.0, r.h);
    c.text(text, tr, f, ACCENT_ON, HAlign::Left, VAlign::Middle);
    let ar = Rect::new(start_x + tw + gap, r.cy() - arrow_w / 2.0, arrow_w, arrow_w);
    icons::draw(c, Icon::ArrowRight, ar, ACCENT_ON, 1.9);
}

/// 应用成功的最终反馈：整枚按钮变为绿色，保留温和的绿色落影与白色勾选 +「应用成功」。
fn paint_apply_success(c: &mut Canvas, r: Rect) {
    let radius = 16.0f32;
    c.fill_round_rect(r, radius, SUCCESS_BTN);

    let f = Font::new(Family::Body, 14.0, Weight::Medium);
    let text = t("btn.apply_success");
    let tw = c.text_width(text, f);
    let icon = 18.0f32;
    let gap = 8.0f32;
    let content_w = icon + gap + tw;
    let start_x = r.x + ((r.w - content_w) / 2.0).max(12.0);
    let ir = Rect::new(start_x, r.cy() - icon / 2.0, icon, icon);
    icons::draw(c, Icon::CheckCircle, ir, ACCENT_ON, 1.9);
    let tr = Rect::new(start_x + icon + gap, r.y, tw + 4.0, r.h);
    c.text(text, tr, f, ACCENT_ON, HAlign::Left, VAlign::Middle);
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::view::EnabledVm;

    /// 覆盖全部绘制分支的示例数据：多供应商/多模型（可滚动）、选中项、长名称、
    /// hero 警告与多个可选槽位、完整详情档案。
    fn sample_vm() -> MainVm {
        let mut vm = MainVm {
            guard_tone: Tone::Success,
            guard_badge: "会话守护中".to_string(),
            guard_text: "会话守护已开启，切换期间会自动保护当前会话。".to_string(),
            last_text: "上次切换：MiniMax 官方 · MiniMax-M2".to_string(),
            check_text: "Key 检测通过（延迟 128 ms）".to_string(),
            check_tone: Tone::Success,
            selected_provider: Some(1),
            selected_model: Some(2),
            enabled: EnabledVm::all_enabled(),
            spin_angle: 42.0,
            ..Default::default()
        };
        vm.hero.model = "claude-sonnet-4-5-20250929 · Anthropic Claude Code 默认主模型".to_string();
        vm.hero.base_url = "https://api.minimax.cn/anthropic/v1".to_string();
        vm.hero.auth_text = "sk-••••••••••••••••••••••••••••••••••••••••".to_string();
        vm.hero.warning = Some(
            "检测到上一次切换尚未完成：已保留原始配置备份，可继续应用或撤销上次切换。".to_string(),
        );
        vm.hero.slots = vec![
            ("opus".to_string(), "claude-opus-4-1-20250805".to_string()),
            ("sonnet".to_string(), "claude-sonnet-4-5-20250929".to_string()),
            ("haiku".to_string(), "claude-haiku-4-5-20251001".to_string()),
            ("default".to_string(), "claude-sonnet-4-5-20250929".to_string()),
            ("subagent".to_string(), "claude-sonnet-4-5-20250929".to_string()),
            ("very_long_slot_name_that_must_be_truncated".to_string(), "a-very-long-model-identifier-that-needs-ellipsis-in-narrow-columns-2026".to_string()),
        ];
        let names = [
            "MiniMax 官方",
            "DeepSeek 开放平台（华东节点）",
            "Kimi Moonshot",
            "通义千问 DashScope",
            "智谱 GLM BigModel",
            "OpenRouter",
            "Claude 官方直连",
            "火山方舟 Ark",
            "SiliconFlow 硅基流动",
            "本地 LM Studio",
            "Azure OpenAI 兼容网关",
            "Ollama 本地推理",
        ];
        for (i, name) in names.iter().enumerate() {
            vm.providers.push(ProviderRowVm {
                name: (*name).to_string(),
                initial: name.chars().next().unwrap_or('?').to_string(),
                meta: format!("{} 个模型", i + 1),
                // 示例数据里让第一行同时作为「已选中 + 当前配置」，覆盖两种状态叠加的绘制分支。
                current: i == 0,
            });
        }
        for i in 0..48 {
            vm.models.push(format!(
                "provider-{}-model-{i:02}-{}{}",
                i % 3,
                "claude-sonnet-4-5-20250929",
                if i % 7 == 0 { "-experimental-preview-with-long-suffix" } else { "" }
            ));
        }
        vm.details = Some(DetailsVm {
            name: "MiniMax 开放平台（Anthropic 兼容接入点）".to_string(),
            id_text: "minimax-cn-01".to_string(),
            base_url: "https://api.minimax.cn/anthropic/v1".to_string(),
            messages_endpoint: "https://api.minimax.cn/anthropic/v1/messages".to_string(),
            auth_label: "Bearer 认证（AUTH_TOKEN）".to_string(),
            masked_key: "sk-••••••••••••••••••••••••••••••••".to_string(),
            models_url: Some("https://api.minimax.cn/anthropic/v1".to_string()),
            model_count: vm.models.len(),
        });
        vm
    }

    fn render(vm: &MainVm, width: i32, height: i32, scroll: f32) {
        let g = MainGeometry::new(width as f32, height as f32, vm, scroll);
        let mut c = Canvas::new(width, height, 1.0);
        paint_main(&mut c, vm, &g);
    }

    #[test]
    fn paint_main_smoke_1252x920() {
        let vm = sample_vm();
        render(&vm, 1252, 920, 0.0);
    }

    #[test]
    fn details_headline_wraps_long_names_before_the_provider_id_chip() {
        let mut c = Canvas::new(480, 180, 1.0);
        let name_font = Font::new(Family::Body, 19.0, Weight::Medium);
        let chip_font = Font::new(Family::Mono, 11.0, Weight::Regular);
        for (body_w, name, id) in [
            (450.0f32, "Atelier Anthropic Compatible Gateway 华东生产环境主节点", "minimax-cn-01"),
            (450.0, "一个名字特别特别长需要折行且不能进入右侧编号胶囊范围的供应商", "provider-00000042"),
            (300.0, "A very long provider name that must stay clear of the badge", "42"),
        ] {
            let chip_text = tf("details.provider_id", &[("id", id)]);
            let chip_tw = c.text_width(&chip_text, chip_font);
            let chip_w = (chip_tw + 20.0).min((body_w * 0.62).max(72.0)).min(body_w.max(0.0));
            let name_w = details_headline_name_width(body_w, chip_w);
            let lines = wrap_measured(&mut c, name, name_w, name_font, 0.0);
            assert!(lines.len() > 1, "长名称应折行而不是穿入胶囊: width={body_w} lines={lines:?}");
            for line in &lines {
                let advance = line_advance(&mut c, line, name_font, 0.0);
                assert!(
                    advance <= name_w + 0.51,
                    "名称行超出为胶囊让出的宽度: advance={advance} budget={name_w} line={line:?}"
                );
                // 胶囊左缘相对正文起点的位置为 body_w - chip_w；至少保留 S12 净距。
                assert!(advance + chip_w + space::S12 <= body_w + 0.51);
            }
        }
    }

    #[test]
    fn paint_main_smoke_1920x1040() {
        let vm = sample_vm();
        render(&vm, 1920, 1040, 0.0);
    }

    #[test]
    fn paint_main_smoke_scrolled_and_busy_states() {
        // 矮窗口产生页面滚动 + 列表滚动；同时走检测中（刷新 spinner/取消检测）、
        // hover/pressed/focus、空槽位/无警告等分支。
        let mut vm = sample_vm();
        vm.checking = true;
        vm.hover = Some(Hit::ProviderRow(3));
        vm.pressed = Some(Hit::ModelRow(4));
        vm.focus = Some(Focus::Test);
        vm.prov_scroll = 60.0;
        vm.model_scroll = 120.0;
        render(&vm, 1252, 700, 10_000.0);

        vm.checking = false;
        vm.check_cancelling = true;
        vm.hover = Some(Hit::Refresh);
        vm.pressed = Some(Hit::DeleteProvider);
        vm.focus = Some(Focus::Apply);
        vm.enabled.delete = false;
        vm.hero.warning = None;
        vm.hero.slots.clear();
        vm.providers.clear();
        vm.models.clear();
        vm.selected_provider = None;
        vm.selected_model = None;
        vm.details = None;
        render(&vm, 1000, 720, 0.0);
    }

    #[test]
    fn paint_apply_feedback_states_and_hero_refresh_smoke() {
        // 覆盖进度条的起点、中段、收尾、两种流光相位以及绿色成功态；同时覆盖刷新按钮在
        // Hero 内 hover / pressed / checking spinner / 应用期间禁用等分支。
        let mut vm = sample_vm();
        for (p, sheen) in [(0.0, 0.0), (0.08, 0.18), (0.47, 0.52), (0.93, 0.88), (1.0, 0.99)] {
            vm.apply_view = ApplyVisual::Running { progress: p, sheen };
            vm.enabled.apply = false;
            render(&vm, 1252, 920, 0.0);
        }
        vm.apply_view = ApplyVisual::Success;
        render(&vm, 1252, 920, 0.0);
        render(&vm, 1000, 720, 0.0);

        vm.apply_view = ApplyVisual::Idle;
        vm.enabled = EnabledVm::all_enabled();
        vm.hover = Some(Hit::Refresh);
        vm.focus = Some(Focus::Refresh);
        render(&vm, 1252, 920, 0.0);
        vm.hover = None;
        vm.pressed = Some(Hit::Refresh);
        vm.checking = true;
        render(&vm, 1252, 920, 0.0);
    }

}
