//! 全局快捷键分派（`Editor::global_key`）：浮层导航、面板开合、文件 / 视图 / 标签命令。

use super::*;

impl Editor {
    /// 全局快捷键（浮层导航、面板开合、文件 / 视图 / 标签类命令）；返回是否已处理。
    /// 由 `handle_key` 在正文编辑分支之前调用。
    pub(crate) fn global_key(
        &mut self,
        key: &str,
        ctrl: bool,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match key {
            // 表格选择器开着时 Esc 退出（BACKLOG B1）。放在 `palette` 的
            // Esc 之后、其它按键之前：浮层是**最后打开**的那层，Esc 先收它。
            "escape" if self.table_grid_open => {
                self.table_grid_open = false;
                self.table_grid_hover = None;
                cx.notify();
                true
            }
            "k" if ctrl => {
                self.open_palette(window, cx);
                true
            }
            // 命令面板开着时，导航键归它（TextField 不拦这几个键，
            // 会冒泡到这里）
            "escape" if self.palette.open => {
                self.palette.close();
                self.focus.focus(window);
                true
            }
            "up" if self.palette.open => {
                // 命中数决定上界；移动后让列表**跟随**选中项滚动
                // —— 否则选中项滚出可视区就只看到高亮消失。
                let hits = self.palette_hit_count(cx);
                self.palette.move_selection(-1, hits);
                cx.notify();
                true
            }
            "down" if self.palette.open => {
                let hits = self.palette_hit_count(cx);
                self.palette.move_selection(1, hits);
                cx.notify();
                true
            }
            "enter" if self.palette.open => {
                let query_text = self.palette.query.read(cx).text.clone();
                match self.palette.mode {
                    crate::command_palette::PaletteMode::Files => {
                        let hits = self.palette.filtered_files(self, &query_text);
                        if let Some(entry) = hits.get(self.palette.selected) {
                            let path = entry.path.clone();
                            self.palette.close();
                            self.focus.focus(window);
                            self.request_file_action(FileAction::Open(path), window, cx);
                        }
                    }
                    crate::command_palette::PaletteMode::Commands => {
                        let hits = self.palette.filtered(&query_text);
                        if let Some(&ci) = hits.get(self.palette.selected) {
                            self.run_palette_command(ci, window, cx);
                        }
                    }
                }
                true
            }
            // 链接编辑浮层：Esc 关闭，Ctrl+Shift+K 打开。
            //
            // 为什么不是 Ctrl+K：那个是命令面板，本项目最常用的快捷键之一。
            // 用 Shift 变体是和「同一族操作、不同层级」的常规约定。
            "escape" if self.link_popup.is_some() => {
                self.close_link_popup(cx);
                true
            }
            "k" if ctrl && shift => {
                if self.link_popup.is_some() {
                    self.submit_link_popup(cx);
                } else {
                    let _ = self.open_link_popup(cx);
                }
                true
            }
            // ── 字体选择器开着时，导航键归它 ────────────────
            //
            // 与命令面板同一套手感：↑/↓ 移选中、Enter 应用、Esc 关闭。
            // TextField 不拦这几个键，会冒泡到这里。必须排在设置面板的
            // Esc 分支之前 —— 否则 Esc 一下把设置整个关掉。
            "escape" if self.font_picker.is_some() => {
                self.close_font_picker(cx);
                self.refocus_after_font_picker(window, cx);
                true
            }
            "up" if self.font_picker.is_some() => {
                let hits = self.font_picker_hit_count(cx);
                if let Some(p) = self.font_picker.as_mut() {
                    p.move_selection(-1, hits);
                }
                true
            }
            "down" if self.font_picker.is_some() => {
                let hits = self.font_picker_hit_count(cx);
                if let Some(p) = self.font_picker.as_mut() {
                    p.move_selection(1, hits);
                }
                true
            }
            "enter" if self.font_picker.is_some() => {
                self.apply_font_picker(window, cx);
                true
            }
            // 设置页：↑/↓ 选行、Enter 激活、Tab 换分类、Esc 先清搜索再关
            // （搜索框是 TextField，不拦这几个键，会冒泡到这里）。
            "escape" | "up" | "down" | "enter" | "tab" if self.show_settings && !ctrl => {
                self.settings_key(key, shift, window, cx);
                true
            }
            "," if ctrl => {
                if self.show_settings {
                    self.close_settings(window, cx);
                } else {
                    self.open_settings(window, cx);
                }
                true
            }
            "f" if ctrl => {
                self.open_search(false, window, cx);
                true
            }
            "h" if ctrl => {
                self.open_search(true, window, cx);
                true
            }
            "f3" => {
                self.navigate_search(shift, cx);
                true
            }
            "escape" if self.search.open => {
                self.close_search(window, cx);
                true
            }
            // 恢复提示开着时 Esc = 忽略（只收提示，不碰草稿）。
            "escape" if self.recovery_prompt_visible() => {
                self.dismiss_recovery(cx);
                true
            }
            "enter" if self.search.open && !self.focus.is_focused(window) => {
                if ctrl && self.search.replace {
                    self.replace_search(shift, cx);
                } else {
                    self.navigate_search(shift, cx);
                }
                true
            }
            "tab" if self.search.open && !self.focus.is_focused(window) => {
                if self.search.replace && self.search.query.read(cx).focus.is_focused(window) {
                    self.search.replacement.read(cx).focus.focus(window);
                } else {
                    self.search.query.read(cx).focus.focus(window);
                }
                true
            }
            "o" if ctrl => {
                self.choose_file(cx);
                true
            }
            "n" if ctrl && shift => {
                // 注意顺序：必须排在下面的 `"n" if ctrl` 之前，
                // 否则 Ctrl+Shift+N 会先被它吃成「当前窗口新建文档」。
                self.open_new_window(cx);
                true
            }
            // 多标签（BACKLOG S5）之后语义变了：
            //   Ctrl+N      = 新开一个**标签**，原来它替换当前文档
            //   Ctrl+W      = 关**标签**，原来它关窗口
            //   Ctrl+Shift+W= 关窗口（浏览器同一个约定）
            //
            // 「替换当前文档」这个行为在多标签世界里不成立 ——
            // 用户按 Ctrl+N 想要一张新纸，而不是把手上这份扔掉。
            "n" if ctrl => {
                self.new_tab(cx);
                true
            }
            "w" if ctrl && shift => {
                self.request_file_action(FileAction::Close(window.window_handle()), window, cx);
                true
            }
            "w" if ctrl => {
                self.request_close_active_tab(Some(window), cx);
                true
            }
            // 在标签之间循环。Shift 反向。
            "tab" if ctrl => {
                let n = self.tabs.len();
                if n > 1 {
                    let next = if shift {
                        (self.active_tab + n - 1) % n
                    } else {
                        (self.active_tab + 1) % n
                    };
                    self.switch_tab(next, cx);
                }
                true
            }
            "s" if ctrl && shift => {
                self.save_as(cx);
                true
            }
            "s" if ctrl => {
                self.save_or_prompt(cx);
                true
            }
            "e" if ctrl && shift => { self.export_file(false, cx); true }
            "p" if ctrl && shift => { self.export_file(true, cx); true }
            // 插入类动作（BACKLOG S2）。与 Ctrl+Shift+K（编辑已有链接）
            // 区分开：K 是改，L 是「把选中文字变成链接」。
            "l" if ctrl && shift => {
                if !self.linkify_selection(cx) {
                    self.show_toast("先选中要变成链接的文字", ToastKind::Warning, cx);
                }
                true
            }
            "i" if ctrl && shift => {
                self.insert_image_from_dialog(cx);
                true
            }
            "p" if ctrl => {
                self.open_quick_open(window, cx);
                true
            }
            "1" if ctrl => {
                self.set_view(ViewMode::Edit, cx);
                true
            }
            "2" if ctrl => {
                self.set_view(ViewMode::Source, cx);
                true
            }
            "3" if ctrl => {
                self.set_view(ViewMode::Split, cx);
                true
            }
            "4" if ctrl => {
                self.set_view(ViewMode::Read, cx);
                true
            }
            "e" if ctrl => {
                self.toggle_view(cx);
                true
            }
            // 全屏（BACKLOG 对标 Typora）。F11 是 Windows 全屏的事实
            // 标准；不进 settings —— 它是视图的瞬时状态，重启回到
            // 窗口化是更符合预期的行为（与「记住窗口几何」不冲突：
            // 那记住的是窗口化的位置/大小）。
            "f11" => {
                window.toggle_fullscreen();
                true
            }
            // 侧栏开关（BACKLOG S3）。放在 global 层而不是编辑分支：
            // 阅读模式下也要能打开侧栏看大纲。
            //
            // ⚠️ 键名是**一个**反斜杠（gpui Windows 的 OEM_5 映射，
            // 见 keyboard.rs `"\\\\" => VK_OEM_5`）。这里早先写成四个
            // 反斜杠的转义（内容是两个），Ctrl+\ 从 S3 落地起就从未
            // 匹配上 —— 直到「键盘切换要落盘」的测试第一次按了它。
            "\\" if ctrl => {
                self.toggle_sidebar(window, cx);
                true
            }
            _ => false,
        }
    }
}
