use crate::{Document, Selection};
use antheia_markdown::{Align, Block, BlockKind};
use std::ops::{Range, RangeInclusive};

/// Source line and column intervals for a rectangular selection in one table.
#[derive(Debug)]
pub struct TableSelection {
    lines: RangeInclusive<usize>,
    columns: RangeInclusive<usize>,
}

impl TableSelection {
    pub fn contains(&self, line: usize, column: usize) -> bool {
        self.lines.contains(&line) && self.columns.contains(&column)
    }
}

/// Outcome of routing a source selection through the table editor.
pub enum TableReplacement {
    /// No partial table is selected; edit the source range directly.
    Outside,
    /// The selection would cut through a table boundary or separator.
    Protected,
    /// Only cell contents were replaced. The range is in the resulting document.
    Applied { inserted: Range<usize>, changed: bool },
}

#[derive(Clone, Copy, Debug)]
pub enum TableEdit {
    InsertRowBefore,
    InsertRowAfter,
    DeleteRow,
    InsertColumnBefore,
    InsertColumnAfter,
    DeleteColumn,
    Align(Align),
    /// 当前行与上一行交换。**表头行不能参与交换** ——
    /// 第 0 行在 GFM 里是表头，把它换下去会让整张表变成
    /// 「数据行 + 分隔行错位」，pulldown 直接认不出这是表格。
    MoveRowUp,
    /// 当前行与下一行交换。数据行之间可以随意交换。
    MoveRowDown,
    /// 当前列与左/右一列交换（对齐、表头、数据一起换）。
    MoveColumnLeft,
    MoveColumnRight,
    /// 整张表连同它的空行一起删掉。
    DeleteTable,
    /// 把整张表的源码插到表**后面**空一行处（复制一份）。
    DuplicateTable,
}

