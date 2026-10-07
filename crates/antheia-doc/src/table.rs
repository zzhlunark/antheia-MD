use crate::{Document, Selection};
use antheia_markdown::{Align, Block, BlockKind};

#[derive(Clone, Copy, Debug)]
pub enum TableEdit {
    InsertRowBefore,
    InsertRowAfter,
    DeleteRow,
    InsertColumnBefore,
    InsertColumnAfter,
    DeleteColumn,
    Align(Align),
}

fn table_at(blocks: &[Block], at: usize) -> Option<&Block> {
    for block in blocks {
        if block.src.start <= at && at <= block.src.end {
            if matches!(block.kind, BlockKind::Table { .. }) {
                return Some(block);
            }
            if let Some(table) = table_at(&block.children, at) {
                return Some(table);
            }
        }
    }
    None
}

impl Document {
    fn table_cursor(&self) -> Option<(&Block, usize, usize)> {
        let at = self.selection.head;
        // 引用内的表格区间可能从 `>` 后开始；按物理行兜底定位。
        let table = table_at(&self.doc.blocks, at)
            .or_else(|| table_at(&self.doc.blocks, self.line_range(at).end))?;
        let line = self.line_range(at).start;
        let row = table
            .rows
            .iter()
            .position(|r| {
                r.cell_src
                    .first()
                    .is_some_and(|c| self.line_range(c.start).start == line)
            })
            .unwrap_or(0);
        let col = table
            .rows
            .get(row)?
            .cell_src
            .iter()
            .enumerate()
            .min_by_key(|(_, c)| c.start.saturating_sub(at).max(at.saturating_sub(c.end)))?
            .0;
        Some((table, row, col))
    }

    pub fn table_position(&self) -> Option<(usize, usize)> {
        self.table_cursor().map(|(_, row, col)| (row, col))
    }

