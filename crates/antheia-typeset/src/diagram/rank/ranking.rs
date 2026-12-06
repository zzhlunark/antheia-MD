//! 去环与分层。

use antheia_md::mermaid::Flow;

/// 一条参与分层的边：(连线序号, 上端, 下端, 跨几层)。回头的边已经反过来。
pub(super) type Edge = (usize, usize, usize, usize);

/// 去掉环、按最长路径分层，返回参与分层的边和各节点所在的层。
/// 第三项标出哪些连线被反过来了。
pub(super) fn ranks(f: &Flow) -> (Vec<Edge>, Vec<usize>, Vec<bool>) {
    let n = f.nodes.len();
    // 1. 去掉环：深度优先，回头的边反过来。
    let mut out_edges: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (k, e) in f.edges.iter().enumerate() {
        if e.from != e.to {
            out_edges[e.from].push(k);
        }
    }
    let mut reversed = vec![false; f.edges.len()];
    let mut state = vec![0u8; n];
    for root in 0..n {
        if state[root] != 0 {
            continue;
        }
        let mut stack = vec![(root, 0usize)];
        state[root] = 1;
        while let Some(&mut (v, ref mut next)) = stack.last_mut() {
            if let Some(&k) = out_edges[v].get(*next) {
                *next += 1;
                let w = f.edges[k].to;
                match state[w] {
                    0 => {
                        state[w] = 1;
                        stack.push((w, 0));
                    }
                    1 => reversed[k] = true,
                    _ => {}
                }
            } else {
                state[v] = 2;
                stack.pop();
            }
        }
    }
    let dag: Vec<Edge> = f
        .edges
        .iter()
        .enumerate()
        .filter(|(_, e)| e.from != e.to)
        .map(|(k, e)| {
            let (a, b) = if reversed[k] {
                (e.to, e.from)
            } else {
                (e.from, e.to)
            };
            (k, a, b, e.span.max(1) * 2)
        })
        .collect();
    // 2. 分层：最长路径；只有出边的节点再往下挪，挨着它连到的节点。
    let mut indegree = vec![0usize; n];
    for &(_, _, b, _) in &dag {
        indegree[b] += 1;
    }
    let mut order: Vec<usize> = (0..n).filter(|&v| indegree[v] == 0).collect();
    let mut i = 0;
    let mut left = indegree.clone();
    while i < order.len() {
        let v = order[i];
        for &(_, a, b, _) in &dag {
            if a == v {
                left[b] -= 1;
                if left[b] == 0 {
                    order.push(b);
                }
            }
        }
        i += 1;
    }
    let mut rank = vec![0usize; n];
    for &v in &order {
        for &(_, a, b, len) in &dag {
            if a == v {
                rank[b] = rank[b].max(rank[v] + len);
            }
        }
    }
    for &v in order.iter().rev() {
        if indegree[v] == 0 {
            let lowest = dag
                .iter()
                .filter(|e| e.1 == v)
                .map(|&(_, _, b, len)| rank[b].saturating_sub(len))
                .min();
            if let Some(lowest) = lowest {
                rank[v] = rank[v].max(lowest);
            }
        }
    }
    (dag, rank, reversed)
}
