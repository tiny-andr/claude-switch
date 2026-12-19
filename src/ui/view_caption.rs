//! 自绘标题条：品牌标记 + 窗口标题 + 开机自启开关 + 语言选择器 + 最小化/最大化(还原)/关闭三个自绘按钮。
//!
//! 只在标题条区域内绘制；整条可拖动区由 [`CaptionButtons`] 决定，绘制与命中共用同一套
//! 几何。标题条背景不填充（透出被重新贴上的霜面底图），底边也不画分隔线——外观与参考图
//! 一致：只有圆角毛玻璃外沿，没有系统标题栏、没有实心边框线。
//!
//! 窗口按钮（`Hit::Win*`）由 `ui.rs` 的 `perform_click` 触发真实的 `ShowWindow(SW_MINIMIZE /
//! SW_MAXIMIZE / SW_RESTORE)` 与 `PostMessageW(WM_CLOSE)`；按钮之外整条是 `HTCAPTION` 拖动区。

use super::icons::{self, Icon};
use super::paint::{Canvas, Family, Font, HAlign, VAlign, Weight};
use super::theme::*;
use super::view::{CaptionButtons, Hit, CAPTION_STRIP_H};
use claude_switch::i18n::{self, Lang};

const BRAND_X: f32 = 14.0;
const BRAND_SIZE: f32 = 20.0;
const BRAND_GAP: f32 = 9.0;
const TITLE_FONT: f32 = 12.5;
const GLYPH_W: f32 = 1.25;
const ICON_NORMAL: u32 = 0xFF594C42;
const ICON_HOVER: u32 = 0xFF1F1712;
const CLOSE_HOVER_BG: u32 = 0xFFE0393E;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ButtonKind {
    Minimize,
    Maximize,
    Restore,
    Close,
}

/// 绘制整条标题条。`hover` 为当前悬停命中（只有 `Hit::Win*` 会被本函数使用）；
/// `maximized` 为 true 时中间按钮画成「还原」双窗口图标；`autostart_on` 是开机自启开关的当前状态
/// （由控制器每次从注册表读回，不在这里缓存）。
pub fn paint_caption(
    c: &mut Canvas,
    width: f32,
    hover: Option<Hit>,
    maximized: bool,
    autostart_on: bool,
) {
    if width <= 0.0 {
        return;
    }
    let cb = CaptionButtons::new(width);
    let lang = i18n::current_lang();
    let layout = i18n::caption_layout(width, lang);
    // ---- 品牌标记 + 标题 ----
    let title_left = BRAND_X + BRAND_SIZE + BRAND_GAP;
    // 标题条中段预留给语言选择器、会话状态徽章与「刷新」按钮；标题可占宽度在它们左侧截止，
    // 窄窗口时宁可省略标题也不与控件叠字。预留宽度与命中几何同源（i18n::caption_layout）。
    let title_right = layout.title_right;
    if width >= 68.0 {
        let brand = Rect::new(
            BRAND_X,
            (CAPTION_STRIP_H - BRAND_SIZE) / 2.0,
            BRAND_SIZE,
            BRAND_SIZE,
        );
        c.fill_round_rect(brand, 6.0, ACCENT);
        icons::draw(c, Icon::Sliders, brand.inset(4.5, 4.5), 0xFFFFF8F2, 1.5);
        let title_rect = Rect::new(title_left, 0.0, title_right - title_left, CAPTION_STRIP_H);
        if title_rect.w > 12.0 {
            let f = Font::new(Family::Body, TITLE_FONT, Weight::Medium);
            let title = i18n::window_title();
            c.text_ellipsis(
                &title,
                title_rect,
                f,
                argb(0xD8, FG),
                HAlign::Left,
                VAlign::Middle,
            );
        }
    }
    // ---- 开机自启开关（紧邻语言选择器左侧） ----
    if let Some(r) = cb.autostart {
        paint_autostart_toggle(c, r, lang, autostart_on, hover == Some(Hit::Autostart));
    }
    // ---- 语言选择器（位于窗口按钮左侧） ----
    if let Some(r) = cb.language {
        paint_language_selector(c, r, lang, width, hover == Some(Hit::Language));
    }
    // ---- 窗口按钮 ----
    paint_button(c, cb.minimize, ButtonKind::Minimize, hover == Some(Hit::WinMinimize));
    paint_button(
        c,
        cb.maximize,
        if maximized { ButtonKind::Restore } else { ButtonKind::Maximize },
        hover == Some(Hit::WinMaximize),
    );
    paint_button(c, cb.close, ButtonKind::Close, hover == Some(Hit::WinClose));
}

