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

mod caret_move;
mod edit_keys;
mod global;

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
        // 统计卡开着：Esc 先收它。
        if key == "escape" && self.show_stats && !self.stats_closing {
            self.close_stats_card(cx);
            return true;
        }
        // 右键菜单开着：↑/↓/Enter/Esc 归它，其余按键吞掉（不落到正文）。
        if self.context_menu_open() {
            self.context_menu_key(key, window, cx);
            cx.stop_propagation();
            return true;
        }
        #[cfg(test)]
        eprintln!("[dbg-key] key={key:?} ctrl={ctrl} shift={shift}");
        let global = self.global_key(key, ctrl, shift, window, cx);
        if global {
            cx.stop_propagation();
            cx.notify();
            return true;
        }
        // 设置面板开着时，其余按键一律**吞掉**（BACKLOG B2）。
        //
        // 面板是模态浮层（盖在正文上、自带遮罩），但早先完全没有按键守卫：
        // 面板开着时按方向键会把**正文**的光标移走，打字会插进正文，而用户
        // 看着的是设置面板。除了上面 `global` 已经处理的导航键与 Ctrl+,，
        // 这里全吞（文字由搜索框自己的输入处理接收）。
        //
        // 放在 `global` 之后：Esc 关闭和 Ctrl+, 切换要先能生效。
        //
        // 只在焦点还在正文上时拦截传播：焦点在设置搜索框 / 字体查询框时，
        // 拦掉按键会让 Windows 后端不再翻译出 WM_CHAR —— 框里一个字母
        // 也打不进去（gpui `handle_keydown_msg`：handled 就不 translate）。
        if self.show_settings {
            if self.focus.is_focused(window) {
                cx.stop_propagation();
            }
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

        // ── 表格内专用键位（见 `table_menu`）──────────────
        //
        // 只在编辑视图、光标位于表格时生效；表格外这些组合保持原义
        // （Ctrl+Enter 换行、Alt+方向键移动光标、Ctrl+Backspace 删词）。
        if self.view_mode == ViewMode::Edit && self.doc.table_position().is_some() {
            if let Some(edit) = table_menu::table_shortcut(key, m) {
                self.run_table_edit(edit, cx);
                cx.stop_propagation();
                return true;
            }
            if key == "f10" && shift && !ctrl && self.open_table_menu_at_caret(cx) {
                cx.stop_propagation();
                return true;
            }
        }
        // 整张表被选中时 Delete / Backspace 删掉这张表（一个撤销步）。
        if matches!(key, "delete" | "backspace")
            && self.view_mode == ViewMode::Edit
            && self.doc.delete_selected_table()
        {
            self.after_edit(cx);
            cx.stop_propagation();
            return true;
        }
        self.edit_key(ev, key, ctrl, shift, cx)
    }
}
