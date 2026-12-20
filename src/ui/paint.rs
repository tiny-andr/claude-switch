//! 自绘 UI 的绘图引擎（CPU 解析覆盖率光栅化器负责矢量图形，GDI 负责 ClearType 文字）。
//!
//! ## 约定
//! - **所有公开 API 的坐标、宽高、圆角、线宽、字号都是逻辑像素**（CSS px 的等价物）。
//!   `Canvas::new(w_px, h_px, scale)` 收到的是设备像素尺寸与缩放比例，内部负责换算。
//! - 颜色是 `0xAARRGGBB`（见 `theme.rs`）；带 alpha 的颜色必须真实混合到内存位图上。
//! - 绘制到一块自有的 32 位 DIB 内存位图上，最后 `present(target_hdc)` 一次 BitBlt 到窗口 DC。
//! - 本模块只做绘制，不做消息处理 / 状态管理。
//!
//! ## 给实现者的要点
//! - 矢量图形不再交给 GDI+：GDI+ 的 AntiAlias 只有约 32 级覆盖率，且在圆弧切线附近系统性
//!   低估覆盖率并出现非单调的“毛刺”，圆角矩形/圆/胶囊在所有 DPI 下都显得毛糙。
//!   现在所有矢量 API 走本文件内的 CPU 解析覆盖率光栅化器（像素方格与形状的精确相交面积，
//!   8 位量化后按 `alpha × coverage` 混合），曲线用偏差 ≤ 0.01 设备像素的自适应折线逼近；
//!   圆角裁剪在矢量侧也有同样的连续覆盖率。文字仍由 GDI ClearType 绘制。
//! - **圆角默认是 Apple 风格的连续曲率轮廓**（`CornerStyle::Continuous`，参数与依据见
//!   `research/apple-continuous-corners-research-report.md` §4.2）：直边以零曲率接入被拉长的
//!   肩部，中段略紧于同半径圆弧，再对称切出；每个角是三段三次贝塞尔，沿相邻边占据 `E·r`
//!   （`E=1.528665`），不再是四分之一圆弧。只有矩形两边都不短于 `2E·r` 时才采用；胶囊、药丸、
//!   大圆角小按钮等紧几何自动退回同半径圆弧，不会变形。需要严格圆弧时用 `*_styled(..., Circular)`。
//! - 文字用 GDI（`CreateFontW` / `SelectObject` / `SetTextColor` / `SetBkMode(TRANSPARENT)` /
//!   `DrawTextW` / `GetTextExtentPoint32W`），ClearType 抗锯齿。字体缓存建议 thread_local HashMap。
//!   字体族：Display → "Georgia"，Body → "Microsoft YaHei UI"，Mono → "Consolas"。
//!   字重：Regular=400；Medium/Semibold→ 用 GDI 的 FW_SEMIBOLD(600)/FW_BOLD(700) 数值传给 CreateFontW，
//!   由字体映射器选最接近的字形。斜体仅用于占位符（placeholder）。
//! - `Display` 字体遇到 CJK 字符（>= U+2E80）时改用 Body 族（同字号同字重），避免宋体回退。
//! - `text` 系列在 `rect` 内部排版（GDI DrawTextW 的 DT_LEFT/DT_CENTER/DT_RIGHT、DT_TOP/DT_VCENTER/DT_BOTTOM、
//!   DT_SINGLELINE、DT_NOPREFIX、DT_END_ELLIPSIS）。绘制前用 `SaveDC`/`RestoreDC` 或 SetTextAlign 复位；
//!   DrawTextW 会修改 rect，注意传局部副本。
//! - `fill_round_rect` / `stroke_round_rect` 半径 clamp 到 min(w,h)/2；w 或 h <= 0 直接返回。
//!   内描边的内孔与外轮廓共用同一种已解析的轮廓风格；`push_round_clip` 的矢量掩码与同参数
//!   填充逐像素同形（GDI HRGN 仅用于约束文字，仍是系统圆弧近似）。
//! - 路径绘制（polyline / line）线帽与连接均为圆角，图标依赖这一点。`polyline` 的 points 为逻辑坐标，
//!   少于 2 个点直接返回。
//! - `push_clip`/`push_round_clip`/`pop_clip` 必须支持嵌套（矢量侧 ClipState + GDI SaveDC）。
//! - `paragraph` 需自行折行（拉丁按空格分词、CJK 可逐字断行、保留显式 `\n`），测量用同一字体，
//!   行距为参数 `line_height`。返回实际占用的总高度；`max_lines` 限制行数（截断处可省略号）。
//! - `present` 前确保 GDI 批处理已 flush、GDI 对象已从 DC 取回（选回旧对象），然后 `BitBlt(SRCCOPY)`。
//! - `Canvas` 需要在 Drop 时释放 HDC/HBITMAP 等 GDI 对象，不能泄漏 GDI 句柄。
//!
//! ## 实现补充
//! - 实心矢量填充：多边形轮廓（圆角矩形四角/圆/椭圆按自适应细分）送入解析覆盖率光栅化器。
//!   圆弧按矢高、连续曲率圆角的三次贝塞尔按设备空间控制点-弦偏差自适应折线化。
//!   每条有向边在扫过的像素行内解析积分“边右侧的面积”，逐列前缀求和得到像素方格的精确覆盖面积；
//!   非零环绕语义（内轮廓反向即可做外减内，用于内描边/圆环）。结果逐像素乘颜色 alpha 并混入 DIB。
//! - 细线/折线描边：按“到折线的距离 ≤ 线宽一半”的圆帽圆连接定义，用解析距离场覆盖率抗锯齿。
//! - 渐变：CPU 按像素中心在线性渐变轴上采样多色标，再与裁剪覆盖率相乘后逐通道混合。
//! - 不透明文字直接由 GDI 画在主 HDC；半透明文字先用白色把 ClearType 字形画到黑色临时 DIB，
//!   把每个像素读作 RGB 覆盖率掩码，再按 `alpha × coverage` 逐通道混入主 DIB。只有字形覆盖的像素
//!   参与混合（目标底色、渐变和纯黑不受污染）；临时位图的黑色背景绝不会被当作前景。
//! - 裁剪：矢量侧保留矩形/圆角矩形裁剪栈，圆角裁剪逐像素给出连续覆盖率；GDI 侧保留整数矩形与
//!   HRGN 圆角裁剪，因此不透明/半透明文字都被同一裁剪约束。逐像素合成绕过了 GDI 的目标 DC，
//!   因此半透明文字会读取当前 GDI 裁剪区并逐像素过滤。
//! - 字体缓存放在 thread_local，线程退出时由 `FontCache::drop` 删除全部 HFONT；画布对象在
//!   `Canvas::drop` 中释放 DIB/DC。

#![allow(dead_code)]

use super::theme::Rect;
use claude_switch::i18n::{self, Lang};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::{null_mut, null};
use windows_sys::Win32::Foundation::{COLORREF, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateRectRgn, CreateRoundRectRgn,
    DeleteDC, DeleteObject, DrawTextW, ExtSelectClipRgn, ExtTextOutW, GdiFlush, GetClipRgn,
    GetTextExtentPoint32W, GetTextMetricsW, IntersectClipRect, PtInRegion, RestoreDC, SaveDC,
    SelectObject, SetBkMode, SetTextAlign, SetTextColor, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS,
    DT_BOTTOM, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_TOP,
    DT_VCENTER, FF_DONTCARE, FW_BOLD, FW_MEDIUM, FW_NORMAL, FW_SEMIBOLD, HBITMAP, HDC, HFONT,
    HGDIOBJ, HRGN, OUT_DEFAULT_PRECIS, RGN_AND, SRCCOPY, TEXTMETRICW, TRANSPARENT,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    Display,
    Body,
    Mono,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    Medium,
    Semibold,
    Bold,
}

/// 逻辑字体的完整描述：族、字号（逻辑 px）、字重、斜体。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Font {
    pub family: Family,
    pub size: i32, // 以 1/4 逻辑像素为单位存储，避免 f32 无法 Hash；用 Font::new 构造
    pub weight: Weight,
    pub italic: bool,
}

impl Font {
    /// `size` 为逻辑像素（如 14.0）。
    pub fn new(family: Family, size: f32, weight: Weight) -> Self {
        Self {
            family,
            size: (size * 4.0).round() as i32,
            weight,
            italic: false,
        }
    }
    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }
    pub fn px(&self) -> f32 {
        self.size as f32 / 4.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VAlign {
    Top,
    Middle,
    Bottom,
}

/// 默认完成的 32 位 DIB（top-down，BGRA 字节序，32bpp BI_RGB）。
/// 内存里的 u32 数值恰好与 `0xAARRGGBB` 一致。
struct RawDib {
    hdc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl RawDib {
    fn new(width: i32, height: i32) -> Option<Self> {
        if width <= 0 || height <= 0 {
            return None;
        }
        unsafe {
            let hdc = CreateCompatibleDC(null_mut());
            if hdc.is_null() {
                return None;
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top-down：第一行在内存低地址
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: (width as u32).saturating_mul(height as u32).saturating_mul(4),
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            };
            let mut bits: *mut c_void = null_mut();
            let bmp = CreateDIBSection(hdc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                if !bmp.is_null() {
                    DeleteObject(bmp);
                }
                DeleteDC(hdc);
                return None;
            }
            let old = SelectObject(hdc, bmp);
            if old.is_null() || old as isize == -1 {
                DeleteObject(bmp);
                DeleteDC(hdc);
                return None;
            }
            Some(Self {
                hdc,
                bmp,
                old,
                bits: bits as *mut u8,
                width,
                height,
            })
        }
    }

    /// 以纯色填满整块位图（不经过 GDI，直接写 DIB 内存）。
    fn fill(&mut self, argb: u32) {
        let count = (self.width as usize).saturating_mul(self.height as usize);
        if count == 0 {
            return;
        }
        // BGRA 小端 u32 == 0xAARRGGBB；BI_RGB 的 alpha 字节保留为 0xFF。
        let value = argb | 0xFF00_0000;
        unsafe {
            std::slice::from_raw_parts_mut(self.bits as *mut u32, count).fill(value);
        }
    }

    #[inline]
    fn pixel(&self, x: i32, y: i32) -> u32 {
        debug_assert!(x >= 0 && y >= 0 && x < self.width && y < self.height);
        unsafe { *(self.bits as *const u32).add((y as usize).wrapping_mul(self.width as usize) + x as usize) }
    }
}

impl Drop for RawDib {
    fn drop(&mut self) {
        unsafe {
            if !self.hdc.is_null() {
                if !self.old.is_null() && self.old as isize != -1 {
                    SelectObject(self.hdc, self.old);
                }
                if !self.bmp.is_null() {
                    DeleteObject(self.bmp);
                }
                DeleteDC(self.hdc);
            }
        }
    }
}

/// 当前 GDI 裁剪区的自有副本；空句柄表示无需逐像素过滤。
struct ClipRegion(HRGN);

impl Drop for ClipRegion {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = DeleteObject(self.0);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// CPU 解析覆盖率光栅化器：几何、曲线细分与像素合成
// ---------------------------------------------------------------------------

/// 设备坐标点（f64 中间精度，避免大画布上边界积分损失）。
type Pt = (f64, f64);

/// 圆弧/贝塞尔曲线折线化允许的最大偏差（设备像素）。面积误差远小于 1/255 覆盖级。
const CURVE_TOLERANCE_PX: f64 = 0.01;

// ---------------------------------------------------------------------------
// 连续曲率圆角（Apple 风格）的公开重建参数
//
// 依据 `research/apple-continuous-corners-research-report.md` §4.2：每个角由三段三次贝塞尔
// 组成，控制点按半径归一化。以右上角为例，原点在尖角，u 向左、v 向下，顺时针行进：
//   S1 肩部：(E,0) (A,0) (B,0) → (D,I)
//   S2 中段：(D,I) (Q,N) (N,Q) → (I,D)
//   S3 收尾：(I,D) (0,B) (0,A) → (0,E)
// 起止两段的前三个控制点共线，所以直边以零曲率切入/切出；沿每条邻边占据 `E·r`。
// 这是对公开导出路径的数值重建，不是 Apple 私有实现；公开常量在内部接合处存在约
// 2.45° 的切线小台阶，因此文档称其为“连续曲率”样式而不是严格的 G² 证明。
// ---------------------------------------------------------------------------

/// 连续圆角沿相邻直边的最远切点距离：`E·r`。
pub const CONTINUOUS_CORNER_REACH: f64 = 1.528665;
/// 控制点轴向坐标：S1 靠近起点的控制点 A 与到达端点的控制点 B。
const CONTINUOUS_AXIS_A: f64 = 1.08849296;
const CONTINUOUS_AXIS_B: f64 = 0.86840694;
/// S1/S3 的大/小离轴端点坐标 D、I，以及 S2 的大/小中段控制坐标 Q、N。
const CONTINUOUS_OUTER_D: f64 = 0.63149379;
const CONTINUOUS_INNER_I: f64 = 0.07491139;
const CONTINUOUS_MID_SMALL_N: f64 = 0.16905956;
const CONTINUOUS_MID_LARGE_Q: f64 = 0.37282383;

/// 右上角的归一化三次贝塞尔控制点（单位为半径 r；坐标系与符号见上）。
const CONTINUOUS_CORNER_CUBICS: [[(f64, f64); 4]; 3] = [
    [
        (CONTINUOUS_CORNER_REACH, 0.0),
        (CONTINUOUS_AXIS_A, 0.0),
        (CONTINUOUS_AXIS_B, 0.0),
        (CONTINUOUS_OUTER_D, CONTINUOUS_INNER_I),
    ],
    [
        (CONTINUOUS_OUTER_D, CONTINUOUS_INNER_I),
        (CONTINUOUS_MID_LARGE_Q, CONTINUOUS_MID_SMALL_N),
        (CONTINUOUS_MID_SMALL_N, CONTINUOUS_MID_LARGE_Q),
        (CONTINUOUS_INNER_I, CONTINUOUS_OUTER_D),
    ],
    [
        (CONTINUOUS_INNER_I, CONTINUOUS_OUTER_D),
        (0.0, CONTINUOUS_AXIS_B),
        (0.0, CONTINUOUS_AXIS_A),
        (0.0, CONTINUOUS_CORNER_REACH),
    ],
];

/// 将公开常量换算成逻辑/设备像素后的切点距离 `E·r`，供需要为圆角留白的调用方
/// （例如只画卡片底缘的柔和阴影带）复用，避免各自复制常量。
pub fn continuous_corner_reach(radius: f32) -> f32 {
    if !radius.is_finite() || radius <= 0.0 {
        return 0.0;
    }
    (radius as f64 * CONTINUOUS_CORNER_REACH) as f32
}

/// 圆角矩形的轮廓风格。默认的 `fill_round_rect` / `stroke_round_rect` / `push_round_clip`
/// 使用 [`CornerStyle::Continuous`]；需要与旧版逐像素一致的圆弧时才显式选择 `Circular`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CornerStyle {
    /// 四分之一圆弧 + 直边（CSS `border-radius` 的经典圆角）。
    Circular,
    /// Apple 风格连续曲率：直边以零曲率接入拉长的肩部，中段保持略紧于同半径圆弧的曲率，
    /// 再对称切出。仅当矩形两边都不短于 `2·E·r` 时采用；更紧的几何（胶囊、药丸、
    /// 大圆角小控件）自动退回同半径 [`CornerStyle::Circular`]，不会变形或自交。
    Continuous,
}

/// 给定请求样式与已 clamp 的半径，决定实际可用的轮廓。
/// 连续样式要求两条边都容得下两个 `E·r` 的转角，中间才留有非负长度的直边。
fn effective_corner_style(style: CornerStyle, w: f64, h: f64, radius: f64) -> CornerStyle {
    match style {
        CornerStyle::Circular => CornerStyle::Circular,
        CornerStyle::Continuous => {
            if radius <= 0.0001 || !(w > 0.0) || !(h > 0.0) {
                return CornerStyle::Circular;
            }
            let span = 2.0 * CONTINUOUS_CORNER_REACH * radius;
            if w + 1e-9 >= span && h + 1e-9 >= span {
                CornerStyle::Continuous
            } else {
                CornerStyle::Circular
            }
        }
    }
}

/// 8 位逐通道混合权重分母：alpha(0..=255) × coverage(0..=255)。
const BLEND_DENOM: u32 = 255 * 255;
const BLEND_HALF: u32 = BLEND_DENOM / 2;

/// 低于约 2%（≤5/255）的形状边缘覆盖率按 8 位量化归零：几何上只在切线像素角落出现不到 0.02px² 的
/// 亚像素碎片，保留它只会让紧邻圆弧的“白底”像素带上一两级色偏，而不会带来可见的平滑收益。
const COVERAGE_CUTOFF_U8: u32 = 5;

/// 按 `weight / 65025` 将颜色 `fg`（只看 RGB）线性混入不透明目标像素，保留目标 alpha 字节。
#[inline]
fn blend_pixel(dst: &mut u32, fg: u32, weight: u32) {
    if weight == 0 {
        return;
    }
    let d = *dst;
    if weight >= BLEND_DENOM {
        *dst = (d & 0xFF00_0000) | (fg & 0x00FF_FFFF);
        return;
    }
    let inv = BLEND_DENOM - weight;
    let blend = |dc: u32, fc: u32| -> u32 { (dc * inv + fc * weight + BLEND_HALF) / BLEND_DENOM };
    let r = blend((d >> 16) & 0xFF, (fg >> 16) & 0xFF);
    let g = blend((d >> 8) & 0xFF, (fg >> 8) & 0xFF);
    let b = blend(d & 0xFF, fg & 0xFF);
    *dst = (d & 0xFF00_0000) | (r << 16) | (g << 8) | b;
}

/// 以形状覆盖率合成一个像素：形状覆盖率 8 位量化后与活动圆角裁剪掩码取较小值
/// （同一几何既是形状又是裁剪时不双重衰减），再按 `alpha × coverage` 混合。调用方负责 canvas 边界。
#[inline]
fn composite_coverage(bits: *mut u32, row_offset: usize, px: i32, color: u32, shape_cov: f32, round_mask: Option<&[u8]>) {
    if !(shape_cov > 0.0) {
        return;
    }
    let mut cov = (shape_cov.min(1.0) * 255.0 + 0.5) as u32;
    if cov <= COVERAGE_CUTOFF_U8 {
        return;
    }
    if let Some(mask) = round_mask {
        let c = mask[row_offset + px as usize] as u32;
        if c < cov {
            cov = c;
        }
        if cov == 0 {
            return;
        }
    }
    let alpha = (color >> 24) & 0xFF;
    if alpha == 0 {
        return;
    }
    let dst = unsafe { &mut *bits.add(row_offset + px as usize) };
    blend_pixel(dst, color, alpha * cov);
}

/// 矢量侧裁剪形状。`Rect` 是整像素硬裁剪（与原 GDI/GDI+ 矩形裁剪一致）；
/// `RoundRect` 逐像素给出连续覆盖率，避免圆角裁剪边界出现锯齿或多边形折线。
#[derive(Clone, Copy, Debug)]
enum VectorClip {
    Empty,
    Rect { left: i32, top: i32, right: i32, bottom: i32 },
    RoundRect { x: f64, y: f64, w: f64, h: f64, r: f64 },
}

impl VectorClip {
    /// 保守的设备像素包围盒（含部分覆盖的最外圈像素）。
    fn bounds(self) -> (i32, i32, i32, i32) {
        match self {
            VectorClip::Empty => (0, 0, 0, 0),
            VectorClip::Rect { left, top, right, bottom } => (left, top, right, bottom),
            VectorClip::RoundRect { x, y, w, h, .. } => {
                let clamp = |v: f64| -> i32 {
                    if v.is_nan() {
                        0
                    } else {
                        v.round().clamp(-DEV_LIMIT as f64, DEV_LIMIT as f64) as i32
                    }
                };
                (clamp(x.floor()), clamp(y.floor()), clamp((x + w).ceil()), clamp((y + h).ceil()))
            }
        }
    }
}

/// 给定半径与扫掠角，计算把圆弧矢高控制在 `CURVE_TOLERANCE_PX` 内所需的分段数。
fn arc_step_count(radius: f64, sweep: f64) -> usize {
    let r = radius.abs().max(1e-6);
    let ratio = 1.0 - CURVE_TOLERANCE_PX / r;
    let max_angle = if ratio >= 1.0 {
        std::f64::consts::FRAC_PI_4
    } else if ratio <= -1.0 {
        std::f64::consts::PI
    } else {
        2.0 * ratio.acos()
    };
    let n = (sweep.abs() / max_angle.max(1e-3)).ceil() as usize;
    n.clamp(2, 4096)
}

#[inline]
fn push_unique(pts: &mut Vec<Pt>, x: f64, y: f64) {
    if let Some(&(lx, ly)) = pts.last() {
        if (lx - x).abs() < 1e-7 && (ly - y).abs() < 1e-7 {
            return;
        }
    }
    pts.push((x, y));
}

/// 追加一段椭圆弧（屏幕坐标，角度顺时针增加）；`include_start=false` 时假定起点已在轮廓中。
fn append_arc(pts: &mut Vec<Pt>, cx: f64, cy: f64, rx: f64, ry: f64, start: f64, sweep: f64, include_start: bool) {
    let n = arc_step_count(rx.abs().max(ry.abs()), sweep);
    let first = if include_start { 0 } else { 1 };
    for i in first..=n {
        let a = start + sweep * (i as f64 / n as f64);
        push_unique(pts, cx + rx * a.cos(), cy + ry * a.sin());
    }
}

/// 设备坐标下的顺时针圆弧圆角矩形轮廓（调用方已把半径 clamp 到 `min(w,h)/2`）。
fn circular_rounded_rect_polygon(x: f64, y: f64, w: f64, h: f64, rr: f64) -> Vec<Pt> {
    let mut pts = Vec::new();
    if !(w > 0.0) || !(h > 0.0) || !w.is_finite() || !h.is_finite() || !x.is_finite() || !y.is_finite() {
        return pts;
    }
    if rr <= 0.0001 {
        push_unique(&mut pts, x, y);
        push_unique(&mut pts, x + w, y);
        push_unique(&mut pts, x + w, y + h);
        push_unique(&mut pts, x, y + h);
        return pts;
    }
    use std::f64::consts::{FRAC_PI_2, PI};
    // 从左上角之后的顶边起点出发，顺时针绕一圈：顶边 → 右上弧 → 右边 → 右下弧 → 底边 → 左下弧 → 左边 → 左上弧。
    push_unique(&mut pts, x + rr, y);
    push_unique(&mut pts, x + w - rr, y);
    append_arc(&mut pts, x + w - rr, y + rr, rr, rr, -FRAC_PI_2, FRAC_PI_2, false);
    push_unique(&mut pts, x + w, y + h - rr);
    append_arc(&mut pts, x + w - rr, y + h - rr, rr, rr, 0.0, FRAC_PI_2, false);
    push_unique(&mut pts, x + rr, y + h);
    append_arc(&mut pts, x + rr, y + h - rr, rr, rr, FRAC_PI_2, FRAC_PI_2, false);
    push_unique(&mut pts, x, y + rr);
    append_arc(&mut pts, x + rr, y + rr, rr, rr, PI, FRAC_PI_2, false);
    pts
}

/// 三次贝塞尔在设备坐标下相对弦 `p0→p3` 是否已足够平直：两个控制点到弦所在直线的
/// 距离都不超过 `tol`。符号距离沿贝塞尔是控制点符号距离的加权平均，所以这也约束了
/// 整条曲线偏离弦的幅度（矢高）。
fn cubic_is_flat(p0: Pt, p1: Pt, p2: Pt, p3: Pt, tol: f64) -> bool {
    let dx = p3.0 - p0.0;
    let dy = p3.1 - p0.1;
    let chord = dx.hypot(dy);
    let distance = |p: Pt| -> f64 {
        if chord < 1e-12 {
            (p.0 - p0.0).hypot(p.1 - p0.1)
        } else {
            ((p.0 - p0.0) * dy - (p.1 - p0.1) * dx).abs() / chord
        }
    };
    distance(p1) <= tol && distance(p2) <= tol
}

/// 在设备空间把一段三次贝塞尔自适应细分（de Casteljau 中点分割）成内接折线，
/// 追加到 `pts`（起点须已存在）；相邻子段共享分割点，不引入重复顶点。
fn flatten_cubic(pts: &mut Vec<Pt>, p0: Pt, p1: Pt, p2: Pt, p3: Pt, tol: f64, depth: u32) {
    // 24 层足以把任意实际半径的曲率细节压到远低于 0.01px；也是浮点退化时的硬上限。
    if depth >= 24 || cubic_is_flat(p0, p1, p2, p3, tol) {
        push_unique(pts, p3.0, p3.1);
        return;
    }
    let mid = |a: Pt, b: Pt| -> Pt { ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5) };
    let q0 = mid(p0, p1);
    let q1 = mid(p1, p2);
    let q2 = mid(p2, p3);
    let r0 = mid(q0, q1);
    let r1 = mid(q1, q2);
    let s = mid(r0, r1);
    flatten_cubic(pts, p0, q0, r0, s, tol, depth + 1);
    flatten_cubic(pts, s, r1, q2, p3, tol, depth + 1);
}

/// 追加一个连续曲率角。`center` 是假想的尖角，`back` 是从尖角指向前一条直边（来路）
/// 的单位向量，`forward` 是沿后一条直边离开尖角的单位向量；二者正交。
/// 模板坐标 `(u,v)` 映射为 `center + r·(u·back + v·forward)`，因此同一组归一化控制点
/// 经镜像/旋转后给出四个完全同构的角。
fn append_continuous_corner(pts: &mut Vec<Pt>, center: Pt, back: Pt, forward: Pt, r: f64) {
    let map = |u: f64, v: f64| -> Pt {
        (center.0 + r * (u * back.0 + v * forward.0), center.1 + r * (u * back.1 + v * forward.1))
    };
    for segment in CONTINUOUS_CORNER_CUBICS {
        let p0 = map(segment[0].0, segment[0].1);
        let p1 = map(segment[1].0, segment[1].1);
        let p2 = map(segment[2].0, segment[2].1);
        let p3 = map(segment[3].0, segment[3].1);
        push_unique(pts, p0.0, p0.1);
        flatten_cubic(pts, p0, p1, p2, p3, CURVE_TOLERANCE_PX, 0);
    }
}

/// 设备坐标下的顺时针连续曲率圆角矩形：从右上角在顶边的切点开始，经右上、右下、左下、
/// 左上的三段三次贝塞尔，由四条直边（其中顶边是闭合边）首尾相接。调用方保证 `r > 0`
/// 且两条边都不短于 `2·E·r`，相邻角之间不会交叠。
fn continuous_rounded_rect_polygon(x: f64, y: f64, w: f64, h: f64, r: f64) -> Vec<Pt> {
    let mut pts = Vec::with_capacity(160);
    // 顺时针：顶边向右 → 右边向下 → 底边向左 → 左边向上。
    append_continuous_corner(&mut pts, (x + w, y), (-1.0, 0.0), (0.0, 1.0), r);
    append_continuous_corner(&mut pts, (x + w, y + h), (0.0, -1.0), (-1.0, 0.0), r);
    append_continuous_corner(&mut pts, (x, y + h), (1.0, 0.0), (0.0, -1.0), r);
    append_continuous_corner(&mut pts, (x, y), (0.0, 1.0), (1.0, 0.0), r);
    pts
}

/// 已决定风格的轮廓构造：`rr` 已 clamp，`style` 已经过 [`effective_corner_style`]。
fn rounded_rect_polygon_resolved(x: f64, y: f64, w: f64, h: f64, rr: f64, style: CornerStyle) -> Vec<Pt> {
    match style {
        CornerStyle::Continuous if rr > 0.0001 => continuous_rounded_rect_polygon(x, y, w, h, rr),
        _ => circular_rounded_rect_polygon(x, y, w, h, rr),
    }
}

/// 设备坐标下的顺时针圆角矩形轮廓；半径 clamp 到 `min(w,h)/2`。
/// `Continuous` 只在几何足够宽松时采用三段贝塞尔重建，否则自动退回圆弧。
fn rounded_rect_polygon(x: f64, y: f64, w: f64, h: f64, radius: f64, style: CornerStyle) -> Vec<Pt> {
    if !(w > 0.0) || !(h > 0.0) || !w.is_finite() || !h.is_finite() || !x.is_finite() || !y.is_finite() {
        return Vec::new();
    }
    let rr = if radius.is_finite() { radius.max(0.0).min(w.min(h) * 0.5) } else { 0.0 };
    let style = effective_corner_style(style, w, h, rr);
    rounded_rect_polygon_resolved(x, y, w, h, rr, style)
}

/// 设备坐标下的顺时针椭圆轮廓（角度 0 在三点钟方向）。
/// 每象限独立等分，保证上下左右四个切点都是精确顶点，避免内接多边形在切线像素处“冒”出预期外的覆盖。
fn ellipse_polygon(cx: f64, cy: f64, rx: f64, ry: f64) -> Vec<Pt> {
    let mut pts = Vec::new();
    if !(rx > 0.0) || !(ry > 0.0) || !rx.is_finite() || !ry.is_finite() || !cx.is_finite() || !cy.is_finite() {
        return pts;
    }
    use std::f64::consts::FRAC_PI_2;
    let rmax = rx.max(ry);
    let per_quadrant = arc_step_count(rmax, FRAC_PI_2).max(2);
    for q in 0..4 {
        let base = q as f64 * FRAC_PI_2;
        for i in 0..per_quadrant {
            let a = base + FRAC_PI_2 * (i as f64 / per_quadrant as f64);
            // 四个基数角直接给出精确坐标，避免 sin/cos 的末位误差越出切线像素。
            let (sx, sy) = match (q, i) {
                (0, 0) => (1.0, 0.0),
                (1, 0) => (0.0, 1.0),
                (2, 0) => (-1.0, 0.0),
                (3, 0) => (0.0, -1.0),
                _ => (a.cos(), a.sin()),
            };
            push_unique(&mut pts, cx + rx * sx, cy + ry * sy);
        }
    }
    pts
}

/// 一条有向边在栅格化时所需的预计算量。`sign` 取 `-sign(y1-y0)`，使顺时针轮廓的内部覆盖为正。
struct RasterEdge {
    x0: f64,
    y0: f64,
    dx_dy: f64,
    ymin: f64,
    ymax: f64,
    sign: f64,
}

impl RasterEdge {
    #[inline]
    fn x_at(&self, y: f64) -> f64 {
        self.x0 + (y - self.y0) * self.dx_dy
    }
}

/// 边在列 `cx`（像素 x∈[cx,cx+1]）内、行高为 `h` 的子段上“对右侧面积”的解析积分。
/// 边左侧：整列被覆盖；边右侧：0；穿过该列：沿线性边精确积分 `∫(cx+1-x(y))dy`。
#[inline]
fn edge_column_area(cx: f64, a: f64, b: f64, h: f64) -> f64 {
    // g(x) 的原函数（减去常数 cx 以保持数值在 O(1)）。
    #[inline]
    fn antideriv(x: f64, cx: f64) -> f64 {
        if x <= cx {
            x - cx
        } else if x >= cx + 1.0 {
            0.5
        } else {
            let t = cx + 1.0 - x;
            0.5 - 0.5 * t * t
        }
    }
    let dx = b - a;
    if dx.abs() < 1e-12 {
        let g = if a <= cx {
            1.0
        } else if a >= cx + 1.0 {
            0.0
        } else {
            cx + 1.0 - a
        };
        h * g
    } else {
        h * (antideriv(b, cx) - antideriv(a, cx)) / dx
    }
}

/// 两个 ARGB 颜色按 `t ∈ [0,1]` 逐通道线性插值（四舍五入到 8 位）。
fn lerp_argb(c0: u32, c1: u32, t: f32) -> u32 {
    #[inline]
    fn channel(c0: u32, c1: u32, t: f32, shift: u32) -> u32 {
        let a = ((c0 >> shift) & 0xFF) as f32;
        let b = ((c1 >> shift) & 0xFF) as f32;
        (a + (b - a) * t).round().clamp(0.0, 255.0) as u32
    }
    (channel(c0, c1, t, 24) << 24)
        | (channel(c0, c1, t, 16) << 16)
        | (channel(c0, c1, t, 8) << 8)
        | channel(c0, c1, t, 0)
}

/// 计算水平渐变在 `t`（已可超出 [0,1]，内部 clamp）处的 ARGB 颜色。
/// 两色标按普通线性渐变（位置忽略）；多色标按 `positions` 分段线性插值。
fn gradient_color(stops: &[(f32, u32)], positions: &[f32], two_color: bool, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    if two_color {
        return lerp_argb(stops[0].1, stops[1].1, t);
    }
    let n = stops.len();
    if t <= positions[0] {
        return stops[0].1;
    }
    if t >= positions[n - 1] {
        return stops[n - 1].1;
    }
    let mut i = 0usize;
    while i + 2 < n && t > positions[i + 1] {
        i += 1;
    }
    let p0 = positions[i];
    let p1 = positions[i + 1];
    if !(p1 > p0) {
        return stops[i + 1].1;
    }
    lerp_argb(stops[i].1, stops[i + 1].1, (t - p0) / (p1 - p0))
}

/// 解析覆盖率光栅化核心：把一组有向轮廓栅格化为逐像素覆盖率（0..1），对每个覆盖率高于阈值的像素
/// 调用 `emit(px, py, coverage)`。`bounds` 是允许发射的像素范围（画布与矢量裁剪的交集，右/下开区间）。
///
/// 算法（非零环绕、精确面积）：每条有向边在它穿过的每条像素行内做纵向切分，对该行子段解析积分
/// “边右侧的像素面积”并按列累加；完全位于某列左侧的边以逐列后缀增量 `cover` 记录，穿过像素的边
/// 把精确积分写入 `area`。逐列前缀和 + `area` 即该像素方格被轮廓覆盖的有符号面积；内孔反向绕行时
/// 符号相反，于是外减内得到环带覆盖率。
fn rasterize_coverage<F: FnMut(i32, i32, f32)>(
    contours: &[Vec<Pt>],
    canvas_w: i32,
    canvas_h: i32,
    bounds: (i32, i32, i32, i32),
    mut emit: F,
) {
    let mut edges: Vec<RasterEdge> = Vec::new();
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for contour in contours {
        let n = contour.len();
        if n < 3 {
            continue;
        }
        for &(x, y) in contour {
            if !x.is_finite() || !y.is_finite() {
                continue;
            }
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
        for i in 0..n {
            let (x0, y0) = contour[i];
            let (x1, y1) = contour[(i + 1) % n];
            if !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() || y0 == y1 {
                continue;
            }
            // 屏幕坐标 y 向下：顺时针轮廓在内部给出 +1 环绕，因此边方向向下取负、向上取正。
            let sign = if y1 > y0 { -1.0 } else { 1.0 };
            edges.push(RasterEdge {
                x0,
                y0,
                dx_dy: (x1 - x0) / (y1 - y0),
                ymin: y0.min(y1),
                ymax: y0.max(y1),
                sign,
            });
        }
    }
    if edges.is_empty() || !min_x.is_finite() || !max_x.is_finite() || !min_y.is_finite() || !max_y.is_finite() {
        return;
    }
    let (cl, ct, cr, cb) = bounds;
    if cl >= cr || ct >= cb {
        return;
    }
    let row_start = (min_y.floor() as i64).max(ct as i64).max(0);
    let row_end = (max_y.ceil() as i64).min(cb as i64).min(canvas_h as i64);
    let col_start = (min_x.floor() as i64).max(cl as i64).max(0);
    let col_end = (max_x.ceil() as i64).min(cr as i64).min(canvas_w as i64);
    if row_start >= row_end || col_start >= col_end {
        return;
    }
    let ncols = (col_end - col_start) as usize;
    let mut area = vec![0.0f64; ncols];
    let mut cover = vec![0.0f64; ncols];
    for py in row_start..row_end {
        area.fill(0.0);
        cover.fill(0.0);
        let ytop = py as f64;
        let ybot = ytop + 1.0;
        let mut initial = 0.0f64;
        for e in &edges {
            if e.ymax <= ytop || e.ymin >= ybot {
                continue;
            }
            let ya = e.ymin.max(ytop);
            let yb = e.ymax.min(ybot);
            let h = yb - ya;
            if h <= 0.0 {
                continue;
            }
            let a = e.x_at(ya);
            let b = e.x_at(yb);
            let xmin = a.min(b);
            let xmax = a.max(b);
            let c_suffix = xmax.ceil() as i64;
            let p_start = (xmin.floor() as i64).max(col_start);
            let p_end = c_suffix.min(col_end);
            if p_start < p_end {
                for cx in p_start..p_end {
                    let integral = edge_column_area(cx as f64, a, b, h);
                    area[(cx - col_start) as usize] += e.sign * integral;
                }
            }
            if c_suffix <= col_start {
                // 整条边都在当前列范围左侧：对范围内每一列都是全额“边右侧面积”。
                initial += e.sign * h;
            } else if c_suffix < col_end {
                cover[(c_suffix - col_start) as usize] += e.sign * h;
            }
        }
        let mut running = initial;
        for i in 0..ncols {
            running += cover[i];
            let c = (running + area[i]).abs();
            if c <= 1.0 / 512.0 {
                continue;
            }
            let px = (col_start + i as i64) as i32;
            emit(px, py as i32, c.min(1.0) as f32);
        }
    }
}/// 将圆角裁剪并入当前矢量圆角裁剪掩码：取父掩码与当前形状覆盖率的最小值。
/// 相同边界重复裁剪时不会出现 `c²` 的双重衰减；掩码按画布尺寸整像素存储，绘制时 O(1) 查表。
fn build_round_clip_mask(width: i32, height: i32, parent: Option<&[u8]>, clip: VectorClip, style: CornerStyle) -> Vec<u8> {
    let mut mask = vec![0u8; (width as usize).saturating_mul(height as usize)];
    let VectorClip::RoundRect { x, y, w, h, r } = clip else {
        return mask;
    };
    // 与直接填充共用同一解析面积光栅化器，圆角裁剪边界与填充边界具有一致的连续覆盖率
    // （包括同一套连续曲率轮廓与紧几何回退策略）。
    let poly = rounded_rect_polygon(x, y, w, h, r, style);
    if poly.len() < 3 {
        return mask;
    }
    let stride = width as usize;
    let contours = [poly];
    rasterize_coverage(&contours, width, height, (0, 0, width, height), |px, py, cov| {
        let mut cu = (cov.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        if cu <= COVERAGE_CUTOFF_U8 {
            return;
        }
        let idx = py as usize * stride + px as usize;
        if let Some(p) = parent {
            let pv = p[idx] as u32;
            if pv < cu {
                cu = pv;
            }
        }
        if cu > 0 {
            mask[idx] = cu as u8;
        }
    });
    mask
}

// ---------------------------------------------------------------------------
// 字体缓存（thread_local）
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct FontKey {
    /// Resolved GDI face name (includes the locale-dependent Body family).
    face: &'static str,
    height_px: i32,
    weight: Weight,
    italic: bool,
}

#[derive(Clone, Copy)]
struct CachedFont {
    hfont: HFONT,
    tm_height: i32,
}

struct FontCache {
    fonts: HashMap<FontKey, CachedFont>,
}

impl Default for FontCache {
    fn default() -> Self {
        Self { fonts: HashMap::new() }
    }
}

impl Drop for FontCache {
    fn drop(&mut self) {
        for (_, f) in self.fonts.drain() {
            if !f.hfont.is_null() {
                unsafe {
                    DeleteObject(f.hfont);
                }
            }
        }
    }
}

thread_local! {
    static FONT_CACHE: RefCell<FontCache> = RefCell::new(FontCache::default());
}

#[inline]
fn gdi_weight(weight: Weight) -> i32 {
    match weight {
        Weight::Regular => FW_NORMAL as i32,   // 400
        Weight::Medium => FW_MEDIUM as i32,    // 500
        Weight::Semibold => FW_SEMIBOLD as i32, // 600
        Weight::Bold => FW_BOLD as i32,        // 700
    }
}

/// Resolve a logical family to a GDI face name for the given locale. Display
/// (Georgia) and Mono (Consolas) are unchanged; Body follows the active language.
pub fn face_name_for(family: Family, lang: Lang) -> &'static str {
    match family {
        Family::Display => "Georgia",
        Family::Body => i18n::body_font_family(lang),
        Family::Mono => "Consolas",
    }
}

#[inline]
fn face_name(family: Family) -> &'static str {
    face_name_for(family, i18n::current_lang())
}

/// Display 字体遇到 CJK（U+2E80 及以上）整段改用 Body 族，避免宋体回退。
fn resolve_family(family: Family, text: &str) -> Family {
    if family == Family::Display && text.chars().any(|c| (c as u32) >= 0x2E80) {
        Family::Body
    } else {
        family
    }
}

fn create_cached_font(hdc: HDC, key: FontKey) -> Option<CachedFont> {
    let face: Vec<u16> = key.face.encode_utf16().chain(std::iter::once(0)).collect();
    let hfont = unsafe {
        CreateFontW(
            -key.height_px,
            0,
            0,
            0,
            gdi_weight(key.weight),
            key.italic as u32,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_DONTCARE) as u32,
            face.as_ptr(),
        )
    };
    if hfont.is_null() {
        return None;
    }
    unsafe {
        let old = SelectObject(hdc, hfont);
        if old.is_null() || old as isize == -1 {
            DeleteObject(hfont);
            return None;
        }
        let mut tm: TEXTMETRICW = std::mem::zeroed();
        let ok = GetTextMetricsW(hdc, &mut tm);
        SelectObject(hdc, old);
        if ok == 0 {
            DeleteObject(hfont);
            return None;
        }
        Some(CachedFont {
            hfont,
            tm_height: tm.tmHeight.max(1),
        })
    }
}

