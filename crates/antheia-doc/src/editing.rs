use std::ops::Range;

use antheia_markdown::{Block, BlockKind};
use unicode_segmentation::UnicodeSegmentation;

use crate::{Document, Selection, UndoOp};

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

    pub fn word_at(&self, offset: usize) -> Range<usize> {
        let at = self.floor_boundary(offset);
        let line = self.line_range(at);
        self.source_range(line.clone())
            .split_word_bound_indices()
            .find(|(i, s)| at < line.start + i + s.len())
            .map_or(at..at, |(i, s)| line.start + i..line.start + i + s.len())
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

    pub fn smart_newline(&mut self) -> bool {
        self.push_caret_out_of_inline_markers();
        let selection = self.selection.range();
        if self.cuts_table(&selection) {
            return false;
        }
        let line = self.line_range(selection.start);
        let before = self.source_range(line.start..selection.start);
        let eol = if self.rope.chunks().any(|chunk| chunk.contains("\r\n")) {
            "\r\n"
        } else {
            "\n"
        };
        let indent_len = before
            .bytes()
            .take_while(|b| matches!(b, b' ' | b'\t'))
            .count();
        let indent = &before[..indent_len];
        let literal = self
            .doc
            .block_at(selection.start)
            .and_then(|i| self.doc.blocks.get(i))
            .is_some_and(|b| in_literal(b, selection.start));
        let mut prefix = indent.to_string();
        if !literal {
            let mut tail = &before[indent_len..];
            while let Some(rest) = tail.strip_prefix('>') {
                prefix.push_str("> ");
                tail = rest.strip_prefix(' ').unwrap_or(rest);
            }
            if let Some((marker_len, next)) = list_prefix(tail) {
                let body = &tail[marker_len..];
                if body.trim().is_empty() && selection.is_empty() && selection.start == line.end {
                    let marker_start = line.start + before.len() - tail.len();
                    self.break_undo_group();
                    return self.replace(marker_start, selection.end, "");
                }
                prefix.push_str(&next);
            } else if !prefix.trim().is_empty()
                && tail.trim().is_empty()
                && selection.is_empty()
                && selection.start == line.end
            {
                let indent = indent.to_string();
                self.break_undo_group();
                return self.replace(line.start, selection.end, &indent);
            }
        }
        let insertion = format!("{eol}{prefix}");
        self.break_undo_group();
        self.replace(selection.start, selection.end, &insertion)
    }

    pub fn indent_selection(&mut self, outdent: bool) -> bool {
        let sel = self.selection;
        let r = sel.range();
        // 加缩进的粒度。与 `delete_backward` 的退缩进用同一个常量，
        // 否则 Tab 加的和退格减的对不上。
        // `format!` 而不是字面量：INDENT_UNIT 改了这里自动跟着改。
        let indent_unit = " ".repeat(crate::INDENT_UNIT);
        if r.is_empty() && !outdent {
            return self.insert(&indent_unit);
        }
        let start = self.line_range(r.start).start;
        let last = if r.end > r.start && self.line_range(r.end).start == r.end {
            self.previous_grapheme(r.end)
        } else {
            r.end
        };
        let end = self.line_range(last).end;
        let mut edits = Vec::new();
        let mut at = start;
        while at <= end {
            let line = self.line_range(at);
            if outdent {
                let raw = self.source_range(line.clone());
                // 一级制表符，或者最多 INDENT_UNIT 个空格。
                // 上限截断到 INDENT_UNIT 是为了跟加缩进对称：
                // 手打了 4 个空格的行，退一次只减一级（2 个），
                // 用户可以再按一次退到 0 —— 而不是「一次回到解放前」。
                let n = if raw.starts_with('\t') {
                    1
                } else {
                    raw.bytes()
                        .take(crate::INDENT_UNIT)
                        .take_while(|b| *b == b' ')
                        .count()
                };
                if n > 0 {
                    edits.push((at..at + n, String::new()));
                }
            } else {
                edits.push((at..at, indent_unit.clone()));
            }
            let i = self.rope.byte_to_line(at);
            if i + 1 >= self.rope.len_lines() {
                break;
            }
            at = self.rope.line_to_byte(i + 1);
        }
        let map = |offset: usize| {
            let mut mapped = offset as isize;
            for (r, text) in &edits {
                if offset >= r.start {
                    mapped += text.len() as isize - (offset.min(r.end) - r.start) as isize;
                }
            }
            mapped.max(0) as usize
        };
        let next = Selection {
            anchor: map(sel.anchor),
            head: map(sel.head),
        };
        if !self.replace_many(&edits) {
            return false;
        }
        self.set_selection_raw(next);
        true
    }

    /// 在光标处插入一张 `rows × cols` 的空表格（行列都含表头）。
    ///
    /// 生成的是标准 GFM 表格：表头行 + 分隔行 + `rows - 1` 个空数据行。
    /// 光标落在**第一个表头格**里，用户可以直接开始打字。
    ///
    /// 与 `tsv_to_markdown_table` 的区别：那个是把剪贴板里的数据变成
    /// 表格（内容来自外部），这个只造一个空壳（内容全是占位空串）。
    ///
    /// ## 前后补空行
    ///
    /// Markdown 里表格前后必须有空行才能被解析成独立块。用户把光标放在
    /// 一段文字的行尾再插表格时，紧贴着文字的那一行会被当成上段的内容，
    /// 表格就不成表格了。所以这里在需要时补空行 —— 已经空着就不补，
    /// 免得按一次多出好几个空行。
    pub fn insert_table(&mut self, rows: usize, cols: usize) -> bool {
        let rows = rows.clamp(1, 20);
        let cols = cols.clamp(1, 12);
        let r = self.selection.range();
        let mut text = String::new();
        // 表格前后必须有空行才能被解析成独立块。
        //
        // 判据看的是「插入点所在行**是不是空行**」，而不是「光标前面
        // 有没有字」：光标停在行尾（最常见的位置）时，插入点紧跟着
        // 那一行的 `\n`，只需要再补一个 `\n` 就凑出空行；光标停在
        // 空行上则一个都不用补。
        let line = self.line_range(r.start);
        let head_of_line = self.source_range(line.start..r.start);
        if !head_of_line.trim().is_empty() {
            // 这一行前半截有字 → 先断行，再加一个空行
            text.push_str("\n\n");
        } else if line.start > 0 {
            // 光标在行首。上一行如果已经有内容且**不是**空行，
            // 也得补一个空行把它隔开。
            let prev_line = self.line_range(line.start.saturating_sub(1));
            if !self.source_range(prev_line.start..prev_line.end).trim().is_empty() {
                text.push('\n');
            }
        }
        let table_start = r.start + text.len();
        let blank_row = |out: &mut String| {
            out.push('|');
            for _ in 0..cols {
                out.push_str("  |");
            }
            out.push('\n');
        };
        // 表头
        blank_row(&mut text);
        // 分隔行
        text.push('|');
        for _ in 0..cols {
            text.push_str(" --- |");
        }
        text.push('\n');
        // 数据行（rows 已含表头那一行）
        for _ in 1..rows {
            blank_row(&mut text);
        }
        self.break_undo_group();
        if !self.replace(r.start, r.end, &text) {
            return false;
        }
        // 光标落到第一个表头格的内容位置（`|` 之后、跳过空格）
        let first_cell = table_start + 2;
        let head = self.floor_boundary(first_cell.min(self.len()));
        self.set_selection_raw(Selection::caret(head));
        true
    }

    pub fn toggle_inline(&mut self, marker: &str) -> bool {
        if marker.is_empty() {
            return false;
        }
        let r = self.selection.range();
        let n = marker.len();
        let selected = self.slice(r.clone());
        let (range, text, next) = if selected.len() >= 2 * n
            && selected.starts_with(marker)
            && selected.ends_with(marker)
        {
            let text = selected[n..selected.len() - n].to_string();
            let next = r.start..r.start + text.len();
            (r, text, next)
        } else if r.start >= n
            && r.end + n <= self.len()
            && self.source_range(r.start - n..r.start) == marker
            && self.source_range(r.end..r.end + n) == marker
        {
            (r.start - n..r.end + n, selected, r.start - n..r.end - n)
        } else {
            let next = r.start + n..r.end + n;
            (r, format!("{marker}{selected}{marker}"), next)
        };
        self.break_undo_group();
        let changed = self.replace(range.start, range.end, &text);
        self.set_selection_raw(Selection {
            anchor: next.start,
            head: next.end,
        });
        changed
    }
}

