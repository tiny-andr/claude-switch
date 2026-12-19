//! 无系统边框窗口的玻璃几何纯计算：圆角 SDF、随缩放换算的物理像素参数，以及主窗口
//! 圆角裁剪区域的像素行段与多边形。
//!
//! 这里不依赖任何 Win32 API，所有函数都可以在任意平台直接做单元测试；界面层（`ui::glass`）
//! 只负责把 [`rounded_region_polygon`] 的整数顶点交给 GDI `CreatePolygonRgn`。

/// 外壳（亮沿、投影、圆角）随有效缩放换算出来的物理像素参数。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// 主窗口外侧留出的物理像素环宽（容纳投影）。
    pub margin: i32,
    /// 玻璃外轮廓的圆角半径（物理像素）。
    pub radius: i32,
    /// 主窗口相对玻璃外轮廓内缩的物理像素；这一段由 `Glass` 画成玻璃亮沿。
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

/// 主窗口圆角区域的一行像素：第 `y` 行保留列 `left..right`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionSpan {
    pub y: i32,
    pub left: i32,
    pub right: i32,
}

/// 像素方格 `(x, y)` 是否完整落在玻璃外轮廓内（四个角 SDF 都不为正）。
///
/// 玻璃外轮廓由 [`rounded_rect_sdf`] 描述；只有整格都在轮廓内的像素才交给主窗口绘制。
/// 这样轮廓边缘 `coverage < 1` 的抗锯齿像素全部留给上层分层外壳（`Glass`）按预乘 alpha
/// 合成，主窗口的不透明霜面不会探出圆角，也不会在 AA 像素下透出把边缘变硬。
fn pixel_fully_inside(x: i32, y: i32, w: f32, h: f32, r: f32) -> bool {
    // 浮点舍入容差远小于 1 物理像素；轮廓边界上的像素角（直边处 SDF=0）必须保留。
    const EPS: f32 = 1e-3;
    let (xf, yf) = (x as f32, y as f32);
    rounded_rect_sdf(xf, yf, w, h, r) <= EPS
        && rounded_rect_sdf(xf + 1.0, yf, w, h, r) <= EPS
        && rounded_rect_sdf(xf, yf + 1.0, w, h, r) <= EPS
        && rounded_rect_sdf(xf + 1.0, yf + 1.0, w, h, r) <= EPS
}

/// 计算主窗口圆角裁剪区域应保留的像素行段。
///
/// 早期把 `CreateRoundRectRgn(0,0,w,h,2r,2r)` 直接当作区域：GDI 的硬边光栅化与外壳 SDF
/// 抗锯齿在圆角处不一致，被保留的像素方格最多探出轮廓约 0.6px，且主窗口不透明霜面会从
/// `alpha < 1` 的轮廓像素下透出，四角呈现白色尖刺。这里改为逐像素内缩：只有整个像素方格
/// 都在轮廓内才保留，圆角弧段因此比 SDF 轮廓向内约 1 物理像素（死区 < 1px，缩放热区仍
/// 覆盖可见边缘）；直边最外一行/列像素的方格边恰好落在轮廓线上，四角 SDF=0，所以直边
/// 仍被完整覆盖，缩放热区与以前一致。
///
/// 返回 `None` 表示窗口过小/退化（存在完全没有可保留像素的行），调用方应回退为无区域。
pub fn rounded_region_spans(width: i32, height: i32, m: &Metrics) -> Option<Vec<RegionSpan>> {
    if width <= 2 || height <= 2 {
        return None;
    }
    let w = width as f32;
    let h = height as f32;
    let r = (m.radius as f32).clamp(0.0, 0.5 * w.min(h));
    let mut spans = Vec::with_capacity(height as usize);
    for y in 0..height {
        // 行两端像素都安全时整行必然安全（圆角矩形是凸集，安全方格集合也凸）。
        let left_full = pixel_fully_inside(0, y, w, h, r);
        if left_full && pixel_fully_inside(width - 1, y, w, h, r) {
            spans.push(RegionSpan { y, left: 0, right: width });
            continue;
        }
        let left = if left_full {
            0
        } else {
            (0..width).find(|&x| pixel_fully_inside(x, y, w, h, r))?
        };
        let right = (left..width)
            .rev()
            .find(|&x| pixel_fully_inside(x, y, w, h, r))?
            + 1;
        // 凸集腐蚀后同一行内的安全像素必然连续；角部行再校验一次，异常时保守回退。
        if !(left..right).all(|x| pixel_fully_inside(x, y, w, h, r)) {
            return None;
        }
        spans.push(RegionSpan { y, left, right });
    }
    Some(spans)
}

