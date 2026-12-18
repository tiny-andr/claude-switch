//! 自绘标题条：品牌标记 + 窗口标题 + 最小化/最大化(还原)/关闭三个自绘按钮。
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
use super::view::{caption_badge_reserve, caption_refresh_width, CaptionButtons, Hit, CAPTION_STRIP_H};

/// 标题文字：与传给 `CreateWindowExW` 的窗口标题一致（任务栏、Alt-Tab 仍旧显示它）。
pub const WINDOW_TITLE: &str = "Claude 模型切换器";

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
/// `maximized` 为 true 时中间按钮画成「还原」双窗口图标。
pub fn paint_caption(c: &mut Canvas, width: f32, hover: Option<Hit>, maximized: bool) {
    if width <= 0.0 {
        return;
    }
    let cb = CaptionButtons::new(width);
    // ---- 品牌标记 + 标题 ----
    let title_left = BRAND_X + BRAND_SIZE + BRAND_GAP;
    // 标题条中段还放着会话状态徽章与「刷新」按钮；标题可占宽度在它们左侧截止，
    // 窄窗口时宁可省略标题也不与控件叠字。预留宽度与几何层使用同一组函数计算。
    let controls_left = cb.minimize.x - 10.0 - caption_refresh_width() - 8.0 - caption_badge_reserve();
    let title_right = (controls_left - 12.0).max(0.0);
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
            c.text_ellipsis(
                WINDOW_TITLE,
                title_rect,
                f,
                argb(0xD8, FG),
                HAlign::Left,
                VAlign::Middle,
            );
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::view::{CAPTION_BTN_H, CAPTION_BTN_W};

    fn render(width: f32, hover: Option<Hit>, maximized: bool) -> Vec<u32> {
        let w = width.round() as i32;
        let h = CAPTION_STRIP_H.round() as i32;
        let mut c = Canvas::new(w, h, 1.0);
        c.clear(BG);
        paint_caption(&mut c, width, hover, maximized);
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
    fn maximized_and_narrow_widths_paint_without_panic() {
        for w in [80.0f32, 120.0, 160.0, 800.0] {
            let px = render(w, Some(Hit::WinMaximize), true);
            assert!(px.iter().any(|&p| (p & 0x00FF_FFFF) != 0xFBF6EE), "{w}: 应画出品牌/文字/按钮");
        }
        // 极窄：仅有品牌方块的位置，也不应 panic。
        let px = render(40.0, None, false);
        assert_eq!(px.len(), 40 * CAPTION_STRIP_H as usize);
    }
}
