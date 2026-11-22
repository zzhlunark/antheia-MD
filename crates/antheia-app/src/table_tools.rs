//! 表格操作按钮组。
//!
//! ## 为什么只剩「按钮组」而没有「工具条」
//!
//! 这些按钮早先独占一整行（`render_table_tools` 返回带背景色、边框、通高
//! 32px 的一条 bar）。问题是它只在光标进入表格时出现 —— 于是**文档结构一变
//! 就多出一条通栏工具栏**，正文整体往下跳，而且和上方的格式栏长得像两条
//! 同级的栏，视觉上很吵。
//!
//! 用户要求「表格这种工具可以合并到工具条，就不要过多的行数了」。后来并入
//! 格式栏中组，又带来新问题：光标一进表格中组多出 15 个按钮，格式按钮被
//! 挤进省略号、整排位置跳动。
//!
//! 2026-11-22（STABILITY R6）：改为**贴在表格上沿的浮动条**
//! （[`Editor::render_table_float`]）。它是顶层覆盖层，不占文档高度、不改
//! 格式栏排布 —— 进出表格时屏幕上没有任何东西被推动。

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

/// 并入格式栏中组时占用的**坑位数**：引导分隔线 1 + 组间分隔线 3
/// （行/列/对齐/整表四组之间）+ 按钮 [`TABLE_ACTIONS.len()`]。
/// 行数估算（`format_bar_row_count`）按它计，与渲染的元素个数一一对应。
pub(crate) const TABLE_TOOL_SLOTS: usize = TABLE_ACTIONS.len() + 4;

impl Editor {
    /// 光标在表格里时，**并入格式栏中组**的表格按钮序列
    /// （`[分隔线, 按钮×15]`）。调用方（`render_format_bar`）负责判断
    /// 「要不要显示」（[`Self::table_tools_visible`]）并把它接在
    /// 表格网格按钮后面。
    ///
    /// 早先是**单开一行**：行随光标进出表格出现/消失，栏高跟着变，
    /// 拖选穿过表格时内容整体跳一次；并入中组后只影响按钮排布，
    /// 宽窗口下总数不超一行，栏高稳定。
    pub(crate) fn table_tool_items(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let theme = &self.theme;
        let hover = hsla_alpha(theme.hover);
        let gutter = hsla(theme.text_faint);

        let mut items = Vec::with_capacity(TABLE_ACTIONS.len() + 4);
        // 与 format_bar 的 sep 同一规格（1×16、左右 6px）
        items.push(
            div()
                .w(px(1.0))
                .h(px(16.0))
                .mx(px(6.0))
                .bg(hsla(theme.border))
                .into_any_element(),
        );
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
                        .mx(px(6.0))
                        .bg(hsla(theme.border))
                        .into_any_element(),
                );
            }
            let action = *action;
            // tooltip 走**顶层浮层**（`tip_watcher_with` → `render_tip_overlay`），
            // 不走 `icons::button` 的行内气泡 —— 格式栏是 `overflow_hidden`
            // 的，行内气泡会在栏边界被整条裁掉。格式栏主按钮早就走浮层了。
            let entity = cx.entity();
            let key = SharedString::from(*id);
            let label = SharedString::from(*label);
            items.push(
                div()
                    .id(SharedString::from(format!("tipwrap-{id}")))
                    .flex_shrink_0()
                    .on_hover(Self::tip_watcher_with(&entity, key, label))
                    .child(
                        div()
                            .id(SharedString::from(*id))
                            // 与格式按钮同规格（24×24）
                            .w(px(24.0))
                            .h(px(24.0))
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
                    }))
                    .into_any_element(),
            );
        }
        items
    }

    /// 弹层条目（与 [`Self::table_tool_items`] 的坑位一一对应：
    /// 引导分隔线 + 按钮 + 组间分隔线）。给省略号的**列表菜单**用。
    #[allow(dead_code)]
    pub(crate) fn table_tool_entries(&self) -> Vec<crate::format_bar::OverflowEntry> {
        let mut entries = Vec::with_capacity(TABLE_TOOL_SLOTS);
        entries.push(crate::format_bar::OverflowEntry::separator());
        for (i, (_id, icon, label, action)) in TABLE_ACTIONS.iter().enumerate() {
            if i > 0 && group_of(action) != group_of(&TABLE_ACTIONS[i - 1].3) {
                entries.push(crate::format_bar::OverflowEntry::separator());
            }
            let action = *action;
            entries.push(crate::format_bar::OverflowEntry::new(icon, label, move |e, window, cx| {
                if e.is_editable() && e.doc.edit_table(action) {
                    e.after_edit(cx);
                }
                e.focus.focus(window);
            }));
        }
        entries
    }

    /// 表格浮动工具条（STABILITY R6）：光标在表格内时，贴在表格**上沿**
    /// 浮出；表格上沿滚出视口时钉在内容区顶端（与 Typora 一致）。
    ///
    /// 位置读**上一帧**的 `rows` 几何（窗口坐标），与链接浮层同一约定；
    /// 表格整张不在视口里时不画。它是覆盖层：出现 / 消失都不改任何文档
    /// 几何，所以不会推动正文。
    pub(crate) fn render_table_float(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.table_tools_visible() || !self.is_editable() || self.image_crop.is_some() {
            return None;
        }
        let at = self.doc.selection().head;
        let block = self
            .rows
            .iter()
            .find(|r| r.is_table() && at >= r.box_.src_start && at <= r.box_.src_end)
            .map(|r| r.plan.block_index)?;
        let first = self
            .rows
            .iter()
            .find(|r| r.is_table() && r.plan.block_index == block)?;
        const BAR_H: f32 = 30.0;
        let top_limit = self.content_top_y() + 4.0;
        let y = (first.box_.y_top - BAR_H - 4.0).max(top_limit);
        let x = first.box_.text_left;
        let theme = &self.theme;
        Some(
            gpui::deferred(
                div()
                    .id("table-float")
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .h(px(BAR_H))
                    .px(px(4.0))
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .rounded_md()
                    .border_1()
                    .border_color(hsla(theme.border))
                    .bg(hsla(theme.surface))
                    .shadow_md()
                    // 按在浮条上（含按钮之间的空隙）不落到正文：否则会把光标
                    // 挪到浮条下面那一行，表格工具条随即消失。
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // 第一项是「引导分隔线」（并入格式栏时用的），浮条里不需要
                    .children(self.table_tool_items(cx).into_iter().skip(1)),
            )
            .into_any_element(),
        )
    }
}