fn in_literal(block: &Block, at: usize) -> bool {
    matches!(
        block.kind,
        BlockKind::CodeBlock { .. } | BlockKind::MathBlock | BlockKind::Mermaid | BlockKind::Html
    ) || block
        .children
        .iter()
        .any(|b| b.src.contains(&at) && in_literal(b, at))
}

fn list_prefix(text: &str) -> Option<(usize, String)> {
    let bytes = text.as_bytes();
    let marker_end = if matches!(bytes.first(), Some(b'-' | b'+' | b'*')) {
        1
    } else {
        let n = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
        if n == 0 || n > 9 || !matches!(bytes.get(n), Some(b'.' | b')')) {
            return None;
        }
        n + 1
    };
    if !matches!(bytes.get(marker_end), Some(b' ' | b'\t')) {
        return None;
    }
    let mut len = marker_end + 1;
    let mut next = if marker_end == 1 {
        format!("{} ", &text[..1])
    } else {
        format!(
            "{}{} ",
            text[..marker_end - 1].parse::<u64>().ok()? + 1,
            &text[marker_end - 1..marker_end]
        )
    };
    if text
        .get(len..)
        .is_some_and(|s| s.starts_with("[ ] ") || s.starts_with("[x] ") || s.starts_with("[X] "))
    {
        len += 4;
        next.push_str("[ ] ");
    }
    Some((len, next))
}

