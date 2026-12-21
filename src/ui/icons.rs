//! 矢量图标：与设计稿 SVG sprite（24×24 viewBox、stroke=currentColor、round cap/join、stroke-width≈2）一致。
//!
//! 几何来源见 `H:\Project\claude-switch\target\ui-ref\sprite.txt`（从设计稿 `<symbol>` 提取的 path）；
//! `Sliders` 取自设计稿 topbar 的 `.brand-mark`，`Spinner` 取自 `.spin` 的缺口圆环。
//! 只使用 `super::paint::Canvas` 的公开图元（polyline / stroke_circle / fill_circle）绘制，遵循 24×24
//! 坐标系：把 path 的坐标映射到 `rect`（等比缩放，居中），线宽 = `stroke * (min(rect.w, rect.h) / 24)`。
//!
//! 实现要点：
//! - 每个图标的几何在首次使用时展平并缓存（`OnceLock`），之后每次绘制只做坐标变换。
//! - 椭圆弧 `A/a` 用中心参数化采样：每段不超过 11.25°，至少 8 段。首末点钉在 path 给出的端点上，
//!   与后续直线精确衔接；三次贝塞尔 `C/c`、`S/s` 固定采样 16 段；圆角矩形的每个圆角 8 段。
//!   完整圆直接交给 `Canvas::stroke_circle`（线宽居中于半径，与 SVG 一致）。
//! - 描边全部经 `Canvas::polyline`（圆帽 + 圆角连接）。`h.01` 这类零长度线段按圆帽语义
//!   绘制成半径 = 实际线宽一半的实心圆点。
//! - 变换后的点列使用栈上缓冲（`MAX_STROKE_PTS`），常规绘制零堆分配；超长路径回退到临时 `Vec`。

#![allow(dead_code)]

use std::f32::consts::PI;
use std::sync::OnceLock;

use super::paint::Canvas;
use super::theme::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Icon {
    Refresh,
    Plus,
    Pencil,
    Trash,
    Check,
    CheckCircle,
    Shield,
    History,
    Key,
    Alert,
    Info,
    X,
    Copy,
    ArrowRight,
    Undo,
    Lock,
    Cloud,
    ChevronDown,
    Inbox,
    ArrowUp,
    /// 品牌标记：设计稿 topbar 的赤陶圆角方块内的滑杆图形（三条带滑块的横线）。
    Sliders,
    /// 加载中的不完整圆环（绘制为缺口的 arc），供检测/拉取时的 spinner。
    Spinner,
    /// Settings gear (not part of the original design sprite).
    Settings,
    /// Toolbox: install/maintenance tools entry (not part of the original design sprite).
    Tools,
    /// Export: arrow rising out of an open tray, used by the model-config export tool.
    Export,
    /// Import: arrow descending into the same open tray, shown while the transfer tool is importing.
    Import,
}

/// 文件内唯一的图标清单（sprite.txt 的 20 个 + Sliders 品牌标记 + Spinner）：`Icon` 的判别值即此处的下标
/// （测试会核对顺序）。任务里说的“21 个图标”指 20 个 sprite 图标加品牌标记 Sliders；Spinner 是第 22 个变体。
const ALL_ICONS: [Icon; 26] = [
    Icon::Refresh,
    Icon::Plus,
    Icon::Pencil,
    Icon::Trash,
    Icon::Check,
    Icon::CheckCircle,
    Icon::Shield,
    Icon::History,
    Icon::Key,
    Icon::Alert,
    Icon::Info,
    Icon::X,
    Icon::Copy,
    Icon::ArrowRight,
    Icon::Undo,
    Icon::Lock,
    Icon::Cloud,
    Icon::ChevronDown,
    Icon::Inbox,
    Icon::ArrowUp,
    Icon::Sliders,
    Icon::Spinner,
    Icon::Settings,
    Icon::Tools,
    Icon::Export,
    Icon::Import,
];
const _: () = assert!(ALL_ICONS.len() == 26);

/// 设计稿 viewBox 边长。
const VIEWBOX: f32 = 24.0;
/// 调用方传入非正 / 非有限的 `stroke` 时的回退线宽（24×24 坐标系）。
const DEFAULT_STROKE: f32 = 2.0;
/// 单个描边子路径的栈上缓冲容量；当前最长的子路径（Cloud 的大弧）远小于此值。
const MAX_STROKE_PTS: usize = 128;
/// 椭圆弧每段的最大圆心角：11.25°（一整圈 32 段）。
const MAX_ARC_STEP: f32 = PI / 16.0;
/// 每段弧 / 贝塞尔 / 圆角的最少采样段数。
const MIN_ARC_SEGMENTS: usize = 8;
/// 三次贝塞尔固定采样段数（每段曲线都 ≥ 8 段）。
const CUBIC_SEGMENTS: usize = 16;
/// 圆角矩形每个圆角的采样段数。
const CORNER_SEGMENTS: usize = 8;
/// 首尾 / 零长度判定阈值（24×24 坐标系）。`h.01` 只有 0.01 个单位，视觉上是圆点。
const POINT_EPSILON: f32 = 0.05;

/// `Spinner` 的缺口圆环：圆心 (12,12)、半径 9，从正上方（-90°）顺时针扫 270°，缺口落在左上象限。
const SPINNER_CX: f32 = 12.0;
const SPINNER_CY: f32 = 12.0;
const SPINNER_RADIUS: f32 = 9.0;
const SPINNER_START_DEG: f32 = -90.0;
const SPINNER_SWEEP_DEG: f32 = 270.0;

/// 在 `rect` 内绘制图标。`color` 为 ARGB；`stroke` 是 24×24 坐标系下的线宽（设计稿为 1.8~2.0）。
///
/// `rect` 为退化尺寸（宽或高 ≤ 0、非有限）时不绘制；图形始终等比缩放并在 `rect` 内居中。
pub fn draw(c: &mut Canvas, icon: Icon, rect: Rect, color: u32, stroke: f32) {
    let Some((frame, stroke)) = prepare(rect, stroke) else {
        return;
    };
    let mut sink = CanvasSink { canvas: c };
    emit(glyph(icon), &frame, color, stroke, &mut sink);
}

/// 绘制旋转了 `rotation_deg` 度的加载圆环，供加载动画逐帧调用；`rotation_deg = 0` 与 `Icon::Spinner` 相同。
/// 其余参数语义与 [`draw`] 一致。
pub fn draw_spinner(c: &mut Canvas, rect: Rect, color: u32, stroke: f32, rotation_deg: f32) {
    let Some((frame, stroke)) = prepare(rect, stroke) else {
        return;
    };
    let rotation = if rotation_deg.is_finite() { rotation_deg } else { 0.0 };
    let arc = circular_arc(
        SPINNER_CX,
        SPINNER_CY,
        SPINNER_RADIUS,
        SPINNER_START_DEG + rotation,
        SPINNER_SWEEP_DEG,
    );
    let pts: Vec<(f32, f32)> = arc.into_iter().map(|(x, y)| frame.map(x, y)).collect();
    c.polyline(&pts, color, frame.len(stroke), false);
}

// ---------------------------------------------------------------------------
// 变换
// ---------------------------------------------------------------------------

/// 24×24 设计坐标系 → 逻辑像素的等比居中变换。
#[derive(Clone, Copy, Debug)]
struct Frame {
    ox: f32,
    oy: f32,
    s: f32,
}

impl Frame {
    fn map(&self, x: f32, y: f32) -> (f32, f32) {
        (self.ox + x * self.s, self.oy + y * self.s)
    }

    fn len(&self, units: f32) -> f32 {
        units * self.s
    }
}

/// 校验输入并构造变换；退化 rect 返回 `None`。
fn prepare(rect: Rect, stroke: f32) -> Option<(Frame, f32)> {
    if !rect.x.is_finite() || !rect.y.is_finite() || !rect.w.is_finite() || !rect.h.is_finite() {
        return None;
    }
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return None;
    }
    let side = rect.w.min(rect.h);
    let s = side / VIEWBOX;
    if !(s > 0.0) || !s.is_finite() {
        return None;
    }
    let frame = Frame {
        ox: rect.x + (rect.w - side) * 0.5,
        oy: rect.y + (rect.h - side) * 0.5,
        s,
    };
    let stroke = if stroke.is_finite() && stroke > 0.0 {
        stroke
    } else {
        DEFAULT_STROKE
    };
    Some((frame, stroke))
}

// ---------------------------------------------------------------------------
// 图元输出
// ---------------------------------------------------------------------------

/// 图标只需要三种图元；抽象出来使几何与缩放可以在不启动 GDI+ 的情况下用记录型 sink 测试。
trait IconSink {
    fn polyline(&mut self, pts: &[(f32, f32)], color: u32, width: f32, closed: bool);
    fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, color: u32);
    fn stroke_circle(&mut self, cx: f32, cy: f32, r: f32, color: u32, width: f32);
}

