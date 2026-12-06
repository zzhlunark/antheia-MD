// 移植自 Winc（Apache-2.0），原文件 crates/winc-typeset/src/diagram/rank.rs；按职责拆分。

use super::*;

/// 两个坐标相差不超过该值时视为相等（逻辑像素），远小于一个物理像素。
pub(crate) const SETTLED: f32 = 0.01;

/// 布局里的点是什么。
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    /// 图中声明的节点。
    Real,
    /// 跨层的连线经过的虚节点。
    Dummy,
    /// 子图在这一层的左、右边框。
    Left(usize),
    Right(usize),
}

/// 分层布局中的一个点。
pub(crate) struct Vertex {
    /// 横向（同层里）占多宽、竖向占多高。
    pub(super) cross: f32,
    pub(super) along: f32,
    /// 层号，从 0 起，从上往下（或从左往右）。
    pub(super) rank: usize,
    /// 上一层、下一层连着的点。
    pub(super) up: Vec<usize>,
    pub(super) down: Vec<usize>,
    /// 这个点是真节点、虚节点还是子图的边框点。
    pub(super) kind: Kind,
    /// 在哪个子图里（最内层）。
    pub(super) group: Option<usize>,
}

impl Vertex {
    pub(crate) fn border(&self) -> bool {
        matches!(self.kind, Kind::Left(_) | Kind::Right(_))
    }
}

/// 一条边经过的真节点与虚节点；去除环时反转的边按反转后的方向排列。
pub(crate) struct Chain {
    /// 边在 `Flow::edges` 中的下标。
    pub(super) edge: usize,
    /// 从起点到终点依次经过的点在 `vs` 中的下标。
    pub(super) points: Vec<usize>,
    /// 中间一层的虚节点在 `vs` 中的下标，连线有文字时放置文字；没有中间层时为 `None`。
    pub(super) label_at: Option<usize>,
    /// 连线文字所在的最内层子图，同 [`Route::group`]。
    pub(super) group: Option<usize>,
}

/// 子图之间的包含关系。
pub(crate) struct Tree {
    /// 各子图直接的父级；最外层子图为 `None`。
    pub(super) parent: Vec<Option<usize>>,
    /// 各子图直接包含的子图；最后一项是不在任何子图里的。
    pub(super) children: Vec<Vec<usize>>,
    /// 各节点在哪个子图里（最内层）。
    pub(super) home: Vec<Option<usize>>,
}

impl Tree {
    /// 按成员关系建出子图的包含树。
    pub(crate) fn new(f: &Flow) -> Tree {
        let g = f.groups.len();
        let len = |h: usize| f.groups[h].members.len();
        let inside = |a: usize, b: usize| {
            f.groups[a]
                .members
                .iter()
                .all(|m| f.groups[b].members.binary_search(m).is_ok())
        };
        // 一样大、成员相同的两个子图，先写的算外层。
        let outer = |b: usize, a: usize| len(b) > len(a) || (len(b) == len(a) && b < a);
        let parent: Vec<Option<usize>> = (0..g)
            .map(|a| {
                (0..g)
                    .filter(|&b| b != a && outer(b, a) && inside(a, b))
                    .min_by_key(|&b| (len(b), std::cmp::Reverse(b)))
            })
            .collect();
        let mut children = vec![Vec::new(); g + 1];
        for (a, p) in parent.iter().enumerate() {
            children[p.unwrap_or(g)].push(a);
        }
        let home = (0..f.nodes.len())
            .map(|v| {
                (0..g)
                    .filter(|&h| f.groups[h].members.binary_search(&v).is_ok())
                    .min_by_key(|&h| (len(h), std::cmp::Reverse(h)))
            })
            .collect();
        Tree {
            parent,
            children,
            home,
        }
    }

    /// 从最外面到 `g` 的一串子图。
    pub(crate) fn path(&self, g: Option<usize>) -> Vec<usize> {
        let mut path: Vec<usize> = std::iter::successors(g, |&h| self.parent[h]).collect();
        path.reverse();
        path
    }

    /// 包含 `a`、`b` 的最内层共同子图。
    pub(crate) fn common(&self, a: Option<usize>, b: Option<usize>) -> Option<usize> {
        let (pa, pb) = (self.path(a), self.path(b));
        pa.iter()
            .zip(&pb)
            .take_while(|(x, y)| x == y)
            .last()
            .map(|(x, _)| *x)
    }
}

/// 一层的顺序：按 `key` 排，同一个子图里的排在一起，左右是它的边框点。
///
/// 给出 `rank_of`（各子图在同级子图中的先后）时，同级的子图之间按它排列，占据原先由子图
/// 占据的位置：各层中同级子图的先后因此一致，子图的框才能互不相交。
pub(crate) fn arrange(
    layer: &[usize],
    key: &[f32],
    vs: &[Vertex],
    tree: &Tree,
    rank_of: Option<&[f32]>,
) -> Vec<usize> {
    let root = tree.children.len() - 1;
    let mut direct = vec![Vec::new(); root + 1];
    let mut borders = vec![(None, None); root];
    for &v in layer {
        match vs[v].kind {
            Kind::Left(g) => borders[g].0 = Some(v),
            Kind::Right(g) => borders[g].1 = Some(v),
            _ => direct[vs[v].group.unwrap_or(root)].push(v),
        }
    }
    /// 一项：排序用的值、包含的点，以及它是哪个子图的块（单个点为 `None`）。
    type Item = (f32, Vec<usize>, Option<usize>);
    pub(crate) fn block(
        g: usize,
        key: &[f32],
        tree: &Tree,
        direct: &[Vec<usize>],
        borders: &[(Option<usize>, Option<usize>)],
        rank_of: Option<&[f32]>,
    ) -> Option<(f32, Vec<usize>)> {
        let mut items: Vec<Item> = (direct[g].iter())
            .map(|&v| (key[v], vec![v], None))
            .collect();
        for &h in &tree.children[g] {
            let inner = block(h, key, tree, direct, borders, rank_of);
            items.extend(inner.map(|(k, points)| (k, points, Some(h))));
        }
        let (left, right) = borders.get(g).copied().unwrap_or((None, None));
        if items.is_empty() && left.is_none() {
            return None;
        }
        items.sort_by(|a, b| a.0.total_cmp(&b.0));
        if let Some(rank_of) = rank_of {
            let slots: Vec<usize> = (0..items.len()).filter(|&i| items[i].2.is_some()).collect();
            let mut blocks: Vec<Item> = slots.iter().map(|&i| items[i].clone()).collect();
            let at = |item: &Item| item.2.map_or(0.0, |h| rank_of[h]);
            blocks.sort_by(|a, b| at(a).total_cmp(&at(b)).then(a.2.cmp(&b.2)));
            for (slot, block) in slots.into_iter().zip(blocks) {
                items[slot] = block;
            }
        }
        let k = if items.is_empty() {
            left.map_or(0.0, |v| key[v])
        } else {
            items.iter().map(|i| i.0).sum::<f32>() / items.len() as f32
        };
        let mut out: Vec<usize> = left.into_iter().collect();
        out.extend(items.into_iter().flat_map(|i| i.1));
        out.extend(right);
        Some((k, out))
    }
    block(root, key, tree, &direct, &borders, rank_of).map_or_else(Vec::new, |b| b.1)
}
