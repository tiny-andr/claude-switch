//! 设计系统 token —— 与 H:\OpenDesign-design-draft\claude-switch\brand-spec.md 一一对应。
//!
//! 全部颜色是 GDI+ 的 `0xAARRGGBB` 形式。带 alpha 的颜色用于在深色 hero 上做
//! "surface 透明混合" 效果（设计稿里的 color-mix(in srgb, var(--surface) 68%, transparent)）。

/// 逻辑像素矩形。所有绘制 API 都以逻辑像素为单位，由 `Canvas` 按缩放比例换算到设备像素。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn inset(&self, dx: f32, dy: f32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            w: (self.w - 2.0 * dx).max(0.0),
            h: (self.h - 2.0 * dy).max(0.0),
        }
    }
    pub fn offset(&self, dx: f32, dy: f32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            w: self.w,
            h: self.h,
        }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.right() && py >= self.y && py <= self.bottom()
    }
    pub fn clamp_height(&self, top: f32, bottom: f32) -> Self {
        let y = self.y.max(top);
        let b = self.bottom().min(bottom);
        Self {
            x: self.x,
            y,
            w: self.w,
            h: (b - y).max(0.0),
        }
    }
}

// ---------------------------------------------------------------------------
// 色板（brand-spec.md / CSS :root）
// ---------------------------------------------------------------------------

pub const BG: u32 = 0xFFFBF6EE;
pub const SURFACE: u32 = 0xFFFFFDF8;
pub const SURFACE_WARM: u32 = 0xFFF1E3CF;
pub const FG: u32 = 0xFF201914;
pub const FG2: u32 = 0xFF4C4037;
pub const MUTED: u32 = 0xFF7A6D63;
pub const META: u32 = 0xFF9B5B32;
pub const BORDER: u32 = 0xFFDED2C3;
pub const BORDER_SOFT: u32 = 0xFFEEE4D7;
pub const ACCENT: u32 = 0xFF9B5B32;
pub const ACCENT_ON: u32 = 0xFFFFFFFF;
pub const ACCENT_HOVER: u32 = 0xFF8F532F;
pub const ACCENT_ACTIVE: u32 = 0xFF83492A;
pub const SUCCESS: u32 = 0xFF4F8A4F;
pub const WARN: u32 = 0xFFC9822F;
pub const DANGER: u32 = 0xFFB33A3A;

// 语义色的可读文字版本：直接压浅底的小字要混入 fg，保证对比度。
pub const SUCCESS_TEXT: u32 = 0xFF3D6F3D;
pub const WARN_TEXT: u32 = 0xFF8A5A1E;
pub const DANGER_TEXT: u32 = 0xFF9A2F2F;
pub const INFO_TEXT: u32 = 0xFF7A5236;

/// 半透明颜色：`argb(alpha, rgb)`，alpha 取 0..=255。
pub const fn argb(a: u8, rgb: u32) -> u32 {
    ((a as u32) << 24) | (rgb & 0x00FF_FFFF)
}

/// 按 `p`（0..=255）把 `top` 混到 `bottom` 上（不透明结果）。用于 hover / disabled 等派生色。
pub const fn mix(top: u32, bottom: u32, p: u8) -> u32 {
    let t = p as u32;
    let inv = 255 - t;
    let r = (((top >> 16) & 0xFF) * t + ((bottom >> 16) & 0xFF) * inv) / 255;
    let g = (((top >> 8) & 0xFF) * t + ((bottom >> 8) & 0xFF) * inv) / 255;
    let b = ((top & 0xFF) * t + (bottom & 0xFF) * inv) / 255;
    0xFF00_0000 | (r << 16) | (g << 8) | b
}

// 派生语义色（按设计稿的 color-mix 结果取整）。
pub const HERO_TOP: u32 = 0xFF5A3D2A; // 深烘底右上角的暖光（左上基本为 FG）
pub const HERO_RING: u32 = argb(33, 0xFFFFFDF8);
pub const HERO_RING_SOFT: u32 = argb(12, 0xFFFFFDF8);
pub const HERO_DIVIDER: u32 = argb(38, 0xFFFFFDF8);
pub const HERO_LABEL: u32 = argb(168, 0xFFFFFDF8);
pub const HERO_TEXT: u32 = 0xFFFFFDF8;
pub const HERO_MUTED: u32 = argb(150, 0xFFFFFDF8);