fn paint_button(c: &mut Canvas, r: Rect, kind: ButtonKind, hovered: bool) {
    let icon_col = if hovered {
        if kind == ButtonKind::Close {
            c.fill_round_rect(r, 8.0, CLOSE_HOVER_BG);
            0xFFFFFFFF
        } else {
            c.fill_round_rect(r, 8.0, argb(0x1E, FG));
            ICON_HOVER
        }
    } else {
        ICON_NORMAL
    };
    let cx = r.cx();
    let cy = r.cy();
    match kind {
        ButtonKind::Minimize => {
            c.line(cx - 5.0, cy, cx + 5.0, cy, icon_col, GLYPH_W);
        }
        ButtonKind::Maximize => {
            c.stroke_round_rect(Rect::new(cx - 4.5, cy - 4.5, 9.0, 9.0), 1.6, icon_col, GLYPH_W);
        }
        ButtonKind::Restore => {
            // 前面一扇完整窗口 + 后面一扇只露出上/右两条边（经典 Windows「还原」字形）。
            c.stroke_round_rect(Rect::new(cx - 5.0, cy - 2.8, 7.4, 7.4), 1.4, icon_col, GLYPH_W);
            c.polyline(
                &[
                    (cx - 2.6, cy - 3.6),
                    (cx - 2.6, cy - 5.4),
                    (cx + 5.0, cy - 5.4),
                    (cx + 5.0, cy + 1.8),
                    (cx + 2.2, cy + 1.8),
                ],
                icon_col,
                GLYPH_W,
                false,
            );
        }
        ButtonKind::Close => {
            c.line(cx - 4.6, cy - 4.6, cx + 4.6, cy + 4.6, icon_col, GLYPH_W);
            c.line(cx + 4.6, cy - 4.6, cx - 4.6, cy + 4.6, icon_col, GLYPH_W);
        }
    }
}

/// 标题条上的开机自启开关：与语言选择器同款的暖色圆角胶囊，内部左侧是迷你拨动开关、
/// 右侧是本地化标签（English: Autostart / 简体中文: 开机自启）。
///
/// - 开启：陶土色轨道，白色圆钮滑到右端，胶囊带淡赤陶底色与深咖标签，一眼可辨；
/// - 关闭：灰褐轨道，白色圆钮停在左端，胶囊沿用语言选择器的暖色常态；
/// - 悬停：整枚胶囊底色与描边加深（开启时轨道也加深一档）。
///
/// 矩形 `r` 来自 `i18n::caption_layout`，与 `CaptionButtons::autostart` 命中几何同源。
fn paint_autostart_toggle(
    c: &mut Canvas,
    r: Rect,
    lang: Lang,
    on: bool,
    hovered: bool,
) {
    if r.w <= 2.0 || r.h <= 2.0 {
        return;
    }
    let radius = r.h / 2.0;
    let (bg, border, label_col) = if on {
        if hovered {
            (mix(ACCENT, SURFACE, 48), mix(ACCENT, BORDER, 150), ACCENT_ACTIVE)
        } else {
            (mix(ACCENT, SURFACE, 30), mix(ACCENT, BORDER, 112), ACCENT_ACTIVE)
        }
    } else if hovered {
        (SURFACE_WARM, mix(FG, BORDER, 58), FG)
    } else {
        (mix(SURFACE_WARM, SURFACE, 140), BORDER, FG2)
    };
    c.fill_round_rect(r, radius, bg);
    c.stroke_round_rect(r, radius, border, 1.0);

    // 拨动轨道：26×14 的胶囊；圆钮直径 10，左右各留 2px 行程端点。
    let track = Rect::new(
        r.x + i18n::AUTOSTART_PAD_LEFT,
        r.cy() - i18n::AUTOSTART_TRACK_H / 2.0,
        i18n::AUTOSTART_TRACK_W,
        i18n::AUTOSTART_TRACK_H,
    );
    let track_col = if on {
        if hovered { ACCENT_HOVER } else { ACCENT }
    } else {
        MUTED
    };
    c.fill_round_rect(track, track.h / 2.0, track_col);
    let knob_x = if on {
        track.right() - i18n::AUTOSTART_KNOB_INSET - i18n::AUTOSTART_KNOB_RADIUS
    } else {
        track.x + i18n::AUTOSTART_KNOB_INSET + i18n::AUTOSTART_KNOB_RADIUS
    };
    c.fill_circle(knob_x, track.cy(), i18n::AUTOSTART_KNOB_RADIUS, SURFACE);

    let label = i18n::t_for(lang, "caption.autostart");
    let font = Font::new(Family::Body, i18n::AUTOSTART_FONT, Weight::Medium);
    let text_x = track.right() + i18n::AUTOSTART_TRACK_GAP;
    let text_w = (r.right() - i18n::AUTOSTART_PAD_RIGHT - text_x).max(4.0);
    c.text_ellipsis(
        label,
        Rect::new(text_x, r.y, text_w, r.h),
        font,
        label_col,
        HAlign::Left,
        VAlign::Middle,
    );
}

