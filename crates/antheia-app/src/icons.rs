use gpui::{AssetSource, Context, Hsla, SharedString, Window, div, prelude::*, px, svg};
use std::borrow::Cow;

pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let bytes: &[u8] = match path {
            "icons/arrow-up.svg" => include_bytes!("../assets/icons/arrow-up.svg"),
            "icons/arrow-down.svg" => include_bytes!("../assets/icons/arrow-down.svg"),
            "icons/x.svg" => include_bytes!("../assets/icons/x.svg"),
            "icons/panel-left.svg" => include_bytes!("../assets/icons/panel-left.svg"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(bytes)))
    }
    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

struct Tooltip(&'static str);
impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.0))
            .py(px(4.0))
            .text_size(px(12.0))
            .bg(gpui::rgb(0x242424))
            .text_color(gpui::white())
            .child(self.0)
    }
}

pub fn button(
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    color: Hsla,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .w(px(26.0))
        .h(px(26.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .cursor(gpui::CursorStyle::PointingHand)
        .text_color(color)
        .child(
            svg()
                .path(format!("icons/{icon}.svg"))
                .size(px(16.0))
                .text_color(color),
        )
        .tooltip(move |_, cx| cx.new(|_| Tooltip(label)).into())
}