struct CanvasSink<'a> {
    canvas: &'a mut Canvas,
}

impl IconSink for CanvasSink<'_> {
    fn polyline(&mut self, pts: &[(f32, f32)], color: u32, width: f32, closed: bool) {
        self.canvas.polyline(pts, color, width, closed);
    }

    fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, color: u32) {
        self.canvas.fill_circle(cx, cy, r, color);
    }

    fn stroke_circle(&mut self, cx: f32, cy: f32, r: f32, color: u32, width: f32) {
        self.canvas.stroke_circle(cx, cy, r, color, width);
    }
}

/// 把缓存的 24×24 几何按 `frame` 变换后输出到 `sink`。
fn emit(g: &Glyph, frame: &Frame, color: u32, stroke: f32, sink: &mut dyn IconSink) {
    let width = frame.len(stroke);

    // 完整圆：stroke_circle 的线宽居中于半径，与 SVG <circle> 的描边一致。
    for &(cx, cy, r) in &g.circles {
        let (x, y) = frame.map(cx, cy);
        sink.stroke_circle(x, y, frame.len(r), color, width);
    }

    // 实心滑块（品牌标记上的三个旋钮）。
    for &(cx, cy, r) in &g.dots {
        let (x, y) = frame.map(cx, cy);
        sink.fill_circle(x, y, frame.len(r), color);
    }

    let mut buf = [(0.0f32, 0.0f32); MAX_STROKE_PTS];
    for sub in &g.strokes {
        if let Some((x, y)) = dot_center(sub) {
            // 零长度线段 + 圆帽 = 直径等于线宽的圆点。
            let (px, py) = frame.map(x, y);
            sink.fill_circle(px, py, width * 0.5, color);
            continue;
        }
        let n = sub.pts.len();
        if n < 2 {
            continue;
        }
        if n <= MAX_STROKE_PTS {
            for (slot, &(x, y)) in buf.iter_mut().zip(sub.pts.iter()) {
                *slot = frame.map(x, y);
            }
            sink.polyline(&buf[..n], color, width, sub.closed);
        } else {
            let mapped: Vec<(f32, f32)> = sub.pts.iter().map(|&(x, y)| frame.map(x, y)).collect();
            sink.polyline(&mapped, color, width, sub.closed);
        }
    }
}

/// 零长度（视觉为点）的开放子路径返回其圆心；其余返回 `None`。
fn dot_center(sub: &Stroke) -> Option<(f32, f32)> {
    if sub.closed || sub.pts.len() < 2 {
        return None;
    }
    let (x0, y0) = sub.pts[0];
    if sub
        .pts
        .iter()
        .all(|&(x, y)| (x - x0).abs() <= POINT_EPSILON && (y - y0).abs() <= POINT_EPSILON)
    {
        Some((x0, y0))
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// 缓存的图标几何（24×24 坐标系）
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct Glyph {
    /// 描边折线（含圆角矩形的采样轮廓）。
    strokes: Vec<Stroke>,
    /// 完整圆：`(cx, cy, r)`，描边。
    circles: Vec<(f32, f32, f32)>,
    /// 实心圆点：`(cx, cy, r)`，填充。
    dots: Vec<(f32, f32, f32)>,
}

#[derive(Debug)]
struct Stroke {
    pts: Vec<(f32, f32)>,
    closed: bool,
}

impl Glyph {
    fn path(&mut self, d: &str) {
        flatten_path(d, &mut self.strokes);
    }

    fn circle(&mut self, cx: f32, cy: f32, r: f32) {
        self.circles.push((cx, cy, r));
    }

    fn filled_dot(&mut self, cx: f32, cy: f32, r: f32) {
        self.dots.push((cx, cy, r));
    }

    /// SVG `<rect rx ry>`：生成几何边界上的圆角矩形闭合路径（与 SVG 一样，线宽居中于该路径）。
    fn round_rect(&mut self, x: f32, y: f32, w: f32, h: f32, rx: f32, ry: f32) {
        let rx = rx.clamp(0.0, w * 0.5);
        let ry = ry.clamp(0.0, h * 0.5);
        let mut pts = Vec::new();
        if rx <= 0.0 || ry <= 0.0 {
            pts.extend_from_slice(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)]);
        } else {
            // 顺时针：顶边 → 右上角 → 右边 → 右下角 → 底边 → 左下角 → 左边 → 左上角。
            pts.push((x + rx, y));
            pts.push((x + w - rx, y));
            push_corner_arc(&mut pts, x + w - rx, y + ry, rx, ry, -PI * 0.5, 0.0);
            pts.push((x + w, y + h - ry));
            push_corner_arc(&mut pts, x + w - rx, y + h - ry, rx, ry, 0.0, PI * 0.5);
            pts.push((x + rx, y + h));
            push_corner_arc(&mut pts, x + rx, y + h - ry, rx, ry, PI * 0.5, PI);
            pts.push((x, y + ry));
            push_corner_arc(&mut pts, x + rx, y + ry, rx, ry, PI, PI * 1.5);
            // 左上角圆弧的终点就是首点；closed 折线自己首尾相连，去掉重复末点。
            if pts.len() > 2 && nearly_same(pts[0], *pts.last().unwrap()) {
                pts.pop();
            }
        }
        self.strokes.push(Stroke { pts, closed: true });
    }
}

/// 追加椭圆弧采样点（含终点，不含起点），用于圆角矩形的四个角。
fn push_corner_arc(pts: &mut Vec<(f32, f32)>, cx: f32, cy: f32, rx: f32, ry: f32, a0: f32, a1: f32) {
    for i in 1..=CORNER_SEGMENTS {
        let t = a0 + (a1 - a0) * (i as f32 / CORNER_SEGMENTS as f32);
        let (sin, cos) = t.sin_cos();
        pts.push((cx + rx * cos, cy + ry * sin));
    }
}

/// 返回首次展平后的图标几何；`OnceLock` 保证线程安全且只解析一次。
fn glyph(icon: Icon) -> &'static Glyph {
    static GLYPHS: OnceLock<[Glyph; ALL_ICONS.len()]> = OnceLock::new();
    let all = GLYPHS.get_or_init(|| std::array::from_fn(|i| build(ALL_ICONS[i])));
    match all.get(icon as usize) {
        Some(g) => g,
        // 所有枚举变体都在 ALL_ICONS 中（测试保证）；不可达，返回静态空几何以避免 panic。
        None => &EMPTY_GLYPH,
    }
}

static EMPTY_GLYPH: Glyph = Glyph {
    strokes: Vec::new(),
    circles: Vec::new(),
    dots: Vec::new(),
};

