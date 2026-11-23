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
            "icons/grip-vertical.svg" => include_bytes!("../assets/icons/grip-vertical.svg"),
            "icons/arrow-down.svg" => include_bytes!("../assets/icons/arrow-down.svg"),
            "icons/x.svg" => include_bytes!("../assets/icons/x.svg"),
            "icons/panel-left.svg" => include_bytes!("../assets/icons/panel-left.svg"),
        "icons/folder-open.svg" => include_bytes!("../assets/icons/folder-open.svg"),
        "icons/folder.svg" => include_bytes!("../assets/icons/folder.svg"),
        "icons/chevron-down.svg" => include_bytes!("../assets/icons/chevron-down.svg"),
        "icons/file-plus.svg" => include_bytes!("../assets/icons/file-plus.svg"),
        "icons/ellipsis.svg" => include_bytes!("../assets/icons/ellipsis.svg"),
        "icons/bold.svg" => include_bytes!("../assets/icons/bold.svg"),
        "icons/table.svg" => include_bytes!("../assets/icons/table.svg"),
        "icons/list.svg" => include_bytes!("../assets/icons/list.svg"),
        "icons/heading-1.svg" => include_bytes!("../assets/icons/heading-1.svg"),
        "icons/heading-2.svg" => include_bytes!("../assets/icons/heading-2.svg"),
        "icons/heading-3.svg" => include_bytes!("../assets/icons/heading-3.svg"),
        "icons/quote.svg" => include_bytes!("../assets/icons/quote.svg"),
        "icons/list-ordered.svg" => include_bytes!("../assets/icons/list-ordered.svg"),
        "icons/square-check.svg" => include_bytes!("../assets/icons/square-check.svg"),
        "icons/minus.svg" => include_bytes!("../assets/icons/minus.svg"),
        "icons/strikethrough.svg" => include_bytes!("../assets/icons/strikethrough.svg"),
        "icons/italic.svg" => include_bytes!("../assets/icons/italic.svg"),
        "icons/highlighter.svg" => include_bytes!("../assets/icons/highlighter.svg"),
        "icons/superscript.svg" => include_bytes!("../assets/icons/superscript.svg"),
        "icons/subscript.svg" => include_bytes!("../assets/icons/subscript.svg"),
        "icons/chevrons-up.svg" => include_bytes!("../assets/icons/chevrons-up.svg"),
        "icons/chevrons-down.svg" => include_bytes!("../assets/icons/chevrons-down.svg"),
        "icons/chevrons-left.svg" => include_bytes!("../assets/icons/chevrons-left.svg"),
        "icons/chevrons-right.svg" => include_bytes!("../assets/icons/chevrons-right.svg"),
        "icons/copy.svg" => include_bytes!("../assets/icons/copy.svg"),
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
            // 视图模式四选一（每个模式一个图标，见 `editor.rs` 的
            // `render_view_mode_button`）
            "icons/pen-line.svg" => include_bytes!("../assets/icons/pen-line.svg"),
            "icons/code-xml.svg" => include_bytes!("../assets/icons/code-xml.svg"),
            "icons/columns-2.svg" => include_bytes!("../assets/icons/columns-2.svg"),
            "icons/book-open.svg" => include_bytes!("../assets/icons/book-open.svg"),
            // 保存 / 自动保存
            "icons/save.svg" => include_bytes!("../assets/icons/save.svg"),
            "icons/timer.svg" => include_bytes!("../assets/icons/timer.svg"),
            "icons/maximize.svg" => include_bytes!("../assets/icons/maximize.svg"),
            "icons/crop.svg" => include_bytes!("../assets/icons/crop.svg"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(bytes)))
    }
    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// 气泡（视觉部分）：控件**正下方**、水平居中，每次出现带 120ms 淡入。
