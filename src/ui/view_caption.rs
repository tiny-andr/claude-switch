//! 标准原生标题栏之下的客户区工具行：只绘制开机自启开关与语言选择器。
//!
//! 最小化、最大化、关闭、拖动、缩放、阴影、圆角和 DPI 转换全部交还 Windows/DWM；
//! 这里不再自绘伪标题栏或窗口按钮。工具行沿用紧凑设计里右对齐的两个暖色胶囊，
//! 右缘与工作台内容的 16px 内边距对齐。语言菜单仍由本模块绘制、由控制器定位在当前客户区内。

use super::icons::{self, Icon};
use super::paint::{Canvas, Family, Font, HAlign, VAlign, Weight};
use super::theme::*;
use super::view::{CaptionButtons, Hit};
use claude_switch::i18n::{self, Lang};

/// 绘制客户区顶部工具行。`hover` 只关心 `Hit::Autostart` / `Hit::Language`；
/// `autostart_on` 是控制器从注册表读回的真实状态，不在绘制层缓存。
pub fn paint_toolbar(c: &mut Canvas, width: f32, hover: Option<Hit>, autostart_on: bool) {
    if width <= 0.0 {
        return;
    }
    let cb = CaptionButtons::new(width);
    let lang = i18n::current_lang();
    if let Some(r) = cb.autostart {
        paint_autostart_toggle(c, r, lang, autostart_on, hover == Some(Hit::Autostart));
    }
    if let Some(r) = cb.language {
        paint_language_selector(c, r, lang, width, hover == Some(Hit::Language));
    }
}

/// 客户区工具行上的开机自启开关：与语言选择器同款的暖色圆角胶囊，内部左侧是迷你拨动开关、
/// 右侧是本地化标签（English: Autostart / 简体中文: 开机自启）。
///
/// - 开启：陶土色轨道，白色圆钮滑到右端，胶囊带淡赤陶底色与深咖标签，一眼可辨；
/// - 关闭：灰褐轨道，白色圆钮停在左端，胶囊沿用语言选择器的暖色常态；
/// - 悬停：整枚胶囊底色与描边加深（开启时轨道也加深一档）。
///
/// 矩形 `r` 来自 `i18n::toolbar_layout`，与 `CaptionButtons::autostart` 命中几何同源。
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

/// 客户区工具行上的语言选择胶囊：暖色圆角底 + 细边 + 悬停态，右侧小 chevron。
/// 宽度由 `i18n::toolbar_layout` 按当前文案实测估算，绘制与命中共用同一矩形。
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
    use crate::ui::view::CAPTION_STRIP_H;

    fn render(width: f32, hover: Option<Hit>, autostart_on: bool) -> Vec<u32> {
        let w = width.round() as i32;
        let h = CAPTION_STRIP_H.round() as i32;
        let mut c = Canvas::new(w, h, 1.0);
        c.clear(BG);
        paint_toolbar(&mut c, width, hover, autostart_on);
        let mut out = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                out.push(c.pixel(x, y));
            }
        }
        out
    }

    #[test]
    fn toolbar_paints_only_the_right_aligned_autostart_and_language_capsules() {
        let width = 800usize;
        let cold = render(800.0, None, false);
        let hot_lang = render(800.0, Some(Hit::Language), false);
        assert_ne!(cold, hot_lang, "语言胶囊悬停应重绘自身");
        let cb = CaptionButtons::new(800.0);
        let left = cb.autostart.expect("autostart visible").x;
        let right = cb.language.expect("language visible").right();
        assert!((right - 784.0).abs() < 0.01, "工具行应贴客户区右缘内缩16px");
        // 旧品牌、伪标题与窗口按钮区域都保持底色：除两枚胶囊外没有任何墨迹。
        for y in 0..CAPTION_STRIP_H as usize {
            for x in 0..width {
                let outside = (x as f32) < left.floor() || (x as f32) > right.ceil();
                if outside {
                    assert_eq!(cold[y * width + x] & 0x00FF_FFFF, BG & 0x00FF_FFFF, "unexpected ink at ({x},{y})");
                }
            }
        }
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
    fn narrow_toolbar_hides_controls_without_painting_ghost_window_buttons() {
        for w in [40.0f32, 80.0, 120.0, 160.0, 699.0] {
            let px = render(w, None, true);
            assert_eq!(px.len(), w as usize * CAPTION_STRIP_H as usize);
            assert!(px.iter().all(|p| (p & 0x00FF_FFFF) == (BG & 0x00FF_FFFF)), "{w}: 窄工具行不应再画伪标题或按钮");
        }
    }

    #[test]
    fn autostart_toggle_paints_on_off_hover_and_knob_positions() {
        let width = 1280.0f32;
        let w = width as usize;
        let off = render(width, None, false);
        let on = render(width, None, true);
        let off_hover = render(width, Some(Hit::Autostart), false);
        let on_hover = render(width, Some(Hit::Autostart), true);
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
