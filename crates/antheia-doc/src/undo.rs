//! 撤销历史：`UndoOp` 合并规则、`UndoStack` 预算，以及文档上的撤销 / 重做应用。

use super::*;

/// 一次可撤销的编辑。
///
/// **只记被替换掉的那一小段原文。** 旧版存整篇全文快照，
/// 一个 500 KB 文档 × 200 步 = 100 MB+ 常驻 —— 自己给自己挖了个
/// 比图形驱动还大的坑。改成区间增量后，内存与**改动量**成正比，
/// 与文档大小无关。
#[derive(Clone, Debug, PartialEq)]
pub enum UndoOp {
    Replace {
        start: usize,
        old: String,
        new: String,
    },
    Batch(Vec<UndoOp>),
}

impl UndoOp {
    fn parts(&self) -> Option<(usize, &str, &str)> {
        match self {
            UndoOp::Replace { start, old, new } => Some((*start, old, new)),
            UndoOp::Batch(_) => None,
        }
    }
}

/// 合并窗口内的小编辑。打字要能一次撤销一整个词，
/// 否则打五个字母要按五次撤销。
pub(crate) const MERGE_MAX_BYTES: usize = 16;

/// 把 `next` 并进 `self`，返回合并后的操作；不连续则返回 None。
///
/// 两种连续方向都要处理，否则「退格删两个字」会变成两步：
/// - **正向**：上一步的结果末尾 == 这一步的起点（向右打字 / 向右删）。
/// - **反向**：这一步的起点 + 它的 old == 上一步的起点（向左退格）。
pub(crate) fn merge(a: &UndoOp, b: &UndoOp) -> Option<UndoOp> {
    let (a_start, a_old, a_new) = a.parts()?;
    let (b_start, b_old, b_new) = b.parts()?;

    // 只合并小编辑，避免把整篇替换并成一步（那会让「撤销」失去意义）
    let size = a_old
        .len()
        .max(a_new.len())
        .max(b_old.len())
        .max(b_new.len());
    if size > MERGE_MAX_BYTES {
        return None;
    }

    if a_old.is_empty() && b_old.is_empty() && a_start + a_new.len() == b_start {
        return Some(UndoOp::Replace {
            start: a_start,
            old: a_old.to_string(),
            new: format!("{a_new}{b_new}"),
        });
    }
    if a_new.is_empty() && b_new.is_empty() && b_start + b_old.len() == a_start {
        // 反向：old 往前扩，new 取第一步的（通常为空）
        return Some(UndoOp::Replace {
            start: b_start,
            old: format!("{b_old}{a_old}"),
            new: a_new.to_string(),
        });
    }
    if a_new.is_empty() && b_new.is_empty() && a_start == b_start {
        return Some(UndoOp::Replace {
            start: a_start,
            old: format!("{a_old}{b_old}"),
            new: String::new(),
        });
    }
    None
}

pub(crate) const MAX_UNDO: usize = 400;

/// 撤销历史的总文本预算。
///
/// 步数上限只能限制「小字编辑」；用户一次粘贴/替换几十 MB 时，单个
/// `UndoOp` 就足以把文档再复制一份。按字节做第二道上限，避免大文档在
/// 编辑几次后因为撤销和重做同时保留旧文本而持续膨胀。单个超大操作仍
/// 会保留（否则刚粘贴的内容无法撤销），但不会再叠加更多历史。
pub(crate) const MAX_UNDO_BYTES: usize = 8 * 1024 * 1024;

pub(crate) fn undo_op_bytes(op: &UndoOp) -> usize {
    match op {
        UndoOp::Replace { old, new, .. } => old.len().saturating_add(new.len()),
        UndoOp::Batch(ops) => ops.iter().map(undo_op_bytes).sum(),
    }
}

/// 撤销栈。
#[derive(Default, Debug)]
pub struct UndoStack {
    pub(crate) done: Vec<UndoOp>,
    pub(crate) undone: Vec<UndoOp>,
    separated: bool,
    pub(crate) group: Option<Vec<UndoOp>>,
}

impl UndoStack {
    fn trim_to_budget(&mut self) {
        let mut bytes = self
            .done
            .iter()
            .chain(self.undone.iter())
            .map(undo_op_bytes)
            .sum::<usize>();
        if bytes <= MAX_UNDO_BYTES {
            return;
        }
        // 保留最新的一步，即使它本身超过预算也不能让用户失去撤销能力。
        // 重做历史是最容易丢弃的一侧：它只是用户没有选择的旧分支。
        // 先清它，避免「一个大编辑 + 一个大重做副本」把预算翻倍。
        while bytes > MAX_UNDO_BYTES && self.undone.len() > 1 {
            bytes = bytes.saturating_sub(undo_op_bytes(&self.undone[0]));
            self.undone.remove(0);
        }
        // 如果当前操作已经进入重做栈，它比 done 中的旧操作更新，优先保留
        // 它；预算不足时可以丢弃更早的 done 项。
        while bytes > MAX_UNDO_BYTES && !self.undone.is_empty() && !self.done.is_empty() {
            bytes = bytes.saturating_sub(undo_op_bytes(&self.done[0]));
            self.done.remove(0);
        }
        while bytes > MAX_UNDO_BYTES && self.done.len() > 1 {
            bytes = bytes.saturating_sub(undo_op_bytes(&self.done[0]));
            self.done.remove(0);
        }
    }