fn table_at(blocks: &[Block], at: usize) -> Option<&Block> {
    for block in blocks {
        // **终点开区间**：表格区间含收尾换行，`block.src.end` 恰好是
        // 表后那一行的行首。闭区间会把「光标停在表格后一行」判成
        // 「在表格里」—— Enter 于是走「下一行同列」，光标被跳进
        // 格子（用户报的 bug）。起点保持闭：表头行行首本来就在表格里。
        if block.src.start <= at && at < block.src.end {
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
    fn table_cursor_at(&self, at: usize) -> Option<(&Block, usize, usize)> {
        // 引用内的表格区间可能从 `>` 后开始；按物理行兜底定位。
        let table = table_at(&self.doc.blocks, at)
            .or_else(|| {
                let line = self.line_range(at);
                (line.start < line.end)
                    .then(|| table_at(&self.doc.blocks, line.end - 1))
                    .flatten()
            })?;
        let line = self.rope().byte_to_line(at);
        let row = table
            .rows
            .iter()
            .as_slice()
            .binary_search_by_key(&line, |row| self.rope().byte_to_line(row.cell_src[0].start))
            .ok()?;
        let col = table
            .rows[row].cell_src
            .iter()
            .enumerate()
            .min_by_key(|(_, cell)| {
                let content = self.table_cell_content(cell);
                content.start.saturating_sub(at).max(at.saturating_sub(content.end))
            })?
            .0;
        Some((table, row, col))
    }

    fn table_cursor(&self) -> Option<(&Block, usize, usize)> {
        self.table_cursor_at(self.selection.head)
    }

    /// 在 `at` 处插入**非空行内容**会不会被上方的表格吸收成新行。
    ///
    /// GFM 规定紧跟表格行的非空行属于表格。光标停在表格后的空行上打字，
    /// 字会贴到表格最后一行、被渲染进表格里 —— 空行本来是块边界，
    /// 打一个字就没了（用户报的 bug）。判据：`at` 是空行起点，且正好
    /// 等于某张表格（含收尾换行）的区间终点。
    ///
    /// 只管表格：代码块 / 数学块有闭合围栏不吸收；列表 / 引用的
    /// 惰性续行是另一族问题，不在这里顺手打包。
    pub(crate) fn table_ends_at(&self, at: usize) -> bool {
        at > 0 && table_at(&self.doc.blocks, at - 1).is_some_and(|table| table.src.end == at)
    }

    pub fn table_absorbs_at(&self, at: usize) -> bool {
        let line = self.line_range(at);
        self.table_ends_at(line.start) && self.source_range(line).trim().is_empty()
    }

    pub(crate) fn deletes_table_boundary(&self, range: &Range<usize>) -> bool {
        let first = self.rope().byte_to_line(range.start);
        if first == self.rope().byte_to_line(range.end) {
            return false;
        }
        let line = self.line_range(range.start);
        (range.start == line.end && self.table_ends_at(line.end + 1))
            || (self.table_ends_at(line.start)
                && self.source_range(line.start..range.start).trim().is_empty()
                && !self.source_range(range.end..self.line_range(range.end).end).trim().is_empty())
    }

    pub fn table_position(&self) -> Option<(usize, usize)> {
        self.table_cursor().map(|(_, row, col)| (row, col))
    }

    /// 同 [`Self::table_position`]，但按**给定偏移**判。
    ///
    /// 视图层用它做「表格工具该不该显示」：拖选中按**锚点**判 ——
    /// 锚点在按下那一刻就固定，整个拖选期间工具栏不会中途出现/消失，
    /// 栏高不跳、拖选路径不乱。
    pub fn table_position_at(&self, at: usize) -> Option<(usize, usize)> {
        self.table_cursor_at(at).map(|(_, row, col)| (row, col))
    }

    /// `at` 所在表格的**整块源码区间**（含收尾换行，终点与
    /// [`table_at`] 的开区间语义一致）。
    ///
    /// 供剪贴板用：表格是块级结构，光标停在格子里按 Ctrl+C 应复制
    /// **整张表** —— 只复制一行粘到别处连分隔行都没有，拼不成表。
    pub fn table_src_at(&self, at: usize) -> Option<std::ops::Range<usize>> {
        // 引用内的表格区间可能从 `>` 后开始，按物理行兜底 —— 与
        // `table_cursor_at` 同一套定位。
        let table = table_at(&self.doc.blocks, at)
            .or_else(|| table_at(&self.doc.blocks, self.line_range(at).end))?;
        Some(table.src.clone())
    }

    fn selected_table_cells(
        &self,
        selection: &Range<usize>,
    ) -> Option<(&Block, RangeInclusive<usize>, RangeInclusive<usize>)> {
        if selection.is_empty() || self.show_all_markers {
            return None;
        }
        let (table, first_row, first_col) = self.table_cursor_at(selection.start)?;
        if selection.end > table.src.end
            || (selection.start <= table.src.start && selection.end == table.src.end)
        {
            return None;
        }
        let end_line = self.line_range(selection.end);
        if selection.end == table.src.end && selection.end == end_line.start {
            return None;
        }
        let end = if selection.end == end_line.start {
            self.line_range(selection.end - 1).end
        } else {
            selection.end
        };
        let (_, last_row, last_col) = self.table_cursor_at(end)?;
        Some((
            table,
            first_row..=last_row,
            first_col.min(last_col)..=first_col.max(last_col),
        ))
    }

    pub fn table_selection(&self) -> Option<TableSelection> {
        let (table, rows, columns) = self.selected_table_cells(&self.selection.range())?;
        if rows.start() == rows.end() && columns.start() == columns.end() {
            return None;
        }
        let line = |row: usize| self.rope().byte_to_line(table.rows[row].cell_src[0].start);
        Some(TableSelection {
            lines: line(*rows.start())..=line(*rows.end()),
            columns,
        })
    }

    pub(crate) fn cuts_table(&self, selection: &Range<usize>) -> bool {
        fn cuts(blocks: &[Block], selection: &Range<usize>) -> bool {
            let first = blocks.partition_point(|block| block.src.end <= selection.start);
            blocks[first..]
                .iter()
                .take_while(|block| block.src.start < selection.end)
                .any(|block| {
                    if matches!(block.kind, BlockKind::Table { .. }) {
                        selection.start > block.src.start || selection.end < block.src.end
                    } else {
                        cuts(&block.children, selection)
                    }
                })
        }
        !self.show_all_markers && !selection.is_empty() && cuts(&self.doc.blocks, selection)
    }

    /// Replace highlighted cell content and return the inserted source range for IME.
    pub fn replace_table_selection(
        &mut self,
        selection: &Range<usize>,
        text: &str,
    ) -> TableReplacement {
        let Some((table, rows, columns)) = self.selected_table_cells(selection) else {
            return if self.cuts_table(selection) {
                TableReplacement::Protected
            } else {
                TableReplacement::Outside
            };
        };
        let single = rows.start() == rows.end() && columns.start() == columns.end();
        let text = text.replace('\n', "<br>");
        let mut edits = Vec::new();
        for row in rows {
            let cells = &table.rows[row].cell_src;
            let line = self.line_range(cells[0].start);
            let last_cell = cells.iter().rposition(|cell| cell.start < line.end).unwrap();
            for col in columns.clone() {
                if col > last_cell {
                    break;
                }
                let raw = &cells[col];
                let content = self.table_cell_content(raw);
                let range = if single {
                    selection.start.clamp(content.start, content.end)
                        ..selection.end.clamp(content.start, content.end)
                } else {
                    content.clone()
                };
                let new = if edits.is_empty() { &text } else { "" };
                if new.is_empty() && range == content && !range.is_empty() {
                    if col == 0 && !self.source_range(line.start..raw.start).ends_with('|') {
                        edits.push((raw.start..raw.start, "| ".into()));
                    }
                    edits.push((range, String::new()));
                    if col == last_cell && !self.source_range(raw.end..line.end).starts_with('|') {
                        edits.push((raw.end..raw.end, " |".into()));
                    }
                } else {
                    edits.push((range, new.into()));
                }
            }
        }
        let Some((first, replacement)) = edits.first() else {
            return TableReplacement::Protected;
        };
        let caret = first.start + replacement.len();
        let changed = if let [(range, new)] = edits.as_slice() {
            self.replace(range.start, range.end, new)
        } else {
            self.replace_many(&edits)
        };
        self.set_selection(Selection::caret(caret));
        TableReplacement::Applied {
            inserted: caret - text.len()..caret,
            changed,
        }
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
        // ── 两个「整表级」操作先返回 ──────────────────────
        //
        // 它们不吃 rows/align 那套重写流程：删表要带走表后的空行，
        // 复制表要在表后另起一段。硬塞进下面的 `write_row` 流程反而
        // 会把不该碰的行也重写一遍（用户表里的对齐空格、缩进全变）。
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
        match edit {
            TableEdit::DeleteTable => {
                self.break_undo_group();
                let ok = self.replace(range.start, range.end, "");
                self.break_undo_group();
                return ok;
            }
            TableEdit::DuplicateTable => {
                // 复制出来的内容与原文**逐字节相同**（连对齐空格也保留），
                // 这样用户粘完可以继续用同样的列宽习惯。
                let copy = format!("{eol}{table_source}");
                self.break_undo_group();
                let ok = self.replace(range.end, range.end, &copy);
                self.break_undo_group();
                return ok;
            }
            _ => {}
        }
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
            TableEdit::MoveRowUp => {
                // 表头（第 0 行）不能动，首条数据行也不能与表头交换。
                if row <= 1 {
                    return false;
                }
                rows.swap(row, row - 1);
                target.0 = row - 1;
            }
            TableEdit::MoveRowDown => {
                if row == 0 || row + 1 >= rows.len() {
                    return false;
                }
                rows.swap(row, row + 1);
                target.0 = row + 1;
            }
            TableEdit::MoveColumnLeft | TableEdit::MoveColumnRight => {
                // 边界列没有可交换的邻居：列 0 往左、末列往右都是 no-op，
                // 返回 false 让调用方知道「没动」，不要白走一遍重写。
                let other = match edit {
                    TableEdit::MoveColumnLeft => col.checked_sub(1),
                    _ => Some(col + 1).filter(|c| *c < columns),
                };
                let Some(other) = other else {
                    return false;
                };
                for row_cells in &mut rows {
                    row_cells.swap(col, other);
                }
                align.swap(col, other);
                target.1 = other;
            }
            // 上面已提前返回
            TableEdit::DeleteTable | TableEdit::DuplicateTable => return false,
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
            // ⚠️ 不能直接用 `cell.start` 当光标位置。
            //
            // `cell_src` 的两端**含边界空格**：`|  |  |` 里第一格是
            // `43..45`，也就是 `"  "`（两格空格），而 `|` 在 42。
            // 把光标设到 `cell.start`(=43) 就是 `|` 紧后面那个位置，
            // 用户打的第一个字会插到 `|` 和空格**之间**，源码变成
            // `|X  |  |` —— `| ` 的格式被破坏，表格重新解析后列边界
            // 全变，看起来就是「字跳到隔壁格」。
            //
            // 正确位置是跳掉前导空格后的**第一个可写位置**(=44)：
            // 此时打字得到 `| X |  |`，格式完好。非空单元格同理
            // （`| 列 A |` 会落到 `列` 前面），符合「内容前插入」的直觉。
            let at = if matches!(edit, TableEdit::Align(_)) {
                self.floor_boundary((cell.start + old_column_offset).min(cell.end))
            } else {
                let raw = self.source_range(cell.clone());
                let lead = raw.bytes().take_while(|b| *b == b' ' || *b == b'\t').count();
                // 整格都是空格时 `lead == raw.len()`，此时停在最后一个
                // 空格之前（即 `cell.end - 1`），不要越过格子右边界。
                let lead = lead.min(raw.len().saturating_sub(1));
                cell.start + lead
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

#[cfg(test)]
mod tests {
    use super::*;
    use antheia_layout::LayoutParams;

    #[test]
    fn delete_across_the_last_row_without_a_final_pipe_or_newline() {
        let source = "| A | B |\n| --- | --- |\n甲 | 乙";
        let mut doc = Document::new(source, LayoutParams::default());
        doc.set_selection_raw(Selection {
            anchor: source.find('甲').unwrap(),
            head: source.len(),
        });
        assert!(doc.delete_forward());
        assert_eq!(doc.source(), "| A | B |\n| --- | --- |\n|  |  |");
        assert!(doc.table_position().is_some());
        assert!(doc.undo());
        assert_eq!(doc.source(), source);
    }

    /// **新开一行之后，光标必须落在第一格里，且打字不能破坏表格格式。**
    ///
    /// 用户原话：「利用回车再加一行，那么这时候我在第一格输入，
    /// 会自动跳到第二格」。
    ///
    /// 根因：`edit_table` 重建表格后把光标设到 `cell.start`，但
    /// `cell_src` 的两端**含边界空格**（`|  |  |` 里第一格是 `"  "`），
    /// 所以 `cell.start` 是 `|` 紧后面那一位。第一个字插进去就变成
    /// `|X  |  |`，`| ` 的格式被破坏，重新解析后列边界全变。
    #[test]
    fn insert_row_after_puts_caret_at_a_writable_position_in_column_zero() {
        let mut d = Document::new(
            "| 列 A | 列 B |\n| --- | --- |\n| 1 | 2 |\n",
            LayoutParams::default(),
        );
        // 光标放到最后一行第一格（`| 1 |` 里的 `1`）
        let at = d.source().find("| 1 |").unwrap() + 2;
        d.set_selection_raw(Selection::caret(at));
        assert_eq!(d.table_position(), Some((1, 0)), "前置条件：光标在数据行第一格");

        // 在最后一行按回车 → 新开一行
        assert!(d.table_newline());
        assert_eq!(
            d.source(),
            "| 列 A | 列 B |\n| --- | --- |\n| 1 | 2 |\n|  |  |\n",
            "应当新开一行空行"
        );

        // 新行建好之后，光标所在格必须是第一列
        assert_eq!(
            d.table_position(),
            Some((2, 0)),
            "新行的光标必须在第一格。源码: {:?}",
            d.source()
        );

        // 输入一个字：必须进第一格，且不破坏 `| ` 格式
        d.insert("X");
        assert_eq!(
            d.source(),
            "| 列 A | 列 B |\n| --- | --- |\n| 1 | 2 |\n| X |  |\n",
            "输入的字必须进第一格，且表格格式完好"
        );
        assert_eq!(d.table_position(), Some((2, 0)), "打字后仍在第一格");
    }

    /// 已有内容的格子里新开行，光标同样要落在干净位置。
    #[test]
    fn insert_row_before_does_not_break_the_row_format() {
        let mut d = Document::new(
            "| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n",
            LayoutParams::default(),
        );
        let at = d.source().find("| 甲 |").unwrap() + 2;
        d.set_selection_raw(Selection::caret(at));
        assert!(d.edit_table(TableEdit::InsertRowBefore));
        d.insert("Z");
        // 只在空格表头上面插行时，新行成为表头（分隔行仍在第二行）。
        // 这里只关心「光标位置能干净写字」，格式细节不是本测试的目标。
        assert_eq!(
            d.source(),
            "| Z |  |\n| --- | --- |\n| 甲 | 乙 |\n| 1 | 2 |\n",
            "插行后光标所在格必须能干净地写字"
        );
    }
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

    /// 光标在**别处**时勾选另一条，光标必须一动不动。
    ///
    /// 这是用户报的那个「点一下勾选框，光标跳到下一行」。界面层曾经有一份
    /// 独立的块级重写实现（按 `block_index` 找到整块源码再整体 `replace`），
    /// 那份没有保存/恢复选区 —— 而 `replace` 换了字符会改变文档长度，
    /// `Document` 会把光标钳到新长度上，看起来就是「跳到行尾/下一行」。
    ///
    /// 所以这里把「光标在远处」这个条件写死进测试：只在光标就在勾选行上
    /// 时测，两份实现都能过，测不出差别。
    #[test]
    fn toggling_a_task_moves_no_caret() {
        let source = "- [ ] 第一件事\n- [ ] 第二件事\n\n最后一段。\n";
        let mut d = Document::new(source, LayoutParams::default());
        // 光标放在离两条任务都很远的最后一段里
        let caret = source.find("最后").unwrap() + 6;
        d.set_selection_raw(Selection::caret(caret));

        // 勾第一条（光标不在它上面）
        let first = source.find("第一件事").unwrap();
        assert!(d.toggle_task_at(first));
        assert_eq!(d.selection().head, caret, "勾选第一条后光标动了");
        assert!(d.text().contains("- [x] 第一件事"));

        // 再勾第二条
        let second = d.text().find("第二件事").unwrap();
        assert!(d.toggle_task_at(second));
        assert_eq!(d.selection().head, caret, "勾选第二条后光标动了");
        assert!(d.text().contains("- [x] 第二件事"));

        // 撤销也要把光标留住
        d.undo();
        assert_eq!(d.selection().head, caret, "撤销后光标动了");
    }

    /// 勾选**子任务**不能碰父任务，反之亦然。
    ///
    /// 界面层曾经用「顶层块下标」定位要勾哪一行 —— 而父任务和它的
    /// 子任务属于**同一个顶层块**，下标完全一样，于是点子的框、
    /// 勾上了父的。这里钉住底层的行为：按行起点定位时必须精确。
    #[test]
    fn toggling_a_child_leaves_its_parent_alone() {
        let source = "- [ ] parent\n  - [ ] child\n    - [ ] grand\n";
        let mut d = Document::new(source, LayoutParams::default());

        // 点子任务那一行
        assert!(d.toggle_task_at(source.find("child").unwrap()));
        assert_eq!(d.text(), "- [ ] parent\n  - [x] child\n    - [ ] grand\n");

        // 点孙任务那一行
        let grand = d.text().find("grand").unwrap();
        assert!(d.toggle_task_at(grand));
        assert_eq!(
            d.text(),
            "- [ ] parent\n  - [x] child\n    - [x] grand\n"
        );

        // 点父任务那一行
        assert!(d.toggle_task_at(0));
        assert_eq!(
            d.text(),
            "- [x] parent\n  - [x] child\n    - [x] grand\n"
        );
    }

    /// 父任务已勾选时，点子任务仍然只动子任务。
    #[test]
    fn a_checked_parent_does_not_absorb_a_child_toggle() {
        let source = "- [x] parent\n  - [ ] child\n";
        let mut d = Document::new(source, LayoutParams::default());
        assert!(d.toggle_task_at(source.find("child").unwrap()));
        assert_eq!(d.text(), "- [x] parent\n  - [x] child\n");
    }

    /// **光标停在任务行上时，`task_checked` 照样要有值。**
    ///
    /// 这一条是「用鼠标点勾选框，点完光标还在那一行，文字不变灰」的
    /// 回归测试。光标行是源码态 —— 标记露出来、`indents` 是空的 ——
    /// 但「已勾选」这个事实必须还能读到，否则整行压暗就失效了。
    #[test]
    fn a_caret_row_still_reports_its_checked_state() {
        let source = "- [x] done\n- [ ] todo\n";
        let mut d = Document::new(source, LayoutParams::default());

        // 光标停在第一条上
        d.set_selection_raw(Selection { anchor: 3, head: 3 });
        let line = &d.layout().lines[0];
        assert!(
            line.indents.is_empty(),
            "光标行应该露出源码、没有装饰标记"
        );
        assert_eq!(line.task_checked, Some(true), "光标行丢了勾选态");

        // 光标移到第二条：第一条不再有装饰，但仍然报已完成
        let caret = source.find("todo").unwrap();
        d.set_selection_raw(Selection { anchor: caret, head: caret });
        let lay = d.layout();
        assert_eq!(lay.lines[0].task_checked, Some(true));
        assert_eq!(lay.lines[1].task_checked, Some(false));
    }

    /// 普通段落行 `task_checked` 必须是 `None`，不能被误认成未勾选。
    ///
    /// `None` 与 `Some(false)` 的区别很重要：前者根本不画勾选框，
    /// 后者要画一个空框。
    #[test]
    fn a_plain_paragraph_is_not_a_task() {
        let d = Document::new("普通文字\n", LayoutParams::default());
        assert_eq!(d.layout().lines[0].task_checked, None);
    }

    /// 嵌套任务：每一行报自己的勾选态，父子互不干扰。
    #[test]
    fn nested_tasks_report_their_own_state() {
        let source = "- [x] parent\n  - [ ] child\n";
        let d = Document::new(source, LayoutParams::default());
        let lay = d.layout();
        assert_eq!(lay.lines[0].task_checked, Some(true));
        assert_eq!(lay.lines[1].task_checked, Some(false));
    }

    /// 勾选改的是**选区**意义上的光标，所以有选中范围时也要原样保留。
    #[test]
    fn toggling_a_task_keeps_a_selection() {
        let source = "- [ ] 待办\n\n选中的这段话。\n";
        let mut d = Document::new(source, LayoutParams::default());
        let sel_start = source.find("选中").unwrap();
        let sel_end = source.find("这段话").unwrap() + "这段话".len();
        d.set_selection_raw(Selection {
            anchor: sel_start,
            head: sel_end,
        });
        assert!(d.toggle_task_at(source.find("待办").unwrap()));
        assert_eq!(d.selection().anchor, sel_start);
        assert_eq!(d.selection().head, sel_end);
    }
}

/// 行序调整与整表操作（对齐 Typora 表格工具栏的「上移/下移行、删表、复制表」）。
///
/// 这些操作里最容易出错的是**表头保护**：GFM 的第 0 行是表头，
/// 一旦让它和数据行交换，分隔行 `| --- |` 就落到数据后面，整张表
/// 立刻解析不出来 —— 用户看到的现象是「表格突然没了」，
/// 而且撤销前完全不知道是自己点了「上移」造成的。
#[cfg(test)]
mod row_order_tests {
    use super::*;
    use antheia_layout::LayoutParams;

    const TABLE: &str = "| 列 A | 列 B |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n| 5 | 6 |\n";

    fn doc() -> Document {
        Document::new(TABLE, LayoutParams::default())
    }

    /// 把光标放到含 `needle` 的那一行第一格。
    fn caret_on_line(d: &mut Document, needle: &str) {
        let at = d.source().find(needle).expect("测试数据里找不到这一行") + 2;
        d.set_selection_raw(Selection::caret(at));
    }

    #[test]
    fn move_row_up_swaps_with_the_row_above() {
        let mut d = doc();
        caret_on_line(&mut d, "| 3 |");
        assert!(d.edit_table(TableEdit::MoveRowUp));
        let src = d.source().to_string();
        // `3` 那一行整体上移一行
        assert!(
            src.find("| 3 | 4 |").unwrap() < src.find("| 1 | 2 |").unwrap(),
            "上行之后 3 应在 1 之前，实际:\n{src}"
        );
    }

    #[test]
    fn move_row_down_swaps_with_the_row_below() {
        let mut d = doc();
        caret_on_line(&mut d, "| 1 |");
        assert!(d.edit_table(TableEdit::MoveRowDown));
        let src = d.source().to_string();
        assert!(
            src.find("| 3 | 4 |").unwrap() < src.find("| 1 | 2 |").unwrap(),
            "下行之后 3 应在 1 之前，实际:\n{src}"
        );
    }

    /// **表头不能上移** —— 这是本组测试里最重要的一条。
    ///
    /// 光标停在表头时按「上移」，必须什么都不做（返回 false），
    /// 而不是把表头和数据行交换。
    #[test]
    fn move_row_up_on_the_header_does_nothing() {
        let mut d = doc();
        caret_on_line(&mut d, "| 列 A |");
        assert_eq!(d.table_position().map(|(r, _)| r), Some(0), "前置条件：在表头");
        assert!(!d.edit_table(TableEdit::MoveRowUp), "表头不该能上移");
        assert!(!d.edit_table(TableEdit::MoveRowDown), "表头不该能下移");
        assert_eq!(d.source(), TABLE, "被拒绝的操作必须一个字节都不改");
        caret_on_line(&mut d, "| 1 |");
        assert!(!d.edit_table(TableEdit::MoveRowUp), "首条数据行不该与表头交换");
        assert_eq!(d.source(), TABLE);
    }

    /// 最后一行不能再下移。
    #[test]
    fn move_row_down_on_the_last_row_does_nothing() {
        let mut d = doc();
        caret_on_line(&mut d, "| 5 |");
        assert!(!d.edit_table(TableEdit::MoveRowDown));
        assert_eq!(d.source(), TABLE);
    }

    /// 交换之后**表格仍然是表格** —— 防的是「换完散架」。
    #[test]
    fn the_table_still_parses_after_swapping_rows() {
        let mut d = doc();
        caret_on_line(&mut d, "| 3 |");
        assert!(d.edit_table(TableEdit::MoveRowUp));
        // 重新解析：应当仍是一个 Table 块，且 4 行数据（表头 + 分隔 + 3 行）
        let blocks: Vec<_> = d
            .block_doc()
            .blocks
            .iter()
            .filter(|b| matches!(b.kind, BlockKind::Table { .. }))
            .collect();
        assert_eq!(blocks.len(), 1, "交换行之后表格不能拆成两半");
        assert_eq!(blocks[0].rows.len(), 4, "表头 + 3 行数据");
    }

    #[test]
    fn move_column_swaps_cells_alignment_and_caret() {
        let source = "| A | B |\n| :--- | ---: |\n| 1 | 2 |\n";
        let mut d = Document::new(source, LayoutParams::default());
        d.set_selection_raw(Selection::caret(source.find('A').unwrap()));
        assert!(d.edit_table(TableEdit::MoveColumnRight));
        assert_eq!(d.source(), "| B | A |\n| ---: | :--- |\n| 2 | 1 |\n");
        assert_eq!(d.table_position(), Some((0, 1)));
        assert!(d.edit_table(TableEdit::MoveColumnLeft));
        assert_eq!(d.source(), source);
        assert!(!d.edit_table(TableEdit::MoveColumnLeft));
        d.undo();
        assert_eq!(d.source(), "| B | A |\n| ---: | :--- |\n| 2 | 1 |\n");
    }

    #[test]
    fn delete_table_removes_every_line() {
        let mut d = Document::new(
            "前面。\n\n| 列 A | 列 B |\n| --- | --- |\n| 1 | 2 |\n\n后面。\n",
            LayoutParams::default(),
        );
        caret_on_line(&mut d, "| 1 |");
        assert!(d.edit_table(TableEdit::DeleteTable));
        let src = d.source().to_string();
        assert!(!src.contains("| 列 A |"), "表格行必须全部消失，实际:\n{src}");
        assert!(src.contains("前面。"), "表格前面的内容不能动");
        assert!(src.contains("后面。"), "表格后面的内容不能动");
    }

    /// 复制表：原文不动，表后多出一份**逐字节相同**的副本。
    #[test]
    fn duplicate_table_appends_an_identical_copy() {
        let mut d = doc();
        caret_on_line(&mut d, "| 1 |");
        assert!(d.edit_table(TableEdit::DuplicateTable));
        let src = d.source().to_string();
        assert!(src.starts_with(TABLE), "原文必须原地不动，实际:\n{src}");
        assert_eq!(
            src.matches("| 列 A | 列 B |").count(),
            2,
            "应当有两份表头"
        );
        // 两份之间要隔一个空行，否则会被解析成同一张表
        let blocks = d
            .block_doc()
            .blocks
            .iter()
            .filter(|b| matches!(b.kind, BlockKind::Table { .. }))
            .count();
        assert_eq!(blocks, 2, "复制出来的必须是**独立的**第二张表");
    }
}
