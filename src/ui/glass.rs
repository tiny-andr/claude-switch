//! 玻璃外壳：无系统边框窗口的圆角、抗锯齿玻璃亮沿、柔和外投影与自绘霜面底图。
//!
//! # 为什么自绘
//!
//! Windows 11 的 DWM 背景材质（Mica / Acrylic）以及 `SetWindowCompositionAttribute` 的模糊
//! 都要求窗口保留 DWM 管理的系统框架；本程序把窗口改成 `WS_POPUP` 自绘标题条之后，那些
//! 材质只会合成一块灰底，既不透桌面也会留下直角边。因此外观完全由这里负责：
//!
//! 1. **霜面底图**（[`Frost`]）：启动时抓一张桌面快照，按 [`SNAP_CELL`] 物理像素一格降采样、
//!    做三轮盒式模糊（等效高斯 σ≈55px），再按 [`FROST_MIX`] 混入奶油色。窗口每帧把当前
//!    屏幕位置对应的霜面像素贴进画布当背景，所以移动/缩放窗口时透出的模糊底图跟着屏幕坐标走。
//! 2. **玻璃外壳**（[`Glass`]）：一个由主窗口拥有的分层弹窗（`WS_EX_LAYERED | WS_EX_TRANSPARENT
//!    | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`，owner 为主窗口），用 `UpdateLayeredWindow` 画在
//!    主窗口外侧 `margin` 像素宽的环里：圆角矩形 SDF 的逐像素抗锯齿外沿、向内 `rim` 像素的
//!    玻璃亮边、向外 `margin` 像素的柔和投影。
//! 3. **圆角裁剪**：主窗口自己用 `SetWindowRgn` 裁成内缩 `rim` 像素的圆角矩形。系统区域只能
//!    给出 GDI 硬边，所以把硬边放在霜面颜色连续的位置（圆角边缘再向内 `rim` 像素），真正
//!    的锯齿过渡全部交给分层窗口的预乘 alpha 合成。
//! 4. **最大化**：去掉窗口区域并隐藏外壳层，让内容方形铺满工作区（`WM_GETMINMAXINFO` 负责
//!    把最大化矩形限制在显示器工作区，不遮住任务栏）；还原时重新裁切并显示外壳。
//!
//! 纯计算部分（[`rounded_rect_sdf`]、[`paint_halo_pixels`]、[`Frost::render`]、[`metrics_for`]）
//! 不接触 Win32，单元测试可以直接调用。

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

use super::paint::Canvas;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT, SIZE};
use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE,
    DWMWA_NCRENDERING_POLICY, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, CreateRoundRectRgn, DeleteDC, DeleteObject, GetDC,
    ReleaseDC, SelectObject, SetWindowRgn, AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO,
    BITMAPINFOHEADER, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, RGBQUAD, SRCCOPY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetSystemMetrics, GetWindowRect, IsIconic,
    IsWindowVisible, IsZoomed, LoadCursorW, RegisterClassExW, SetWindowPos, ShowWindow,
    UpdateLayeredWindow, IDC_ARROW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE,
    ULW_ALPHA, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};

/// 玻璃外壳窗口的类名（每个进程只注册一次）。
const HALO_CLASS: &str = "ClaudeSwitchGlassHalo";

/// 霜面底图的奶油色目标（RGB）。与主题 `BG = #FBF6EE` 一致。
const FROST_TINT: [f32; 3] = [251.0, 246.0, 238.0];
/// 模糊底图与奶油色的混合比例：0 = 完全透出模糊桌面，1 = 纯奶油色。
/// 0.90：与参考图一致的浅色磨砂——底图只留下桌面冷暖的轻微起伏；即使背后是深色窗口，
/// 标题条仍是通透的浅暖白（约 RGB 226/221/214），不会变成一整块压暗界面的脏灰。
pub const FROST_MIX: f32 = 0.90;
/// 桌面色降采样格边长（物理像素）。它同时决定模糊格网的粒度。
const SNAP_CELL: i32 = 10;
/// 三轮盒式模糊的半径（格）。5 格 ≈ 50px 盒宽，三轮后的等效高斯标准差约 5.5 格 ≈ 55px。
const SNAP_BLUR_RADIUS: usize = 5;

/// 外壳（亮沿、投影、圆角）随有效缩放换算出来的物理像素参数。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// 主窗口外侧留出的物理像素环宽（容纳投影）。
    pub margin: i32,
    /// 玻璃外轮廓的圆角半径（物理像素）。
    pub radius: i32,
    /// 主窗口相对玻璃外轮廓内缩的物理像素；这一段由 [`Glass`] 画成玻璃亮沿。
    pub rim: i32,
    /// 投影衰减尺度（物理像素）。
    pub sigma: f32,
    /// 投影峰值 alpha（0..1）。
    pub shadow: f32,
    /// 投影可见外延（物理像素）；`margin = ceil(extend) + 2`。
    pub extend: f32,
}

/// 由有效缩放（物理像素 / 逻辑像素）计算外壳参数。
///
/// 逻辑值：圆角 18、亮沿 2、投影 σ=8（3σ 外延 + 2px 余量）。
pub fn metrics_for(scale: f32) -> Metrics {
    let s = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let sigma = 8.0 * s;
    let extend = sigma * 3.0;
    Metrics {
        margin: extend.ceil() as i32 + 2,
        radius: (18.0 * s).round().max(8.0) as i32,
        rim: (2.0 * s).round().max(2.0) as i32,
        sigma,
        shadow: 0.30,
        extend,
    }
}

/// 圆角矩形的有符号距离：`< 0` 在内部，`> 0` 在外部，单位物理像素。
/// 坐标 `(px, py)` 以矩形左上角为原点。`r` 会被夹到 `[0, min(w,h)/2]`。
pub fn rounded_rect_sdf(px: f32, py: f32, w: f32, h: f32, r: f32) -> f32 {
    if w <= 0.0 || h <= 0.0 {
        return f32::MAX;
    }
    let r = r.clamp(0.0, 0.5 * w.min(h));
    let hx = w * 0.5 - r;
    let hy = h * 0.5 - r;
    let dx = (px - w * 0.5).abs() - hx;
    let dy = (py - h * 0.5).abs() - hy;
    if dx > 0.0 && dy > 0.0 {
        (dx * dx + dy * dy).sqrt() - r
    } else {
        dx.max(dy) - r
    }
}

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

