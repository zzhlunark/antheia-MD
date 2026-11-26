//! 正文编辑键分派（`Editor::edit_key`）：光标移动、删除、换行与格式快捷键。

use super::*;

impl Editor {
    /// 正文编辑键（光标移动、删除、换行、格式快捷键等）；返回是否已处理，
    /// 已处理时停止事件传播。由 `handle_key` 在所有守卫之后调用。
    pub(crate) fn edit_key(
        &mut self,
        ev: &KeyDownEvent,
        key: &str,
        ctrl: bool,
        shift: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut handled = true;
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
                        // Typora：`| a | b |` 行尾回车直接建表。
                        let converted = self.view_mode == ViewMode::Edit
                            && self.doc.pipe_line_to_table();
                        if converted || self.doc.smart_newline() {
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
            // 表格里 Esc 逐级扩大选区：格内 → 整格 → 整张表（到整表为止）。
            "escape" => {
                let start = self.doc.selection().range().start;
                if self.view_mode == ViewMode::Edit && self.doc.table_position_at(start).is_some() {
                    self.doc.expand_table_selection(false);
                } else {
                    self.doc
                        .set_selection_raw(Selection::caret(self.doc.selection().head));
                }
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
            // 表格里 Ctrl+A 逐级：整格 → 整张表 → 全文。
            "a" if ctrl => {
                if !(self.view_mode == ViewMode::Edit && self.doc.expand_table_selection(true)) {
                    self.doc.set_selection_raw(Selection {
                        anchor: 0,
                        head: self.doc.len(),
                    });
                }
                cx.notify();
            }
            // 插入 3×3 表格。光标已在表格里时不嵌套建表。
            "t" if ctrl => {
                if self.doc.table_position().is_none() {
                    self.snap_selection();
                    if self.doc.insert_table(3, 3) {
                        self.after_edit(cx);
                    }
                }
            }
            _ => handled = false,
        }
        if handled {
            cx.stop_propagation();
        }
        handled
    }
}