/// 各图标的几何。`d` 字符串逐字取自 `target/ui-ref/sprite.txt`（24×24 viewBox）。
fn build(icon: Icon) -> Glyph {
    let mut g = Glyph::default();
    match icon {
        Icon::Refresh => {
            g.path("M21 12a9 9 0 1 1-2.64-6.36");
            g.path("M21 3v6h-6");
        }
        Icon::Plus => {
            g.path("M12 5v14M5 12h14");
        }
        Icon::Pencil => {
            g.path("M12 20h9");
            g.path("M16.5 3.5a2.12 2.12 0 0 1 3 3L7 19l-4 1 1-4Z");
        }
        Icon::Trash => {
            g.path("M3 6h18M8 6V4h8v2m3 0-1 14H6L5 6M10 11v6M14 11v6");
        }
        Icon::Check => {
            g.path("M20 6 9 17l-5-5");
        }
        Icon::CheckCircle => {
            g.circle(12.0, 12.0, 9.0);
            g.path("m8 12 2.6 2.6L16 9");
        }
        Icon::Shield => {
            g.path("M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10Z");
            g.path("m9 12 2 2 4-4");
        }
        Icon::History => {
            g.path("M3 12a9 9 0 1 0 3-6.7L3 8");
            g.path("M3 3v5h5M12 7v5l3 2");
        }
        Icon::Key => {
            g.circle(7.5, 15.5, 4.5);
            g.path("m10.7 12.3 8.8-8.8M15 8l3 3 3-3-3-3");
        }
        Icon::Alert => {
            g.path("M10.3 3.7 1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.7a2 2 0 0 0-3.4 0Z");
            g.path("M12 9v4M12 17h.01");
        }
        Icon::Info => {
            g.circle(12.0, 12.0, 9.0);
            g.path("M12 16v-4M12 8h.01");
        }
        Icon::X => {
            g.path("M18 6 6 18M6 6l12 12");
        }
        Icon::Copy => {
            // <rect x="9" y="9" width="13" height="13" rx="2"/>
            g.round_rect(9.0, 9.0, 13.0, 13.0, 2.0, 2.0);
            g.path("M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1");
        }
        Icon::ArrowRight => {
            g.path("M5 12h14m-7-7 7 7-7 7");
        }
        Icon::Undo => {
            g.path("M9 14 4 9l5-5");
            g.path("M4 9h10.5a5.5 5.5 0 0 1 0 11H11");
        }
        Icon::Lock => {
            // <rect x="3" y="11" width="18" height="11" rx="2"/>
            g.round_rect(3.0, 11.0, 18.0, 11.0, 2.0, 2.0);
            g.path("M7 11V7a5 5 0 0 1 10 0v4");
        }
        Icon::Cloud => {
            g.path("M12 13v8m-4-4 4 4 4-4");
            g.path("M20 16.5A5 5 0 0 0 18 7h-1.26A8 8 0 1 0 4 15.25");
        }
        Icon::ChevronDown => {
            g.path("m6 9 6 6 6-6");
        }
        Icon::Inbox => {
            g.path("M4 4h16v16H4zM4 13h4l2 3h4l2-3h4");
        }
        Icon::ArrowUp => {
            g.path("M7 17 17 7M7 7h10v10");
        }
        Icon::Sliders => {
            // 设计稿 .brand-mark：<path d="M4 7h16M4 12h16M4 17h16"/> + 三个 fill=currentColor 的圆。
            g.path("M4 7h16M4 12h16M4 17h16");
            g.filled_dot(9.0, 7.0, 2.2);
            g.filled_dot(15.0, 12.0, 2.2);
            g.filled_dot(10.0, 17.0, 2.2);
        }
        Icon::Spinner => {
            let pts = circular_arc(SPINNER_CX, SPINNER_CY, SPINNER_RADIUS, SPINNER_START_DEG, SPINNER_SWEEP_DEG);
            g.strokes.push(Stroke { pts, closed: false });
        }
        Icon::Settings => {
            // Six-tooth outline gear with a hub, drawn in the same round-stroke vocabulary.
            g.circle(12.0, 12.0, 6.4);
            g.circle(12.0, 12.0, 2.35);
            g.path("M12 2.6v3M12 18.4v3M2.6 12h3M18.4 12h3M5.35 5.35l2.12 2.12M16.53 16.53l2.12 2.12M18.65 5.35l-2.12 2.12M7.47 16.53l-2.12 2.12");
        }
        Icon::Tools => {
            // Rounded toolbox with carrying handle and a small central latch.
            g.round_rect(3.0, 8.0, 18.0, 12.0, 2.0, 2.0);
            g.path("M8 8V6a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2");
            g.path("M3 13h7v1.5h4V13h7");
        }
        Icon::Export => {
            // Arrow rising out of an open tray; same round-stroke vocabulary as Tools.
            g.path("M12 16V4M7 9L12 4L16 9M4 17V20H20V17");
        }
        Icon::Import => {
            // Mirror of Export: the arrow descends back into the same open tray.
            g.path("M12 4V16M7 11L12 16L16 11M4 17V20H20V17");
        }
    }
    g
}

// ---------------------------------------------------------------------------
// SVG path 解析与曲线展平（仅构建缓存时运行一次）
// ---------------------------------------------------------------------------

fn nearly_same(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() <= 1e-4 && (a.1 - b.1).abs() <= 1e-4
}

/// 圆周弧采样（参数式），从 `start_deg` 起按角度正方向（屏幕坐标下为顺时针）扫 `sweep_deg` 度。
/// 含首末点；每段不超过 `MAX_ARC_STEP`，至少 `MIN_ARC_SEGMENTS` 段。
fn circular_arc(cx: f32, cy: f32, r: f32, start_deg: f32, sweep_deg: f32) -> Vec<(f32, f32)> {
    let start = start_deg.to_radians();
    let sweep = sweep_deg.to_radians();
    let steps = ((sweep.abs() / MAX_ARC_STEP).ceil() as usize).max(MIN_ARC_SEGMENTS);
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = start + sweep * (i as f32 / steps as f32);
        let (sin, cos) = t.sin_cos();
        pts.push((cx + r * cos, cy + r * sin));
    }
    pts
}

/// 对 SVG 椭圆弧做端点 → 中心参数化转换，并采样为折线（含首末点，首末点精确等于 `p0` / `p1`）。
///
/// 参考 SVG 1.1 实现指南 F.6.5 / F.6.6：
/// - 半径自动放大到恰好能连接两端点（Λ > 1 时同比例放大）；
/// - `large_arc` / `sweep` 决定取大弧还是小弧、以及扫过方向（正角度方向为 sweep=1）。
fn arc_points(
    p0: (f32, f32),
    rx: f32,
    ry: f32,
    x_rotation_deg: f32,
    large_arc: bool,
    sweep: bool,
    p1: (f32, f32),
) -> Vec<(f32, f32)> {
    if nearly_same(p0, p1) {
        // SVG 规范：端点重合的弧不绘制。
        return Vec::new();
    }
    let mut rx = rx.abs();
    let mut ry = ry.abs();
    if rx == 0.0 || ry == 0.0 || !rx.is_finite() || !ry.is_finite() {
        return vec![p0, p1];
    }

    let phi = if x_rotation_deg.is_finite() { x_rotation_deg.to_radians() } else { 0.0 };
    let (sin_phi, cos_phi) = phi.sin_cos();
    let dx = (p0.0 - p1.0) * 0.5;
    let dy = (p0.1 - p1.1) * 0.5;
    // 旋转到椭圆主轴坐标系的半弦向量。
    let x1p = cos_phi * dx + sin_phi * dy;
    let y1p = -sin_phi * dx + cos_phi * dy;

    // 半径不足以连接两端点时按比例放大。
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let k = lambda.sqrt();
        rx *= k;
        ry *= k;
    }

    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let numerator = rx2 * ry2 - rx2 * y1p * y1p - ry2 * x1p * x1p;
    let denominator = rx2 * y1p * y1p + ry2 * x1p * x1p;
    // 浮点误差可能让本应为 0 的分子略小于 0；clamp 到 0（半短轴恰好等于弦长一半的退化情形）。
    let factor = if numerator > 0.0 && denominator > 0.0 {
        (numerator / denominator).sqrt()
    } else {
        0.0
    };
    let sign = if large_arc == sweep { -1.0 } else { 1.0 };
    let cxp = sign * factor * (rx * y1p / ry);
    let cyp = sign * factor * (-ry * x1p / rx);
    // 椭圆中心（逆旋转回原坐标系）。
    let cx = cos_phi * cxp - sin_phi * cyp + (p0.0 + p1.0) * 0.5;
    let cy = sin_phi * cxp + cos_phi * cyp + (p0.1 + p1.1) * 0.5;

    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let theta1 = uy.atan2(ux);
    let mut dtheta = (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
    if !sweep && dtheta > 0.0 {
        dtheta -= 2.0 * PI;
    } else if sweep && dtheta < 0.0 {
        dtheta += 2.0 * PI;
    }

    let steps = ((dtheta.abs() / MAX_ARC_STEP).ceil() as usize).max(MIN_ARC_SEGMENTS);
    let mut pts = Vec::with_capacity(steps + 1);
    pts.push(p0);
    for i in 1..steps {
        let t = theta1 + dtheta * (i as f32 / steps as f32);
        let (sin_t, cos_t) = t.sin_cos();
        let x = cos_phi * rx * cos_t - sin_phi * ry * sin_t + cx;
        let y = sin_phi * rx * cos_t + cos_phi * ry * sin_t + cy;
        pts.push((x, y));
    }
    // 末点直接取 path 给出的端点，保证与后续直线/曲线精确衔接。
    pts.push(p1);
    pts
}

/// 三次贝塞尔曲线上的点（`t ∈ [0,1]`）。
fn cubic_at(p0: (f32, f32), c1: (f32, f32), c2: (f32, f32), p3: (f32, f32), t: f32) -> (f32, f32) {
    let u = 1.0 - t;
    let b0 = u * u * u;
    let b1 = 3.0 * u * u * t;
    let b2 = 3.0 * u * t * t;
    let b3 = t * t * t;
    (
        b0 * p0.0 + b1 * c1.0 + b2 * c2.0 + b3 * p3.0,
        b0 * p0.1 + b1 * c1.1 + b2 * c2.1 + b3 * p3.1,
    )
}

/// 极简 SVG path 数字 / 命令扫描器。只处理 path 数据，不涉及 XML。
struct Lexer<'a> {
    src: &'a [u8],
    pos: usize,
}

impl<'a> Lexer<'a> {
    fn new(d: &'a str) -> Self {
        Self { src: d.as_bytes(), pos: 0 }
    }