    pub fn edit_table(&mut self, edit: TableEdit) -> bool {
        let Some((table, row, col)) = self.table_cursor() else {
            return false;
        };
        let range = table.src.clone();
        let BlockKind::Table { align, .. } = &table.kind else {
            return false;
        };
        let mut align = align.clone();
        let columns = align.len();
        if columns == 0 {
            return false;
        }
        let old_column_offset = self
            .selection
            .head
            .saturating_sub(table.rows[row].cell_src[col].start);
        let prefix = self.source_range(self.line_range(range.start).start..range.start).into_owned();
        let table_source = self.source_range(range.clone());
        let eol = if table_source.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let trailing = table_source.ends_with('\n');
        let mut rows: Vec<Vec<String>> = table
            .rows
            .iter()
            .map(|r| {
                (0..columns)
                    .map(|c| {
                        r.cell_src
                            .get(c)
                            .map(|range| self.source_range(range.clone()).trim().to_string())
                            .unwrap_or_default()
                    })
                    .collect()
            })
            .collect();
        let mut target = (row, col);
        match edit {
            TableEdit::InsertRowBefore | TableEdit::InsertRowAfter => {
                let index = row + usize::from(matches!(edit, TableEdit::InsertRowAfter));
                rows.insert(index, vec![String::new(); columns]);
                target.0 = index;
            }
            TableEdit::DeleteRow => {
                rows.remove(row);
                target.0 = row.min(rows.len().saturating_sub(1));
            }
            TableEdit::InsertColumnBefore | TableEdit::InsertColumnAfter => {
                let index = col + usize::from(matches!(edit, TableEdit::InsertColumnAfter));
                for row in &mut rows {
                    row.insert(index, String::new());
                }
                align.insert(index, Align::None);
                target.1 = index;
            }
            TableEdit::DeleteColumn => {
                for row in &mut rows {
                    row.remove(col);
                }
                align.remove(col);
                target.1 = col.min(align.len().saturating_sub(1));
            }
            TableEdit::Align(value) => align[col] = value,
        }
        let mut output = String::new();
        if !rows.is_empty() && !align.is_empty() {
            let write_row = |out: &mut String, cells: &[String]| {
                out.push_str("| ");
                out.push_str(&cells.join(" | "));
                out.push_str(" |");
            };
            write_row(&mut output, &rows[0]);
            output.push_str(eol);
            output.push_str(&prefix);
            let separator: Vec<String> = align
                .iter()
                .map(|a| {
                    match a {
                        Align::Left => ":---",
                        Align::Center => ":---:",
                        Align::Right => "---:",
                        Align::None => "---",
                    }
                    .to_string()
                })
                .collect();
            write_row(&mut output, &separator);
            for row in &rows[1..] {
                output.push_str(eol);
                output.push_str(&prefix);
                write_row(&mut output, row);
            }
            if trailing {
                output.push_str(eol);
            }
        }
        self.break_undo_group();
        if !self.replace(range.start, range.end, &output) {
            return false;
        }
        self.break_undo_group();
        if let Some(table) = table_at(&self.doc.blocks, range.start + 1)
            && let Some(cell) = table
                .rows
                .get(target.0)
                .and_then(|r| r.cell_src.get(target.1))
        {
            let at = if matches!(edit, TableEdit::Align(_)) {
                self.floor_boundary((cell.start + old_column_offset).min(cell.end))
            } else {
                cell.start
            };
            self.set_selection_raw(Selection::caret(at));
        }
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
            let at = table.rows[row].cell_src[col].start;
            self.set_selection_raw(Selection::caret(at));
        } else if !backward {
            self.edit_table(TableEdit::InsertRowAfter);
            if let Some((table, row, _)) = self.table_cursor() {
                let at = table.rows[row].cell_src[0].start;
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
            let at = cell.start;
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

#[cfg(test)]
mod tests {
    use super::*;
    use antheia_layout::LayoutParams;
    fn doc() -> Document {
        let mut d = Document::new(
            "| head | value |\n| --- | ---: |\n| a\\|b | **two** |\n",
            LayoutParams::default(),
        );
        d.set_selection_raw(Selection::caret(d.source().find("a\\|b").unwrap()));
        d
    }
    #[test]
    fn structural_edits_preserve_content_and_are_one_undo() {
        for edit in [
            TableEdit::InsertRowBefore,
            TableEdit::InsertRowAfter,
            TableEdit::DeleteRow,
            TableEdit::InsertColumnBefore,
            TableEdit::InsertColumnAfter,
            TableEdit::DeleteColumn,
            TableEdit::Align(Align::Center),
        ] {
            let mut d = doc();
            let original = d.text();
            assert!(d.edit_table(edit));
            assert!(d.table_position().is_some());
            d.undo();
            assert_eq!(d.text(), original);
        }
        let mut d = doc();
        d.edit_table(TableEdit::InsertColumnAfter);
        assert!(d.text().contains("a\\|b") && d.text().contains("**two**"));
    }
    #[test]
    fn tab_appends_rows_and_enter_keeps_column() {
        let mut d = doc();
        d.table_tab(false);
        assert_eq!(d.table_position(), Some((1, 1)));
        let old = d.text();
        d.table_tab(false);
        assert_eq!(d.table_position(), Some((2, 0)));
        d.undo();
        assert_eq!(d.text(), old);
        d.set_selection_raw(Selection::caret(d.source().find("value").unwrap()));
        d.table_newline();
        assert_eq!(d.table_position(), Some((1, 1)));
    }
    #[test]
    fn quoted_tables_keep_prefixes_and_crlf() {
        let source = "> | a | b |\r\n> | --- | --- |\r\n> | c | d |\r\n";
        let mut d = Document::new(source, LayoutParams::default());
        d.set_selection_raw(Selection::caret(source.find("c |").unwrap()));
        assert!(d.edit_table(TableEdit::InsertRowAfter));
        assert!(d.text().contains("\r\n> |  |  |"));
        assert_eq!(d.table_position(), Some((2, 0)));
        d.undo();
        assert_eq!(d.text(), source);
    }
    #[test]
    fn nested_tasks_toggle_without_moving_selection() {
        let source = "> - [ ] first\n>   - [X] child\n";
        let mut d = Document::new(source, LayoutParams::default());
        let at = source.find("child").unwrap();
        d.set_selection_raw(Selection::caret(at));
        assert!(d.toggle_task_at(at));
        assert_eq!(d.selection().head, at);
        assert!(d.text().contains("- [ ] child"));
        assert!(d.text().contains("[ ] first"));
        d.undo();
        assert_eq!(d.text(), source);
    }
}