fn cached_font(hdc: HDC, font: Font, family: Family, scale: f32) -> Option<CachedFont> {
    let height_px = ((font.px() * scale).round() as i32).max(1);
    let key = FontKey {
        face: face_name(family),
        height_px,
        weight: font.weight,
        italic: font.italic,
    };
    FONT_CACHE.with(|cell| {
        let mut cache = cell.try_borrow_mut().ok()?;
        if let Some(cf) = cache.fonts.get(&key) {
            return Some(*cf);
        }
        let cf = create_cached_font(hdc, key)?;
        cache.fonts.insert(key, cf);
        Some(cf)
    })
}

#[inline]
fn select_font(hdc: HDC, hfont: HFONT) -> Option<HGDIOBJ> {
    let old = unsafe { SelectObject(hdc, hfont) };
    if old.is_null() || old as isize == -1 {
        None
    } else {
        Some(old)
    }
}

// ---------------------------------------------------------------------------
// 小工具：颜色 / 坐标 / 文本
// ---------------------------------------------------------------------------

/// ARGB → GDI COLORREF（0x00BBGGRR）。
#[inline]
fn colorref(argb: u32) -> COLORREF {
    let r = (argb >> 16) & 0xFF;
    let g = (argb >> 8) & 0xFF;
    let b = argb & 0xFF;
    (r << 16) | (g << 8) | b
}

/// 设备坐标安全上限，避免极端矩形把 i32 撑爆。
const DEV_LIMIT: f32 = 16_777_216.0;

#[inline]
fn to_dev(v: f32, scale: f32) -> i32 {
    let d = v * scale;
    if d.is_nan() {
        0
    } else {
        d.round().clamp(-DEV_LIMIT, DEV_LIMIT) as i32
    }
}

#[inline]
fn to_dev_f(v: f32, scale: f32) -> f32 {
    let d = v * scale;
    if d.is_nan() {
        0.0
    } else {
        d.clamp(-DEV_LIMIT, DEV_LIMIT)
    }
}

#[inline]
fn rect_edges(r: Rect, scale: f32) -> (i32, i32, i32, i32) {
    let left = to_dev(r.x, scale);
    let top = to_dev(r.y, scale);
    let right = to_dev(r.x + r.w, scale);
    let bottom = to_dev(r.y + r.h, scale);
    (left, top, right, bottom)
}

#[inline]
fn horizontal_flag(h: HAlign) -> u32 {
    match h {
        HAlign::Left => DT_LEFT,
        HAlign::Center => DT_CENTER,
        HAlign::Right => DT_RIGHT,
    }
}

#[inline]
fn vertical_flag(v: VAlign) -> u32 {
    match v {
        VAlign::Top => DT_TOP,
        VAlign::Middle => DT_VCENTER,
        VAlign::Bottom => DT_BOTTOM,
    }
}

/// 把 `&str` 编成 UTF-16 单元（不含结尾 NUL，GDI 的 *W API 都带显式长度）。
fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// GDI 文本状态复位：透明背景、左上对齐、字体选出。调用方负责 `SelectObject` 还原。
fn begin_gdi_text(hdc: HDC, font: &CachedFont, color: u32) -> Option<HGDIOBJ> {
    let old = select_font(hdc, font.hfont)?;
    unsafe {
        SetTextColor(hdc, colorref(color));
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextAlign(hdc, 0); // TA_LEFT | TA_TOP | TA_NOUPDATECP
    }
    Some(old)
}

// ---------------------------------------------------------------------------
// Canvas
// ---------------------------------------------------------------------------

struct ClipState {
    gdi_saved: i32,
    vector: VectorClip,
    /// `Some(old)` 表示这次裁剪改写了矢量圆角裁剪掩码，`pop_clip` 时需要恢复旧值。
    round_mask_saved: Option<Option<Vec<u8>>>,
}

/// 双缓冲绘图画布。见模块头注释。
pub struct Canvas {
    dib: RawDib,
    scale: f32,
    clip_stack: Vec<ClipState>,
    /// 当前激活的圆角裁剪合并掩码（画布尺寸，u8 覆盖率，0 表示被裁掉）。
    /// 只有存在非退化圆角裁剪时才分配；矩形/空裁剪仍由整数包围盒处理。
    round_clip_mask: Option<Vec<u8>>,
    /// 画布是否已经铺过底（`clear` 或 `blit_argb_rows`）。视图层据此决定是否还需要
    /// 用不透明纯色清屏——玻璃外壳已经贴入霜面底图时不能再把它整块盖掉。
    base_ready: bool,
}