///
/// ## 为什么没有小三角
///
/// tooltip 气泡的三件套颜色。
///
/// ## 为什么要打包成一个参数
///
/// 原来这些是分开传的 `tip_bg: Hsla` + `tip_fg: Hsla` 两个参数，
/// 每个按钮函数都带着走，签名已经到 10 个参数了。加描边时如果
/// 再来第三个，调用点要改的地方更多，而且**顺序完全靠记忆** ——
/// 两个 `Hsla` 挨在一起，传反了编译器不会报错，只会出现「黑底黑字」。
///
/// 打包之后：调用方写 `self.tip_colors()` 一行拿全，加 token 也
/// 只改这里。
#[derive(Clone, Copy, Debug)]
pub struct TipColors {
    pub bg: Hsla,
    pub fg: Hsla,
    /// 描边。**浅色主题下这是唯一的边界信号** ——
    /// 白色气泡压在 `#FCFCFA` 页面上只差 1.03:1，光靠底色和投影
    /// 分不开，必须画这条线。深色下它几乎看不见，留着无害。
    pub border: Hsla,
}

/// 早期版本在气泡上方画了一个向上指的三角（`tooltip-caret.svg`），
/// 用户觉得多余，去掉了。去掉三角之后，原来为它留的 9px 顶部内边距
/// 就变成纯空隙、气泡看着离按钮很远，所以收到 6px。
///
/// ⚠️ **显隐不用 `group_hover`**：气泡要套 `deferred`（伸出标题栏，
/// 不延迟绘制会被后画的内容盖住），而 deferred 子元素解析不到
/// group 状态 —— 曾经 group_hover 版本要么常显、要么永远不显示。
/// 现在显隐由 `Editor.hover_tip` 状态驱动（`on_hover` 维护），
/// 调用方按 `tip_on` 条件挂载这个子节点：每次重新挂载都会重放淡入。
pub fn bubble(text: &'static str, tip: TipColors) -> gpui::Deferred {
    deferred(
        div()
            .absolute()
            .top_full()
            .left_0()
            .w_full()
            .flex()
            .justify_center()
            // 距按钮底边的间隙。原是 9px —— 那是**给小三角留的位置**，
            // 三角去掉后就不需要那么远了。
            .pt(px(6.0))
            .child(
                div()
                    .px(px(10.0))
                    .h(px(26.0))
                    .flex()
                    .items_center()
                    .rounded_md()
                    .bg(tip.bg)
                    .text_color(tip.fg)
                    // 描边。浅色主题下白色气泡与 `#FCFCFA` 页面只差
                    // 1.03:1 —— 没有这条线，气泡边界看不出来。
                    .border_1()
                    .border_color(tip.border)
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .whitespace_nowrap()
                    .shadow_md()
                    .child(text)
                    .with_animation(
                        "tip-fade",
                        Animation::new(std::time::Duration::from_millis(120)),
                        |d, delta| d.opacity(delta),
                    ),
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
    tip: TipColors,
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
        .when(tip_on, |d| d.child(bubble(label, tip)))
}

/// 行内小图标按钮（侧栏文件行的重命名 / 删除、标题栏工具栏等）。
/// 18~26px 方块、图标取容器的 **2/3 并取整**（24→16、18→12），带 hover
/// 底色，tooltip 在正下方。
///
/// 图标尺寸必须是**整数逻辑像素**：早先是 `size * 0.7`，24 的容器出
/// 16.8px、18 出 12.6px —— 150% DPI 下变成 25.2 / 18.9 物理像素，
/// 笔画落不到整数栅格上，看过去就是「发虚、没对齐」；而且和手写的
/// 16px / 12px 按钮同排混用时差出 0.8px。2/3 取整后两档正好与手写
/// 按钮同档，同排永远同尺寸。
///
/// ⚠️ **在虚拟列表（`uniform_list`）里不要用这个** —— 行内气泡会被
/// 列表边界裁掉。那种场景用 [`icon_button_floating`]。
#[allow(clippy::too_many_arguments)]
pub fn icon_button(
    id: impl Into<SharedString>,
    icon: &'static str,
    label: &'static str,
    color: Hsla,
    hover_bg: Hsla,
    size: f32,
    tip_on: bool,
    tip: TipColors,
    on_hover: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    icon_button_impl(id, icon, color, hover_bg, size, on_hover, Some((tip_on, label)), tip)
}

/// 和 [`icon_button`] 一样，但**气泡不挂在行内**。
///
/// 悬停时由调用方通过 `Editor::tip_watcher_with` 把「文本 + 鼠标位置」
/// 记进编辑器状态，再由顶层的 `render_tip_overlay()` 统一画。
/// 这样气泡不受任何裁剪容器限制 —— 侧栏、列表、表格里的按钮都能正常
/// 显示完整 tooltip。
#[allow(clippy::too_many_arguments)]
pub fn icon_button_floating(
    id: impl Into<SharedString>,
    icon: &'static str,
    color: Hsla,
    hover_bg: Hsla,
    size: f32,
    tip: TipColors,
    on_hover: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    icon_button_impl(id, icon, color, hover_bg, size, on_hover, None, tip)
}

#[allow(clippy::too_many_arguments)]
fn icon_button_impl(
    id: impl Into<SharedString>,
    icon: &'static str,
    color: Hsla,
    hover_bg: Hsla,
    size: f32,
    on_hover: impl Fn(&bool, &mut Window, &mut App) + 'static,
    inline_tip: Option<(bool, &'static str)>,
    tip: TipColors,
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
                        // 2/3 取整，见本函数 doc 注释。lucide 的 24 网格
                        // 本身四周留 2~3u 呼吸位，2/3（16/12）与项目里
                        // 所有手写按钮同一档位。
                        .size(px((size * 2.0 / 3.0).round()))
                        .text_color(color),
                ),
        )
        .when_some(
            inline_tip.filter(|(on, _)| *on),
            |d, (_, label)| d.child(bubble(label, tip)),
        )
}

#[cfg(test)]
mod registry_tests {
    use super::*;

    /// 代码里引用的每个 `icons/xxx.svg` 都必须在注册表里。
    ///
    /// 注册表是手写的 match，新按钮加了 svg 文件忘了登记的话，
    /// `load` 返回 None、按钮上是一片空白 —— 用户报过
    /// 「最大化的图标没了」，就是这个原因。
    #[test]
    fn every_referenced_icon_is_registered() {
        // 从源码里抓所有 "icons/xxx.svg" 引用（包括本文件注册表自己）
        let src = include_str!("main.rs");
        let icons_src = include_str!("icons.rs");
        let mut referenced: Vec<String> = Vec::new();
        for text in [src, icons_src] {
            let bytes = text.as_bytes();
            let mut i = 0;
            while let Some(pos) = text[i..].find("\"icons/") {
                let start = i + pos + 1;
                let end = text[start..].find('"').unwrap() + start;
                let name = text[start..end].to_string();
                i = end;
                // 含 `{` 的是 format! 动态引用（表格工具按 TABLE_ACTIONS
                // 逐个拼路径），静态扫描解析不了 —— 表格图标每个都在
                // 注册表里单列了一条，运行时不会落空。
                // `xxx` 是本测试注释里的示例字样；`{` 是 format! 动态引用
                // （表格工具按 TABLE_ACTIONS 拼路径，每条已单列注册）
                if name.ends_with(".svg")
                    && !name.contains('{')
                    && !name.contains("xxx")
                    && !referenced.contains(&name)
                {
                    referenced.push(name);
                }
            }
            let _ = bytes;
        }
        for name in referenced {
            // `load` 是 `Result<Option<Cow<[u8]>>>`：Err = 资产系统出错，
            // None = 注册表漏了，Some(空) = 文件坏了 —— 三种都要报。
            let loaded = Icons
                .load(&name)
                .expect("资产系统 load 出错")
                .unwrap_or_else(|| panic!("图标 {name} 被代码引用，但注册表里没有"));
            assert!(!loaded.is_empty(), "图标 {name} 是空文件");
        }
    }
}
