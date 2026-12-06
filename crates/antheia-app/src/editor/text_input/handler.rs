//! `EntityInputHandler` 实现：IME 组字、范围替换（含表格单元格内输入）与几何查询。

use super::*;

impl EntityInputHandler for Editor {
    /// 系统要「某个 UTF-16 区间的文本」。
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let lo = range_utf16.start.min(range_utf16.end);
        let hi = range_utf16.start.max(range_utf16.end);
        let a = utf16_to_byte(&self.doc, lo);
        let b = utf16_to_byte(&self.doc, hi);
        *adjusted_range = Some(a..b);
        Some(self.doc.slice(a..b))
    }

    /// 当前选区（UTF-16）。
    ///
    /// 组字期间报**组字串内部的光标**（塌成一个点），候选窗才会跟着拼音框
    /// 里的光标走。这里报什么**不影响替换区间** —— 替换区间一律由
    /// [`input_range`] 从 `marked` 取（Windows 的后端组字与上屏都传 `None`）。
    /// 早先这里报的是组字区间，与替换区间同源，于是「选区被谁改了」
    /// 就等于「替换哪里」—— 那正是长文档里「拼音把后面全部替换掉」的来源。
    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        if self.marked.is_some() {
            let unit = byte_to_utf16(&self.doc, self.ime_anchor());
            return Some(UTF16Selection {
                range: unit..unit,
                reversed: false,
            });
        }
        let r = self.doc.selection().range();
        Some(UTF16Selection {
            range: byte_to_utf16(&self.doc, r.start)..byte_to_utf16(&self.doc, r.end),
            reversed: false,
        })
    }

    /// 组字串所在的 UTF-16 区间。返回 `None` 表示「当前没有组字」。
    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let m = self.marked.clone()?;
        Some(byte_to_utf16(&self.doc, m.start)..byte_to_utf16(&self.doc, m.end))
    }

    /// 组字结束（上屏、**取消**、焦点转移都会走到这里）。
    ///
    /// 清 `marked` 是**必须**的：gpui 的 Windows 后端用
    /// `marked_text_range().is_some()` 判断「正在组字」，判断为真时会把
    /// 所有按键转交给输入法 —— 于是 Ctrl+Z、Ctrl+A、Delete 全部失灵，
    /// 用户只能关窗口。上游没有处理 `WM_IME_ENDCOMPOSITION`，
    /// 所以取消组字那条路没人通知我们（见 `vendor/gpui/PATCH.md`）。
    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_some() {
            self.doc.cancel_undo_group();
            self.after_edit(cx);
        }
        self.marked = None;
        self.marked_text = None;
        self.marked_cursor = None;
        cx.notify();
    }

    /// **提交文本**（普通按键与输入法上屏都走这里）。
    ///
    /// `range = None` 时替换**组字区间**（没有组字才退到选区）——
    /// 见 [`input_range`]。
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 阅读模式不接受任何输入
        if !self.is_editable() {
            return;
        }
        // 裁剪模式（F-07）吞掉一切输入：这里走的是 IME / 普通打字路径，
        // 不经过 `handle_key` 的守卫 —— 裁剪期间打字会让段内容与裁剪
        // 状态脱钩，直接不进。
        if self.image_crop.is_some() {
            return;
        }
        // **先解析区间，再清 `marked`** —— 顺序不能反，`input_range` 要读它。
        //
        // `marked` 还要做**过期校验**：区间内容若已不是当时的组字串，
        // 或选区不再覆盖该区间（正常组字期间选区 == 组字区间，是我们
        // 自己在 `replace_and_mark` 里设的）—— 都说明组字已失效（上次
        // 组字被打断 / 文档被改动），回落到选区。否则新字符会插到
        // **旧组字位置**，观感是「光标不动 / 跳回」。
        let marked = match (&self.marked, &self.marked_text) {
            (Some(r), Some(t))
                if self.doc.source_range(r.clone()).as_ref() == t.as_str()
                    && self.doc.selection().range() == *r =>
            {
                self.marked.clone()
            }
            _ => None,
        };
        let was_marked = marked.is_some();
        let r = input_range(&self.doc, range, marked);
        self.marked = None;
        self.marked_text = None;
        self.marked_cursor = None;
        let normalized;
        let text = if text.contains('\r') {
            normalized = text.replace("\r\n", "\n").replace('\r', "\n");
            normalized.as_str()
        } else {
            text
        };
        if was_marked || self.view_mode == ViewMode::Split {
            if self.doc.replace(r.start, r.end, text) {
                self.after_edit(cx);
            }
            self.doc.end_undo_group();
            return;
        }
        if text.is_empty() {
            if self.doc.delete_text(r) {
                self.after_edit(cx);
            }
            self.doc.end_undo_group();
            cx.notify();
            return;
        }
        match self.doc.replace_table_selection(&r, text) {
            TableReplacement::Outside => {}
            TableReplacement::Protected => {
                self.doc.end_undo_group();
                return;
            }
            TableReplacement::Applied { changed, .. } => {
                self.doc.end_undo_group();
                if changed {
                    self.after_edit(cx);
                } else {
                    cx.notify();
                }
                return;
            }
        }

        // ── 表格吸收保护 ─────────────────────────────────────
        //
        // GFM 会把紧跟表格行的非空行吸收成新表格行：光标在表格后的
        // 空行上打字，那个字会贴上表格最后一行、整行被渲染进表格。
        // 先垫一个空行再插入 —— 表格与新文字各自成块（Typora 同款）。
        // 自动配对 / 智能引号都在这之后：无论最终插入的是什么，都得
        // 先过这道保护。
        if self.view_mode == ViewMode::Edit
            && !text.starts_with('\n')
            && self.doc.table_absorbs_at(r.start)
        {
            let mut guarded = String::with_capacity(1 + text.len());
            guarded.push('\n');
            guarded.push_str(text);
            self.doc.replace(r.start, r.end, &guarded);
            let caret = r.start + guarded.len();
            self.doc.set_selection_raw(Selection {
                anchor: caret,
                head: caret,
            });
            self.doc.end_undo_group();
            self.after_edit(cx);
            return;
        }

        // ── 自动配对 / 智能引号 ────────────────────────────────
        //
        // 组字上屏已经走直接替换，不参与配对。
        //
        // 接受**单个字符**，ASCII 与全角都算 —— 微信输入法的全角括号
        // （`（）「」《》【】`）是直接上屏的、不走组字，所以能到这里。
        // 多字符输入（粘贴、输入法整词上屏）一律不配对。
        if self.auto_pair_enabled() {
            if let Some(typed) = single_char(text) {
                let prev = self.char_before(r.start);
                let next = self.char_at(r.end);
                let has_sel = !r.is_empty();
                if let Some(p) = crate::auto_pair::pairing(typed, next, has_sel) {
                    // `insert` 已经是完整的 `()`，不要再拼 typed。
                    self.doc.replace(r.start, r.end, p.insert);
                    let caret = r.start + p.caret;
                    self.doc.set_selection_raw(Selection {
                        anchor: caret,
                        head: caret,
                    });
                    self.doc.end_undo_group();
                    self.after_edit(cx);
                    return;
                }
                // ── 敲右半边：越过已有的那一个，不要再插一个 ──
                //
                // 没有这一段，`(x)` 会变成 `(x))`：补全给了 `()`，
                // 用户敲 `)` 想确认闭合，结果光标前面又多插了一个。
                // 中文全角括号同理（`（）` 变 `（））`）。
                if crate::auto_pair::should_skip_closing(typed, next) {
                    let caret = r.end + typed.len_utf8();
                    self.doc.set_selection_raw(Selection {
                        anchor: caret,
                        head: caret,
                    });
                    // 光标移动不是编辑：不调 after_edit，但要重绘
                    self.reset_caret_blink();
                    self.scroll_caret_into_view(cx);
                    cx.notify();
                    return;
                }
                // 只有**半角**引号需要猜左右；全角的由 `pairing` 处理了
                if let Some(q) = crate::auto_pair::smart_quote(typed, prev)
                    && self.smart_quote_allowed(r.start)
                {
                    let mut s = String::with_capacity(4);
                    s.push(q);
                    self.doc.replace(r.start, r.end, &s);
                    self.doc.end_undo_group();
                    self.after_edit(cx);
                    return;
                }
            }
        }

        // ── 智能标点 ────────────────────────────────
        //
        // 放在 `auto_pair` **之前**。理由：`smart_quote` 会把 `"` 换成单个
        // 弯引号（`“` 或 `”`），而中文写作想要的是**一对**。让智能标点
        // 先看到原始的 `"`，它能在中文上下文里直接给一对；非中文上下文
        // 返回 false，控制权交回 `auto_pair`，行为与以前完全一致。
        //
        // `--` / `...` 同理：它们不需要配对，但必须在原始源码上判断。
        if let Some(typed) = single_char(text)
            && self.apply_smart_punct(typed, r.start, cx)
        {
            return;
        }

        self.doc.replace(r.start, r.end, text);
        self.doc.end_undo_group();
        self.after_edit(cx);
    }

    /// **组字中**。
    ///
    /// 关键：插入组字串之后，**选区要覆盖整个组字串**，而不是塌成光标。
    /// 塌成光标的话，下一次上屏会插到组字串**前面**，用户看到的就是
    /// 「nihao你好」。组字**内部**的光标另存 `marked_cursor`，只用于定位
    /// 候选窗（把它设成选区会让上屏只替换掉一半拼音）。
    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_editable() {
            return;
        }
        if new_text.is_empty() {
            self.unmark_text(window, cx);
            return;
        }
        let began = self.marked.is_none();
        let r = input_range(&self.doc, range_utf16, self.marked.clone());
        if began {
            self.doc.begin_undo_group();
        }
        let table_edit = if began && self.view_mode == ViewMode::Edit {
            self.doc.replace_table_selection(&r, new_text)
        } else {
            TableReplacement::Outside
        };
        let inserted = match table_edit {
            TableReplacement::Applied { inserted, .. } => inserted,
            TableReplacement::Protected => {
                self.doc.end_undo_group();
                return;
            }
            TableReplacement::Outside => {
                let start = if self.view_mode == ViewMode::Edit && self.doc.table_absorbs_at(r.start) {
                    self.doc.replace(r.start, r.end, &format!("\n{new_text}"));
                    r.start + 1
                } else {
                    self.doc.replace(r.start, r.end, new_text);
                    r.start
                };
                start..start + new_text.len()
            }
        };
        let composed = self.doc.source_range(inserted.clone()).into_owned();
        let (_, cursor) = marked_span(inserted.start, &composed, new_selected_range);
        // 记下组字串本身，供上屏时做过期校验
        self.marked_text = Some(composed);
        self.marked_cursor = cursor;
        // 选区覆盖整个组字串：上屏时整段替换掉它
        self.doc.set_selection_raw(Selection {
            anchor: inserted.start,
            head: inserted.end,
        });
        self.marked = Some(inserted);
        self.after_edit(cx);
    }

    /// **IME 候选窗定位**：返回某个 UTF-16 区间在屏幕上的矩形。
    ///
    /// 之前这里是 `element_bounds.origin` + 零尺寸的占位实现 ——
    /// 于是候选窗被定位到内容区左上角，与光标无关。
    /// Windows 上 gpui 用它的 `origin + height/2` 去调
    /// `ImmSetCandidateWindow` / `ImmSetCompositionWindow`，
    /// 所以这里必须给出**光标真实的矩形**。
    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let byte = utf16_to_byte(&self.doc, range_utf16.start);
        if self.view_mode == ViewMode::Split {
            Some(self.source_caret_rect(byte, window))
        } else {
            self.caret_rect_at(byte)
        }
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let byte = if self.view_mode == ViewMode::Split {
            self.source_offset_for_point(point, window)?
        } else {
            self.doc.selection().head
        };
        Some(byte_to_utf16(&self.doc, byte))
    }
}
