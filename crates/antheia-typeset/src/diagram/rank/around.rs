//! 回头的连线（去环时反转的边）绕到图的一侧走。
//!
//! 按层排好的图里，回头的线如果也走层与层之间的空隙，会和往前的线挤在同一段里、箭头对着箭头。
//! 这里让它从起点的侧面出来，沿所有节点外侧的一条竖线走回终点所在的层，再从终点的侧面进去，
//! 和常见的流程图画法一样。两端都要是本层最靠外的节点，侧面出来的短线才不会穿过别的节点；
//! 不满足时保持原来的走法。几条回头线跨过的层重叠时各占一条竖线，跨得短的在里面。

use super::*;

/// 竖线离最外侧的点的距离、相邻两条竖线的间距，以字号为单位。
const CLEAR: f32 = 1.2;
const PITCH: f32 = 1.0;

/// 坐标已平移好的布局：各点的位置与大小。
pub(super) struct Placed<'a> {
    pub(super) vs: &'a [Vertex],
    /// 各点的横坐标（已减去最左端）。
    pub(super) x: &'a [f32],
    /// 各层的纵坐标。
    pub(super) y: &'a [f32],
}

/// 给能绕到侧面的回头线排出路线，写进 `routes`；返回排完后图的右端（横坐标）。
pub(super) fn back_edges(
    f: &Flow,
    reversed: &[bool],
    at: &Placed<'_>,
    labels: &[Label],
    vertical: bool,
    s: f32,
    routes: &mut [Option<Route>],
    right: f32,
) -> f32 {
    let Placed { vs, x, y } = *at;
    let edge = |v: usize| x[v] + vs[v].cross / 2.0;
    // 本层最靠右的真节点。
    let outermost = |v: usize| {
        (vs.iter().enumerate())
            .filter(|(i, w)| *i != v && w.rank == vs[v].rank && w.kind == Kind::Real)
            .all(|(i, _)| edge(i) <= edge(v) + SETTLED)
    };
    let mut backs: Vec<(usize, usize, usize)> = (0..f.edges.len())
        .filter(|&k| reversed[k])
        .filter(|&k| {
            let e = &f.edges[k];
            e.from != e.to && outermost(e.from) && outermost(e.to)
        })
        .map(|k| {
            let (a, b) = (vs[f.edges[k].from].rank, vs[f.edges[k].to].rank);
            (k, a.min(b), a.max(b))
        })
        .collect();
    backs.sort_by_key(|&(k, lo, hi)| (hi - lo, k));
    let mut lanes: Vec<(usize, usize, f32)> = Vec::new();
    let mut far = right;
    for (k, lo, hi) in backs {
        let nodes = (0..vs.len()).filter(|&v| (lo..=hi).contains(&vs[v].rank)).map(edge).fold(f32::MIN, f32::max);
        let inner = (lanes.iter())
            .filter(|&&(a, b, _)| a <= hi && lo <= b)
            .map(|&(.., lane)| lane + s * PITCH)
            .fold(f32::MIN, f32::max);
        let lane = (nodes + s * CLEAR).max(inner);
        lanes.push((lo, hi, lane));
        let e = &f.edges[k];
        let (from, to) = (e.from, e.to);
        let (ya, yb) = (y[vs[from].rank], y[vs[to].rank]);
        let label = (!e.label.is_empty()).then(|| (lane, (ya + yb) / 2.0));
        let half = labels.get(k).filter(|_| label.is_some()).map_or(0.0, |l| {
            (if vertical { l.w + s * 0.6 } else { l.h + s * 0.4 }) / 2.0
        });
        far = far.max(lane + half.max(s * 0.2));
        let group = routes[k].as_ref().and_then(|r| r.group);
        routes[k] = Some(Route {
            points: vec![(edge(from), ya), (lane, ya), (lane, yb), (edge(to), yb)],
            label,
            group,
            around: true,
        });
    }
    far
}
