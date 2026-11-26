//! 编辑辅助：字素 / 词 / 行导航、批量替换、行内标记吸附；块级命令见 `commands`。

use std::ops::Range;

use antheia_markdown::{Block, BlockKind};
use unicode_segmentation::UnicodeSegmentation;

use crate::{Document, Selection, UndoOp};

mod commands;

/// 这个行内样式有没有「会隐藏/显示」的定界符。
///
/// 与布局层 `spans_have_markers` 保持一致：只有这些样式才有 `**`、
/// `~~`、`` ` `` 之类的标记，也才需要「换行别插进标记里」。
fn has_inline_markers(s: antheia_markdown::InlineStyle) -> bool {
    s.bold || s.italic || s.strike || s.code || s.math
}

/// 定界符的字节长度。
///
/// `**` / `~~` 是 2，`` ` `` 和 `$` 是 1。取保守值即可 —— 差 1 字节
/// 也只会让「贴边判据」宽一点，不会把正文推走。
fn marker_bytes(s: antheia_markdown::InlineStyle) -> usize {
    if s.bold || s.strike {
        2
    } else {
        1
    }
}

/// 汉字（含扩展区、兼容区、々）与平假名 / 片假名。
fn is_cjk_letter(c: char) -> bool {
    matches!(c,
        '\u{3005}' | '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3134F}')
}

