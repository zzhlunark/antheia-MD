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
    theme_bridge::{hsla, hsla_alpha},
};
use antheia_doc::TableEdit;
use antheia_markdown::Align;
use gpui::{Context, IntoElement, SharedString, div, prelude::*, px};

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
    ("table-delete-row", "trash-2", "删除当前行", TableEdit::DeleteRow),
    // ── 列 ──────────────────────────────
    ("table-col-before", "arrow-left", "在左侧插入列", TableEdit::InsertColumnBefore),
    ("table-col-after", "arrow-right", "在右侧插入列", TableEdit::InsertColumnAfter),
    ("table-move-col-left", "chevrons-left", "左移当前列", TableEdit::MoveColumnLeft),
    ("table-move-col-right", "chevrons-right", "右移当前列", TableEdit::MoveColumnRight),
    ("table-delete-col", "trash-2", "删除当前列", TableEdit::DeleteColumn),
    // ── 对齐 ────────────────────────────
    ("table-align-left", "align-left", "当前列左对齐", TableEdit::Align(Align::Left)),
    ("table-align-center", "align-center", "当前列居中", TableEdit::Align(Align::Center)),
    ("table-align-right", "align-right", "当前列右对齐", TableEdit::Align(Align::Right)),
    // ── 整表 ────────────────────────────
    ("table-duplicate", "copy", "复制整张表", TableEdit::DuplicateTable),
    ("table-delete", "trash-2", "删除整张表", TableEdit::DeleteTable),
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

impl Editor {
    /// 光标在表格里时，格式栏右侧追加的一组表格按钮。
    ///
    /// 调用方负责判断「要不要显示」（`table_position().is_some()`）。
    pub fn render_table_tool_buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        let hover = hsla_alpha(theme.hover);
        let gutter = hsla(theme.text_faint);

        let mut group = div().flex().items_center().gap(px(1.0));

        for (i, (id, icon, label, action)) in TABLE_ACTIONS.iter().enumerate() {
            // 组与组之间加一道细分隔线。
            //
            // 判据是「本项与前一项不同组」，不是写死的索引 ——
            // 写死索引在加按钮时必然错位（见 `group_of` 的注释）。
            if i > 0 && group_of(action) != group_of(&TABLE_ACTIONS[i - 1].3) {
                group = group.child(
                    div()
                        .w(px(1.0))
                        .h(px(12.0))
                        .mx(px(4.0))
                        .bg(hsla(theme.border)),
                );
            }
            let action = *action;
            // tooltip 走**顶层浮层**（`tip_watcher_with` → `render_tip_overlay`），
            // 不走 `icons::button` 的行内气泡 —— 格式栏是 `overflow_hidden`
            // 的，行内气泡会在栏边界被整条裁掉，13 个表格按钮的提示
            // 一个都看不见（BACKLOG P3）。格式栏主按钮早就走浮层了。
            let entity = cx.entity();
            let key = SharedString::from(*id);
            let label = SharedString::from(*label);
            group = group.child(
                div()
                    .id(SharedString::from(format!("tipwrap-{id}")))
                    .flex_shrink_0()
                    .on_hover(Self::tip_watcher_with(&entity, key, label))
                    .child(
                        div()
                            .id(SharedString::from(*id))
                            .w(px(26.0))
                            .h(px(26.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor(gpui::CursorStyle::PointingHand)
                            .text_color(gutter)
                            .hover(move |s| s.bg(hover))
                            .child(
                                gpui::svg()
                                    .path(format!("icons/{icon}.svg"))
                                    .size(px(16.0))
                                    .text_color(gutter),
                            ),
                    )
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
