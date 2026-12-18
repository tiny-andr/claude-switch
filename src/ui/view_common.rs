//! 绘制层共用组件：按钮、焦点环、hero 渐变背景。供 `view_main.rs` /
//! `view_editor.rs` / `view_overlay.rs` 使用。

#![allow(dead_code)]

use super::icons::{self, Icon};
use super::paint::{Canvas, Family, Font, HAlign, VAlign, Weight};
use super::theme::*;
use super::view::ButtonStyle;

/// 按钮交互状态。
#[derive(Clone, Copy, Debug, Default)]
pub struct BtnState {
    pub hover: bool,
    pub pressed: bool,
    pub disabled: bool,
    pub focused: bool,
    /// 按钮下方真正的背景色（用于 disabled 的 42% 透明度混合）。
    pub under: u32,
    /// 是否把图标隐藏（设计稿 `.btn.is-busy .icon{display:none}`）。
    pub hide_icon: bool,
}

impl BtnState {
    pub fn under(under: u32) -> Self {
        Self { under, ..Default::default() }
    }
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }
    pub fn hover(mut self, h: bool) -> Self {
        self.hover = h;
        self
    }
    pub fn pressed(mut self, p: bool) -> Self {
        self.pressed = p;
        self
    }
    pub fn focused(mut self, f: bool) -> Self {
        self.focused = f;
        self
    }
}

#[inline]
pub fn apply_opacity(color: u32, under: u32, opacity: f32) -> u32 {
    let a = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    mix(color, under, a)
}

/// 焦点环：2px 宽、外扩 2px 的 accent 半透明圆角描边。
pub fn draw_focus_ring(c: &mut Canvas, r: Rect, radius: f32, color: u32) {
    let rr = Rect::new(r.x - 2.0, r.y - 2.0, r.w + 4.0, r.h + 4.0);
    c.stroke_round_rect(rr, radius + 2.0, color, 2.0);
}

/// 绘制一个按钮。`pad_x` 为左右内边距，`radius` 为圆角，`gap` 为图标与文字间距。
#[allow(clippy::too_many_arguments)]
pub fn draw_button(
    c: &mut Canvas,
    r: Rect,
    style: ButtonStyle,
    icon: Option<Icon>,
    label: &str,
    font_size: f32,
    icon_size: f32,
    gap: f32,
    pad_x: f32,
    radius: f32,
    st: &BtnState,
) {
    let under = if st.under == 0 { SURFACE } else { st.under };
    let op = |col: u32| -> u32 {
        if st.disabled {
            apply_opacity(col, under, 0.42)
        } else {
            col
        }
    };
    let (bg, border, fg, bw) = match style {
        ButtonStyle::Primary => {
            let b = if st.disabled {
                ACCENT
            } else if st.pressed {
                ACCENT_ACTIVE
            } else if st.hover {
                ACCENT_HOVER
            } else {
                ACCENT
            };
            (Some(b), None, ACCENT_ON, 0.0)
        }
        ButtonStyle::Danger => {
            let b = if st.disabled {
                DANGER
            } else if st.pressed {
                mix(FG, DANGER, 30)
            } else if st.hover {
                mix(FG, DANGER, 14)
            } else {
                DANGER
            };
            (Some(b), None, ACCENT_ON, 0.0)
        }
        ButtonStyle::Outline => {
            let b = if st.disabled {
                SURFACE
            } else if st.pressed {
                mix(WARM_ACTIVE, SURFACE, 40)
            } else if st.hover {
                mix(SURFACE_WARM, SURFACE, 45)
            } else {
                SURFACE
            };
            let bd = if st.hover { mix(FG, BORDER, 58) } else { mix(FG, BORDER, 44) };
            (Some(b), Some(bd), FG, 1.0)
        }
        ButtonStyle::Soft => {
            let base = mix(SURFACE_WARM, SURFACE, 148);
            let b = if st.disabled {
                base
            } else if st.pressed {
                mix(WARM_ACTIVE, base, 70)
            } else if st.hover {
                SURFACE_WARM
            } else {
                base
            };
            (Some(b), Some(BORDER_SOFT), FG2, 1.0)
        }
        ButtonStyle::Ghost => {
            let b = if st.disabled {
                None
            } else if st.pressed {
                Some(mix(WARM_ACTIVE, under, 70))
            } else if st.hover {
                Some(mix(SURFACE_WARM, under, 190))
            } else {
                None
            };
            (b, None, FG2, 0.0)
        }
    };
    if let Some(bg) = bg {
        c.fill_round_rect(r, radius, op(bg));
    }
    if let Some(bd) = border {
        c.stroke_round_rect(r, radius, op(bd), bw);
    }
    let fg = op(fg);
    let font = Font::new(Family::Body, font_size, Weight::Medium);
    let tw = c.text_width(label, font);
    let has_icon = icon.is_some() && !st.hide_icon;
    let iw = if has_icon { icon_size } else { 0.0 };
    let content_w = iw + if iw > 0.0 { gap } else { 0.0 } + tw;
    let start_x = r.x + ((pad_x - 1.0).max((r.w - content_w) / 2.0));
    let mut x = start_x;
    if let (Some(ic), true) = (icon, has_icon) {
        let ix = x;
        let iy = r.cy() - icon_size / 2.0;
        icons::draw(c, ic, Rect::new(ix, iy, icon_size, icon_size), fg, 1.8);
        x += icon_size + gap;
    }
    let tr = Rect::new(x, r.y, (tw + 4.0).max(r.w - (x - r.x) - 4.0), r.h);
    c.text(label, tr, font, fg, HAlign::Left, VAlign::Middle);
    if st.focused {
        draw_focus_ring(c, r, radius, 0x991C5F8A);
    }
}