impl Canvas {
    /// 创建一块 `width_px × height_px` 设备像素的离屏画布，`scale` 为 DPI/布局缩放。
    pub fn new(width_px: i32, height_px: i32, scale: f32) -> Self {
        let width = width_px.max(1);
        let height = height_px.max(1);
        let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        let mut dib = RawDib::new(width, height).expect("Canvas: CreateDIBSection failed");
        dib.fill(0xFF00_0000); // 初始全黑不透明，避免未初始化内存
        Self {
            dib,
            scale,
            clip_stack: Vec::new(),
            round_clip_mask: None,
            base_ready: false,
        }
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// 逻辑尺寸（设备像素 / scale）。
    pub fn logical_size(&self) -> (f32, f32) {
        (self.dib.width as f32 / self.scale, self.dib.height as f32 / self.scale)
    }

    /// 让 GDI 批处理立即落到 DIB 内存；随后 CPU 矢量写入才能看到最新的文字像素。
    fn flush_gdi(&self) {
        unsafe {
            GdiFlush();
        }
    }

    /// 用不透明颜色填满整块画布（无抗锯齿需求）。
    pub fn clear(&mut self, color: u32) {
        self.flush_gdi();
        self.dib.fill(color);
        self.base_ready = true;
    }

    /// 矢量裁剪与画布的交集包围盒 `(left, top, right, bottom)`；空时返回退化矩形。
    fn vector_clip_bounds(&self) -> (i32, i32, i32, i32) {
        let mut left = 0i64;
        let mut top = 0i64;
        let mut right = self.dib.width as i64;
        let mut bottom = self.dib.height as i64;
        for st in &self.clip_stack {
            let (cl, ct, cr, cb) = st.vector.bounds();
            left = left.max(cl as i64);
            top = top.max(ct as i64);
            right = right.min(cr as i64);
            bottom = bottom.min(cb as i64);
            if left >= right || top >= bottom {
                return (0, 0, 0, 0);
            }
        }
        (left as i32, top as i32, right as i32, bottom as i32)
    }

    /// 当前像素的矢量圆角裁剪覆盖率（0..1）；没有圆角裁剪时恒为 1。
    #[inline]
    fn round_clip_coverage_row(&self, row_offset: usize, px: i32) -> Option<u8> {
        self.round_clip_mask.as_ref().map(|m| m[row_offset + px as usize])
    }

    /// 是否已由调用方铺过底图（纯色 `clear` 或贴入霜面）。仅影响视图是否清屏。
    pub fn has_base(&self) -> bool {
        self.base_ready
    }

    /// 画布的物理像素尺寸（`(width_px, height_px)`），即底层 DIB 的大小。
    pub fn device_size(&self) -> (i32, i32) {
        (self.dib.width, self.dib.height)
    }

    /// 测试用：读取一个设备像素（0xAARRGGBB；GDI 路径不维护 alpha 字节，断言只看 RGB）。
    #[cfg(test)]
    pub(crate) fn pixel(&self, x: i32, y: i32) -> u32 {
        self.dib.pixel(x, y)
    }

    /// Test-only read access for whole-frame retained/cached compositing comparisons.
    #[cfg(test)]
    pub(crate) fn pixels(&self) -> &[u32] {
        let count = (self.dib.width as usize).saturating_mul(self.dib.height as usize);
        unsafe { std::slice::from_raw_parts(self.dib.bits as *const u32, count) }
    }

    /// 把外部 ARGB 像素缓冲的矩形区域按行贴进画布（绕过绘制引擎，逐字拷贝，含 alpha 字节）。
    ///
    /// `src` 为 `0xAARRGGBB` 行主序、尺寸 `src_w × src_h`；从 `(sx, sy)` 起取画布宽度列、
    /// `rows` 行，写到画布第 `dst_y` 行起。用于把霜面底图贴到窗口画布（源缓冲比画布宽：
    /// 四周多了玻璃外壳的外边距）。越界部分自动裁掉；源缓冲不足或越界时直接返回。
    pub fn blit_argb_rows(
        &mut self,
        src: &[u32],
        src_w: usize,
        src_h: usize,
        sx: usize,
        sy: usize,
        dst_y: usize,
        rows: usize,
    ) {
        self.flush_gdi();
        let width = self.dib.width as usize;
        let height = self.dib.height as usize;
        if width == 0 || height == 0 || self.dib.bits.is_null() {
            return;
        }
        if dst_y >= height
            || sx.saturating_add(width) > src_w
            || sy.saturating_add(rows) > src_h
            || src_w.saturating_mul(src_h) > src.len()
        {
            return;
        }
        let rows = rows.min(height - dst_y);
        let dst = self.dib.bits as *mut u32;
        for i in 0..rows {
            let start = (sy + i) * src_w + sx;
            let s = &src[start..start + width];
            unsafe {
                std::ptr::copy_nonoverlapping(s.as_ptr(), dst.add((dst_y + i) * width), width);
            }
        }
        self.base_ready = true;
    }

fn copy_device_rows(&mut self, src: &Canvas, x0: i32, y0: i32, x1: i32, y1: i32) {
        if std::ptr::eq(self, src) || self.dib.width != src.dib.width || self.dib.height != src.dib.height {
            return;
        }
        if x0 < 0 || y0 < 0 || x1 > self.dib.width || y1 > self.dib.height || x1 <= x0 || y1 <= y0 {
            return;
        }
        // GDI text may still be batched; flush both surfaces before reading/copying raw pixels.
        self.flush_gdi();
        src.flush_gdi();
        let stride = self.dib.width as usize;
        let count = (x1 - x0) as usize;
        for py in y0..y1 {
            let offset = py as usize * stride + x0 as usize;
            unsafe {
                std::ptr::copy_nonoverlapping(
                    (src.dib.bits as *const u32).add(offset),
                    (self.dib.bits as *mut u32).add(offset),
                    count,
                );
            }
        }
    }

    /// Copy a complete same-sized frame into this retained surface (used to restore a static
    /// layer before compositing interactive controls). Both canvases must have equal device size.
    pub fn copy_all_from(&mut self, src: &Canvas) {
        if self.dib.width == src.dib.width && self.dib.height == src.dib.height {
            self.copy_device_rows(src, 0, 0, self.dib.width, self.dib.height);
            self.base_ready = src.base_ready;
        }
    }

    /// Restore a logical-pixel rectangle from another surface of the same device size. The
    /// rectangle is snapped outward to whole device pixels, so antialiased neighbours are kept.
    pub fn copy_rect_from(&mut self, src: &Canvas, r: Rect) {
        if !r.x.is_finite() || !r.y.is_finite() || !r.w.is_finite() || !r.h.is_finite() || r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        let x0 = ((r.x * self.scale).floor().clamp(-DEV_LIMIT, DEV_LIMIT)) as i32;
        let y0 = ((r.y * self.scale).floor().clamp(-DEV_LIMIT, DEV_LIMIT)) as i32;
        let x1 = (((r.x + r.w) * self.scale).ceil().clamp(-DEV_LIMIT, DEV_LIMIT)) as i32;
        let y1 = (((r.y + r.h) * self.scale).ceil().clamp(-DEV_LIMIT, DEV_LIMIT)) as i32;
        self.copy_device_rows(src, x0, y0, x1, y1);
    }

    /// Interpolate a small opaque target rectangle over an opaque underlay already present
    /// on this canvas. Only the snapped local damage is touched (used by the toast entrance
    /// to cross-fade its own box); RGB channels blend with an 8-bit weight and the backing
    /// store's alpha byte is preserved unchanged. The caller restores the underlay each step.
    pub fn blend_rect_from(&mut self, src: &Canvas, r: Rect, opacity: f32) {
        if !r.x.is_finite() || !r.y.is_finite() || !r.w.is_finite() || !r.h.is_finite() || r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        if std::ptr::eq(self, src) || self.dib.width != src.dib.width || self.dib.height != src.dib.height {
            return;
        }
        if !opacity.is_finite() || opacity <= 0.0 {
            return;
        }
        let x0 = ((r.x * self.scale).floor().clamp(-DEV_LIMIT, DEV_LIMIT)) as i32;
        let y0 = ((r.y * self.scale).floor().clamp(-DEV_LIMIT, DEV_LIMIT)) as i32;
        let x1 = (((r.x + r.w) * self.scale).ceil().clamp(-DEV_LIMIT, DEV_LIMIT)) as i32;
        let y1 = (((r.y + r.h) * self.scale).ceil().clamp(-DEV_LIMIT, DEV_LIMIT)) as i32;
        if x0 < 0 || y0 < 0 || x1 > self.dib.width || y1 > self.dib.height || x1 <= x0 || y1 <= y0 {
            return;
        }
        if opacity >= 1.0 {
            self.copy_device_rows(src, x0, y0, x1, y1);
            return;
        }
        self.flush_gdi();
        src.flush_gdi();
        let w = (opacity.clamp(0.0, 1.0) * 256.0 + 0.5) as u32;
        let inv = 256 - w;
        let stride = self.dib.width as usize;
        for py in y0..y1 {
            let row = py as usize * stride;
            for px in x0..x1 {
                let offset = row + px as usize;
                unsafe {
                    let s = *(src.dib.bits as *const u32).add(offset);
                    let d = &mut *(self.dib.bits as *mut u32).add(offset);
                    let r = (((*d >> 16) & 0xFF) * inv + ((s >> 16) & 0xFF) * w + 128) >> 8;
                    let g = (((*d >> 8) & 0xFF) * inv + ((s >> 8) & 0xFF) * w + 128) >> 8;
                    let b = ((*d & 0xFF) * inv + (s & 0xFF) * w + 128) >> 8;
                    *d = (*d & 0xFF00_0000) | (r << 16) | (g << 8) | b;
                }
            }
        }
    }

/// 用解析覆盖率把一个或多个有向闭合轮廓（顺时针为正向；内轮廓反向即做外减内）
    /// 以实心颜色合成进画布 DIB。
    fn rasterize_contours_solid(&mut self, contours: &[Vec<Pt>], color: u32) {
        let alpha = (color >> 24) & 0xFF;
        if alpha == 0 {
            return;
        }
        let bounds = self.vector_clip_bounds();
        if bounds.0 >= bounds.2 || bounds.1 >= bounds.3 {
            return;
        }
        unsafe {
            GdiFlush();
        }
        let canvas_w = self.dib.width;
        let canvas_h = self.dib.height;
        let stride = canvas_w as usize;
        let bits = self.dib.bits as *mut u32;
        let round_mask = self.round_clip_mask.as_deref();
        rasterize_coverage(contours, canvas_w, canvas_h, bounds, |px, py, cov| {
            composite_coverage(bits, py as usize * stride, px, color, cov, round_mask);
        });
    }

    /// 圆帽圆连接细线/折线的解析距离场描边：覆盖率为 `距离 ≤ 线宽一半` 的区域在像素中心处的抗锯齿过渡。
    fn stroke_polyline_sdf(&mut self, pts: &[(f64, f64)], half_width: f64, closed: bool, color: u32) {
        let n = pts.len();
        if n == 0 || !(half_width > 0.0) || (color >> 24) == 0 {
            return;
        }
        let mut min_x = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for &(x, y) in pts {
            if !x.is_finite() || !y.is_finite() {
                return;
            }
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
        let (cl, ct, cr, cb) = self.vector_clip_bounds();
        if cl >= cr || ct >= cb {
            return;
        }
        let row_start = ((min_y - half_width - 0.5).floor() as i64).max(ct as i64).max(0);
        let row_end = ((max_y + half_width + 0.5).ceil() as i64).min(cb as i64).min(self.dib.height as i64);
        let col_start = ((min_x - half_width - 0.5).floor() as i64).max(cl as i64).max(0);
        let col_end = ((max_x + half_width + 0.5).ceil() as i64).min(cr as i64).min(self.dib.width as i64);
        if row_start >= row_end || col_start >= col_end {
            return;
        }
        let seg_count = if closed { n } else { n.saturating_sub(1) };
        unsafe {
            GdiFlush();
        }
        let stride = self.dib.width as usize;
        let bits = self.dib.bits as *mut u32;
        let round_mask = self.round_clip_mask.as_deref();
        for py in row_start..row_end {
            let cy = py as f64 + 0.5;
            let row_offset = py as usize * stride;
            for px in col_start..col_end {
                let cx = px as f64 + 0.5;
                let mut best2 = f64::INFINITY;
                if seg_count == 0 {
                    let dx = cx - pts[0].0;
                    let dy = cy - pts[0].1;
                    best2 = dx * dx + dy * dy;
                } else {
                    for i in 0..seg_count {
                        let (ax, ay) = pts[i];
                        let (bx, by) = pts[(i + 1) % n];
                        let vx = bx - ax;
                        let vy = by - ay;
                        let wx = cx - ax;
                        let wy = cy - ay;
                        let len2 = vx * vx + vy * vy;
                        let t = if len2 > 1e-18 { ((wx * vx + wy * vy) / len2).clamp(0.0, 1.0) } else { 0.0 };
                        let dx = wx - t * vx;
                        let dy = wy - t * vy;
                        let d2 = dx * dx + dy * dy;
                        if d2 < best2 {
                            best2 = d2;
                        }
                    }
                }
                let sd = best2.sqrt() - half_width;
                if sd >= 0.5 {
                    continue;
                }
                let cov = if sd <= -0.5 { 1.0 } else { (0.5 - sd) as f32 };
                composite_coverage(bits, row_offset, px as i32, color, cov, round_mask);
            }
        }
    }

    pub fn fill_rect(&mut self, r: Rect, color: u32) {
        let alpha = (color >> 24) & 0xFF;
        if !(r.w > 0.0) || !(r.h > 0.0) || alpha == 0 {
            return;
        }
        let (left, top, right, bottom) = rect_edges(r, self.scale);
        if right <= left || bottom <= top {
            return;
        }
        let (cl, ct, cr, cb) = self.vector_clip_bounds();
        let x0 = left.max(cl).max(0);
        let y0 = top.max(ct).max(0);
        let x1 = right.min(cr).min(self.dib.width);
        let y1 = bottom.min(cb).min(self.dib.height);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        unsafe {
            GdiFlush();
        }
        let stride = self.dib.width as usize;
        let bits = self.dib.bits as *mut u32;
        let rgb = color & 0x00FF_FFFF;
        let count = (x1 - x0) as usize;
        if self.round_clip_mask.is_none() && alpha == 255 {
            let value = 0xFF00_0000 | rgb;
            for py in y0..y1 {
                let start = py as usize * stride + x0 as usize;
                unsafe {
                    std::slice::from_raw_parts_mut(bits.add(start), count).fill(value);
                }
            }
            return;
        }
        let round_mask = self.round_clip_mask.as_deref();
        for py in y0..y1 {
            let row_offset = py as usize * stride;
            for px in x0..x1 {
                let mut cov = 255u32;
                if let Some(mask) = round_mask {
                    cov = mask[row_offset + px as usize] as u32;
                    if cov == 0 {
                        continue;
                    }
                }
                let weight = alpha * cov;
                let dst = unsafe { &mut *bits.add(row_offset + px as usize) };
                if weight >= BLEND_DENOM {
                    *dst = (*dst & 0xFF00_0000) | rgb;
                } else {
                    blend_pixel(dst, color, weight);
                }
            }
        }
    }

    /// 在矩形内填充水平线性渐变。`stops` 为 `(位置 0..=1, ARGB 颜色)`，位置递增；
    /// 两个色标按普通两色渐变处理（忽略位置），更多色标按位置分段插值。逐列按像素中心采样，
    /// 再乘活动圆角裁剪覆盖率混合，因此圆角按钮/进度条的光带边界同样是连续抗锯齿的。
    pub fn fill_horizontal_gradient(&mut self, r: Rect, stops: &[(f32, u32)]) {
        if !(r.w > 0.0) || !(r.h > 0.0) || stops.is_empty() {
            return;
        }
        let (left, top, right, bottom) = rect_edges(r, self.scale);
        if right <= left || bottom <= top {
            return;
        }
        if stops.len() == 1 {
            self.fill_rect(r, stops[0].1);
            return;
        }
        let p1x = to_dev_f(r.x, self.scale);
        let p2x = to_dev_f(r.x + r.w, self.scale);
        let span = p2x - p1x;
        if !(span > 0.0) || !span.is_finite() {
            return;
        }
        let (cl, ct, cr, cb) = self.vector_clip_bounds();
        let x0 = left.max(cl).max(0);
        let y0 = top.max(ct).max(0);
        let x1 = right.min(cr).min(self.dib.width);
        let y1 = bottom.min(cb).min(self.dib.height);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let positions: Vec<f32> = stops.iter().map(|s| s.0.clamp(0.0, 1.0)).collect();
        let two = stops.len() == 2;
        let mut colors: Vec<u32> = Vec::with_capacity((x1 - x0) as usize);
        for px in x0..x1 {
            let t = ((px as f32 + 0.5) - p1x) / span;
            colors.push(gradient_color(stops, &positions, two, t));
        }
        unsafe {
            GdiFlush();
        }
        let stride = self.dib.width as usize;
        let bits = self.dib.bits as *mut u32;
        let round_mask = self.round_clip_mask.as_deref();
        for py in y0..y1 {
            let row_offset = py as usize * stride;
            for (i, &color) in colors.iter().enumerate() {
                let alpha = (color >> 24) & 0xFF;
                if alpha == 0 {
                    continue;
                }
                let px = x0 + i as i32;
                let mut cov = 255u32;
                if let Some(mask) = round_mask {
                    cov = mask[row_offset + px as usize] as u32;
                    if cov == 0 {
                        continue;
                    }
                }
                let dst = unsafe { &mut *bits.add(row_offset + px as usize) };
                blend_pixel(dst, color, alpha * cov);
            }
        }
    }

    /// 圆角矩形实心填充。默认使用 [`CornerStyle::Continuous`]：几何足够宽松时为 Apple 风格
    /// 连续曲率圆角，胶囊/药丸等紧几何自动退回同半径圆弧。
    pub fn fill_round_rect(&mut self, r: Rect, radius: f32, color: u32) {
        self.fill_round_rect_styled(r, radius, color, CornerStyle::Continuous);
    }

    /// 与 [`Self::fill_round_rect`] 相同，但可显式指定轮廓样式。
    pub fn fill_round_rect_styled(&mut self, r: Rect, radius: f32, color: u32, style: CornerStyle) {
        if !(r.w > 0.0) || !(r.h > 0.0) || (color >> 24) == 0 {
            return;
        }
        let x = to_dev_f(r.x, self.scale);
        let y = to_dev_f(r.y, self.scale);
        let w = to_dev_f(r.x + r.w, self.scale) - x;
        let h = to_dev_f(r.y + r.h, self.scale) - y;
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let radius = if radius.is_finite() { radius.max(0.0).min(r.w.min(r.h) * 0.5) } else { 0.0 };
        let rad_dev = (radius * self.scale).min(w.min(h) * 0.5);
        let poly = rounded_rect_polygon(x as f64, y as f64, w as f64, h as f64, rad_dev as f64, style);
        if poly.len() >= 3 {
            self.rasterize_contours_solid(&[poly], color);
        }
    }

    /// 描边画在矩形内侧（线宽一半内收），保证 1px 发丝线落在整像素上不糊。
    /// 默认 [`CornerStyle::Continuous`]，外轮廓与内孔始终共用同一种已解析的轮廓风格。
    pub fn stroke_round_rect(&mut self, r: Rect, radius: f32, color: u32, width: f32) {
        self.stroke_round_rect_styled(r, radius, color, width, CornerStyle::Continuous);
    }

    /// 与 [`Self::stroke_round_rect`] 相同，但可显式指定轮廓样式。
    pub fn stroke_round_rect_styled(&mut self, r: Rect, radius: f32, color: u32, width: f32, style: CornerStyle) {
        if !(r.w > 0.0) || !(r.h > 0.0) || !(width > 0.0) || !width.is_finite() || (color >> 24) == 0 {
            return;
        }
        if width >= r.w.min(r.h) {
            // 线宽盖满整个矩形：退化为实心填充。
            self.fill_rect(r, color);
            return;
        }
        let radius = if radius.is_finite() { radius.max(0.0).min(r.w.min(r.h) * 0.5) } else { 0.0 };
        // 外轮廓 = 原始圆角矩形；内孔 = 四边各内收 width 后的圆角矩形（半径减 width）。
        // 内孔反向绕行 → 覆盖率为外减内。线宽盖过一半短边时内孔消失，退化为整个外轮廓。
        let ox = to_dev_f(r.x, self.scale);
        let oy = to_dev_f(r.y, self.scale);
        let ow = to_dev_f(r.x + r.w, self.scale) - ox;
        let oh = to_dev_f(r.y + r.h, self.scale) - oy;
        if ow <= 0.0 || oh <= 0.0 {
            return;
        }
        let orad = (radius * self.scale).min(ow.min(oh) * 0.5);
        // 风格只解析一次：外轮廓若因几何过紧退回圆弧，内孔也必须是圆弧，反之亦然。
        // 外轮廓满足 2E·r ≤ min(w,h) 时，内孔 (r−width, w−2·width, h−2·width) 必然也满足。
        let resolved = effective_corner_style(style, ow as f64, oh as f64, orad as f64);
        let outer = rounded_rect_polygon_resolved(ox as f64, oy as f64, ow as f64, oh as f64, orad as f64, resolved);
        if outer.len() < 3 {
            return;
        }
        let hole_radius_logical = (radius - width).max(0.0);
        let hx = to_dev_f(r.x + width, self.scale);
        let hy = to_dev_f(r.y + width, self.scale);
        let hw = to_dev_f(r.x + r.w - width, self.scale) - hx;
        let hh = to_dev_f(r.y + r.h - width, self.scale) - hy;
        if hw > 0.0 && hh > 0.0 {
            let hrad = (hole_radius_logical * self.scale).min(hw.min(hh) * 0.5);
            let mut inner = rounded_rect_polygon_resolved(hx as f64, hy as f64, hw as f64, hh as f64, hrad as f64, resolved);
            if inner.len() >= 3 {
                inner.reverse();
                self.rasterize_contours_solid(&[outer, inner], color);
                return;
            }
        }
        self.rasterize_contours_solid(&[outer], color);
    }

    pub fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, color: u32, width: f32) {
        if !(width > 0.0) || !width.is_finite() || (color >> 24) == 0 {
            return;
        }
        let pts = [
            (to_dev_f(x1, self.scale) as f64, to_dev_f(y1, self.scale) as f64),
            (to_dev_f(x2, self.scale) as f64, to_dev_f(y2, self.scale) as f64),
        ];
        self.stroke_polyline_sdf(&pts, width as f64 * self.scale as f64 * 0.5, false, color);
    }

    pub fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, color: u32) {
        if !(r > 0.0) || !r.is_finite() || (color >> 24) == 0 {
            return;
        }
        let dcx = to_dev_f(cx, self.scale) as f64;
        let dcy = to_dev_f(cy, self.scale) as f64;
        let dr = r as f64 * self.scale as f64;
        let poly = ellipse_polygon(dcx, dcy, dr, dr);
        if poly.len() >= 3 {
            self.rasterize_contours_solid(&[poly], color);
        }
    }

    /// 圆形描边（线宽居中于半径）。`r` 是几何半径。
    pub fn stroke_circle(&mut self, cx: f32, cy: f32, r: f32, color: u32, width: f32) {
        if !(r > 0.0) || !r.is_finite() || !(width > 0.0) || !width.is_finite() || (color >> 24) == 0 {
            return;
        }
        let dcx = to_dev_f(cx, self.scale) as f64;
        let dcy = to_dev_f(cy, self.scale) as f64;
        let dr = r as f64 * self.scale as f64;
        let half = width as f64 * self.scale as f64 * 0.5;
        let outer = ellipse_polygon(dcx, dcy, dr + half, dr + half);
        if outer.len() < 3 {
            return;
        }
        let inner_r = dr - half;
        if inner_r > 0.0 {
            let mut inner = ellipse_polygon(dcx, dcy, inner_r, inner_r);
            if inner.len() >= 3 {
                inner.reverse();
                self.rasterize_contours_solid(&[outer, inner], color);
                return;
            }
        }
        self.rasterize_contours_solid(&[outer], color);
    }

    /// 折线（圆角连接/线帽）。`closed` 时首尾相连。
    pub fn polyline(&mut self, pts: &[(f32, f32)], color: u32, width: f32, closed: bool) {
        if pts.len() < 2 || !(width > 0.0) || !width.is_finite() || (color >> 24) == 0 {
            return;
        }
        let dev: Vec<(f64, f64)> = pts
            .iter()
            .map(|&(x, y)| (to_dev_f(x, self.scale) as f64, to_dev_f(y, self.scale) as f64))
            .collect();
        self.stroke_polyline_sdf(&dev, width as f64 * self.scale as f64 * 0.5, closed, color);
    }

    /// 填充多边形（自动闭合），抗锯齿。
    pub fn fill_polygon(&mut self, pts: &[(f32, f32)], color: u32) {
        if pts.len() < 3 || (color >> 24) == 0 {
            return;
        }
        let dev: Vec<Pt> = pts
            .iter()
            .map(|&(x, y)| (to_dev_f(x, self.scale) as f64, to_dev_f(y, self.scale) as f64))
            .collect();
        self.rasterize_contours_solid(&[dev], color);
    }