fn push_point(pts: &mut Vec<(i32, i32)>, p: (i32, i32)) {
    if pts.last() != Some(&p) {
        pts.push(p);
    }
}

/// 把连续行的行段转成整数顶点多边形（屏幕坐标，y 向下，顺/逆时针均可）。
///
/// 多边形只含水平/垂直边，且顶点都在整数像素网格线上，不经过任何像素中心；因此 GDI
/// `CreatePolygonRgn` 按像素中心填充时恰好选中行段覆盖的像素，结果完全确定，不依赖 GDI
/// 对圆弧区域的近似光栅化规则。
pub fn spans_to_polygon(spans: &[RegionSpan]) -> Vec<(i32, i32)> {
    if spans.is_empty() {
        return Vec::new();
    }
    let first = spans[0];
    let last = spans[spans.len() - 1];
    let mut pts: Vec<(i32, i32)> = Vec::with_capacity(spans.len() * 2 + 4);
    // 顶边：第一行左端 → 右端。
    push_point(&mut pts, (first.left, first.y));
    push_point(&mut pts, (first.right, first.y));
    // 右边界自上而下：每行先竖边再水平台阶到下一行的右端。
    for s in spans {
        push_point(&mut pts, (s.right, s.y));
        push_point(&mut pts, (s.right, s.y + 1));
    }
    // 底边：末行右端 → 左端。
    push_point(&mut pts, (last.left, last.y + 1));
    // 左边界自下而上。
    for s in spans.iter().rev() {
        push_point(&mut pts, (s.left, s.y + 1));
        push_point(&mut pts, (s.left, s.y));
    }
    // 末点与首点重合时去掉（多边形隐式闭合）。
    if pts.len() > 1 && pts.first() == pts.last() {
        pts.pop();
    }
    pts
}

/// 主窗口圆角裁剪区域的整数多边形顶点（纯计算）。
///
/// 直接交给 GDI `CreatePolygonRgn`（`ALTERNATE` 填充）。返回 `None` 时调用方应清空区域。
pub fn rounded_region_polygon(width: i32, height: i32, m: &Metrics) -> Option<Vec<(i32, i32)>> {
    let spans = rounded_region_spans(width, height, m)?;
    let poly = spans_to_polygon(&spans);
    if poly.len() < 3 {
        None
    } else {
        Some(poly)
    }
}

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

