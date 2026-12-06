//! 流程图的分层布局（见上一层的说明）：去环、分层、插虚节点、排每层的顺序、定坐标。
//!
//! 坐标都是逻辑像素，`s` 是排版用的字号。
//!
//! 子图（`subgraph`）：成员在每一层里排在一起（按包含关系一层层排），子图跨过的每一层左右
//! 各插一个「边框点」，框外的点排不进来；边框点按子图对齐成一条竖线，框就不会遮住别的节点。
//! 层与层之间按子图开始、结束的地方多留出框的边距和标题。

use antheia_md::mermaid::{Dir, Flow};

use super::Label;

/// 排流程图的分层布局，返回各点的位置、连线的路线和子图的框。
///
/// `sizes` 是各节点在屏幕上的宽高，`labels` 是各连线上排好的文字，`titles` 是各子图标题的
/// 高度（都是逻辑像素）；`s` 是字号，`dir` 是图的方向。`room` 是各层之后额外留出的高度，
/// 比层数短时其余的层不加。
pub(crate) fn layout(
    f: &Flow,
    sizes: &[(f32, f32)],
    labels: &[Label],
    titles: &[f32],
    s: f32,
    dir: Dir,
    room: &[f32],
) -> Plan {
    let n = f.nodes.len();
    let vertical = matches!(dir, Dir::Down | Dir::Up);
    let flip = |(w, h): (f32, f32)| if vertical { (w, h) } else { (h, w) };
    let tree = Tree::new(f);
    let groups = f.groups.len();
    let (dag, rank, reversed) = ranks(f);
    // 3. 跨层的边插入虚节点，位于中间一层的虚节点放置连线文字。子图跨越其成员所在的各层。
    let span: Vec<Option<(usize, usize)>> = f
        .groups
        .iter()
        .map(|g| {
            let ranks = g.members.iter().map(|&m| rank[m]);
            Some((ranks.clone().min()?, ranks.max()?))
        })
        .collect();
    // 第 `r` 层的虚节点所属的子图：从一端所在的子图逐级向外，取第一个跨越该层的子图；两端各得到
    // 一个时取内层的一个。连线因此在子图跨越的各层中位于框内，离开这些层后才穿过边框，不需要
    // 绕到框外。两个结果互不包含时取二者共同的外层子图。
    let around = |home: Option<usize>, r: usize| {
        std::iter::successors(home, |&g| tree.parent[g])
            .find(|&g| span[g].is_some_and(|(top, bottom)| (top..=bottom).contains(&r)))
    };
    let mut vs: Vec<Vertex> = (0..n)
        .map(|v| {
            let (cross, along) = flip(sizes[v]);
            Vertex {
                cross,
                along,
                rank: rank[v],
                up: Vec::new(),
                down: Vec::new(),
                kind: Kind::Real,
                group: tree.home[v],
            }
        })
        .collect();
    let mut chains: Vec<Chain> = Vec::new();
    for &(k, a, b, _) in &dag {
        let (ra, rb) = (rank[a], rank[b]);
        let mut group = tree.common(tree.home[a], tree.home[b]);
        let mut chain = vec![a];
        let mid = ra + (rb - ra) / 2;
        let mut label_at = None;
        for r in ra + 1..rb {
            // 回头的线多半绕到侧面（见 `around`），文字也在那边，这里不为它留宽。
            let has_label = r == mid && !f.edges[k].label.is_empty() && !reversed[k];
            let (cross, along) = if has_label {
                flip((labels[k].w + s * 0.6, labels[k].h + s * 0.4))
            } else {
                (s * 0.3, 0.0)
            };
            let (ga, gb) = (around(tree.home[a], r), around(tree.home[b], r));
            let common = tree.common(ga, gb);
            let inner = if common == ga {
                gb
            } else if common == gb {
                ga
            } else {
                common
            };
            vs.push(Vertex {
                cross,
                along,
                rank: r,
                up: Vec::new(),
                down: Vec::new(),
                kind: Kind::Dummy,
                group: inner,
            });
            if r == mid {
                label_at = Some(vs.len() - 1);
                group = inner;
            }
            chain.push(vs.len() - 1);
        }
        chain.push(b);
        for w in chain.windows(2) {
            vs[w[0]].down.push(w[1]);
            vs[w[1]].up.push(w[0]);
        }
        chains.push(Chain {
            edge: k,
            points: chain,
            label_at,
            group,
        });
    }
    // 子图在每层的左右边框点：同一侧的边框点上下相连，确定横坐标时互相对齐。
    let mut sides: Vec<[Vec<usize>; 2]> = vec![[Vec::new(), Vec::new()]; groups];
    for (g, sp) in span.iter().enumerate() {
        let Some((top, bottom)) = *sp else { continue };
        for (side, kind) in [Kind::Left(g), Kind::Right(g)].into_iter().enumerate() {
            for r in top..=bottom {
                let v = vs.len();
                vs.push(Vertex {
                    cross: 0.0,
                    along: 0.0,
                    rank: r,
                    up: Vec::new(),
                    down: Vec::new(),
                    kind,
                    group: Some(g),
                });
                if let Some(&above) = sides[g][side].last() {
                    vs[above].down.push(v);
                    vs[v].up.push(above);
                }
                sides[g][side].push(v);
            }
        }
    }
    // 框的边距：标题那边多留一条标题的高度。上下走向的图标题在层的方向上（自下往上的图
    // 在末尾那头），左右走向的在同一层的方向上（左边框那侧，转成屏幕坐标是上边）。
    let pad = s * 0.8;
    let band: Vec<f32> = titles
        .iter()
        .map(|&h| if h > 0.0 { h + s * 0.4 } else { 0.0 })
        .collect();
    let lead_left: Vec<f32> = (0..groups)
        .map(|g| pad + if vertical { 0.0 } else { band[g] })
        .collect();
    let lead_start: Vec<f32> = (0..groups)
        .map(|g| pad + if dir == Dir::Down { band[g] } else { 0.0 })
        .collect();
    let lead_end: Vec<f32> = (0..groups)
        .map(|g| pad + if dir == Dir::Up { band[g] } else { 0.0 })
        .collect();

    // 4. 每层的顺序：按邻居的平均位置排，来回多轮，留交叉最少的。
    let ranks = vs.iter().map(|v| v.rank).max().unwrap_or(0) + 1;
    let mut layers: Vec<Vec<usize>> = vec![Vec::new(); ranks];
    for (i, v) in vs.iter().enumerate() {
        layers[v.rank].push(i);
    }
    let mut pos: Vec<f32> = (0..vs.len()).map(|v| v as f32).collect();
    for layer in &mut layers {
        *layer = arrange(layer, &pos, &vs, &tree, None);
        for (k, &v) in layer.iter().enumerate() {
            pos[v] = k as f32;
        }
    }
    let mut best = layers.clone();
    let mut best_crossings = crossings(&layers, &vs, &pos);
    // 24 轮排序（往下、往上交替）：再多交叉数不再下降。
    for round in 0..24 {
        let downward = round % 2 == 0;
        let range: Vec<usize> = if downward {
            (1..ranks).collect()
        } else {
            (0..ranks.saturating_sub(1)).rev().collect()
        };
        for r in range {
            let mut key = pos.clone();
            for &v in &layers[r] {
                let near = if downward { &vs[v].up } else { &vs[v].down };
                if !near.is_empty() && !vs[v].border() {
                    key[v] = near.iter().map(|&u| pos[u]).sum::<f32>() / near.len() as f32;
                }
            }
            layers[r] = arrange(&layers[r], &key, &vs, &tree, None);
            for (k, &v) in layers[r].iter().enumerate() {
                pos[v] = k as f32;
            }
        }
        transpose(&mut layers, &mut pos, &vs, round % 4 == 1);
        let c = crossings(&layers, &vs, &pos);
        if c < best_crossings {
            best_crossings = c;
            best = layers.clone();
        }
    }
    let mut layers = best;
    // 各层分别排序，同级的两个子图在不同的层中先后可能相反，此时二者的框无法分开。按各子图
    // 在所跨各层中的平均位置（占该层宽度的比例）定出先后，各层都按它排列。
    if groups > 0 {
        let mut place = vec![(0f32, 0usize); groups];
        for layer in &layers {
            for (k, &v) in layer.iter().enumerate() {
                if let Kind::Left(g) = vs[v].kind {
                    place[g].0 += k as f32 / layer.len() as f32;
                    place[g].1 += 1;
                }
            }
        }
        let rank_of: Vec<f32> = (place.iter())
            .map(|&(sum, count)| sum / count.max(1) as f32)
            .collect();
        for layer in &mut layers {
            let key: Vec<f32> = {
                let mut key = vec![0f32; vs.len()];
                for (k, &v) in layer.iter().enumerate() {
                    key[v] = k as f32;
                }
                key
            };
            *layer = arrange(layer, &key, &vs, &tree, Some(&rank_of));
        }
    }

    // 5. 横坐标：先挨着排，再按邻居的平均位置迭代几轮，保持顺序和间距；最后把每个子图的
    // 边框点拉成一条竖线。
    let gap = |a: &Vertex, b: &Vertex| {
        let space = match (a.kind, b.kind) {
            (Kind::Real, Kind::Real) => s * 2.5,
            (Kind::Left(g), _) => lead_left[g],
            (_, Kind::Right(_)) => pad,
            _ => s * 0.8,
        };
        (a.cross + b.cross) / 2.0 + space
    };
    let mut x = vec![0f32; vs.len()];
    for layer in &layers {
        let mut at = 0.0;
        for (k, &v) in layer.iter().enumerate() {
            if k > 0 {
                at += gap(&vs[layer[k - 1]], &vs[v]);
            }
            x[v] = at;
        }
    }
    // 16 轮拉坐标（取自调参）：最后 4 轮同时参考上下两边的邻居。
    for round in 0..16 {
        let both = round >= 12;
        let downward = round % 2 == 0;
        let order: Vec<usize> = if downward {
            (0..ranks).collect()
        } else {
            (0..ranks).rev().collect()
        };
        for r in order {
            let layer = &layers[r];
            if layer.is_empty() {
                continue;
            }
            let want: Vec<f32> = layer
                .iter()
                .enumerate()
                .map(|(k, &v)| {
                    // 边框点贴着框里挨着它的点，不向其他方向偏移。
                    match vs[v].kind {
                        Kind::Left(_) if k + 1 < layer.len() => {
                            return x[layer[k + 1]] - gap(&vs[v], &vs[layer[k + 1]]);
                        }
                        Kind::Right(_) if k > 0 => {
                            return x[layer[k - 1]] + gap(&vs[layer[k - 1]], &vs[v]);
                        }
                        _ => {}
                    }
                    let mut near: Vec<usize> = Vec::new();
                    if downward || both {
                        near.extend(&vs[v].up);
                    }
                    if !downward || both {
                        near.extend(&vs[v].down);
                    }
                    if near.is_empty() {
                        x[v]
                    } else {
                        near.iter().map(|&u| x[u]).sum::<f32>() / near.len() as f32
                    }
                })
                .collect();
            let m = layer.len();
            let mut l = want.clone();
            for k in 1..m {
                l[k] = l[k].max(l[k - 1] + gap(&vs[layer[k - 1]], &vs[layer[k]]));
            }
            let mut rr = want;
            for k in (0..m.saturating_sub(1)).rev() {
                rr[k] = rr[k].min(rr[k + 1] - gap(&vs[layer[k]], &vs[layer[k + 1]]));
            }
            for k in 0..m {
                x[layer[k]] = (l[k] + rr[k]) / 2.0;
            }
        }
    }
    if groups > 0 {
        // 12 轮（取自调参）：拉齐边框与推开邻居互相影响，多迭代几次才能收敛。
        for _ in 0..12 {
            for [lefts, rights] in &sides {
                let l = lefts.iter().map(|&v| x[v]).fold(f32::MAX, f32::min);
                let r = rights.iter().map(|&v| x[v]).fold(f32::MIN, f32::max);
                lefts.iter().for_each(|&v| x[v] = l);
                rights.iter().for_each(|&v| x[v] = r);
            }
            // 对齐后的边框可能与相邻的点重叠。保持顺序，先从右向左把重叠的点向左推开，
            // 再从左向右向右推开；推开时不移动对侧的边框：框只向外扩大，框外的点留在框外。
            // 若同时移动对侧边框，各层的边框不再对齐，框外的点可能落入框内。
            for layer in &layers {
                for k in (1..layer.len()).rev() {
                    let (a, b) = (layer[k - 1], layer[k]);
                    if !matches!(vs[a].kind, Kind::Right(_)) {
                        x[a] = x[a].min(x[b] - gap(&vs[a], &vs[b]));
                    }
                }
                for k in 1..layer.len() {
                    let (a, b) = (layer[k - 1], layer[k]);
                    if !matches!(vs[b].kind, Kind::Left(_)) {
                        x[b] = x[b].max(x[a] + gap(&vs[a], &vs[b]));
                    }
                }
            }
        }
        // 上面的推开不移动右边框左侧的点和左边框本身，一个子图的右边框紧邻另一个子图的左边框
        // 时二者都不动，框仍可能相交。这里只向右移动：各层补足间距，同一子图的边框取各层中
        // 最靠右的位置。各层中同级子图的先后一致，坐标只增不减，轮数不超过点数。
        for _ in 0..vs.len() {
            let mut moved = false;
            for layer in &layers {
                for k in 1..layer.len() {
                    let (a, b) = (layer[k - 1], layer[k]);
                    let least = x[a] + gap(&vs[a], &vs[b]);
                    if x[b] < least - SETTLED {
                        x[b] = least;
                        moved = true;
                    }
                }
            }
            for side in sides.iter().flatten() {
                let far = side.iter().map(|&v| x[v]).fold(f32::MIN, f32::max);
                for &v in side {
                    moved |= x[v] < far - SETTLED;
                    x[v] = far;
                }
            }
            if !moved {
                break;
            }
        }
    }

    // 6. 竖坐标：每层按最高的项，层之间留相同的间距，子图开始、结束的地方再加上框的边距。
    let thick: Vec<f32> = layers
        .iter()
        .map(|l| l.iter().map(|&v| vs[v].along).fold(0.0, f32::max))
        .collect();
    let chain = |g: usize, lead: &[f32], end: bool| {
        let edge = |h: usize| span[h].map(|(a, b)| if end { b } else { a });
        let mut total = 0.0;
        let mut at = Some(g);
        while let Some(h) = at.filter(|&h| edge(h) == edge(g)) {
            total += lead[h];
            at = tree.parent[h];
        }
        total
    };
    let mut before = vec![0f32; ranks];
    let mut after = vec![0f32; ranks];
    for (g, sp) in span.iter().enumerate() {
        if let Some((top, bottom)) = *sp {
            before[top] = before[top].max(chain(g, &lead_start, false));
            after[bottom] = after[bottom].max(chain(g, &lead_end, true));
        }
    }
    let rank_gap = s * 1.4;
    let mut y = vec![0f32; ranks];
    let mut at = thick.first().copied().unwrap_or(0.0) / 2.0 + before[0];
    for r in 0..ranks {
        if r > 0 {
            let more = room.get(r - 1).copied().unwrap_or(0.0).max(0.0);
            at += thick[r - 1] / 2.0 + after[r - 1] + rank_gap + more + before[r] + thick[r] / 2.0;
        }
        y[r] = at;
    }
    let along = at + thick.last().copied().unwrap_or(0.0) / 2.0 + after[ranks - 1];

    // 子图的框：里面的点（真节点、连线经过的点）的外框加上边距，从最里面的子图往外算。
    let mut boxes = vec![[f32::MAX, f32::MAX, f32::MIN, f32::MIN]; groups];
    let grow = |b: &mut [f32; 4], r: [f32; 4]| {
        *b = [
            b[0].min(r[0]),
            b[1].min(r[1]),
            b[2].max(r[2]),
            b[3].max(r[3]),
        ];
    };
    for (v, vertex) in vs.iter().enumerate() {
        if vertex.border() {
            continue;
        }
        let (cx, cy) = (x[v], y[vertex.rank]);
        let r = [
            cx - vertex.cross / 2.0,
            cy - vertex.along / 2.0,
            cx + vertex.cross / 2.0,
            cy + vertex.along / 2.0,
        ];
        for g in tree.path(vertex.group) {
            grow(&mut boxes[g], r);
        }
    }
    let mut inner_first: Vec<usize> = (0..groups).collect();
    inner_first.sort_by_key(|&g| std::cmp::Reverse(tree.path(Some(g)).len()));
    for g in inner_first {
        let b = boxes[g];
        if b[0] > b[2] {
            continue;
        }
        let b = [
            b[0] - lead_left[g],
            b[1] - lead_start[g],
            b[2] + pad,
            b[3] + lead_end[g],
        ];
        boxes[g] = b;
        if let Some(p) = tree.parent[g] {
            grow(&mut boxes[p], b);
        }
    }

    let min = vs
        .iter()
        .enumerate()
        .map(|(i, v)| x[i] - v.cross / 2.0)
        .chain(boxes.iter().filter(|b| b[0] <= b[2]).map(|b| b[0]))
        .fold(f32::MAX, f32::min);
    let max = vs
        .iter()
        .enumerate()
        .map(|(i, v)| x[i] + v.cross / 2.0)
        .chain(boxes.iter().filter(|b| b[0] <= b[2]).map(|b| b[2]))
        .fold(f32::MIN, f32::max);
    for b in &mut boxes {
        b[0] -= min;
        b[2] -= min;
    }
    let center = |v: usize| (x[v] - min, y[vs[v].rank]);
    // 连到自己的线没有路线可排，留一条空的。
    let mut routes: Vec<Option<Route>> =
        f.edges.iter().map(|e| (e.from == e.to).then(|| Route { points: Vec::new(), label: None, group: None, around: false })).collect();
    for Chain { edge: k, points: chain, label_at, group } in chains {
        let mut points: Vec<(f32, f32)> = chain.iter().map(|&v| center(v)).collect();
        if reversed[k] {
            points.reverse();
        }
        routes[k] = Some(Route { points, label: label_at.map(center), group, around: false });
    }
    let shifted: Vec<f32> = x.iter().map(|x| x - min).collect();
    let placed = around::Placed { vs: &vs, x: &shifted, y: &y };
    let right = around::back_edges(f, &reversed, &placed, labels, vertical, s, &mut routes, max - min);
    Plan {
        centers: (0..n).map(center).collect(),
        routes,
        boxes,
        rows: (0..ranks)
            .map(|r| Row {
                center: y[r],
                top: y[r] - thick[r] / 2.0,
                bottom: y[r] + thick[r] / 2.0,
                clear: (before[r], after[r]),
            })
            .collect(),
        cross: right.max(0.0),
        along,
    }
}

mod around;
mod graph;
mod order;
mod plan;
mod ranking;
use graph::*;
use order::*;
pub(crate) use plan::*;
use ranking::ranks;

#[cfg(test)]
mod tests;
