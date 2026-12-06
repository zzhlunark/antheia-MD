// 移植自 Winc（Apache-2.0），原文件 crates/winc-typeset/src/diagram.rs；按职责拆分。

use super::*;

impl Cx<'_, '_> {
    /// 把排好的文字放在中心 `(cx, cy)`。
    pub(crate) fn put_label(&mut self, label: &Label, cx: f32, cy: f32, out: &mut Vec<Item>) {
        self.paste(&label.piece, cx - label.w / 2.0, cy - label.h / 2.0, 0, out);
    }

    /// 在 `(cx, cy)` 写连线上的文字 `label`，文字下面垫一块不透明的底色 `bg`：遮住从文字下方
    /// 穿过的连线，底色左右各比文字宽出一段，连线在文字两侧断开。
    pub(crate) fn edge_label(
        &mut self,
        label: &Label,
        (cx, cy): (f32, f32),
        s: f32,
        bg: Color,
        out: &mut Vec<Item>,
    ) {
        let (px, py) = (s * 0.3, s * 0.1);
        out.push(Item::Fill {
            rect: Rect::new(
                cx - label.w / 2.0 - px,
                cy - label.h / 2.0 - py,
                label.w + px * 2.0,
                label.h + py * 2.0,
            ),
            color: bg,
            radius: 2.0,
        });
        self.put_label(label, cx, cy, out);
    }

    /// 写出连线上的文字，`placed` 是（连线序号，文字中心，底色）；重叠的文字沿与流向垂直的方向
    /// 错开，不超出图的宽高 `size`。
    pub(crate) fn edge_labels(
        &mut self,
        labels: &[Label],
        mut placed: Vec<(usize, (f32, f32), Color)>,
        dir: Dir,
        size: (f32, f32),
        s: f32,
        out: &mut Vec<Item>,
    ) {
        let (px, py) = (s * 0.3, s * 0.1);
        let gap = s * 0.2;
        let half = |k: usize| (labels[k].w / 2.0 + px, labels[k].h / 2.0 + py);
        let across = matches!(dir, Dir::Down | Dir::Up);
        for i in 1..placed.len() {
            // 与之前的文字重叠时向远离的一侧移动，最多重复 `placed.len()` 轮。
            for _ in 0..placed.len() {
                let (k, (x, y), _) = placed[i];
                let (hw, hh) = half(k);
                let hit = placed[..i].iter().find_map(|&(j, (ox, oy), _)| {
                    let (ow, oh) = half(j);
                    let (dx, dy) = (x - ox, y - oy);
                    let overlap = (hw + ow + gap - dx.abs(), hh + oh + gap - dy.abs());
                    (overlap.0 > 0.0 && overlap.1 > 0.0).then_some((dx, dy, overlap))
                });
                let Some((dx, dy, (ox, oy))) = hit else {
                    break;
                };
                let at = &mut placed[i].1;
                if across {
                    let side = if dx < 0.0 { -1.0 } else { 1.0 };
                    at.0 = (at.0 + side * ox).clamp(hw, (size.0 - hw).max(hw));
                } else {
                    let side = if dy < 0.0 { -1.0 } else { 1.0 };
                    at.1 = (at.1 + side * oy).clamp(hh, (size.1 - hh).max(hh));
                }
            }
        }
        for (k, at, bg) in placed {
            self.edge_label(&labels[k], at, s, bg, out);
        }
    }

    /// 在子图框的左上角写标题 `titles`；`boxes`、`order` 同 [`group_frames`] 的返回值。
    pub(crate) fn group_titles(
        &mut self,
        boxes: &[Option<Rect>],
        order: &[usize],
        titles: &[Label],
        s: f32,
        look: Look,
        out: &mut Vec<Item>,
    ) {
        for &g in order {
            let (Some(rect), title) = (boxes[g], &titles[g]) else {
                continue;
            };
            if title.w > 0.0 {
                // 标题放在框的左上角：连线多从框边的中部进出，放在角上可避免与箭头重叠；
                // 框的宽度不足以容纳标题和两侧边距时居中。
                let inset = s * 0.6;
                let cx = if title.w + inset * 2.0 <= rect.w {
                    rect.x + inset + title.w / 2.0
                } else {
                    rect.x + rect.w / 2.0
                };
                let cy = rect.y + s * 0.2 + title.h / 2.0;
                out.push(Item::Fill {
                    rect: Rect::new(
                        cx - title.w / 2.0 - s * 0.2,
                        cy - title.h / 2.0,
                        title.w + s * 0.4,
                        title.h,
                    ),
                    color: look.group_fill,
                    radius: 2.0,
                });
                self.put_label(title, cx, cy, out);
            }
        }
    }