    pub fn push(&mut self, op: UndoOp) {
        if let Some(group) = &mut self.group {
            group.push(op);
            return;
        }
        // 与栈顶合并（连续输入 / 连续删除）
        if !self.separated
            && let Some(last) = self.done.last()
            && let Some(merged) = merge(last, &op)
        {
            self.done.pop();
            self.done.push(merged);
            self.undone.clear();
            self.trim_to_budget();
            return;
        }
        self.done.push(op);
        self.separated = false;
        if self.done.len() > MAX_UNDO {
            self.done.remove(0);
        }
        self.undone.clear();
        self.trim_to_budget();
    }

    pub fn pop(&mut self) -> Option<UndoOp> {
        self.end_group();
        self.separated = true;
        let op = self.done.pop()?;
        self.undone.push(op.clone());
        self.trim_to_budget();
        Some(op)
    }

    pub fn redo(&mut self) -> Option<UndoOp> {
        self.end_group();
        self.separated = true;
        let op = self.undone.pop()?;
        self.done.push(op.clone());
        self.trim_to_budget();
        Some(op)
    }

    pub fn can_undo(&self) -> bool {
        !self.done.is_empty() || self.group.as_ref().is_some_and(|ops| !ops.is_empty())
    }
    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }
    pub fn clear(&mut self) {
        self.done.clear();
        self.undone.clear();
        self.separated = false;
        self.group = None;
    }

    pub fn separate(&mut self) {
        self.separated = true;
    }

    pub fn begin_group(&mut self) {
        if self.group.is_none() {
            self.group = Some(Vec::new());
        }
    }

    pub fn end_group(&mut self) {
        if let Some(ops) = self.group.take()
            && !ops.is_empty()
        {
            self.separate();
            self.push(UndoOp::Batch(ops));
            self.separate();
        }
    }
}

/// 把顺序执行的替换合并为覆盖它们的源码区间，供一次重排搬移折行数据。
pub(crate) fn compose_edits(first: antheia_markdown::Edit, next: antheia_markdown::Edit) -> antheia_markdown::Edit {
    antheia_markdown::Edit {
        start: first.start.min(next.start),
        old_end: first.old_end + next.old_end.saturating_sub(first.new_end),
        new_end: next.new_end + first.new_end.saturating_sub(next.old_end),
    }
}

impl Document {
    pub fn undo(&mut self) -> bool {
        let Some(op) = self.undo.pop() else {
            return false;
        };
        self.apply_op(&op, false);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(op) = self.undo.redo() else {
            return false;
        };
        self.apply_op(&op, true);
        true
    }

    /// 重做 = 把 `old` 那段换回 `new`；撤销 = 把 `new` 那段换回 `old`。
    ///
    /// 注意「被移除的长度」和「被写回的文本」在两个方向上**不是同一段**：
    /// 撤销时要删掉的是当初**写进去**的 `new`。写反的话，
    /// 一个纯插入的撤销会变成「再插一遍」，文档直接翻倍。
    pub(crate) fn apply_op(&mut self, op: &UndoOp, forward: bool) {
        let edit = self.apply_op_to_rope(op, forward);
        self.revision += 1;
        self.rebuild_with_wrap_edit(Some(edit));
    }

    pub(crate) fn apply_op_to_rope(&mut self, op: &UndoOp, forward: bool) -> antheia_markdown::Edit {
        if let UndoOp::Batch(ops) = op {
            let edits = (0..ops.len()).map(|i| {
                let i = if forward { i } else { ops.len() - 1 - i };
                self.apply_op_to_rope(&ops[i], forward)
            });
            return edits.reduce(compose_edits).expect("撤销组不为空");
        }
        let UndoOp::Replace { start, old, new } = op else {
            unreachable!()
        };
        {
            let (to, text) = if forward {
                (start + old.len(), new.clone())
            } else {
                (start + new.len(), old.clone())
            };
            // 改动区间的**新**长度：撤销/重做后这块地方变成了多长
            let replaced = to - start;
            let written = text.len();
            // 光标在改动之后时，要整体平移 —— 否则上方插一段，光标就
            // 落在原地、跟着内容一起被「推回去」，用户感觉是「光标乱跳」。
            //
            // 以前这里无条件写 `Selection::caret(start + text.len())`，
            // 也就是「撤销之后光标一律跳到被改动的位置」。对「刚打完字
            // 按 Ctrl+Z」是合理的，但**任何非光标处的改动也会把光标拽走**：
            // 点一下远处的勾选框再撤销，光标就跑到那条任务上去了。
            let sel = self.selection;
            let moved = |off: usize| -> usize {
                if off >= to {
                    off - replaced + written
                } else if off > *start {
                    // 落在被替换的区间里：挪到新内容的末尾
                    start + written
                } else {
                    off
                }
            };
            let cs = self.char_of(*start);
            let ce = self.char_of(to);
            self.rope.remove(cs..ce);
            if !text.is_empty() {
                self.rope.insert(cs, &text);
            }
            self.selection = Selection {
                anchor: moved(sel.anchor),
                head: moved(sel.head),
            };
            antheia_markdown::Edit { start: *start, old_end: to, new_end: start + written }
        }
    }
}
