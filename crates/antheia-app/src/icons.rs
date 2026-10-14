use gpui::{
    Animation, AnimationExt, App, AssetSource, Hsla, SharedString, Window, deferred, div,
    prelude::*, px, svg,
};
use std::borrow::Cow;

pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let bytes: &[u8] = match path {
            "icons/arrow-up.svg" => include_bytes!("../assets/icons/arrow-up.svg"),
            "icons/arrow-down.svg" => include_bytes!("../assets/icons/arrow-down.svg"),
            "icons/x.svg" => include_bytes!("../assets/icons/x.svg"),
            "icons/panel-left.svg" => include_bytes!("../assets/icons/panel-left.svg"),
            "icons/arrow-left.svg" => include_bytes!("../assets/icons/arrow-left.svg"),
            "icons/arrow-right.svg" => include_bytes!("../assets/icons/arrow-right.svg"),
            "icons/trash-2.svg" => include_bytes!("../assets/icons/trash-2.svg"),
            "icons/align-left.svg" => include_bytes!("../assets/icons/align-left.svg"),
            "icons/align-center.svg" => include_bytes!("../assets/icons/align-center.svg"),
            "icons/align-right.svg" => include_bytes!("../assets/icons/align-right.svg"),
            "icons/pencil.svg" => include_bytes!("../assets/icons/pencil.svg"),
            "icons/check.svg" => include_bytes!("../assets/icons/check.svg"),
            "icons/search.svg" => include_bytes!("../assets/icons/search.svg"),
            "icons/moon.svg" => include_bytes!("../assets/icons/moon.svg"),
            "icons/sun.svg" => include_bytes!("../assets/icons/sun.svg"),
            "icons/undo-2.svg" => include_bytes!("../assets/icons/undo-2.svg"),
            "icons/redo-2.svg" => include_bytes!("../assets/icons/redo-2.svg"),
            "icons/code.svg" => include_bytes!("../assets/icons/code.svg"),
            "icons/file-text.svg" => include_bytes!("../assets/icons/file-text.svg"),
            "icons/settings.svg" => include_bytes!("../assets/icons/settings.svg"),
            "icons/tooltip-caret.svg" => include_bytes!("../assets/icons/tooltip-caret.svg"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(bytes)))
    }
    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// 气泡（视觉部分）：控件**正下方**、水平居中，顶部带向上小箭头
/// （用户给的参考图样式），每次出现带 120ms 淡入。
///
/// ⚠️ **显隐不用 `group_hover`**：气泡要套 `deferred`（伸出标题栏，
/// 不延迟绘制会被后画的内容盖住），而 deferred 子元素解析不到
/// group 状态 —— 曾经 group_hover 版本要么常显、要么永远不显示。
/// 现在显隐由 `Editor.hover_tip` 状态驱动（`on_hover` 维护），
/// 调用方按 `tip_on` 条件挂载这个子节点：每次重新挂载都会重放淡入。
pub fn bubble(text: &'static str) -> gpui::Deferred {
    deferred(
        div()
            .absolute()
            .top_full()
            .left_0()
            .w_full()
            .flex()
            .justify_center()
            .pt(px(9.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        svg()
                            .path("icons/tooltip-caret.svg")
                            .size(px(10.0))
                            .text_color(gpui::rgb(0x2A2A2E)),
                    )
                    .child(
                        div()
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded_md()
                            .bg(gpui::rgb(0x2A2A2E))
                            .text_color(gpui::white())
                            .text_size(px(12.0))
                            .whitespace_nowrap()
                            .shadow_md()
                            .child(text),
                    ),
            )
            .with_animation(
                "tip-fade",
                Animation::new(std::time::Duration::from_millis(120)),
                |d, delta| d.opacity(delta),
            ),
    )
    .with_priority(1)
}

pub fn button(
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    color: Hsla,
    tip_on: bool,
    on_hover: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(format!("tipwrap-{id}")))
        .relative()
        .flex_shrink_0()
        .on_hover(on_hover)
        .child(
            div()
                .id(id)
                .w(px(26.0))
                .h(px(26.0))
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
                ),
        )
        .when(tip_on, |d| d.child(bubble(label)))
}

/// 行内小图标按钮（侧栏文件行的重命名 / 删除、标题栏工具栏等）。
/// 18~26px 方块、图标约七成大小、带 hover 底色，tooltip 在正下方。
#[allow(clippy::too_many_arguments)]
pub fn icon_button(
    id: impl Into<SharedString>,
    icon: &'static str,
    label: &'static str,
    color: Hsla,
    hover_bg: Hsla,
    size: f32,
    tip_on: bool,
    on_hover: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let id = id.into();
    let s = px(size);
    div()
        .id(SharedString::from(format!("tipwrap-{id}")))
        .relative()
        .flex_shrink_0()
        .on_hover(on_hover)
        .child(
            div()
                .id(id)
                .w(s)
                .h(s)
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .cursor(gpui::CursorStyle::PointingHand)
                .hover(move |d| d.bg(hover_bg))
                .child(
                    svg()
                        .path(format!("icons/{icon}.svg"))
                        .size(px(size * 0.7))
                        .text_color(color),
                ),
        )
        .when(tip_on, |d| d.child(bubble(label)))
}
