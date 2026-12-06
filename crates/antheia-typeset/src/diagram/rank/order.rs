// 移植自 Winc（Apache-2.0），原文件 crates/winc-typeset/src/diagram/rank.rs；按职责拆分。

use super::*;

/// 按邻居的平均位置排完以后再挨个看：同一个子图里挨着的两项（一个点，或者一整个子图的块）
/// 换个位置交叉更少时就换，直到换不动。
///
/// `explore` 时交叉一样多也换：平均位置相同的两项排不出先后，换一换可能让别的层排得更
/// 好；最后留交叉最少的那次，不会变差。
pub(crate) fn transpose(layers: &mut [Vec<usize>], pos: &mut [f32], vs: &[Vertex], explore: bool) {
    // `u` 在 `v` 左边时，两个点连出去的线交叉几次（上下两边都算）。
    let cost = |u: usize, v: usize, pos: &[f32]| {
        let mut total = 0;
        for (a, b) in [(&vs[u].up, &vs[v].up), (&vs[u].down, &vs[v].down)] {
            for &x in a {
                total += b.iter().filter(|&&y| pos[x] > pos[y]).count();
            }
        }
        total
    };
    let block_cost = |a: &[usize], b: &[usize], pos: &[f32]| {
        a.iter()
            .flat_map(|&u| b.iter().map(move |&v| (u, v)))
            .filter(|&(u, v)| !vs[u].border() && !vs[v].border())
            .map(|(u, v)| cost(u, v, pos))
            .sum::<usize>()
    };
    // 最多 8 轮：一轮下来没有改进就停。
    for _ in 0..8 {
        let mut improved = false;
        for layer in layers.iter_mut() {
            let mut start = 0;
            while let Some((a, b)) = next_pair(layer, vs, start) {
                let (left, right) = (&layer[a.clone()], &layer[b.clone()]);
                let (now, swapped) = (block_cost(left, right, pos), block_cost(right, left, pos));
                if swapped < now || (explore && swapped == now && swapped > 0) {
                    let moved: Vec<usize> = right.iter().chain(left).copied().collect();
                    layer.splice(a.start..b.end, moved);
                    for k in a.start..b.end {
                        pos[layer[k]] = k as f32;
                    }
                    improved |= swapped < now;
                }
                start = a.start + 1;
            }
        }
        if !improved {
            break;
        }
    }
}

/// 这一层从 `from` 往后第一对挨着的同级项（同一个子图里的一个点或者一整个子图的块），
/// 返回它们各自的范围。
pub(crate) fn next_pair(
    layer: &[usize],
    vs: &[Vertex],
    from: usize,
) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>)> {
    // 从 `k` 开始的一项到哪里为止：子图的块到它的右边框为止；碰到右边框说明这一级完了。
    let item = |k: usize| -> Option<std::ops::Range<usize>> {
        match vs[*layer.get(k)?].kind {
            Kind::Right(_) => None,
            Kind::Left(g) => {
                let end = (k..layer.len()).find(|&e| vs[layer[e]].kind == Kind::Right(g))?;
                Some(k..end + 1)
            }
            _ => Some(k..k + 1),
        }
    };
    for k in from..layer.len() {
        if let Some(a) = item(k)
            && let Some(b) = item(a.end)
        {
            return Some((a, b));
        }
    }
    None
}

/// 相邻两层之间连线的交叉数（不算边框点之间的线）。
pub(crate) fn crossings(layers: &[Vec<usize>], vs: &[Vertex], pos: &[f32]) -> usize {
    let mut total = 0;
    for layer in layers {
        let segments: Vec<(f32, f32)> = layer
            .iter()
            .filter(|&&v| !vs[v].border())
            .flat_map(|&v| vs[v].down.iter().map(move |&w| (pos[v], pos[w])))
            .collect();
        for (i, a) in segments.iter().enumerate() {
            for b in &segments[i + 1..] {
                if (a.0 - b.0) * (a.1 - b.1) < 0.0 {
                    total += 1;
                }
            }
        }
    }
    total
}
