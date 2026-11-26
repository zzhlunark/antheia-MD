//! 基本编辑操作：插入、退格 / 删除、撤销 / 重做、行几何同步与自动保存定时器。

use super::*;

impl Editor {
    pub fn insert_text(&mut self, s: &str, cx: &mut Context<Self>) {
        if s.is_empty() {
            return;
        }
        self.snap_selection();
        if self.doc.insert(s) {
            self.after_edit(cx);
        }
    }

    pub fn backspace(&mut self, cx: &mut Context<Self>) {
        self.snap_selection();
        let revision = self.doc.revision();
        self.doc.delete_backward();
        if self.doc.revision() != revision {
            self.after_edit(cx);
        }
    }

    /// 按住删除键时的加速删除：按 [`Granularity`] 一次删掉更多。
    ///
    /// 四档都由**已有**的 API 组合，不新增文档层逻辑：
    /// - `Char`   —— 走正常的 `delete_backward()`
    /// - `Word`   —— `previous_word()`
    /// - `Line`   —— `line_range()`
    /// - `Paragraph` —— 往上找连续非空行
    ///
    /// 有选区时**一律删选区**，不管哪一档 —— 选中了东西再按住删除，
    /// 用户的意图是清除选区，不是清除选区所在的行。
    /// 测试用：直接按指定步长删。
    ///
    /// 测试专用入口：gpui 的测试窗口不走 Windows 消息循环，模拟不了
    /// 平台的 `is_held`，所以把「按步长删」这一步单独露出来。
    #[cfg(test)]
    pub(crate) fn delete_backward_fast_for_test(&mut self, step: crate::backspace_rush::Step, cx: &mut Context<Self>) {
        self.delete_backward_step(step, cx);
    }

    /// 按 [`Step`] 往左删。
    ///
    /// ## 为什么是「删 N 个字符」而不是「删一个词/行/段」
    ///
    /// 第一版按整词/整行/整段删，用户反馈**「一下全删了」** ——
    /// 从「删一个词」跳到「删一整行」没有过渡，跳到「删整段」更是一下
    /// 吃掉几百字。现在只删**固定个数的字符**，上界 12 个（约半行汉字），
    /// 想删更多就多按一会儿 —— 删的过程始终是看得见、来得及松手的。
    ///
    /// 有选区时**一律删选区**：选中了东西再按住退格，用户想清掉选区。
    pub(crate) fn delete_backward_step(
        &mut self,
        step: crate::backspace_rush::Step,
        cx: &mut Context<Self>,
    ) {
        self.snap_selection();
        // 表格格内的边界护栏在 **doc 层**（delete_backward 本体）。
        let sel = self.doc.selection();
        if !sel.is_empty() || step.chars <= 1 {
            // 普通删除：走原有路径（它处理 grapheme 边界与 marker 吸附）
            let revision = self.doc.revision();
            if self.doc.delete_backward() && self.doc.revision() != revision {
                self.after_edit(cx);
            } else if self.doc.selection() != sel {
                cx.notify();
            }
            return;
        }
        // 加速删除：一次删 N 个**字素**（不是字节，也不是 UTF-16 单元）。
        // 用 prev_char 逐字回退，避免把汉字/emoji 从中间切断。
        let mut start = sel.head;
        for _ in 0..step.chars {
            if start == 0 {
                break;
            }
            start = prev_char(&self.doc, start);
        }
        // 表格格内：加速删除也不许越过本格边界或分隔行。
        match self.doc.table_delete_context(sel.head) {
            antheia_doc::TableDeleteContext::InCell(cell) => {
                if sel.head <= cell.start || sel.head > cell.end {
                    return;
                }
                start = start.max(cell.start);
            }
            antheia_doc::TableDeleteContext::InSeparator => return,
            antheia_doc::TableDeleteContext::NotTable => {}
        }
        if start >= sel.head {
            return;
        }
        // 加速删除**整体一次撤销**：按住删掉一段后按 Ctrl+Z，
        // 期望一次退回去，而不是一下一下撤销几十次。
        self.doc.break_undo_group();
        if self.doc.delete_text(start..sel.head) {
            self.after_edit(cx);
        }
    }

    /// 当前命令面板里有几条命中项。
    ///
    /// 上下键需要它来夹住 `selected`（原来 `down` 没有上界，一直加，
    /// 变成隐形的「越界选中」—— 按回车什么都执行不了）。
    pub(crate) fn palette_hit_count(&self, cx: &Context<Self>) -> usize {
        let q = self.palette.query.read(cx).text.clone();
        match self.palette.mode {
            crate::command_palette::PaletteMode::Files => self.palette.filtered_files(self, &q).len(),
            crate::command_palette::PaletteMode::Commands => self.palette.filtered(&q).len(),
        }
    }

    pub fn delete_forward(&mut self, cx: &mut Context<Self>) {
        self.snap_selection();
        // 表格格内的边界护栏在 **doc 层**（delete_forward 本体）：
        // 格子的源码区间只有文档层有权威答案，视图层二手数据不可靠。
        let revision = self.doc.revision();
        self.doc.delete_forward();
        if self.doc.revision() != revision {
            self.after_edit(cx);
        }
    }

    /// 插入/删除前，把选区端点拉出 marker（否则会插到 `**` 中间）。
    ///
    /// **有选区时绝不能把它塌成光标** —— 见 [`snap_for_edit`]。
    /// `doc.delete_backward()` / `insert()` 本身就会整段处理选区，
    /// 我们要做的只是别把选区弄丢。
    pub(crate) fn snap_selection(&mut self) {
        if self.view_mode == ViewMode::Split {
            return;
        }
        let sel = snap_for_edit(&self.doc);
        self.doc.set_selection_raw(sel);
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if self.doc.undo() {
            self.after_edit(cx);
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        if self.doc.redo() {
            self.after_edit(cx);
        }
    }

    /// 实测高度落地后，绘制、光标和命中测试一起采用最新的 RowBox。
    pub(crate) fn sync_row_boxes(&self, oy: f32, rows: &mut Vec<PaintedRow>) {
        let boxes = antheia_doc::row_boxes(
            &self.doc,
            (f32::from(self.content_origin.x), oy),
            self.content_left,
            -f32::from(self.scroll.offset().y),
            self.viewport_height,
            PAD_TOP,
            crate::doc_view::OVERSCAN_LINES,
        );
        rows.retain_mut(|row| {
            if let Ok(i) = boxes.binary_search_by_key(&row.line, |b| b.line) {
                row.box_ = boxes[i];
                true
            } else {
                false
            }
        });
    }

    pub(crate) fn ensure_autosave_timer(&mut self, cx: &mut Context<Self>) {
        self.autosave_task = None;
        if !self.autosave || !self.dirty || self.path.is_none() {
            return;
        }
        // 合并冲突未解决：自动保存挂起（见字段注释），等显式保存。
        if self.pending_conflict_resolution {
            return;
        }
        // 间隔在进定时器时捕获即可；用户改设置后下一次编辑会用新值。
        let delay = self.settings.autosave_ms.max(200);
        self.autosave_task = Some(cx.spawn(async move |this, cx| {
            gpui::Timer::after(std::time::Duration::from_millis(delay)).await;
            this.update(cx, |e, cx| {
                e.autosave_task = None;
                if e.marked.is_some() {
                    e.ensure_autosave_timer(cx);
                    return;
                }
                if e.autosave && e.dirty {
                    e.save(cx);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    // ── 命中测试 ────────────────────────────────────────
}
