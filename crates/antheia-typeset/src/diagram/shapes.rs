// 移植自 Winc（Apache-2.0），原文件 crates/winc-typeset/src/diagram.rs；按职责拆分。

use super::*;


/// 画分层布局中各子图的框（填色和边框），外面的先画。
///
/// 返回各框的位置（框内没有节点时为 `None`，与 [`Plan::boxes`] 一一对应）和由外到内的顺序。
pub(crate) fn group_frames(
    plan: &Plan,
    dir: Dir,
    look: Look,
    out: &mut Vec<Item>,
) -> (Vec<Option<Rect>>, Vec<usize>) {
    let boxes: Vec<Option<Rect>> = plan
        .boxes
        .iter()
        .map(|b| {
            (b[0] <= b[2]).then(|| {
                let (x0, y0) = plan.place((b[0], b[1]), dir);
                let (x1, y1) = plan.place((b[2], b[3]), dir);
                Rect::new(x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs())
            })
        })
        .collect();
    let mut outer_first: Vec<usize> = (0..boxes.len()).collect();
    outer_first.sort_by(|&a, &b| {
        let area = |g: usize| boxes[g].map_or(0.0, |r| r.w * r.h);
        area(b).total_cmp(&area(a))
    });
    for &g in &outer_first {
        let Some(rect) = boxes[g] else { continue };
        out.push(Item::Fill {
            rect,
            color: look.group_fill,
            radius: GROUP_RADIUS,
        });
        out.push(Item::path(
            outline(rect, GROUP_RADIUS),
            1.0,
            look.group_border,
        ));
    }
    (boxes, outer_first)
}

/// 屏幕上的一点（逻辑像素）。
pub(crate) type Point = (f32, f32);

/// 把布局排好的一条连线换成屏幕上的平滑曲线，返回曲线经过的点和连线文字的中心（布局没有为
/// 文字留位置时为 `None`）。
///
/// `ends` 是起点、终点节点的形状和位置，曲线两端裁到形状的边缘；`to_self` 为真时画成从节点
/// 右侧绕出又绕回的环。
pub(crate) fn curve(
    plan: &Plan,
    route: &Route,
    dir: Dir,
    ends: [(Shape, Rect); 2],
    to_self: bool,
    s: f32,
) -> (Vec<Point>, Option<Point>) {
    let mut points: Vec<(f32, f32)> = route.points.iter().map(|&p| plan.place(p, dir)).collect();
    if to_self {
        points = self_loop(ends[0].1, s);
    } else if points.len() >= 2 {
        let n = points.len();
        points[0] = clip(ends[0].0, ends[0].1, points[1]);
        points[n - 1] = clip(ends[1].0, ends[1].1, points[n - 2]);
    }
    // 布局为连线文字预留了位置，曲线必须经过该点：在该点分成两段分别平滑，两段的接缝被文字的
    // 底色遮住。
    let label_at = route.label.map(|p| plan.place(p, dir));
    let split = label_at.and_then(|p| {
        let near = |q: &(f32, f32)| (q.0 - p.0).abs() < 0.01 && (q.1 - p.1).abs() < 0.01;
        (1..points.len().saturating_sub(1)).find(|&i| near(&points[i]))
    });
    let points = match split {
        Some(i) => {
            let mut curve = smooth(&points[..=i]);
            curve.extend(smooth(&points[i..]).into_iter().skip(1));
            curve
        }
        None => smooth(&points),
    };
    (points, label_at)
}

/// 所有项的外框（不小于 `(w, h)`），左上角挪到原点，返回宽高（逻辑像素）。
///
/// 外框四周各留 2 逻辑像素，避免线宽被裁掉一半。
pub(crate) fn bounds(items: &mut [Item], w: f32, h: f32) -> (f32, f32) {
    let (mut x0, mut y0, mut x1, mut y1) = (0f32, 0f32, w, h);
    for item in items.iter() {
        let r = match item {
            Item::Fill { rect, .. }
            | Item::Path { rect, .. }
            | Item::Polygon { rect, .. }
            | Item::Link { rect, .. } => *rect,
            Item::Text {
                x,
                baseline,
                size,
                span,
                ..
            } => {
                let w = span.as_ref().map_or(0.0, |s| s.advances.iter().sum());
                Rect::new(*x, baseline - size, w, size * 1.3)
            }
            _ => continue,
        };
        (x0, y0, x1, y1) = (
            x0.min(r.x),
            y0.min(r.y),
            x1.max(r.right()),
            y1.max(r.bottom()),
        );
    }
    let pad = 2.0;
    for item in items.iter_mut() {
        *item = item.moved(pad - x0, pad - y0, 0);
    }
    (x1 - x0 + pad * 2.0, y1 - y0 + pad * 2.0)
}

