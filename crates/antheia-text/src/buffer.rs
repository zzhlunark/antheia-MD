//! 正文缓冲：Rope + 代次 + 选区 + 撤销历史。

use std::borrow::Cow;
use std::ops::Range;

use ropey::Rope;

use crate::history::{Committed, EditKind, History};
use crate::{Edit, Selection, Transaction, TransactionError};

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
        Self {
            rope: Rope::from_str(text),
            generation: 0,
            selection: Selection::default(),
            history: History::default(),
        }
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

    /// 应用事务并记入撤销历史；`kind` 决定能否与上一步合并。无效事务不改变正文或历史。
    pub fn apply(&mut self, tx: Transaction, kind: EditKind) -> Option<Applied> {
        self.try_apply(tx, kind).ok().flatten()
    }

    /// 校验并应用事务。失败时正文、选区、代次和撤销历史均保持不变。
    pub fn try_apply(
        &mut self,
        tx: Transaction,
        kind: EditKind,
    ) -> Result<Option<Applied>, TransactionError> {
        let before = self.selection;
        let (applied, inverse) = self.apply_raw(&tx)?;
        let Some(applied) = applied else {
            return Ok(None);
        };
        self.history.push(Committed {
            forward: tx.edits.clone(),
            inverse,
            before,
            after: self.selection,
            kind,
        });
        Ok(Some(applied))
    }

    /// 撤销一步；无可撤销时返回 `None`。
    pub fn undo(&mut self) -> Option<Applied> {
        let step = self.history.pop_undo()?;
        let tx = Transaction::new(step.inverse.clone()).with_selection(step.before);
        let Ok((Some(applied), _)) = self.apply_raw(&tx) else {
            self.history.push_undone(step);
            return None;
        };
        self.history.push_redo(step);
        Some(applied)
    }

    /// 重做一步。
    pub fn redo(&mut self) -> Option<Applied> {
        let step = self.history.pop_redo()?;
        let tx = Transaction::new(step.forward.clone()).with_selection(step.after);
        let Ok((Some(applied), _)) = self.apply_raw(&tx) else {
            self.history.push_redo(step);
            return None;
        };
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

    /// 应用事务。先在共享 Rope 副本上完成校验与编辑，确认成功后才提交状态。
    fn apply_raw(
        &mut self,
        tx: &Transaction,
    ) -> Result<(Option<Applied>, Vec<Edit>), TransactionError> {
        if let Some(error) = tx.error.clone() {
            return Err(error);
        }
        if tx.is_empty() {
            if let Some(selection) = tx.selection {
                let selection = selection.map(|at| self.floor_boundary(at));
                if selection != self.selection {
                    self.history.seal();
                    self.selection = selection;
                }
            }
            return Ok((None, Vec::new()));
        }

        let old_len = self.len();
        let mut removed = 0usize;
        let mut inserted = 0usize;
        let mut previous: Option<Range<usize>> = None;
        for edit in &tx.edits {
            if edit.range.start > edit.range.end {
                return Err(TransactionError::ReversedRange(edit.range.clone()));
            }
            if edit.range.end > old_len {
                return Err(TransactionError::OutOfBounds {
                    range: edit.range.clone(),
                    len: old_len,
                });
            }
            for at in [edit.range.start, edit.range.end] {
                let char_index = self
                    .rope
                    .try_byte_to_char(at)
                    .expect("offset checked against length");
                if self.rope.char_to_byte(char_index) != at {
                    return Err(TransactionError::NotCharBoundary { at });
                }
            }
            if let Some(previous) = &previous
                && edit.range.start < previous.end
            {
                return Err(TransactionError::OverlappingEdits {
                    previous: previous.clone(),
                    next: edit.range.clone(),
                });
            }
            if previous
                .as_ref()
                .is_none_or(|previous| edit.range.end > previous.end)
            {
                previous = Some(edit.range.clone());
            }
            removed = removed
                .checked_add(edit.range.end - edit.range.start)
                .ok_or(TransactionError::SizeOverflow)?;
            inserted = inserted
                .checked_add(edit.text.len())
                .ok_or(TransactionError::SizeOverflow)?;
        }
        let new_len = old_len
            .checked_sub(removed)
            .and_then(|len| len.checked_add(inserted))
            .ok_or(TransactionError::SizeOverflow)?;
        let old_first = tx.edits[0].range.start;
        let old_last = tx.edits.last().expect("non-empty transaction").range.end;
        let mut inverse = Vec::with_capacity(tx.edits.len());
        let mut removed_before = 0usize;
        let mut inserted_before = 0usize;
        for edit in &tx.edits {
            let start = edit
                .range
                .start
                .checked_sub(removed_before)
                .and_then(|start| start.checked_add(inserted_before))
                .ok_or(TransactionError::SizeOverflow)?;
            let end = start
                .checked_add(edit.text.len())
                .ok_or(TransactionError::SizeOverflow)?;
            inverse.push(Edit::replace(
                start..end,
                self.slice(edit.range.clone()).into_owned(),
            ));
            removed_before = removed_before
                .checked_add(edit.range.end - edit.range.start)
                .ok_or(TransactionError::SizeOverflow)?;
            inserted_before = inserted_before
                .checked_add(edit.text.len())
                .ok_or(TransactionError::SizeOverflow)?;
        }

        let mut rope = self.rope.clone();
        for edit in tx.edits.iter().rev() {
            let start = rope.byte_to_char(edit.range.start);
            let end = rope.byte_to_char(edit.range.end);
            rope.remove(start..end);
            rope.insert(start, &edit.text);
        }
        debug_assert_eq!(rope.len_bytes(), new_len);

        let selection = match tx.selection {
            Some(selection) => selection.map(|at| {
                let char_index = rope.byte_to_char(at.min(new_len));
                rope.char_to_byte(char_index)
            }),
            None => self.selection.map(|at| tx.map_offset(at, true)),
        };
        let inserted_after = tx.edits.iter().try_fold(0usize, |sum, edit| {
            sum.checked_add(edit.text.len())
        }).ok_or(TransactionError::SizeOverflow)?;
        let removed_after = tx.edits.iter().try_fold(0usize, |sum, edit| {
            sum.checked_add(edit.range.end - edit.range.start)
        }).ok_or(TransactionError::SizeOverflow)?;
        let new_end = old_last
            .checked_sub(removed_after)
            .and_then(|end| end.checked_add(inserted_after))
            .ok_or(TransactionError::SizeOverflow)?;
        let generation = self
            .generation
            .checked_add(1)
            .ok_or(TransactionError::SizeOverflow)?;

        self.rope = rope;
        self.selection = selection;
        self.generation = generation;
        let applied = Applied {
            old: old_first..old_last,
            new: old_first..new_end,
            generation: self.generation,
        };
        Ok((Some(applied), inverse))
    }
}
