//! 表格浮动工具条；按可见行定位，不占文档高度。

use super::Editor;
use crate::{icons::icon_button, theme_bridge::hsla};
use antheia_doc::TableEdit;
use antheia_markdown::Align;
use gpui::{Context, IntoElement, div, prelude::*, px};

/// 一个表格按钮的静态描述：(id, 图标, 提示文字, 动作)。
///
/// 抽成常量数组是为了让「有哪些按钮」和「怎么画」分开 —— 加一个动作只需要
/// 往表里填一行，不用碰渲染代码。
const TABLE_ACTIONS: &[(&str, &str, &str, TableEdit)] = &[
    // ── 行 ──────────────────────────────
    ("table-row-before", "arrow-up", "在上方插入行", TableEdit::InsertRowBefore),
    ("table-row-after", "arrow-down", "在下方插入行", TableEdit::InsertRowAfter),
    ("table-move-row-up", "chevrons-up", "上移当前行", TableEdit::MoveRowUp),
    ("table-move-row-down", "chevrons-down", "下移当前行", TableEdit::MoveRowDown),
    ("table-delete-row", "row-minus", "删除当前行", TableEdit::DeleteRow),
    // ── 列 ──────────────────────────────
    ("table-col-before", "arrow-left", "在左侧插入列", TableEdit::InsertColumnBefore),
    ("table-col-after", "arrow-right", "在右侧插入列", TableEdit::InsertColumnAfter),
    ("table-move-col-left", "chevrons-left", "左移当前列", TableEdit::MoveColumnLeft),
    ("table-move-col-right", "chevrons-right", "右移当前列", TableEdit::MoveColumnRight),
    ("table-delete-col", "column-minus", "删除当前列", TableEdit::DeleteColumn),
    // ── 对齐 ────────────────────────────
    ("table-align-left", "align-left", "当前列左对齐", TableEdit::Align(Align::Left)),
    ("table-align-center", "align-center", "当前列居中", TableEdit::Align(Align::Center)),
    ("table-align-right", "align-right", "当前列右对齐", TableEdit::Align(Align::Right)),
    // ── 整表 ────────────────────────────
    ("table-duplicate", "copy", "复制整张表", TableEdit::DuplicateTable),
    ("table-delete", "table-minus", "删除整张表", TableEdit::DeleteTable),
];

/// 一个动作属于哪一组。用于在组与组之间画分隔线。
///
/// 早先是写死「第 3 个之后加线、第 6 个之后加线」。这次加了四个按钮之后
/// 那个写法会把分隔线插到「上移」和「下移」中间 —— 加按钮时一定会踩，
/// 所以改成按语义判断。
fn group_of(action: &TableEdit) -> u8 {
    match action {
        TableEdit::InsertRowBefore
        | TableEdit::InsertRowAfter
        | TableEdit::MoveRowUp
        | TableEdit::MoveRowDown
        | TableEdit::DeleteRow => 0,
        TableEdit::InsertColumnBefore
        | TableEdit::InsertColumnAfter
        | TableEdit::MoveColumnLeft
        | TableEdit::MoveColumnRight
        | TableEdit::DeleteColumn => 1,
        TableEdit::Align(_) => 2,
        TableEdit::DeleteTable | TableEdit::DuplicateTable => 3,
    }
}

const BUTTON: f32 = 24.0;
const GAP: f32 = 2.0;
const PAD: f32 = 4.0;
const SEPARATOR: f32 = 9.0;
const HEIGHT: f32 = 30.0;
const GROUPS: usize = 4;

impl Editor {
    fn table_tool_items(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let theme = &self.theme;
        let mut items = Vec::with_capacity(TABLE_ACTIONS.len() + GROUPS - 1);
        for (i, (id, icon, label, action)) in TABLE_ACTIONS.iter().enumerate() {
            // 组与组之间加一道细分隔线。
            //
            // 判据是「本项与前一项不同组」，不是写死的索引 ——
            // 写死索引在加按钮时必然错位（见 `group_of` 的注释）。
            if i > 0 && group_of(action) != group_of(&TABLE_ACTIONS[i - 1].3) {
                items.push(
                    div()
                        .w(px(1.0))
                        .h(px(16.0))
                        .mx(px((SEPARATOR - 1.0) / 2.0))
                        .bg(hsla(theme.border))
                        .into_any_element(),
                );
            }
            let action = *action;
            let color = hsla(match action {
                TableEdit::DeleteRow | TableEdit::DeleteColumn | TableEdit::DeleteTable => theme.danger,
                _ => theme.text_muted,
            });
            items.push(
                icon_button(*id, icon, *label, color, BUTTON, theme)
                    .on_click(cx.listener(move |editor, _, window, cx| {
                        if editor.doc.edit_table(action) {
                            editor.after_edit(cx);
                        }
                        editor.focus.focus(window);
                        cx.stop_propagation();
                    }))
                    .into_any_element(),
            );
        }
        items
    }

    pub(super) fn render_table_float(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.table_tools_visible() || self.image_crop.is_some() || self.show_settings || self.palette.open {
            return None;
        }
        let at = if self.dragging { self.drag_anchor } else { self.doc.selection().head };
        let block = self
            .rows
            .iter()
            .find(|r| r.is_table() && at >= r.box_.src_start && at <= r.box_.src_end)
            .map(|r| r.plan.block_index)?;
        let first = self
            .rows
            .iter()
            .find(|r| r.is_table() && r.plan.block_index == block)?;
        let top_limit = self.content_top_y() + 4.0;
        let y = (first.box_.y_top - HEIGHT - 4.0).max(top_limit);
        let width = TABLE_ACTIONS.len() as f32 * (BUTTON + GAP)
            + (GROUPS - 1) as f32 * (SEPARATOR + GAP) + 2.0 * PAD + 2.0 - GAP;
        let x = first.box_.text_left.min(self.window_width - width - PAD).max(PAD);
        let theme = &self.theme;
        Some(
            gpui::deferred(
                div()
                    .id("table-float")
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .h(px(HEIGHT))
                    .px(px(PAD))
                    .flex()
                    .items_center()
                    .gap(px(GAP))
                    .rounded_md()
                    .border_1()
                    .border_color(hsla(theme.border))
                    .bg(hsla(theme.surface))
                    .shadow_md()
                    // 按在浮条上（含按钮之间的空隙）不落到正文：否则会把光标
                    // 挪到浮条下面那一行，表格工具条随即消失。
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(self.table_tool_items(cx)),
            )
            .into_any_element(),
        )
    }
}
