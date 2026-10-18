//! 表格操作按钮组。
//!
//! ## 为什么只剩「按钮组」而没有「工具条」
//!
//! 这些按钮早先独占一整行（`render_table_tools` 返回带背景色、边框、通高
//! 32px 的一条 bar）。问题是它只在光标进入表格时出现 —— 于是**文档结构一变
//! 就多出一条通栏工具栏**，正文整体往下跳，而且和上方的格式栏长得像两条
//! 同级的栏，视觉上很吵。
//!
//! 用户要求「表格这种工具可以合并到工具条，就不要过多的行数了」。现在这里
//! 只负责产出**一组内联按钮**，由 `format_bar::render_format_bar` 接到同一
//! 行的右侧。外面那层 bar 的样式、边距全部交给格式栏，这里不再重复定义。

use crate::{
    editor::Editor,
    icons,
    theme_bridge::{hsla, theme_alpha},
};
use antheia_doc::TableEdit;
use antheia_markdown::Align;
use gpui::{Context, IntoElement, div, prelude::*, px};

/// 一个表格按钮的静态描述：(id, 图标, 提示文字, 动作)。
///
/// 抽成常量数组是为了让「有哪些按钮」和「怎么画」分开 —— 加一个动作只需要
/// 往表里填一行，不用碰渲染代码。
const TABLE_ACTIONS: &[(&str, &str, &str, TableEdit)] = &[
    ("table-row-before", "arrow-up", "在上方插入行", TableEdit::InsertRowBefore),
    ("table-row-after", "arrow-down", "在下方插入行", TableEdit::InsertRowAfter),
    ("table-delete-row", "trash-2", "删除当前行", TableEdit::DeleteRow),
    ("table-col-before", "arrow-left", "在左侧插入列", TableEdit::InsertColumnBefore),
    ("table-col-after", "arrow-right", "在右侧插入列", TableEdit::InsertColumnAfter),
    ("table-delete-col", "trash-2", "删除当前列", TableEdit::DeleteColumn),
    ("table-align-left", "align-left", "当前列左对齐", TableEdit::Align(Align::Left)),
    ("table-align-center", "align-center", "当前列居中", TableEdit::Align(Align::Center)),
    ("table-align-right", "align-right", "当前列右对齐", TableEdit::Align(Align::Right)),
];

impl Editor {
    /// 光标在表格里时，格式栏右侧追加的一组表格按钮。
    ///
    /// 调用方负责判断「要不要显示」（`table_position().is_some()`）。
    pub fn render_table_tool_buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        let hover = theme_alpha(theme, theme.hover);
        let gutter = hsla(theme.text_faint);

        let mut group = div().flex().items_center().gap(px(1.0));

        for (i, (id, icon, label, action)) in TABLE_ACTIONS.iter().enumerate() {
            // 「行」和「列」两组之间加一道细分隔线。
            // 用索引判断而不是字符串比较：表里的顺序就是分组顺序。
            if i == 3 {
                group = group.child(
                    div()
                        .w(px(1.0))
                        .h(px(12.0))
                        .mx(px(4.0))
                        .bg(hsla(theme.border)),
                );
            }
            if i == 6 {
                group = group.child(
                    div()
                        .w(px(1.0))
                        .h(px(12.0))
                        .mx(px(4.0))
                        .bg(hsla(theme.border)),
                );
            }
            let action = *action;
            group = group.child(
                icons::button(
                    *id,
                    icon,
                    *label,
                    gutter,
                    self.tip_on(*id),
                    crate::theme_bridge::tip_colors(theme),
                    Editor::tip_watcher(&cx.entity(), *id),
                )
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |e, _, window, cx| {
                    if e.is_editable() && e.doc.edit_table(action) {
                        e.after_edit(cx);
                    }
                    e.focus.focus(window);
                    cx.stop_propagation();
                })),
            );
        }
        group
    }
}
