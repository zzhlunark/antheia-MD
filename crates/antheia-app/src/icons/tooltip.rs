use super::*;
use gpui::{Animation, AnimationExt, TooltipText, Window};
use std::time::Duration;

struct TooltipBubble {
    label: SharedString,
    background: Hsla,
    foreground: Hsla,
    border: Hsla,
}

impl Render for TooltipBubble {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.0))
            .h(px(26.0))
            .flex()
            .items_center()
            .rounded_md()
            .bg(self.background)
            .text_color(self.foreground)
            .border_1()
            .border_color(self.border)
            .text_size(px(12.0))
            .line_height(px(16.0))
            .whitespace_nowrap()
            .shadow_md()
            .child(self.label.clone())
            .with_animation("tooltip-fade", Animation::new(Duration::from_millis(120)), |bubble, delta| {
                bubble.opacity(delta)
            })
    }
}

pub(crate) fn tooltip<T: StatefulInteractiveElement>(
    control: T,
    label: impl Into<SharedString>,
    theme: &antheia_theme::Theme,
) -> T {
    use crate::theme_bridge::hsla;
    let label = label.into();
    let background = hsla(theme.tooltip_bg);
    let foreground = hsla(theme.tooltip_fg);
    let border = hsla(theme.tooltip_border);
    control.anchored_tooltip(
        TooltipText {
            text: label.clone(),
            background: background.into(),
            foreground: foreground.into(),
        },
        move |_, cx| cx.new(|_| TooltipBubble {
            label: label.clone(), background, foreground, border,
        }).into(),
    )
}
