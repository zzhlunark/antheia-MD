//! 表格命令：形状 / 对齐查询、整表选择与删除、TSV 复制粘贴、管道行转表格、Tab / 回车导航、任务框切换。

use super::*;

impl Document {
    /// 光标所在格的（行, 列, 总行数, 总列数）。行数不含分隔行。
    pub fn table_shape(&self) -> Option<(usize, usize, usize, usize)> {
        let (table, row, col) = self.table_cursor()?;
        let BlockKind::Table { align, .. } = &table.kind else {
            return None;
        };
        Some((row, col, table.rows.len(), align.len()))
    }

    /// 光标所在列的对齐方式。
    pub fn table_align(&self) -> Option<Align> {
        let (table, _, col) = self.table_cursor()?;
        let BlockKind::Table { align, .. } = &table.kind else {
            return None;
        };
        align.get(col).copied()
    }

    /// 选区逐级扩大：格内光标 / 部分文字 → 整格内容 → 整张表
    /// （`to_document` 时再 → 全文）。已到顶返回 `false`。
    ///
    /// 整表选区把**头**放在表首：头仍在表内，表格工具条与右键菜单
    /// 不会因为选中整表就消失，紧接着按 Delete 删的也是这张表。
    pub fn expand_table_selection(&mut self, to_document: bool) -> bool {
        let range = self.selection.range();
        if !range.is_empty() && range == (0..self.len()) {
            return false;
        }
        let Some((table, row, col)) = self.table_cursor_at(range.start) else {
            return false;
        };
        let whole = table.src.clone();
        let next = if range == whole {
            if !to_document {
                return false;
            }
            0..self.len()
        } else {
            let content = self.table_cell_content(&table.rows[row].cell_src[col]);
            let multi = self
                .selected_table_cells(&range)
                .is_some_and(|(_, rows, cols)| rows.start() != rows.end() || cols.start() != cols.end());
            if multi || range == content {
                self.set_selection_raw(Selection { anchor: whole.end, head: whole.start });
                return true;
            }
            content
        };
        self.set_selection_raw(Selection { anchor: next.start, head: next.end });
        true
    }

    /// 选区恰好是整张表时把它删掉（一个撤销步）—— 整表选中后按 Delete。
    pub fn delete_selected_table(&mut self) -> bool {
        let range = self.selection.range();
        if range.is_empty() || table_at(&self.doc.blocks, range.start).is_none_or(|t| t.src != range) {
            return false;
        }
        self.break_undo_group();
        let changed = self.replace(range.start, range.end, "");
        self.break_undo_group();
        changed
    }

    /// 多格矩形选区的制表符文本（与 Excel / WPS 互通）。单格或不在表内返回 `None`。
    pub fn table_selection_tsv(&self) -> Option<String> {
        let (table, rows, columns) = self.selected_table_cells(&self.selection.range())?;
        if rows.start() == rows.end() && columns.start() == columns.end() {
            return None;
        }
        let lines: Vec<String> = rows
            .map(|row| {
                columns
                    .clone()
                    .map(|col| {
                        table.rows[row]
                            .cell_src
                            .get(col)
                            .map(|cell| self.source_range(cell.clone()).trim().replace("\\|", "|"))
                            .unwrap_or_default()
                    })
                    .collect::<Vec<_>>()
                    .join("\t")
            })
            .collect();
        Some(lines.join("\n"))
    }