#[cfg(test)]
mod tests {
    use super::*;
    use antheia_layout::LayoutParams;

    fn doc(text: &str) -> Document {
        let mut d = Document::new(text, LayoutParams::default());
        d.set_selection_raw(Selection::caret(d.len()));
        d
    }

    #[test]
    fn graphemes_delete_as_a_unit() {
        for s in [
            "a\u{301}",
            "\u{1f469}\u{200d}\u{1f4bb}",
            "\u{1f1e8}\u{1f1f3}",
        ] {
            let mut d = doc(s);
            d.delete_backward();
            assert_eq!(d.text(), "");
            d.undo();
            assert_eq!(d.text(), s);
        }
    }

    #[test]
    fn newline_continues_lists_and_resets_tasks() {
        for (src, want) in [
            ("- item", "- item\n- "),
            ("9. item", "9. item\n10. "),
            ("> - [x] done", "> - [x] done\n> - [ ] "),
            ("- ", ""),
            ("  - [ ] ", "  "),
            (">>- ", ">>"),
            ("- a\r\n- b", "- a\r\n- b\r\n- "),
            ("```\n- text", "```\n- text\n"),
        ] {
            let mut d = doc(src);
            d.smart_newline();
            assert_eq!(d.text(), want);
            d.undo();
            assert_eq!(d.text(), src);
        }
    }

    #[test]
    fn empty_quote_lines_stay_visible_while_typing_and_continuing() {
        for prefix in ["", "paragraph\n\n", "> text\n", "> > text\n"] {
            let mut d = doc(prefix);
            for text in [">", " ", "x"] {
                assert!(d.insert(text));
                let line = d.layout().lines.last().unwrap();
                assert!(line.text.ends_with(text), "{}: {:?}", d.text(), line);
                assert_eq!(d.snap_offset(d.selection().head), d.selection().head);
            }
        }
        for source in ["> text", "> > text"] {
            let mut d = doc(source);
            d.smart_newline();
            let line = d.layout().lines.last().unwrap();
            assert_eq!(
                line.text,
                if source.starts_with("> >") {
                    "> > "
                } else {
                    "> "
                }
            );
            assert_eq!(d.snap_offset(d.selection().head), d.selection().head);
            d.insert("next");
            assert!(d.text().ends_with("next"));
            d.smart_newline();
            d.smart_newline();
            assert!(d.text().ends_with('\n'));
        }
    }

    #[test]
    fn batch_is_atomic_and_undoable() {
        let mut d = doc("one two one");
        assert!(d.replace_many(&[(0..3, "1".into()), (8..11, "1111".into())]));
        assert_eq!(d.text(), "1 two 1111");
        d.undo();
        assert_eq!(d.text(), "one two one");
        d.redo();
        assert_eq!(d.text(), "1 two 1111");
        assert!(!d.replace_many(&[(0..3, "x".into()), (2..4, "y".into())]));
        assert_eq!(d.text(), "1 two 1111");
    }

    #[test]
    fn indent_excludes_line_at_selection_end_and_preserves_direction() {
        let mut d = doc("aa\nbb\ncc");
        d.set_selection_raw(Selection { anchor: 6, head: 0 });
        d.indent_selection(false);
        assert_eq!(d.text(), "  aa\n  bb\ncc");
        assert!(d.selection.anchor > d.selection.head);
        d.indent_selection(true);
        assert_eq!(d.text(), "aa\nbb\ncc");
    }

