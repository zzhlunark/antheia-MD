use crate::{
    editor::Editor,
    icons,
    theme_bridge::{hsla, theme_alpha},
};
use antheia_doc::TableEdit;
use antheia_markdown::Align;
use gpui::{Context, IntoElement, div, prelude::*, px};

impl Editor {
    pub fn render_table_tools(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        let hover = theme_alpha(theme, theme.hover);
        let mut bar = div()
            .id("table-tools")
            .h(px(32.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .overflow_x_scroll()
            .gap(px(3.0))
            .px(px(12.0))
            .bg(hsla(theme.surface))
            .text_color(hsla(theme.text_muted))
            .border_b_1()
            .border_color(hsla(theme.border));
        for (id, icon, label, action) in [
            (
                "table-row-before",
                "arrow-up",
                "在上方插入行",
                TableEdit::InsertRowBefore,
            ),
            (
                "table-row-after",
                "arrow-down",
                "在下方插入行",
                TableEdit::InsertRowAfter,
            ),
            (
                "table-delete-row",
                "trash-2",
                "删除当前行",
                TableEdit::DeleteRow,
            ),
            (
                "table-col-before",
                "arrow-left",
                "在左侧插入列",
                TableEdit::InsertColumnBefore,
            ),
            (
                "table-col-after",
                "arrow-right",
                "在右侧插入列",
                TableEdit::InsertColumnAfter,
            ),
            (
                "table-delete-col",
                "trash-2",
                "删除当前列",
                TableEdit::DeleteColumn,
            ),
            (
                "table-align-left",
                "align-left",
                "当前列左对齐",
                TableEdit::Align(Align::Left),
            ),
            (
                "table-align-center",
                "align-center",
                "当前列居中",
                TableEdit::Align(Align::Center),
            ),
            (
                "table-align-right",
                "align-right",
                "当前列右对齐",
                TableEdit::Align(Align::Right),
            ),
        ] {
            if id == "table-row-before" {
                bar = bar.child(div().mr(px(4.0)).text_size(px(12.0)).child("行"));
            }
            if id == "table-col-before" {
                bar = bar.child(
                    div()
                        .ml(px(12.0))
                        .mr(px(4.0))
                        .text_size(px(12.0))
                        .child("列"),
                );
            }
            if id == "table-align-left" {
                bar = bar.child(
                    div()
                        .w(px(1.0))
                        .h(px(16.0))
                        .mx(px(8.0))
                        .bg(hsla(theme.border)),
                );
            }
            bar = bar.child(
                icons::button(
                    id,
                    icon,
                    label,
                    hsla(theme.text_muted),
                    self.tip_on(id),
                    hsla(theme.tooltip_bg),
                    hsla(theme.tooltip_fg),
                    Editor::tip_watcher(&cx.entity(), id),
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
        bar
    }
}