    /// 椭圆描边（圆心 + 半径），用于非正圆或需要精确控制的情况。
    pub fn stroke_ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, color: u32, width: f32) {
        if !(rx > 0.0) || !(ry > 0.0) || !rx.is_finite() || !ry.is_finite() || !(width > 0.0) || !width.is_finite() || (color >> 24) == 0 {
            return;
        }
        let dcx = to_dev_f(cx, self.scale) as f64;
        let dcy = to_dev_f(cy, self.scale) as f64;
        let drx = rx as f64 * self.scale as f64;
        let dry = ry as f64 * self.scale as f64;
        let half = width as f64 * self.scale as f64 * 0.5;
        let outer = ellipse_polygon(dcx, dcy, drx + half, dry + half);
        if outer.len() < 3 {
            return;
        }
        let inner_rx = drx - half;
        let inner_ry = dry - half;
        if inner_rx > 0.0 && inner_ry > 0.0 {
            let mut inner = ellipse_polygon(dcx, dcy, inner_rx, inner_ry);
            if inner.len() >= 3 {
                inner.reverse();
                self.rasterize_contours_solid(&[outer, inner], color);
                return;
            }
        }
        self.rasterize_contours_solid(&[outer], color);
    }

    /// 单行文字，在 `rect` 内按对齐方式排布。返回实际绘制宽度（逻辑 px，可能被 rect 截断）。
    /// 不传 ellipsis 时文字可能被 rect 裁掉；通常配合 `text_ellipsis` 使用。
    pub fn text(
        &mut self,
        s: &str,
        r: Rect,
        font: Font,
        color: u32,
        h: HAlign,
        v: VAlign,
    ) -> f32 {
        self.draw_text_aligned(s, r, font, color, h, v, false)
    }

    /// 单行文字，超宽时末尾显示省略号（DT_END_ELLIPSIS）。返回绘制宽度。
    pub fn text_ellipsis(
        &mut self,
        s: &str,
        r: Rect,
        font: Font,
        color: u32,
        h: HAlign,
        v: VAlign,
    ) -> f32 {
        self.draw_text_aligned(s, r, font, color, h, v, true)
    }

    fn draw_text_aligned(
        &mut self,
        s: &str,
        r: Rect,
        font: Font,
        color: u32,
        h: HAlign,
        v: VAlign,
        ellipsis: bool,
    ) -> f32 {
        if s.is_empty() || !(r.w > 0.0) || !(r.h > 0.0) {
            return 0.0;
        }
        self.flush_gdi();
        let family = resolve_family(font.family, s);
        let Some(cf) = cached_font(self.dib.hdc, font, family, self.scale) else {
            return 0.0;
        };
        let wide = utf16(s);
        let mut size = SIZE { cx: 0, cy: 0 };
        unsafe {
            if let Some(old) = select_font(self.dib.hdc, cf.hfont) {
                let _ = GetTextExtentPoint32W(self.dib.hdc, wide.as_ptr(), wide.len() as i32, &mut size);
                SelectObject(self.dib.hdc, old);
            }
        }
        let measured = size.cx as f32 / self.scale;
        let drawn_width = measured.min(r.w).max(0.0);
        let alpha = (color >> 24) as u8;
        if alpha == 0 {
            return drawn_width;
        }
        let (left, top, right, bottom) = rect_edges(r, self.scale);
        if right <= left || bottom <= top {
            return 0.0;
        }
        let flags = DT_SINGLELINE
            | DT_NOPREFIX
            | horizontal_flag(h)
            | vertical_flag(v)
            | if ellipsis { DT_END_ELLIPSIS } else { 0 };

        if alpha == 255 {
            let mut rc = RECT { left, top, right, bottom };
            unsafe {
                if let Some(old) = begin_gdi_text(self.dib.hdc, &cf, color) {
                    DrawTextW(self.dib.hdc, wide.as_ptr(), wide.len() as i32, &mut rc, flags);
                    SelectObject(self.dib.hdc, old);
                }
            }
        } else {
            self.draw_translucent_aligned(&wide, left, top, right, bottom, flags, &cf, color, alpha);
        }
        drawn_width
    }

    /// 取当前 GDI 裁剪区的副本（供手动逐像素合成使用）。
    /// 外层 `None` 表示区域查询失败；为了不越出裁剪框，此时半透明文字选择不画。
    fn current_clip_region(&self) -> Option<ClipRegion> {
        if self.clip_stack.is_empty() {
            return Some(ClipRegion(null_mut()));
        }
        unsafe {
            let hrgn = CreateRectRgn(0, 0, 0, 0);
            if hrgn.is_null() {
                return None;
            }
            // 1 = 已把 DC 的裁剪区复制进 hrgn；0 = 没有裁剪区；-1 = 失败。
            let kind = GetClipRgn(self.dib.hdc, hrgn);
            if kind == 1 {
                Some(ClipRegion(hrgn))
            } else {
                let _ = DeleteObject(hrgn);
                // 画布有活动的裁剪栈时必须有 GDI 区域；查询失败则宁可跳过也不能越界绘制。
                None
            }
        }
    }

    /// 把一张「白字画在黑底上」的临时 DIB 当作覆盖率掩码，按 `alpha × coverage`
    /// 逐通道混入主 DIB。
    ///
    /// 白字在黑底上的 R/G/B 就是 ClearType 子像素在各通道的覆盖率；完全未覆盖的像素是 0，
    /// 所以不会像整矩形 AlphaBlend 那样把暗背景一并叠上去。前景色只在被覆盖的像素上生效，
    /// 目标为纯黑或某通道为 0 也不影响掩码读取。目标 DC 的 GDI 裁剪区在手动写内存时不会自动
    /// 生效，因此这里用 `PtInRegion` 逐像素遵守同一裁剪区。
    fn composite_text_mask(&mut self, mask: &RawDib, x0: i32, y0: i32, color: u32, alpha: u8) {
        let mw = mask.width;
        let mh = mask.height;
        if alpha == 0 || mw <= 0 || mh <= 0 {
            return;
        }
        if x0 < 0 || y0 < 0 || x0 + mw > self.dib.width || y0 + mh > self.dib.height {
            return;
        }
        let Some(clip) = self.current_clip_region() else {
            return;
        };
        const DENOM: u32 = 255 * 255;
        const HALF: u32 = DENOM / 2;
        let a = alpha as u32;
        let fg_r = (color >> 16) & 0xFF;
        let fg_g = (color >> 8) & 0xFF;
        let fg_b = color & 0xFF;
        let check_clip = !clip.0.is_null();

        #[inline]
        fn channel(dst: u32, fg: u32, weight: u32) -> u32 {
            // weight = alpha(0..=255) * coverage(0..=255)；与 8 位逐通道线性混合等价后四舍五入。
            (dst * (DENOM - weight) + fg * weight + HALF) / DENOM
        }

        unsafe {
            let stride = mw as usize;
            let count = stride * mh as usize;
            let mask_pixels = std::slice::from_raw_parts(mask.bits as *const u32, count);
            let dest_stride = self.dib.width as usize;
            let dest_count = dest_stride * self.dib.height as usize;
            let dest_pixels = std::slice::from_raw_parts_mut(self.dib.bits as *mut u32, dest_count);
            for row in 0..mh {
                let py = y0 + row;
                let mask_row = row as usize * stride;
                let dest_row = py as usize * dest_stride;
                for col in 0..mw {
                    let m = mask_pixels[mask_row + col as usize];
                    let cov_b = m & 0xFF;
                    let cov_g = (m >> 8) & 0xFF;
                    let cov_r = (m >> 16) & 0xFF;
                    if (cov_r | cov_g | cov_b) == 0 {
                        continue;
                    }
                    let px = x0 + col;
                    if check_clip && PtInRegion(clip.0, px, py) == 0 {
                        continue;
                    }
                    let dst = &mut dest_pixels[dest_row + px as usize];
                    let d = *dst;
                    // 画布是不透明的 backing store：保留目标 alpha 字节，只混 RGB。
                    let r = channel((d >> 16) & 0xFF, fg_r, a * cov_r);
                    let g = channel((d >> 8) & 0xFF, fg_g, a * cov_g);
                    let b = channel(d & 0xFF, fg_b, a * cov_b);
                    *dst = (d & 0xFF00_0000) | (r << 16) | (g << 8) | b;
                }
            }
            // 使后续 GDI 调用看到已经直接写入 DIB 内存的混合结果。
            GdiFlush();
        }
    }

    /// 半透明单行文字：在黑色临时 DIB 上用白色画 ClearType 作为覆盖率掩码，再逐通道混入主 DIB。
    /// 这样得到的是对目标像素的真实混合，且未覆盖的背景像素完全保持不变。
    #[allow(clippy::too_many_arguments)]
    fn draw_translucent_aligned(
        &mut self,
        wide: &[u16],
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        flags: u32,
        cf: &CachedFont,
        color: u32,
        alpha: u8,
    ) {
        let x0 = left.max(0);
        let y0 = top.max(0);
        let x1 = right.min(self.dib.width);
        let y1 = bottom.min(self.dib.height);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let tw = x1 - x0;
        let th = y1 - y0;
        let Some(mut tmp) = RawDib::new(tw, th) else { return };
        tmp.fill(0xFF00_0000);
        let mut rc = RECT {
            left: left - x0,
            top: top - y0,
            right: right - x0,
            bottom: bottom - y0,
        };
        unsafe {
            // 掩码用纯白：RGB 通道值即覆盖率，与最终前景色及目标底色无关。
            if let Some(old) = begin_gdi_text(tmp.hdc, cf, 0xFFFF_FFFF) {
                DrawTextW(tmp.hdc, wide.as_ptr(), wide.len() as i32, &mut rc, flags);
                SelectObject(tmp.hdc, old);
            }
            GdiFlush();
        }
        self.composite_text_mask(&tmp, x0, y0, color, alpha);
        // tmp 在块尾 Drop：选回旧位图、删 DIB、删 DC。
    }

    /// 带字间距的单行文字（从 `x` 开始，`y_top` 为文字行的顶部，按字体自然行高）。
    /// 用于 letter-spacing 的 eyebrow / 小标签；调用方自己处理大写。返回总宽度（逻辑 px）。
    pub fn tracked_text(
        &mut self,
        s: &str,
        x: f32,
        y_top: f32,
        font: Font,
        color: u32,
        tracking: f32,
    ) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        self.flush_gdi();
        let family = resolve_family(font.family, s);
        let Some(cf) = cached_font(self.dib.hdc, font, family, self.scale) else {
            return 0.0;
        };
        let track_dev = if tracking.is_finite() { tracking * self.scale } else { 0.0 };
        let alpha = (color >> 24) as u8;

        // 逐字符测量：每个 char 单独编码（代理对保留两个 UTF-16 单元）。
        let mut advances: Vec<(Vec<u16>, f32)> = Vec::new();
        let mut total_dev = 0.0f32;
        let mut buf = [0u16; 2];
        unsafe {
            if let Some(old) = select_font(self.dib.hdc, cf.hfont) {
                for ch in s.chars() {
                    let units = ch.encode_utf16(&mut buf);
                    let mut sz = SIZE { cx: 0, cy: 0 };
                    let _ = GetTextExtentPoint32W(self.dib.hdc, units.as_ptr(), units.len() as i32, &mut sz);
                    let adv = sz.cx as f32;
                    total_dev += adv;
                    advances.push((units.to_vec(), adv));
                }
                SelectObject(self.dib.hdc, old);
            }
        }
        if advances.is_empty() {
            return 0.0;
        }
        let gaps = advances.len().saturating_sub(1) as f32;
        let total_logical = (total_dev + track_dev * gaps) / self.scale;
        if alpha == 0 {
            return total_logical;
        }

        let x_dev = (x * self.scale).round() as i32;
        let y_dev = (y_top * self.scale).round() as i32;
        let end_x = (x_dev as f32 + total_dev + track_dev * gaps).ceil() as i32;
        let natural_bottom = y_dev.saturating_add(cf.tm_height);

        if alpha == 255 {
            unsafe {
                if let Some(old) = begin_gdi_text(self.dib.hdc, &cf, color) {
                    let mut cursor = x_dev as f32;
                    for (units, adv) in &advances {
                        let ox = cursor.round() as i32;
                        ExtTextOutW(
                            self.dib.hdc,
                            ox,
                            y_dev,
                            0,
                            null(),
                            units.as_ptr(),
                            units.len() as u32,
                            null(),
                        );
                        cursor += *adv + track_dev;
                    }
                    SelectObject(self.dib.hdc, old);
                }
            }
        } else {
            // 逐字符 ExtTextOutW 的推进量只覆盖字符单元格，最右字符的侧边/斜体/亚像素滤色可伸出
            // 推进边界之外（不透明路径直接画在主 DC 上，这些伸出像素是可见的）。临时掩码因此留出
            // 一个以字体行高为界的过冲余量，保证半透明与不透明两条路径的字形范围一致；画布边界
            // 和 GDI 裁剪区仍由 clamp 与 composite_text_mask 精确约束。
            let margin = cf.tm_height.max(2) + 2;
            let x0 = x_dev.saturating_sub(margin).max(0);
            let y0 = y_dev.saturating_sub(margin).max(0);
            let x1 = end_x.saturating_add(margin).min(self.dib.width);
            let y1 = natural_bottom.saturating_add(margin).min(self.dib.height);
            if x1 > x0 && y1 > y0 {
                let tw = x1 - x0;
                let th = y1 - y0;
                if let Some(mut tmp) = RawDib::new(tw, th) {
                    tmp.fill(0xFF00_0000);
                    unsafe {
                        // 与 DrawText 路径相同：纯白在纯黑上的 RGB 通道就是逐通道覆盖率。
                        if let Some(old) = begin_gdi_text(tmp.hdc, &cf, 0xFFFF_FFFF) {
                            let mut cursor = x_dev as f32;
                            for (units, adv) in &advances {
                                let ox = cursor.round() as i32;
                                ExtTextOutW(
                                    tmp.hdc,
                                    ox - x0,
                                    y_dev - y0,
                                    0,
                                    null(),
                                    units.as_ptr(),
                                    units.len() as u32,
                                    null(),
                                );
                                cursor += *adv + track_dev;
                            }
                            SelectObject(tmp.hdc, old);
                        }
                        GdiFlush();
                    }
                    self.composite_text_mask(&tmp, x0, y0, color, alpha);
                }
            }
        }
        total_logical
    }

    /// 测量单行文字宽度（逻辑 px）。
    pub fn text_width(&mut self, s: &str, font: Font) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        self.flush_gdi();
        let family = resolve_family(font.family, s);
        let Some(cf) = cached_font(self.dib.hdc, font, family, self.scale) else {
            return 0.0;
        };
        let wide = utf16(s);
        let mut size = SIZE { cx: 0, cy: 0 };
        unsafe {
            if let Some(old) = select_font(self.dib.hdc, cf.hfont) {
                let _ = GetTextExtentPoint32W(self.dib.hdc, wide.as_ptr(), wide.len() as i32, &mut size);
                SelectObject(self.dib.hdc, old);
            }
        }
        size.cx as f32 / self.scale
    }

    /// 字体行高（逻辑 px，GDI tmHeight / scale）。用于粗略垂直排布。
    pub fn line_height(&mut self, font: Font) -> f32 {
        self.line_height_for(font, font.family)
    }

    /// 指定实际字族的行高（`Display` 遇 CJK 会解析为 `Body`，段落排布需按真实字族取 tmHeight）。
    fn line_height_for(&mut self, font: Font, family: Family) -> f32 {
        self.flush_gdi();
        let Some(cf) = cached_font(self.dib.hdc, font, family, self.scale) else {
            return 0.0;
        };
        cf.tm_height as f32 / self.scale
    }

    /// 自动折行段落：`x,y` 为左上角，`width` 为最大宽度，行距 `line_height`（逻辑 px）。
    /// 返回占用的总高度。支持显式 `\n`，空行也占一行。
    pub fn paragraph(
        &mut self,
        s: &str,
        x: f32,
        y: f32,
        width: f32,
        font: Font,
        color: u32,
        line_height: f32,
        max_lines: usize,
    ) -> f32 {
        if s.is_empty() || max_lines == 0 || !(width > 0.0) || width.is_nan() {
            return 0.0;
        }
        let lh = if line_height.is_finite() { line_height.max(0.0) } else { 0.0 };
        let mut lines = {
            let mut measure = |line: &str| self.text_width(line, font);
            // 多折一行用于判断是否被 max_lines 截断。
            wrap_lines(s, width, max_lines.saturating_add(1), &mut measure)
        };
        if lines.is_empty() {
            return 0.0;
        }
        let truncated = lines.len() > max_lines;
        if truncated {
            lines.truncate(max_lines);
        }
        // 每行可能因 CJK 回退到 Body；取实际用到的字族行高的最大值，避免用 Georgia 的
        // tmHeight 裁掉中文字形。
        let mut natural_h = lh;
        for line in &lines {
            let family = resolve_family(font.family, line);
            natural_h = natural_h.max(self.line_height_for(font, family));
        }
        let last = lines.len().saturating_sub(1);
        for (i, line) in lines.iter().enumerate() {
            let top = y + i as f32 * lh;
            let draw_rect = Rect::new(x, top, width, natural_h);
            if truncated && i == last {
                let mut shown = String::with_capacity(line.len() + 3);
                shown.push_str(line);
                shown.push('…');
                self.text_ellipsis(&shown, draw_rect, font, color, HAlign::Left, VAlign::Top);
            } else if !line.is_empty() {
                self.text(line, draw_rect, font, color, HAlign::Left, VAlign::Top);
            }
        }
        lines.len() as f32 * lh
    }

    /// 只测量段落高度（不绘制）。
    pub fn measure_paragraph(&mut self, s: &str, width: f32, font: Font, line_height: f32) -> f32 {
        if s.is_empty() || !(width > 0.0) || width.is_nan() {
            return 0.0;
        }
        let lh = if line_height.is_finite() { line_height.max(0.0) } else { 0.0 };
        let mut measure = |line: &str| self.text_width(line, font);
        let lines = wrap_lines(s, width, usize::MAX, &mut measure);
        lines.len() as f32 * lh
    }

    /// 矩形裁剪（嵌套安全）。矢量侧保存整像素矩形；GDI 侧 SaveDC + IntersectClipRect 约束文字。
    pub fn push_clip(&mut self, r: Rect) {
        self.flush_gdi();
        let gdi_saved = unsafe { SaveDC(self.dib.hdc) };
        let (left, top, right, bottom) = rect_edges(r, self.scale);
        let empty = !(r.w > 0.0) || !(r.h > 0.0) || right <= left || bottom <= top;
        let vector = if empty {
            VectorClip::Empty
        } else {
            VectorClip::Rect { left, top, right, bottom }
        };
        unsafe {
            if empty {
                let _ = IntersectClipRect(self.dib.hdc, 0, 0, 0, 0);
            } else {
                let _ = IntersectClipRect(self.dib.hdc, left, top, right, bottom);
            }
        }
        self.clip_stack.push(ClipState { gdi_saved, vector, round_mask_saved: None });
    }

    /// 圆角矩形裁剪（嵌套安全）。矢量侧逐像素连续覆盖率；GDI 侧 HRGN 约束文字。
    /// 默认 [`CornerStyle::Continuous`]，与同一矩形的填充/描边共用轮廓。
    pub fn push_round_clip(&mut self, r: Rect, radius: f32) {
        self.push_round_clip_styled(r, radius, CornerStyle::Continuous);
    }

    /// 与 [`Self::push_round_clip`] 相同，但可显式指定矢量轮廓样式。
    /// 文字侧的 GDI 区域仍由系统 `CreateRoundRectRgn` 近似（仅影响贴边文字，不进入矢量像素）。
    pub fn push_round_clip_styled(&mut self, r: Rect, radius: f32, style: CornerStyle) {
        self.flush_gdi();
        let gdi_saved = unsafe { SaveDC(self.dib.hdc) };
        let (left, top, right, bottom) = rect_edges(r, self.scale);
        if !(r.w > 0.0) || !(r.h > 0.0) || right <= left || bottom <= top {
            unsafe {
                let _ = IntersectClipRect(self.dib.hdc, 0, 0, 0, 0);
            }
            self.clip_stack.push(ClipState { gdi_saved, vector: VectorClip::Empty, round_mask_saved: None });
            return;
        }
        let dx = to_dev_f(r.x, self.scale);
        let dy = to_dev_f(r.y, self.scale);
        let dw = to_dev_f(r.x + r.w, self.scale) - dx;
        let dh = to_dev_f(r.y + r.h, self.scale) - dy;
        let rad = if radius.is_finite() { radius.max(0.0).min(r.w.min(r.h) * 0.5) } else { 0.0 };
        let rad_dev = (rad * self.scale).min(dw.min(dh) * 0.5);
        if rad_dev <= 0.01 || dw <= 0.0 || dh <= 0.0 {
            unsafe {
                let _ = IntersectClipRect(self.dib.hdc, left, top, right, bottom);
            }
            self.clip_stack.push(ClipState {
                gdi_saved,
                vector: VectorClip::Rect { left, top, right, bottom },
                round_mask_saved: None,
            });
            return;
        }
        let vector = VectorClip::RoundRect {
            x: dx as f64,
            y: dy as f64,
            w: dw as f64,
            h: dh as f64,
            r: rad_dev as f64,
        };
        // 矢量侧：把当前圆角形状并入覆盖掩码（与父圆角掩码取较小覆盖率）。
        let new_mask =
            build_round_clip_mask(self.dib.width, self.dib.height, self.round_clip_mask.as_deref(), vector, style);
        let old_mask = std::mem::replace(&mut self.round_clip_mask, Some(new_mask));
        // 文字侧：同一圆角形状的 GDI 区域（HRGN）。
        let ellipse_w = (rad_dev * 2.0).round() as i32;
        let ellipse_h = ellipse_w;
        unsafe {
            let hrgn: HRGN = CreateRoundRectRgn(left, top, right, bottom, ellipse_w.max(1), ellipse_h.max(1));
            if !hrgn.is_null() {
                let _ = ExtSelectClipRgn(self.dib.hdc, hrgn, RGN_AND);
                let _ = DeleteObject(hrgn);
            } else {
                let _ = IntersectClipRect(self.dib.hdc, left, top, right, bottom);
            }
        }
        self.clip_stack.push(ClipState { gdi_saved, vector, round_mask_saved: Some(old_mask) });
    }

    pub fn pop_clip(&mut self) {
        if let Some(state) = self.clip_stack.pop() {
            self.flush_gdi();
            unsafe {
                if state.gdi_saved != 0 {
                    RestoreDC(self.dib.hdc, state.gdi_saved);
                }
            }
            if let Some(old_mask) = state.round_mask_saved {
                self.round_clip_mask = old_mask;
            }
        }
    }

    /// 把画布内容 BitBlt 到目标 DC。可在同一画布上多次调用。
    pub fn present(&mut self, target_hdc: HDC) {
        if target_hdc.is_null() {
            return;
        }
        self.flush_gdi();
        unsafe {
            GdiFlush();
            let _ = BitBlt(target_hdc, 0, 0, self.dib.width, self.dib.height, self.dib.hdc, 0, 0, SRCCOPY);
            GdiFlush();
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // 先释放裁剪栈里的圆角掩码，再由 RawDib::drop 释放位图与 DC。
        self.clip_stack.clear();
        self.round_clip_mask = None;
    }
}

// ---------------------------------------------------------------------------
// 纯函数：段落折行
// ---------------------------------------------------------------------------

