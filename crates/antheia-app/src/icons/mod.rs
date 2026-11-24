use antheia_theme::Theme;
use gpui::{AssetSource, Div, Hsla, SharedString, Stateful, div, prelude::*, px, svg};
use std::borrow::Cow;

mod tooltip;
pub(crate) use tooltip::tooltip;

macro_rules! icon_assets {
    ($path:expr; $($name:literal),+ $(,)?) => {
        match $path {
            $(concat!("icons/", $name, ".svg") => include_bytes!(concat!("../../assets/icons/", $name, ".svg")),)+
            _ => return Ok(None),
        }
    };
}

pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let bytes: &[u8] = icon_assets![path;
            "align-center", "align-left", "align-right", "arrow-down", "arrow-left",
            "arrow-right", "arrow-up", "bold", "book-open", "check", "chevron-down",
            "chevrons-down", "chevrons-left", "chevrons-right", "chevrons-up", "code",
            "code-xml", "column-minus", "columns-2", "copy", "crop", "ellipsis",
            "file-plus", "file-text", "folder", "folder-open", "grip-vertical", "heading-1",
            "heading-2", "heading-3", "highlighter", "italic", "list", "list-ordered",
            "maximize", "minus", "moon", "panel-left", "pen-line", "pencil", "quote",
            "redo-2", "row-minus", "save", "search", "settings", "square-check",
            "strikethrough", "subscript", "sun", "superscript", "table", "table-minus",
            "timer", "trash-2", "undo-2", "x",
        ];
        Ok(Some(Cow::Borrowed(bytes)))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

pub fn icon_button(
    id: impl Into<SharedString>,
    icon: &'static str,
    label: impl Into<SharedString>,
    color: Hsla,
    size: f32,
    theme: &Theme,
) -> Stateful<Div> {
    let hover = crate::theme_bridge::hsla_alpha(theme.hover);
    let button = div()
        .id(id.into())
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .cursor(gpui::CursorStyle::PointingHand)
        .hover(move |style| style.bg(hover))
        .child(svg().path(format!("icons/{icon}.svg")).size(px((size * 2.0 / 3.0).round())).text_color(color));
    tooltip(button, label, theme)
}