// ---------------------------------------------------------------------------
// 霜面底图
// ---------------------------------------------------------------------------

/// 桌面快照：整块虚拟桌面降采样成小格网，每个格点保存模糊后的 RGB（0..255 浮点）。
#[derive(Clone, Debug)]
pub struct DesktopSnap {
    origin_x: i32,
    origin_y: i32,
    cell: f32,
    gw: usize,
    gh: usize,
    rgb: Vec<[f32; 3]>,
}

impl DesktopSnap {
    /// 由现成的格点数据构造（测试用；生产路径是 [`snapshot_desktop`]）。
    pub fn from_grid(origin_x: i32, origin_y: i32, cell: f32, gw: usize, gh: usize, rgb: Vec<[f32; 3]>) -> Self {
        Self { origin_x, origin_y, cell, gw, gh, rgb }
    }

    /// 双线性采样屏幕坐标 `(sx, sy)` 处的模糊颜色。
    fn sample(&self, sx: f32, sy: f32) -> [f32; 3] {
        if self.gw == 0 || self.gh == 0 {
            return FROST_TINT;
        }
        let gx = ((sx - self.origin_x as f32) / self.cell - 0.5)
            .clamp(0.0, (self.gw - 1) as f32);
        let gy = ((sy - self.origin_y as f32) / self.cell - 0.5)
            .clamp(0.0, (self.gh - 1) as f32);
        let x0 = gx.floor() as usize;
        let y0 = gy.floor() as usize;
        let x1 = (x0 + 1).min(self.gw - 1);
        let y1 = (y0 + 1).min(self.gh - 1);
        let fx = gx - x0 as f32;
        let fy = gy - y0 as f32;
        let p = |x: usize, y: usize| self.rgb[y * self.gw + x];
        let (a, b, c, d) = (p(x0, y0), p(x1, y0), p(x0, y1), p(x1, y1));
        let mut out = [0.0f32; 3];
        for ch in 0..3 {
            let top = a[ch] + (b[ch] - a[ch]) * fx;
            let bot = c[ch] + (d[ch] - c[ch]) * fx;
            out[ch] = top + (bot - top) * fy;
        }
        out
    }
}

/// 对格点 RGB 做一轮可分离盒式模糊（水平 + 垂直，边界夹取）。
fn box_blur(rgb: &mut [[f32; 3]], gw: usize, gh: usize, r: usize) {
    if gw == 0 || gh == 0 || r == 0 {
        return;
    }
    let win = (2 * r + 1) as f32;
    let mut tmp = vec![[0.0f32; 3]; gw * gh];
    for y in 0..gh {
        for x in 0..gw {
            let mut s = [0.0f32; 3];
            for k in 0..(2 * r + 1) {
                let xx = (x as isize + k as isize - r as isize).clamp(0, gw as isize - 1) as usize;
                let p = rgb[y * gw + xx];
                s[0] += p[0];
                s[1] += p[1];
                s[2] += p[2];
            }
            tmp[y * gw + x] = [s[0] / win, s[1] / win, s[2] / win];
        }
    }
    for y in 0..gh {
        for x in 0..gw {
            let mut s = [0.0f32; 3];
            for k in 0..(2 * r + 1) {
                let yy = (y as isize + k as isize - r as isize).clamp(0, gh as isize - 1) as usize;
                let p = tmp[yy * gw + x];
                s[0] += p[0];
                s[1] += p[1];
                s[2] += p[2];
            }
            rgb[y * gw + x] = [s[0] / win, s[1] / win, s[2] / win];
        }
    }
}

/// 抓取当前桌面（全部显示器）并生成重度模糊的色块格网。
///
/// 失败（无桌面访问权限、CreateDIBSection 失败等）返回 `None`，调用方回退到
/// [`Frost::fallback`]。该函数只在启动时和首次显示窗口时调用一次。
pub fn snapshot_desktop() -> Option<DesktopSnap> {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if vw <= 0 || vh <= 0 {
            return None;
        }
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return None;
        }
        let mem = CreateCompatibleDC(screen);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: vw,
                biHeight: -vh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [RGBQUAD { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbReserved: 0 }],
        };
        let mut bits: *mut c_void = null_mut();
        let bmp = CreateDIBSection(mem, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let ok = !bmp.is_null() && !bits.is_null();
        let old = if ok { SelectObject(mem, bmp) } else { null_mut() };
        let blt = ok && BitBlt(mem, 0, 0, vw, vh, screen, 0, 0, SRCCOPY) != 0;
        let mut snap = None;
        if blt {
            let cell = SNAP_CELL;
            let gw = ((vw + cell - 1) / cell) as usize;
            let gh = ((vh + cell - 1) / cell) as usize;
            let mut rgb = vec![[0.0f32; 3]; gw * gh];
            let src = bits as *const u32;
            for gy in 0..gh {
                for gx in 0..gw {
                    let mut sum = [0u32; 3];
                    let mut n = 0u32;
                    let y0 = gy as i32 * cell;
                    let y1 = (y0 + cell).min(vh);
                    let x0 = gx as i32 * cell;
                    let x1 = (x0 + cell).min(vw);
                    let mut y = y0;
                    while y < y1 {
                        let mut x = x0;
                        while x < x1 {
                            let v = *src.add((y * vw + x) as usize);
                            sum[0] += (v >> 16) & 0xFF;
                            sum[1] += (v >> 8) & 0xFF;
                            sum[2] += v & 0xFF;
                            n += 1;
                            x += 2;
                        }
                        y += 2;
                    }
                    let inv = if n > 0 { 1.0 / n as f32 } else { 0.0 };
                    rgb[gy * gw + gx] = [sum[0] as f32 * inv, sum[1] as f32 * inv, sum[2] as f32 * inv];
                }
            }
            for _ in 0..3 {
                box_blur(&mut rgb, gw, gh, SNAP_BLUR_RADIUS);
            }
            snap = Some(DesktopSnap {
                origin_x: vx,
                origin_y: vy,
                cell: cell as f32,
                gw,
                gh,
                rgb,
            });
        }
        if !old.is_null() {
            SelectObject(mem, old);
        }
        if !bmp.is_null() {
            DeleteObject(bmp);
        }
        DeleteDC(mem);
        ReleaseDC(null_mut(), screen);
        snap
    }
}