/// 返回装下 `tw × th` 的文字（逻辑像素）所需的形状大小（宽、高）。
///
/// `vertical` 是上下走向的图（横条横着放）。
pub(crate) fn shape_size(shape: Shape, tw: f32, th: f32, s: f32, vertical: bool) -> (f32, f32) {
    let (px, py) = (s * 1.0, s * 0.6);
    let (w, h) = (tw + px * 2.0, th + py * 2.0);
    match shape {
        Shape::Rect | Shape::Round => (w, h),
        Shape::Stadium => (w + h / 2.0, h),
        Shape::Subroutine => (w + s, h),
        Shape::Asym => (w + h / 4.0, h),
        Shape::Cylinder => (w, h + cylinder_ry(w) * 2.0),
        Shape::Circle => {
            let d = tw.max(th) + px * 1.2;
            (d, d)
        }
        Shape::DoubleCircle => {
            let d = tw.max(th) + px * 1.2 + s * 0.6;
            (d, d)
        }
        Shape::Diamond => {
            let side = (tw + th) * 0.8 + px * 2.0;
            (side.max(w * 1.3), (side * 0.75).max(h * 1.5))
        }
        Shape::Hexagon => (w + h / 2.0, h),
        Shape::Lean | Shape::LeanLeft | Shape::Trapezoid | Shape::TrapezoidDown => (w + h * 0.6, h),
        Shape::Start | Shape::End => (s, s),
        Shape::Bar if vertical => (s * 5.0, s * 0.5),
        Shape::Bar => (s * 0.5, s * 5.0),
    }
}

/// 圆柱上下椭圆的半高（逻辑像素）：按宽度的 6% 取，限制在 4–10 之间，窄节点不会太扁、
/// 宽节点不会太鼓。
pub(crate) fn cylinder_ry(w: f32) -> f32 {
    (w * 0.06).clamp(4.0, 10.0)
}

/// 矩形 `r` 的四条边（`radius` 为圆角）。
pub(crate) fn outline(r: Rect, radius: f32) -> Vec<Stroke> {
    if radius > 0.0 {
        rounded_outline(r.x, r.y, r.w, r.h, radius).to_vec()
    } else {
        closed(&[
            (r.x, r.y),
            (r.right(), r.y),
            (r.right(), r.bottom()),
            (r.x, r.bottom()),
        ])
    }
}

/// 首尾相连的折线。
pub(crate) fn closed(points: &[(f32, f32)]) -> Vec<Stroke> {
    let mut all = points.to_vec();
    all.extend(points.first());
    polyline(&all)
}

/// 中心 `(cx, cy)`、半轴 `rx`、`ry` 的椭圆上从角度 `from` 到 `to` 的点。
pub(crate) fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32, from: f32, to: f32, n: usize) -> Vec<(f32, f32)> {
    (0..=n)
        .map(|k| {
            let a = from + (to - from) * k as f32 / n as f32;
            (cx + rx * a.cos(), cy + ry * a.sin())
        })
        .collect()
}