    fn skip_sep(&mut self) {
        while let Some(&b) = self.src.get(self.pos) {
            if b == b' ' || b == b',' || b == b'\t' || b == b'\n' || b == b'\r' || b == 0x0c {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    /// 跳过分隔符后查看下一个字节（不消费）。
    fn peek(&mut self) -> Option<u8> {
        self.skip_sep();
        self.src.get(self.pos).copied()
    }

    /// 读取一个数字：`[+-]? (digits ( '.' digits* )? | '.' digits) ( [eE] [+-]? digits )?`。
    fn number(&mut self) -> Option<f32> {
        self.skip_sep();
        let start = self.pos;
        let bytes = self.src;
        if matches!(bytes.get(self.pos), Some(b'+') | Some(b'-')) {
            self.pos += 1;
        }
        let mut digits = false;
        while matches!(bytes.get(self.pos), Some(b) if b.is_ascii_digit()) {
            self.pos += 1;
            digits = true;
        }
        if bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            while matches!(bytes.get(self.pos), Some(b) if b.is_ascii_digit()) {
                self.pos += 1;
                digits = true;
            }
        }
        if !digits {
            self.pos = start;
            return None;
        }
        // 可选的指数部分；若 e/E 后没有数字则退回（合法 path 中不会出现，防御性处理）。
        if matches!(bytes.get(self.pos), Some(b'e') | Some(b'E')) {
            let save = self.pos;
            self.pos += 1;
            if matches!(bytes.get(self.pos), Some(b'+') | Some(b'-')) {
                self.pos += 1;
            }
            let exp_start = self.pos;
            while matches!(bytes.get(self.pos), Some(b) if b.is_ascii_digit()) {
                self.pos += 1;
            }
            if self.pos == exp_start {
                self.pos = save;
            }
        }
        std::str::from_utf8(&bytes[start..self.pos]).ok()?.parse::<f32>().ok()
    }

    /// 圆弧标志位：只消费一个 '0' 或 '1'（允许 `11-2.64` 这样的紧邻写法）。
    fn flag(&mut self) -> Option<bool> {
        self.skip_sep();
        let b = *self.src.get(self.pos)?;
        self.pos += 1;
        match b {
            b'0' => Some(false),
            b'1' => Some(true),
            _ => {
                self.pos -= 1;
                None
            }
        }
    }
}

/// 单条 `<path>` 的当前子路径状态。
struct PathSink {
    strokes: Vec<Stroke>,
    cur: Vec<(f32, f32)>,
    cx: f32,
    cy: f32,
    sx: f32,
    sy: f32,
    /// 上一条命令是三次贝塞尔时记录其第二控制点，供 `S/s` 的反射使用。
    last_cubic_ctrl: Option<(f32, f32)>,
}

impl PathSink {
    fn new() -> Self {
        Self {
            strokes: Vec::new(),
            cur: Vec::new(),
            cx: 0.0,
            cy: 0.0,
            sx: 0.0,
            sy: 0.0,
            last_cubic_ctrl: None,
        }
    }

    fn flush(&mut self, closed: bool) {
        if self.cur.len() >= 2 {
            let mut pts = std::mem::take(&mut self.cur);
            // Z 显式回到起点时，去掉与首点重复的末点；闭合由 Canvas::polyline(closed=true) 完成。
            if closed && pts.len() > 2 && nearly_same(pts[0], *pts.last().unwrap()) {
                pts.pop();
            }
            if pts.len() >= 2 {
                self.strokes.push(Stroke { pts, closed });
            }
        } else {
            self.cur.clear();
        }
    }

    fn move_to(&mut self, x: f32, y: f32) {
        self.flush(false);
        self.cx = x;
        self.cy = y;
        self.sx = x;
        self.sy = y;
        self.cur.push((x, y));
        self.last_cubic_ctrl = None;
    }

    fn ensure_started(&mut self) {
        if self.cur.is_empty() {
            self.cur.push((self.cx, self.cy));
        }
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.ensure_started();
        self.cur.push((x, y));
        self.cx = x;
        self.cy = y;
        self.last_cubic_ctrl = None;
    }

    fn cubic_to(&mut self, c1: (f32, f32), c2: (f32, f32), p1: (f32, f32)) {
        self.ensure_started();
        let p0 = (self.cx, self.cy);
        for i in 1..=CUBIC_SEGMENTS {
            let t = i as f32 / CUBIC_SEGMENTS as f32;
            self.cur.push(cubic_at(p0, c1, c2, p1, t));
        }
        self.cx = p1.0;
        self.cy = p1.1;
        self.last_cubic_ctrl = Some(c2);
    }

    fn arc_to(&mut self, rx: f32, ry: f32, rotation_deg: f32, large: bool, sweep: bool, p1: (f32, f32)) {
        let p0 = (self.cx, self.cy);
        let pts = arc_points(p0, rx, ry, rotation_deg, large, sweep, p1);
        if pts.len() > 1 {
            self.ensure_started();
            // pts[0] 就是当前点，不重复追加。
            self.cur.extend_from_slice(&pts[1..]);
        }
        self.cx = p1.0;
        self.cy = p1.1;
        self.last_cubic_ctrl = None;
    }

    fn close(&mut self) {
        self.flush(true);
        // SVG：Z 之后当前点回到子路径起点。
        self.cx = self.sx;
        self.cy = self.sy;
        self.last_cubic_ctrl = None;
    }
}

/// 把一条 SVG path 的 `d` 展平为折线子路径并追加到 `out`。
///
/// 支持 sprite 中用到的全部命令：`M/m L/l H/h V/v C/c S/s A/a Z/z`；`M/m` 后的多余坐标对
/// 按 `L/l`（相对 m 则继续相对）处理。遇到未知命令时停止解析当前 path。
fn flatten_path(d: &str, out: &mut Vec<Stroke>) {
    let mut lex = Lexer::new(d);
    let mut sink = PathSink::new();
    let mut cmd = 0u8;
    // M/m 命令自读取后的第一组坐标是 moveto，其余随同命令的坐标组是 lineto。
    let mut first_group = true;

    loop {
        let Some(b) = lex.peek() else { break };
        if b.is_ascii_alphabetic() {
            lex.pos += 1;
            cmd = b;
            first_group = true;
            if cmd == b'Z' || cmd == b'z' {
                sink.close();
                cmd = 0;
                continue;
            }
        } else if cmd == 0 {
            // 没有命令却出现数字：非法输入，停止。
            break;
        }

        match cmd {
            b'M' | b'm' => {
                let (Some(mut x), Some(mut y)) = (lex.number(), lex.number()) else { break };
                if cmd == b'm' {
                    x += sink.cx;
                    y += sink.cy;
                }
                if first_group {
                    sink.move_to(x, y);
                    first_group = false;
                } else {
                    sink.line_to(x, y);
                }
            }
            b'L' | b'l' => {
                let (Some(mut x), Some(mut y)) = (lex.number(), lex.number()) else { break };
                if cmd == b'l' {
                    x += sink.cx;
                    y += sink.cy;
                }
                sink.line_to(x, y);
            }
            b'H' | b'h' => {
                let Some(mut x) = lex.number() else { break };
                if cmd == b'h' {
                    x += sink.cx;
                }
                sink.line_to(x, sink.cy);
            }
            b'V' | b'v' => {
                let Some(mut y) = lex.number() else { break };
                if cmd == b'v' {
                    y += sink.cy;
                }
                sink.line_to(sink.cx, y);
            }
            b'C' | b'c' => {
                let (Some(mut x1), Some(mut y1), Some(mut x2), Some(mut y2), Some(mut x), Some(mut y)) = (
                    lex.number(),
                    lex.number(),
                    lex.number(),
                    lex.number(),
                    lex.number(),
                    lex.number(),
                ) else {
                    break;
                };
                if cmd == b'c' {
                    x1 += sink.cx;
                    y1 += sink.cy;
                    x2 += sink.cx;
                    y2 += sink.cy;
                    x += sink.cx;
                    y += sink.cy;
                }
                sink.cubic_to((x1, y1), (x2, y2), (x, y));
            }
            b'S' | b's' => {
                let (Some(mut x2), Some(mut y2), Some(mut x), Some(mut y)) =
                    (lex.number(), lex.number(), lex.number(), lex.number())
                else {
                    break;
                };
                if cmd == b's' {
                    x2 += sink.cx;
                    y2 += sink.cy;
                    x += sink.cx;
                    y += sink.cy;
                }
                // 上一个控制点关于当前点的反射；若上一命令不是三次贝塞尔，第一控制点即当前点。
                let c1 = match sink.last_cubic_ctrl {
                    Some((px, py)) => (2.0 * sink.cx - px, 2.0 * sink.cy - py),
                    None => (sink.cx, sink.cy),
                };
                sink.cubic_to(c1, (x2, y2), (x, y));
            }
            b'A' | b'a' => {
                let (Some(rx), Some(ry), Some(rot), Some(large), Some(sweep), Some(mut x), Some(mut y)) = (
                    lex.number(),
                    lex.number(),
                    lex.number(),
                    lex.flag(),
                    lex.flag(),
                    lex.number(),
                    lex.number(),
                ) else {
                    break;
                };
                if cmd == b'a' {
                    x += sink.cx;
                    y += sink.cy;
                }
                sink.arc_to(rx, ry, rot, large, sweep, (x, y));
            }
            _ => {
                // 未知命令：跳过本字符，避免死循环。
                cmd = 0;
            }
        }
    }
    sink.flush(false);
    out.extend(sink.strokes);
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// 记录 `emit` 发出的图元，完全不触碰 GDI+。
    #[derive(Default)]
    struct RecordingSink {
        ops: Vec<Op>,
    }

    #[derive(Debug, Clone, PartialEq)]
    enum Op {
        Polyline { pts: Vec<(f32, f32)>, color: u32, width: f32, closed: bool },
        FillCircle { cx: f32, cy: f32, r: f32, color: u32 },
        StrokeCircle { cx: f32, cy: f32, r: f32, color: u32, width: f32 },
    }

    impl IconSink for RecordingSink {
        fn polyline(&mut self, pts: &[(f32, f32)], color: u32, width: f32, closed: bool) {
            self.ops.push(Op::Polyline { pts: pts.to_vec(), color, width, closed });
        }
        fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, color: u32) {
            self.ops.push(Op::FillCircle { cx, cy, r, color });
        }
        fn stroke_circle(&mut self, cx: f32, cy: f32, r: f32, color: u32, width: f32) {
            self.ops.push(Op::StrokeCircle { cx, cy, r, color, width });
        }
    }

    fn render(icon: Icon, rect: Rect, color: u32, stroke: f32) -> Vec<Op> {
        let (frame, stroke) = prepare(rect, stroke).expect("valid rect");
        let mut sink = RecordingSink::default();
        emit(glyph(icon), &frame, color, stroke, &mut sink);
        sink.ops
    }

    fn polylines(ops: &[Op]) -> Vec<(Vec<(f32, f32)>, bool)> {
        ops.iter()
            .filter_map(|op| match op {
                Op::Polyline { pts, closed, .. } => Some((pts.clone(), *closed)),
                _ => None,
            })
            .collect()
    }

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
    }

