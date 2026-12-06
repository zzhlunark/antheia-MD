//! 表格边缘的插入行 / 列提示（`TableInsertHint`）。

use super::*;

impl Editor {
    /// 悬停在表格边缘时的「＋」插入点。
    ///
    /// 行：左侧槽里、两行交界（或末行下沿）附近 → 在上一行下方插入；
    /// 列：表格下沿下方、两列交界（或末列右沿）附近 → 在左一列右侧插入。
    /// 几何全部读上一帧画出的 `rows`（与命中测试同一份），不另算。
    /// 列的「＋」放在下沿而不是上沿：上沿被浮动工具条占着。
    pub(crate) fn table_insert_hint_at(&self, pos: Point<Pixels>) -> Option<TableInsertHint> {
        const REACH: f32 = 7.0;
        const GUTTER: f32 = 22.0;
        let (x, y) = (f32::from(pos.x), f32::from(pos.y));
        for row in self.rows.iter().filter(|r| r.is_table()) {
            let (Some(first), Some(spec)) = (row.cells.first(), row.plan.table.as_ref()) else {
                continue;
            };
            let bottom = row.box_.y_top + row.box_.height;
            if x >= first.x - GUTTER && x < first.x && (y - bottom).abs() <= REACH {
                return Some(TableInsertHint {
                    at: first.src.start,
                    edit: TableEdit::InsertRowAfter,
                    x: first.x - GUTTER / 2.0,
                    y: bottom,
                });
            }
            if spec.row_index + 1 == spec.total_rows && y > bottom && y <= bottom + 2.0 * REACH + 2.0 {
                for cell in &row.cells {
                    let edge = cell.x + cell.width;
                    if (x - edge).abs() <= REACH {
                        return Some(TableInsertHint {
                            at: cell.src.start,
                            edit: TableEdit::InsertColumnAfter,
                            x: edge,
                            y: bottom + REACH + 1.0,
                        });
                    }
                }
            }
        }
        None
    }

    /// 鼠标移动时更新「＋」；只在变化时重绘。
    pub(crate) fn update_table_insert_hint(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let hint = if self.view_mode == ViewMode::Edit && self.is_editable() {
            self.table_insert_hint_at(pos)
        } else {
            None
        };
        if hint != self.table_insert_hint {
            self.table_insert_hint = hint;
            cx.notify();
        }
    }
}

/// 表格边缘「＋」：点下去把光标放进 `at` 所在格再执行 `edit`。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TableInsertHint {
    pub at: usize,
    pub edit: TableEdit,
    /// 按钮中心（窗口坐标）
    pub x: f32,
    pub y: f32,
}