pub const ACCENT_SOFT: u32 = argb(36, 0xFF9B5B32);
pub const FOCUS_RING: u32 = argb(62, 0xFF9B5B32);
/// A subordinate switch whose prerequisite is off keeps its stored knob position but drops
/// the accent entirely: neutral warm-grey tracks for the on and off states.
pub const TOGGLE_DISABLED_ON: u32 = mix(MUTED, SURFACE_WARM, 130);
pub const TOGGLE_DISABLED_OFF: u32 = mix(MUTED, SURFACE_WARM, 55);
pub const WARM_HOVER: u32 = 0xFFE9D7BE;
pub const WARM_ACTIVE: u32 = 0xFFE0CBAE;
pub const PANEL_SHADOW: u32 = argb(30, 0xFF201914);

/// 主操作「应用」的进行中/成功反馈。进度填充保持足够深，白字全程可读（末端对比度 > 4.5）。
pub const APPLY_TRACK_DARK: u32 = 0xFF4F3020;
pub const APPLY_FILL_LEFT: u32 = 0xFF8F4F29;
pub const APPLY_FILL_RIGHT: u32 = 0xFFAC622E;
pub const APPLY_GLOW: u32 = 0xFFFFE3B3;
pub const SUCCESS_BTN: u32 = 0xFF2E7D55;

/// 供应商列表里的「当前配置」标记：浅鼠尾草绿状态底 + 深绿文字，和暖咖色的选中态区分。
pub const CURRENT_ROW_BG: u32 = 0xFFEFF6EE;
pub const CURRENT_ROW_BORDER: u32 = 0xFFC7DFCC;
pub const CURRENT_PILL_BG: u32 = 0xFFDCEFE1;
pub const CURRENT_PILL_BORDER: u32 = 0xFFBEDDCA;
pub const CURRENT_AVATAR_BG: u32 = 0xFFD9EEE0;
pub const CURRENT_TEXT: u32 = 0xFF235E42;
pub const CURRENT_DOT: u32 = 0xFF2E9166;

pub const ON_DARK_SOFT: u32 = argb(150, 0xFFFFFDF8);

/// 逻辑字号（CSS px）。
pub mod text {
    pub const XS: f32 = 12.0;
    pub const SM: f32 = 14.0;
    pub const BASE: f32 = 17.0;
    pub const LG: f32 = 20.0;
    pub const XL: f32 = 28.0;
    pub const XXL: f32 = 42.0;
    pub const XXXL: f32 = 64.0;
}

/// 圆角（CSS radius px）。
pub mod radius {
    pub const SM: f32 = 10.0;
    pub const MD: f32 = 16.0;
    pub const LG: f32 = 24.0;
    pub const PILL: f32 = 999.0;
}

/// 紧凑间距阶梯（逻辑 px）。1–3px 的字形居中微调仍留在各自绘制点。
pub mod space {
    pub const S2: f32 = 2.0;
    pub const S4: f32 = 4.0;
    pub const S6: f32 = 6.0;
    pub const S8: f32 = 8.0;
    pub const S10: f32 = 10.0;
    pub const S12: f32 = 12.0;
    pub const S16: f32 = 16.0;
    pub const S20: f32 = 20.0;
    pub const S24: f32 = 24.0;
}

/// 共享控件度量：几何布局与绘制层必须读取同一组值，不能各自复制字面量。
pub mod control {
    pub const ROW_PROVIDER: f32 = 42.0;
    pub const ROW_PROVIDER_BG: f32 = 38.0;
    pub const ROW_MODEL: f32 = 26.0;
    pub const ROW_MODEL_BG: f32 = 24.0;
    pub const AVATAR: f32 = 24.0;
    pub const LIST_GAP: f32 = 2.0;
    pub const INPUT: f32 = 38.0;
    pub const BUTTON_COMPACT: f32 = 32.0;
    pub const BUTTON: f32 = 36.0;
    pub const BUTTON_PRIMARY: f32 = 38.0;
    pub const COPY: f32 = 24.0;
    pub const WORKBENCH_INSET: f32 = 16.0;
}

/// 工作台标题与弹窗的组件级排版 token（不改变颜色、字重或字体族）。
pub const WORKBENCH_TITLE_PX: f32 = 18.0;
pub const WORKBENCH_TITLE_LH: f32 = 23.0;
pub const MODAL_TITLE_PX: f32 = 17.0;
pub const MODAL_TITLE_LH: f32 = 23.0;
pub const MODAL_BODY_LH: f32 = 20.5;

/// 容器与页面网格。保留旧导出供外部引用；当前流体界面不以其设限。
pub const CONTAINER_MAX: f32 = 1180.0;
pub const GUTTER: f32 = 36.0;