/// 画节点的形状（填色和边框）。
///
/// 边框线宽为 1 逻辑像素。
pub(crate) fn draw_shape(shape: Shape, r: Rect, look: Look, out: &mut Vec<Item>) {
    let (fill, border) = (look.fill, look.border);
    let width = 1.0;
    let (x0, y0, x1, y1) = (r.x, r.y, r.right(), r.bottom());
    let (cx, cy) = (x0 + r.w / 2.0, y0 + r.h / 2.0);
    let polygon = |points: Vec<(f32, f32)>, out: &mut Vec<Item>| {
        out.push(Item::path(closed(&points), width, border));
        out.insert(out.len() - 1, Item::polygon(points, fill));
    };
    match shape {
        Shape::Rect | Shape::Round | Shape::Subroutine | Shape::Stadium => {
            let radius = match shape {
                Shape::Round => ROUND_RADIUS.min(r.h / 2.0),
                Shape::Stadium => r.h / 2.0,
                _ => NODE_RADIUS,
            };
            out.push(Item::Fill {
                rect: r,
                color: fill,
                radius,
            });
            out.push(Item::path(outline(r, radius), width, border));
            if shape == Shape::Subroutine {
                let inset = r.h.min(16.0) / 2.0;
                out.push(Item::path(
                    vec![
                        Stroke::Line(x0 + inset, y0, x0 + inset, y1),
                        Stroke::Line(x1 - inset, y0, x1 - inset, y1),
                    ],
                    width,
                    border,
                ));
            }
        }
        Shape::Circle | Shape::DoubleCircle => {
            let rad = r.w / 2.0;
            out.push(Item::Fill {
                rect: r,
                color: fill,
                radius: rad,
            });
            let mut strokes = vec![Stroke::Circle(cx, cy, rad)];
            if shape == Shape::DoubleCircle {
                strokes.push(Stroke::Circle(cx, cy, rad - 4.0));
            }
            out.push(Item::path(strokes, width, border));
        }
        Shape::Diamond => polygon(vec![(cx, y0), (x1, cy), (cx, y1), (x0, cy)], out),
        Shape::Hexagon => {
            let d = r.h / 4.0;
            polygon(
                vec![
                    (x0 + d, y0),
                    (x1 - d, y0),
                    (x1, cy),
                    (x1 - d, y1),
                    (x0 + d, y1),
                    (x0, cy),
                ],
                out,
            );
        }
        Shape::Lean | Shape::LeanLeft | Shape::Trapezoid | Shape::TrapezoidDown => {
            let d = r.h * 0.3;
            let (tl, tr, br, bl) = match shape {
                Shape::Lean => (d, 0.0, -d, 0.0),
                Shape::LeanLeft => (0.0, -d, 0.0, d),
                Shape::Trapezoid => (d, -d, 0.0, 0.0),
                _ => (0.0, 0.0, -d, d),
            };
            // 每个角往里收多少：负的是右边往左收。
            let (tl, tr, br, bl) = (
                (x0 + tl.max(0.0), y0),
                (x1 + tr.min(0.0), y0),
                (x1 + br.min(0.0), y1),
                (x0 + bl.max(0.0), y1),
            );
            polygon(vec![tl, tr, br, bl], out);
        }
        Shape::Asym => {
            let n = r.h / 4.0;
            // 左边有个往里的缺口，不是凸的：分成一个矩形和两个三角形填色。
            out.push(Item::Fill {
                rect: Rect::new(x0 + n, y0, r.w - n, r.h),
                color: fill,
                radius: 0.0,
            });
            out.push(Item::polygon(
                vec![(x0, y0), (x0 + n, y0), (x0 + n, cy)],
                fill,
            ));
            out.push(Item::polygon(
                vec![(x0, y1), (x0 + n, cy), (x0 + n, y1)],
                fill,
            ));
            out.push(Item::path(
                closed(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0 + n, cy)]),
                width,
                border,
            ));
        }
        Shape::Cylinder => {
            let ry = cylinder_ry(r.w);
            let rx = r.w / 2.0;
            let (top, bottom) = (y0 + ry, y1 - ry);
            use std::f32::consts::{PI, TAU};
            out.push(Item::Fill {
                rect: Rect::new(x0, top, r.w, bottom - top),
                color: fill,
                radius: 0.0,
            });
            out.push(Item::polygon(ellipse(cx, top, rx, ry, 0.0, TAU, 32), fill));
            out.push(Item::polygon(
                ellipse(cx, bottom, rx, ry, 0.0, TAU, 32),
                fill,
            ));
            let mut strokes = polyline(&ellipse(cx, top, rx, ry, 0.0, TAU, 32));
            strokes.extend(polyline(&ellipse(cx, bottom, rx, ry, 0.0, PI, 16)));
            strokes.push(Stroke::Line(x0, top, x0, bottom));
            strokes.push(Stroke::Line(x1, top, x1, bottom));
            out.push(Item::path(strokes, width, border));
        }
        Shape::Start => out.push(Item::Fill {
            rect: r,
            color: look.line,
            radius: r.w / 2.0,
        }),
        Shape::End => {
            out.push(Item::path(
                vec![Stroke::Circle(cx, cy, r.w / 2.0)],
                width,
                look.line,
            ));
            let inner = r.inset(r.w * 0.22, r.h * 0.22);
            out.push(Item::Fill {
                rect: inner,
                color: look.line,
                radius: inner.w / 2.0,
            });
        }
        Shape::Bar => out.push(Item::Fill {
            rect: r,
            color: look.line,
            radius: 1.0,
        }),
    }
}

mod curves;
pub(crate) use curves::*;
