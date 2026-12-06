//! 表格：选区类型、单元格定位与表格边界查询；网格读写见 `grid`，表格命令见 `ops`。

use crate::{Document, Selection};
use antheia_markdown::{Align, Block, BlockKind};
use std::ops::{Range, RangeInclusive};

mod grid;
mod ops;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

/// 结构编辑的中间态：整张表的格文本矩阵，改完由 `write_table_grid` 整表写回。
struct TableGrid {
    range: Range<usize>,
    /// 表格行的容器前缀（引用里的 `> `），每行照抄。
    prefix: String,
    eol: &'static str,
    trailing: bool,
    rows: Vec<Vec<String>>,
    align: Vec<Align>,
}

/// 拆一行 `| a | b\\|c |` 的格（去掉首尾竖线，跳过转义竖线，格内去空白）。
fn split_pipe_row(line: &str) -> Vec<String> {
    let inner = line.strip_prefix('|').unwrap_or(line);
    let inner = inner.strip_suffix('|').filter(|_| !inner.ends_with("\\|")).unwrap_or(inner);
    let mut cells = vec![String::new()];
    let mut escaped = false;
    for ch in inner.chars() {
        if ch == '|' && !escaped {
            cells.push(String::new());
        } else {
            cells.last_mut().unwrap().push(ch);
        }
        escaped = ch == '\\' && !escaped;
    }
    cells.iter().map(|c| c.trim().to_string()).collect()
}

/// 整表重写后光标在目标格里的落点。
enum Landing {
    /// 第一个可写位置（跳过前导空格）。
    Start,
    /// 内容末尾。
    End,
    /// 距格内容起点的原字节偏移：对齐 / 移动后光标留在「同一格的同一处」。
    Offset(usize),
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
}

#[cfg(test)]
mod tests;

/// 行序调整与整表操作（对齐 Typora 表格工具栏的「上移/下移行、删表、复制表」）。
///
/// 这些操作里最容易出错的是**表头保护**：GFM 的第 0 行是表头，
/// 一旦让它和数据行交换，分隔行 `| --- |` 就落到数据后面，整张表
/// 立刻解析不出来 —— 用户看到的现象是「表格突然没了」，
/// 而且撤销前完全不知道是自己点了「上移」造成的。
#[cfg(test)]
mod row_order_tests;

/// 第二阶段表格交互：Typora 式竖线行建表、逐级选区、制表符复制粘贴、
/// 结构编辑后的光标落点。
#[cfg(test)]
mod interaction_tests;
