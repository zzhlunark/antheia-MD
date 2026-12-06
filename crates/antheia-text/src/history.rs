//! 撤销历史：按「同类、相邻、小步」合并，内存与改动量成正比，与文档大小无关。

use crate::{Edit, Selection};

/// 编辑的种类，决定能否与上一步合并成一个撤销单元。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    /// 逐字输入：相邻的输入合并，遇到换行或空白后的新词另起一步。
    Type,
    /// 逐字删除（退格 / 删除键）：相邻的删除合并。
    Delete,
    /// 其它（粘贴、格式命令、结构编辑）：永远独立成步。
    Other,
}

/// 一个撤销单元。
#[derive(Clone, Debug)]
pub(crate) struct Committed {
    pub forward: Vec<Edit>,
    /// 逆向编辑，坐标是编辑后正文的坐标。
    pub inverse: Vec<Edit>,
    pub before: Selection,
    pub after: Selection,
    pub kind: EditKind,
}

/// 合并时单步的字节上限：打一个词撤销一个词，不会把一整段并成一步。
const MERGE_MAX: usize = 48;
/// 历史总字节预算；超出时丢最早的步。
const BUDGET: usize = 8 * 1024 * 1024;
/// 最多保留的步数。
const MAX_STEPS: usize = 500;

/// 撤销历史。
#[derive(Default, Debug)]
pub struct History {
    done: Vec<Committed>,
    undone: Vec<Committed>,
    sealed: bool,
}

impl History {
    /// 结束当前合并：下一次编辑另起一步（光标移动、失焦、计时器到期时调用）。
    pub fn seal(&mut self) {
        self.sealed = true;
    }

    /// 可撤销的步数。
    pub fn undo_len(&self) -> usize {
        self.done.len()
    }

    /// 可重做的步数。
    pub fn redo_len(&self) -> usize {
        self.undone.len()
    }

    pub(crate) fn push(&mut self, step: Committed) {
        self.undone.clear();
        if !self.sealed
            && let Some(last) = self.done.last_mut()
            && merge(last, &step)
        {
            return;
        }
        self.sealed = false;
        self.done.push(step);
        self.trim();
    }

    pub(crate) fn pop_undo(&mut self) -> Option<Committed> {
        self.sealed = true;
        self.done.pop()
    }

    pub(crate) fn pop_redo(&mut self) -> Option<Committed> {
        self.sealed = true;
        self.undone.pop()
    }

    pub(crate) fn push_redo(&mut self, step: Committed) {
        self.undone.push(step);
    }

    pub(crate) fn push_undone(&mut self, step: Committed) {
        self.done.push(step);
    }

    fn trim(&mut self) {
        let bytes = |c: &Committed| -> usize {
            c.forward.iter().chain(&c.inverse).map(|e| e.text.len()).sum()
        };
        let mut total: usize = self.done.iter().map(bytes).sum();
        while self.done.len() > 1 && (total > BUDGET || self.done.len() > MAX_STEPS) {
            total -= bytes(&self.done[0]);
            self.done.remove(0);
        }
    }
}

/// 尝试把 `next` 并进 `last`；成功返回 `true`。
fn merge(last: &mut Committed, next: &Committed) -> bool {
    if last.kind != next.kind || last.kind == EditKind::Other {
        return false;
    }
    let ([a], [b], [ai], [bi]) =
        (&last.forward[..], &next.forward[..], &last.inverse[..], &next.inverse[..])
    else {
        return false;
    };
    let (a, ai) = (a.clone(), ai.clone());
    match last.kind {
        EditKind::Type => {
            // 这一步插入在上一步新文字的末尾（上一步可以是替换选区）；换行另起一步，
            // 空白之后的新词另起一步。
            let a_end = ai.range.end;
            let joins = b.range.is_empty() && a_end == b.range.start;
            let word_break = a.text.ends_with(char::is_whitespace) && !b.text.starts_with(char::is_whitespace);
            if !joins || b.text.contains('\n') || word_break || a.text.len() + b.text.len() > MERGE_MAX {
                return false;
            }
            let start = ai.range.start;
            let text = format!("{}{}", a.text, b.text);
            last.forward = vec![Edit::replace(a.range.clone(), text.clone())];
            last.inverse = vec![Edit::replace(start..start + text.len(), ai.text.clone())];
        }
        EditKind::Delete => {
            let (old_a, old_b) = (&ai.text, &bi.text);
            if !a.text.is_empty() || !b.text.is_empty() || old_a.len() + old_b.len() > MERGE_MAX {
                return false;
            }
            if b.range.end == a.range.start {
                // 退格：这一步删的在上一步左边。
                let text = format!("{old_b}{old_a}");
                last.forward = vec![Edit::delete(b.range.start..b.range.start + text.len())];
                last.inverse = vec![Edit::insert(b.range.start, text)];
            } else if b.range.start == a.range.start {
                // 向右删除：起点不动。
                let text = format!("{old_a}{old_b}");
                last.forward = vec![Edit::delete(a.range.start..a.range.start + text.len())];
                last.inverse = vec![Edit::insert(a.range.start, text)];
            } else {
                return false;
            }
        }
        EditKind::Other => return false,
    }
    last.after = next.after;
    true
}