impl Document {
    pub fn previous_grapheme(&self, offset: usize) -> usize {
        let at = self.floor_boundary(offset);
        self.source_range(0..at)
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    pub fn next_grapheme(&self, offset: usize) -> usize {
        let at = self.floor_boundary(offset);
        at + self.source_range(at..self.len())
            .graphemes(true)
            .next()
            .map_or(0, str::len)
    }

    pub fn previous_word(&self, offset: usize) -> usize {
        let at = self.floor_boundary(offset);
        let text = self.source_range(0..at);
        text.split_word_bound_indices()
            .rev()
            .find(|(_, s)| !s.chars().all(char::is_whitespace))
            .map_or(0, |(i, _)| i)
    }

    pub fn next_word(&self, offset: usize) -> usize {
        let at = self.floor_boundary(offset);
        let mut end = at;
        let mut started = false;
        for (i, part) in self.source_range(at..self.len()).split_word_bound_indices() {
            let whitespace = part.chars().all(char::is_whitespace);
            if started && !whitespace {
                break;
            }
            started |= !whitespace;
            end = at + i + part.len();
        }
        end
    }

    /// 双击选词的区间。
    ///
    /// - UAX #29 的词界：英文按词、标点与空白各自成段；
    /// - 汉字 / 假名 UAX #29 **逐字**切开（没有词典），双击只选中一个字
    ///   毫无用处 —— 相邻的 CJK 段连成一段，到标点、空白、其他文字为止
    ///   （VS Code / Sublime 同款）；
    /// - 点在行尾之后取行尾前那一段，而不是返回空区间。
    pub fn word_at(&self, offset: usize) -> Range<usize> {
        let at = self.floor_boundary(offset);
        let line = self.line_range(at);
        let text = self.source_range(line.clone());
        let segs: Vec<(usize, &str)> = text.split_word_bound_indices().collect();
        let Some(k) = segs
            .iter()
            .position(|(i, s)| at < line.start + i + s.len())
            .or(segs.len().checked_sub(1))
        else {
            return at..at;
        };
        let cjk = |s: &str| s.chars().all(is_cjk_letter);
        let (mut a, mut b) = (k, k);
        if cjk(segs[k].1) {
            while a > 0 && cjk(segs[a - 1].1) {
                a -= 1;
            }
            while b + 1 < segs.len() && cjk(segs[b + 1].1) {
                b += 1;
            }
        }
        line.start + segs[a].0..line.start + segs[b].0 + segs[b].1.len()
    }

    pub fn line_range(&self, offset: usize) -> Range<usize> {
        let i = self.rope.byte_to_line(self.floor_boundary(offset));
        let start = self.rope.line_to_byte(i);
        let end = if i + 1 < self.rope.len_lines() {
            self.rope.line_to_byte(i + 1)
        } else {
            self.len()
        };
        let text = self.source_range(start..end);
        start..start + text.trim_end_matches(['\r', '\n']).len()
    }

    /// 批量修改按旧文档绝对偏移排序，逆序写入；撤销只保存改动片段。
    /// 替换全部只解析、排版一次，不能对每个命中重复重建全文。
    pub fn replace_many(&mut self, edits: &[(Range<usize>, String)]) -> bool {
        let mut end = 0;
        for (range, _) in edits {
            if range.start < end
                || range.start > range.end
                || range.end > self.len()
                || self.floor_boundary(range.start) != range.start
                || self.floor_boundary(range.end) != range.end
            {
                return false;
            }
            end = range.end;
        }
        let mut ops = Vec::new();
        let mut wrap_edit = None;
        for (range, new) in edits.iter().rev() {
            let old = self.slice(range.clone());
            if old == *new {
                continue;
            }
            let op = UndoOp::Replace {
                start: range.start,
                old,
                new: new.clone(),
            };
            let edit = self.apply_op_to_rope(&op, true);
            wrap_edit = Some(match wrap_edit {
                Some(first) => super::compose_edits(first, edit),
                None => edit,
            });
            ops.push(op);
        }
        if ops.is_empty() {
            return false;
        }
        self.undo.separate();
        self.undo.push(UndoOp::Batch(ops));
        self.undo.separate();
        self.pending_edit = None;
        self.revision += 1;
        self.rebuild_with_wrap_edit(wrap_edit);
        true
    }

    /// 回车。
    ///
    /// ## 换行点不能落在行内标记内部
    ///
    /// 用户报的「换行之后会把那一行最后一个字带上，非常诡异」根因在此。
    ///
    /// 在 `普通**加粗**文字` 里把光标放在「粗」后面（源码 14，也就是
    /// 第二个 `**` 的起点）回车，得到：
    ///
    /// ```text
    /// 普通**加粗
    /// **文字
    /// ```
    ///
    /// 上一行的粗体**没有闭合**。渲染时那两个 `*` 不再是标记、而是
    /// 普通字符，于是它们在视觉上「冒出来」，而本该在上一行末尾的
    /// 「粗」看起来像是被推到了下一行 —— 用户会描述成「把最后一个字
    /// 带走了」。
    ///
    /// 所以插入换行前先把光标推到标记**之外**：紧贴闭合标记时推到标记
    /// 之后（闭合），紧贴起始标记时也推到标记之后（进入内容）。
    /// 规则统一为「永远落在标记右边」，与 [`snap_offset`] 的方向一致。
    ///
    /// [`snap_offset`]: crate::Document::snap_offset
    /// 源码区间 `line_src` 覆盖的块里的行内片段（递归进 children）。
    ///
    /// 从「包含这段源码的最内层块」取：外层块（引用、列表项）自己的
    /// `inlines` 是空的，真正的行内标记挂在段落 / 标题这些叶子块上。
    fn inlines_in(
        &self,
        line_src: &std::ops::Range<usize>,
    ) -> Option<Vec<antheia_markdown::InlineSpan>> {
        fn walk(
            blocks: &[antheia_markdown::Block],
            range: &std::ops::Range<usize>,
        ) -> Option<Vec<antheia_markdown::InlineSpan>> {
            for b in blocks {
                if b.src.start <= range.start && range.end <= b.src.end {
                    if let Some(found) = walk(&b.children, range) {
                        return Some(found);
                    }
                    if !b.inlines.is_empty() {
                        return Some(b.inlines.clone());
                    }
                }
            }
            None
        }
        walk(&self.doc.blocks, line_src)
    }

    /// 把光标从行内标记内部推到标记**右边**。
    ///
    /// ## `InlineSpan::src` 不含标记
    ///
    /// 实测（`普通**加粗**文字`）：
    ///
    /// ```text
    /// span 0..6   前两个字（普通）
    /// span 8..14  加粗（内容 8..14，标记在它两侧：`**` 写在 6..8 与 14..16）
    /// span 16..22 文字
    /// ```
    ///
    /// 所以标记位置要从内容区间的**外侧**推算：
    /// * 起始标记 = `[src.start - n, src.start)`
    /// * 闭合标记 = `[src.end, src.end + n)`
    ///
    /// 光标落在任一侧的标记里（含紧贴边界）就推到该标记**之后**。
    /// 推到之后光标总在内容侧，回车就不会把定界符剖开。
    fn push_caret_out_of_inline_markers(&mut self) {
        let head = self.selection.head;
        if !self.selection.is_empty() {
            return;
        }
        let Some(line) = self.line_of(head) else { return };
        let line_src = line.src.clone();
        let Some(inlines) = self.inlines_in(&line_src) else {
            return;
        };
        let mut target = head;
        for sp in inlines.iter().filter(|sp| has_inline_markers(sp.style)) {
            let n = marker_bytes(sp.style);
            // 起始标记 `[start - n, start]`：光标在里面或紧贴两端 → 推到 start
            let open = sp.src.start.saturating_sub(n);
            if head >= open && head <= sp.src.start {
                target = target.max(sp.src.start);
            }
            // 闭合标记 `[end, end + n]`：光标在里面或紧贴两端 → 推到 end + n
            let close = sp.src.end + n;
            if head >= sp.src.end && head <= close {
                target = target.max(close);
            }
        }
        if target != head && target <= self.len() {
            self.selection = Selection::caret(target);
            self.rebuild_markers();
        }
    }
}

#[cfg(test)]
mod tests;
