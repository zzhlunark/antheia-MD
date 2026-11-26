//! 块级编辑命令：智能回车、缩进 / 反缩进、插入表格、行内样式切换。

use super::*;

impl Document {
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

pub(crate) fn in_literal(block: &Block, at: usize) -> bool {
    matches!(
        block.kind,
        BlockKind::CodeBlock { .. } | BlockKind::MathBlock | BlockKind::Mermaid | BlockKind::Html
    ) || block
        .children
        .iter()
        .any(|b| b.src.contains(&at) && in_literal(b, at))
}

pub(crate) fn list_prefix(text: &str) -> Option<(usize, String)> {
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
