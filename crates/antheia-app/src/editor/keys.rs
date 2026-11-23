//! 按键与光标移动。
//!
//! ## 这一层只做「意图」
//!
//! `handle_key` 把一次按键翻译成对 [`Document`] 的操作，**不碰任何几何**。
//! 需要屏幕坐标的地方（上下移动要落到同一视觉行）走 `rows` 反查 ——
//! 那是上一帧绘制留下的结果，与真正画字用的是同一套度量。
//!
//! ## 为什么这三个函数在一起
//!
//! `move_caret` 处理水平方向（左右、词首尾、行首尾），`move_vertical`
//! 处理上下（同一视觉列、翻页、文档首尾）。两者的共同点是**都必须在
//! 字符边界上落地** —— 汉字不能被切开，代理对不能只走一半。
//! `handle_key` 是它们唯一的调用者。

use super::*;

impl Editor {
    pub fn handle_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let ctrl = ev.keystroke.modifiers.control || ev.keystroke.modifiers.platform;
        let shift = ev.keystroke.modifiers.shift;
        let key = ev.keystroke.key.as_str();
        // ── 链接浮层开着时，键盘归它 ────────────────────
        //
        // 放在所有分支**之前**：浮层开着时打字要进 url，不能同时
        // 往正文里插。`key_char` 才是真实键入的字符（gpui 用
        // `key` 表示「按了哪个键」、`key_char` 表示「产生了什么字符」，
        // 中文输入法下二者不同）。
        //
        // 不引入独立的 TextField Entity：那会和 Editor 抢焦点，
        // 而这个草稿只是一个字符串。光标与选中态简化成「永远在末尾」，
        // 对改 url 这个短字段够用。
        if self.link_popup.is_some() && !ctrl {
            match key {
                "escape" => self.close_link_popup(cx),
                "enter" => self.submit_link_popup(cx),
                "backspace" => {
                    if let Some((_, draft)) = &mut self.link_popup {
                        draft.pop();
                    }
                    cx.notify();
                }
                _ => {
                    // `key_char` 拿不到时就退回 `key`（ASCII 直接输入的情形）
                    let ch = ev.keystroke.key_char.as_deref().unwrap_or(key);
                    // 单字符才收：方向键、功能键的 key_char 是 None 或长名字
                    if ch.chars().count() == 1 {
                        if let Some((_, draft)) = &mut self.link_popup {
                            draft.push_str(ch);
                        }
                        cx.notify();
                    }
                }
            }
            return true;
        }
        // 图片裁剪模式（F-07）：吞掉所有按键，只留 Enter（应用）与
        // Esc（取消）。裁剪期间打字会让段内容与裁剪状态脱钩 ——
        // 与其事后补救，不如直接不进。
        if self.image_crop.is_some() {
            match key {
                "enter" => {
                    self.apply_image_crop(cx);
                    return true;
                }
                "escape" => {
                    self.cancel_image_crop(cx);
                    return true;
                }
                _ => return true,
            }
        }
        #[cfg(test)]
        eprintln!("[dbg-key] key={key:?} ctrl={ctrl} shift={shift}");
        let global = match key {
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
            "enter" if self.rename_target.is_some() => {
                self.confirm_rename(cx);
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
            "escape" if self.rename_target.is_some() => {
                self.cancel_rename(cx);
                true
            }
            // ── 字体选择器开着时，导航键归它 ────────────────
            //
            // 与命令面板同一套手感：↑/↓ 移选中、Enter 应用、Esc 关闭。
            // TextField 不拦这几个键，会冒泡到这里。必须排在设置面板的
            // Esc 分支之前 —— 否则 Esc 一下把设置整个关掉。
            "escape" if self.font_picker.is_some() => {
                self.close_font_picker(cx);
                self.focus.focus(window);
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
            "escape" if self.show_settings => {
                self.close_settings(window, cx);
                true
            }
            "," if ctrl => {
                if self.show_settings {
                    self.close_settings(window, cx);
                } else {
                    self.show_settings = true;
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
                    self.show_toast("先选中要变成链接的文字", ToastKind::Info, cx);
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
        };
        if global {
            cx.stop_propagation();
            cx.notify();
            return true;
        }
        // 设置面板开着时，其余按键一律**吞掉**（BACKLOG B2）。
        //
        // 面板是模态浮层（盖在正文上、自带遮罩），但早先完全没有按键守卫：
        // 面板开着时按方向键会把**正文**的光标移走，打字会插进正文，而用户
        // 看着的是设置面板。面板里全是点按控件、没有文本输入框，所以
        // 除了上面 `global` 已经放行的 Esc / Ctrl+, 之外，这里全吞。
        //
        // 放在 `global` 之后：Esc 关闭和 Ctrl+, 切换要先能生效。
        if self.show_settings {
            cx.stop_propagation();
            return true;
        }
        // ── 阅读模式：**只读安全的键**要放行（BACKLOG U1）──
        //
        // 早先阅读模式下一道 `!is_editable()` 直接 `return false`，
        // 于是方向键、翻页、Ctrl+A 全废 —— 用户看长文档时连滚动和
        // 选中复制都做不到，只剩鼠标滚轮。
        //
        // 判据是「这个键会不会改文档」：导航与选择不改，放行；
        // 其它一律不处理，交给随后的这道门。
        if !self.is_editable() {
            if !self.focus.is_focused(window) {
                return false;
            }
            let m = ev.keystroke.modifiers;
            let ctrl = m.control || m.platform;
            let shift = m.shift;
            let key = ev.keystroke.key.as_str();
            match key {
                "left" | "right" | "up" | "down" | "home" | "end" => {
                    self.move_caret(key, shift, ctrl, cx);
                    cx.stop_propagation();
                    cx.notify();
                    return true;
                }
                "pageup" | "pagedown" => {
                    // 早先整个文件都没有这两个键的分支 —— 编辑模式下翻页
                    // 也是空的。这里按「滚一屏」实现，两种模式共用。
                    self.page_scroll(key == "pageup", cx);
                    cx.stop_propagation();
                    cx.notify();
                    return true;
                }
                "a" if ctrl => {
                    self.doc.set_selection_raw(Selection {
                        anchor: 0,
                        head: self.doc.len(),
                    });
                    cx.stop_propagation();
                    cx.notify();
                    return true;
                }
                _ => return false,
            }
        }
        if !self.focus.is_focused(window) {
            return false;
        }
        self.reset_caret_blink();
        let m = ev.keystroke.modifiers;
        let ctrl = m.control || m.platform;
        let shift = m.shift;
        let key = ev.keystroke.key.as_str();
        let mut handled = true;

        if self.view_mode == ViewMode::Split {
            let selection = self.doc.selection().range();
            let head = self.doc.selection().head;
            let edit = match key {
                "backspace" if selection.is_empty() => Some((
                    (if ctrl { self.doc.previous_word(head) } else { prev_char(&self.doc, head) })..head,
                    "",
                )),
                "delete" if selection.is_empty() => Some((
                    head..if ctrl { self.doc.next_word(head) } else { next_char(&self.doc, head) },
                    "",
                )),
                "backspace" | "delete" => Some((selection.clone(), "")),
                "enter" => Some((selection.clone(), "\n")),
                _ => None,
            };
            if let Some((range, text)) = edit {
                if self.doc.replace(range.start, range.end, text) {
                    self.after_edit(cx);
                }
                cx.stop_propagation();
                return true;
            }
        }

        match key {
            "left" | "right" | "up" | "down" | "home" | "end" => {
                self.move_caret(key, shift, ctrl, cx);
            }
            // 翻页（BACKLOG U1）：早先整个文件都没有这两个键的分支
            "pageup" | "pagedown" => {
                self.page_scroll(key == "pageup", cx);
            }
            "backspace" | "delete" if ctrl => {
                let selected = self.doc.selection().range();
                if !selected.is_empty() {
                    self.doc.break_undo_group();
                    if self.doc.delete_backward() {
                        self.after_edit(cx);
                    }
                } else {
                    let head = selected.start;
                    let mut range = if key == "backspace" {
                        self.doc.previous_word(head)..head
                    } else {
                        head..self.doc.next_word(head)
                    };
                    match self.doc.table_delete_context(head) {
                        antheia_doc::TableDeleteContext::InCell(cell) => {
                            if key == "backspace" {
                                if head <= cell.start || head > cell.end {
                                    range = head..head;
                                } else {
                                    range.start = range.start.max(cell.start);
                                }
                            } else if head < cell.start || head >= cell.end {
                                range = head..head;
                            } else {
                                range.end = range.end.min(cell.end);
                            }
                        }
                        antheia_doc::TableDeleteContext::InSeparator => range = head..head,
                        antheia_doc::TableDeleteContext::NotTable => {}
                    }
                    if range.start < range.end {
                        self.doc.break_undo_group();
                        if self.doc.delete_text(range) {
                            self.after_edit(cx);
                        }
                    }
                }
            }
            // 退格。按住不放时**按按住时长渐进加速**（见 `backspace_rush`）。
            //
            // 第一版按「次数」跳到离散档位（词/行/段），用户反馈
            // 「一下全删了」—— 现在改成按时间线性增长**每次删几个字符**，
            // 上界只有 12 个（约半行汉字），想看更多就多按一会儿。
            "backspace" => {
                let step = self.backspace_rush.on_delete(
                    ev.is_held,
                    self.backspace_rush_on,
                    std::time::Instant::now(),
                );
                self.delete_backward_step(step, cx);
            }
            // 删除键（向前删）不做加速：向前删除时「删到什么程度」由
            // 右边的结构决定，按行/段删会显得很突兀。保持逐字符。
            "delete" => self.delete_forward(cx),
            "enter" => {
                let in_table = self.view_mode == ViewMode::Edit
                    && self.doc.table_position().is_some();
                if in_table && shift {
                    // Markdown 表格不能用物理换行；格内换行写成 <br>。
                    self.snap_selection();
                    if self.doc.insert("<br>") {
                        self.after_edit(cx);
                    }
                } else {
                    if in_table {
                        let revision = self.doc.revision();
                        self.doc.table_newline();
                        self.table_focus = None;
                        if revision != self.doc.revision() {
                            self.after_edit(cx);
                        } else {
                            self.scroll_caret_into_view(cx);
                            cx.notify();
                        }
                    } else if shift {
                        // **软换行**（Shift+Enter，Typora 同款）：段内换一行，
                        // 不走列表延续/前缀补全。一个 `\n` 在按行渲染的排版
                        // 里就是「段内换行」，渲染与源码一一对应。
                        self.snap_selection();
                        if self.doc.insert("\n") {
                            self.after_edit(cx);
                        }
                    } else {
                        self.snap_selection();
                        if self.doc.smart_newline() {
                            self.after_edit(cx);
                        }
                    }
                }
            }
            "tab" => {
                // 表格里 Tab 跳到下一个单元格（Typora / Excel 的行为），
                // 在表格里插两个空格只会把竖线推歪。
                // `move_to_adjacent_cell` 内部会同步 `table_focus`，
                // 所以跳过去之后「当前格」高亮立刻跟上。
                if !self.move_to_adjacent_cell(shift, cx) {
                    if self.doc.indent_selection(shift) {
                        self.after_edit(cx);
                    }
                }
            }
            "escape" => {
                self.doc
                    .set_selection_raw(Selection::caret(self.doc.selection().head));
                cx.notify();
            }
            // ── 缩放 ────────────────────────────────────
            // 这几个函数早就写好了，但一直没有任何调用点 ——
            // 主题和字号根本没法换，等于白写。
            "=" | "+" if ctrl => self.zoom(1.0, cx),
            "-" if ctrl => self.zoom(-1.0, cx),
            "0" if ctrl => self.zoom_reset(cx),
            "t" if ctrl && shift => self.toggle_theme(cx),
            // 视图切换（Ctrl+1/2/3/E）与命令面板（Ctrl+K）在上面 `global`
            // 一层已经处理并提前返回，这里不会再见到它们。
            "b" | "i" if ctrl => {
                let marker = match key {
                    "b" => "**",
                    _ => "*",
                };
                self.toggle_inline_marker(marker, cx);
            }
            "z" if ctrl && shift => self.redo(cx),
            "z" if ctrl => self.undo(cx),
            "y" if ctrl => self.redo(cx),
            "a" if ctrl => {
                self.doc.set_selection_raw(Selection {
                    anchor: 0,
                    head: self.doc.len(),
                });
                cx.notify();
            }
            _ => handled = false,
        }
        if handled {
            cx.stop_propagation();
        }
        handled
    }

    fn move_caret(&mut self, dir: &str, shift: bool, ctrl: bool, cx: &mut Context<Self>) {
        self.reset_caret_blink();
        let sel = self.doc.selection();
        let head = sel.head;
        let mut target = match dir {
            "left" => {
                if !shift && !sel.is_empty() {
                    sel.start()
                } else {
                    // 一步跳过整个 marker：snap 之后自然实现
                    self.doc.snap_offset(if ctrl {
                        self.doc.previous_word(head)
                    } else {
                        prev_char(&self.doc, head)
                    })
                }
            }
            "right" => {
                if !shift && !sel.is_empty() {
                    sel.end()
                } else {
                    if ctrl {
                        self.doc.next_word(head)
                    } else {
                        next_char(&self.doc, head)
                    }
                }
            }
            "up" | "down" => {
                // 表格格内（含折行格）：走表格专用纵向导航
                //（本格视觉行 → 同列下一格 → 走出表格）。
                if !shift
                    && self.view_mode == ViewMode::Edit
                    && self.doc.table_position().is_some()
                    && self.table_focus().is_some()
                {
                    self.table_vertical_move(dir == "down", cx);
                    return;
                }
                self.move_vertical(dir, head, cx)
            }
            "home" if ctrl => 0,
            "end" if ctrl => self.doc.len(),
            "home" => self.doc.line_range(head).start,
            "end" => self.doc.line_range(head).end,
            _ => head,
        };
        // ── 表格里的左右 ───────────────────────────────
        //
        // `table_character_target` 负责「格内逐字素走」，并且**在到达
        // 格子两端时返回邻格落点**（Excel：←/→ 在格边才换格）。
        //
        // 但表格源码里两个格子之间隔着 ` | `，终点的吸附规则和普通文本
        // 不同：普通行按 `line_range(head)` 取整行，落一步就到下一行；
        // 表格里如果不管它，光标会先落进 A 格的 `|` 与空格里 —— 那一段
        // 是**看不见的**，视觉上就是「按 → 两次，光标消失了一下又出现
        // 在下一格」。所以格内一律交给 `table_character_target` 收口。
        if self.view_mode == ViewMode::Split {
            let next = Selection { anchor: if shift { sel.anchor } else { target }, head: target };
            self.doc.set_selection_raw(next);
            self.scroll_caret_into_view(cx);
            cx.notify();
            return;
        }
        if let Some((ri, row)) = self.table_row_at(head) {
            if shift || sel.is_empty() || matches!(dir, "home" | "end") {
                // 跨行时给它「上一行最后一格 / 下一行第一格」。
                // 这一步必须在这里算：`table_character_target` 只有一排
                // 格子的视角，不知道行在哪里，更不知道要跳过分隔行。
                let next_cell = match dir {
                    "left" => self.cross_row_edge_cell(ri, false),
                    "right" => self.cross_row_edge_cell(ri, true),
                    _ => None,
                };
                if let Some(at) = table_character_target(
                    &self.doc,
                    &row.cells,
                    head,
                    dir,
                    ctrl,
                    next_cell,
                ) {
                    target = at;
                }
            }
        }
        let next = if shift {
            Selection {
                anchor: sel.anchor,
                head: target,
            }
        } else {
            Selection::caret(target)
        };
        // 选区切换会让新旧两块的标记露出 / 隐藏、媒体块切换「源码 + 渲染」，
        // 上方行高随之变化。以**光标新落点那一行**为锚（行号不随选区变），
        // 差值补进滚动 —— 早先方向键这条路完全没有锚定，进出公式 / 图片
        // 块时整页上下跳（STABILITY R3）。
        let anchor = self.doc.line_index_of(next.head);
        self.with_view_anchor(anchor, |e| {
            e.doc.set_selection_raw(next);
            e.sync_media_heights();
        });
        // 键盘移动之后「当前格」要跟着光标走 —— 否则方向键走到邻格，
        // 高亮还停在上一个格上。注意只在**真的换了格**时才改：
        // Shift+左/右 扩选到邻格时「焦点」应当留在起点那一格（Excel 的
        // 选择区域就是这样，锚点不动、活动端跟着扩）。
        if let Some((ri, _)) = self.table_row_at(target)
            && let Some(ci) = self.rows[ri].cell_index_at(target)
            && self
                .table_focus
                .as_ref()
                .map(|f| f.anchor_cell != self.rows[ri].cells[ci].src)
                .unwrap_or(true)
            && (!shift || sel.is_empty())
        {
            // 方向键是「换格」而不是「扩格」：焦点直接跟着走。
            let src = self.rows[ri].cells[ci].src.clone();
            self.table_focus = Some(TableFocus::new(src));
        }
        self.caret_anim.idle_ms = 0.0;
        self.scroll_caret_into_view(cx);
        cx.notify();
    }

    /// 上下移动。按**视觉行**走，而不是逻辑行。
    ///
    /// 一个逻辑行折行后会变成多个视觉行，但 `layout().lines` 与 `row_boxes`
    /// 里都只有**一条** —— 折行是 gpui 字形层内部的事（`WrappedLine` 用
    /// `wrap_boundaries` 记断点）。早先按逻辑行上下移动，折行出来的那几行
    /// 被整段跳过：症状是「一行字超出宽度折到下一行后，光标按 ↓ 却下不去」。
    ///
    /// 现在借 `WrappedLine::position_for_index` / `closest_index_for_position`
    /// 在视觉行之间走 —— 与绘制光标、命中测试用的是**同一套度量**
    /// （「一次 shaping」原则）。横向位置按**像素**保留：折行后各行行首的
    /// 字节数不同，按字节列映射会横向乱跳。
    pub(crate) fn move_vertical(&mut self, dir: &str, head: usize, _cx: &mut Context<Self>) -> usize {
        if self.view_mode == ViewMode::Split {
            return self.source_vertical_target(dir == "down", head);
        }
        let down = dir == "down";
        // 光标所在的逻辑行。交界处取**下**一行 —— 与 `caret_row` 一致，
        // 否则光标刚好落在折行点（上一行末尾 == 下一行开头）时按 ↓ 会原地不动。
        let Some(cur) = self
            .rows
            .iter()
            .rposition(|r| head >= r.box_.src_start && head <= r.box_.src_end)
        else {
            return head;
        };
        let row = &self.rows[cur];
        let lh = px(row.box_.line_height);
        let Some(pos) = row.caret_pos(head, lh) else {
            return head;
        };
        // 横向目标用**窗口坐标**的 x：跨逻辑行时两行缩进可能不同，
        // 若按「行内 x」保留，光标会随缩进整体平移。
        let goal_x = f32::from(pos.x);
        let visual = row.visual_lines();
        let sub = ((f32::from(pos.y) - row.box_.y_top) / f32::from(lh))
            .round()
            .max(0.0) as usize;

        // ① 还在本逻辑行内 —— 只换视觉行。
        // ⚠️ 表格行**不走这里**：格子是各自独立折行的，整行 shape 的
        // 视觉行坐标与格子的对不上 —— 折行格里按 ↓ 会落进「整行文本」
        // 的错误位置（用户报「没法换到本格的下一行」）。格内移动由
        // `cell_vertical_move` 处理（见 move_caret 的拦截）。
        if !row.is_table()
            && let VerticalTarget::SameLine(next_sub) = vertical_target(down, sub, visual)
        {
            let Some(line) = row.lines.first() else {
                return head;
            };
            let y = px(next_sub as f32 * f32::from(lh));
            let x = px((goal_x - row.box_.text_left).max(0.0));
            let idx = visual_index_at(line, x, y, lh);
            return row
                .plan
                .snap_out_of_gaps(row.plan.src_index(idx).min(row.box_.src_end));
        }

        // ② 跨到上/下一个逻辑行 —— 落在它的最后一个/第一个视觉行
        //
        // 候选行**必须跳过表格分隔行** `| --- |`：它在 WYSIWYG 里根本不
        // 显示，光标落上去就等于「按一下方向键光标消失了」。早先的
        // `eligible` 就是干这个的，保留。
        let eligible = |r: &&PaintedRow| !r.plan.table.as_ref().is_some_and(|t| t.delimiter);
        let next = if down {
            self.rows[cur + 1..].iter().find(eligible)
        } else {
            self.rows[..cur].iter().rev().find(eligible)
        };
        let Some(next) = next else {
            return head;
        };
        let nlh = px(next.box_.line_height);
        if next.is_table() {
            // 跨行进入表格：列按**像素区间**找（`cell_at`），与命中测试
            // 用的是同一个函数 —— 早先这里自己写了一份「离中心最近」，
            // 与命中测试的判据不一致，于是「按 ↓ 落到的格」和「鼠标点
            // 同一位置落到格」会差一格。
            let Some(cell) = next.cell_at(goal_x) else {
                return head;
            };
            let Some(line) = cell.lines.first() else {
                return cell.src.start;
            };
            // 折行的单元格：进入表格时落到**这一段的第一行**（向上则是
            // 最后一行），与普通行进入表格的规则一致。
            let sub = if down {
                0
            } else {
                cell.visual_lines().saturating_sub(1)
            };
            let idx = visual_index_at(line, px(0.0), px(sub as f32 * f32::from(nlh)), nlh);
            return next
                .plan
                .src_index(cell.text_at + idx)
                .clamp(cell.src.start, cell.src.end);
        }
        let Some(nline) = next.lines.first() else {
            return head;
        };
        let n_sub = if down {
            0
        } else {
            next.visual_lines().saturating_sub(1)
        };
        let y = px(n_sub as f32 * f32::from(nlh));
        let x = px((goal_x - next.box_.text_left).max(0.0));
        let idx = visual_index_at(nline, x, y, nlh);
        next.plan
            .snap_out_of_gaps(next.plan.src_index(idx).min(next.box_.src_end))
    }
}