/// 绘制 hero 渐变背景（径向暖光 + 同心圆环 + 左上深烘底）。
/// `radius > 0` 时自己 push 圆角裁剪；`radius <= 0` 时调用方负责裁剪。
pub fn draw_hero_backdrop(c: &mut Canvas, r: Rect, radius: f32, editor: bool) {
    if r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    if radius > 0.0 {
        c.push_round_clip(r, radius);
    }
    c.fill_rect(r, FG);
    // 径向渐变：ellipse at 92% -35%，rx=120%w，ry=190%h，0% → 34% → 64%。
    let cx = r.x + r.w * 0.92;
    let cy = r.y - r.h * 0.35;
    let rx = r.w * 1.2;
    let ry = r.h * 1.9;
    let inner = mix(ACCENT, FG, 158);
    let mid = mix(ACCENT, FG, 56);
    // 150 层 × 72 点的不透明同心椭圆每帧要栅格化上千万抗锯齿像素（约 3.5ms）。
    // 渐变本身很缓，64 层 × 56 点已看不出阶跃，同时保留同样的外/中/内三段插值公式。
    let steps = 64usize;
    for i in 0..steps {
        // i=0 → 最外（t 约 0.64，几乎等于 FG）到 i=steps-1 → 中心（t=0）
        let t = 0.64 * (1.0 - i as f32 / steps as f32);
        let col = if t <= 0.34 {
            mix(mid, inner, (t / 0.34 * 255.0).round() as u8)
        } else {
            mix(FG, mid, (((0.64 - t) / 0.30) * 255.0).round() as u8)
        };
        let ex = rx * t;
        let ey = ry * t;
        let mut pts: Vec<(f32, f32)> = Vec::with_capacity(56);
        for k in 0..56 {
            let a = k as f32 / 56.0 * std::f32::consts::TAU;
            pts.push((cx + ex * a.cos(), cy + ey * a.sin()));
        }
        c.fill_polygon(&pts, col);
    }
    // 圆环（::before 的 border + box-shadow）
    let ring = |c: &mut Canvas, rcx: f32, rcy: f32, rr: f32, col: u32, w: f32| {
        if rr > 0.5 {
            c.stroke_circle(rcx, rcy, rr, col, w);
        }
    };
    if !editor {
        let rcx = r.right() - 87.0;
        let rcy = r.y + 27.0;
        ring(c, rcx, rcy, 215.0, argb(33, 0xFFFFFDF8), 1.0);
        ring(c, rcx, rcy, 249.5, argb(10, 0xFFFFFDF8), 1.0);
        ring(c, rcx, rcy, 250.5, argb(23, 0xFFFFFDF8), 1.0);
        ring(c, rcx, rcy, 287.0, argb(8, 0xFFFFFDF8), 1.0);
        ring(c, rcx, rcy, 288.0, argb(18, 0xFFFFFDF8), 1.0);
    } else {
        let rcx = r.right() - 85.0;
        let rcy = r.y + 5.0;
        ring(c, rcx, rcy, 195.0, argb(31, 0xFFFFFDF8), 1.0);
        ring(c, rcx, rcy, 227.0, argb(10, 0xFFFFFDF8), 1.0);
        ring(c, rcx, rcy, 228.0, argb(20, 0xFFFFFDF8), 1.0);
    }
    if radius > 0.0 {
        c.pop_clip();
    }
}

/// 圆点（状态指示用）。
pub fn draw_dot(c: &mut Canvas, cx: f32, cy: f32, r: f32, color: u32) {
    c.fill_circle(cx, cy, r, color);
}

/// 文本颜色：带 alpha 的 surface 混合色（深色 hero 上使用）。
pub const fn on_dark(alpha: u8) -> u32 {
    ((alpha as u32) << 24) | 0x00FF_FDF8
}
