//! 表格动作的唯一清单：键位、右键菜单、浮动工具条提示、命令面板都从这里取。
//!
//! 一个动作改键只改这一处 —— 菜单右侧的快捷键、工具条提示「动作名 · 快捷键」、
//! 命令面板的提示与真正生效的键位不会各说各话。

use super::*;
use crate::context_menu::MenuEntry;
use antheia_doc::TableEdit;
use antheia_markdown::Align;

pub(crate) const KEY_ROW_ABOVE: &str = "Ctrl+Shift+Enter";
pub(crate) const KEY_ROW_BELOW: &str = "Ctrl+Enter";
pub(crate) const KEY_ROW_UP: &str = "Alt+↑";
pub(crate) const KEY_ROW_DOWN: &str = "Alt+↓";
pub(crate) const KEY_ROW_DELETE: &str = "Ctrl+Shift+Backspace";
pub(crate) const KEY_COL_LEFT: &str = "Ctrl+Alt+←";
pub(crate) const KEY_COL_RIGHT: &str = "Ctrl+Alt+→";
pub(crate) const KEY_COL_MOVE_LEFT: &str = "Alt+←";
pub(crate) const KEY_COL_MOVE_RIGHT: &str = "Alt+→";
pub(crate) const KEY_COL_DELETE: &str = "Ctrl+Alt+Backspace";
pub(crate) const KEY_ALIGN_LEFT: &str = "Ctrl+Alt+L";
pub(crate) const KEY_ALIGN_CENTER: &str = "Ctrl+Alt+C";
pub(crate) const KEY_ALIGN_RIGHT: &str = "Ctrl+Alt+R";
pub(crate) const KEY_INSERT_TABLE: &str = "Ctrl+T";
pub(crate) const KEY_TABLE_MENU: &str = "Shift+F10";

/// 一个表格动作：结构编辑 + 显示名 + 快捷键（空串 = 没有单键直达）+ Lucide 图标。
pub(crate) struct TableAction {
    pub edit: TableEdit,
    pub label: &'static str,
    pub keys: &'static str,
    pub icon: &'static str,
}

const fn action(edit: TableEdit, label: &'static str, keys: &'static str, icon: &'static str) -> TableAction {
    TableAction { edit, label, keys, icon }
}

/// 菜单分组的顺序就是数组顺序；组间画分隔线。
/// 插入 | 移动 | 对齐 | 删除（破坏性的一组放最后、用危险色）。
pub(crate) const TABLE_ACTION_GROUPS: &[&[TableAction]] = &[
    &[
        action(TableEdit::InsertRowBefore, "在上方插入行", KEY_ROW_ABOVE, "arrow-up-to-line"),
        action(TableEdit::InsertRowAfter, "在下方插入行", KEY_ROW_BELOW, "arrow-down-to-line"),
        action(TableEdit::InsertColumnBefore, "在左侧插入列", KEY_COL_LEFT, "arrow-left-to-line"),
        action(TableEdit::InsertColumnAfter, "在右侧插入列", KEY_COL_RIGHT, "arrow-right-to-line"),
    ],
    &[
        action(TableEdit::MoveRowUp, "上移行", KEY_ROW_UP, "arrow-up"),
        action(TableEdit::MoveRowDown, "下移行", KEY_ROW_DOWN, "arrow-down"),
        action(TableEdit::MoveColumnLeft, "左移列", KEY_COL_MOVE_LEFT, "arrow-left"),
        action(TableEdit::MoveColumnRight, "右移列", KEY_COL_MOVE_RIGHT, "arrow-right"),
        action(TableEdit::DuplicateTable, "复制一份表格", "", "copy"),
    ],
    &[
        action(TableEdit::Align(Align::Left), "左对齐", KEY_ALIGN_LEFT, "align-left"),
        action(TableEdit::Align(Align::Center), "居中对齐", KEY_ALIGN_CENTER, "align-center"),
        action(TableEdit::Align(Align::Right), "右对齐", KEY_ALIGN_RIGHT, "align-right"),
    ],
    &[
        action(TableEdit::DeleteRow, "删除行", KEY_ROW_DELETE, "row-minus"),
        action(TableEdit::DeleteColumn, "删除列", KEY_COL_DELETE, "column-minus"),
        action(TableEdit::DeleteTable, "删除表格", "", "table-minus"),
    ],
];

pub(crate) fn table_action(edit: TableEdit) -> &'static TableAction {
    TABLE_ACTION_GROUPS
        .iter()
        .flat_map(|group| group.iter())
        .find(|a| a.edit == edit)
        .expect("每个 TableEdit 都在清单里")
}

