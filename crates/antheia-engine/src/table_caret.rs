//! 表格里的光标走法：按渲染出来的格子走，不按原文里的 `|` 和空白走。

use antheia_md::cell_caret::{self, Move};
use antheia_text::{Edit, EditKind, Selection, Transaction};

use crate::{Engine, Step};

impl Engine {
    /// 光标在表格里时横向走一步，返回新位置；不在表格里时为 `None`。
    pub(crate) fn table_move(&self, at: usize, forward: bool, step: Step) -> Option<usize> {
        let leaf = self.table_at(self.buffer().selection().head).filter(|_| self.live)?;
        let base = leaf.range.start;
        let text = self.buffer().slice(leaf.range.clone()).into_owned();
        let rel = at.checked_sub(base)?;
        if step == Step::Line {
            let cell = cell_caret::cell_at(&text, rel)?;
            return Some(base + if forward { cell.end } else { cell.start });
        }
        if step == Step::Word {
            let cell = cell_caret::cell_at(&text, rel)?;
            let edge = if forward { cell.end } else { cell.start };
            if rel != edge {
                let inner = &text[cell.clone()];
                let w = crate::commands::word_edge(inner, rel - cell.start, forward);
                return Some(base + cell.start + w);
            }
        }
        let b = self.buffer();
        let leave = |m: Move| match m {
            Move::To(p) => Some(base + p),
            Move::Before => Some(b.prev_char(base)),
            Move::After => {
                let end = leaf.range.end.min(b.len());
                let end = if b.slice(end.saturating_sub(1)..end) == "\n" { end } else { b.next_char(end) };
                Some(end)
            }
        };
        let mut pos = leave(cell_caret::step(&text, rel, forward))?;
        // 格子里被隐藏的标记（`**`、`` ` `` 等）不占位置：屏幕上没动就接着走。
        if let Some(laid) = self.laid() {
            let from = laid.point_of(at);
            for _ in 0..16 {
                let in_table = pos > base && pos < leaf.range.end;
                if !in_table || laid.point_of(pos) != from {
                    break;
                }
                match cell_caret::step(&text, pos - base, forward) {
                    Move::To(p) => pos = base + p,
                    other => {
                        pos = leave(other)?;
                        break;
                    }
                }
            }
        }
        Some(pos)
    }

    /// 退格 / 向后删除碰到格子边缘时什么也不做，免得删掉 `|` 把表格拆坏。返回是否拦下。
    pub(crate) fn table_guard(&mut self, forward: bool) -> bool {
        let sel = self.buffer().selection();
        if !sel.is_empty() {
            return false;
        }
        let Some(leaf) = self.table_at(self.buffer().selection().head).filter(|_| self.live) else { return false };
        let text = self.buffer().slice(leaf.range.clone()).into_owned();
        let rel = sel.head - leaf.range.start;
        match cell_caret::cell_at(&text, rel) {
            Some(cell) => if forward { rel == cell.end } else { rel == cell.start },
            // 不在格子里（光标停在了 `|` 上）：先挪进最近的格子。
            None => {
                if let Move::To(p) = cell_caret::step(&text, rel, forward) {
                    self.set_selection(Selection::caret(leaf.range.start + p));
                }
                true
            }
        }
    }

    /// 在格子里换行：表格一行不能断开，插入 `<br>`。
    pub(crate) fn table_line_break(&mut self) -> bool {
        if self.table_at(self.buffer().selection().head).filter(|_| self.live).is_none() {
            return false;
        }
        let at = self.buffer().selection().head;
        let tx = Transaction::single(Edit::insert(at, "<br>")).with_selection(Selection::caret(at + 4));
        self.apply(tx, EditKind::Type);
        true
    }
}
