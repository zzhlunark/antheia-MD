//! 设置行右侧的控件：开关、分段、步进、字体下拉、动作按钮、只读值、键位。
//! 每个控件的点击都走 `activate_setting` / 清单里的 `set`，与键盘同一条路径。

use gpui::{AnyElement, Entity, SharedString, div, prelude::*, px, svg};

use super::registry::{Control, all};
use crate::editor::Editor;
use crate::list_row::{RowState, row_fill};
use crate::theme_bridge::{hsla, hsla_alpha};
use antheia_theme::Theme;

impl Editor {
    pub(super) fn setting_control(&self, ix: usize, ed: &Entity<Editor>) -> AnyElement {
        let theme = &self.theme;
        let id = all()[ix].id;
        let el_id = |part: &str| SharedString::from(format!("set-{id}-{part}"));
        let activate = |forward: bool| {
            let ed = ed.clone();
            move |_: &gpui::ClickEvent, window: &mut gpui::Window, cx: &mut gpui::App| {
                ed.update(cx, |e, cx| e.activate_setting(ix, forward, window, cx));
            }
        };
        match all()[ix].control {
            Control::Toggle { get, .. } => {
                let on = get(self);
                div()
                    .id(el_id("toggle"))
                    .cursor(gpui::CursorStyle::PointingHand)
                    .flex_shrink_0()
                    .w(px(34.0))
                    .h(px(20.0))
                    .p(px(3.0))
                    .flex()
                    .items_center()
                    .when(on, |d| d.justify_end())
                    .rounded_full()
                    .bg(hsla(if on {
                        theme.accent
                    } else {
                        theme.border_strong
                    }))
                    .child(div().size(px(14.0)).rounded_full().bg(hsla(if on {
                        theme.accent_text
                    } else {
                        theme.surface
                    })))
                    .on_click(activate(true))
                    .into_any_element()
            }
            Control::Choice { options, get, set } => {
                let cur = get(self);
                let active_fill = row_fill(RowState::Selected, false, theme);
                div()
                    .flex_shrink_0()
                    .flex()
                    .p(px(2.0))
                    .gap(px(2.0))
                    .rounded(px(theme.radius_sm))
                    .border_1()
                    .border_color(hsla(theme.border))
                    .children(options.iter().enumerate().map(|(i, label)| {
                        let ed = ed.clone();
                        let active = cur == Some(i);
                        div()
                            .id(el_id(&i.to_string()))
                            .cursor(gpui::CursorStyle::PointingHand)
                            .h(px(24.0))
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .rounded(px(theme.radius_sm))
                            .text_size(px(12.0))
                            .text_color(hsla(if active { theme.text } else { theme.text_muted }))
                            .when_some(active_fill.filter(|_| active), |d, f| d.bg(f))
                            .when(!active, |d| d.hover(|d| d.bg(hsla_alpha(theme.hover))))
                            .child(*label)
                            .on_click(move |_, window, cx| {
                                ed.update(cx, |e, cx| {
                                    set(e, i, window, cx);
                                    cx.notify();
                                });
                            })
                    }))
                    .into_any_element()
            }
            Control::Stepper { unit, get, .. } => div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(small_button(el_id("minus"), "minus", theme).on_click(activate(false)))
                .child(
                    div()
                        .w(px(56.0))
                        .text_center()
                        .text_size(px(12.5))
                        .text_color(hsla(theme.text))
                        .child(format!("{:.0} {unit}", get(self))),
                )
                .child(small_button(el_id("plus"), "plus", theme).on_click(activate(true)))
                .into_any_element(),
            Control::Font => {
                let value = if self.settings.font_family.trim().is_empty() {
                    format!("默认（{}）", self.fonts.body.family)
                } else {
                    self.settings.font_family.trim().to_string()
                };
                div()
                    .id(el_id("font"))
                    .cursor(gpui::CursorStyle::PointingHand)
                    .flex_shrink_0()
                    .w(px(220.0))
                    .h(px(30.0))
                    .pl(px(10.0))
                    .pr(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(theme.radius_sm))
                    .border_1()
                    .border_color(hsla(theme.border))
                    .bg(hsla(theme.surface))
                    .hover(|d| d.bg(hsla_alpha(theme.hover)))
                    .text_size(px(12.5))
                    .text_color(hsla(theme.text))
                    .child(div().flex_1().min_w_0().truncate().child(value))
                    .child(icon("chevron-down", 14.0, hsla(theme.text_muted)))
                    .on_click(activate(true))
                    .into_any_element()
            }
            Control::Action { label, .. } => div()
                .id(el_id("action"))
                .cursor(gpui::CursorStyle::PointingHand)
                .flex_shrink_0()
                .h(px(28.0))
                .px(px(14.0))
                .flex()
                .items_center()
                .rounded(px(theme.radius_sm))
                .border_1()
                .border_color(hsla(theme.border))
                .hover(|d| d.bg(hsla_alpha(theme.hover)))
                .text_size(px(12.5))
                .text_color(hsla(theme.text))
                .child(label)
                .on_click(activate(true))
                .into_any_element(),
            Control::Info(value) => div()
                .flex_shrink_0()
                .text_size(px(12.5))
                .text_color(hsla(theme.text_muted))
                .child(value(self))
                .into_any_element(),
            Control::Keys(keys) => div()
                .flex_shrink_0()
                .h(px(22.0))
                .px(px(7.0))
                .flex()
                .items_center()
                .rounded(px(theme.radius_sm))
                .border_1()
                .border_color(hsla(theme.border))
                .bg(hsla(theme.surface_alt))
                .text_size(px(11.5))
                .text_color(hsla(theme.text_muted))
                .child(keys)
                .into_any_element(),
        }
    }
}

pub(super) fn icon(name: &str, size: f32, color: gpui::Hsla) -> gpui::Svg {
    svg()
        .path(format!("icons/{name}.svg"))
        .size(px(size))
        .flex_shrink_0()
        .text_color(color)
}

fn small_button(id: SharedString, name: &str, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .cursor(gpui::CursorStyle::PointingHand)
        .size(px(24.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(theme.radius_sm))
        .border_1()
        .border_color(hsla(theme.border))
        .hover(|d| d.bg(hsla_alpha(theme.hover)))
        .child(icon(name, 14.0, hsla(theme.text_muted)))
}
