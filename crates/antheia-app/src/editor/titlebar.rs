//! 窗口标题、文件操作和系统窗口按钮。

use super::*;
use crate::{icons::icon_button, theme_bridge::hsla};
use gpui::div;

const BUTTON: f32 = 24.0;
const GAP: f32 = 2.0;
const INSET: f32 = 8.0;
/// 窗口按钮（最小化 / 最大化 / 关闭）的宽度。
const WINDOW_BUTTON: f32 = 30.0;
/// 分隔竖线：1px 宽 + 左右各 6px 外边距。
const SEPARATOR: f32 = 13.0;
/// 左侧按钮组宽度：侧栏、新建、打开、保存。
const LEFT_W: f32 = INSET * 2.0 + BUTTON * 4.0 + GAP * 3.0;
/// 右侧按钮组宽度：导出 HTML / PDF、主题、设置、分隔、三个窗口按钮
/// （8 个子项、7 个间距）。
const RIGHT_W: f32 = INSET + BUTTON * 4.0 + SEPARATOR + WINDOW_BUTTON * 3.0 + GAP * 7.0;
/// 标题离两侧按钮组至少留这么多。
const TITLE_GAP: f32 = 12.0;
const TITLE_SIZE: f32 = 12.5;
/// 未保存圆点 5px + 与文字的间距 6px。
const DOT_W: f32 = 11.0;

/// 标题按**整窗宽**居中时，两侧各让出多少：取较宽的一侧，左右对称。
pub(crate) fn title_side_reserve() -> f32 {
    LEFT_W.max(RIGHT_W) + TITLE_GAP
}

/// 中间省略：放不下时保留开头与结尾（扩展名、序号都在两头），中间换成「…」。
/// `measure` 量一段文字的宽度；返回能放进 `max_w` 的最长结果。
pub(crate) fn middle_ellipsize(text: &str, max_w: f32, measure: impl Fn(&str) -> f32) -> String {
    if measure(text) <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let build = |keep: usize| -> String {
        let head = keep.div_ceil(2);
        let tail = keep / 2;
        let mut s: String = chars[..head].iter().collect();
        s.push('…');
        s.extend(&chars[chars.len() - tail..]);
        s
    };
    // 保留的字数越多越宽（单调），二分找最大的能放下的。
    let (mut lo, mut hi) = (0usize, chars.len() - 1);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if measure(&build(mid)) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    build(lo)
}

impl Editor {
    pub(super) fn render_titlebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        let name = self.path.as_ref().map_or_else(
            || "未命名".into(),
            |path| crate::session::display_file_name(path, self.settings.show_file_extensions),
        );
        let muted = hsla(theme.text_muted);
        let faint = hsla(theme.text_faint);
        let button = |id, icon, tip| icon_button(id, icon, tip, muted, BUTTON, theme);
        let group = || div().h_full().flex_shrink_0().flex().items_center().gap(px(GAP));
        let sidebar_color = if self.sidebar { hsla(theme.accent) } else { muted };
        let left = group()
            .px(px(INSET))
            .child(icon_button("antheia-sidebar-toggle", "panel-left", "侧栏 · Ctrl+\\", sidebar_color, BUTTON, theme)
                .on_click(cx.listener(|editor, _, window, cx| editor.toggle_sidebar(window, cx))))
            .child(button("tb-new", "file-plus", "新建 · Ctrl+N")
                .on_click(cx.listener(|editor, _, _, cx| editor.new_tab(cx))))
            .child(button("tb-open", "folder-open", "打开 · Ctrl+O")
                .on_click(cx.listener(|editor, _, _, cx| editor.choose_file(cx))))
            .child(self.render_save_status_button(cx));

        let (theme_icon, theme_tip) = if theme.appearance == Appearance::Dark {
            ("sun", "浅色主题 · Ctrl+Shift+T")
        } else {
            ("moon", "深色主题 · Ctrl+Shift+T")
        };
        let right = group()
            .pr(px(INSET))
            .child(button("tb-html", "code", "导出 HTML · Ctrl+Shift+E")
                .on_click(cx.listener(|editor, _, _, cx| editor.export_file(false, cx))))
            .child(button("tb-pdf", "file-text", "导出 PDF · Ctrl+Shift+P")
                .on_click(cx.listener(|editor, _, _, cx| editor.export_file(true, cx))))
            .child(button("tb-theme", theme_icon, theme_tip)
                .on_click(cx.listener(|editor, _, _, cx| editor.toggle_theme(cx))))
            .child(button("tb-settings", "settings", "设置 · Ctrl+,")
                .on_click(cx.listener(|editor, _, window, cx| {
                    if editor.show_settings {
                        editor.close_settings(window, cx);
                    } else {
                        editor.open_settings(window, cx);
                    }
                })))
            .child(div().w(px(1.0)).h(px(16.0)).mx(px(6.0)).bg(hsla(theme.border)))
            .child(icon_button("antheia-window-minimize", "minus", "最小化", faint, BUTTON, theme)
                .w(px(WINDOW_BUTTON))
                .on_click(|_, window, _| window.minimize_window()))
            .child(icon_button(
                "antheia-window-maximize",
                if self.window_maximized { "copy" } else { "maximize" },
                if self.window_maximized { "还原" } else { "最大化" },
                faint, BUTTON, theme,
            )
                .w(px(WINDOW_BUTTON))
                .on_click(|_, window, _| window.zoom_window()))
            .child(icon_button("antheia-window-close", "x", "关闭", faint, BUTTON, theme)
                .w(px(WINDOW_BUTTON))
                .on_click(cx.listener(|editor, _, window, cx| {
                    editor.request_file_action(FileAction::Close(window.window_handle()), window, cx);
                })));