/// 标题条上的语言选择胶囊：暖色圆角底 + 细边 + 悬停态，右侧小 chevron。
/// 宽度由 `i18n::caption_layout` 按当前文案实测估算，绘制与命中共用同一矩形。
fn paint_language_selector(c: &mut Canvas, r: Rect, lang: Lang, window_w: f32, hovered: bool) {
    if r.w <= 2.0 || r.h <= 2.0 {
        return;
    }
    let mode = i18n::language_selector_mode(window_w);
    let Some(label) = i18n::language_selector_label(lang, mode) else {
        return;
    };
    let radius = r.h / 2.0;
    let bg = if hovered {
        SURFACE_WARM
    } else {
        mix(SURFACE_WARM, SURFACE, 140)
    };
    let border = if hovered {
        mix(FG, BORDER, 58)
    } else {
        BORDER
    };
    c.fill_round_rect(r, radius, bg);
    c.stroke_round_rect(r, radius, border, 1.0);

    let font = Font::new(Family::Body, i18n::LANGUAGE_SELECTOR_FONT, Weight::Medium);
    let chev_w = 10.0f32;
    let chev_gap = 6.0f32;
    let text_x = r.x + 10.0;
    let text_w = (r.right() - 10.0 - chev_gap - chev_w - text_x).max(4.0);
    c.text_ellipsis(
        label,
        Rect::new(text_x, r.y, text_w, r.h),
        font,
        FG2,
        HAlign::Left,
        VAlign::Middle,
    );
    let chev = Rect::new(r.right() - 10.0 - chev_w, r.cy() - chev_w / 2.0, chev_w, chev_w);
    icons::draw(c, Icon::ChevronDown, chev, MUTED, 1.6);
}