    #[test]
    fn icon_table_order_matches_discriminants_and_every_icon_has_geometry() {
        assert_eq!(ALL_ICONS.len(), 26);
        assert_eq!(Icon::Spinner as usize, 21);
        assert_eq!(Icon::Settings as usize, 22);
        assert_eq!(Icon::Tools as usize, 23);
        assert_eq!(Icon::Export as usize, 24);
        assert_eq!(Icon::Import as usize, 25);
        for (i, icon) in ALL_ICONS.iter().enumerate() {
            assert_eq!(*icon as usize, i, "{icon:?} 的判别值与 ALL_ICONS 下标不一致");
            let g = glyph(*icon);
            assert!(
                !g.strokes.is_empty() || !g.circles.is_empty() || !g.dots.is_empty(),
                "{icon:?} 没有任何几何"
            );
        }
        // 缓存返回同一份静态几何，不随调用次数增长。
        assert!(std::ptr::eq(glyph(Icon::Check), glyph(Icon::Check)));
        assert_eq!(glyph(Icon::Spinner).strokes.len(), 1);
        assert_eq!(glyph(Icon::Spinner).strokes[0].pts.len(), 25);
    }

    #[test]
    fn straight_line_icons_keep_exact_coordinates() {
        let ops = render(Icon::Check, Rect::new(0.0, 0.0, 24.0, 24.0), 0xFF000000, 2.0);
        let lines = polylines(&ops);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].0, vec![(20.0, 6.0), (9.0, 17.0), (4.0, 12.0)]);
        assert!(!lines[0].1);

        let ops = render(Icon::ChevronDown, Rect::new(0.0, 0.0, 24.0, 24.0), 0xFF000000, 2.0);
        assert_eq!(polylines(&ops)[0].0, vec![(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)]);

        let ops = render(Icon::X, Rect::new(0.0, 0.0, 24.0, 24.0), 0xFF000000, 2.0);
        let lines = polylines(&ops);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].0, vec![(18.0, 6.0), (6.0, 18.0)]);
        assert_eq!(lines[1].0, vec![(6.0, 6.0), (18.0, 18.0)]);

        let ops = render(Icon::Plus, Rect::new(0.0, 0.0, 24.0, 24.0), 0xFF000000, 2.0);
        let lines = polylines(&ops);
        assert_eq!(lines[0].0, vec![(12.0, 5.0), (12.0, 19.0)]);
        assert_eq!(lines[1].0, vec![(5.0, 12.0), (19.0, 12.0)]);

        let ops = render(Icon::ArrowUp, Rect::new(0.0, 0.0, 24.0, 24.0), 0xFF000000, 2.0);
        let lines = polylines(&ops);
        assert_eq!(lines[0].0, vec![(7.0, 17.0), (17.0, 7.0)]);
        assert_eq!(lines[1].0, vec![(7.0, 7.0), (17.0, 7.0), (17.0, 17.0)]);
    }

    #[test]
    fn implicit_lineto_and_relative_moveto_are_handled() {
        // "M5 12h14m-7-7 7 7-7 7"：第一条横线后，相对 m 开启第二个子路径，后续坐标对为相对 lineto。
        let ops = render(Icon::ArrowRight, Rect::new(0.0, 0.0, 24.0, 24.0), 0xFF000000, 2.0);
        let lines = polylines(&ops);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].0, vec![(5.0, 12.0), (19.0, 12.0)]);
        assert_eq!(lines[1].0, vec![(12.0, 5.0), (19.0, 12.0), (12.0, 19.0)]);

        // 以相对 m 开头的 path：初始当前点为 (0,0)，所以 m8 12 即 (8,12)。
        let mut out = Vec::new();
        flatten_path("m8 12 2.6 2.6L16 9", &mut out);
        assert_eq!(out.len(), 1);
        assert!(!out[0].closed);
        assert!(close(out[0].pts[0], (8.0, 12.0)));
        assert!(close(out[0].pts[1], (10.6, 14.6)));
        assert_eq!(out[0].pts[2], (16.0, 9.0));
    }

    #[test]
    fn closed_subpaths_drop_duplicate_endpoint_and_mark_closed() {
        // Shield：Z 之前最后一段弧的终点就是起点；闭合折线不应残留重复末点。
        let shield = glyph(Icon::Shield);
        assert_eq!(shield.strokes.len(), 2);
        let body = &shield.strokes[0];
        assert!(body.closed);
        assert!(close(body.pts[0], (12.0, 22.0)));
        assert!(close(*body.pts.last().unwrap(), (12.0, 22.0)) == false);
        assert!(body.pts.len() >= 20, "盾牌轮廓应包含平滑采样的贝塞尔曲线");

        // Inbox：盒体闭合、托盘开口不闭合。
        let inbox = glyph(Icon::Inbox);
        assert_eq!(inbox.strokes.len(), 2);
        assert!(inbox.strokes[0].closed);
        assert_eq!(inbox.strokes[0].pts, vec![(4.0, 4.0), (20.0, 4.0), (20.0, 20.0), (4.0, 20.0)]);
        assert!(!inbox.strokes[1].closed);
        assert_eq!(
            inbox.strokes[1].pts,
            vec![(4.0, 13.0), (8.0, 13.0), (10.0, 16.0), (14.0, 16.0), (16.0, 13.0), (20.0, 13.0)]
        );
    }

    #[test]
    fn refresh_big_arc_is_dense_correct_direction_and_pinned_to_endpoints() {
        let g = glyph(Icon::Refresh);
        assert_eq!(g.strokes.len(), 2);
        let arc = &g.strokes[0];
        assert!(!arc.closed);
        assert!(arc.pts.len() >= 25, "315° 大弧至少 28 段: {}", arc.pts.len());
        assert_eq!(arc.pts[0], (21.0, 12.0));
        assert_eq!(*arc.pts.last().unwrap(), (18.36, 5.64));
        // sweep=1, large=1：大弧绕过底部、左侧、顶部，而不是走右上角小弧。
        let min_x = arc.pts.iter().fold(f32::MAX, |m, p| m.min(p.0)).min(arc.pts[0].0);
        let max_y = arc.pts.iter().fold(f32::MIN, |m, p| m.max(p.1));
        let min_y = arc.pts.iter().fold(f32::MAX, |m, p| m.min(p.1));
        assert!(min_x < 3.05, "弧应经过左侧 (3,12)，实际 min_x={min_x}");
        assert!(max_y > 20.95, "弧应经过底部 (12,21)，实际 max_y={max_y}");
        assert!(min_y < 3.05, "弧应经过顶部 (12,3)，实际 min_y={min_y}");
        // 所有采样点几乎都在以 (12,12) 为圆心、半径 9 的圆上（端点 2.64/6.36 是设计稿取整值）。
        for &(x, y) in &arc.pts {
            let d = ((x - 12.0).hypot(y - 12.0) - 9.0).abs();
            assert!(d < 0.05, "点 ({x},{y}) 偏离半径 9 的圆 {d}");
        }
        // 相邻采样点间距足够小（约 1.77 单位/段）。
        let max_gap = arc
            .pts
            .windows(2)
            .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
            .fold(0.0, f32::max);
        assert!(max_gap < 2.0, "弧采样过稀: max_gap={max_gap}");
        // 右上角箭头保持不变。
        assert_eq!(g.strokes[1].pts, vec![(21.0, 3.0), (21.0, 9.0), (15.0, 9.0)]);
    }

    #[test]
    fn history_arc_uses_sweep_zero_and_large_arc() {
        let g = glyph(Icon::History);
        assert_eq!(g.strokes.len(), 3);
        let arc = &g.strokes[0];
        assert_eq!(arc.pts[0], (3.0, 12.0));
        // 弧的终点 (6,5.3) 之后还有一段绝对直线 "L3 8"。
        assert!(arc.pts.iter().any(|&p| close(p, (6.0, 5.3))));
        assert!(close(*arc.pts.last().unwrap(), (3.0, 8.0)));
        let max_y = arc.pts.iter().fold(f32::MIN, |m, p| m.max(p.1));
        let min_x = arc.pts.iter().fold(f32::MAX, |m, p| m.min(p.0));
        assert!(max_y > 20.95, "sweep=0 大弧应绕过底部，实际 max_y={max_y}");
        assert!(min_x < 3.05);
        // 第二条 path 分成两个子路径：指针底座与指针折线。
        assert_eq!(g.strokes[1].pts, vec![(3.0, 3.0), (3.0, 8.0), (8.0, 8.0)]);
        assert_eq!(g.strokes[2].pts, vec![(12.0, 7.0), (12.0, 12.0), (15.0, 14.0)]);
    }

    #[test]
    fn lock_and_undo_half_circles_bulge_the_right_way() {
        let lock = glyph(Icon::Lock);
        assert_eq!(lock.strokes.len(), 2);
        assert_eq!(lock.circles.len(), 0);
        let shackle = &lock.strokes[1];
        assert!(close(shackle.pts[0], (7.0, 11.0)));
        let min_y = shackle.pts.iter().fold(f32::MAX, |m, p| m.min(p.1));
        let max_y = shackle.pts.iter().fold(f32::MIN, |m, p| m.max(p.1));
        assert!((min_y - 2.0).abs() < 0.02, "锁梁应上拱到 y=2，实际 min_y={min_y}");
        assert!(max_y <= 11.0001, "锁梁不应向下凸出: max_y={max_y}");
        assert!(close(*shackle.pts.last().unwrap(), (17.0, 11.0)));

        let undo = glyph(Icon::Undo);
        assert_eq!(undo.strokes.len(), 2);
        let hook = &undo.strokes[1];
        assert!(close(hook.pts[0], (4.0, 9.0)));
        let max_x = hook.pts.iter().fold(f32::MIN, |m, p| m.max(p.0));
        assert!((max_x - 20.0).abs() < 0.02, "回退钩应凸到 x=20，实际 max_x={max_x}");
        // "H11" 是绝对横线：末点 (11,20)。
        assert!(close(*hook.pts.last().unwrap(), (11.0, 20.0)));
        let max_y = hook.pts.iter().fold(f32::MIN, |m, p| m.max(p.1));
        assert!(max_y <= 20.001);
        // 回退箭头的折线。
        assert_eq!(undo.strokes[0].pts, vec![(9.0, 14.0), (4.0, 9.0), (9.0, 4.0)]);
    }

    #[test]
    fn shield_smooth_curve_reflects_previous_control_point() {
        let g = glyph(Icon::Shield);
        let body = &g.strokes[0];
        // 轮廓经过尖角顶点 (12,2)、(4,5)、(4,12)、(12,22)、(20,12)、(20,5)：顶部在 y=2，左侧到 x=4，右侧到 x=20。
        let min_y = body.pts.iter().fold(f32::MAX, |m, p| m.min(p.1));
        assert!((min_y - 2.0).abs() < 0.05, "盾牌顶部应在 y=2，实际 {min_y}");
        assert!(body.pts.iter().any(|&p| close(p, (12.0, 2.0))));
        assert!(body.pts.iter().any(|&p| close(p, (12.0, 22.0))));
        let min_x = body.pts.iter().fold(f32::MAX, |m, p| m.min(p.0));
        let max_x = body.pts.iter().fold(f32::MIN, |m, p| m.max(p.0));
        assert!((min_x - 4.0).abs() < 0.05, "盾牌左侧应在 x=4，实际 {min_x}");
        assert!((max_x - 20.0).abs() < 0.05, "盾牌右侧应在 x=20，实际 {max_x}");
        // 轮廓上的尖角顶点保持为精确直线交点。
        assert!(body.pts.iter().any(|&p| close(p, (20.0, 5.0))));
        assert!(body.pts.iter().any(|&p| close(p, (4.0, 5.0))));
        assert!(body.pts.iter().any(|&p| close(p, (4.0, 12.0))));
        // 对勾使用相对 m 开头的独立 path。
        assert_eq!(g.strokes[1].pts, vec![(9.0, 12.0), (11.0, 14.0), (15.0, 10.0)]);
    }

    #[test]
    fn circles_rects_and_filled_knobs_match_sprite() {
        let cc = glyph(Icon::CheckCircle);
        assert_eq!(cc.circles, vec![(12.0, 12.0, 9.0)]);
        assert_eq!(cc.strokes[0].pts, vec![(8.0, 12.0), (10.6, 14.6), (16.0, 9.0)]);

        let info = glyph(Icon::Info);
        assert_eq!(info.circles, vec![(12.0, 12.0, 9.0)]);
        assert_eq!(info.strokes.len(), 2);
        assert!(dot_center(&info.strokes[1]).is_some());

        let key = glyph(Icon::Key);
        assert_eq!(key.circles, vec![(7.5, 15.5, 4.5)]);
        assert_eq!(key.strokes.len(), 2);
        assert_eq!(key.strokes[0].pts, vec![(10.7, 12.3), (19.5, 3.5)]);
        assert_eq!(key.strokes[1].pts, vec![(15.0, 8.0), (18.0, 11.0), (21.0, 8.0), (18.0, 5.0)]);

        // Copy / Lock 的圆角矩形：闭合、四角在几何边界上、每角至少 8 段采样。
        let copy = glyph(Icon::Copy);
        assert!(copy.strokes[0].closed);
        let rr = &copy.strokes[0].pts;
        assert!(rr.len() >= 4 + 4 * CORNER_SEGMENTS - 1);
        let xs = rr.iter().map(|p| p.0).fold((f32::MAX, f32::MIN), |a, b| (a.0.min(b), a.1.max(b)));
        let ys = rr.iter().map(|p| p.1).fold((f32::MAX, f32::MIN), |a, b| (a.0.min(b), a.1.max(b)));
        assert!(close((xs.0, ys.0), (9.0, 9.0)));
        assert!(close((xs.1, ys.1), (22.0, 22.0)));
        assert!(!close(*rr.last().unwrap(), rr[0]));
        // 圆角：右上角顶点 (22,9) 不在路径上（那里被半径 2 的圆角削掉），而圆角端点 (20,9) 在。
        assert!(!rr.iter().any(|&p| close(p, (22.0, 9.0))));
        assert!(rr.iter().any(|&p| close(p, (20.0, 9.0))));
        assert!(rr.iter().any(|&p| close(p, (22.0, 11.0))));
        // 圆角上的采样点到圆角圆心 (20,11) 距离 ≈ 2。
        for &p in rr.iter().filter(|p| p.0 > 20.0 && p.1 < 11.0) {
            let d = (p.0 - 20.0).hypot(p.1 - 11.0);
            assert!((d - 2.0).abs() < 0.01, "({},{}) 距离圆角圆心 {d}", p.0, p.1);
        }
        assert!(copy.strokes[1].pts.len() > 20, "复制图标的后片含三段圆弧与直线");

        let lock = glyph(Icon::Lock);
        let xs = lock.strokes[0].pts.iter().map(|p| p.0).fold((f32::MAX, f32::MIN), |a, b| (a.0.min(b), a.1.max(b)));
        let ys = lock.strokes[0].pts.iter().map(|p| p.1).fold((f32::MAX, f32::MIN), |a, b| (a.0.min(b), a.1.max(b)));
        assert!(close((xs.0, ys.0), (3.0, 11.0)));
        assert!(close((xs.1, ys.1), (21.0, 22.0)));

        // Sliders（品牌标记）：三条横线 + 三个实心滑块（r=2.2）。
        let sliders = glyph(Icon::Sliders);
        assert_eq!(sliders.strokes.len(), 3);
        assert_eq!(sliders.strokes[0].pts, vec![(4.0, 7.0), (20.0, 7.0)]);
        assert_eq!(sliders.strokes[1].pts, vec![(4.0, 12.0), (20.0, 12.0)]);
        assert_eq!(sliders.strokes[2].pts, vec![(4.0, 17.0), (20.0, 17.0)]);
        assert_eq!(sliders.dots, vec![(9.0, 7.0, 2.2), (15.0, 12.0, 2.2), (10.0, 17.0, 2.2)]);
        assert!(sliders.circles.is_empty());
    }

    #[test]
    fn all_sampled_points_stay_inside_the_viewbox_and_paths_stay_small() {
        for &icon in ALL_ICONS.iter().chain([Icon::Spinner].iter()) {
            let g = glyph(icon);
            for sub in &g.strokes {
                assert!(sub.pts.len() >= 2, "{icon:?} 子路径点数不足");
                assert!(sub.pts.len() <= MAX_STROKE_PTS, "{icon:?} 子路径超过栈缓冲容量");
                for &(x, y) in &sub.pts {
                    assert!(x.is_finite() && y.is_finite(), "{icon:?} 出现非有限坐标");
                    assert!((-0.01..=24.01).contains(&x), "{icon:?} 点 x={x} 越出 viewBox");
                    assert!((-0.01..=24.01).contains(&y), "{icon:?} 点 y={y} 越出 viewBox");
                }
            }
            for &(cx, cy, r) in g.circles.iter().chain(g.dots.iter()) {
                assert!(cx.is_finite() && cy.is_finite() && r.is_finite() && r > 0.0);
            }
        }
    }

    #[test]
    fn expected_primitive_counts_per_icon() {
        // (开放/闭合折线子路径数, 描边圆数, 实心滑块数)
        let expected: [(Icon, usize, usize, usize); 26] = [
            (Icon::Refresh, 2, 0, 0),
            (Icon::Plus, 2, 0, 0),
            (Icon::Pencil, 2, 0, 0),
            (Icon::Trash, 5, 0, 0),
            (Icon::Check, 1, 0, 0),
            (Icon::CheckCircle, 1, 1, 0),
            (Icon::Shield, 2, 0, 0),
            (Icon::History, 3, 0, 0),
            (Icon::Key, 2, 1, 0),
            (Icon::Alert, 3, 0, 0),
            (Icon::Info, 2, 1, 0),
            (Icon::X, 2, 0, 0),
            (Icon::Copy, 2, 0, 0),
            (Icon::ArrowRight, 2, 0, 0),
            (Icon::Undo, 2, 0, 0),
            (Icon::Lock, 2, 0, 0),
            (Icon::Cloud, 3, 0, 0),
            (Icon::ChevronDown, 1, 0, 0),
            (Icon::Inbox, 2, 0, 0),
            (Icon::ArrowUp, 2, 0, 0),
            (Icon::Sliders, 3, 0, 3),
            (Icon::Spinner, 1, 0, 0),
            (Icon::Settings, 8, 2, 0),
            (Icon::Tools, 3, 0, 0),
            (Icon::Export, 3, 0, 0),
            (Icon::Import, 3, 0, 0),
        ];
        for (icon, strokes, circles, dots) in expected {
            let g = glyph(icon);
            assert_eq!((g.strokes.len(), g.circles.len(), g.dots.len()), (strokes, circles, dots), "{icon:?}");
        }
    }

    #[test]
    fn zero_length_line_segments_become_round_caps_not_invisible_lines() {
        let color = 0xFF201914;
        let dot_rect = Rect::new(0.0, 0.0, 48.0, 48.0);
        let ops = render(Icon::Info, dot_rect, color, 2.0);
        // 48px 图标：s=2，线宽=4，圆点半径=2，位置 (12,8)→(24,16)。
        assert!(ops.contains(&Op::FillCircle { cx: 24.0, cy: 16.0, r: 2.0, color }));
        assert!(ops.contains(&Op::StrokeCircle { cx: 24.0, cy: 24.0, r: 18.0, color, width: 4.0 }));
        let lines = polylines(&ops);
        assert_eq!(lines.len(), 1, "圆点不应作为 polyline 发出");
        assert_eq!(lines[0].0, vec![(24.0, 32.0), (24.0, 24.0)]);

        let ops = render(Icon::Alert, dot_rect, color, 2.0);
        let filled: Vec<_> = ops
            .iter()
            .filter_map(|op| match op {
                Op::FillCircle { cx, cy, r, .. } => Some((*cx, *cy, *r)),
                _ => None,
            })
            .collect();
        assert_eq!(filled.len(), 1, "Alert 的感叹号圆点应被填充绘制");
        assert!(close((filled[0].0, filled[0].1), (24.0, 34.0)));
        // 三角形轮廓闭合；竖线开放。
        let lines = polylines(&ops);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].1 && !lines[1].1);
    }

    #[test]
    fn transform_is_uniformly_scaled_centered_and_carries_stroke_width() {
        let color = 0xFFFFFDF8;
        // 非正方形：48×24 中取 24×24 的图标并水平居中 → 缩放 s=1，ox=12。
        let ops = render(Icon::Check, Rect::new(0.0, 0.0, 48.0, 24.0), color, 1.8);
        match &ops[0] {
            Op::Polyline { pts, width, color: got, closed } => {
                assert_eq!(*got, color);
                assert!((*width - 1.8).abs() < 1e-5);
                assert!(!closed);
                assert_eq!(pts[0], (32.0, 6.0));
                assert_eq!(pts[1], (21.0, 17.0));
                assert_eq!(pts[2], (16.0, 12.0));
            }
            other => panic!("unexpected {other:?}"),
        }

        // 16px，位置 (10,20)，DPI 相关由 Canvas 自己处理：s=16/24，线宽 2*16/24。
        let ops = render(Icon::X, Rect::new(10.0, 20.0, 16.0, 16.0), color, 2.0);
        let (frame, stroke) = prepare(Rect::new(10.0, 20.0, 16.0, 16.0), 2.0).unwrap();
        let expected_width = frame.len(stroke);
        assert!((expected_width - 2.0 * 16.0 / 24.0).abs() < 1e-5);
        match &ops[0] {
            Op::Polyline { pts, width, .. } => {
                assert!((*width - expected_width).abs() < 1e-5);
                assert!(close(pts[0], (10.0 + 18.0 * 16.0 / 24.0, 20.0 + 6.0 * 16.0 / 24.0)));
            }
            other => panic!("unexpected {other:?}"),
        }

        // 圆半径与实心点半径同样随 rect 缩放；线宽独立乘以 min(w,h)/24。
        let ops = render(Icon::Sliders, Rect::new(100.0, 50.0, 48.0, 48.0), color, 1.9);
        let (frame, stroke) = prepare(Rect::new(100.0, 50.0, 48.0, 48.0), 1.9).unwrap();
        let expected_stroke = frame.len(stroke);
        let knob = ops
            .iter()
            .find_map(|op| match op {
                Op::FillCircle { cx, cy, r, .. } => Some((*cx, *cy, *r)),
                _ => None,
            })
            .expect("slider knob");
        assert!(close((knob.0, knob.1), (118.0, 64.0)));
        assert!((knob.2 - 4.4).abs() < 1e-4);
        let lines = polylines(&ops);
        assert!(lines.iter().all(|(_, closed)| !closed));
        for op in &ops {
            if let Op::Polyline { width, .. } = op {
                assert!((*width - expected_stroke).abs() < 1e-4);
            }
        }

        let ops = render(Icon::Info, Rect::new(4.0, 8.0, 48.0, 48.0), color, 2.0);
        assert!(ops.contains(&Op::StrokeCircle { cx: 28.0, cy: 32.0, r: 18.0, color, width: 4.0 }));
    }

    #[test]
    fn degenerate_inputs_emit_nothing() {
        for rect in [
            Rect::new(0.0, 0.0, 0.0, 16.0),
            Rect::new(0.0, 0.0, 16.0, 0.0),
            Rect::new(0.0, 0.0, -8.0, 16.0),
            Rect::new(f32::NAN, 0.0, 16.0, 16.0),
            Rect::new(0.0, 0.0, f32::INFINITY, 16.0),
        ] {
            assert!(prepare(rect, 2.0).is_none(), "{rect:?}");
        }
    }

    #[test]
    fn non_positive_or_non_finite_stroke_falls_back_to_default() {
        let (_, stroke) = prepare(Rect::new(0.0, 0.0, 24.0, 24.0), 0.0).unwrap();
        assert_eq!(stroke, DEFAULT_STROKE);
        let (_, stroke) = prepare(Rect::new(0.0, 0.0, 24.0, 24.0), -1.0).unwrap();
        assert_eq!(stroke, DEFAULT_STROKE);
        let (_, stroke) = prepare(Rect::new(0.0, 0.0, 24.0, 24.0), f32::NAN).unwrap();
        assert_eq!(stroke, DEFAULT_STROKE);
        let (_, stroke) = prepare(Rect::new(0.0, 0.0, 24.0, 24.0), 1.8).unwrap();
        assert_eq!(stroke, 1.8);
    }

    #[test]
    fn spinner_is_a_270_degree_gapped_ring_starting_at_top() {
        let g = glyph(Icon::Spinner);
        let arc = &g.strokes[0];
        assert!(!arc.closed);
        assert!(arc.pts.len() >= 25, "270° 弧至少 24 段: {}", arc.pts.len());
        assert!(close(arc.pts[0], (12.0, 3.0)), "起点在正上方: {:?}", arc.pts[0]);
        assert!(close(*arc.pts.last().unwrap(), (3.0, 12.0)));
        let mut saw_right = false;
        let mut saw_bottom = false;
        for &(x, y) in &arc.pts {
            let d = (x - 12.0).hypot(y - 12.0);
            assert!((d - 9.0).abs() < 1e-3, "spinner 点 ({x},{y}) 偏离半径 9: {d}");
            if x > 20.99 {
                saw_right = true;
            }
            if y > 20.99 {
                saw_bottom = true;
            }
        }
        assert!(saw_right && saw_bottom, "弧应顺时针经过右侧和底部，缺口留在左上");
        // 缺口所在象限不应出现采样点。
        assert!(!arc.pts.iter().any(|&(x, y)| x < 11.5 && y < 11.5));
    }

    #[test]
    fn arc_sampling_handles_degenerate_and_rotated_ellipses() {
        // 端点重合：不绘制。
        assert!(arc_points((5.0, 5.0), 3.0, 3.0, 0.0, false, true, (5.0, 5.0)).is_empty());
        // 半径为 0：退化为直线。
        assert_eq!(arc_points((1.0, 2.0), 0.0, 4.0, 0.0, false, true, (6.0, 8.0)), vec![(1.0, 2.0), (6.0, 8.0)]);
        // 半径不足以连接两端点：按比例放大到半圆（rx=ry=5，端点距离 20）。
        let pts = arc_points((0.0, 0.0), 1.0, 1.0, 0.0, false, true, (20.0, 0.0));
        assert_eq!(pts.first(), Some(&(0.0, 0.0)));
        assert_eq!(pts.last(), Some(&(20.0, 0.0)));
        for &(x, y) in &pts {
            let d = (x - 10.0).hypot(y);
            assert!((d - 10.0).abs() < 0.02, "放大后的半圆半径应为 10，点 ({x},{y}) 给出 {d}");
        }
        // SVG 屏幕坐标（y 向下）里 sweep=1 是顺时针：从 (0,0) 到 (20,0) 经过上半圆（y 为负）。
        let (min_y, max_y) = pts.iter().fold((f32::MAX, f32::MIN), |a, p| (a.0.min(p.1), a.1.max(p.1)));
        assert!((min_y + 10.0).abs() < 0.02, "sweep=1 从 (0,0) 到 (20,0) 经过上半圆，min_y={min_y}");
        assert!(max_y.abs() < 0.02);
        // 旋转 90° 的椭圆（rx=6、ry=12 足以连接两端点，无需自动放大）：rx 轴转为垂直、ry 轴转为水平。
        let pts = arc_points((12.0, 2.0), 6.0, 12.0, 90.0, false, true, (20.0, 12.0));
        assert_eq!(pts.first(), Some(&(12.0, 2.0)));
        assert_eq!(pts.last(), Some(&(20.0, 12.0)));
        assert!(pts.len() >= 9);
        for &(x, y) in &pts {
            // 按 SVG F.6.5 端点参数化算出的中心约 (11.087, 7.983)；世界坐标里水平半轴 = ry = 12、垂直半轴 = rx = 6。
            let v = ((x - 11.087) / 12.0).powi(2) + ((y - 7.983) / 6.0).powi(2);
            assert!((v - 1.0).abs() < 0.02, "旋转椭圆上的点 ({x},{y}) 给出 {v}");
        }
    }

    #[test]
    fn cubic_sampling_matches_endpoints_and_midpoint() {
        let p0 = (0.0, 0.0);
        let c1 = (0.0, 10.0);
        let c2 = (10.0, 10.0);
        let p3 = (10.0, 0.0);
        assert!(close(cubic_at(p0, c1, c2, p3, 0.0), p0));
        assert!(close(cubic_at(p0, c1, c2, p3, 1.0), p3));
        let mid = cubic_at(p0, c1, c2, p3, 0.5);
        assert!(close(mid, (5.0, 7.5)));
        let mut out = Vec::new();
        flatten_path("M0 0C0 10 10 10 10 0S20 -10 20 0", &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].pts.len(), 1 + 2 * CUBIC_SEGMENTS);
        assert_eq!(out[0].pts[0], (0.0, 0.0));
        assert_eq!(*out[0].pts.last().unwrap(), (20.0, 0.0));
        // pts[0] 为起点，之后每段曲线追加 CUBIC_SEGMENTS 个点，所以 pts[8]/pts[16]/pts[24] 是两段的中点与连接点。
        // S 的反射控制点围绕连接点 (10,0)：第一段 c2=(10,10) → 第二段 c1=(10,-10)，第二段中点为 (15,-7.5)。
        assert!(close(out[0].pts[CUBIC_SEGMENTS / 2], (5.0, 7.5)));
        assert!(close(out[0].pts[CUBIC_SEGMENTS], (10.0, 0.0)));
        assert!(close(out[0].pts[CUBIC_SEGMENTS + CUBIC_SEGMENTS / 2], (15.0, -7.5)));
    }

    #[test]
    fn lexer_parses_compact_numbers_flags_and_implicit_repeats() {
        let mut out = Vec::new();
        flatten_path("M1.5.5 2.5.5", &mut out); // "1.5" 后紧跟 ".5"：第二对隐式 lineto
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].pts, vec![(1.5, 0.5), (2.5, 0.5)]);

        let mut out = Vec::new();
        flatten_path("M0 0a4 4 0 11-8 0z", &mut out); // 压缩写法 flags="11"
        assert_eq!(out.len(), 1);
        assert!(out[0].closed);
        let xs = out[0].pts.iter().map(|p| p.0).fold((f32::MAX, f32::MIN), |a, b| (a.0.min(b), a.1.max(b)));
        assert!(close(xs, (-8.0, 0.0)), "半圆从 (0,0) 到 (-8,0): {xs:?}");
        // sweep=1、圆心 (-4,0)：0° → 180° 经过 y=+4。
        let max_y = out[0].pts.iter().fold(f32::MIN, |m, p| m.max(p.1));
        assert!((max_y - 4.0).abs() < 0.02, "半圆最高点应为 y=4，实际 {max_y}");
        // z 闭合时末点 (-8,0) 不等于起点 (0,0)，两端都保留并按 closed 交给 polyline。
        assert!(out[0].closed);
        assert!(close(out[0].pts[0], (0.0, 0.0)));
    }

    /// 真实离屏画布 smoke test：依赖 `paint::Canvas` 的实现；paint.rs 尚为骨架时会 panic。
    #[test]
    fn real_canvas_draws_every_icon_without_panicking() {
        let mut canvas = Canvas::new(800, 600, 1.0);
        canvas.clear(0xFFFBF6EE);
        let color = 0xFF201914;
        let mut i = 0.0f32;
        for &icon in ALL_ICONS.iter() {
            for &size in &[12.0f32, 16.0, 20.0, 24.0, 32.0, 48.0] {
                let x = 8.0 + (i % 8.0) * 92.0;
                let y = 8.0 + (i / 8.0) * 84.0;
                draw(&mut canvas, icon, Rect::new(x, y, size, size), color, 1.9);
                // 非正方形 rect：应等比居中，线宽按 min(w, h)/24 缩放。
                draw(&mut canvas, icon, Rect::new(x + 1.0, y + 2.0, size + 4.0, size - 3.0), 0x809B5B32, 2.0);
                i += 1.0;
            }
            // 动画帧：旋转角度覆盖 0..360 的若干步。
            for step in 0..8 {
                draw_spinner(
                    &mut canvas,
                    Rect::new(700.0, 24.0 + step as f32 * 28.0, 20.0, 20.0),
                    color,
                    2.0,
                    step as f32 * 45.0,
                );
            }
            // 退化的 rect / stroke 不应 panic。
            draw(&mut canvas, icon, Rect::new(0.0, 0.0, 0.0, 0.0), color, 2.0);
            draw(&mut canvas, icon, Rect::new(f32::NAN, 0.0, 16.0, 16.0), color, 2.0);
            draw(&mut canvas, icon, Rect::new(0.0, 0.0, 16.0, 16.0), color, 0.0);
        }
        canvas.fill_rect(Rect::new(0.0, 560.0, 800.0, 40.0), 0xFFFFFFFF);
    }
}