    #[test]
    fn formatting_roundtrips_and_keeps_content_selected() {
        let mut d = doc("hello");
        d.set_selection_raw(Selection { anchor: 0, head: 5 });
        d.toggle_inline("**");
        assert_eq!(d.text(), "**hello**");
        assert_eq!(d.slice(d.selection.range()), "hello");
        d.toggle_inline("**");
        assert_eq!(d.text(), "hello");
    }

    #[test]
    fn adjacent_replacements_never_lose_original_text_on_undo() {
        let mut d = doc("abc");
        d.replace(0, 1, "x");
        d.replace(1, 2, "y");
        d.undo();
        d.undo();
        assert_eq!(d.text(), "abc");
        let mut d = doc("abc");
        d.set_selection_raw(Selection::caret(0));
        d.delete_forward();
        d.delete_forward();
        d.undo();
        assert_eq!(d.text(), "abc");
    }

    #[test]
    fn composition_commit_is_one_undo_step() {
        let mut d = doc("before old after");
        d.begin_undo_group();
        d.replace(7, 10, "ni");
        d.replace(7, 9, "nihao");
        d.replace(7, 12, "你好");
        d.end_undo_group();
        assert_eq!(d.text(), "before 你好 after");
        assert!(d.undo());
        assert_eq!(d.text(), "before old after");
        assert!(!d.undo());
        assert!(d.redo());
        assert_eq!(d.text(), "before 你好 after");
    }

    #[test]
    fn cancelled_composition_restores_selection_content_and_prior_history() {
        let mut d = doc("before old after");
        d.insert("!");
        d.begin_undo_group();
        d.replace(7, 10, "ni");
        d.replace(7, 9, "nihao");
        d.cancel_undo_group();
        assert_eq!(d.text(), "before old after!");
        d.undo();
        assert_eq!(d.text(), "before old after");
    }

    #[test]
    fn cancelled_composition_preserves_redo_history() {
        let mut d = doc("base");
        d.insert("!");
        d.undo();
        d.begin_undo_group();
        d.insert("draft");
        assert!(d.can_undo());
        d.cancel_undo_group();
        assert_eq!(d.text(), "base");
        assert!(d.redo());
        assert_eq!(d.text(), "base!");
    }

    #[test]
    fn display_heights_share_prefix_sum_and_restore_wrapping() {
        let mut d = doc("```\na\nb\n```\n\nafter\n");
        d.set_visual_lines(1, 3);
        let before = d.total_height();
        let y: Vec<_> = (0..d.layout().lines.len())
            .map(|i| d.y_of_line(i))
            .collect();
        assert!(d.set_display_heights(&[(0, 300.0), (1, 0.0), (2, 0.0), (3, 0.0)]));
        assert_eq!(d.line_height_of(0), 300.0);
        assert_eq!(d.line_height_of(1), 0.0);
        assert!(d.y_of_line(4) >= 300.0);
        assert!(!d.set_display_heights(&[(0, 300.0), (1, 0.0), (2, 0.0), (3, 0.0)]));
        assert!(d.set_display_heights(&[]));
        assert_eq!(d.total_height(), before);
        for (i, expected) in y.into_iter().enumerate() {
            assert_eq!(d.y_of_line(i), expected);
        }
    }

    #[test]
    fn every_layout_parameter_invalidates_the_existing_plan() {
        let source = "# Heading\n\n> quote\n\n- item\n\n```rust\ncode\n```\n\nplain `inline`\n";
        let mutations: &[fn(&mut LayoutParams)] = &[
            |p| p.content_width += 10.0,
            |p| p.body_size += 1.0,
            |p| p.line_height += 0.1,
            |p| p.ascent_ratio += 0.1,
            |p| p.descent_ratio += 0.1,
            |p| p.heading_scale[0] += 0.2,
            |p| p.code_scale += 0.1,
            |p| p.inline_code_scale += 0.1,
            |p| p.list_indent += 3.0,
            |p| p.quote_indent += 3.0,
            |p| p.radius += 1.0,
        ];
        for mutate in mutations {
            let mut changed = doc(source);
            let mut params = changed.params();
            mutate(&mut params);
            changed.set_params(params);
            let mut fresh = Document::new(source, params);
            fresh.set_selection_raw(changed.selection());
            assert_eq!(changed.params(), params);
            assert_eq!(changed.layout().lines, fresh.layout().lines);
            assert_eq!(changed.total_height(), fresh.total_height());
        }
    }
}