/// 纯函数：把文本按 `font` 和 `max_width` 折成多行。供 `paragraph` 与单元测试使用。
/// 规则：保留显式换行；拉丁文字优先在空格处断行，超长单词/CJK 按字符断行；不丢字符。
pub fn wrap_lines(s: &str, max_width: f32, max_lines: usize, measure: &mut dyn FnMut(&str) -> f32) -> Vec<String> {
    if s.is_empty() || max_lines == 0 {
        return Vec::new();
    }
    struct Wrapper<'a> {
        max_width: f32,
        max_lines: usize,
        measure: &'a mut dyn FnMut(&str) -> f32,
        lines: Vec<String>,
        full: bool,
    }

    impl<'a> Wrapper<'a> {
        fn fits(&mut self, text: &str) -> bool {
            (self.measure)(text) <= self.max_width
        }

        fn push(&mut self, line: String) {
            if self.full {
                return;
            }
            self.lines.push(line);
            if self.lines.len() >= self.max_lines {
                self.full = true;
            }
        }

        /// 从空或已有的 `cur` 开始逐字符塞入 `text`；单字符超宽时也独占一行以保证前进。
        fn place_chars(&mut self, cur: &mut String, text: &str) {
            for ch in text.chars() {
                if self.full {
                    return;
                }
                if cur.is_empty() {
                    let mut single = String::new();
                    single.push(ch);
                    if self.fits(&single) {
                        *cur = single;
                    } else {
                        // 单字符本身就超过 max_width：仍输出它，避免死循环/丢字符。
                        self.push(single);
                    }
                } else {
                    let mut cand = String::with_capacity(cur.len() + ch.len_utf8());
                    cand.push_str(cur);
                    cand.push(ch);
                    if self.fits(&cand) {
                        *cur = cand;
                    } else {
                        let old = std::mem::take(cur);
                        self.push(old);
                        if self.full {
                            return;
                        }
                        let mut single = String::new();
                        single.push(ch);
                        if self.fits(&single) {
                            *cur = single;
                        } else {
                            self.push(single);
                        }
                    }
                }
            }
        }

        /// 从空 `cur` 开始安置一个完整的词（优先整体放下，过宽才逐字符拆）。
        fn place_word(&mut self, cur: &mut String, word: &str) {
            debug_assert!(cur.is_empty());
            if self.fits(word) {
                *cur = word.to_string();
            } else {
                self.place_chars(cur, word);
            }
        }

        fn wrap_hard_line(&mut self, hard: &str) {
            if self.full {
                return;
            }
            // 按 ASCII 空格切成 (前导空格, 词) 段；词可含任意非空格字符（含 CJK）。
            let mut segments: Vec<(&str, &str)> = Vec::new();
            let mut trailing: &str = "";
            let bytes = hard.as_bytes();
            let mut i = 0usize;
            while i < bytes.len() {
                let sep_start = i;
                while i < bytes.len() && bytes[i] == b' ' {
                    i += 1;
                }
                let sep = &hard[sep_start..i];
                let word_start = i;
                while i < bytes.len() && bytes[i] != b' ' {
                    i += 1;
                }
                let word = &hard[word_start..i];
                if word.is_empty() {
                    trailing = sep;
                    break;
                }
                segments.push((sep, word));
            }

            if segments.is_empty() && trailing.is_empty() {
                // 空行也占一行。
                self.push(String::new());
                return;
            }

            let mut cur = String::new();
            for (sep, word) in segments {
                if self.full {
                    return;
                }
                if cur.is_empty() {
                    let mut cand = String::with_capacity(sep.len() + word.len());
                    cand.push_str(sep);
                    cand.push_str(word);
                    if self.fits(&cand) {
                        cur = cand;
                    } else {
                        // 行首空格 + 词整体放不下：按字符断行（空格也保留）。
                        self.place_chars(&mut cur, &cand);
                    }
                } else {
                    let mut cand = String::with_capacity(cur.len() + sep.len() + word.len());
                    cand.push_str(&cur);
                    cand.push_str(sep);
                    cand.push_str(word);
                    if self.fits(&cand) {
                        cur = cand;
                    } else {
                        // 优先在空格处断行：断点处的空格被吞掉，不进入行尾/行首。
                        let old = std::mem::take(&mut cur);
                        self.push(old);
                        if self.full {
                            return;
                        }
                        self.place_word(&mut cur, word);
                    }
                }
            }
            if !self.full && !trailing.is_empty() {
                if cur.is_empty() {
                    if self.fits(trailing) {
                        cur = trailing.to_string();
                    }
                } else {
                    let mut cand = String::with_capacity(cur.len() + trailing.len());
                    cand.push_str(&cur);
                    cand.push_str(trailing);
                    if self.fits(&cand) {
                        cur = cand;
                    }
                }
            }
            if !self.full && !cur.is_empty() {
                self.push(cur);
            }
        }
    }

    let mut wrapper = Wrapper {
        max_width: if max_width.is_nan() { 0.0 } else { max_width },
        max_lines,
        measure,
        lines: Vec::new(),
        full: false,
    };
    for hard in s.split('\n') {
        if wrapper.full {
            break;
        }
        wrapper.wrap_hard_line(hard);
    }
    wrapper.lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, MutexGuard};
    use windows_sys::Win32::Graphics::Gdi::{GetObjectW, LOGFONTW};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS};

    /// 所有真正创建 Canvas 的测试串行执行，避免并行测试的 GDI 对象数干扰泄漏断言。
    static GDI_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn lock() -> MutexGuard<'static, ()> {
        GDI_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn rgb_of(px: u32) -> (i32, i32, i32) {
        (((px >> 16) & 0xFF) as i32, ((px >> 8) & 0xFF) as i32, (px & 0xFF) as i32)
    }

    fn assert_near(px: u32, er: i32, eg: i32, eb: i32, tol: i32) {
        let (r, g, b) = rgb_of(px);
        assert!(
            (r - er).abs() <= tol && (g - eg).abs() <= tol && (b - eb).abs() <= tol,
            "pixel {px:#010x} -> ({r},{g},{b}), expected near ({er},{eg},{eb}) ±{tol}"
        );
    }

    /// 在给定区域里找「三通道都小于 threshold」的墨迹包围盒 (min_x, min_y, max_x, max_y)。
    /// 用于黑字压白底的可视化位置验证（ClearType 核心字形足够黑）。
    fn dark_bbox(c: &Canvas, x0: i32, y0: i32, x1: i32, y1: i32, threshold: i32) -> Option<(i32, i32, i32, i32)> {
        let mut found: Option<(i32, i32, i32, i32)> = None;
        for y in y0.max(0)..y1.min(c.dib.height) {
            for x in x0.max(0)..x1.min(c.dib.width) {
                let (r, g, b) = rgb_of(c.dib.pixel(x, y));
                if r < threshold && g < threshold && b < threshold {
                    found = Some(match found {
                        None => (x, y, x, y),
                        Some((ax, ay, bx, by)) => (ax.min(x), ay.min(y), bx.max(x), by.max(y)),
                    });
                }
            }
        }
        found
    }

    /// 画一块两轴都在变化的暖色/深色渐变底（测试直接写 DIB，模拟羊皮纸→咖啡渐变等非纯色背景）。
    fn gradient_canvas(w: i32, h: i32, top: [u8; 3], bottom: [u8; 3]) -> Canvas {
        gradient_canvas_at(w, h, 1.0, top, bottom)
    }

    fn gradient_canvas_at(w: i32, h: i32, scale: f32, top: [u8; 3], bottom: [u8; 3]) -> Canvas {
        let c = Canvas::new(w, h, scale);
        for y in 0..h {
            let ty = y as f32 / (h.max(2) - 1) as f32;
            for x in 0..w {
                let tx = x as f32 / (w.max(2) - 1) as f32;
                let t = (tx * 0.65 + ty * 0.35).clamp(0.0, 1.0);
                let mix = |ch: usize| -> u32 {
                    (top[ch] as f32 + (bottom[ch] as f32 - top[ch] as f32) * t).round() as u32
                };
                let px = 0xFF00_0000 | (mix(0) << 16) | (mix(1) << 8) | mix(2);
                unsafe {
                    *(c.dib.bits as *mut u32).add((y * w + x) as usize) = px;
                }
            }
        }
        c
    }

    fn snapshot(c: &Canvas) -> Vec<u32> {
        (0..c.dib.height)
            .flat_map(|y| (0..c.dib.width).map(move |x| (x, y)))
            .map(|(x, y)| c.dib.pixel(x, y))
            .collect()
    }

    /// 用一张独立的「纯白不透明文字画在纯黑底」参考图作为真实 GDI 字形覆盖率掩码，逐像素校验
    /// `actual`（半透明文字画在 `before` 快照的背景上）：
    /// - 掩码为 0 的像素（包括整块文字矩形里的空白、四处角落）必须与背景逐位相同；
    /// - 有覆盖的像素应等于逐通道 alpha × coverage 的线性混合（±2 吸收 8 位舍入）；
    /// - 目标 alpha 字节必须保留。
    /// 返回 (被字形覆盖的像素数, 三通道均 100% 覆盖的实心字形像素数)。
    fn assert_mask_composited(actual: &Canvas, before: &[u32], mask: &Canvas, color: u32, label: &str) -> (usize, usize) {
        assert_eq!(actual.dib.width, mask.dib.width, "{label}: width mismatch");
        assert_eq!(actual.dib.height, mask.dib.height, "{label}: height mismatch");
        let alpha = (color >> 24) & 0xFF;
        assert!((1..255).contains(&alpha), "{label}: test expects translucent color, got {color:#010x}");
        let (fr, fg, fb) = rgb_of(color);
        let mut covered = 0usize;
        let mut full = 0usize;
        let mut idx = 0usize;
        for y in 0..actual.dib.height {
            for x in 0..actual.dib.width {
                let was = before[idx];
                let now = actual.dib.pixel(x, y);
                let m = mask.dib.pixel(x, y) & 0x00FF_FFFF;
                assert_eq!(now & 0xFF00_0000, was & 0xFF00_0000, "{label}: alpha byte changed at ({x},{y})");
                if m == 0 {
                    assert_eq!(
                        now & 0x00FF_FFFF,
                        was & 0x00FF_FFFF,
                        "{label}: uncovered background pixel ({x},{y}) changed: {:#08x} -> {:#08x} (mask {m:#06x})",
                        was & 0x00FF_FFFF,
                        now & 0x00FF_FFFF
                    );
                    idx += 1;
                    continue;
                }
                covered += 1;
                let (br, bg, bb) = rgb_of(was);
                let cov_r = (m >> 16) & 0xFF;
                let cov_g = (m >> 8) & 0xFF;
                let cov_b = m & 0xFF;
                let denom = 255u32 * 255;
                let expect = |dst: i32, fg: i32, cov: u32| -> i32 {
                    let weight = alpha * cov;
                    ((dst as u32 * (denom - weight) + fg as u32 * weight + denom / 2) / denom) as i32
                };
                let er = expect(br, fr, cov_r);
                let eg = expect(bg, fg, cov_g);
                let eb = expect(bb, fb, cov_b);
                let (ar, ag, ab) = rgb_of(now);
                assert!(
                    (ar - er).abs() <= 2 && (ag - eg).abs() <= 2 && (ab - eb).abs() <= 2,
                    "{label}: covered pixel ({x},{y}) got ({ar},{ag},{ab}), expected ≈({er},{eg},{eb}) from bg ({br},{bg},{bb}), fg ({fr},{fg},{fb}), alpha {alpha}, mask {m:#08x}"
                );
                if cov_r == 255 && cov_g == 255 && cov_b == 255 {
                    full += 1;
                }
                idx += 1;
            }
        }
        (covered, full)
    }

    fn logfont_of(hfont: HFONT) -> LOGFONTW {
        let mut lf: LOGFONTW = unsafe { std::mem::zeroed() };
        let n = unsafe { GetObjectW(hfont, std::mem::size_of::<LOGFONTW>() as i32, &mut lf as *mut _ as *mut c_void) };
        assert!(n > 0, "GetObjectW(LOGFONTW) failed");
        lf
    }

    fn face_of(lf: &LOGFONTW) -> String {
        lf.lfFaceName.iter().take_while(|&&u| u != 0).map(|&u| char::from_u32(u as u32).unwrap_or('?')).collect()
    }

    #[test]
    fn wrap_lines_keeps_explicit_newlines_and_limits_lines() {
        let mut measure = |s: &str| s.chars().count() as f32 * 10.0;
        let lines = wrap_lines("one two three\nfour", 80.0, 10, &mut measure);
        assert_eq!(lines[0], "one two");
        assert!(lines.iter().any(|l| l == "four"));
        let lines = wrap_lines("aaaa aaaa aaaa", 50.0, 2, &mut measure);
        assert!(lines.len() <= 2);
    }

    #[test]
    fn font_size_is_stored_in_quarter_pixels() {
        let f = Font::new(Family::Body, 12.5, Weight::Semibold);
        assert!((f.px() - 12.5).abs() < 0.01);
        assert_eq!(f, Font::new(Family::Body, 12.5, Weight::Semibold));
    }

    #[test]
    fn wrap_lines_cjk_long_words_empty_lines_and_edge_cases() {
        let mut measure = |s: &str| s.chars().count() as f32 * 10.0;
        // CJK 按字符断行。
        assert_eq!(wrap_lines("世界你好", 30.0, 10, &mut measure), vec!["世界你", "好"]);
        // 超长拉丁单词按字符断行。
        assert_eq!(wrap_lines("abcdefghij", 30.0, 10, &mut measure), vec!["abc", "def", "ghi", "j"]);
        // 显式换行与空行保留。
        assert_eq!(wrap_lines("a\n\nb", 100.0, 10, &mut measure), vec!["a", "", "b"]);
        assert_eq!(wrap_lines("\n", 100.0, 10, &mut measure), vec!["", ""]);
        // 空字符串没有可视行；max_lines == 0 返回空。
        assert!(wrap_lines("", 100.0, 10, &mut measure).is_empty());
        assert!(wrap_lines("a b c", 100.0, 0, &mut measure).is_empty());
        // 中英混排：在空格处优先断行，词内中文在必要时逐字断。
        let wrapped = wrap_lines("Coffee 工坊 Roast 咖啡", 80.0, 10, &mut measure);
        assert_eq!(wrapped, vec!["Coffee", "工坊 Roast", "咖啡"]);
        // 单字符即超过 max_width：也会前进且不丢字符。
        let narrow = wrap_lines("abc", 5.0, 10, &mut measure);
        assert_eq!(narrow, vec!["a", "b", "c"]);
        // 空格在断点处被吞掉，但同行内的多空格保留。
        // 断点处的连续空格被吞掉（b 另起一行）；能放下时行内空格原样保留。
        assert_eq!(wrap_lines("a   b c", 40.0, 10, &mut measure), vec!["a", "b c"]);
        assert_eq!(wrap_lines("a   b", 60.0, 10, &mut measure), vec!["a   b"]);
        // 多行上限跨显式换行同样生效。
        assert_eq!(wrap_lines("a\nb\nc", 100.0, 2, &mut measure), vec!["a", "b"]);
    }

    #[test]
    fn canvas_reports_scaled_logical_size_and_ignores_degenerate_inputs() {
        let _lk = lock();
        let mut c = Canvas::new(300, 150, 2.0);
        assert_eq!(c.scale(), 2.0);
        assert_eq!(c.logical_size(), (150.0, 75.0));
        c.clear(0xFFFFFFFF);
        // 退化矩形/零宽线/空点集都必须安全无副作用。
        c.fill_rect(Rect::new(10.0, 10.0, 0.0, 20.0), 0xFFFF0000);
        c.fill_round_rect(Rect::new(10.0, 10.0, -5.0, 20.0), 8.0, 0xFFFF0000);
        c.stroke_round_rect(Rect::new(5.0, 5.0, 20.0, 20.0), 8.0, 0xFFFF0000, 0.0);
        c.line(0.0, 0.0, 10.0, 10.0, 0xFFFF0000, 0.0);
        c.fill_circle(10.0, 10.0, 0.0, 0xFFFF0000);
        c.stroke_circle(10.0, 10.0, 5.0, 0xFFFF0000, 0.0);
        c.polyline(&[(1.0, 1.0)], 0xFFFF0000, 2.0, false);
        c.fill_polygon(&[(1.0, 1.0), (2.0, 2.0)], 0xFFFF0000);
        c.stroke_ellipse(10.0, 10.0, 0.0, 5.0, 0xFFFF0000, 2.0);
        assert!(dark_bbox(&c, 0, 0, 300, 150, 250).is_none());

        // 非正缩放回退到 1.0；0 尺寸画布不崩溃（至少 1x1）。
        let c2 = Canvas::new(0, 0, -3.0);
        assert_eq!(c2.scale(), 1.0);
        assert_eq!(c2.logical_size(), (1.0, 1.0));
    }

    #[test]
    fn fill_rect_alpha_blends_over_background_and_scales() {
        let _lk = lock();
        let mut c = Canvas::new(40, 20, 1.0);
        c.clear(0xFFFFFFFF);
        c.fill_rect(Rect::new(0.0, 0.0, 20.0, 20.0), 0x80FF0000);
        // 50% 红叠在白底：R=255，G/B≈127。
        assert_near(c.dib.pixel(10, 10), 255, 127, 127, 2);
        assert_eq!(c.dib.pixel(30, 10), 0xFFFFFFFF);
        // 50% 黑叠在白底：≈127。
        c.fill_rect(Rect::new(20.0, 0.0, 10.0, 10.0), 0x80000000);
        assert_near(c.dib.pixel(25, 5), 127, 127, 127, 2);
        // 完全透明不产生任何变化。
        c.fill_rect(Rect::new(20.0, 10.0, 20.0, 10.0), 0x00FFFFFF);
        assert_eq!(c.dib.pixel(25, 15), 0xFFFFFFFF);

        // 缩放 2x：逻辑 5x5 的矩形干净覆盖 10x10 设备像素。
        let mut s = Canvas::new(40, 40, 2.0);
        s.clear(0xFFFFFFFF);
        s.fill_rect(Rect::new(5.0, 5.0, 5.0, 5.0), 0xFF00FF00);
        assert_eq!(s.dib.pixel(10, 10), 0xFF00FF00);
        assert_eq!(s.dib.pixel(19, 19), 0xFF00FF00);
        assert_eq!(s.dib.pixel(9, 10), 0xFFFFFFFF);
        assert_eq!(s.dib.pixel(20, 19), 0xFFFFFFFF);
    }

    #[test]
    fn horizontal_gradient_interpolates_colors_and_alpha_smoothly() {
        let _lk = lock();
        // 两色渐变：左端近黑、右端近白，中间为过渡；每个像素铺满整个矩形高度。
        let mut c = Canvas::new(100, 12, 1.0);
        c.clear(0xFF000000);
        c.fill_horizontal_gradient(
            Rect::new(0.0, 0.0, 100.0, 12.0),
            &[(0.0, 0xFF101010), (1.0, 0xFFF0F0F0)],
        );
        let left = c.dib.pixel(1, 6) & 0xFF;
        let mid = c.dib.pixel(50, 6) & 0xFF;
        let right = c.dib.pixel(98, 6) & 0xFF;
        assert!(left < 40 && (100..=150).contains(&mid) && right > 215, "left={left} mid={mid} right={right}");
        assert_eq!(c.dib.pixel(50, 0) & 0xFF, mid);

        // 多色标 + 真实 alpha：透明→半透明红→透明的钟形光带叠在白底上，中心最红、两端不变；
        // 相邻采样单调变化，证明是一条平滑渐变而非分离的细条。
        let mut d = Canvas::new(96, 12, 1.0);
        d.clear(0xFFFFFFFF);
        let mut stops = Vec::new();
        for i in 0..=24 {
            let t = i as f32 / 24.0;
            let a = (128.0 * (std::f32::consts::PI * t).sin()).round() as u8;
            stops.push((t, ((a as u32) << 24) | 0x00FF_0000));
        }
        d.fill_horizontal_gradient(Rect::new(0.0, 0.0, 96.0, 12.0), &stops);
        let edge_l = d.dib.pixel(0, 6);
        let edge_r = d.dib.pixel(95, 6);
        // 端点 alpha≈0：只允许像素中心采样在 1~2 级亚像素上的舍入余量，底色必须仍是白。
        assert_near(edge_l, 255, 255, 255, 3);
        assert_near(edge_r, 255, 255, 255, 3);
        let center = d.dib.pixel(48, 6);
        let (r, g, b) = rgb_of(center);
        assert_eq!(r, 255);
        assert!((122..=132).contains(&g) && (122..=132).contains(&b), "center={center:#010x}");
        let mut prev_g = 255;
        for x in 0..=48 {
            let g = rgb_of(d.dib.pixel(x, 6)).1;
            assert!(g <= prev_g, "x={x}: g rose from {prev_g} to {g}");
            prev_g = g;
        }
    }

    #[test]
    fn round_rect_fill_and_inset_stroke_are_antialiased_and_crisp() {
        let _lk = lock();
        let mut c = Canvas::new(100, 100, 1.0);
        c.clear(0xFFFFFFFF);
        c.fill_round_rect(Rect::new(10.0, 10.0, 60.0, 40.0), 999.0, 0xFFFF0000);
        assert_eq!(c.dib.pixel(40, 30), 0xFFFF0000);
        // 半径 clamp 到 20 后是胶囊形：内侧像素完全不透明，左右/上下边缘沿圆弧有 AA。
        assert_eq!(c.dib.pixel(12, 35), 0xFFFF0000);
        assert_eq!(c.dib.pixel(68, 35), 0xFFFF0000);
        assert_eq!(c.dib.pixel(40, 10), 0xFFFF0000);
        assert_eq!(c.dib.pixel(40, 49), 0xFFFF0000);
        // 两角应是白底，圆弧边有抗锯齿的粉/红过渡像素。
        assert_eq!(c.dib.pixel(10, 10), 0xFFFFFFFF);
        assert_eq!(c.dib.pixel(69, 49), 0xFFFFFFFF);
        let mut aa_edges = 0;
        for y in 10..30 {
            for x in 10..30 {
                let px = c.dib.pixel(x, y);
                if px != 0xFFFF0000 && px != 0xFFFFFFFF {
                    aa_edges += 1;
                }
            }
        }
        assert!(aa_edges > 10, "corner should be anti-aliased with intermediate coverage, got {aa_edges} edge pixels");
        // 外部不渗色。
        assert_eq!(c.dib.pixel(9, 30), 0xFFFFFFFF);
        assert_eq!(c.dib.pixel(70, 30), 0xFFFFFFFF);

        // 小圆角（8px）有真正的直线段：直线边上的最外圈像素必须完全不透明。
        let mut s = Canvas::new(100, 100, 1.0);
        s.clear(0xFFFFFFFF);
        s.fill_round_rect(Rect::new(10.0, 10.0, 60.0, 40.0), 8.0, 0xFF2F6B4F);
        for &(x, y) in &[(10, 35), (11, 35), (69, 35), (40, 10), (40, 49), (40, 25)] {
            assert_eq!(s.dib.pixel(x, y), 0xFF2F6B4F, "straight edge/interior pixel ({x},{y}) should be solid");
        }
        for &(x, y) in &[(9, 35), (70, 35), (10, 10), (69, 49), (40, 9), (40, 50), (10, 9)] {
            assert_eq!(s.dib.pixel(x, y), 0xFFFFFFFF, "outside pixel ({x},{y}) should stay white");
        }
        let mut s_aa = 0;
        for y in 10..18 {
            for x in 10..18 {
                let px = s.dib.pixel(x, y);
                if px != 0xFF2F6B4F && px != 0xFFFFFFFF {
                    s_aa += 1;
                }
            }
        }
        assert!(s_aa > 5, "8px corner should have AA edge pixels, got {s_aa}");

        // 1px 发丝线内描边：落在 rect 最外一圈整像素，不糊到内部第二列。
        let mut h = Canvas::new(100, 100, 1.0);
        h.clear(0xFFFFFFFF);
        h.stroke_round_rect(Rect::new(10.0, 10.0, 60.0, 40.0), 0.0, 0xFF0000FF, 1.0);
        assert_eq!(h.dib.pixel(10, 30), 0xFF0000FF, "outer left pixel should be solid");
        assert_eq!(h.dib.pixel(69, 30), 0xFF0000FF, "outer right pixel should be solid");
        assert_eq!(h.dib.pixel(11, 30), 0xFFFFFFFF, "inner neighbor must stay clean");
        assert_eq!(h.dib.pixel(9, 30), 0xFFFFFFFF, "outside must stay clean");
        assert_eq!(h.dib.pixel(40, 30), 0xFFFFFFFF);
        // 2px 描边也全部内收。
        let mut h2 = Canvas::new(100, 100, 1.0);
        h2.clear(0xFFFFFFFF);
        h2.stroke_round_rect(Rect::new(10.0, 10.0, 60.0, 40.0), 8.0, 0xFF0000FF, 2.0);
        assert_eq!(h2.dib.pixel(10, 30), 0xFF0000FF);
        assert_eq!(h2.dib.pixel(11, 30), 0xFF0000FF);
        assert_eq!(h2.dib.pixel(12, 30), 0xFFFFFFFF);
        assert_eq!(h2.dib.pixel(40, 30), 0xFFFFFFFF);
    }

    #[test]
    fn circles_ellipses_polygons_and_polylines_draw_as_vectors() {
        let _lk = lock();
        let mut c = Canvas::new(110, 110, 1.0);
        c.clear(0xFFFFFFFF);
        c.fill_circle(30.0, 30.0, 15.0, 0xFFFF0000);
        assert_eq!(c.dib.pixel(30, 30), 0xFFFF0000);
        assert_eq!(c.dib.pixel(30, 16), 0xFFFF0000);
        assert_eq!(c.dib.pixel(30, 14), 0xFFFFFFFF);
        c.stroke_circle(75.0, 30.0, 15.0, 0xFF0000FF, 2.0);
        // 圆心 x=75，半径 15 → 右侧环带几何上覆盖 x∈[89,91]；切点处受 AA 覆盖略低于 100%，
        // 但两个像素都必须是蓝色主导，环带内外均为白底/空心。
        for &(x, y) in &[(89, 30), (90, 30)] {
            let (r, g, b) = rgb_of(c.dib.pixel(x, y));
            assert!(b > 200 && r < 40 && g < 40, "stroke pixel ({x},{y}) should be blue-dominant AA, got ({r},{g},{b})");
        }
        assert_eq!(c.dib.pixel(88, 30), 0xFFFFFFFF);
        assert_eq!(c.dib.pixel(75, 30), 0xFFFFFFFF);
        c.stroke_ellipse(30.0, 78.0, 20.0, 10.0, 0xFF008000, 2.0);
        // 椭圆切点同样是抗锯齿覆盖：像素以绿色为主导而非要求 100% 覆盖。
        let (er, eg, eb) = rgb_of(c.dib.pixel(49, 78));
        assert!(eg > 100 && er < 80 && eb < 80, "ellipse stroke pixel should be green-dominant AA, got ({er},{eg},{eb})");
        assert_eq!(c.dib.pixel(30, 78), 0xFFFFFFFF);
        c.fill_polygon(&[(60.0, 60.0), (95.0, 60.0), (77.5, 90.0)], 0xFFFF00FF, );
        assert_eq!(c.dib.pixel(78, 66), 0xFFFF00FF);
        assert_eq!(c.dib.pixel(62, 88), 0xFFFFFFFF);
        c.polyline(&[(10.0, 100.0), (30.0, 100.0), (30.0, 106.0)], 0xFF804000, 3.0, false);
        assert_eq!(c.dib.pixel(20, 100), 0xFF804000);
        assert_eq!(c.dib.pixel(30, 100), 0xFF804000);
        assert_eq!(c.dib.pixel(30, 106), 0xFF804000);
        // 圆帽：端点外延 1.5px，端帽覆盖得到的半透明像素不是纯白。
        assert_ne!(c.dib.pixel(30, 107), 0xFFFFFFFF);
        // 闭合折线：首尾连接段也应上色。
        c.polyline(&[(60.0, 100.0), (90.0, 100.0), (90.0, 106.0)], 0xFF008080, 2.0, true);
        assert_ne!(c.dib.pixel(75, 103), 0xFFFFFFFF, "closing segment should be drawn");
    }

    #[test]
    fn font_cache_maps_faces_weights_sizes_and_italic_to_gdi() {
        let _lk = lock();
        let c = Canvas::new(16, 16, 1.0);
        // 字重映射：Regular=400, Medium=500, Semibold=600, Bold=700。
        for (w, expected) in [
            (Weight::Regular, 400),
            (Weight::Medium, 500),
            (Weight::Semibold, 600),
            (Weight::Bold, 700),
        ] {
            let f = Font::new(Family::Body, 18.0, w);
            let cf = cached_font(c.dib.hdc, f, Family::Body, 1.0).expect("font cached");
            let lf = logfont_of(cf.hfont);
            assert_eq!(lf.lfWeight, expected, "weight {w:?}");
            assert_eq!(face_of(&lf), i18n::body_font_family(i18n::current_lang()));
            assert_eq!(lf.lfHeight, -18);
            assert_eq!(lf.lfItalic, 0);
        }
        // 族映射：Display Latin → Georgia；Display 含 CJK → Body；Mono → Consolas。
        let cf = cached_font(c.dib.hdc, Font::new(Family::Display, 20.0, Weight::Regular), Family::Display, 1.0).unwrap();
        assert_eq!(face_of(&logfont_of(cf.hfont)), "Georgia");
        assert_eq!(resolve_family(Family::Display, "Roast"), Family::Display);
        assert_eq!(resolve_family(Family::Display, "Coffee 工坊"), Family::Body);
        assert_eq!(resolve_family(Family::Display, "，"), Family::Body); // U+FF0C >= U+2E80
        assert_eq!(resolve_family(Family::Body, "Coffee"), Family::Body);
        assert_eq!(resolve_family(Family::Mono, "咖啡"), Family::Mono);
        let cf = cached_font(c.dib.hdc, Font::new(Family::Display, 20.0, Weight::Bold), Family::Body, 1.0).unwrap();
        let lf = logfont_of(cf.hfont);
        assert_eq!(face_of(&lf), i18n::body_font_family(i18n::current_lang()));
        assert_eq!(lf.lfWeight, 700);
        let cf = cached_font(c.dib.hdc, Font::new(Family::Mono, 13.0, Weight::Regular), Family::Mono, 1.0).unwrap();
        assert_eq!(face_of(&logfont_of(cf.hfont)), "Consolas");
        // 斜体与 DPI 缩放：字号(逻辑)*scale 四舍五入后取负的字符高度。
        let italic = Font::new(Family::Body, 14.5, Weight::Regular).italic();
        let cf = cached_font(c.dib.hdc, italic, Family::Body, 1.5).expect("scaled italic cached");
        let lf = logfont_of(cf.hfont);
        assert_eq!(lf.lfItalic, 1);
        assert_eq!(lf.lfWeight, 400);
        assert_eq!(lf.lfHeight, -(14.5f32 * 1.5).round() as i32);
        let body_face: Vec<u16> = i18n::body_font_family(i18n::current_lang()).encode_utf16().collect();
        assert_eq!(&lf.lfFaceName[..body_face.len()], &body_face[..], "face wide chars");
    }

    #[test]
    fn text_measures_renders_mixed_scripts_and_returns_clipped_width() {
        let _lk = lock();
        let mut c = Canvas::new(340, 120, 1.0);
        c.clear(0xFFFFFFFF);
        let f = Font::new(Family::Body, 18.0, Weight::Regular);
        let width = c.text_width("Hello 咖啡", f);
        assert!(width > 60.0 && width < 200.0, "unexpected width {width}");
        let lh = c.line_height(f);
        assert!(lh >= 18.0 && lh < 40.0, "unexpected tmHeight {lh}");

        // 不透明黑色文字：Top/Left 落在 rect 内，且只占据第一行的 40px 带。
        let drawn = c.text("Hello 咖啡", Rect::new(8.0, 8.0, 240.0, 40.0), f, 0xFF000000, HAlign::Left, VAlign::Top);
        assert!((drawn - width).abs() < 0.01);
        let bbox = dark_bbox(&c, 0, 0, 340, 120, 160).expect("text ink");
        assert!(bbox.0 >= 8 && bbox.0 <= 14, "left edge near rect.x: {bbox:?}");
        assert!(bbox.1 >= 8, "top ink must stay inside rect: {bbox:?}");
        assert!(bbox.2 < 248, "text must not exceed rect width: {bbox:?}");
        assert!(bbox.3 < 48, "text must not exceed rect height: {bbox:?}");

        // 窄 rect：返回值被 rect.w 截断。
        let clipped = c.text("Hello 咖啡", Rect::new(8.0, 55.0, 30.0, 30.0), f, 0xFF000000, HAlign::Left, VAlign::Top);
        assert!((clipped - 30.0).abs() < 0.01, "clipped return {clipped}");
        assert!(dark_bbox(&c, 40, 55, 340, 120, 200).is_none(), "no ink may spill past a clipped rect");

        // 对齐：在独立画布上比较墨迹包围盒。
        let check_align = |h: HAlign, v: VAlign| -> (i32, i32, i32, i32) {
            let mut a = Canvas::new(240, 80, 1.0);
            a.clear(0xFFFFFFFF);
            let r = Rect::new(40.0, 16.0, 160.0, 48.0);
            a.text("Coffee 咖啡", r, f, 0xFF000000, h, v);
            let bb = dark_bbox(&a, 0, 0, 240, 80, 160).expect("aligned ink");
            // 不得越出 rect。
            assert!(bb.0 >= 40 && bb.2 < 200, "horizontal overflow for {h:?}: {bb:?}");
            assert!(bb.1 >= 16 && bb.3 < 64, "vertical overflow for {v:?}: {bb:?}");
            bb
        };
        let left = check_align(HAlign::Left, VAlign::Top);
        let center = check_align(HAlign::Center, VAlign::Middle);
        let right = check_align(HAlign::Right, VAlign::Top);
        assert!(left.0 <= 44, "Left starts at rect.x: {left:?}");
        assert!(right.2 >= 194, "Right ends near rect.right: {right:?}");
        let cx = (center.0 + center.2) as f32 / 2.0;
        assert!((cx - 120.0).abs() <= 4.0, "Center horizontally centered: {center:?}");
        assert!(left.1 > center.1 || left.3 > center.1, "Middle should sit lower than Top: {left:?} vs {center:?}");
        assert!(left.3 < 64 && right.3 < 64);

        // 省略号：超宽文本被限制在 rect 内返回不超过 rect.w。
        let mut e = Canvas::new(140, 50, 1.0);
        e.clear(0xFFFFFFFF);
        let long = "Coffee Workshop 咖啡工坊需要省略号";
        assert!(e.text_width(long, f) > 80.0);
        let ret = e.text_ellipsis(long, Rect::new(4.0, 4.0, 80.0, 40.0), f, 0xFF000000, HAlign::Left, VAlign::Middle);
        assert!(ret > 0.0 && ret <= 80.0 + 0.01, "ellipsis return {ret}");
        let bb = dark_bbox(&e, 0, 0, 140, 50, 180).expect("ellipsized ink");
        assert!(bb.0 >= 4, "left overflow: {bb:?}");
        assert!(bb.2 < 84, "ellipsis must stay inside rect: {bb:?}");
    }

    #[test]
    fn translucent_text_and_tracked_text_blend_and_follow_layout() {
        let _lk = lock();
        let f = Font::new(Family::Body, 20.0, Weight::Semibold);
        let mut c = Canvas::new(200, 60, 1.0);
        c.clear(0xFFFFFFFF);
        c.text("半透明 Alpha", Rect::new(4.0, 6.0, 190.0, 44.0), f, 0x80000000, HAlign::Left, VAlign::Top);
        assert!(dark_bbox(&c, 4, 6, 194, 50, 235).is_some(), "translucent ink missing");
        // 最深像素应约为 50% 灰（127），而不是不透明黑（0）或没画（255）。
        let mut min_rgb = 255;
        for y in 0..60 {
            for x in 0..200 {
                let (r, _, _) = rgb_of(c.dib.pixel(x, y));
                min_rgb = min_rgb.min(r);
            }
        }
        assert!((112..=142).contains(&min_rgb), "translucent text min channel {min_rgb}, expected ~127");

        // 同样内容不透明画：最深接近 0。
        let mut o = Canvas::new(200, 60, 1.0);
        o.clear(0xFFFFFFFF);
        o.text("半透明 Alpha", Rect::new(4.0, 6.0, 190.0, 44.0), f, 0xFF000000, HAlign::Left, VAlign::Top);
        let mut min_opaque = 255;
        for y in 0..60 {
            for x in 0..200 {
                min_opaque = min_opaque.min(rgb_of(o.dib.pixel(x, y)).0);
            }
        }
        assert!(min_opaque < 30, "opaque text should reach near black, got {min_opaque}");

        // tracked_text：总宽 = 各字符 advance 之和 + tracking*(n-1)；墨迹从 x 起步、垂直落在自然行高内。
        let tf = Font::new(Family::Body, 13.0, Weight::Semibold);
        let mut t = Canvas::new(260, 70, 1.0);
        t.clear(0xFFFFFFFF);
        let base = t.text_width("ROAST", tf);
        let total = t.tracked_text("ROAST", 12.0, 10.0, tf, 0xFF000000, 3.0);
        let expected = base + 3.0 * 4.0;
        assert!((total - expected).abs() <= 1.0, "tracked total {total} vs {expected} (base {base})");
        let bb = dark_bbox(&t, 0, 0, 260, 70, 200).expect("tracked ink");
        assert!(bb.0 >= 10 && bb.0 <= 16, "tracked start x near 12: {bb:?}");
        assert!((bb.2 as f32) >= 12.0 + total - 6.0, "tracked text should span its full width: {bb:?}, total {total}");
        let nat_h = t.line_height(tf).ceil() as i32;
        assert!(bb.1 >= 9, "tracked ink above y_top: {bb:?}");
        assert!(bb.3 <= 10 + nat_h, "tracked ink below natural line height: {bb:?} (h={nat_h})");
        // 半透明 tracked_text 同样真实混合。
        let mut ta = Canvas::new(260, 70, 1.0);
        ta.clear(0xFFFFFFFF);
        let ret = ta.tracked_text("ROAST", 12.0, 10.0, tf, 0x80000000, 3.0);
        assert!((ret - expected).abs() <= 1.0);
        let mut min_t = 255;
        for y in 0..70 {
            for x in 0..260 {
                min_t = min_t.min(rgb_of(ta.dib.pixel(x, y)).0);
            }
        }
        assert!((112..=142).contains(&min_t), "translucent tracked min channel {min_t}");
    }

    #[test]
    fn translucent_text_blends_only_glyph_coverage_on_nonuniform_light_and_dark_backgrounds() {
        let _lk = lock();
        let (w, h) = (320, 72);
        let f = Font::new(Family::Body, 22.0, Weight::Bold);
        let text = "Coffee 咖啡工坊";
        let rect = Rect::new(10.0, 8.0, 300.0, 56.0);
        let ha = HAlign::Left;
        let va = VAlign::Middle;
        let scenarios: [(&str, [u8; 3], [u8; 3], [u8; 3]); 2] = [
            ("浅色羊皮纸渐变", [252, 245, 235], [210, 184, 154], [64, 32, 16]),
            ("深色咖啡渐变（含纯黑通道）", [80, 52, 36], [0, 0, 0], [255, 228, 184]),
        ];

        for (scene, top, bottom, fg) in scenarios {
            for alpha in [128u32, 200u32] {
                let label = format!("{scene} alpha={alpha}");
                let color = (alpha << 24) | ((fg[0] as u32) << 16) | ((fg[1] as u32) << 8) | fg[2] as u32;
                let mut c = gradient_canvas(w, h, top, bottom);
                let before = snapshot(&c);
                // 前提：背景确实是非纯色（首尾像素、多个通道都不同）。
                assert_ne!(before[0], before[before.len() - 1], "{label}: fixture background must vary");
                let first = rgb_of(before[0]);
                let last = rgb_of(before[before.len() - 1]);
                assert!(first.0 != last.0 && first.1 != last.1 && first.2 != last.2, "{label}: gradient should vary every channel");

                let drawn = c.text(text, rect, f, color, ha, va);
                assert!(drawn > 100.0, "{label}: measured text too narrow ({drawn})");

                // 独立参考：同字体/同 rect 的纯白不透明字直接由 GDI 画在纯黑底上，RGB = 逐通道覆盖率。
                let mut mask = Canvas::new(w, h, 1.0);
                mask.clear(0xFF00_0000);
                let mask_drawn = mask.text(text, rect, f, 0xFFFF_FFFF, ha, va);
                assert!((drawn - mask_drawn).abs() < 0.01, "{label}: translucent return width changed");

                let (covered, full) = assert_mask_composited(&c, &before, &mask, color, &label);
                assert!(covered > 300, "{label}: expected substantial glyph coverage, got {covered} px");
                assert!(full > 0, "{label}: expected fully covered glyph-core pixels (GDI mask max coverage), got none");

                // 旧实现把整块文字矩形混到目标上；这里矩形内除字形外的空白必须逐位保持背景。
                let mut untouched_inside = 0usize;
                let mut full_checked = 0usize;
                let mut idx = 0usize;
                for y in 0..h {
                    for x in 0..w {
                        let m = mask.dib.pixel(x, y) & 0x00FF_FFFF;
                        let inside = x >= 10 && x < 310 && y >= 8 && y < 64;
                        if inside && m == 0 {
                            assert_eq!(
                                c.dib.pixel(x, y) & 0x00FF_FFFF,
                                before[idx] & 0x00FF_FFFF,
                                "{label}: untouched background inside text rect changed at ({x},{y})"
                            );
                            untouched_inside += 1;
                        }
                        if m == 0x00FF_FFFF {
                            // 纯字形核心：没有抗锯齿折扣，应直接是 alpha 比例的前景/背景混合。
                            let (br, bg, bb) = rgb_of(before[idx]);
                            let expected = |dst: i32, fg: i32| -> i32 {
                                (dst * (255 - alpha as i32) + fg * alpha as i32 + 127) / 255
                            };
                            let (ar, ag, ab) = rgb_of(c.dib.pixel(x, y));
                            assert!(
                                (ar - expected(br, fg[0] as i32)).abs() <= 1
                                    && (ag - expected(bg, fg[1] as i32)).abs() <= 1
                                    && (ab - expected(bb, fg[2] as i32)).abs() <= 1,
                                "{label}: solid glyph pixel ({x},{y}) ({ar},{ag},{ab}) should be near alpha blend of bg ({br},{bg},{bb}) and fg {fg:?} at alpha {alpha}"
                            );
                            full_checked += 1;
                        }
                        idx += 1;
                    }
                }
                assert_eq!(full_checked, full, "{label}: full-coverage counter mismatch");
                assert!(untouched_inside > 1000, "{label}: expected plenty of untouched background inside the text rect, got {untouched_inside}");
                // 整块矩形四角（绝无墨迹）逐一核对，旧黑底 AlphaBlend 会把这些角一起压暗。
                for &(x, y) in &[(10, 8), (309, 8), (10, 63), (309, 63)] {
                    assert_eq!(
                        c.dib.pixel(x, y),
                        before[(y * w + x) as usize],
                        "{label}: text-rectangle corner ({x},{y}) must stay untouched"
                    );
                }
            }
        }
    }

    #[test]
    fn translucent_tracked_text_and_ellipsis_blend_only_glyphs_on_gradients() {
        let _lk = lock();
        let scenarios: [(&str, [u8; 3], [u8; 3], [u8; 3]); 2] = [
            ("浅色渐变", [250, 240, 226], [214, 190, 160], [107, 63, 35]),
            ("深色渐变", [72, 46, 32], [0, 0, 0], [245, 214, 168]),
        ];
        for (scene, top, bottom, fg) in scenarios {
            for alpha in [128u32, 200u32] {
                let color = (alpha << 24) | ((fg[0] as u32) << 16) | ((fg[1] as u32) << 8) | fg[2] as u32;

                // tracked_text：逐字符 ExtTextOutW 路径。非纯色背景上，仅字形覆盖处被混合。
                let (w, h) = (300, 72);
                let tf = Font::new(Family::Body, 14.0, Weight::Semibold);
                let label = format!("tracked {scene} alpha={alpha}");
                let mut t = gradient_canvas(w, h, top, bottom);
                let before = snapshot(&t);
                let ret = t.tracked_text("ROASTED DAILY", 14.0, 12.0, tf, color, 2.0);
                assert!(ret > 80.0, "{label}: tracked width too small ({ret})");
                let mut mask = Canvas::new(w, h, 1.0);
                mask.clear(0xFF00_0000);
                let mask_ret = mask.tracked_text("ROASTED DAILY", 14.0, 12.0, tf, 0xFFFF_FFFF, 2.0);
                assert!((ret - mask_ret).abs() < 0.01, "{label}: translucent tracked return width changed");
                let (covered, _) = assert_mask_composited(&t, &before, &mask, color, &label);
                assert!(covered > 100, "{label}: expected tracked glyph coverage, got {covered} px");
                // tracked 的自然行高包围盒（含上下留白、字间空隙）内，未覆盖处必须保持原背景。
                let mut untouched_in_band = 0usize;
                for y in 12..(12 + tf.px() as i32 + 4) {
                    for x in 14..(14 + ret.ceil() as i32 + 1) {
                        if mask.dib.pixel(x, y) & 0x00FF_FFFF == 0 {
                            assert_eq!(
                                t.dib.pixel(x, y),
                                before[(y * w + x) as usize],
                                "{label}: tracked text band background at ({x},{y}) must stay untouched"
                            );
                            untouched_in_band += 1;
                        }
                    }
                }
                assert!(untouched_in_band > 500, "{label}: expected untouched background inside tracked band, got {untouched_in_band}");

                // text_ellipsis：截断加省略号仍走同一半透明分支，只在墨迹处混合且不越出 rect。
                let ef = Font::new(Family::Body, 20.0, Weight::Semibold);
                let long = "Coffee Workshop 咖啡工坊：今日烘焙与手冲菜单";
                let rect = Rect::new(12.0, 10.0, 150.0, 44.0);
                let label = format!("ellipsis {scene} alpha={alpha}");
                let mut e = gradient_canvas(w, h, top, bottom);
                let before = snapshot(&e);
                assert!(e.text_width(long, ef) > rect.w, "{label}: fixture must actually truncate");
                let eret = e.text_ellipsis(long, rect, ef, color, HAlign::Center, VAlign::Middle);
                assert!(eret > 0.0 && eret <= rect.w + 0.01, "{label}: ellipsis returned width {eret}");
                let mut mask = Canvas::new(w, h, 1.0);
                mask.clear(0xFF00_0000);
                let mask_eret = mask.text_ellipsis(long, rect, ef, 0xFFFF_FFFF, HAlign::Center, VAlign::Middle);
                assert!((eret - mask_eret).abs() < 0.01, "{label}: translucent ellipsis return width changed");
                let (covered, _) = assert_mask_composited(&e, &before, &mask, color, &label);
                assert!(covered > 100, "{label}: expected ellipsized glyph coverage, got {covered} px");
                // 省略号后的空白与 rect 边界外不能出现黑底或任何改动。
                let mut untouched_inside = 0usize;
                for y in 0..h {
                    for x in 0..w {
                        if mask.dib.pixel(x, y) & 0x00FF_FFFF == 0 {
                            assert_eq!(
                                e.dib.pixel(x, y),
                                before[(y * w + x) as usize],
                                "{label}: ellipsis background at ({x},{y}) must stay untouched"
                            );
                            if x >= 12 && x < 162 && y >= 10 && y < 54 {
                                untouched_inside += 1;
                            }
                        }
                    }
                }
                assert!(untouched_inside > 1000, "{label}: expected untouched background inside ellipsis rect, got {untouched_inside}");
            }
        }
    }

    #[test]
    fn translucent_text_preserves_alignment_and_scaling_of_opaque_reference() {
        let _lk = lock();
        let font = Font::new(Family::Body, 18.0, Weight::Semibold);
        let color = 0xCCF0D2A8u32;
        let text = "Coffee 咖啡";
        let (w, h) = (320, 92);
        let hs = [HAlign::Left, HAlign::Center, HAlign::Right];
        let vs = [VAlign::Top, VAlign::Middle, VAlign::Bottom];
        for scale in [1.0f32, 1.25f32, 2.0f32] {
            let logical_w = w as f32 / scale;
            let logical_h = h as f32 / scale;
            let rect = Rect::new(16.0, 11.0, logical_w - 32.0, logical_h - 22.0);
            for (hi, &ha) in hs.iter().enumerate() {
                for (vi, &va) in vs.iter().enumerate() {
                    let label = format!("semi alignment scale={scale} h={hi} v={vi}");
                    let mut c = gradient_canvas_at(w, h, scale, [92, 60, 40], [12, 8, 6]);
                    let before = snapshot(&c);
                    let ret = c.text(text, rect, font, color, ha, va);
                    let mut mask = Canvas::new(w, h, scale);
                    mask.clear(0xFF00_0000);
                    let mask_ret = mask.text(text, rect, font, 0xFFFF_FFFF, ha, va);
                    assert!((ret - mask_ret).abs() < 0.01, "{label}: translucent return width {ret} vs opaque {mask_ret}");
                    let (covered, full) = assert_mask_composited(&c, &before, &mask, color, &label);
                    assert!(covered > 150, "{label}: too few glyph pixels ({covered})");
                    assert!(full > 20, "{label}: too few solid glyph pixels ({full}) for warm light text");
                }
            }
        }
    }

    #[test]
    fn translucent_ellipsis_matches_opaque_reference_for_alignments_scale_and_canvas_edge() {
        let _lk = lock();
        let font = Font::new(Family::Body, 18.0, Weight::Semibold);
        let color = 0xD0F0D2A8u32;
        let long = "Coffee Workshop 咖啡工坊：今日烘焙与手冲菜单";
        // 前两项验证不同对齐与缩放下的截断宽度/省略号位置；第三项故意让 rect 越过画布右边缘，
        // 半透明临时图的位图边界比 rect.right 更早结束，仍应与不透明直接绘制逐像素一致。
        let cases = [
            ("ellipsis left/top scale=1", 320, 84, 1.0f32, Rect::new(14.0, 12.0, 160.0, 46.0), HAlign::Left, VAlign::Top),
            ("ellipsis right/bottom scale=1.25", 400, 105, 1.25f32, Rect::new(16.0, 14.0, 170.0, 48.0), HAlign::Right, VAlign::Bottom),
            ("ellipsis right/middle crossing canvas edge", 240, 80, 1.0f32, Rect::new(120.0, 14.0, 160.0, 46.0), HAlign::Right, VAlign::Middle),
        ];
        for (label, w, h, scale, rect, ha, va) in cases {
            let mut c = gradient_canvas_at(w, h, scale, [96, 62, 40], [14, 9, 6]);
            assert!(c.text_width(long, font) > rect.w + 1.0, "{label}: fixture must actually be ellipsized");
            let before = snapshot(&c);
            let ret = c.text_ellipsis(long, rect, font, color, ha, va);
            assert!(ret > 0.0 && ret <= rect.w + 0.01, "{label}: returned width {ret} out of range");
            let mut mask = Canvas::new(w, h, scale);
            mask.clear(0xFF00_0000);
            let mask_ret = mask.text_ellipsis(long, rect, font, 0xFFFF_FFFF, ha, va);
            assert!((ret - mask_ret).abs() < 0.01, "{label}: translucent return width {ret} vs opaque {mask_ret}");
            let (covered, _) = assert_mask_composited(&c, &before, &mask, color, label);
            assert!(covered > 150, "{label}: expected visible ellipsized glyphs, got {covered}");
        }
    }

    #[test]
    fn translucent_text_and_tracked_text_honor_rect_round_nested_and_empty_clips() {
        let _lk = lock();
        let (w, h) = (240, 96);
        let top = [190, 148, 112];
        let bottom = [48, 30, 20];
        let color = 0xD9F5D2A6u32;
        let outer = Rect::new(22.0, 8.0, 186.0, 78.0);
        let round = Rect::new(16.0, 14.0, 160.0, 62.0);

        // 普通 text：外层矩形裁剪 + 内层圆角裁剪取交集。长文本伸到画布右边之外，
        // 只有交集且被字形实际覆盖的像素才会混合，其余（包括圆角切掉的角落）逐位保留。
        let font = Font::new(Family::Body, 20.0, Weight::Semibold);
        let text = "Coffee Workshop 咖啡工坊 Roasted Daily";
        let rect = Rect::new(10.0, 12.0, 260.0, 66.0);
        let mut c = gradient_canvas(w, h, top, bottom);
        assert!(c.text_width(text, font) > w as f32, "fixture must overflow the clip and canvas");
        let before = snapshot(&c);
        c.push_clip(outer);
        c.push_round_clip(round, 24.0);
        let ret = c.text(text, rect, font, color, HAlign::Left, VAlign::Middle);
        c.pop_clip();
        c.pop_clip();
        let mut mask = Canvas::new(w, h, 1.0);
        mask.clear(0xFF00_0000);
        mask.push_clip(outer);
        mask.push_round_clip(round, 24.0);
        let mask_ret = mask.text(text, rect, font, 0xFFFF_FFFF, HAlign::Left, VAlign::Middle);
        mask.pop_clip();
        mask.pop_clip();
        assert!((ret - mask_ret).abs() < 0.01, "clipped translucent text return width changed: {ret} vs {mask_ret}");
        let (covered, _) = assert_mask_composited(&c, &before, &mask, color, "round+nested clip text");
        assert!(covered > 500, "round+nested clip should leave substantial visible glyphs, got {covered}");
        // 显式检查两层裁剪外的背景没有被临时白字/黑底污染。
        for y in 0..h {
            for x in 0..w {
                let outside_outer = x < 22 || x >= 208 || y < 8 || y >= 86;
                if outside_outer {
                    assert_eq!(c.dib.pixel(x, y), before[(y * w + x) as usize], "changed outside outer rect at ({x},{y})");
                }
            }
        }
        for &(x, y) in &[(22, 8), (207, 8), (22, 85), (207, 85), (17, 15), (200, 20)] {
            assert_eq!(c.dib.pixel(x, y), before[(y * w + x) as usize], "clip corner/outside must stay untouched at ({x},{y})");
        }

        // tracked_text（ExtTextOutW）同样按当前圆角裁剪过滤；最右字形过冲范围增大也不能漏出。
        let tf = Font::new(Family::Body, 14.0, Weight::Semibold);
        let tcolor = 0xCCF5D8B0u32;
        let tclip = Rect::new(24.0, 18.0, 130.0, 44.0);
        let ttext = "ROASTED DAILY SPECIALTY COFFEE";
        let mut t = gradient_canvas(w, h, top, bottom);
        let before = snapshot(&t);
        t.push_round_clip(tclip, 18.0);
        let tret = t.tracked_text(ttext, 10.0, 24.0, tf, tcolor, 2.2);
        t.pop_clip();
        let mut tmask = Canvas::new(w, h, 1.0);
        tmask.clear(0xFF00_0000);
        tmask.push_round_clip(tclip, 18.0);
        let mtret = tmask.tracked_text(ttext, 10.0, 24.0, tf, 0xFFFF_FFFF, 2.2);
        tmask.pop_clip();
        assert!((tret - mtret).abs() < 0.01, "round-clipped tracked return width changed: {tret} vs {mtret}");
        let (tcovered, _) = assert_mask_composited(&t, &before, &tmask, tcolor, "round clip tracked text");
        assert!(tcovered > 150, "round-clipped tracked text should remain visible, got {tcovered}");
        for &(x, y) in &[(24, 18), (153, 18), (24, 61), (153, 61), (10, 24), (170, 30)] {
            assert_eq!(t.dib.pixel(x, y), before[(y * w + x) as usize], "tracked text changed outside round clip at ({x},{y})");
        }

        // 空裁剪/空交集：半透明普通文字与 tracked 都不得改变任何一个像素。
        let mut z = gradient_canvas(w, h, top, bottom);
        let before = snapshot(&z);
        z.push_clip(Rect::new(40.0, 20.0, 0.0, 30.0));
        z.text(text, Rect::new(0.0, 0.0, 240.0, 80.0), font, color, HAlign::Left, VAlign::Middle);
        z.tracked_text(ttext, 4.0, 20.0, tf, tcolor, 2.0);
        z.pop_clip();
        z.push_round_clip(tclip, 18.0);
        z.push_clip(Rect::new(300.0, 4.0, 40.0, 40.0));
        z.tracked_text(ttext, 4.0, 20.0, tf, tcolor, 2.0);
        z.text(text, Rect::new(0.0, 0.0, 240.0, 80.0), font, color, HAlign::Left, VAlign::Middle);
        z.pop_clip();
        z.pop_clip();
        assert_eq!(snapshot(&z), before, "empty clip must not alter any background pixel for translucent text");
    }

    #[test]
    fn translucent_text_and_tracked_text_handle_negative_and_offscreen_coordinates() {
        let _lk = lock();
        let (w, h) = (190, 84);
        let color = 0xD8F3D0A4u32;
        let font = Font::new(Family::Body, 20.0, Weight::Semibold);
        let text = "Coffee 咖啡工坊";
        let cases = [
            ("negative rect origin", Rect::new(-24.0, -8.0, 150.0, 58.0), HAlign::Left, VAlign::Middle),
            ("rect crosses right and bottom canvas edges", Rect::new(132.0, 72.0, 120.0, 50.0), HAlign::Right, VAlign::Top),
        ];
        for (label, rect, ha, va) in cases {
            let mut c = gradient_canvas(w, h, [196, 154, 118], [54, 34, 22]);
            let before = snapshot(&c);
            let ret = c.text(text, rect, font, color, ha, va);
            let mut mask = Canvas::new(w, h, 1.0);
            mask.clear(0xFF00_0000);
            let mask_ret = mask.text(text, rect, font, 0xFFFF_FFFF, ha, va);
            assert!((ret - mask_ret).abs() < 0.01, "{label}: translucent return width changed: {ret} vs {mask_ret}");
            let (covered, _) = assert_mask_composited(&c, &before, &mask, color, label);
            assert!(covered > 100, "{label}: expected visible glyphs after canvas clamping, got {covered}");
        }

        // tracked_text 的负 x/y 与越过右/下边缘：临时图原点/尺寸偏移必须与不透明参考逐像素一致。
        let tf = Font::new(Family::Body, 14.0, Weight::Semibold);
        let tcolor = 0xCCF5D8B0u32;
        let ttext = "ROASTED DAILY";
        for (label, x, y, tracking) in [("tracked negative origin", -6.0, -2.0, 2.0f32), ("tracked past right and bottom", 132.0, 72.0, 2.2f32)] {
            let mut t = gradient_canvas(w, h, [196, 154, 118], [54, 34, 22]);
            let before = snapshot(&t);
            let ret = t.tracked_text(ttext, x, y, tf, tcolor, tracking);
            let mut mask = Canvas::new(w, h, 1.0);
            mask.clear(0xFF00_0000);
            let mask_ret = mask.tracked_text(ttext, x, y, tf, 0xFFFF_FFFF, tracking);
            assert!((ret - mask_ret).abs() < 0.01, "{label}: translucent tracked return width changed: {ret} vs {mask_ret}");
            let (covered, _) = assert_mask_composited(&t, &before, &mask, tcolor, label);
            assert!(covered > 50, "{label}: expected visible tracked glyphs, got {covered}");
        }
    }

    #[test]
    fn paragraph_wraps_measures_limits_lines_and_honors_newlines() {
        let _lk = lock();
        let f = Font::new(Family::Body, 16.0, Weight::Regular);
        let lh = 24.0f32;
        let text = "咖啡工坊 Coffee Workshop 提供顺滑的模型切换体验。";
        let mut c = Canvas::new(240, 240, 1.0);
        c.clear(0xFFFFFFFF);
        let h = c.paragraph(text, 8.0, 8.0, 120.0, f, 0xFF000000, lh, 20);
        let m = c.measure_paragraph(text, 120.0, f, lh);
        assert!((h - m).abs() < 0.01, "paragraph height {h} vs measured {m}");
        assert!(h >= 3.0 * lh - 0.01, "mixed paragraph should wrap to >=3 lines, height {h}");
        assert!((h % lh).abs() < 0.01, "height should be line count * line_height: {h}");
        let bb = dark_bbox(&c, 0, 0, 240, 240, 200).expect("paragraph ink");
        assert!(bb.0 >= 8, "paragraph starts at x: {bb:?}");
        assert!(bb.2 < 128 + 1, "paragraph must wrap within x+width: {bb:?}");
        assert!(bb.1 >= 8, "paragraph top clipped: {bb:?}");
        assert!((bb.3 as f32) <= 8.0 + h + 2.0, "paragraph bottom exceeds returned height: {bb:?} vs h={h}");

        // 显式换行 + 空行占一行。
        assert!((c.measure_paragraph("A\n\nB", 200.0, f, lh) - 3.0 * lh).abs() < 0.01);
        let mut nl = Canvas::new(120, 140, 1.0);
        nl.clear(0xFFFFFFFF);
        let h_nl = nl.paragraph("A\n\nB", 4.0, 4.0, 100.0, f, 0xFF000000, lh, 10);
        assert!((h_nl - 3.0 * lh).abs() < 0.01);
        // A 在第一行、B 在第三行，中间一行空着。
        let first = dark_bbox(&nl, 0, 0, 120, 4 + lh as i32, 200);
        let second = dark_bbox(&nl, 0, 4 + 2 * lh as i32, 120, 4 + 3 * lh as i32, 200);
        assert!(first.is_some() && second.is_some(), "explicit newline lines must both draw");
        assert!(dark_bbox(&nl, 0, 4 + lh as i32 + 2, 120, 4 + 2 * lh as i32 - 2, 240).is_none(), "empty middle line should stay blank");

        // max_lines 限制行数：返回高度 = 实际绘制行数 * 行距；截断处显示省略号仍不越界。
        let mut t = Canvas::new(200, 140, 1.0);
        t.clear(0xFFFFFFFF);
        let h2 = t.paragraph("one two three four five six seven eight nine ten eleven twelve", 4.0, 4.0, 70.0, f, 0xFF000000, lh, 2);
        assert!((h2 - 2.0 * lh).abs() < 0.01, "max_lines height {h2}");
        let bb = dark_bbox(&t, 0, 0, 200, 140, 200).expect("limited paragraph ink");
        assert!(bb.2 < 4 + 70 + 1, "truncated paragraph must stay in width: {bb:?}");
        assert!((bb.3 as f32) <= 4.0 + h2 + 2.0, "truncated paragraph must stay in returned height: {bb:?}");
        let one_line = t.paragraph("one two three four five six", 4.0, 4.0, 70.0, f, 0xFF000000, lh, 1);
        assert!((one_line - lh).abs() < 0.01);
        // 空串高度 0；max_lines=0 不绘制。
        assert_eq!(t.measure_paragraph("", 70.0, f, lh), 0.0);
        assert_eq!(t.paragraph("hello", 4.0, 4.0, 70.0, f, 0xFF000000, lh, 0), 0.0);
    }

    #[test]
    fn clipping_is_nested_round_and_applies_to_text() {
        let _lk = lock();
        let mut c = Canvas::new(100, 100, 1.0);
        c.clear(0xFFFFFFFF);
        c.push_clip(Rect::new(10.0, 10.0, 40.0, 40.0));
        c.fill_rect(Rect::new(0.0, 0.0, 100.0, 100.0), 0xFFFF0000);
        assert_eq!(c.dib.pixel(20, 20), 0xFFFF0000);
        assert_eq!(c.dib.pixel(9, 9), 0xFFFFFFFF);
        assert_eq!(c.dib.pixel(50, 50), 0xFFFFFFFF);
        // 嵌套第二层：交集内变蓝，交集外仍是第一层的红。
        c.push_clip(Rect::new(20.0, 20.0, 12.0, 12.0));
        c.fill_rect(Rect::new(0.0, 0.0, 100.0, 100.0), 0xFF0000FF);
        assert_eq!(c.dib.pixel(25, 25), 0xFF0000FF);
        assert_eq!(c.dib.pixel(15, 15), 0xFFFF0000);
        assert_eq!(c.dib.pixel(35, 35), 0xFFFF0000);
        c.pop_clip();
        c.fill_rect(Rect::new(40.0, 40.0, 8.0, 8.0), 0xFF00FF00);
        assert_eq!(c.dib.pixel(45, 45), 0xFF00FF00);
        c.pop_clip();
        // 刚才在仅外层裁剪时画下的绿色保留，不应被 pop 重绘/抹掉。
        assert_eq!(c.dib.pixel(40, 40), 0xFF00FF00);
        assert_eq!(c.dib.pixel(45, 45), 0xFF00FF00);
        // 外层已恢复：原先被外层 [10,50) 拦住的 (55,55) 现在可以上红色。
        c.fill_rect(Rect::new(52.0, 52.0, 8.0, 8.0), 0xFFFF0000);
        assert_eq!(c.dib.pixel(55, 55), 0xFFFF0000);
        c.fill_rect(Rect::new(60.0, 60.0, 10.0, 10.0), 0xFFFF0000);
        assert_eq!(c.dib.pixel(65, 65), 0xFFFF0000);
        // 多余的 pop 无副作用。
        c.pop_clip();
        c.pop_clip();

        // 退化/空裁剪必须把绘制完全关掉。
        let mut e = Canvas::new(40, 40, 1.0);
        e.clear(0xFFFFFFFF);
        e.push_clip(Rect::new(10.0, 10.0, 0.0, 10.0));
        e.fill_rect(Rect::new(0.0, 0.0, 40.0, 40.0), 0xFFFF0000);
        e.pop_clip();
        assert_eq!(dark_bbox(&e, 0, 0, 40, 40, 250), None, "empty clip must block fills");

        // 圆角裁剪：中心被填充，圆角外的角落保持白底；pop 后恢复。
        let mut r = Canvas::new(100, 100, 1.0);
        r.clear(0xFFFFFFFF);
        r.push_round_clip(Rect::new(10.0, 10.0, 60.0, 60.0), 20.0);
        r.fill_rect(Rect::new(0.0, 0.0, 100.0, 100.0), 0xFF0000FF);
        assert_eq!(r.dib.pixel(40, 40), 0xFF0000FF);
        assert_eq!(r.dib.pixel(40, 12), 0xFF0000FF);
        assert_eq!(r.dib.pixel(11, 11), 0xFFFFFFFF, "round clip should cut the corner");
        assert_eq!(r.dib.pixel(68, 68), 0xFFFFFFFF, "round clip should cut bottom-right corner");
        r.pop_clip();
        assert_eq!(r.dib.pixel(5, 5), 0xFFFFFFFF);
        r.fill_rect(Rect::new(80.0, 80.0, 10.0, 10.0), 0xFFFF0000);
        assert_eq!(r.dib.pixel(85, 85), 0xFFFF0000);

        // 文字同样受矩形裁剪：不透明与半透明都不能漏到 rect 外。
        let f = Font::new(Family::Body, 20.0, Weight::Semibold);
        for color in [0xFF000000u32, 0x80000000u32] {
            let mut t = Canvas::new(160, 60, 1.0);
            t.clear(0xFFFFFFFF);
            t.push_clip(Rect::new(0.0, 0.0, 44.0, 60.0));
            t.text("MMMMMMMMMM", Rect::new(0.0, 8.0, 160.0, 44.0), f, color, HAlign::Left, VAlign::Top);
            t.pop_clip();
            assert!(dark_bbox(&t, 44, 0, 160, 60, 245).is_none(), "text leaked past clip for color {color:#x}");
            assert!(dark_bbox(&t, 0, 0, 44, 60, 245).is_some(), "text missing inside clip for color {color:#x}");
        }
    }

    #[test]
    fn canvas_renders_presents_and_releases_gdi_resources() {
        let _lk = lock();
        // 先做一次预热：GDI 字体/DC 子系统首次离屏绘制会惰性占用固定的进程级 GDI 对象，
        // 不属于画布泄漏。预热线程退出、其 thread_local 字体缓存析构之后，再取基线。
        let warmup = std::thread::spawn(|| {
            let mut c = Canvas::new(80, 48, 1.0);
            c.clear(0xFFFFFFFF);
            c.fill_round_rect(Rect::new(2.0, 2.0, 40.0, 20.0), 5.0, 0x80A0522D);
            c.stroke_circle(20.0, 24.0, 8.0, 0xFF000000, 1.5);
            c.text("预热 Warm", Rect::new(4.0, 4.0, 72.0, 24.0), Font::new(Family::Body, 13.0, Weight::Regular), 0xFF000000, HAlign::Left, VAlign::Top);
            c.tracked_text("AB", 4.0, 26.0, Font::new(Family::Body, 10.0, Weight::Semibold), 0x80000000, 1.0);
        });
        warmup.join().expect("warmup thread panicked");
        unsafe { GdiFlush() };
        let baseline = unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) };
        let handle = std::thread::spawn(|| {
            // Canvas::new 的尺寸是设备像素：320×180 逻辑 px 在 1.5 倍下为 480×270 设备 px。
            let mut c = Canvas::new(480, 270, 1.5);
            assert_eq!(c.scale(), 1.5);
            assert!((c.logical_size().0 - 320.0).abs() < 0.01);
            assert!((c.logical_size().1 - 180.0).abs() < 0.01);
            c.clear(0xFFFBF6EE);
            c.fill_round_rect(Rect::new(12.0, 12.0, 180.0, 60.0), 16.0, 0xFFFFFDF8);
            c.stroke_round_rect(Rect::new(12.0, 12.0, 180.0, 60.0), 16.0, 0xFF9B5B32, 1.5);
            c.fill_round_rect(Rect::new(12.0, 80.0, 180.0, 60.0), 16.0, 0x33000000);
            let display = Font::new(Family::Display, 20.0, Weight::Semibold);
            c.text("Coffee Workshop", Rect::new(24.0, 24.0, 160.0, 36.0), display, 0xFF201914, HAlign::Left, VAlign::Middle);
            let body = Font::new(Family::Body, 16.0, Weight::Regular);
            c.text("咖啡工坊 · 中英文混排", Rect::new(24.0, 92.0, 160.0, 36.0), body, 0xFF4C4037, HAlign::Left, VAlign::Middle);
            c.text_ellipsis("一段很长很长的说明文字会被省略号截断", Rect::new(12.0, 145.0, 140.0, 24.0), body, 0xAA9B5B32, HAlign::Left, VAlign::Middle);
            c.tracked_text("ROASTED DAILY", 190.0, 20.0, Font::new(Family::Body, 11.0, Weight::Semibold), 0xFF9B5B32, 2.0);
            c.paragraph("现磨咖啡，顺滑切换。", 190.0, 50.0, 110.0, body, 0xAA201914, 22.0, 5);
            c.push_round_clip(Rect::new(190.0, 110.0, 110.0, 50.0), 12.0);
            c.fill_rect(Rect::new(190.0, 110.0, 110.0, 50.0), 0xFF4F8A4F);
            c.pop_clip();
            c.fill_circle(120.0, 70.0, 12.0, 0xFF4F8A4F);
            c.polyline(&[(200.0, 92.0), (230.0, 102.0), (260.0, 92.0)], 0xFF9B5B32, 2.0, false);

            // present 到另一块离屏 DIB，逐点比对 RGB，验证 BitBlt 真实拷贝了画布。
            // present 是 1:1 的 BitBlt，目标 DIB 与画布的设备像素尺寸一致（480×270）。
            let target = RawDib::new(c.dib.width, c.dib.height).unwrap();
            c.present(target.hdc);
            c.present(target.hdc); // 可重复调用
            unsafe { GdiFlush() };
            for &(x, y) in &[(0, 0), (40, 40), (100, 30), (120, 120), (230, 130), (230, 115), (30, 155), (180, 130), (100, 200)] {
                assert_eq!(
                    c.dib.pixel(x, y) & 0x00FF_FFFF,
                    target.pixel(x, y) & 0x00FF_FFFF,
                    "present mismatch at ({x},{y})"
                );
            }
            // 渲染结果确实有中英文墨迹（不是空位图）。坐标是设备像素（scale=1.5）：
            // 英文行在 rect(36,36)-(276,90) 内，中文行在 rect(36,138)-(276,192) 内。
            assert!(dark_bbox(&c, 40, 36, 200, 80, 150).is_some(), "English ink missing");
            assert!(dark_bbox(&c, 40, 140, 200, 190, 160).is_some(), "CJK ink missing");
            // 20% 黑（alpha=0x33）的半透明圆角块覆盖处真实混合：
            // 米色 (251,246,238) × 0.8 ≈ (201,197,190)，既不是原背景也不是纯黑。
            // 设备像素 (100,200) 在该圆角块内部（设备 rect 18,120,270,90）、文字与其它图形之外。
            assert_near(c.dib.pixel(100, 200), 201, 197, 190, 3);
            drop(target);

            // 同一线程内反复创建/销毁 + 各种文字/透明绘制；字体会在本线程退出时统一删除。
            for _ in 0..25 {
                let mut c2 = Canvas::new(96, 64, 1.0);
                c2.clear(0xFFFFFFFF);
                c2.fill_round_rect(Rect::new(4.0, 4.0, 60.0, 24.0), 6.0, 0x80FF0000);
                c2.text("咖啡 abc", Rect::new(4.0, 32.0, 88.0, 24.0), Font::new(Family::Body, 12.0, Weight::Regular), 0x80000000, HAlign::Left, VAlign::Top);
                c2.tracked_text("ABC", 4.0, 36.0, Font::new(Family::Body, 9.0, Weight::Regular), 0x66000000, 1.0);
                c2.stroke_circle(48.0, 32.0, 10.0, 0xFF9B5B32, 2.0);
                c2.push_round_clip(Rect::new(0.0, 0.0, 48.0, 40.0), 6.0);
                c2.fill_rect(Rect::new(0.0, 0.0, 96.0, 64.0), 0x22000000);
                c2.text("裁剪 咖啡 abc", Rect::new(2.0, 4.0, 70.0, 28.0), Font::new(Family::Body, 12.0, Weight::Semibold), 0xCC5B2D1A, HAlign::Left, VAlign::Middle);
                c2.tracked_text("CLIPPED 工坊", 3.0, 22.0, Font::new(Family::Body, 9.0, Weight::Semibold), 0xAA5B2D1A, 1.0);
                c2.pop_clip();
                let _ = c2.text_width("缓存释放", Font::new(Family::Display, 14.0, Weight::Regular));
                drop(c2);
            }
        });
        handle.join().expect("render thread panicked");
        // GetGuiResources 统计的是整个进程的 GDI 对象，而 `cargo test` 默认并行运行同进程内的
        // 其它绘制测试（它们会短暂创建画布/字体）。因此给短暂宽限：在 2 秒内反复采样，
        // 只要出现一次回到基线附近即视为无泄漏；真正每轮泄漏的对象会持续高于基线而失败。
        let settle = |limit: u32| -> u32 {
            let mut last = u32::MAX;
            for _ in 0..80 {
                unsafe { GdiFlush() };
                last = unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) };
                if last <= limit {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            last
        };
        let after = settle(baseline + 1);
        assert!(after <= baseline + 1, "GDI object leak: baseline {baseline}, after {after}");
        // 第二个独立渲染线程再走一遍：不应再增长，证明字体 thread_local 缓存随线程退出释放。
        let h2 = std::thread::spawn(|| {
            let mut c = Canvas::new(32, 32, 1.0);
            c.clear(0xFFFFFFFF);
            c.text("Warm 咖啡", Rect::new(0.0, 0.0, 32.0, 32.0), Font::new(Family::Body, 12.0, Weight::Regular), 0xFF000000, HAlign::Left, VAlign::Top);
        });
        h2.join().unwrap();
        let again = settle(after);
        assert!(again <= after.max(baseline) + 1, "GDI objects kept growing across render threads: {after} -> {again}");
    }