    /// 类图、实体关系图共用的排布：按分层布局排开宽高为 `sizes` 的方框，画出分组的框、连线和
    /// 连线文字，返回各方框的位置和图的宽高（逻辑像素）。
    ///
    /// `flow` 只用到连线的起止、文字和分组，节点的形状均按矩形处理；连线本身由 `draw` 画，参数
    /// 为连线的序号和平滑后经过的点。方框由调用方在之后画出，遮住连线的端点。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn boxed(
        &mut self,
        flow: &Flow,
        sizes: &[(f32, f32)],
        s: f32,
        wrap: f32,
        look: Look,
        out: &mut Vec<Item>,
        mut draw: impl FnMut(&mut Self, usize, &[(f32, f32)], &mut Vec<Item>),
    ) -> (Vec<Rect>, f32, f32) {
        let edge_labels: Vec<Label> = flow
            .edges
            .iter()
            .map(|e| self.label(&e.label, s * 0.85, look.soft_text, s * 10.0 * wrap.max(0.8)))
            .collect();
        let titles: Vec<Label> = flow
            .groups
            .iter()
            .map(|g| self.label(&g.title, s * 0.85, look.title, s * 16.0))
            .collect();
        let heights: Vec<f32> = titles.iter().map(|t| t.h).collect();
        // 横线段排不开的空隙加高后重新布局一次：各点的横坐标不变，轨道的分配也不变。
        let mut plan = layout(flow, sizes, &edge_labels, &heights, s, flow.dir, &[]);
        let (mut squared, room) = square_routes(&plan, flow, sizes, s, Ports::Spread);
        if room.iter().any(|&more| more > 0.5) {
            plan = layout(flow, sizes, &edge_labels, &heights, s, flow.dir, &room);
            squared = square_routes(&plan, flow, sizes, s, Ports::Spread).0;
        }
        let rects: Vec<Rect> = plan
            .centers
            .iter()
            .zip(sizes)
            .map(|(&c, &(w, h))| {
                let (cx, cy) = plan.place(c, flow.dir);
                Rect::new(cx - w / 2.0, cy - h / 2.0, w, h)
            })
            .collect();
        let (boxes, outer_first) = group_frames(&plan, flow.dir, look, out);
        let (w, h) = if matches!(flow.dir, Dir::Down | Dir::Up) {
            (plan.cross, plan.along)
        } else {
            (plan.along, plan.cross)
        };
        let mut labels = Vec::new();
        for (k, edge) in flow.edges.iter().enumerate() {
            let Some(route) = plan.routes[k].as_ref() else {
                continue;
            };
            let ends = [edge.from, edge.to].map(|i| (Shape::Rect, rects[i]));
            let (points, label_at) = match &squared[k] {
                Some(squared) => squared.clone(),
                None => curve(&plan, route, flow.dir, ends, edge.from == edge.to, s),
            };
            if points.len() < 2 {
                continue;
            }
            draw(self, k, &points, out);
            if !edge.label.is_empty() {
                let at = label_at.unwrap_or(points[points.len() / 2]);
                labels.push((k, at, look.behind(route)));
            }
        }
        self.edge_labels(&edge_labels, labels, flow.dir, (w, h), s, out);
        self.group_titles(&boxes, &outer_first, &titles, s, look, out);
        (rects, w, h)
    }

    /// 排版流程图，返回宽高（逻辑像素）；`wrap` 为文字折行宽度相对默认宽度的比例（见
    /// `NARROW_WRAP`）。
    pub(crate) fn flowchart(
        &mut self,
        f: &Flow,
        s: f32,
        wrap: f32,
        look: Look,
        out: &mut Vec<Item>,
    ) -> (f32, f32) {
        let vertical = matches!(f.dir, Dir::Down | Dir::Up);
        let labels: Vec<Label> = f
            .nodes
            .iter()
            .map(|n| self.label(&n.label, s, look.text, s * 14.0 * wrap))
            .collect();
        let sizes: Vec<(f32, f32)> = f
            .nodes
            .iter()
            .zip(&labels)
            .map(|(n, l)| shape_size(n.shape, l.w, l.h, s, vertical))
            .collect();
        let edge_labels: Vec<Label> = f
            .edges
            .iter()
            .map(|e| self.label(&e.label, s * 0.85, look.soft_text, s * 10.0 * wrap.max(0.8)))
            .collect();
        let titles: Vec<Label> = f
            .groups
            .iter()
            .map(|g| self.label(&g.title, s * 0.85, look.title, s * 16.0))
            .collect();
        let heights: Vec<f32> = titles.iter().map(|t| t.h).collect();
        let mut plan = layout(f, &sizes, &edge_labels, &heights, s, f.dir, &[]);
        let (mut squared, room) = square_routes(&plan, f, &sizes, s, Ports::Shared);
        if room.iter().any(|&more| more > 0.5) {
            plan = layout(f, &sizes, &edge_labels, &heights, s, f.dir, &room);
            squared = square_routes(&plan, f, &sizes, s, Ports::Shared).0;
        }
        let place = |p: (f32, f32)| plan.place(p, f.dir);
        let (w, h) = if vertical {
            (plan.cross, plan.along)
        } else {
            (plan.along, plan.cross)
        };
        let rect_of = |i: usize| {
            let (cx, cy) = place(plan.centers[i]);
            let (nw, nh) = sizes[i];
            Rect::new(cx - nw / 2.0, cy - nh / 2.0, nw, nh)
        };

        // 子图的框，外面的先画；标题等连线画完再写，不被线压住。
        let (boxes, outer_first) = group_frames(&plan, f.dir, look, out);
        let mut placed = Vec::new();
        for (k, edge) in f.edges.iter().enumerate() {
            let Some(route) = plan.routes[k].as_ref() else {
                continue;
            };
            let ends = [edge.from, edge.to].map(|i| (f.nodes[i].shape, rect_of(i)));
            let (points, label_at) = match &squared[k] {
                Some(squared) => squared.clone(),
                None => curve(&plan, route, f.dir, ends, edge.from == edge.to, s),
            };
            self.edge(edge, &points, s, look, out);
            if !edge.label.is_empty() {
                let at = label_at.unwrap_or(points[points.len() / 2]);
                placed.push((k, at, look.behind(route)));
            }
        }
        self.edge_labels(&edge_labels, placed, f.dir, (w, h), s, out);
        self.group_titles(&boxes, &outer_first, &titles, s, look, out);

        // 节点画在连线上面。
        for (i, node) in f.nodes.iter().enumerate() {
            let r = rect_of(i);
            draw_shape(node.shape, r, look, out);
            let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
            let dy = if node.shape == Shape::Cylinder {
                cylinder_ry(r.w) / 2.0
            } else {
                0.0
            };
            self.put_label(&labels[i], cx, cy + dy, out);
        }
        bounds(out, w, h)
    }

    /// 画一条连线 `points`（已经平滑过）和两头的线头。
    pub(crate) fn edge(
        &mut self,
        edge: &Edge,
        points: &[(f32, f32)],
        s: f32,
        look: Look,
        out: &mut Vec<Item>,
    ) {
        if edge.line == Line::Hidden || points.len() < 2 {
            return;
        }
        let width = match edge.line {
            Line::Thick => EDGE_THICK,
            _ => EDGE_WIDTH,
        };
        let mut points = points.to_vec();
        let len = s * 0.6;
        for (head, at_end) in [(edge.head, true), (edge.tail, false)] {
            if head == Head::None {
                continue;
            }
            let n = points.len();
            let (tip, from) = if at_end {
                (points[n - 1], points[n - 2])
            } else {
                (points[0], points[1])
            };
            let base = arrow_head(head, tip, from, len, look.line, out);
            if at_end {
                points[n - 1] = base;
            } else {
                points[0] = base;
            }
        }
        let strokes = if edge.line == Line::Dotted {
            dashed(&points, s * 0.25, s * 0.25)
        } else {
            polyline(&points)
        };
        if !strokes.is_empty() {
            out.push(Item::path(strokes, width, look.line));
        }
    }
}
