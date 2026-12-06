//! 标记整体跨过：可编辑视图里，光标所在段落的 `**`、`` ` ``、`](网址)`、HTML 标签这些标记各算
//! 一个整体。方向键一下跨过，点击落在标记中间时靠到近的一边，退格、删除跨过标记去删文字；
//! 粗体里的字删光时，两边空下来的标记一起去掉。源码模式里一切照原样逐字。

use std::ops::Range;

use antheia_text::{Edit, EditKind, Selection, Transaction};

use crate::Engine;

/// 删空之后要一并去掉的成对标记，长的在前。
const PAIRS: [&str; 7] = ["**", "__", "~~", "==", "*", "_", "`"];

impl Engine {
    /// 光标所在段落里各段标记（相对文档）；源码模式、阅读模式、不在正文里时为空。
    pub(crate) fn atoms(&self) -> Vec<Range<usize>> {
        if self.source || !self.live {
            return Vec::new();
        }
        let Some(leaf) = self.live_leaf().filter(|l| l.prose && !l.table) else { return Vec::new() };
        let end = leaf.parsed_end.max(leaf.leaf.start).min(leaf.leaf.end);
        let text = self.buffer().slice(leaf.leaf.start..end).into_owned();
        antheia_md::reveal::markers(&text).into_iter().map(|r| r.start + leaf.leaf.start..r.end + leaf.leaf.start).collect()
    }

    /// 从 `at` 起按字符走一步，标记整个跨过。
    pub(crate) fn step_over_atoms(&self, at: usize, forward: bool) -> usize {
        let atoms = self.atoms();
        let b = self.buffer();
        let mut at = at;
        // 紧挨着的标记（`***` 收尾接着 `**` 开头）连着跨。
        let mut jumped = false;
        loop {
            let next = atoms.iter().find(|r| if forward { r.start == at } else { r.end == at });
            match next {
                Some(r) => {
                    at = if forward { r.end } else { r.start };
                    jumped = true;
                }
                None => break,
            }
        }
        if jumped {
            return at;
        }
        let step = if forward { b.next_char(at) } else { b.prev_char(at) };
        snap(&atoms, step, forward)
    }

    /// 点击等落在标记中间时靠到近的一边。
    pub fn snap_caret(&self, at: usize) -> usize {
        let atoms = self.atoms();
        match atoms.iter().find(|r| r.start < at && at < r.end) {
            Some(r) => if at - r.start <= r.end - at { r.start } else { r.end },
            None => at,
        }
    }

    /// 退格 / 删除碰到标记：跨过标记删它那一侧的字；删完粗体里最后一个字时连两边的标记一起
    /// 去掉。返回是否按标记处理了。
    pub(crate) fn delete_across_atoms(&mut self, forward: bool) -> bool {
        let at = self.buffer().selection().head;
        let atoms = self.atoms();
        let touching = atoms.iter().any(|r| if forward { r.start == at } else { r.end == at });
        if !touching {
            return self.drop_empty_pair_after(at, forward);
        }
        let mut edge = at;
        while let Some(r) = atoms.iter().find(|r| if forward { r.start == edge } else { r.end == edge }) {
            edge = if forward { r.end } else { r.start };
        }
        let b = self.buffer();
        let range = if forward { edge..b.next_char(edge) } else { b.prev_char(edge)..edge };
        // 标记那一侧已是行首、行尾：只把光标挪过去，接下来的退格照常并段。
        if range.is_empty() || b.slice(range.clone()).contains('\n') {
            self.set_selection(Selection::caret(edge));
            return true;
        }
        // 光标落到删掉的字原来的位置：删的是粗体里的字，接着打字仍是粗体。
        let hole = range.start;
        let caret = if forward { at } else { hole };
        let tx = Transaction::single(Edit::delete(range)).with_selection(Selection::caret(caret));
        self.apply(tx, EditKind::Delete);
        self.drop_empty_pair(hole);
        true
    }

    /// 普通删一个字；删完后如果光标两侧是一对空标记，一起去掉。
    fn drop_empty_pair_after(&mut self, at: usize, forward: bool) -> bool {
        let b = self.buffer();
        let range = if forward { at..b.next_char(at) } else { b.prev_char(at)..at };
        if range.is_empty() || self.atoms().is_empty() || self.buffer().slice(range.clone()).contains('\n') {
            return false;
        }
        let caret = range.start;
        let tx = Transaction::single(Edit::delete(range)).with_selection(Selection::caret(caret));
        self.apply(tx, EditKind::Delete);
        self.drop_empty_pair(caret);
        true
    }

    /// 光标两侧是一对空标记（`**|**`）时一起去掉，返回是否去掉了。
    fn drop_empty_pair(&mut self, at: usize) -> bool {
        let b = self.buffer();
        let around = |n: usize| (at >= n && at + n <= b.len()).then(|| (b.slice(at - n..at).into_owned(), b.slice(at..at + n).into_owned()));
        for m in PAIRS {
            if let Some((l, r)) = around(m.len())
                && l == m
                && r == m
            {
                let range = at - m.len()..at + m.len();
                let tx = Transaction::single(Edit::delete(range)).with_selection(Selection::caret(at - m.len()));
                self.apply(tx, EditKind::Delete);
                return true;
            }
        }
        false
    }
}

/// 落在标记中间时按走的方向推到标记那一头。
fn snap(atoms: &[Range<usize>], at: usize, forward: bool) -> usize {
    match atoms.iter().find(|r| r.start < at && at < r.end) {
        Some(r) => if forward { r.end } else { r.start },
        None => at,
    }
}