/// 把「玻璃亮沿 + 抗锯齿外沿 + 柔和投影」写进预乘 BGRA 缓冲 `dst`（纯计算）。
///
/// * `w`、`h`：主窗口客户区物理尺寸；缓冲比它四周各大 `m.margin`。
/// * `dst`：`(w + 2*margin) × (h + 2*margin)` 的预乘 BGRA 字节缓冲（4 字节/像素）。
/// * `frost_at(x, y)`：返回同一坐标系下霜面底图在缓冲像素 `(x, y)` 处的 RGB（0..255）。
///
/// SDF 距离换算到玻璃外轮廓：`d = 0` 是外轮廓线，`d = -rim` 是亮沿衰减终点。
/// 亮边亮度用 `t_rim = clamp(1 + d/rim)` 从轮廓处的 1 线性衰减到 `d = -rim` 的 0，
/// 因此在主窗口硬裁剪的接缝处颜色与窗口内部霜面完全连续。
pub fn paint_halo_rgba<F>(dst: &mut [u8], w: usize, h: usize, m: &Metrics, frost_at: F)
where
    F: Fn(usize, usize) -> [f32; 3],
{
    let mi = m.margin as usize;
    let fw = w + 2 * mi;
    let fh = h + 2 * mi;
    if fw == 0 || fh == 0 {
        return;
    }
    if dst.len() < fw * fh * 4 {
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
    // 其余中间行只处理左右两条 band 宽的竖带。圆角弧在窗口角部可延伸到距两边约 r 的位置，
    // 因此 band 必须覆盖 `r + rim + 3`，否则 45° 附近的亮沿、抗锯齿与投影会被整块跳过，
    // 在四角留下能看到背后桌面的透明缺口。
    let band = (mi + r.ceil() as usize + m.rim.max(0) as usize + 3).min(fw.max(fh));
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
        // 轮廓内的玻璃本体完全不透明，只有抗锯齿覆盖率 `cov` 让轮廓像素按面积透出背景。
        // 主窗口区域在圆角弧段逐像素内缩约 1px，这段环带只能由外壳层单独绘制；若这里保留
        // 半透明，露出的桌面会把亮沿环带衬成比直边更亮的白色楔形。霜面颜色与主窗口一致，
        // 因此不透明外壳叠在主窗口上也不会产生接缝。
        let pa = cov;
        let fp = frost_at(x, y);
        let (fr, fg, fb) = (fp[0], fp[1], fp[2]);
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

#[cfg(test)]
mod tests {
    use super::*;

    const SCALES: [f32; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];

    fn span_contains(spans: &[RegionSpan], x: i32, y: i32) -> bool {
        spans
            .get(y as usize)
            .is_some_and(|s| s.y == y && x >= s.left && x < s.right)
    }

    /// 奇偶规则点在多边形内测试；多边形边界不经过像素中心，无边界歧义。
    fn poly_contains(pts: &[(i32, i32)], px: f32, py: f32) -> bool {
        let mut inside = false;
        for i in 0..pts.len() {
            let (x1, y1) = pts[i];
            let (x2, y2) = pts[(i + 1) % pts.len()];
            let (x1, y1, x2, y2) = (x1 as f32, y1 as f32, x2 as f32, y2 as f32);
            if (y1 > py) != (y2 > py) {
                let x = x1 + (py - y1) * (x2 - x1) / (y2 - y1);
                if px < x {
                    inside = !inside;
                }
            }
        }
        inside
    }

    /// 轮廓线上采样点（上下左右直边中点 + 四个 1/4 圆弧），用 SDF≈0 校验。
    fn silhouette_points(w: f32, h: f32, r: f32) -> Vec<(f32, f32)> {
        let mut pts = Vec::new();
        // 四边中点。
        pts.extend([(w * 0.5, 0.0), (w * 0.5, h), (0.0, h * 0.5), (w, h * 0.5)]);
        // 四个圆角的圆弧：圆心在 (r,r)、(w-r,r)、(r,h-r)、(w-r,h-r)。
        let steps = 96;
        let centers = [
            (r, r, std::f32::consts::PI, 1.5 * std::f32::consts::PI),
            (w - r, r, 1.5 * std::f32::consts::PI, 2.0 * std::f32::consts::PI),
            (w - r, h - r, 0.0, 0.5 * std::f32::consts::PI),
            (r, h - r, 0.5 * std::f32::consts::PI, std::f32::consts::PI),
        ];
        for (cx, cy, a0, a1) in centers {
            for i in 0..=steps {
                let a = a0 + (a1 - a0) * i as f32 / steps as f32;
                pts.push((cx + r * a.cos(), cy + r * a.sin()));
            }
        }
        // 直边上也补采几个点（不含端点即可，端点已由圆弧覆盖）。
        for i in 1..8 {
            let t = i as f32 / 8.0;
            pts.push((r + (w - 2.0 * r) * t, 0.0));
            pts.push((r + (w - 2.0 * r) * t, h));
            pts.push((0.0, r + (h - 2.0 * r) * t));
            pts.push((w, r + (h - 2.0 * r) * t));
        }
        pts
    }

    /// 轮廓上一点到区域（保留像素方格并集）的最短距离，像素方格为 `[x,x+1]×[y,y+1]`。
    fn distance_to_region(spans: &[RegionSpan], width: i32, px: f32, py: f32) -> f32 {
        let h = spans.len() as i32;
        let mut best = f32::MAX;
        let xa = (px.floor() as i32 - 4).max(0);
        let xb = (px.ceil() as i32 + 4).min(width);
        let ya = (py.floor() as i32 - 4).max(0);
        let yb = (py.ceil() as i32 + 4).min(h);
        for y in ya..yb {
            for x in xa..xb {
                if !span_contains(spans, x, y) {
                    continue;
                }
                let dx = if px < x as f32 {
                    x as f32 - px
                } else if px > x as f32 + 1.0 {
                    px - (x as f32 + 1.0)
                } else {
                    0.0
                };
                let dy = if py < y as f32 {
                    y as f32 - py
                } else if py > y as f32 + 1.0 {
                    py - (y as f32 + 1.0)
                } else {
                    0.0
                };
                best = best.min((dx * dx + dy * dy).sqrt());
            }
        }
        best
    }

    #[test]
    fn kept_pixels_are_fully_inside_silhouette_at_all_scales() {
        for scale in SCALES {
            let m = metrics_for(scale);
            for (w, h) in [(320, 240), (401, 257)] {
                let spans = rounded_region_spans(w, h, &m).expect("正常尺寸应能生成区域");
                assert_eq!(spans.len(), h as usize);
                let r = (m.radius as f32).clamp(0.0, 0.5 * w.min(h) as f32);
                for (yi, s) in spans.iter().enumerate() {
                    assert_eq!(s.y as usize, yi);
                    assert!(s.left < s.right, "每行至少保留一个像素：{s:?}");
                    for x in s.left..s.right {
                        // 四个角都必须在 SDF 轮廓内（无 AA 外探）；中心点覆盖率必须为 1。
                        for (cx, cy) in [
                            (x as f32, s.y as f32),
                            (x as f32 + 1.0, s.y as f32),
                            (x as f32, s.y as f32 + 1.0),
                            (x as f32 + 1.0, s.y as f32 + 1.0),
                        ] {
                            let d = rounded_rect_sdf(cx, cy, w as f32, h as f32, r);
                            assert!(
                                d <= 1e-3,
                                "scale={scale} {w}x{h} 像素 ({x},{}) 的角 ({cx},{cy}) 超出轮廓 d={d}",
                                s.y
                            );
                        }
                        let dc = rounded_rect_sdf(x as f32 + 0.5, s.y as f32 + 0.5, w as f32, h as f32, r);
                        assert!(
                            dc <= -0.5 + 1e-3,
                            "保留像素应具有完整覆盖率（d_center<=-0.5）：scale={scale} 像素 ({x},{}) d={dc}",
                            s.y
                        );
                    }
                }
                // 直边仍完整保留：中间直边行整行保留，顶/底直边段的最外一行像素保留。
                let ri = m.radius.min(w).min(h).max(1);
                if h > 2 * ri {
                    for y in ri..h - ri {
                        let s = &spans[y as usize];
                        assert_eq!(
                            (s.left, s.right),
                            (0, w),
                            "直边行未完整保留：scale={scale} y={y} {s:?}"
                        );
                    }
                }
                if w > 2 * ri {
                    for x in ri..w - ri {
                        assert!(span_contains(&spans, x, 0), "顶边直边像素 ({x},0) 被裁掉");
                        assert!(span_contains(&spans, x, h - 1), "底边直边像素 ({x},{}) 被裁掉", h - 1);
                    }
                }
            }
        }
    }

    #[test]
    fn region_polygon_matches_spans_and_is_integer_grid_outline() {
        for scale in SCALES {
            let m = metrics_for(scale);
            let (w, h) = (160, 120);
            let spans = rounded_region_spans(w, h, &m).unwrap();
            let poly = rounded_region_polygon(w, h, &m).unwrap();
            assert!(poly.len() >= 4, "多边形至少需要 4 个顶点");
            // 顶点全在整数网格上、无相邻重复点。
            for i in 0..poly.len() {
                let (x, y) = poly[i];
                assert!(x >= 0 && x <= w && y >= 0 && y <= h, "顶点越界：({x},{y})");
                assert_ne!(poly[i], poly[(i + 1) % poly.len()], "存在相邻重复顶点");
                let (nx, ny) = poly[(i + 1) % poly.len()];
                assert!(x == nx || y == ny, "多边形只应包含水平/垂直边：({x},{y})->({nx},{ny})");
            }
            // 多边形按像素中心填充的结果必须与行段逐像素一致。
            let mut kept_by_poly = 0usize;
            let mut kept_by_spans = 0usize;
            for y in 0..h {
                for x in 0..w {
                    let in_poly = poly_contains(&poly, x as f32 + 0.5, y as f32 + 0.5);
                    let in_span = span_contains(&spans, x, y);
                    assert_eq!(
                        in_poly, in_span,
                        "scale={scale} 像素 ({x},{y}) 多边形={in_poly} 行段={in_span}"
                    );
                    if in_span {
                        kept_by_spans += 1;
                    }
                    if in_poly {
                        kept_by_poly += 1;
                    }
                }
            }
            assert_eq!(kept_by_poly, kept_by_spans);
        }
    }

    #[test]
    fn region_follows_silhouette_within_two_physical_pixels() {
        for scale in SCALES {
            let m = metrics_for(scale);
            for (w, h) in [(320, 240), (401, 257), (800, 600)] {
                let spans = rounded_region_spans(w, h, &m).unwrap();
                let r = (m.radius as f32).clamp(0.0, 0.5 * w.min(h) as f32);
                let mut max_gap = 0.0f32;
                for (px, py) in silhouette_points(w as f32, h as f32, r) {
                    // 采样点应在轮廓附近（防止采样公式本身跑偏）。
                    let d = rounded_rect_sdf(px, py, w as f32, h as f32, r);
                    assert!(d.abs() < 1e-3, "轮廓采样点 SDF={d}");
                    max_gap = max_gap.max(distance_to_region(&spans, w, px, py));
                }
                assert!(
                    max_gap <= 1.5,
                    "scale={scale} {w}x{h} 轮廓到区域的死区 {max_gap:.3}px 过大"
                );
            }
        }
    }

    const HALO_SCALES: [f32; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];
    /// 深色桌面快照混入 90% 奶油后的霜面 RGB，与真实窗口内深色背景时的颜色一致。
    const HALO_FROST: [f32; 3] = [226.0, 221.0, 214.0];

    fn halo_layer(w: usize, h: usize, scale: f32, frost: [f32; 3]) -> (Vec<u8>, Metrics, usize) {
        let m = metrics_for(scale);
        let mi = m.margin as usize;
        let fw = w + 2 * mi;
        let fh = h + 2 * mi;
        let mut dst = vec![0u8; fw * fh * 4];
        paint_halo_rgba(&mut dst, w, h, &m, |_, _| frost);
        (dst, m, fw)
    }

    /// 读缓冲像素，返回 `[R, G, B, A]`（预乘）。
    fn halo_px(dst: &[u8], fw: usize, x: usize, y: usize) -> [u8; 4] {
        let i = (y * fw + x) * 4;
        [dst[i + 2], dst[i + 1], dst[i], dst[i + 3]]
    }

    #[test]
    fn halo_corner_ring_and_fringe_have_no_skipped_pixels_at_all_scales() {
        let (w, h) = (320usize, 240usize);
        for scale in HALO_SCALES {
            let (dst, m, fw) = halo_layer(w, h, scale, HALO_FROST);
            let mi = m.margin as usize;
            let r = (m.radius as f32).min(0.5 * w as f32).min(0.5 * h as f32);
            let rim = m.rim as f32;
            for y in 0..h + 2 * mi {
                for x in 0..fw {
                    let px = x as f32 + 0.5 - mi as f32;
                    let py = y as f32 + 0.5 - mi as f32;
                    let d = rounded_rect_sdf(px, py, w as f32, h as f32, r);
                    let a = halo_px(&dst, fw, x, y)[3];
                    if d >= -rim - 2.5 && d <= -0.5 {
                        assert!(
                            a >= 250,
                            "scale={scale} ({px:.1},{py:.1}) d={d:.3} 轮廓内玻璃本体应不透明，实际 alpha={a}"
                        );
                    } else if d > 0.0 && d <= 0.5 {
                        assert!(a > 0, "scale={scale} ({px:.1},{py:.1}) d={d:.3} 抗锯齿像素被跳过");
                        assert!(
                            a as f32 <= 0.65 * 255.0 + 2.0,
                            "scale={scale} ({px:.1},{py:.1}) 轮廓外像素覆盖率过高 alpha={a}"
                        );
                    } else if d > -rim - 2.5 && d <= 0.0 {
                        assert!(
                            a > 0,
                            "scale={scale} ({px:.1},{py:.1}) d={d:.3} 的亮沿像素被跳过（alpha=0）"
                        );
                    } else if d > 0.5 && d <= m.sigma {
                        assert!(
                            a >= 5,
                            "scale={scale} ({px:.1},{py:.1}) d={d:.3} 的投影被跳过 alpha={a}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn corner_ring_is_opaque_and_not_brighter_than_straight_edge_rim() {
        let (w, h) = (400usize, 300usize);
        for scale in HALO_SCALES {
            let (dst, m, fw) = halo_layer(w, h, scale, HALO_FROST);
            let mi = m.margin as usize;
            let r = (m.radius as f32).min(0.5 * w as f32).min(0.5 * h as f32);
            let rim = m.rim as f32;
            // 直边亮沿基准：顶边中点 y=0 行（d=-0.5）是整圈亮沿最亮的位置。
            let straight = halo_px(&dst, fw, w / 2 + mi, mi);
            assert_eq!(straight[3], 255, "scale={scale} 直边亮沿应完全不透明: {straight:?}");
            let straight_max = straight[0].max(straight[1]).max(straight[2]) as f32;
            let unasc = |p: [u8; 4]| -> [f32; 3] {
                let a = p[3] as f32 / 255.0;
                [p[0] as f32 / a, p[1] as f32 / a, p[2] as f32 / a]
            };
            let ref_u = unasc(straight);
            let mut corner_px = 0usize;
            for y in 0..h + 2 * mi {
                for x in 0..fw {
                    let px = x as f32 + 0.5 - mi as f32;
                    let py = y as f32 + 0.5 - mi as f32;
                    let d = rounded_rect_sdf(px, py, w as f32, h as f32, r);
                    if d >= -rim - 2.5 && d <= 0.0 {
                        let p = halo_px(&dst, fw, x, y);
                        assert!(p[3] > 0, "scale={scale} ({px:.1},{py:.1}) d={d:.3} 无外壳像素");
                        let cov = clamp01(0.5 - d);
                        let a = p[3] as f32 / 255.0;
                        assert!(
                            a >= cov - 0.01,
                            "scale={scale} ({px:.1},{py:.1}) d={d:.3} alpha={a:.3} < 覆盖率 {cov:.3}"
                        );
                        let u = unasc(p);
                        for ch in 0..3 {
                            assert!(
                                u[ch] <= ref_u[ch] + 1.5,
                                "scale={scale} ({px:.1},{py:.1}) d={d:.3} 通道 {ch} 比直边亮沿更亮: {u:?} vs {ref_u:?}"
                            );
                            assert!(
                                p[ch] as f32 <= straight_max * cov + 1.5,
                                "scale={scale} ({px:.1},{py:.1}) d={d:.3} 预乘通道 {ch} 超过直边亮沿按覆盖率的上限"
                            );
                        }
                        if x < mi + r as usize && y < mi + r as usize {
                            corner_px += 1;
                        }
                    } else if d > 0.0 && d <= 0.5 {
                        // 轮廓外只允许抗锯齿边（覆盖率 ≤0.5）与投影，不允许亮白楔形。
                        let p = halo_px(&dst, fw, x, y);
                        assert!(
                            p[3] as f32 <= 0.65 * 255.0 + 2.0,
                            "scale={scale} ({px:.1},{py:.1}) d={d:.3} 轮廓外 alpha 过高: {}",
                            p[3]
                        );
                        let maxc = p[0].max(p[1]).max(p[2]) as f32;
                        let cov = 0.5 - d;
                        assert!(
                            maxc <= straight_max * cov + 40.0,
                            "scale={scale} ({px:.1},{py:.1}) d={d:.3} 轮廓外颜色过亮: {p:?}"
                        );
                    }
                }
            }
            assert!(corner_px > 0, "scale={scale} 应扫描到角部像素");
        }
    }

    #[test]
    fn degenerate_windows_fall_back_cleanly() {
        let m = metrics_for(1.0);
        assert!(rounded_region_spans(2, 100, &m).is_none());
        assert!(rounded_region_spans(100, 2, &m).is_none());
        assert!(rounded_region_polygon(0, 0, &m).is_none());
        assert!(spans_to_polygon(&[]).is_empty());
        // 小窗口只要返回 Some 就必须仍满足整格在轮廓内的不变量。
        for (w, h) in [(4, 4), (5, 4), (16, 16), (40, 20)] {
            if let Some(spans) = rounded_region_spans(w, h, &m) {
                assert_eq!(spans.len(), h as usize);
                let r = (m.radius as f32).clamp(0.0, 0.5 * w.min(h) as f32);
                for s in &spans {
                    for x in s.left..s.right {
                        for (cx, cy) in [
                            (x as f32, s.y as f32),
                            (x as f32 + 1.0, s.y as f32),
                            (x as f32, s.y as f32 + 1.0),
                            (x as f32 + 1.0, s.y as f32 + 1.0),
                        ] {
                            assert!(rounded_rect_sdf(cx, cy, w as f32, h as f32, r) <= 1e-3);
                        }
                    }
                }
            }
        }
    }
}