/// 与 `Canvas` 的 DIB 行主序一致的 0xAARRGGBB 不透明霜面像素。
#[derive(Clone, Debug)]
pub struct Frost {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
}

impl Frost {
    /// 按屏幕矩形 `(left, top, width, height)` 采样桌面快照并混入奶油色。
    ///
    /// 双线性采样拆成可分离的两步：先对每个格点行做水平插值（gh × width），再逐输出行做
    /// 一次垂直插值（width × height）。奶油色混合是线性运算，预先混到每个格点上即可，
    /// 每个输出像素只剩 3 次乘加 + 取整，整窗（~230 万像素）渲染降到个位数毫秒。
    pub fn render(snap: &DesktopSnap, left: i32, top: i32, width: usize, height: usize) -> Frost {
        let mut pixels = vec![0xFF00_0000u32; width * height];
        if width == 0 || height == 0 {
            return Frost { width, height, pixels };
        }
        if snap.gw == 0 || snap.gh == 0 {
            let r = (FROST_TINT[0] * FROST_MIX).round().clamp(0.0, 255.0) as u32;
            let g = (FROST_TINT[1] * FROST_MIX).round().clamp(0.0, 255.0) as u32;
            let b = (FROST_TINT[2] * FROST_MIX).round().clamp(0.0, 255.0) as u32;
            pixels.fill(0xFF00_0000 | (r << 16) | (g << 8) | b);
            return Frost { width, height, pixels };
        }
        let keep = 1.0 - FROST_MIX;
        let tr = FROST_TINT[0] * FROST_MIX;
        let tg = FROST_TINT[1] * FROST_MIX;
        let tb = FROST_TINT[2] * FROST_MIX;
        let gw = snap.gw;
        let gh = snap.gh;
        let max_x = (gw - 1) as f32;
        let max_y = (gh - 1) as f32;
        let inv_cell = 1.0 / snap.cell;
        let ox = snap.origin_x as f32;
        let oy = snap.origin_y as f32;

        // 1) 预混合奶油色：把格点色变成最终要插值的颜色（线性运算可交换）。
        let mut tinted = vec![[0.0f32; 3]; gw * gh];
        for (dst, src) in tinted.iter_mut().zip(snap.rgb.iter()) {
            dst[0] = src[0] * keep + tr;
            dst[1] = src[1] * keep + tg;
            dst[2] = src[2] * keep + tb;
        }

        // 2) 横向权重只算一次；对每个格点行生成水平插值结果。
        let mut x0s = vec![0usize; width];
        let mut x1s = vec![0usize; width];
        let mut fxs = vec![0.0f32; width];
        for x in 0..width {
            let sx = left as f32 + x as f32 + 0.5;
            let gx = ((sx - ox) * inv_cell - 0.5).clamp(0.0, max_x);
            let i0 = gx.floor() as usize;
            x0s[x] = i0;
            x1s[x] = (i0 + 1).min(gw - 1);
            fxs[x] = gx - i0 as f32;
        }
        let mut horiz = vec![[0.0f32; 3]; gh * width];
        for gy in 0..gh {
            let src = &tinted[gy * gw..gy * gw + gw];
            let out = &mut horiz[gy * width..gy * width + width];
            for x in 0..width {
                let a = src[x0s[x]];
                let b = src[x1s[x]];
                let fx = fxs[x];
                out[x] = [
                    a[0] + (b[0] - a[0]) * fx,
                    a[1] + (b[1] - a[1]) * fx,
                    a[2] + (b[2] - a[2]) * fx,
                ];
            }
        }

        // 3) 逐输出行做垂直插值并打包为 0xAARRGGBB。
        for y in 0..height {
            let sy = top as f32 + y as f32 + 0.5;
            let gy = ((sy - oy) * inv_cell - 0.5).clamp(0.0, max_y);
            let y0 = gy.floor() as usize;
            let y1 = (y0 + 1).min(gh - 1);
            let fy = gy - y0 as f32;
            let from_y0 = &horiz[y0 * width..];
            let a_row = &from_y0[..width];
            let b_row = &from_y0[(y1 - y0) * width..];
            let out_row = &mut pixels[y * width..y * width + width];
            for x in 0..width {
                let a = a_row[x];
                let b = b_row[x];
                let r = (a[0] + (b[0] - a[0]) * fy).round().clamp(0.0, 255.0) as u32;
                let g = (a[1] + (b[1] - a[1]) * fy).round().clamp(0.0, 255.0) as u32;
                let bb = (a[2] + (b[2] - a[2]) * fy).round().clamp(0.0, 255.0) as u32;
                out_row[x] = 0xFF00_0000 | (r << 16) | (g << 8) | bb;
            }
        }
        Frost { width, height, pixels }
    }

    /// 抓屏不可用时的程序化兜底：奶油色纵向渐变 + 左上略暖的柔光，保持不透明。
    pub fn fallback(width: usize, height: usize) -> Frost {
        let mut pixels = vec![0xFF00_0000u32; width * height];
        if width == 0 || height == 0 {
            return Frost { width, height, pixels };
        }
        let wf = width as f32;
        let hf = height as f32;
        for y in 0..height {
            let ty = y as f32 / (hf - 1.0).max(1.0);
            for x in 0..width {
                let tx = x as f32 / (wf - 1.0).max(1.0);
                // 以左上为暖色中心的径向权重。
                let d = ((tx * tx + ty * ty) * 0.5).sqrt();
                let glow = (1.0 - d).clamp(0.0, 1.0);
                let r = 248.0 + glow * 5.0 - ty * 3.0;
                let g = 243.0 + glow * 4.0 - ty * 5.0;
                let b = 233.0 + glow * 4.0 - ty * 6.0;
                let r = r.round().clamp(0.0, 255.0) as u32;
                let g = g.round().clamp(0.0, 255.0) as u32;
                let b = b.round().clamp(0.0, 255.0) as u32;
                pixels[y * width + x] = 0xFF00_0000 | (r << 16) | (g << 8) | b;
            }
        }
        Frost { width, height, pixels }
    }
}

