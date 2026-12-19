//! 浮层绘制：toast 与 modal。

#![allow(dead_code)]

use super::icons::{self, Icon};
use super::paint::{Canvas, Family, Font, HAlign, VAlign, Weight};
use super::theme::*;
use super::view::*;
use super::view_common::*;

/// 在页面之上绘制 toast。
pub fn paint_toast(c: &mut Canvas, vm: &ToastVm, toast: Rect, close: Rect, hover_close: bool) {
    // 柔和投影（往下偏移几层半透明圆角矩形）。
    for i in 0..3 {
        let off = 2.0 + i as f32 * 2.0;
        let sh = Rect::new(toast.x + 1.0, toast.y + off, toast.w - 2.0, toast.h);
        c.fill_round_rect(sh, 16.0, argb(14 - i as u8 * 4, FG));
    }
    c.fill_round_rect(toast, 16.0, FG);
    let icon = toast_icon(vm.tone);
    let icon_col = match vm.tone {
        Tone::Error => 0xFFF3C9C0,
        Tone::Warning => 0xFFF6DDB4,
        Tone::Success => 0xFFCFE6C8,
        _ => 0xFFF6E9DA,
    };
    let text_top = toast.y + 12.0 + 1.0;
    icons::draw(c, icon, Rect::new(toast.x + 16.0, text_top + 2.0, 18.0, 18.0), icon_col, 1.8);
    let text_x = toast.x + 16.0 + 18.0 + 10.0;
    let text_w = (close.x - 6.0 - text_x).max(20.0);
    let font = Font::new(Family::Body, 13.5, Weight::Regular);
    c.paragraph(&vm.text, text_x, text_top, text_w, font, on_dark(244), 21.6, usize::MAX);
    if hover_close {
        c.fill_round_rect(close, 12.0, on_dark(30));
    }
    icons::draw(c, Icon::X, Rect::new(close.cx() - 8.0, close.cy() - 8.0, 16.0, 16.0), on_dark(184), 1.8);
}

/// 弹出 modal 时的全屏半透明遮罩（fg 52%）。
pub fn paint_modal_dim(c: &mut Canvas, width: f32, height: f32) {
    c.fill_rect(Rect::new(0.0, 0.0, width, height), argb(133, FG));
}

/// 绘制 modal 面板。`hover` / `pressed` 为按钮索引。
pub fn paint_modal(c: &mut Canvas, vm: &ModalVm, g: &ModalGeometry, hover: Option<usize>, pressed: Option<usize>) {
    let p = g.panel;
    // 投影
    for i in 0..4 {
        let off = 6.0 + i as f32 * 4.0;
        let sh = Rect::new(p.x + 2.0, p.y + off, p.w - 4.0, p.h);
        c.fill_round_rect(sh, 24.0, argb(12 - i as u8 * 3, FG));
    }
    c.fill_round_rect(p, 24.0, SURFACE);
    c.stroke_round_rect(p, 24.0, BORDER_SOFT, 1.0);
    // 图标块
    let ibg = if vm.danger { mix(DANGER, SURFACE, 23) } else { SURFACE_WARM };
    let icol = if vm.danger { DANGER } else { FG2 };
    let icon_glyph = 21.0f32;
    c.fill_round_rect(g.icon, 14.0, ibg);
    icons::draw(
        c,
        vm.icon,
        Rect::new(
            g.icon.x + (g.icon.w - icon_glyph) / 2.0,
            g.icon.y + (g.icon.h - icon_glyph) / 2.0,
            icon_glyph,
            icon_glyph,
        ),
        icol,
        1.8,
    );
    // 内边距与 modal_layout 共用 22px；标题/正文宽度、按钮矩形全部来自几何。
    let inner_x = p.x + 22.0;
    let inner_w = p.w - 44.0;
    c.text(
        &vm.title,
        Rect::new(inner_x, g.title_y, inner_w, MODAL_TITLE_LH),
        Font::new(Family::Body, MODAL_TITLE_PX, Weight::Semibold),
        FG,
        HAlign::Left,
        VAlign::Top,
    );
    // 提示正文必须完整可读：不按固定行数截断，也不追加省略号。面板高度由 modal_layout 的
    // 保守估行预留（中文字符与 ASCII 都留有余量），实际折行由 Canvas 按真实字宽完成。
    c.paragraph(
        &vm.message,
        inner_x,
        g.message_y,
        inner_w,
        Font::new(Family::Body, MODAL_BODY_PX, Weight::Regular),
        FG2,
        MODAL_BODY_LH,
        usize::MAX,
    );
    for (i, b) in vm.buttons.iter().enumerate() {
        let Some(r) = g.button_rects.get(i) else { continue };
        let st = BtnState {
            hover: hover == Some(i) && !b.focused || hover == Some(i),
            pressed: pressed == Some(i),
            focused: b.focused,
            under: SURFACE,
            ..Default::default()
        };
        let pad_x = if b.style == ButtonStyle::Primary { 20.0 } else { 16.0 };
        draw_button(
            c,
            *r,
            b.style,
            b.icon,
            &b.label,
            14.0,
            18.0,
            8.0,
            pad_x,
            16.0,
            &st,
        );
    }
}
