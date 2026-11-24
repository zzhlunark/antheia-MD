//! 窗口标题、文件操作和系统窗口按钮。

use super::*;
use crate::{icons::icon_button, theme_bridge::hsla};
use gpui::div;

const BUTTON: f32 = 24.0;
const GAP: f32 = 2.0;
const INSET: f32 = 8.0;

impl Editor {
    pub(super) fn render_titlebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
            .child(icon_button("antheia-sidebar-toggle", "panel-left", "切换侧栏", sidebar_color, BUTTON, theme)
                .on_click(cx.listener(|editor, _, window, cx| editor.toggle_sidebar(window, cx))))
            .child(button("tb-new", "file-plus", "新建（Ctrl+N）")
                .on_click(cx.listener(|editor, _, _, cx| editor.new_tab(cx))))
            .child(button("tb-open", "folder-open", "打开文件（Ctrl+O）")
                .on_click(cx.listener(|editor, _, _, cx| editor.choose_file(cx))))
            .child(self.render_save_status_button(cx));

        let (theme_icon, theme_tip) = if theme.appearance == Appearance::Dark {
            ("sun", "切换浅色主题（Ctrl+Shift+T）")
        } else {
            ("moon", "切换深色主题（Ctrl+Shift+T）")
        };
        let right = group()
            .pr(px(INSET))
            .child(button("tb-html", "code", "导出 HTML（Ctrl+Shift+E）")
                .on_click(cx.listener(|editor, _, _, cx| editor.export_file(false, cx))))
            .child(button("tb-pdf", "file-text", "导出 PDF（Ctrl+Shift+P）")
                .on_click(cx.listener(|editor, _, _, cx| editor.export_file(true, cx))))
            .child(button("tb-theme", theme_icon, theme_tip)
                .on_click(cx.listener(|editor, _, _, cx| editor.toggle_theme(cx))))
            .child(button("tb-settings", "settings", "设置（Ctrl+,）")
                .on_click(cx.listener(|editor, _, _, cx| {
                    editor.show_settings = !editor.show_settings;
                    cx.notify();
                })))
            .child(div().w(px(1.0)).h(px(16.0)).mx(px(6.0)).bg(hsla(theme.border)))
            .child(icon_button("antheia-window-minimize", "minus", "最小化", faint, BUTTON, theme)
                .w(px(30.0))
                .on_click(|_, window, _| window.minimize_window()))
            .child(icon_button(
                "antheia-window-maximize",
                if self.window_maximized { "copy" } else { "maximize" },
                if self.window_maximized { "还原" } else { "最大化" },
                faint, BUTTON, theme,
            )
                .w(px(30.0))
                .on_click(|_, window, _| window.zoom_window()))
            .child(icon_button("antheia-window-close", "x", "关闭窗口", faint, BUTTON, theme)
                .w(px(30.0))
                .on_click(cx.listener(|editor, _, window, cx| {
                    editor.request_file_action(FileAction::Close(window.window_handle()), window, cx);
                })));

        let title = div()
            .flex()
            .items_center()
            .min_w_0()
            .gap(px(6.0))
            .when(self.path.is_none() || self.dirty, |title| {
                title.child(div().flex_shrink_0().size(px(5.0)).rounded_full().bg(hsla(theme.warning)))
            })
            .child(div().min_w_0().truncate().text_color(muted).text_size(px(12.5))
                .font_family(self.fonts.body.family.clone()).child(name));
        let drag_area = div()
            .h_full()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .justify_center()
            .px(px(10.0))
            .window_control_area(WindowControlArea::Drag)
            .child(title);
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
    }

    fn render_save_status_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        let unsaved = self.path.is_none() || self.dirty;
        let (tip, color) = match &self.save_error {
            Some(error) => (format!("保存失败：{error}"), theme.danger),
            None if self.saving => ("保存中…".into(), theme.text_faint),
            None if self.path.is_none() => ("未保存 · 点击选择位置".into(), theme.warning),
            None if self.dirty => ("未保存 · 点击保存".into(), theme.warning),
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