    /// 把制表符 / 多行文本按格铺进表格：从光标格（或矩形选区左上格）起
    /// 向右向下填，不够的行列自动补。单行且无制表符的文本不归这里管。
    pub fn paste_table_grid(&mut self, text: &str) -> bool {
        let text = text.trim_end_matches('\n');
        if !text.contains(['\t', '\n']) {
            return false;
        }
        let range = self.selection.range();
        let Some((table, row, col)) = self.table_cursor_at(range.start) else {
            return false;
        };
        let (row, col) = match self.selected_table_cells(&range) {
            Some((_, rows, cols)) => (*rows.start(), *cols.start()),
            None => (row, col),
        };
        let mut grid = self.table_grid(table);
        let lines: Vec<&str> = text.split('\n').collect();
        // 整张 Markdown 表（如格内无选区 Ctrl+C 复制出的整表源码）：
        // 按竖线拆格、跳过分隔行，格内转义原样保留。
        let markdown = lines.len() >= 2
            && lines.iter().all(|l| l.trim_start().starts_with('|'))
            && lines[1].contains('-')
            && lines[1].chars().all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'));
        let cells: Vec<Vec<String>> = if markdown {
            lines
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != 1)
                .map(|(_, line)| split_pipe_row(line.trim()))
                .collect()
        } else {
            lines
                .iter()
                .map(|line| {
                    line.split('\t')
                        .map(|cell| cell.trim().replace("\\|", "|").replace('|', "\\|"))
                        .collect()
                })
                .collect()
        };
        let width = col + cells.iter().map(Vec::len).max().unwrap_or(0);
        while grid.align.len() < width {
            grid.align.push(Align::None);
            for r in &mut grid.rows {
                r.push(String::new());
            }
        }
        while grid.rows.len() < row + cells.len() {
            grid.rows.push(vec![String::new(); grid.align.len()]);
        }
        for (dr, line) in cells.into_iter().enumerate() {
            for (dc, cell) in line.into_iter().enumerate() {
                grid.rows[row + dr][col + dc] = cell;
            }
        }
        self.write_table_grid(grid, (row, col), Landing::End)
    }

    /// Typora 行为：在只有一行 `| a | b |` 的段落行尾按回车，
    /// 把它变成「表头 + 分隔行 + 一行空数据」，光标落进第一个数据格。
    ///
    /// 只认顶层或引用里的单行段落；代码块、列表等其它容器里的竖线行照常换行。
    pub fn pipe_line_to_table(&mut self) -> bool {
        fn paragraph(blocks: &[Block], at: usize) -> Option<&Block> {
            let block = blocks.iter().find(|b| b.src.start <= at && at <= b.src.end)?;
            match block.kind {
                BlockKind::Paragraph => Some(block),
                BlockKind::Quote => paragraph(&block.children, at),
                _ => None,
            }
        }
        if !self.selection.is_empty() || self.show_all_markers {
            return false;
        }
        let head = self.selection.head;
        let line = self.line_range(head);
        if !self.source_range(head..line.end).trim().is_empty() {
            return false;
        }
        let Some(para) = paragraph(&self.doc.blocks, head) else {
            return false;
        };
        let start = para.src.start;
        if start < line.start || self.line_range(start).start != line.start {
            return false;
        }
        let text = self.source_range(start..line.end).trim_end().to_string();
        if text.len() < 2 || !text.starts_with('|') || !text.ends_with('|') || text.ends_with("\\|") {
            return false;
        }
        let cells = split_pipe_row(&text);
        if cells.iter().all(|c| c.is_empty()) {
            return false;
        }
        let prefix = self.source_range(line.start..start).into_owned();
        let body_start = format!(
            "| {} |\n{prefix}| {} |\n",
            cells.join(" | "),
            vec!["---"; cells.len()].join(" | ")
        );
        let mut output = format!("{body_start}{prefix}|{}", "  |".repeat(cells.len()));
        if line.end == self.len() {
            output.push('\n');
        } else if !self.source_range(self.line_range(line.end + 1)).trim().is_empty() {
            // 下一行有字：先隔一个空行，否则它会被 GFM 吸成表格行。
            output.push('\n');
            output.push_str(prefix.trim_end());
        }
        let caret = start + body_start.len() + prefix.len() + 2;
        self.break_undo_group();
        if !self.replace(start, line.end, &output) {
            return false;
        }
        self.break_undo_group();
        self.set_selection_raw(Selection::caret(caret));
        true
    }

    pub fn table_tab(&mut self, backward: bool) -> bool {
        let Some((table, row, col)) = self.table_cursor() else {
            return false;
        };
        let columns = table.rows[row].cell_src.len();
        let target = if backward {
            if col > 0 {
                Some((row, col - 1))
            } else {
                row.checked_sub(1)
                    .map(|r| (r, table.rows[r].cell_src.len().saturating_sub(1)))
            }
        } else if col + 1 < columns {
            Some((row, col + 1))
        } else if row + 1 < table.rows.len() {
            Some((row + 1, 0))
        } else {
            None
        };
        if let Some((row, col)) = target {
            let at = self.table_cell_content(&table.rows[row].cell_src[col]).start;
            self.set_selection_raw(Selection::caret(at));
        } else if !backward {
            self.edit_table(TableEdit::InsertRowAfter);
            if let Some((table, row, _)) = self.table_cursor() {
                let at = self.table_cell_content(&table.rows[row].cell_src[0]).start;
                self.set_selection_raw(Selection::caret(at));
            }
        }
        true
    }

    pub fn table_newline(&mut self) -> bool {
        let Some((table, row, col)) = self.table_cursor() else {
            return false;
        };
        if let Some(cell) = table.rows.get(row + 1).and_then(|r| r.cell_src.get(col)) {
            let at = self.table_cell_content(cell).start;
            self.set_selection_raw(Selection::caret(at));
        } else {
            self.edit_table(TableEdit::InsertRowAfter);
        }
        true
    }

    pub fn toggle_task_at(&mut self, at: usize) -> bool {
        fn find<'a>(doc: &Document, blocks: &'a [Block], line: usize) -> Option<&'a Block> {
            for block in blocks {
                if let Some(task) = find(doc, &block.children, line) {
                    return Some(task);
                }
                if matches!(
                    block.kind,
                    BlockKind::ListItem {
                        checked: Some(_),
                        ..
                    }
                ) && doc.line_range(block.src.start).start == line
                {
                    return Some(block);
                }
            }
            None
        }
        let line = self.line_range(at);
        let Some(task) = find(self, &self.doc.blocks, line.start) else {
            return false;
        };
        let start = task.src.start;
        let raw = self.source_range(start..line.end);
        let Some(marker) = raw
            .find("[ ]")
            .or_else(|| raw.find("[x]"))
            .or_else(|| raw.find("[X]"))
        else {
            return false;
        };
        let checked = raw.as_bytes()[marker + 1] != b' ';
        let selection = self.selection;
        self.break_undo_group();
        let changed = self.replace(
            start + marker + 1,
            start + marker + 2,
            if checked { " " } else { "x" },
        );
        self.break_undo_group();
        self.set_selection_raw(selection);
        changed
    }
}