/// 只在光标位于表格时生效的键位。与全局键冲突的组合（Ctrl+Shift+L 链接、
/// Ctrl+Shift+E 导出）不用：列操作统一走 Ctrl+Alt。
pub(crate) fn table_shortcut(key: &str, m: gpui::Modifiers) -> Option<TableEdit> {
    let ctrl = m.control || m.platform;
    Some(match (key, ctrl, m.shift, m.alt) {
        ("enter", true, false, false) => TableEdit::InsertRowAfter,
        ("enter", true, true, false) => TableEdit::InsertRowBefore,
        ("up", false, false, true) => TableEdit::MoveRowUp,
        ("down", false, false, true) => TableEdit::MoveRowDown,
        ("left", false, false, true) => TableEdit::MoveColumnLeft,
        ("right", false, false, true) => TableEdit::MoveColumnRight,
        ("left", true, false, true) => TableEdit::InsertColumnBefore,
        ("right", true, false, true) => TableEdit::InsertColumnAfter,
        ("backspace", true, true, false) => TableEdit::DeleteRow,
        ("backspace", true, false, true) => TableEdit::DeleteColumn,
        ("l", true, false, true) => TableEdit::Align(Align::Left),
        ("c", true, false, true) => TableEdit::Align(Align::Center),
        ("r", true, false, true) => TableEdit::Align(Align::Right),
        _ => return None,
    })
}

impl Editor {
    /// 执行一个表格结构编辑。光标落点由文档层决定（同一格 / 新格）。
    pub(crate) fn run_table_edit(&mut self, edit: TableEdit, cx: &mut Context<Self>) {
        if self.doc.edit_table(edit) {
            self.after_edit(cx);
        } else {
            cx.notify();
        }
    }

    /// 右键菜单的条目：此刻做不了的（首行上移、末列右移……）置灰。
    pub(crate) fn table_menu_entries(&self) -> Vec<MenuEntry> {
        let Some((row, col, rows, cols)) = self.doc.table_shape() else {
            return Vec::new();
        };
        let mut entries = Vec::new();
        for (i, group) in TABLE_ACTION_GROUPS.iter().enumerate() {
            if i > 0 {
                entries.push(MenuEntry::Separator);
            }
            for a in group.iter() {
                let edit = a.edit;
                let enabled = match edit {
                    TableEdit::MoveRowUp => row >= 2,
                    TableEdit::MoveRowDown => row >= 1 && row + 1 < rows,
                    TableEdit::MoveColumnLeft => col > 0,
                    TableEdit::MoveColumnRight => col + 1 < cols,
                    _ => true,
                };
                let danger = matches!(
                    edit,
                    TableEdit::DeleteRow | TableEdit::DeleteColumn | TableEdit::DeleteTable
                );
                entries.push(
                    MenuEntry::item(a.label, a.keys, move |e, _, cx| e.run_table_edit(edit, cx))
                        .icon(a.icon)
                        .enabled(enabled)
                        .danger(danger),
                );
            }
        }
        entries
    }

    /// 在 `pos` 打开表格菜单（光标须已在表格里）。
    pub(crate) fn open_table_menu(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        if self.view_mode != ViewMode::Edit || self.doc.table_position().is_none() {
            return false;
        }
        let entries = self.table_menu_entries();
        self.open_context_menu(pos, entries, self.focus.clone(), cx);
        true
    }

    /// 右键按在某一格上：先把光标放进那一格（落在已有的多格 / 整表选区里
    /// 则保留选区），再在指针处打开菜单。不在表格上返回 `false`。
    pub(crate) fn open_table_menu_at_point(
        &mut self,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.view_mode != ViewMode::Edit {
            return false;
        }
        let Some(cell) = self.cell_range_at_point(pos) else {
            return false;
        };
        let selection = self.doc.selection().range();
        let inside = !selection.is_empty()
            && selection.start <= cell.start
            && cell.end <= selection.end;
        if !inside {
            self.doc.set_selection_raw(Selection::caret(cell.start));
            self.table_focus = Some(TableFocus::new(cell));
        }
        self.focus.focus(window);
        self.reset_caret_blink();
        self.open_table_menu(pos, cx)
    }

    /// 键盘打开菜单（Shift+F10）：贴在光标下方。
    pub(crate) fn open_table_menu_at_caret(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(rect) = self.caret_rect_at(self.doc.selection().head) else {
            return false;
        };
        self.open_table_menu(rect.bottom_left(), cx)
    }
}