/// 语言弹出菜单：自绘圆角面板 + 7 个原生语言名，活动项左侧画 check。
/// `menu` 由 `i18n::language_menu_layout` 生成，绘制项与命中项是同一组矩形。
pub fn paint_language_menu(
    c: &mut Canvas,
    menu: &i18n::LanguageMenuLayout,
    active: Lang,
    hover: Option<usize>,
    focus: Option<usize>,
) {
    let p = Rect::new(menu.panel.x, menu.panel.y, menu.panel.w, menu.panel.h);
    if p.w <= 2.0 || p.h <= 2.0 {
        return;
    }
    for i in 0..3 {
        let off = 3.0 + i as f32 * 2.0;
        let sh = Rect::new(p.x + 1.0, p.y + off, p.w - 2.0, p.h);
        c.fill_round_rect(sh, 12.0, argb(14 - i as u8 * 4, FG));
    }
    c.fill_round_rect(p, 12.0, SURFACE);
    c.stroke_round_rect(p, 12.0, BORDER, 1.0);

    let font = Font::new(Family::Body, i18n::LANG_MENU_FONT, Weight::Medium);
    let font_regular = Font::new(Family::Body, i18n::LANG_MENU_FONT, Weight::Regular);
    let check_pad = i18n::LANG_MENU_SIDE_PAD - i18n::LANG_MENU_PAD;
    for (i, item) in menu.items.iter().enumerate() {
        let r = Rect::new(item.x, item.y + 1.0, item.w, (item.h - 2.0).max(1.0));
        let highlighted = hover == Some(i) || focus == Some(i);
        if highlighted {
            c.fill_round_rect(r, 8.0, mix(SURFACE_WARM, SURFACE, 170));
        }
        let is_active = i == active.index();
        let check_cx = r.x + check_pad + i18n::LANG_MENU_CHECK_W / 2.0;
        if is_active {
            icons::draw(
                c,
                Icon::Check,
                Rect::new(check_cx - 7.0, r.cy() - 7.0, 14.0, 14.0),
                FG,
                2.0,
            );
        }
        let text_x = r.x + check_pad + i18n::LANG_MENU_CHECK_W + i18n::LANG_MENU_GAP;
        let text_w = (r.right() - check_pad - text_x).max(4.0);
        c.text_ellipsis(
            Lang::ALL[i].native_name(),
            Rect::new(text_x, r.y, text_w, r.h),
            if is_active { font } else { font_regular },
            if is_active { FG } else { FG2 },
            HAlign::Left,
            VAlign::Middle,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::view::{CAPTION_BTN_H, CAPTION_BTN_W};

    fn render(width: f32, hover: Option<Hit>, maximized: bool) -> Vec<u32> {
        render_with(width, hover, maximized, false)
    }

    fn render_with(width: f32, hover: Option<Hit>, maximized: bool, autostart_on: bool) -> Vec<u32> {
        let w = width.round() as i32;
        let h = CAPTION_STRIP_H.round() as i32;
        let mut c = Canvas::new(w, h, 1.0);
        c.clear(BG);
        paint_caption(&mut c, width, hover, maximized, autostart_on);
        let mut out = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                out.push(c.pixel(x, y));
            }
        }
        out
    }

    fn rgb(p: u32) -> [u8; 3] {
        [((p >> 16) & 0xFF) as u8, ((p >> 8) & 0xFF) as u8, (p & 0xFF) as u8]
    }

    #[test]
    fn title_bar_renders_brand_and_buttons_without_touching_middle_band() {
        let width = 800usize;
        let px = render(800.0, None, false);
        let at = |x: usize, y: usize| rgb(px[y * width + x]);
        // 品牌方块在 (14..34, 9..29) 内，应为强调色（偏暗的赤陶）。
        let brand = at(24, 19);
        assert!(brand[0] > brand[1] && brand[1] > brand[2], "品牌标记应为暖棕色：{brand:?}");
        // 留白区域仍是奶油底（标题条不填充任何整条背景）。
        assert_eq!(at(500, 5), [0xFB, 0xF6, 0xEE]);
        // 标题文字所在行带上应出现深色像素。
        let dark = (42..220).any(|x| (2..CAPTION_STRIP_H as usize).any(|y| at(x, y)[0] < 130));
        assert!(dark, "标题文字应被绘制出来");
        // 关闭按钮的 X 交叉处一定是图标色。
        let ccx = 800 - 8 - (CAPTION_BTN_W / 2.0) as usize;
        let ccy = (CAPTION_STRIP_H / 2.0) as usize;
        let close_center = at(ccx, ccy);
        assert!(close_center[0] < 140, "关闭按钮的 X 应落在按钮中心：{close_center:?}");
    }

    #[test]
    fn hover_paints_button_backgrounds() {
        // 关闭按钮左上角的内部点（避开 X 字形本身）。
        let bx = 800 - 8 - CAPTION_BTN_W as usize + 6;
        let by = ((CAPTION_STRIP_H - CAPTION_BTN_H) / 2.0) as usize + 3;
        let idx = by * 800 + bx;
        let hot = render(800.0, Some(Hit::WinClose), false);
        let cold = render(800.0, None, false);
        let p = rgb(hot[idx]);
        assert!(p[0] > 150 && p[0] > p[1] + 60, "关闭按钮悬停应为红色底：{p:?}");
        assert_eq!(rgb(cold[idx]), [0xFB, 0xF6, 0xEE], "无悬停时按钮不填充底色");
        // 最小化按钮悬停：应变为带暖灰底、图标更深。
        let min_idx = by * 800 + 800 - 8 - (CAPTION_BTN_W * 2.5) as usize;
        let hot_min = render(800.0, Some(Hit::WinMinimize), false);
        assert_ne!(hot_min[min_idx] & 0x00FF_FFFF, cold[min_idx] & 0x00FF_FFFF, "最小化按钮悬停应有底色");
        let _ = CAPTION_BTN_H;
    }

    #[test]
    fn language_selector_and_popup_paint_without_panic() {
        for w in [700.0f32, 800.0, 1000.0, 1280.0] {
            let px = render(w, Some(Hit::Language), false);
            let base = render(w, None, false);
            assert_ne!(px, base, "{w}: hovered language selector must paint");
        }
        let selector = i18n::language_selector_rect(1280.0, i18n::current_lang()).unwrap();
        let menu = i18n::language_menu_layout(1280.0, 900.0, selector);
        let mut c = Canvas::new(1280, 900, 1.0);
        c.clear(BG);
        paint_language_menu(&mut c, &menu, i18n::current_lang(), Some(2), Some(2));
        // Every painted item row has ink in its label area.
        for (i, item) in menu.items.iter().enumerate() {
            let y = item.y + item.h / 2.0;
            let has_ink = (item.x as i32..item.right() as i32)
                .any(|x| c.pixel(x, y as i32) != BG);
            assert!(has_ink, "menu item {i} should be painted");
        }
    }

    #[test]
    fn maximized_and_narrow_widths_paint_without_panic() {
        for w in [80.0f32, 120.0, 160.0, 800.0] {
            let px = render(w, Some(Hit::WinMaximize), true);
            assert!(px.iter().any(|&p| (p & 0x00FF_FFFF) != 0xFBF6EE), "{w}: 应画出品牌/文字/按钮");
        }
        // 极窄：仅有品牌方块的位置，也不应 panic。
        let px = render(40.0, None, false);
        assert_eq!(px.len(), 40 * CAPTION_STRIP_H as usize);
    }

    #[test]
    fn autostart_toggle_paints_on_off_hover_and_knob_positions() {
        let width = 1280.0f32;
        let w = width as usize;
        let off = render_with(width, None, false, false);
        let on = render_with(width, None, false, true);
        let off_hover = render_with(width, Some(Hit::Autostart), false, false);
        let on_hover = render_with(width, Some(Hit::Autostart), false, true);
        assert_ne!(on, off, "on and off must look different");
        assert_ne!(off_hover, off, "hover must repaint the off toggle");
        assert_ne!(on_hover, on, "hover must repaint the on toggle");

        let cb = CaptionButtons::new(width);
        let r = cb.autostart.expect("autostart toggle visible");
        let px = |buf: &[u32], x: f32, y: f32| buf[(y.round() as usize) * w + x.round() as usize] & 0x00FF_FFFF;
        let track_left = r.x + i18n::AUTOSTART_PAD_LEFT;
        let track_right = track_left + i18n::AUTOSTART_TRACK_W;
        let tx = track_left + i18n::AUTOSTART_TRACK_W / 2.0;
        let ty = r.cy();
        // 两态轨道颜色：开＝赤陶强调色，关＝灰褐。取样在轨道正中央（两态的圆钮都不在这里）。
        assert_eq!(px(&on, tx, ty), ACCENT & 0x00FF_FFFF);
        assert_eq!(px(&off, tx, ty), MUTED & 0x00FF_FFFF);
        // 圆钮：关闭停在左侧，开启滑到右侧，都是暖白 SURFACE。
        let knob_off_x = track_left + i18n::AUTOSTART_KNOB_INSET + i18n::AUTOSTART_KNOB_RADIUS;
        let knob_on_x = track_right - i18n::AUTOSTART_KNOB_INSET - i18n::AUTOSTART_KNOB_RADIUS;
        assert_eq!(px(&off, knob_off_x, ty), SURFACE & 0x00FF_FFFF);
        assert_eq!(px(&off, knob_on_x, ty), MUTED & 0x00FF_FFFF);
        assert_eq!(px(&on, knob_on_x, ty), SURFACE & 0x00FF_FFFF);
        assert_eq!(px(&on, knob_off_x, ty), ACCENT & 0x00FF_FFFF);
        assert!(knob_on_x > knob_off_x + 8.0, "knob travels visibly between states");

        // 标签区域：两种状态都画出深色文字，开启态的文字应与关闭态不同（深咖强调色）。
        let text_x0 = (track_right + i18n::AUTOSTART_TRACK_GAP).round() as usize + 1;
        let text_x1 = (r.right() - i18n::AUTOSTART_PAD_RIGHT).round() as usize;
        let y0 = (r.y + 3.0) as usize;
        let y1 = (r.bottom() - 3.0) as usize;
        let has_ink = |buf: &[u32]| {
            (text_x0..text_x1).any(|x| {
                (y0..y1).any(|y| ((buf[y * w + x] >> 16) & 0xFF) < 140)
            })
        };
        assert!(has_ink(&on), "on-state label must be painted");
        assert!(has_ink(&off), "off-state label must be painted");
        let label_pixels = |buf: &[u32]| -> Vec<u32> {
            let mut v = Vec::new();
            for y in y0..y1 {
                for x in text_x0..text_x1 {
                    v.push(buf[y * w + x]);
                }
            }
            v
        };
        assert_ne!(label_pixels(&on), label_pixels(&off), "label color should reflect state");
        // 悬停只改变控件本身，不越出胶囊波及相邻的语言选择器或其他标题条元素。
        let h = CAPTION_STRIP_H as usize;
        let outside_changed = (0..w).any(|x| {
            let lx = x as f32;
            if lx >= r.x - 1.0 && lx <= r.right() + 1.0 {
                return false;
            }
            (0..h).any(|y| off_hover[y * w + x] != off[y * w + x])
        });
        assert!(!outside_changed, "hover repaint must stay inside the toggle capsule");
    }
}
