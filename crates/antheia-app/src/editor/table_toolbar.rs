//! 表格浮动工具条；按可见行定位，不占文档高度。
//!
//! 只留最常用的「列对齐」三选一，其余动作收进「更多」—— 它打开的就是
//! 右键菜单那一份（`table_menu`），两处不会各列一套。提示只写
//! 「动作名 · 快捷键」。

use super::Editor;
use super::table_menu::{KEY_TABLE_MENU, table_action};
use crate::{icons::icon_button, theme_bridge::{hsla, hsla_alpha}};
use antheia_doc::TableEdit;
use antheia_markdown::Align;
use gpui::{AnimationExt, Context, IntoElement, div, point, prelude::*, px};

const ALIGNS: &[(&str, &str, Align)] = &[
    ("table-align-left", "align-left", Align::Left),
    ("table-align-center", "align-center", Align::Center),
    ("table-align-right", "align-right", Align::Right),
];

const BUTTON: f32 = 24.0;
const GAP: f32 = 2.0;
const PAD: f32 = 4.0;
const SEPARATOR: f32 = 9.0;
const HEIGHT: f32 = 30.0;
/// 三个对齐 + 分隔线 + 「更多」。
const WIDTH: f32 = 4.0 * (BUTTON + GAP) + SEPARATOR + GAP + 2.0 * PAD + 2.0 - GAP;

fn tip(label: &str, keys: &str) -> String {
    if keys.is_empty() { label.to_string() } else { format!("{label} · {keys}") }
}

impl Editor {
    /// 浮条左上角（窗口坐标）。`None` = 此刻不显示。
    fn table_float_origin(&self) -> Option<(f32, f32)> {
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
        let x = first.box_.text_left.min(self.window_width - WIDTH - PAD).max(PAD);
        Some((x, y))
    }

    pub(super) fn render_table_float(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let (x, y) = self.table_float_origin()?;
        let theme = &self.theme;
        let current = self.doc.table_align();
        let mut items: Vec<gpui::AnyElement> = ALIGNS
            .iter()
            .map(|&(id, icon, align)| {
                let action = table_action(TableEdit::Align(align));
                let active = current == Some(align);
                let color = hsla(if active { theme.accent } else { theme.text_muted });
                icon_button(id, icon, tip(action.label, action.keys), color, BUTTON, theme)
                    .when(active, |d| d.bg(hsla_alpha(theme.hover)))
                    .on_click(cx.listener(move |editor, _, window, cx| {
                        editor.run_table_edit(TableEdit::Align(align), cx);
                        editor.focus.focus(window);
                        cx.stop_propagation();
                    }))
                    .into_any_element()
            })
            .collect();
        items.push(
            div()
                .w(px(1.0))
                .h(px(16.0))
                .mx(px((SEPARATOR - 1.0) / 2.0))
                .bg(hsla(theme.border))
                .into_any_element(),
        );
        // 「更多」从按钮正下方展开同一份右键菜单；坐标按浮条几何算，
        // 键盘触发与鼠标点击落在同一处。
        let more_x = x + PAD + 1.0 + 3.0 * (BUTTON + GAP) + SEPARATOR + GAP;
        let more_y = y + HEIGHT + 2.0;
        items.push(
            icon_button("table-more", "ellipsis", tip("更多", KEY_TABLE_MENU), hsla(theme.text_muted), BUTTON, theme)
                .on_click(cx.listener(move |editor, _, window, cx| {
                    editor.open_table_menu(point(px(more_x), px(more_y)), cx);
                    editor.focus.focus(window);
                    cx.stop_propagation();
                }))
                .into_any_element(),
        );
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
                    .rounded(px(theme.radius_md))
                    .border_1()
                    .border_color(hsla(theme.border))
                    .bg(hsla(theme.surface))
                    .shadow_md()
                    // 按在浮条上（含按钮之间的空隙）不落到正文：否则会把光标
                    // 挪到浮条下面那一行，表格工具条随即消失。
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(items),
            )
            .into_any_element(),
        )
    }

    /// 表格边缘的「＋」：90ms 淡入（`micro`），播完停帧；只改自身绘制坐标。
    pub(super) fn render_table_insert_hint(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let hint = self.table_insert_hint?;
        if self.context_menu_open() || self.palette.open || self.show_settings {
            return None;
        }
        const SIZE: f32 = 18.0;
        let theme = &self.theme;
        let action = table_action(hint.edit);
        let button = icon_button(
            format!("table-insert-hint-{}", hint.at),
            "plus",
            tip(action.label, action.keys),
            hsla(theme.accent),
            SIZE,
            theme,
        )
        .rounded_full()
        .border_1()
        .border_color(hsla(theme.border))
        .bg(hsla(theme.surface))
        .shadow_sm()
        .occlude()
        .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |editor, _, window, cx| {
            editor.doc.set_selection_raw(antheia_doc::Selection::caret(hint.at));
            editor.table_focus = None;
            editor.table_insert_hint = None;
            editor.run_table_edit(hint.edit, cx);
            editor.focus.focus(window);
            cx.stop_propagation();
        }));
        Some(
            gpui::deferred(
                div()
                    .absolute()
                    .left(px(hint.x - SIZE / 2.0))
                    .top(px(hint.y - SIZE / 2.0))
                    .child(button)
                    .with_animation(
                        ("table-insert-hint-fade", hint.at),
                        crate::motion::animation(crate::motion::MICRO, crate::motion::ease_out),
                        |d, t| d.opacity(t),
                    ),
            )
            .into_any_element(),
        )
    }
}
