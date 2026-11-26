//! 执行面板命令（`Editor::run_palette_command`）与截图命令。

use super::*;

impl Editor {
    pub(crate) fn run_palette_command(
        &mut self,
        index: usize,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let Some(cmd) = COMMANDS.get(index) else { return };
        let kind = cmd.kind;
        self.palette.close();
        // 焦点还给正文，命令里要抢焦点（查找框）的自己会抢
        self.focus.focus(window);
        match kind {
            CommandKind::NewFile => {
                self.request_file_action(crate::editor::FileAction::New, window, cx)
            }
            CommandKind::NewWindow => self.open_new_window(cx),
            CommandKind::Open => self.choose_file(cx),
            CommandKind::Save => {
                if self.path.is_none() {
                    self.save_as(cx);
                } else {
                    self.save(cx);
                }
            }
            CommandKind::SaveAs => self.save_as(cx),
            CommandKind::ExportHtml => self.export_file(false, cx),
            CommandKind::ExportPdf => self.export_file(true, cx),
            CommandKind::Close => {
                self.request_file_action(
                    crate::editor::FileAction::Close(window.window_handle()),
                    window,
                    cx,
                );
            }
            CommandKind::Undo => self.undo(cx),
            CommandKind::Redo => self.redo(cx),
            CommandKind::Find => self.open_search(false, window, cx),
            CommandKind::Replace => self.open_search(true, window, cx),
            CommandKind::ViewEdit => self.set_view(crate::editor::ViewMode::Edit, cx),
            CommandKind::ViewSource => self.set_view(crate::editor::ViewMode::Source, cx),
            CommandKind::ViewSplit => self.set_view(crate::editor::ViewMode::Split, cx),
            CommandKind::ViewRead => self.set_view(crate::editor::ViewMode::Read, cx),
            CommandKind::ToggleTheme => self.toggle_theme(cx),
            CommandKind::ZoomIn => self.zoom(1.0, cx),
            CommandKind::ZoomOut => self.zoom(-1.0, cx),
            CommandKind::ZoomReset => self.zoom_reset(cx),
            CommandKind::OpenFolder => {
                self.prompt_open_folder(cx);
            }
            CommandKind::CloseFolder => {
                self.close_workspace(cx);
            }
            CommandKind::ToggleSidebar => {
                // 持久化在 `toggle_sidebar` 里（BACKLOG P3），这里不必重复。
                self.toggle_sidebar(window, cx);
            }
            CommandKind::ToggleAutosave => {
                self.autosave = !self.autosave;
                self.settings.autosave = self.autosave;
                crate::session::save(&self.settings);
                self.ensure_autosave_timer(cx);
                if self.autosave {
                    self.save(cx);
                }
                cx.notify();
            }
            CommandKind::ToggleTypewriter => self.toggle_typewriter(cx),
            CommandKind::ToggleFocusMode => self.toggle_focus_mode(cx),
            CommandKind::OpenSettings => self.open_settings(window, cx),
            CommandKind::Screenshot => self.take_screenshot(window, cx),
            CommandKind::Linkify => {
                if !self.linkify_selection(cx) {
                    self.show_toast(
                        "先选中要变成链接的文字",
                        crate::editor::ToastKind::Warning,
                        cx,
                    );
                }
            }
            CommandKind::InsertImage => self.insert_image_from_dialog(cx),
            CommandKind::DocDiagnostics => {
                let line = self.diagnostics_line();
                self.show_toast(line, crate::editor::ToastKind::Info, cx);
                // debug 开着时把完整报告落盘，方便「发日志回来」
                if self.settings.debug {
                    crate::session::append_debug_log(&self.diagnostics_report());
                }
            }
            CommandKind::CheckUpdates => self.check_updates(cx),
            CommandKind::InsertTable => {
                if self.is_editable() && self.doc.table_position().is_none() && self.doc.insert_table(3, 3) {
                    self.after_edit(cx);
                }
            }
            CommandKind::Table(edit) => self.run_table_edit(edit, cx),
        }
        cx.notify();
    }

    /// 把当前窗口截成 PNG，存到 `<数据目录>/screenshots/`。
    ///
    /// 截图在**用户按下命令的这一帧**做：此时命令面板已经关掉
    /// （`self.palette.close()` 在上面），正文完全可见。若等到下一帧再截，
    /// 面板可能还在淡出。
    fn take_screenshot(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        #[cfg(windows)]
        {
            use raw_window_handle::HasWindowHandle;
            let hwnd = match window.window_handle() {
                Ok(h) => match h.as_raw() {
                    raw_window_handle::RawWindowHandle::Win32(w) => w.hwnd.get(),
                    _ => {
                        self.show_toast(
                            "当前平台不支持窗口截图",
                            crate::editor::ToastKind::Warning,
                            cx,
                        );
                        return;
                    }
                },
                Err(_) => {
                    self.show_toast(
                        "拿不到窗口句柄，截图失败",
                        crate::editor::ToastKind::Error,
                        cx,
                    );
                    return;
                }
            };
            match crate::screenshot::capture_window(hwnd)
                .and_then(|shot| crate::screenshot::save_png(&shot))
            {
                // 成功**不能**走 `save_error`：那个字段的含义是「保存出错」，
                // 界面上的保存按钮会因此变红、悬停写着「保存失败」（BACKLOG U3）。
                // 提示统一走 toast，字段只留给真正的错误。
                Ok(path) => self.show_toast(
                    format!("截图已保存: {}", path.display()),
                    crate::editor::ToastKind::Success,
                    cx,
                ),
                Err(e) => self.show_toast(
                    format!("截图失败: {e}"),
                    crate::editor::ToastKind::Error,
                    cx,
                ),
            }
        }
        #[cfg(not(windows))]
        {
            let _ = window;
            self.show_toast(
                "截图目前只支持 Windows",
                crate::editor::ToastKind::Warning,
                cx,
            );
        }
        cx.notify();
    }
}