// -----------------------------------------------------------------------
    // 抗锯齿质量回归：独立超采样参考 + 对称性 + 相邻/多级覆盖率检查
    // -----------------------------------------------------------------------

    const AA_SCALES: [f32; 4] = [1.0, 1.25, 1.5, 2.0];
    /// 测试用独立参考实现的每像素超采样网格（24×24 = 576 个中点样本）。
    const SS_GRID: u32 = 24;

    /// 独立的圆角矩形内部判定（符号距离 ≤ 0），只用于测试参考覆盖率，不调用产品光栅化代码。
    #[inline]
    fn inside_round_rect(x: f64, y: f64, rx: f64, ry: f64, rw: f64, rh: f64, rr: f64) -> bool {
        let hw = rw * 0.5;
        let hh = rh * 0.5;
        let rr = rr.max(0.0).min(hw.min(hh));
        let qx = (x - (rx + hw)).abs() - (hw - rr);
        let qy = (y - (ry + hh)).abs() - (hh - rr);
        let ox = qx.max(0.0);
        let oy = qy.max(0.0);
        (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) <= rr
    }

    // ---- 连续曲率圆角的独立参考实现（只用于测试，不调用产品几何/光栅化代码） ----
    // 数值独立抄录自研究报告 §4.2（非产品常量），并用均匀参数的直接 Bernstein 求值 +
    // 逐像素点在轮廓内判定，与产品的自适应细分/面积积分是两条不同的计算路径。

    const REF_CONTINUOUS_E: f64 = 1.528665;
    const REF_CONTINUOUS_CUBICS: [[[f64; 2]; 4]; 3] = [
        [[REF_CONTINUOUS_E, 0.0], [1.08849296, 0.0], [0.86840694, 0.0], [0.63149379, 0.07491139]],
        [[0.63149379, 0.07491139], [0.37282383, 0.16905956], [0.16905956, 0.37282383], [0.07491139, 0.63149379]],
        [[0.07491139, 0.63149379], [0.0, 0.86840694], [0.0, 1.08849296], [0.0, REF_CONTINUOUS_E]],
    ];

    fn ref_cubic_at(seg: &[[f64; 2]; 4], t: f64) -> (f64, f64) {
        let mt = 1.0 - t;
        let b = [mt * mt * mt, 3.0 * mt * mt * t, 3.0 * mt * t * t, t * t * t];
        let mut u = 0.0;
        let mut v = 0.0;
        for (w, p) in b.iter().zip(seg.iter()) {
            u += w * p[0];
            v += w * p[1];
        }
        (u, v)
    }

    /// 归一化右上角边界 `v = f(u)`（u 向左、v 向下，单位 r）。沿三段贝塞尔顺时针行进时
    /// u 严格递减、v 严格递增；用高密度等参数采样表按 u 升序存放，查询时线性插值。
    fn ref_continuous_boundary_table() -> &'static Vec<(f64, f64)> {
        static TABLE: std::sync::OnceLock<Vec<(f64, f64)>> = std::sync::OnceLock::new();
        TABLE.get_or_init(|| {
            const SAMPLES: usize = 4096;
            let mut pts = Vec::with_capacity(SAMPLES * 3 + 3);
            for seg in REF_CONTINUOUS_CUBICS {
                for i in 0..=SAMPLES {
                    let t = i as f64 / SAMPLES as f64;
                    pts.push(ref_cubic_at(&seg, t));
                }
            }
            pts.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            pts
        })
    }

    /// `u` 为归一化到半径的距离；返回边界上的归一化 `v`。
    fn ref_continuous_boundary_v(u: f64) -> f64 {
        if u <= 0.0 {
            return REF_CONTINUOUS_E;
        }
        if u >= REF_CONTINUOUS_E {
            return 0.0;
        }
        let table = ref_continuous_boundary_table();
        let i = table.partition_point(|&(pu, _)| pu < u);
        let (u0, v0) = if i == 0 { table[0] } else { table[i - 1] };
        let (u1, v1) = if i >= table.len() { table[table.len() - 1] } else { table[i] };
        if (u1 - u0).abs() < 1e-15 {
            return v1;
        }
        v0 + (v1 - v0) * (u - u0) / (u1 - u0)
    }

    /// 连续曲率圆角矩形的点在形内判定：四角同构，取到最近竖边/横边的距离 (u,v)。
    /// 若 u 或 v 已越过切点 E·r，点位于直边区域；否则在角区，内域满足 v ≥ f(u)。
    fn inside_continuous_rect(x: f64, y: f64, rx: f64, ry: f64, rw: f64, rh: f64, rr: f64) -> bool {
        if x < rx || x > rx + rw || y < ry || y > ry + rh {
            return false;
        }
        let r = rr.max(0.0).min(rw * 0.5).min(rh * 0.5);
        if r <= 0.0 {
            return true;
        }
        let u = (x - rx).min(rx + rw - x);
        let v = (y - ry).min(ry + rh - y);
        let reach = REF_CONTINUOUS_E * r;
        if u >= reach || v >= reach {
            return true;
        }
        v + 1e-12 >= ref_continuous_boundary_v(u / r) * r
    }

    /// 以 `SS_GRID × SS_GRID` 中点采样估算像素 `[px,px+1]×[py,py+1]` 内形状的面积覆盖率。
    fn ss_coverage<F: Fn(f64, f64) -> bool>(px: i32, py: i32, inside: &F) -> f64 {
        let n = SS_GRID;
        let step = 1.0 / n as f64;
        let mut hits = 0u32;
        for sy in 0..n {
            let y = py as f64 + (sy as f64 + 0.5) * step;
            for sx in 0..n {
                let x = px as f64 + (sx as f64 + 0.5) * step;
                if inside(x, y) {
                    hits += 1;
                }
            }
        }
        hits as f64 / (n * n) as f64
    }

    #[inline]
    fn gray_of(c: &Canvas, x: i32, y: i32) -> i32 {
        (c.pixel(x, y) & 0xFF) as i32
    }

    /// 黑（0x000000）不透明形状画在白底上时，像素灰度直接编码 8 位覆盖率：gray = 255 - coverage。
    #[inline]
    fn black_coverage(c: &Canvas, x: i32, y: i32) -> f64 {
        1.0 - gray_of(c, x, y) as f64 / 255.0
    }

    fn assert_mirror_gray(c: &Canvas, x: i32, y: i32, tol: i32, label: &str) {
        let w = c.dib.width;
        let h = c.dib.height;
        let g = gray_of(c, x, y);
        for &(mx, my) in &[(w - 1 - x, y), (x, h - 1 - y), (w - 1 - x, h - 1 - y)] {
            let gm = gray_of(c, mx, my);
            assert!(
                (g - gm).abs() <= tol,
                "{label}: mirror symmetry broken at ({x},{y})={g} vs ({mx},{my})={gm} (tol {tol})"
            );
        }
    }

    fn count_intermediate_levels(c: &Canvas) -> usize {
        let mut seen = [false; 256];
        for y in 0..c.dib.height {
            for x in 0..c.dib.width {
                let g = gray_of(c, x, y) as usize;
                if g > COVERAGE_CUTOFF_U8 as usize && g < 255 {
                    seen[g] = true;
                }
            }
        }
        seen.iter().filter(|&&v| v).count()
    }

    struct ErrStats {
        max: f64,
        sum: f64,
        count: usize,
    }

    impl ErrStats {
        fn new() -> Self {
            Self { max: 0.0, sum: 0.0, count: 0 }
        }
        fn add(&mut self, actual: f64, reference: f64) {
            let e = (actual - reference).abs();
            self.max = self.max.max(e);
            self.sum += e;
            self.count += 1;
        }
        fn mean(&self) -> f64 {
            if self.count == 0 {
                0.0
            } else {
                self.sum / self.count as f64
            }
        }
    }

    #[test]
    fn rounded_rect_fill_stroke_alpha_and_clip_match_area_reference_at_all_scales() {
        let _lk = lock();
        const X: f64 = 12.0;
        const Y: f64 = 12.0;
        const W: f64 = 64.0;
        const H: f64 = 48.0;
        const R: f64 = 16.0;
        const SW: f64 = 1.5;
        let rect = Rect::new(X as f32, Y as f32, W as f32, H as f32);
        const ALPHA_COLOR: u32 = 0x8033_66CC;
        const LIGHT_BG: u32 = 0xFFFF_FFFF;
        const DARK_BG: u32 = 0xFF1A_1410;
        let alpha = (ALPHA_COLOR >> 24) as f64 / 255.0;

        for &scale in &AA_SCALES {
            let s = scale as f64;
            let dev_w = ((2.0 * X + W) * s).round() as i32;
            let dev_h = ((2.0 * Y + H) * s).round() as i32;
            // 该夹具在四种 DPI 下所有边都是整设备像素，且左右/上下留白相等（画布镜像对称）。
            let left = (X * s).round() as i32;
            let top = (Y * s).round() as i32;
            let right = ((X + W) * s).round() as i32;
            let bottom = ((Y + H) * s).round() as i32;
            assert_eq!(right - left, (W * s).round() as i32);
            assert_eq!(bottom - top, (H * s).round() as i32);
            assert_eq!(left, dev_w - right, "fixture must be horizontally centered");
            assert_eq!(top, dev_h - bottom, "fixture must be vertically centered");

            let mut fill = Canvas::new(dev_w, dev_h, scale);
            fill.clear(LIGHT_BG);
            fill.fill_round_rect(rect, R as f32, 0xFF00_0000);

            let mut clip_solid = Canvas::new(dev_w, dev_h, scale);
            clip_solid.clear(LIGHT_BG);
            clip_solid.push_round_clip(rect, R as f32);
            clip_solid.fill_rect(rect, 0xFF00_0000);
            clip_solid.pop_clip();

            let mut alpha_light = Canvas::new(dev_w, dev_h, scale);
            alpha_light.clear(LIGHT_BG);
            alpha_light.fill_round_rect(rect, R as f32, ALPHA_COLOR);

            let mut alpha_dark = Canvas::new(dev_w, dev_h, scale);
            alpha_dark.clear(DARK_BG);
            alpha_dark.fill_round_rect(rect, R as f32, ALPHA_COLOR);

            let mut stroke = Canvas::new(dev_w, dev_h, scale);
            stroke.clear(LIGHT_BG);
            stroke.stroke_round_rect(rect, R as f32, 0xFF00_0000, SW as f32);

            let sx = X * s;
            let sy = Y * s;
            let sw = W * s;
            let sh = H * s;
            let sr = R * s;
            let fill_ref = |ux: f64, uy: f64| inside_round_rect(ux, uy, sx, sy, sw, sh, sr);
            // 内描边 = 原始圆角矩形 − 四边内收 width、半径减 width 的内圆角矩形。
            let hx = (X + SW) * s;
            let hy = (Y + SW) * s;
            let hw = (W - 2.0 * SW) * s;
            let hh = (H - 2.0 * SW) * s;
            let hr = (R - SW).max(0.0) * s;
            let stroke_ref = |ux: f64, uy: f64| fill_ref(ux, uy) && !inside_round_rect(ux, uy, hx, hy, hw, hh, hr);

            let reach = sr.ceil() as i32 + 2;
            let mut e_fill = ErrStats::new();
            let mut e_clip = ErrStats::new();
            let mut e_stroke = ErrStats::new();
            let mut e_alpha_count = 0usize;
            for dy in -2..=reach {
                for dx in -2..=reach {
                    let tx = left + dx;
                    let ty = top + dy;
                    if tx < 0 || ty < 0 || tx >= dev_w || ty >= dev_h {
                        continue;
                    }
                    let mirrors = [
                        (tx, ty),
                        (right - 1 - dx, ty),
                        (tx, bottom - 1 - dy),
                        (right - 1 - dx, bottom - 1 - dy),
                    ];
                    let ref_fill = ss_coverage(tx, ty, &fill_ref);
                    let ref_stroke = ss_coverage(tx, ty, &stroke_ref);
                    for &(mx, my) in &mirrors {
                        assert!(mx >= 0 && my >= 0 && mx < dev_w && my < dev_h);
                        e_fill.add(black_coverage(&fill, mx, my), ref_fill);
                        e_clip.add(black_coverage(&clip_solid, mx, my), ref_fill);
                        e_stroke.add(black_coverage(&stroke, mx, my), ref_stroke);

                        // 半透明圆角填充：逐通道应为 目标底色 × (1 − α·coverage) + 前景色 × α·coverage。
                        for &(canvas, bg) in &[(&alpha_light, LIGHT_BG), (&alpha_dark, DARK_BG)] {
                            let px = canvas.pixel(mx, my);
                            let (ar, ag, ab) = rgb_of(px);
                            for (actual, shift) in [(ar, 16u32), (ag, 8), (ab, 0)] {
                                let b = ((bg >> shift) & 0xFF) as f64;
                                let f = ((ALPHA_COLOR >> shift) & 0xFF) as f64;
                                let w = alpha * ref_fill;
                                let expected = b + (f - b) * w;
                                let err = (actual as f64 - expected).abs();
                                assert!(
                                    err <= 4.0,
                                    "scale {scale}: translucent round rect channel mismatch at ({mx},{my}): actual {actual}, expected {expected:.2}"
                                );
                            }
                            assert_eq!(px >> 24, 0xFF, "canvas alpha byte must stay opaque");
                        }
                        e_alpha_count += 1;
                    }
                    // 四个角/四条镜像位置的抗锯齿强度必须一致（允许多边形末位与 8 位舍入的 ±1 级）。
                    assert_mirror_gray(&fill, tx, ty, 1, &format!("fill scale {scale}"));
                    assert_mirror_gray(&clip_solid, tx, ty, 1, &format!("round clip fill scale {scale}"));
                    assert_mirror_gray(&stroke, tx, ty, 1, &format!("stroke scale {scale}"));
                }
            }
            assert!(e_fill.count > 800 && e_alpha_count == e_fill.count);
            // 独立参考的采样误差约 0.002；容忍折线矢高 0.01px、8 位量化及切线角落 ≤5/255 的截断。
            assert!(e_fill.max <= 0.04, "scale {scale}: round fill max coverage error {:.4} (mean {:.5})", e_fill.max, e_fill.mean());
            assert!(e_fill.mean() <= 0.008, "scale {scale}: round fill mean coverage error {:.5}", e_fill.mean());
            assert!(e_clip.max <= 0.04, "scale {scale}: round clip fill max coverage error {:.4} (mean {:.5})", e_clip.max, e_clip.mean());
            assert!(e_clip.mean() <= 0.008, "scale {scale}: round clip fill mean coverage error {:.5}", e_clip.mean());
            assert!(e_stroke.max <= 0.045, "scale {scale}: round stroke max coverage error {:.4} (mean {:.5})", e_stroke.max, e_stroke.mean());
            assert!(e_stroke.mean() <= 0.012, "scale {scale}: round stroke mean coverage error {:.5}", e_stroke.mean());

            let levels_fill = count_intermediate_levels(&fill);
            let levels_stroke = count_intermediate_levels(&stroke);
            // 8 位灰度足以编码远多于 “有没有中间像素” 的连续覆盖率：半径 16 的圆角在 1x 下已有 14 级，
            // 2x 下 26 级；描边含内外两条弧，级数更多。GDI+ 基线只有约 32 级且切线附近严重失真。
            assert!(levels_fill >= 12, "scale {scale}: round fill only produced {levels_fill} intermediate coverage levels");
            assert!(levels_stroke >= 20, "scale {scale}: round stroke only produced {levels_stroke} intermediate coverage levels");
        }
    }

    #[test]
    fn continuous_corner_outline_matches_published_geometry_and_tight_shapes_fall_back() {
        // 宽松判定：两条边都至少 2E·r 才走三段贝塞尔。相邻临界值分别落在两侧。
        assert_eq!(effective_corner_style(CornerStyle::Continuous, 120.0, 100.0, 32.0), CornerStyle::Continuous);
        assert_eq!(effective_corner_style(CornerStyle::Continuous, 120.0, 100.0, 33.0), CornerStyle::Circular);
        assert_eq!(effective_corner_style(CornerStyle::Continuous, 100.0, 38.0, 19.0), CornerStyle::Circular);
        // 模型行背景 r=8×24：2E·8≈24.46 仅比 24 多 0.46px，也必须整体回退。
        assert_eq!(effective_corner_style(CornerStyle::Continuous, 120.0, 24.0, 8.0), CornerStyle::Circular);
        assert_eq!(effective_corner_style(CornerStyle::Continuous, 120.0, 25.0, 8.0), CornerStyle::Continuous);
        assert_eq!(effective_corner_style(CornerStyle::Circular, 400.0, 400.0, 12.0), CornerStyle::Circular);

        // 半径 0：直角矩形，4 个顶点。
        let square = rounded_rect_polygon(10.0, 20.0, 100.0, 80.0, 0.0, CornerStyle::Continuous);
        assert_eq!(square, vec![(10.0, 20.0), (110.0, 20.0), (110.0, 100.0), (10.0, 100.0)]);

        // 紧几何（含半径 clamp 到 min(w,h)/2 的胶囊）必须与显式圆弧逐点一致。
        for &(w, h, r) in &[(100.0, 38.0, 19.0), (100.0, 24.0, 8.0), (60.0, 60.0, 999.0), (64.0, 48.0, 16.0)] {
            let auto = rounded_rect_polygon(10.0, 20.0, w, h, r, CornerStyle::Continuous);
            let circular = rounded_rect_polygon(10.0, 20.0, w, h, r, CornerStyle::Circular);
            assert_eq!(auto, circular, "tight {w}x{h} r{r} must fall back to the circular contour");
        }

        // 宽松矩形：轮廓确实切换为连续曲率，切点在 E·r 而不是 r。
        let (x, y, w, h, r) = (12.0, 12.0, 180.0, 132.0, 24.0);
        let cont = rounded_rect_polygon(x, y, w, h, r, CornerStyle::Continuous);
        let circ = rounded_rect_polygon(x, y, w, h, r, CornerStyle::Circular);
        assert_ne!(cont, circ);
        let e = r * CONTINUOUS_CORNER_REACH;
        assert!((cont[0].0 - (x + w - e)).abs() < 1e-9 && (cont[0].1 - y).abs() < 1e-9, "first vertex should be the top-right tangent at E·r: {:?}", cont[0]);
        let last = *cont.last().unwrap();
        assert!((last.0 - (x + e)).abs() < 1e-9 && (last.1 - y).abs() < 1e-9, "last vertex should be the top-left tangent at E·r: {last:?}");
        assert!(cont.len() > 80, "cubic corners should be flattened in device space, got {} vertices", cont.len());
        for &(px, py) in &cont {
            assert!(px >= x - 1e-9 && px <= x + w + 1e-9 && py >= y - 1e-9 && py <= y + h + 1e-9, "vertex outside bounds: ({px},{py})");
        }
        // S2 的对称中点 t=0.5 必在对角线上：(D+3Q+3N+I)/8 ≈ 0.2915069r。
        let diag: f64 = (0.63149379 + 3.0 * 0.37282383 + 3.0 * 0.16905956 + 0.07491139) / 8.0;
        assert!((diag - 0.29150692).abs() < 1e-8);
        let (tx, ty) = (x + w - r * diag, y + r * diag);
        let nearest = cont.iter().map(|p| ((p.0 - tx).powi(2) + (p.1 - ty).powi(2)).sqrt()).fold(f64::INFINITY, f64::min);
        assert!(nearest < 1e-6, "diagonal midpoint vertex missing: nearest {nearest:.9}px");

        // 简并/自交检查：顺时针凸轮廓，转向叉积不反号；有向面积为正。
        let n = cont.len();
        let mut twice_area = 0.0;
        for i in 0..n {
            let (a, b, c) = (cont[i], cont[(i + 1) % n], cont[(i + 2) % n]);
            twice_area += a.0 * b.1 - b.0 * a.1;
            let cross = (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0);
            assert!(cross >= -1e-7, "outline turns backwards at vertex {i}: cross {cross:.9}");
        }
        assert!(twice_area > 0.0);

        // 分数设备坐标 + 极小半径仍应是合法、对称的顺时针轮廓（连续样式自动回退圆弧）。
        for &(fx, fy, fr) in &[(12.375, 9.625, 0.5), (3.25, 4.75, 3.0), (0.125, 0.5, 7.0)] {
            let p = rounded_rect_polygon(fx, fy, 120.0, 90.0, fr, CornerStyle::Continuous);
            assert!(p.len() >= 4 && p.iter().all(|q| q.0.is_finite() && q.1.is_finite()));
            let mut area = 0.0;
            for i in 0..p.len() {
                let a = p[i];
                let b = p[(i + 1) % p.len()];
                area += a.0 * b.1 - b.0 * a.1;
            }
            assert!(area > 0.0);
        }
    }

    #[test]
    fn continuous_round_rect_fill_stroke_alpha_and_clip_match_area_reference_at_all_scales() {
        let _lk = lock();
        // 宽松夹具：短边 72 ≥ 2E·20 ≈ 61.15，内孔半径 18.5 在 69 高的内缩矩形中同样宽松。
        const X: f64 = 12.0;
        const Y: f64 = 12.0;
        const W: f64 = 88.0;
        const H: f64 = 72.0;
        const R: f64 = 20.0;
        const SW: f64 = 1.5;
        let rect = Rect::new(X as f32, Y as f32, W as f32, H as f32);
        const ALPHA_COLOR: u32 = 0x8033_66CC;
        const LIGHT_BG: u32 = 0xFFFF_FFFF;
        const DARK_BG: u32 = 0xFF1A_1410;
        let alpha = (ALPHA_COLOR >> 24) as f64 / 255.0;

        for &scale in &AA_SCALES {
            let s = scale as f64;
            let dev_w = ((2.0 * X + W) * s).round() as i32;
            let dev_h = ((2.0 * Y + H) * s).round() as i32;
            let left = (X * s).round() as i32;
            let top = (Y * s).round() as i32;
            let right = ((X + W) * s).round() as i32;
            let bottom = ((Y + H) * s).round() as i32;
            assert_eq!(right - left, (W * s).round() as i32);
            assert_eq!(bottom - top, (H * s).round() as i32);
            assert_eq!(left, dev_w - right, "fixture must be horizontally centered");
            assert_eq!(top, dev_h - bottom, "fixture must be vertically centered");
            let (sx, sy, sw, sh, sr) = (X * s, Y * s, W * s, H * s, R * s);
            assert_eq!(effective_corner_style(CornerStyle::Continuous, sw, sh, sr), CornerStyle::Continuous, "scale {scale}: fixture must be in the roomy regime");

            // 默认 API 即连续曲率；显式样式 API 给出同像素结果。
            let mut fill = Canvas::new(dev_w, dev_h, scale);
            fill.clear(LIGHT_BG);
            fill.fill_round_rect(rect, R as f32, 0xFF00_0000);
            let mut fill_forced = Canvas::new(dev_w, dev_h, scale);
            fill_forced.clear(LIGHT_BG);
            fill_forced.fill_round_rect_styled(rect, R as f32, 0xFF00_0000, CornerStyle::Continuous);
            assert_eq!(fill.pixels(), fill_forced.pixels(), "scale {scale}: default fill must use the continuous style");

            let mut clip_solid = Canvas::new(dev_w, dev_h, scale);
            clip_solid.clear(LIGHT_BG);
            clip_solid.push_round_clip(rect, R as f32);
            clip_solid.fill_rect(rect, 0xFF00_0000);
            clip_solid.pop_clip();

            let mut alpha_light = Canvas::new(dev_w, dev_h, scale);
            alpha_light.clear(LIGHT_BG);
            alpha_light.fill_round_rect(rect, R as f32, ALPHA_COLOR);

            let mut alpha_dark = Canvas::new(dev_w, dev_h, scale);
            alpha_dark.clear(DARK_BG);
            alpha_dark.fill_round_rect(rect, R as f32, ALPHA_COLOR);

            let mut stroke = Canvas::new(dev_w, dev_h, scale);
            stroke.clear(LIGHT_BG);
            stroke.stroke_round_rect(rect, R as f32, 0xFF00_0000, SW as f32);

            // 同一夹具的圆弧版本：轮廓不同，用于确认测试确实在比较连续曲率而不是旧圆弧。
            let mut circular = Canvas::new(dev_w, dev_h, scale);
            circular.clear(LIGHT_BG);
            circular.fill_round_rect_styled(rect, R as f32, 0xFF00_0000, CornerStyle::Circular);
            assert_ne!(fill.pixels(), circular.pixels(), "scale {scale}: continuous output must differ from circular arcs");

            let fill_ref = |ux: f64, uy: f64| inside_continuous_rect(ux, uy, sx, sy, sw, sh, sr);
            let hx = (X + SW) * s;
            let hy = (Y + SW) * s;
            let hw = (W - 2.0 * SW) * s;
            let hh = (H - 2.0 * SW) * s;
            let hr = (R - SW) * s;
            // 内描边 = 连续外轮廓 − 四边内收 width、半径减 width 的连续内轮廓。
            let stroke_ref = |ux: f64, uy: f64| fill_ref(ux, uy) && !inside_continuous_rect(ux, uy, hx, hy, hw, hh, hr);

            // 连续的切点在 E·r，采样范围比圆弧的 r 更靠外。
            let reach = (REF_CONTINUOUS_E * sr).ceil() as i32 + 2;
            let mut e_fill = ErrStats::new();
            let mut e_clip = ErrStats::new();
            let mut e_stroke = ErrStats::new();
            let mut e_circle_delta = 0.0f64;
            let mut e_alpha_count = 0usize;
            for dy in -2..=reach {
                for dx in -2..=reach {
                    let tx = left + dx;
                    let ty = top + dy;
                    if tx < 0 || ty < 0 || tx >= dev_w || ty >= dev_h {
                        continue;
                    }
                    let mirrors = [
                        (tx, ty),
                        (right - 1 - dx, ty),
                        (tx, bottom - 1 - dy),
                        (right - 1 - dx, bottom - 1 - dy),
                    ];
                    let ref_fill = ss_coverage(tx, ty, &fill_ref);
                    let ref_stroke = ss_coverage(tx, ty, &stroke_ref);
                    for &(mx, my) in &mirrors {
                        assert!(mx >= 0 && my >= 0 && mx < dev_w && my < dev_h);
                        let actual_fill = black_coverage(&fill, mx, my);
                        e_fill.add(actual_fill, ref_fill);
                        e_circle_delta = e_circle_delta.max((actual_fill - black_coverage(&circular, mx, my)).abs());
                        e_clip.add(black_coverage(&clip_solid, mx, my), ref_fill);
                        e_stroke.add(black_coverage(&stroke, mx, my), ref_stroke);

                        for &(canvas, bg) in &[(&alpha_light, LIGHT_BG), (&alpha_dark, DARK_BG)] {
                            let px = canvas.pixel(mx, my);
                            let (ar, ag, ab) = rgb_of(px);
                            for (actual, shift) in [(ar, 16u32), (ag, 8), (ab, 0)] {
                                let b = ((bg >> shift) & 0xFF) as f64;
                                let f = ((ALPHA_COLOR >> shift) & 0xFF) as f64;
                                let expected = b + (f - b) * alpha * ref_fill;
                                let err = (actual as f64 - expected).abs();
                                assert!(
                                    err <= 4.0,
                                    "scale {scale}: translucent continuous round rect channel mismatch at ({mx},{my}): actual {actual}, expected {expected:.2}"
                                );
                            }
                            assert_eq!(px >> 24, 0xFF, "canvas alpha byte must stay opaque");
                        }
                        e_alpha_count += 1;
                    }
                    // 同一组三段贝塞尔按四个角镜像构造；覆盖率必须四向一致（允许末位舍入 ±1 级）。
                    assert_mirror_gray(&fill, tx, ty, 1, &format!("continuous fill scale {scale}"));
                    assert_mirror_gray(&clip_solid, tx, ty, 1, &format!("continuous round clip fill scale {scale}"));
                    assert_mirror_gray(&stroke, tx, ty, 1, &format!("continuous stroke scale {scale}"));
                }
            }
            assert!(e_fill.count > 800 && e_alpha_count == e_fill.count);
            // 超采样参考误差约 0.002；连续曲线以设备空间 0.01px 矢高细分，允许与既有圆弧同样的误差带。
            assert!(e_fill.max <= 0.04, "scale {scale}: continuous fill max coverage error {:.4} (mean {:.5})", e_fill.max, e_fill.mean());
            assert!(e_fill.mean() <= 0.008, "scale {scale}: continuous fill mean coverage error {:.5}", e_fill.mean());
            assert!(e_clip.max <= 0.04, "scale {scale}: continuous clip fill max coverage error {:.4} (mean {:.5})", e_clip.max, e_clip.mean());
            assert!(e_clip.mean() <= 0.008, "scale {scale}: continuous clip fill mean coverage error {:.5}", e_clip.mean());
            assert!(e_stroke.max <= 0.045, "scale {scale}: continuous stroke max coverage error {:.4} (mean {:.5})", e_stroke.max, e_stroke.mean());
            assert!(e_stroke.mean() <= 0.012, "scale {scale}: continuous stroke mean coverage error {:.5}", e_stroke.mean());
            // 肩部/斜边的亚像素覆盖率确实改变（不是意外画成圆弧）。
            assert!(e_circle_delta >= 0.05, "scale {scale}: continuous silhouette should differ from circular by at least one coverage step, max delta {e_circle_delta:.4}");

            let levels_fill = count_intermediate_levels(&fill);
            let levels_stroke = count_intermediate_levels(&stroke);
            assert!(levels_fill >= 12, "scale {scale}: continuous fill only produced {levels_fill} intermediate coverage levels");
            assert!(levels_stroke >= 20, "scale {scale}: continuous stroke only produced {levels_stroke} intermediate coverage levels");
        }
    }

    #[test]
    fn circle_fill_and_ring_match_area_reference_and_symmetry_at_all_scales() {
        let _lk = lock();
        const CX: f64 = 24.0;
        const CY: f64 = 24.0;
        const RAD: f64 = 16.0;
        const SW: f64 = 2.0;
        for &scale in &AA_SCALES {
            let s = scale as f64;
            let dev = ((2.0 * CX) * s).round() as i32;
            let mut fill = Canvas::new(dev, dev, scale);
            fill.clear(0xFFFF_FFFF);
            fill.fill_circle(CX as f32, CY as f32, RAD as f32, 0xFF00_0000);
            let mut ring = Canvas::new(dev, dev, scale);
            ring.clear(0xFFFF_FFFF);
            ring.stroke_circle(CX as f32, CY as f32, RAD as f32, 0xFF00_0000, SW as f32);

            let cx = CX * s;
            let cy = CY * s;
            let rad = RAD * s;
            let outer = rad + SW * s * 0.5;
            let inner = rad - SW * s * 0.5;
            let fill_ref = |ux: f64, uy: f64| {
                let dx = ux - cx;
                let dy = uy - cy;
                dx * dx + dy * dy <= rad * rad
            };
            let ring_ref = |ux: f64, uy: f64| {
                let dx = ux - cx;
                let dy = uy - cy;
                let d2 = dx * dx + dy * dy;
                d2 <= outer * outer && d2 > inner * inner
            };
            let reach = outer.ceil() as i32 + 2;
            let mut e_fill = ErrStats::new();
            let mut e_ring = ErrStats::new();
            for py in (cy.round() as i32 - reach)..=(cy.round() as i32) {
                for px in (cx.round() as i32 - reach)..=(cx.round() as i32) {
                    if px < 0 || py < 0 || px >= dev || py >= dev {
                        continue;
                    }
                    let ref_fill = ss_coverage(px, py, &fill_ref);
                    let ref_ring = ss_coverage(px, py, &ring_ref);
                    for &(mx, my) in &[(px, py), (dev - 1 - px, py), (px, dev - 1 - py), (dev - 1 - px, dev - 1 - py), (py, px)] {
                        e_fill.add(black_coverage(&fill, mx, my), ref_fill);
                        e_ring.add(black_coverage(&ring, mx, my), ref_ring);
                    }
                    assert_mirror_gray(&fill, px, py, 1, &format!("circle fill scale {scale}"));
                    assert_mirror_gray(&ring, px, py, 1, &format!("circle ring scale {scale}"));
                    // 正圆关于两条对角线也对称：覆盖率必须与交换 x/y 的镜像一致。
                    let swapped = black_coverage(&fill, py, px);
                    assert!(
                        (black_coverage(&fill, px, py) - swapped).abs() <= 1.0 / 255.0 + 1e-9,
                        "scale {scale}: circle fill diagonal asymmetry at ({px},{py})"
                    );
                }
            }
            assert!(e_fill.count > 1500 && e_ring.count > 1500);
            assert!(e_fill.max <= 0.04, "scale {scale}: circle fill max coverage error {:.4} (mean {:.5})", e_fill.max, e_fill.mean());
            assert!(e_fill.mean() <= 0.008, "scale {scale}: circle fill mean coverage error {:.5}", e_fill.mean());
            assert!(e_ring.max <= 0.045, "scale {scale}: circle ring max coverage error {:.4} (mean {:.5})", e_ring.max, e_ring.mean());
            assert!(e_ring.mean() <= 0.012, "scale {scale}: circle ring mean coverage error {:.5}", e_ring.mean());
            let levels = count_intermediate_levels(&fill);
            let ring_levels = count_intermediate_levels(&ring);
            assert!(levels >= 12, "scale {scale}: circle fill only produced {levels} intermediate levels");
            assert!(ring_levels >= 20, "scale {scale}: circle ring only produced {ring_levels} intermediate levels");
        }
    }

    #[test]
    fn rounded_clip_gradient_has_continuous_antialias_at_all_scales() {
        let _lk = lock();
        const X: f64 = 12.0;
        const Y: f64 = 12.0;
        const W: f64 = 64.0;
        const H: f64 = 48.0;
        const R: f64 = 16.0;
        let rect = Rect::new(X as f32, Y as f32, W as f32, H as f32);
        // 关于中点对称的三色标渐变：左右同为深蓝，中间暖褐。
        let stops: [(f32, u32); 3] = [(0.0, 0xFF20_3040), (0.5, 0xFFD0_A080), (1.0, 0xFF20_3040)];
        let channels = |c: u32| [((c >> 16) & 0xFF) as f64, ((c >> 8) & 0xFF) as f64, (c & 0xFF) as f64];
        let c0 = channels(stops[0].1);
        let c1 = channels(stops[1].1);
        let grad_at = |t: f64| -> [f64; 3] {
            let t = t.clamp(0.0, 1.0);
            let (u, a, b) = if t <= 0.5 { (t / 0.5, c0, c1) } else { ((t - 0.5) / 0.5, c1, c0) };
            [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u, a[2] + (b[2] - a[2]) * u]
        };
        for &scale in &AA_SCALES {
            let s = scale as f64;
            let dev_w = ((2.0 * X + W) * s).round() as i32;
            let dev_h = ((2.0 * Y + H) * s).round() as i32;
            let left = (X * s).round() as i32;
            let top = (Y * s).round() as i32;
            let right = ((X + W) * s).round() as i32;
            let bottom = ((Y + H) * s).round() as i32;
            let mut g = Canvas::new(dev_w, dev_h, scale);
            g.clear(0xFFFF_FFFF);
            g.push_round_clip(rect, R as f32);
            g.fill_horizontal_gradient(rect, &stops);
            g.pop_clip();
            // 裁剪栈弹出后必须完全恢复正常绘制。
            assert!(g.round_clip_mask.is_none(), "pop_clip must restore the round clip mask");

            let sx = X * s;
            let sy = Y * s;
            let sw = W * s;
            let sh = H * s;
            let sr = R * s;
            let fill_ref = |ux: f64, uy: f64| inside_round_rect(ux, uy, sx, sy, sw, sh, sr);
            let reach = sr.ceil() as i32 + 2;
            let mut stats = ErrStats::new();
            let p1x = sx;
            let span = sw;
            for dy in -2..=reach {
                for dx in -2..=reach {
                    let tx = left + dx;
                    let ty = top + dy;
                    if tx < 0 || ty < 0 || tx >= dev_w || ty >= dev_h {
                        continue;
                    }
                    let cov = ss_coverage(tx, ty, &fill_ref);
                    for &(mx, my) in &[
                        (tx, ty),
                        (right - 1 - dx, ty),
                        (tx, bottom - 1 - dy),
                        (right - 1 - dx, bottom - 1 - dy),
                    ] {
                        let t = (mx as f64 + 0.5 - p1x) / span;
                        let fg = grad_at(t);
                        let (ar, ag, ab) = rgb_of(g.pixel(mx, my));
                        for (actual, f) in [(ar, fg[0]), (ag, fg[1]), (ab, fg[2])] {
                            // 不透明渐变颜色按覆盖率叠在白底上：out = 255 + (fg - 255) × cov。
                            let expected = 255.0 + (f - 255.0) * cov;
                            let err = (actual as f64 - expected).abs();
                            stats.add(err, 0.0);
                            assert!(
                                err <= 8.0,
                                "scale {scale}: rounded gradient channel mismatch at ({mx},{my}) t={t:.3} cov={cov:.3}: actual {actual}, expected {expected:.2}"
                            );
                        }
                        // 对称三色标 + 对称圆角：水平镜像像素的 RGB 应一致（允许 8 位舍入 ±2）。
                        let (br, bg, bb) = rgb_of(g.pixel(dev_w - 1 - mx, my));
                        assert!(
                            (ar - br).abs() <= 2 && (ag - bg).abs() <= 2 && (ab - bb).abs() <= 2,
                            "scale {scale}: rounded gradient horizontal mirror mismatch at ({mx},{my})"
                        );
                    }
                }
            }
            assert!(stats.count > 300);
            // 检查真正穿过圆角边界（非纯白底/非纯渐变内部）的像素数量，保证测试不是只采到纯色区域。
            let mut boundary_pixels = 0usize;
            for dy in -2..=reach {
                for dx in -2..=reach {
                    let tx = left + dx;
                    let ty = top + dy;
                    if tx < 0 || ty < 0 || tx >= dev_w || ty >= dev_h { continue; }
                    let cov = ss_coverage(tx, ty, &fill_ref);
                    if cov > 0.02 && cov < 0.98 {
                        boundary_pixels += 1;
                    }
                }
            }
            assert!(boundary_pixels >= 20, "scale {scale}: expected many AA boundary pixels, got {boundary_pixels}");
            // 渐变内部紧邻对称轴的像素应按像素中心采样到中间色标附近的颜色，不能出现空白/错位。
            let mid = grad_at((dev_w as f64 * 0.5 - 0.5 - p1x) / span);
            let (mr, mg, mb) = rgb_of(g.pixel(dev_w / 2 - 1, dev_h / 2));
            assert!(
                (mr as f64 - mid[0]).abs() <= 2.0 && (mg as f64 - mid[1]).abs() <= 2.0 && (mb as f64 - mid[2]).abs() <= 2.0,
                "scale {scale}: gradient midpoint color ({mr},{mg},{mb}) should be near {:?}",
                mid
            );
        }
    }

    #[test]
    fn blend_rect_from_interpolates_only_local_damage_and_keeps_opaque_backing() {
        let mut dst = Canvas::new(8, 8, 1.0);
        dst.clear(0xFF00_0000);
        let mut src = Canvas::new(8, 8, 1.0);
        src.clear(0xFFFF_FFFF);
        let area = Rect::new(2.0, 2.0, 4.0, 4.0);
        dst.blend_rect_from(&src, area, 0.5);
        // Inside: 50% of black -> white; outside stays untouched.
        assert_eq!(dst.pixel(2, 2), 0xFF80_8080);
        assert_eq!(dst.pixel(5, 5), 0xFF80_8080);
        assert_eq!(dst.pixel(1, 2), 0xFF00_0000);
        assert_eq!(dst.pixel(6, 2), 0xFF00_0000);
        assert_eq!(dst.pixel(2, 6), 0xFF00_0000);
        // Zero is a no-op, one copies the target; backing alpha remains opaque.
        dst.blend_rect_from(&src, area, 0.0);
        assert_eq!(dst.pixel(2, 2), 0xFF80_8080);
        dst.blend_rect_from(&src, area, 1.0);
        assert_eq!(dst.pixel(2, 2), 0xFFFF_FFFF);
        assert_eq!(dst.pixel(1, 1), 0xFF00_0000);
        // Fractional logical bounds snap outward so antialiased edges blend completely.
        let mut fractional = Canvas::new(8, 8, 1.0);
        fractional.clear(0xFF00_0000);
        fractional.blend_rect_from(&src, Rect::new(2.5, 2.5, 1.0, 1.0), 0.25);
        for y in 2..=3 {
            for x in 2..=3 {
                assert_eq!(fractional.pixel(x, y), 0xFF40_4040, "snapped pixel ({x},{y})");
            }
        }
        assert_eq!(fractional.pixel(1, 2), 0xFF00_0000);
        // Mismatched surfaces and out-of-range rectangles are ignored, never read OOB.
        let mut small = Canvas::new(4, 4, 1.0);
        small.clear(0xFFFF_FFFF);
        fractional.blend_rect_from(&small, area, 0.5);
        fractional.blend_rect_from(&src, Rect::new(-4.0, -4.0, 20.0, 20.0), 0.5);
        assert_eq!(fractional.pixel(2, 2), 0xFF40_4040);
    }
}
