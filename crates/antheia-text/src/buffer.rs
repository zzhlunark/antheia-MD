//! 正文缓冲：Rope + 代次 + 选区 + 撤销历史。

use std::borrow::Cow;
use std::ops::Range;

use ropey::Rope;

use crate::history::{Committed, EditKind, History};
use crate::{Edit, Selection, Transaction};

/// 一次修改的结果：下游（解析、排版）据此只重算受影响的部分。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Applied {
    /// 编辑前受影响的区间。
    pub old: Range<usize>,
    /// 编辑后对应的区间。
    pub new: Range<usize>,
    /// 修改后的代次。
    pub generation: u64,
}

/// 正文缓冲。
pub struct Buffer {
    pub(crate) rope: Rope,
    generation: u64,
    selection: Selection,
    history: History,
}

impl Buffer {
    /// 以 `text` 为初始正文（不进撤销历史）。
    pub fn new(text: &str) -> Self {
        Self { rope: Rope::from_str(text), generation: 0, selection: Selection::default(), history: History::default() }
    }

    /// 正文字节数。
    pub fn len(&self) -> usize {
        self.rope.len_bytes()
    }

    /// 是否为空。
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 代次：每次修改 +1，异步结果交付前据此核对。
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// 底层 Rope（只读）。
    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    /// 全文（O(n)，只在保存、导出这类整篇操作里用）。
    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// `range` 的文字；不跨 Rope 块时不分配。
    pub fn slice(&self, range: Range<usize>) -> Cow<'_, str> {
        let end = self.floor_boundary(range.end);
        let start = self.floor_boundary(range.start.min(end));
        self.rope.byte_slice(start..end).into()
    }

    /// 当前选区。
    pub fn selection(&self) -> Selection {
        self.selection
    }

    /// 设置选区（两端钳到字符边界）；结束撤销合并。
    pub fn set_selection(&mut self, sel: Selection) {
        let sel = sel.map(|o| self.floor_boundary(o));
        if sel != self.selection {
            self.history.seal();
        }
        self.selection = sel;
    }

    /// 撤销历史。
    pub fn history(&mut self) -> &mut History {
        &mut self.history
    }

    /// 应用事务并记入撤销历史；`kind` 决定能否与上一步合并。无改动时返回 `None`。
    pub fn apply(&mut self, tx: Transaction, kind: EditKind) -> Option<Applied> {
        let before = self.selection;
        let (applied, inverse) = self.apply_raw(&tx)?;
        let after = self.selection;
        self.history.push(Committed { forward: tx.edits.clone(), inverse, before, after, kind });
        Some(applied)
    }

    /// 撤销一步；无可撤销时返回 `None`。
    pub fn undo(&mut self) -> Option<Applied> {
        let step = self.history.pop_undo()?;
        let tx = Transaction::new(step.inverse.clone()).with_selection(step.before);
        let (applied, _) = self.apply_raw(&tx)?;
        self.history.push_redo(step);
        Some(applied)
    }

    /// 重做一步。
    pub fn redo(&mut self) -> Option<Applied> {
        let step = self.history.pop_redo()?;
        let tx = Transaction::new(step.forward.clone()).with_selection(step.after);
        let (applied, _) = self.apply_raw(&tx)?;
        self.history.push_undone(step);
        Some(applied)
    }

    /// 替换正文但不进历史（文件重新加载）。清空历史。
    pub fn reset(&mut self, text: &str) {
        self.rope = Rope::from_str(text);
        self.generation += 1;
        self.selection = Selection::caret(0);
        self.history = History::default();
    }

    /// 应用事务，返回结果与逆向编辑（逆向编辑的坐标是编辑后正文的坐标）。
    fn apply_raw(&mut self, tx: &Transaction) -> Option<(Applied, Vec<Edit>)> {
        if tx.is_empty() {
            if let Some(sel) = tx.selection {
                self.selection = sel.map(|o| o.min(self.len()));
            }
            return None;
        }
        let old_first = tx.edits[0].range.start;
        let old_last = tx.edits.last().map_or(0, |e| e.range.end);
        let mut inverse = Vec::with_capacity(tx.edits.len());
        let mut shift: isize = 0;
        for e in &tx.edits {
            let start = (e.range.start as isize + shift) as usize;
            let old_text = self.slice(e.range.clone()).into_owned();
            inverse.push(Edit::replace(start..start + e.text.len(), old_text));
            shift += e.delta();
        }
        for e in tx.edits.iter().rev() {
            let (s, t) = (self.rope.byte_to_char(e.range.start), self.rope.byte_to_char(e.range.end));
            self.rope.remove(s..t);
            self.rope.insert(s, &e.text);
        }
        let new_end = (old_last as isize + shift) as usize;
        self.selection = match tx.selection {
            Some(sel) => sel.map(|o| self.floor_boundary(o)),
            None => self.selection.map(|o| tx.map_offset(o, true)),
        };
        self.generation += 1;
        let applied = Applied { old: old_first..old_last, new: old_first..new_end, generation: self.generation };
        Some((applied, inverse))
    }
}