// ---------------------------------------------------------------------------
// 玻璃外壳像素合成（纯函数）
// ---------------------------------------------------------------------------

/// 把「玻璃亮沿 + 抗锯齿外沿 + 柔和投影」写进预乘 BGRA 缓冲 `dst`。
///
/// * `w`、`h`：主窗口客户区物理尺寸；缓冲与霜面比它四周各大 `m.margin`。
/// * `frost`：同一坐标系的霜面底图，用来给玻璃沿与抗锯齿边取色（保证与窗口内霜面无缝）。
///
/// SDF 距离换算到玻璃外轮廓：`d = 0` 是外轮廓线，`d = -rim` 是主窗口区域边界。
/// 亮边亮度用 `t_rim = clamp(1 + d/rim)` 从轮廓处的 1 线性衰减到区域边界的 0，
/// 因此在主窗口硬裁剪的接缝处颜色与窗口内部霜面完全连续。
pub fn paint_halo_pixels(dst: &mut [u8], frost: &Frost, w: usize, h: usize, m: &Metrics) {
    let mi = m.margin as usize;
    let fw = w + 2 * mi;
    let fh = h + 2 * mi;
    if fw == 0 || fh == 0 {
        return;
    }
    if dst.len() < fw * fh * 4 || frost.pixels.len() < fw * fh {
        return;
    }
    dst.fill(0);
    const SHADOW: [f32; 3] = [38.0, 28.0, 20.0];
    const HILITE: [f32; 3] = [255.0, 253.0, 255.0];
    let wf = w as f32;
    let hf = h as f32;
    let r = (m.radius as f32).min(0.5 * wf).min(0.5 * hf);
    let rim = m.rim as f32;
    let sigma = m.sigma.max(0.5);
    let ext = m.extend.max(0.5);
    let margin = mi as f32;
    // 只有玻璃外轮廓向内 `rim + 2.5px` 以内、向外 `ext + 1px` 以内的环带会写入非零像素；
    // 内部整块保持透明（由主窗口覆盖）。逐行跳过内部：离上下边不足 band 的行整行处理，
    // 其余中间行只处理左右两条 band 宽的竖带。需要计算的像素从整窗 ~230 万降到 ~24 万。
    let band = (mi + m.rim.max(0) as usize + 3).min(fw.max(fh));
    let mut put = |x: usize, y: usize| {
        let px = x as f32 + 0.5 - margin;
        let py = y as f32 + 0.5 - margin;
        let d = rounded_rect_sdf(px, py, wf, hf, r);
        if d > ext + 1.0 || d < -rim - 2.5 {
            return;
        }
        // 投影：只在玻璃外侧，随距离高斯衰减。
        let sa = if d > 0.0 {
            let t = d / sigma;
            m.shadow * (-(t * t) * 0.85).exp()
        } else {
            0.0
        };
        // 抗锯齿覆盖：轮廓线外 0.5px 起衰减到 0。
        let cov = clamp01(0.5 - d);
        if cov <= 0.0 && sa <= 0.001 {
            return;
        }
        let t_rim = if d < 0.0 { clamp01(1.0 + d / rim.max(1.0)) } else { 0.0 };
        let rim_a = 0.48 * t_rim * cov;
        // 玻璃本体近乎不透明；最外沿略微更透，让投影/桌面隐约透出一点。
        let pa = (0.965 - 0.08 * t_rim) * cov;
        let fp = frost.pixels[y * fw + x];
        let fr = ((fp >> 16) & 0xFF) as f32;
        let fg = ((fp >> 8) & 0xFF) as f32;
        let fb = (fp & 0xFF) as f32;
        let cr = fr + (HILITE[0] - fr) * rim_a;
        let cg = fg + (HILITE[1] - fg) * rim_a;
        let cb = fb + (HILITE[2] - fb) * rim_a;
        let a = pa + (1.0 - pa) * sa;
        if a <= 0.0005 {
            return;
        }
        // 预乘：玻璃色 * pa + 投影色 * (1-pa) * sa。
        let rr = cr * pa + SHADOW[0] * (1.0 - pa) * sa;
        let gg = cg * pa + SHADOW[1] * (1.0 - pa) * sa;
        let bb = cb * pa + SHADOW[2] * (1.0 - pa) * sa;
        let i = (y * fw + x) * 4;
        dst[i] = bb.round().clamp(0.0, 255.0) as u8;
        dst[i + 1] = gg.round().clamp(0.0, 255.0) as u8;
        dst[i + 2] = rr.round().clamp(0.0, 255.0) as u8;
        dst[i + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
    };
    for y in 0..fh {
        if y < band || y + band >= fh {
            for x in 0..fw {
                put(x, y);
            }
        } else {
            let left_end = band.min(fw);
            for x in 0..left_end {
                put(x, y);
            }
            let right_start = fw.saturating_sub(band);
            if right_start > left_end {
                for x in right_start..fw {
                    put(x, y);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Win32：DWM 关原生外框、窗口区域、分层外壳窗口
// ---------------------------------------------------------------------------

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 主窗口没有系统非客户区：告诉 DWM 不要给 WS_POPUP 加原生圆角/边框颜色。
/// 圆角、亮沿、投影全部由 [`Glass`] 自绘，避免出现第二层外框或残留阴影。
pub fn disable_system_frame(hwnd: HWND) {
    unsafe {
        // 关闭 DWM 对非客户区的渲染：WS_THICKFRAME 自绘边框时系统仍可能画一层阴影/细边，
        // 与我们的圆角 + 自绘投影叠加会出现「多余边框」。关掉后由 Glass 全权负责。
        let ncrp: i32 = DWMNCRP_DISABLED;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_NCRENDERING_POLICY as u32,
            &ncrp as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
        let pref: i32 = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &pref as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
        let border: u32 = DWMWA_COLOR_NONE;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR as u32,
            &border as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
    }
}

/// 给主窗口设置与可见玻璃外轮廓重合的圆角区域；参数过小时回退为无区域。
///
/// 早期版本把主窗口区域向内缩 `rim` 像素，由 halo 补画那圈亮沿。那样鼠标落在可见
/// 玻璃边缘（亮沿）时实际点在窗口区域之外，鼠标消息直接穿透到桌面，缩放热区形同虚设。
/// 现在区域覆盖整个圆角玻璃外形，亮沿仍由上层 [`Glass`] 叠加。
unsafe fn apply_round_region(hwnd: HWND, width: i32, height: i32, m: &Metrics, redraw: bool) {
    let redraw = redraw as i32;
    if width <= 2 || height <= 2 {
        SetWindowRgn(hwnd, null_mut(), redraw);
        return;
    }
    let r = m.radius.min(width).min(height).max(1);
    let rgn = CreateRoundRectRgn(0, 0, width, height, 2 * r, 2 * r);
    if rgn.is_null() {
        SetWindowRgn(hwnd, null_mut(), redraw);
        return;
    }
    if SetWindowRgn(hwnd, rgn, redraw) == 0 {
        DeleteObject(rgn as HGDIOBJ);
    }
}

fn ensure_halo_class() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| unsafe {
        let hinst = GetModuleHandleW(null());
        let class = to_wide(HALO_CLASS);
        let mut wc: WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc.lpfnWndProc = Some(DefWindowProcW);
        wc.hInstance = hinst;
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        wc.lpszClassName = class.as_ptr();
        RegisterClassExW(&wc);
    });
}

/// 主窗口的玻璃外壳：分层阴影/亮沿窗口 + 霜面缓存 + 圆角区域管理。
pub struct Glass {
    halo: HWND,
    memdc: HDC,
    dib: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    bw: i32,
    bh: i32,
    visible: bool,
    metrics: Metrics,
    snap: Option<DesktopSnap>,
    frost: Option<Frost>,
    /// 霜面纹理锚定在窗口首次显示时的屏幕位置：移动窗口时纹理跟着窗口走，不重算、
    /// 不采样新屏幕位置（桌面快照是启动时的静态图，跟随采样只会在标题条里露出旧画面残影）。
    anchor: Option<(i32, i32)>,
    /// 最近一次成功生成的霜面尺寸（物理像素，不含外边距），用于判断能否直接复用。
    last_client: (i32, i32),
    /// 最近一次提交给 DWM 的外壳位置与尺寸 `(left, top, fw, fh)`。
    presented: Option<(i32, i32, i32, i32)>,
    /// 最近一次设置的窗口区域参数 `(w, h, radius, rim)`。
    region_key: (i32, i32, i32, i32),
    region_applied: bool,
    /// 系统正在执行交互式拖动/缩放循环（WM_ENTERSIZEMOVE .. WM_EXITSIZEMOVE）。
    interactive: bool,
}

impl Glass {
    /// 创建外壳窗口与桌面快照。必须在主窗口 `ShowWindow` 之前调用（owner 关系保证它始终
    /// 压在主窗口之上且不抢焦点、不进任务栏/Alt-Tab）。失败返回 `None`，程序退化为无外壳。
    pub unsafe fn new(main: HWND, scale: f32) -> Option<Glass> {
        ensure_halo_class();
        let hinst = GetModuleHandleW(null());
        let class = to_wide(HALO_CLASS);
        let halo = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class.as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            main,
            null_mut(),
            hinst,
            null(),
        );
        if halo.is_null() {
            return None;
        }
        Some(Glass {
            halo,
            memdc: null_mut(),
            dib: null_mut(),
            old: null_mut(),
            bits: null_mut(),
            bw: 0,
            bh: 0,
            visible: false,
            metrics: metrics_for(scale),
            snap: None,
            frost: None,
            anchor: None,
            last_client: (0, 0),
            presented: None,
            region_key: (0, 0, 0, 0),
            region_applied: false,
            interactive: false,
        })
    }

    pub fn halo_hwnd(&self) -> HWND {
        self.halo
    }

    /// 当前帧要贴进画布的霜面（物理尺寸 = 主窗口客户区物理尺寸，按 `(margin, margin)` 偏移取用）。
    pub fn frost(&self) -> Option<&Frost> {
        self.frost.as_ref()
    }

    /// 把霜面底图贴回主画布（画布物理尺寸必须等于主窗口客户区）。
    ///
    /// `rows = None` 贴满整个客户区；`Some(n)` 只贴顶部 n 个物理像素行——固定标题条画在
    /// 滚动内容与弹层遮罩之上，画标题前先用它把标题条区域的霜面重新盖回去。
    /// 没有霜面或尺寸对不上时返回 `false`（调用方回退到纯色背景）。
    pub fn blit_onto(&self, canvas: &mut Canvas, rows: Option<usize>) -> bool {
        let Some(frost) = self.frost.as_ref() else {
            return false;
        };
        let (cw, ch) = canvas.device_size();
        let m = self.metrics.margin as usize;
        if cw <= 0 || ch <= 0 {
            return false;
        }
        let (cw, ch) = (cw as usize, ch as usize);
        if frost.width < cw + 2 * m || frost.height < ch + 2 * m {
            return false;
        }
        let want = rows.unwrap_or(ch).min(ch);
        if want == 0 {
            return true;
        }
        canvas.blit_argb_rows(&frost.pixels, frost.width, frost.height, m, m, 0, want);
        true
    }

    /// 有效缩放变化（WM_DPICHANGED）时更新外壳参数；霜面/区域/位图在下次 `sync` 重建。
    pub fn set_scale(&mut self, scale: f32) {
        let m = metrics_for(scale);
        if m != self.metrics {
            self.metrics = m;
            self.frost = None;
            self.last_client = (0, 0);
            self.presented = None;
            self.region_key = (0, 0, 0, 0);
            self.region_applied = false;
        }
    }

    /// 标记系统是否正处于交互式移动/缩放循环。进入循环本身不区分移动还是缩放：
    /// 纯移动走廉价的表面平移路径；一旦循环中发生尺寸变化，就暂停重建大纹理，
    /// 等 `WM_EXITSIZEMOVE` 后再一次性生成最终尺寸（见 [`Glass::sync`]）。
    pub fn set_interactive(&mut self, interactive: bool) {
        self.interactive = interactive;
    }

    /// 主窗口移动/缩放/显示后同步外壳：设置圆角区域、按需重算霜面与亮沿位图、呈现并保持
    /// 在主窗口正上方。最大化或最小化时去掉区域并隐藏外壳。
    ///
    /// 高频路径（拖动中的 WM_MOVE）：尺寸没变 → 霜面、亮沿位图全部复用，只用
    /// `SetWindowPos` 把已有分层表面平移到新位置（不重新上传像素、不做逐像素 CPU 合成），
    /// 因此每帧开销接近一次普通窗口移动，不会出现外层亮沿/阴影追不上主窗口的拖影。
    /// 只有尺寸/缩放真正变化时才重算纹理并 `UpdateLayeredWindow`。
    pub unsafe fn sync(&mut self, main: HWND) {
        let mut rc: RECT = std::mem::zeroed();
        if GetWindowRect(main, &mut rc) == 0 {
            return;
        }
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        let zoomed = IsZoomed(main) != 0;
        let iconic = IsIconic(main) != 0;
        if zoomed || iconic || w < 16 || h < 16 {
            if self.visible {
                ShowWindow(self.halo, SW_HIDE);
                self.visible = false;
            }
            if zoomed && self.region_applied {
                // 先改记账再调用 Win32：SetWindowRgn 可能同步触发 WM_WINDOWPOSCHANGED，
                // 重入 sync 时不应再次设置区域。
                self.region_applied = false;
                self.region_key = (0, 0, 0, 0);
                SetWindowRgn(main, null_mut(), 1);
            }
            self.frost = None;
            self.last_client = (0, 0);
            self.presented = None;
            return;
        }
        let m = self.metrics;
        let fw = w + 2 * m.margin;
        let fh = h + 2 * m.margin;
        let left = rc.left - m.margin;
        let top = rc.top - m.margin;
        let size_changed = self.frost.is_none() || self.last_client != (w, h);
        if self.interactive && size_changed {
            // 交互式拖拽缩放中：不在每个鼠标事件上重算约 9MB 的霜面/亮沿纹理（那会让
            // 60Hz 的缩放输入排队），也**不逐帧 SetWindowRgn**。实测每一步改窗口区域都会让
            // DWM 重建主窗口表面：父窗口的 GDI 画布尚未提交时，原生 EDIT 子窗口已各自
            // 可见，于是短暂只剩一块奶油色输入框、其余区域透出后方窗口（用户看到的闪烁）。
            // 这里直接撤掉区域，整个拖拽期间保持原生方形可缩放窗口、每帧完整同步绘制；
            // 松手后的 WM_EXITSIZEMOVE 一次性恢复圆角区域、霜面与外壳投影。
            if self.region_applied {
                // 先记账再调用 Win32（可能同步重入 sync），redraw=false 不主动擦除。
                self.region_applied = false;
                self.region_key = (0, 0, 0, 0);
                SetWindowRgn(main, null_mut(), 0);
            }
            if self.visible {
                ShowWindow(self.halo, SW_HIDE);
                self.visible = false;
            }
            self.presented = None;
            return;
        }
        // 非交互式（启动、最大化/还原、松手恢复、程序化改尺寸）：设置与外形一致的圆角区域。
        // redraw=false：不使用系统擦除重绘，本次 sync 返回后由控制器 invalidate + 同步 WM_PAINT
        // 提交完整新帧，避免系统先擦成空白。
        let rkey = (w, h, self.metrics.radius, self.metrics.rim);
        if !self.region_applied || self.region_key != rkey {
            // 先记账再设置：SetWindowRgn 可能同步触发 WM_WINDOWPOSCHANGED → 重入 sync。
            self.region_key = rkey;
            self.region_applied = true;
            apply_round_region(main, w, h, &self.metrics, false);
        }
        if size_changed {
            if self.anchor.is_none() {
                self.anchor = Some((rc.left, rc.top));
            }
            if self.snap.is_none() {
                self.snap = snapshot_desktop();
            }
            let (ax, ay) = self.anchor.unwrap_or((rc.left, rc.top));
            let frost = match self.snap.as_ref() {
                Some(s) => Frost::render(s, ax, ay, fw as usize, fh as usize),
                None => Frost::fallback(fw as usize, fh as usize),
            };
            self.frost = Some(frost);
            self.last_client = (w, h);
            self.rebuild_halo(w as usize, h as usize);
        }
        let key = (left, top, fw, fh);
        if size_changed || self.presented.is_none() {
            // 首次呈现或尺寸变化：位置、尺寸、像素一起提交。
            let screen = GetDC(null_mut());
            if screen.is_null() {
                return;
            }
            let dst = POINT { x: left, y: top };
            let sz = SIZE { cx: fw, cy: fh };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let ok = UpdateLayeredWindow(self.halo, screen, &dst, &sz, self.memdc, &src, 0, &blend, ULW_ALPHA);
            ReleaseDC(null_mut(), screen);
            if ok == 0 {
                return;
            }
            self.presented = Some(key);
        } else if self.presented != Some(key) {
            // 仅位置变化：平移已有的分层表面，不重新上传位图。
            if SetWindowPos(self.halo, null_mut(), left, top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) == 0 {
                return;
            }
            self.presented = Some(key);
        }
        if !self.visible && IsWindowVisible(main) != 0 {
            // 主窗口真正可见之后再显示 owned 外壳，否则会被系统一并隐藏。
            ShowWindow(self.halo, SW_SHOWNOACTIVATE);
            self.visible = true;
        }
    }

    /// 重建亮沿/投影位图：尺寸不变时复用 DIB，只重写像素。
    unsafe fn rebuild_halo(&mut self, w: usize, h: usize) {
        let fw = w as i32 + 2 * self.metrics.margin;
        let fh = h as i32 + 2 * self.metrics.margin;
        if fw <= 0 || fh <= 0 {
            return;
        }
        if self.dib.is_null() || self.bw != fw || self.bh != fh {
            let screen = GetDC(null_mut());
            if screen.is_null() {
                return;
            }
            let mem = CreateCompatibleDC(screen);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: fw,
                    biHeight: -fh,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [RGBQUAD { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbReserved: 0 }],
            };
            let mut bits: *mut c_void = null_mut();
            let bmp = CreateDIBSection(mem, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            ReleaseDC(null_mut(), screen);
            if bmp.is_null() || bits.is_null() {
                if !bmp.is_null() {
                    DeleteObject(bmp);
                }
                DeleteDC(mem);
                return;
            }
            if !self.dib.is_null() {
                if !self.memdc.is_null() && !self.old.is_null() {
                    SelectObject(self.memdc, self.old);
                }
                DeleteObject(self.dib);
            }
            if !self.memdc.is_null() {
                DeleteDC(self.memdc);
            }
            let old = SelectObject(mem, bmp);
            self.memdc = mem;
            self.dib = bmp;
            self.old = old;
            self.bits = bits as *mut u8;
            self.bw = fw;
            self.bh = fh;
        }
        if self.bits.is_null() {
            return;
        }
        let Some(frost) = self.frost.as_ref() else {
            return;
        };
        let len = fw as usize * fh as usize * 4;
        let dst = std::slice::from_raw_parts_mut(self.bits, len);
        paint_halo_pixels(dst, frost, w, h, &self.metrics);
    }
}

impl Drop for Glass {
    fn drop(&mut self) {
        unsafe {
            if !self.dib.is_null() {
                if !self.memdc.is_null() && !self.old.is_null() {
                    SelectObject(self.memdc, self.old);
                }
                DeleteObject(self.dib);
            }
            if !self.memdc.is_null() {
                DeleteDC(self.memdc);
            }
            if !self.halo.is_null() {
                DestroyWindow(self.halo);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn flat_snap(rgb: [f32; 3]) -> DesktopSnap {
        DesktopSnap::from_grid(0, 0, 10.0, 4, 4, vec![rgb; 16])
    }

    #[test]
    fn sdf_is_negative_inside_and_zero_on_edge() {
        // 100×60 的圆角矩形，圆角半径 15。
        assert!(rounded_rect_sdf(50.0, 30.0, 100.0, 60.0, 15.0) < -20.0);
        // 上边中点恰在轮廓上：d = 0。
        assert!(rounded_rect_sdf(50.0, 0.0, 100.0, 60.0, 15.0).abs() < 1e-4);
        // 左上角圆弧外侧（直角顶点在圆角外）。
        let corner = rounded_rect_sdf(0.0, 0.0, 100.0, 60.0, 15.0);
        assert!(corner > 0.0, "圆角外的直角顶点必须为正 SDF，实际 {corner}");
        // 对称性：四角一致。
        let tr = rounded_rect_sdf(100.0, 0.0, 100.0, 60.0, 15.0);
        assert!((corner - tr).abs() < 1e-4);
        // 退化为直角矩形：边线上为 0，向外 1px 正好为 1。
        assert!(rounded_rect_sdf(50.0, 0.0, 100.0, 60.0, 0.0).abs() < 1e-4);
        assert!((rounded_rect_sdf(50.0, -1.0, 100.0, 60.0, 0.0) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn metrics_scale_linearly_and_stay_sane() {
        let m100 = metrics_for(1.0);
        let m125 = metrics_for(1.25);
        assert_eq!(m100.radius, 18);
        assert_eq!(m100.rim, 2);
        assert_eq!(m100.margin, (8.0 * 3.0f32).ceil() as i32 + 2);
        assert_eq!(m125.radius, 23);
        assert_eq!(m125.rim, 3);
        assert_eq!(m125.margin, (10.0 * 3.0f32).ceil() as i32 + 2);
        assert!(m125.margin > m100.margin);
        // 非法缩放回退到 1.0。
        assert_eq!(metrics_for(0.0), m100);
        assert_eq!(metrics_for(f32::NAN), m100);
    }

    #[test]
    fn frost_render_is_opaque_tinted_and_tracks_screen_position() {
        // 左半黑、右半白的格网：屏幕 x=0 黑，x=100 白；窗口越往右，霜面越亮。
        let mut rgb = Vec::new();
        for _y in 0..4 {
            for x in 0..4 {
                let v = if x < 2 { 0.0 } else { 255.0 };
                rgb.push([v, v, v]);
            }
        }
        let snap = DesktopSnap::from_grid(0, 0, 25.0, 4, 4, rgb);
        let dark = Frost::render(&snap, 0, 0, 16, 8);
        let bright = Frost::render(&snap, 80, 0, 16, 8);
        assert_eq!(dark.width, 16);
        assert_eq!(dark.pixels.len(), 16 * 8);
        for p in dark.pixels.iter().chain(bright.pixels.iter()) {
            assert_eq!(p >> 24, 0xFF, "霜面必须不透明");
        }
        let mean = |f: &Frost| f.pixels.iter().map(|p| (p & 0xFF) as u32).sum::<u32>() as f32 / f.pixels.len() as f32;
        let dm = mean(&dark);
        let bm = mean(&bright);
        assert!(dm > 205.0 && dm < 228.0, "黑底混 90% 奶油后应为通透的浅暖白，实际 {dm}");
        assert!(bm > dm + 20.0, "亮底应明显更亮：dark={dm} bright={bm}");
        // 纯黑底的精确值（蓝通道）：0*0.10 + 238*0.90 = 214.2 → 214。
        let b = dark.pixels[0] & 0xFF;
        assert_eq!(b, 214);
    }

    #[test]
    fn frost_fallback_is_opaque_and_light() {
        let f = Frost::fallback(24, 16);
        assert_eq!(f.pixels.len(), 384);
        for p in &f.pixels {
            assert_eq!(p >> 24, 0xFF);
            let (r, g, b) = ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF);
            assert!(r >= 235 && g >= 225 && b >= 210, "兜底应为浅奶油色，实际 ({r},{g},{b})");
        }
        // 空尺寸不 panic。
        let empty = Frost::fallback(0, 0);
        assert!(empty.pixels.is_empty());
    }

    fn halo_for(w: usize, h: usize, scale: f32) -> (Vec<u8>, Frost, Metrics) {
        let m = metrics_for(scale);
        let fw = w + 2 * m.margin as usize;
        let fh = h + 2 * m.margin as usize;
        let frost = Frost::render(&flat_snap([200.0, 190.0, 180.0]), 0, 0, fw, fh);
        let mut dst = vec![0u8; fw * fh * 4];
        paint_halo_pixels(&mut dst, &frost, w, h, &m);
        (dst, frost, m)
    }

    #[test]
    fn halo_pixels_are_clear_under_the_window_and_soft_outside() {
        let w = 240usize;
        let h = 160usize;
        let (dst, _frost, m) = halo_for(w, h, 1.0);
        let mi = m.margin as usize;
        let fw = w + 2 * mi;
        let px = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * fw + x) * 4;
            [dst[i], dst[i + 1], dst[i + 2], dst[i + 3]]
        };
        // 主窗口内部（被区域裁掉，外壳不必画）：全透明。
        assert_eq!(px(mi + w / 2, mi + h / 2)[3], 0);
        assert_eq!(px(mi + 40, mi + 40)[3], 0);
        // 远离物体的画布角落：完全透明（投影已衰减到 0）。
        assert_eq!(px(0, 0)[3], 0);
        // 上边中点外侧 2px（仍在 margin 内）：有半透明投影，且预乘 alpha 通道 > 色值。
        let sh = px(mi + w / 2, mi - 2);
        assert!(sh[3] > 0, "紧贴外轮廓外侧应有投影");
        assert!(sh[3] < 120, "投影应柔和（alpha<120），实际 {}", sh[3]);
        assert!(sh[2] >= sh[1] && sh[1] >= sh[0], "暖色投影 B<G<R：{sh:?}");
        // 上边中点内侧 1px（亮沿最亮处）：近乎不透明的浅亮色。
        let rim = px(mi + w / 2, mi + 1);
        assert!(rim[3] >= 220, "玻璃亮沿应几乎不透明，实际 {}", rim[3]);
        assert!(rim[0] >= 200 && rim[1] >= 200 && rim[2] >= 200, "亮沿应为浅色：{rim:?}");
        // 被圆角裁掉的窗口角落（距圆弧约 6.75px 之外）只允许有柔和的投影，
        // 不允许出现玻璃本体/亮沿（否则圆角处会露出一个方角）。
        let corner_a = px(mi, mi)[3];
        assert!(corner_a < 80, "圆角外角落只应有淡淡的投影，实际 alpha={corner_a}");
        assert!(px(mi, mi)[2] <= px(mi + w / 2, mi + 1)[2], "角落不应比亮沿更亮");
        // 对称：左边中点的投影与右边中点一致。
        let sl = px(mi - 2, mi + h / 2);
        let sr = px(mi + w + 1, mi + h / 2);
        assert!(sl[3] > 0 && (sl[3] as i32 - sr[3] as i32).abs() <= 2, "左右投影应近似对称：{sl:?} vs {sr:?}");
    }

    #[test]
    fn halo_edge_is_seamless_with_window_frost() {
        // 亮沿在 d=-rim 处衰减到 0：紧贴区域边界内侧的像素颜色 == 霜面颜色，alpha≈0.965。
        let (dst, frost, m) = halo_for(200, 120, 1.0);
        let mi = m.margin as usize;
        let fw = 200 + 2 * mi;
        let y = mi + 60;
        let x = mi + m.rim as usize; // d ≈ -rim
        let i = (y * fw + x) * 4;
        let fp = frost.pixels[y * fw + x];
        let fr = ((fp >> 16) & 0xFF) as f32;
        let fg = ((fp >> 8) & 0xFF) as f32;
        let fb = (fp & 0xFF) as f32;
        let a = dst[i + 3] as f32 / 255.0;
        // 预乘颜色反解回直通色应约等于霜面原色（差 ≤ 2，来自舍入）。
        let r = dst[i + 2] as f32 / a;
        let g = dst[i + 1] as f32 / a;
        let b = dst[i] as f32 / a;
        assert!((r - fr).abs() <= 2.5 && (g - fg).abs() <= 2.5 && (b - fb).abs() <= 2.5,
            "接缝处直通色 ({r},{g},{b}) 应与霜面 ({fr},{fg},{fb}) 连续");
        assert!(a > 0.90, "玻璃本体 alpha 应≈0.965，实际 {a}");
    }

    #[test]
    fn halo_handles_tiny_and_degenerate_sizes() {
        // 极小窗口：只要求不 panic、不越界。
        let (dst, _, m) = halo_for(4, 3, 1.0);
        assert_eq!(dst.len(), (4 + 2 * m.margin as usize) * (3 + 2 * m.margin as usize) * 4);
        // 过短的 dst 直接返回而不写入。
        let mut small = vec![7u8; 5];
        let frost = Frost::fallback(10, 10);
        paint_halo_pixels(&mut small, &frost, 4, 4, &m);
        assert_eq!(small, vec![7u8; 5]);
        // 不同缩放都能合成。
        let (dst125, _, _) = halo_for(300, 200, 1.25);
        assert!(dst125.iter().any(|&b| b != 0));
    }
}