        // 标题按**整窗宽**居中（不是按两组按钮之间的剩余空间 —— 两侧按钮组
        // 宽度不同，那样标题会偏左）。做法：一层绝对定位、满宽、左右各让出
        // 较宽一侧按钮组的宽度，标题在其中居中；放不下就中间省略，永远
        // 不压到按钮上。这一层没有事件处理，拖动 / 双击照样落到下面的拖动区。
        let show_dot = self.path.is_none() || self.dirty;
        let reserve = title_side_reserve();
        let avail = f32::from(window.viewport_size().width)
            - reserve * 2.0
            - if show_dot { DOT_W } else { 0.0 };
        let font = self.fonts.body.clone();
        let text_system = window.text_system().clone();
        let measure = |s: &str| {
            let run = gpui::TextRun {
                len: s.len(),
                font: font.clone(),
                color: muted,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            f32::from(
                text_system
                    .shape_line(SharedString::from(s.to_string()), px(TITLE_SIZE), &[run], None)
                    .width,
            )
        };
        let shown = middle_ellipsize(&name, avail.max(0.0), measure);
        let title = div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(reserve))
            .right(px(reserve))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap(px(6.0))
                    .when(show_dot, |title| {
                        title.child(div().flex_shrink_0().size(px(5.0)).rounded_full().bg(hsla(theme.warning)))
                    })
                    .child(div().min_w_0().whitespace_nowrap().overflow_hidden().text_color(muted)
                        .text_size(px(TITLE_SIZE))
                        .font_family(self.fonts.body.family.clone()).child(shown)),
            );
        let drag_area = div()
            .h_full()
            .flex_1()
            .min_w_0()
            .window_control_area(WindowControlArea::Drag);
        #[cfg(not(windows))]
        let drag_area = drag_area.id("titlebar-drag").on_mouse_down(
            MouseButton::Left,
            |event, window, _| {
                if event.click_count == 2 {
                    window.zoom_window();
                } else {
                    window.start_window_move();
                }
            },
        );

        div()
            .relative()
            .flex()
            .items_center()
            .h(px(TITLEBAR_H))
            .flex_shrink_0()
            .bg(hsla(theme.surface))
            .border_b_1()
            .border_color(hsla(theme.border))
            .child(left)
            .child(drag_area)
            .child(right)
            .child(title)

    }

    fn render_save_status_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        let unsaved = self.path.is_none() || self.dirty;
        let (tip, color) = match &self.save_error {
            Some(error) => (format!("保存失败：{error}"), theme.danger),
            None if self.saving => ("保存中…".into(), theme.text_faint),
            None if self.path.is_none() => ("保存 · Ctrl+S".into(), theme.warning),
            None if self.dirty => ("保存 · Ctrl+S".into(), theme.warning),
            None => ("已保存".into(), theme.text_faint),
        };
        icon_button("antheia-save-btn", "save", tip, hsla(color), BUTTON, theme)
            .relative()
            .when(unsaved && !self.saving, |button| {
                button.child(div().absolute().top(px(4.0)).right(px(4.0))
                    .size(px(5.0)).rounded_full().bg(hsla(color)))
            })
            .on_click(cx.listener(|editor, _, _, cx| {
                editor.save_or_prompt(cx);
                cx.notify();
            }))
    }
}

#[cfg(test)]
mod title_tests {
    use super::*;

    /// 中间省略保留两头（扩展名在尾巴上），结果永远放得下；放得下就原样。
    #[test]
    fn middle_ellipsis_keeps_both_ends_and_fits() {
        let w = |s: &str| s.chars().count() as f32 * 10.0;
        assert_eq!(middle_ellipsize("短标题.md", 200.0, w), "短标题.md");
        let long = "这是一个非常非常长的文档标题-第二版-最终稿.md";
        let out = middle_ellipsize(long, 120.0, w);
        assert!(w(&out) <= 120.0, "{out}");
        assert_eq!(out.chars().count(), 12);
        assert!(out.starts_with("这是一个非") && out.ends_with("稿.md") && out.contains('…'), "{out}");
        // 极窄：只剩省略号
        assert_eq!(middle_ellipsize(long, 5.0, w), "…");
        // 两侧对称让位：至少让出较宽的右侧按钮组
        assert!(title_side_reserve() >= RIGHT_W && RIGHT_W > LEFT_W);
    }
}
