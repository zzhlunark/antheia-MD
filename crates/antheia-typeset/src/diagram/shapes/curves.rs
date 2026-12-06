// 移植自 Winc（Apache-2.0），按职责拆分。

use super::*;

/// 从形状中心往 `toward` 的方向，和形状边缘的交点。
pub(crate) fn clip(shape: Shape, r: Rect, toward: (f32, f32)) -> (f32, f32) {
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let (dx, dy) = (toward.0 - cx, toward.1 - cy);
    let (hw, hh) = (r.w / 2.0, r.h / 2.0);
    if dx.abs() < 1e-3 && dy.abs() < 1e-3 {
        return (cx, cy);
    }
    let t = match shape {
        Shape::Diamond => 1.0 / (dx.abs() / hw + dy.abs() / hh),
        Shape::Circle | Shape::DoubleCircle | Shape::Start | Shape::End => {
            hw / (dx * dx + dy * dy).sqrt()
        }
        _ => {
            let tx = if dx.abs() > 1e-3 {
                hw / dx.abs()
            } else {
                f32::MAX
            };
            let ty = if dy.abs() > 1e-3 {
                hh / dy.abs()
            } else {
                f32::MAX
            };
            tx.min(ty)
        }
    };
    let t = t.min(1.0);
    (cx + dx * t, cy + dy * t)
}

/// 连到自己的线：从右边出去绕一圈回来。
pub(crate) fn self_loop(r: Rect, s: f32) -> Vec<(f32, f32)> {
    let (x, cy) = (r.right(), r.y + r.h / 2.0);
    let d = r.h / 4.0;
    vec![
        (x, cy - d),
        (x + s * 1.5, cy - d),
        (x + s * 1.5, cy + d),
        (x, cy + d),
    ]
}

/// 把连线经过的折线点转换为平滑曲线：以各点为控制点的均匀三次 B 样条，首尾两点位于曲线上。
///
/// 曲线不经过中间的控制点，经过多个点的长连线因此不会在每个点处急转。每段曲线转换为三次
/// 贝塞尔曲线后取 8 个点，以折线绘制。
pub(crate) fn smooth(points: &[(f32, f32)]) -> Vec<(f32, f32)> {
    if points.len() <= 2 {
        return points.to_vec();
    }
    type P = (f32, f32);
    pub(crate) fn cubic(out: &mut Vec<P>, p0: P, c1: P, c2: P, p1: P) {
        for k in 1..=8 {
            let t = k as f32 / 8.0;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            out.push((
                a * p0.0 + b * c1.0 + c * c2.0 + d * p1.0,
                a * p0.1 + b * c1.1 + c * c2.1 + d * p1.1,
            ));
        }
    }
    let mut out = vec![points[0]];
    let lerp = |a: (f32, f32), b: (f32, f32), wa: f32, wb: f32| {
        let w = wa + wb;
        ((a.0 * wa + b.0 * wb) / w, (a.1 * wa + b.1 * wb) / w)
    };
    // 以相邻三点 x0、x1、x 确定一段：起点为上一段的终点，控制点位于 x0 与 x1 的三等分处，终点为
    // (x0 + 4·x1 + x) / 6。第一段之前以直线连到 (5·p0 + p1) / 6，最后一段的终点为最后一点。
    let first = lerp(points[0], points[1], 5.0, 1.0);
    out.push(first);
    let mut at = first;
    for w in points.windows(3) {
        let (x0, x1, x) = (w[0], w[1], w[2]);
        let end = (
            (x0.0 + 4.0 * x1.0 + x.0) / 6.0,
            (x0.1 + 4.0 * x1.1 + x.1) / 6.0,
        );
        cubic(
            &mut out,
            at,
            lerp(x0, x1, 2.0, 1.0),
            lerp(x0, x1, 1.0, 2.0),
            end,
        );
        at = end;
    }
    let n = points.len();
    let (x0, x1) = (points[n - 2], points[n - 1]);
    cubic(
        &mut out,
        at,
        lerp(x0, x1, 2.0, 1.0),
        lerp(x0, x1, 1.0, 2.0),
        x1,
    );
    // 去除重复的点：箭头的方向由最后两点确定，两点重合时方向无法确定。
    out.dedup_by(|a, b| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01);
    out
}

/// 画线头（尖在 `tip`，线从 `from` 那边来），返回线该画到哪里为止。
///
/// `len` 是线头的长度（逻辑像素）。
pub(crate) fn arrow_head(
    head: Head,
    tip: (f32, f32),
    from: (f32, f32),
    len: f32,
    color: Color,
    out: &mut Vec<Item>,
) -> (f32, f32) {
    let (dx, dy) = (tip.0 - from.0, tip.1 - from.1);
    let d = (dx * dx + dy * dy).sqrt().max(1e-3);
    let (ux, uy) = (dx / d, dy / d);
    let back = |k: f32| (tip.0 - ux * len * k, tip.1 - uy * len * k);
    match head {
        Head::Arrow => {
            let base = back(1.0);
            let (px, py) = (-uy * len * 0.45, ux * len * 0.45);
            out.push(Item::polygon(
                vec![tip, (base.0 + px, base.1 + py), (base.0 - px, base.1 - py)],
                color,
            ));
            back(0.8)
        }
        Head::Circle => {
            let r = len * 0.35;
            let c = back(0.35);
            out.push(Item::Fill {
                rect: Rect::new(c.0 - r, c.1 - r, r * 2.0, r * 2.0),
                color,
                radius: r,
            });
            back(0.7)
        }
        Head::Cross => {
            let c = back(0.5);
            let k = len * 0.35;
            out.push(Item::path(
                vec![
                    Stroke::Line(c.0 - k, c.1 - k, c.0 + k, c.1 + k),
                    Stroke::Line(c.0 - k, c.1 + k, c.0 + k, c.1 - k),
                ],
                len * 0.15,
                color,
            ));
            c
        }
        Head::None => tip,
    }
}

/// 虚线：沿折线画 `on` 长、空 `off` 长（都是逻辑像素）。
pub(crate) fn dashed(points: &[(f32, f32)], on: f32, off: f32) -> Vec<Stroke> {
    let mut out = Vec::new();
    let mut drawing = true;
    let mut left = on;
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        let mut at = 0.0;
        while at < len {
            let step = left.min(len - at);
            if drawing {
                let p = |t: f32| (a.0 + (b.0 - a.0) * t / len, a.1 + (b.1 - a.1) * t / len);
                let (p0, p1) = (p(at), p(at + step));
                out.push(Stroke::Line(p0.0, p0.1, p1.0, p1.1));
            }
            at += step;
            left -= step;
            if left <= 1e-3 {
                drawing = !drawing;
                left = if drawing { on } else { off };
            }
        }
    }
    out
}
