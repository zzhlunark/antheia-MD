//! 表格网格读写：把表格块读成 `TableGrid`、写回源码，以及结构编辑 `edit_table`。

use super::*;

impl Document {
    /// 整张表拆成「行 × 列」的格文本矩阵 + 对齐，供结构编辑改完再整表写回。
    pub(super) fn table_grid(&self, table: &Block) -> TableGrid {
        let BlockKind::Table { align, .. } = &table.kind else {
            unreachable!("table_at 只返回表格块")
        };
        let range = table.src.clone();
        let source = self.source_range(range.clone());
        let columns = align.len();
        TableGrid {
            prefix: self.source_range(self.line_range(range.start).start..range.start).into_owned(),
            eol: if source.contains("\r\n") { "\r\n" } else { "\n" },
            trailing: source.ends_with('\n'),
            rows: table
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
                .collect(),
            align: align.clone(),
            range,
        }
    }

    /// 把改过的矩阵整表写回（一个撤销步），光标落进 `target` 格。
    pub(super) fn write_table_grid(&mut self, grid: TableGrid, target: (usize, usize), land: Landing) -> bool {
        let TableGrid { range, prefix, eol, trailing, rows, align } = grid;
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
            let at = match land {
                Landing::Offset(offset) => {
                    let content = self.table_cell_content(cell);
                    self.floor_boundary((content.start + offset).min(content.end))
                }
                Landing::End => self.table_cell_content(cell).end,
                Landing::Start => {
                    let raw = self.source_range(cell.clone());
                    let lead = raw.bytes().take_while(|b| *b == b' ' || *b == b'\t').count();
                    // 整格都是空格时 `lead == raw.len()`，此时停在最后一个
                    // 空格之前（即 `cell.end - 1`），不要越过格子右边界。
                    let lead = lead.min(raw.len().saturating_sub(1));
                    cell.start + lead
                }
            };
            self.set_selection_raw(Selection::caret(at));
        }
        true
    }

    pub fn edit_table(&mut self, edit: TableEdit) -> bool {
        let Some((table, row, col)) = self.table_cursor() else {
            return false;
        };
        let range = table.src.clone();
        // ── 两个「整表级」操作先返回 ──────────────────────
        //
        // 它们不吃 rows/align 那套重写流程：删表要带走表后的空行，
        // 复制表要在表后另起一段。硬塞进下面的 `write_row` 流程反而
        // 会把不该碰的行也重写一遍（用户表里的对齐空格、缩进全变）。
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
                let source = self.source_range(range.clone()).into_owned();
                let eol = if source.contains("\r\n") { "\r\n" } else { "\n" };
                let copy = format!("{eol}{source}");
                self.break_undo_group();
                let ok = self.replace(range.end, range.end, &copy);
                self.break_undo_group();
                return ok;
            }
            _ => {}
        }
        let old_column_offset = self
            .selection
            .head
            .saturating_sub(self.table_cell_content(&table.rows[row].cell_src[col]).start);
        let mut grid = self.table_grid(table);
        let columns = grid.align.len();
        let rows = &mut grid.rows;
        let align = &mut grid.align;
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
                for row in rows.iter_mut() {
                    row.insert(index, String::new());
                }
                align.insert(index, Align::None);
                target.1 = index;
            }
            TableEdit::DeleteColumn => {
                for row in rows.iter_mut() {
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
                for row_cells in rows.iter_mut() {
                    row_cells.swap(col, other);
                }
                align.swap(col, other);
                target.1 = other;
            }
            // 上面已提前返回
            TableEdit::DeleteTable | TableEdit::DuplicateTable => return false,
        }
        // 对齐与移动不换「逻辑上的那一格」：光标保持格内原偏移，
        // 只是格子换了位置；插入 / 删除落到新格（或邻格）的开头。
        let land = match edit {
            TableEdit::Align(_)
            | TableEdit::MoveRowUp
            | TableEdit::MoveRowDown
            | TableEdit::MoveColumnLeft
            | TableEdit::MoveColumnRight => Landing::Offset(old_column_offset),
            _ => Landing::Start,
        };
        self.write_table_grid(grid, target, land)
    }
}
