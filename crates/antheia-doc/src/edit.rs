//! 写入路径：替换 / 插入 / 删除、表格删除守卫、选区设置与字符边界。

use super::*;

impl Document {
    // ── 写 ──────────────────────────────────────────────

    /// 替换 `[start, end)`，并把选区落到 `new_len` 之后。
    /// 返回是否真的改了内容。
    pub fn replace(&mut self, start: usize, end: usize, new: &str) -> bool {
        let start = self.floor_boundary(start);
        let end = self.floor_boundary(end);
        if start > end {
            return false;
        }
        let old = self.slice(start..end);
        if old == new {
            return false;
        }
        // ropey 收的是**字符**下标，不是字节
        let cs = self.char_of(start);
        let ce = self.char_of(end);
        self.rope.remove(cs..ce);
        if !new.is_empty() {
            self.rope.insert(cs, new);
        }
        self.undo.push(UndoOp::Replace {
            start,
            old: old.clone(),
            new: new.to_string(),
        });
        self.revision += 1;
        let head = start + new.len();
        self.selection = Selection::caret(head);
        // 记下这次编辑：`rebuild` 据此做增量重解析（见 `parse_incremental`）
        self.pending_edit = Some(antheia_markdown::Edit {
            start,
            old_end: end,
            new_end: head,
        });
        // PERF-03：全文快照缺席（大文档）时，用**轻量凭证**支撑增量
        // 重解析。凭证必须在 Rope 改动**之前**捕获 —— 旧内容此刻还在
        // rope 里。只留被换掉的那一小段 + 一个布尔，不复制全文。
        if self.last_text.is_none() {
            self.pending_light = Some(LightEdit {
                old_text: old,
                prev_had_refdef: self.prev_had_refdef,
            });
        }
        self.rebuild();
        true
    }

    /// 在选区处插入（选区非空时先替换掉）。
    pub fn insert(&mut self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        let r = self.selection.range();
        match self.replace_table_selection(&r, text) {
            TableReplacement::Outside => self.replace(r.start, r.end, text),
            TableReplacement::Protected => false,
            TableReplacement::Applied { changed, .. } => changed,
        }
    }

    pub fn delete_text(&mut self, range: Range<usize>) -> bool {
        match self.replace_table_selection(&range, "") {
            TableReplacement::Outside => {}
            TableReplacement::Protected => return false,
            TableReplacement::Applied { changed, .. } => return changed,
        }
        if !self.show_all_markers && self.deletes_table_boundary(&range) {
            return false;
        }
        self.replace(range.start, range.end, "")
    }

    /// 退格。返回 true 表示「已处理」，即使什么都没删（这样调用方知道
    /// 不该再走默认逻辑）。
    ///
    /// ## 行首缩进按「级」退，不是按「字符」退
    ///
    /// 光标停在 `"  - "` 这类行首缩进里时，逐字符删除会让用户按 4 下
    /// 才能退出一级缩进 —— 而且中间那些状态（`"  "` → `" "` → `""`）
    /// 在 Markdown 里**都是同一个列表项**，视觉上什么都没变，看起来
    /// 就像「按了没反应」，然后突然跳一下。
    ///
    /// 用户报的「插入一行之后再按删除，回退会导致光标有问题」正是
    /// 这个：`"  - "` 退一个字符变 `"  -"`，此时它**不再是合法列表项**
    /// （`-` 后面没有空格），缩进层级瞬间消失了，光标位置和视觉层级
    /// 对不上。
    ///
    /// 所以：当光标前面全是行首空白时，一次吃掉**整级缩进**
    /// （见 [`INDENT_UNIT`]）。这也和 `indent_selection` 加缩进的
    /// 粒度对称 —— 加是按级的，减也该按级。
    pub fn delete_backward(&mut self) -> bool {
        let r = self.selection.range();
        if !r.is_empty() {
            return self.delete_text(r);
        }
        if self.selection.head == 0 {
            return true;
        }
        // 表格格内：退格不许越过本格边界（吃掉前面的 ` | ` 会破坏表格
        // 行结构 —— 与 delete_forward 的护栏对称）。
        match self.table_delete_context(self.selection.head) {
            TableDeleteContext::InCell(cell) => {
                if self.selection.head <= cell.start || self.selection.head > cell.end {
                    // 内容两端及 padding 都不删；下一次退格仍留在本格。
                    return false;
                }
            }
            TableDeleteContext::InSeparator => return false,
            TableDeleteContext::NotTable => {}
        }
        let head = self.selection.head;
        let line_idx = self.rope.byte_to_line(head);
        let line_start = self.rope.line_to_byte(line_idx);
        let before = self.source_range(line_start..head);

        // ── 情况一：光标在本行的**列表标记后面，且内容为空** ──
        //
        // 这时按一次退格应当**去掉整个标记**，而不是逐字符拆。
        //
        // 用户实测的原话：「退格到这一行空了之后，居然光标不会动，
        // 而且第二行被删了」。逐字符删除的中间状态是：
        //
        //     "- 第三行" → "- 第三" → ... → "- " → "-" → "" → 和上一行合并
        //
        // 后两步是灾难：`"-"` 已经**不是合法列表项**（`-` 后面没空格），
        // 渲染层级突然变回普通段落；紧接着再按一次就把**上一行的换行符**
        // 吃掉，两行合并 —— 光标仍在行首（所以「不动」），但上一行的
        // 结尾没了（所以「第二行被删了」）。
        //
        // 正确行为：光标在标记之后且标记后面没内容时，一次删掉标记，
        // 光标回到行首。再按一次才和上一行合并 —— 每按一次都有
        // **视觉上看得见的变化**。
        if let Some(marker_len) = self.line_list_marker(line_idx) {
            // 光标必须落在标记范围内或紧跟其后，且之后没有实际内容
            if head >= line_start && head <= line_start + marker_len {
                return self.replace(line_start, head, "");
            }
        }

        // ── 情况二：光标在行首缩进区（`\t`/空格），按**级**退 ──
        //
        // 逐字符删会让用户按好几下才退出一级缩进，而且中间状态
        // （`"  "` → `" "`）在渲染上看不出区别，像「按了没反应」。
        if !before.is_empty() && before.bytes().all(|b| matches!(b, b' ' | b'\t')) {
            let n = before.len().min(INDENT_UNIT);
            let from = head - n;
            return self.replace(from, head, "");
        }

        // ── 情况三：普通字符，逐字符删 ──
        let prev = self.prev_boundary(head);
        self.delete_text(prev..head)
    }

    /// 本行的**列表标记**长度（字节）。
    ///
    /// 返回 `Some(标记总长)`，`None` 表示这一行不是列表项。
    ///
    /// 「标记」包含三部分，全部算进去：
    /// * 行首缩进（`  ` / `\t`）—— 退格时应当连缩进一起去掉，
    ///   否则光标会停在 `"  "` 这种空缩进上，看着像没反应
    /// * 引用前缀（`> `）—— `> - 甲` 的标记是 `> - `
    /// * 列表符本身（`- ` / `* ` / `+ ` / `1. `）+ 可选的 `[ ] ` 任务框
    ///
    /// 只在**行首到第一个非空白位置**之间找，不会误判正文里的 `-`。
    fn line_list_marker(&self, line_idx: usize) -> Option<usize> {
        let line = self.rope.line(line_idx);
        let raw = line.to_string();
        let text = raw.trim_end_matches(['\n', '\r']);
        let bytes = text.as_bytes();
        let mut i = 0usize;
        // 缩进
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
            i += 1;
        }
        // 引用前缀，可以有多个
        while i < bytes.len() && bytes[i] == b'>' {
            i += 1;
            if i < bytes.len() && bytes[i] == b' ' {
                i += 1;
            }
        }
        // 列表符
        if matches!(bytes.get(i), Some(b'-' | b'+' | b'*')) {
            i += 1;
        } else {
            let n = bytes[i..].iter().take_while(|b| b.is_ascii_digit()).count();
            if n == 0 || n > 9 || !matches!(bytes.get(i + n), Some(b'.' | b')')) {
                return None;
            }
            i += n + 1;
        }
        // 列表符后面必须是空格或行尾，否则是 `---` 分隔线、`-abc` 这种
        if i < bytes.len() && !matches!(bytes[i], b' ' | b'\t') {
            return None;
        }
        // 吃掉列表符后的那一格空白
        if i < bytes.len() {
            i += 1;
        }
        // 任务框 `[ ] ` / `[x] `
        if bytes.get(i..).is_some_and(|r| {
            r.len() >= 3
                && r[0] == b'['
                && matches!(r[1], b' ' | b'x' | b'X')
                && r[2] == b']'
        }) {
            i += 3;
            // 框后的空格
            if i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
                i += 1;
            }
        }
        Some(i)
    }

    /// 删除键。
    /// 判断一个偏移落在表格的什么位置。非表格文档返回 `NotTable`。
    ///
    /// 格子边界归**左侧格子**（`start <= off <= end`）：光标停在格内容
    /// 末尾是合法状态（用户刚打完字）。
    pub fn table_delete_context(&self, offset: usize) -> TableDeleteContext {
        if self.show_all_markers {
            return TableDeleteContext::NotTable;
        }
        fn context(doc: &Document, blocks: &[Block], offset: usize) -> Option<TableDeleteContext> {
            for block in blocks {
                if matches!(block.kind, BlockKind::Table { .. }) {
                    let first_line = doc.rope.byte_to_line(block.src.start);
                    let last_line = doc.rope.byte_to_line(block.src.end.saturating_sub(1));
                    let table_start = doc.rope.line_to_byte(first_line);
                    let table_end = doc.rope.line_to_byte(last_line) + doc.rope.line(last_line).len_bytes();
                    if table_start <= offset
                        && offset <= table_end
                        && doc.rope.byte_to_line(offset) <= last_line
                    {
                        for row in &block.rows {
                            let Some(first_cell) = row.cell_src.first() else {
                                continue;
                            };
                            let line = doc.rope.byte_to_line(first_cell.start);
                            let line_start = doc.rope.line_to_byte(line);
                            let line_end = line_start + doc.rope.line(line).len_bytes();
                            if offset < line_start || offset > line_end || doc.rope.byte_to_line(offset) != line {
                                continue;
                            }
                            for cell in &row.cell_src {
                                if cell.start <= offset && offset <= cell.end {
                                    return Some(TableDeleteContext::InCell(
                                        doc.table_cell_content(cell),
                                    ));
                                }
                            }
                            return Some(TableDeleteContext::InSeparator);
                        }
                        // 分隔行不属于 rows，但同样不可删。
                        return Some(TableDeleteContext::InSeparator);
                    }
                }
                if let Some(found) = context(doc, &block.children, offset) {
                    return Some(found);
                }
            }
            None
        }
        context(self, &self.doc.blocks, offset).unwrap_or(TableDeleteContext::NotTable)
    }

    pub(crate) fn table_cell_content(&self, cell: &Range<usize>) -> Range<usize> {
        let raw = self.source_range(cell.clone());
        let leading = raw.bytes().take_while(|b| matches!(b, b' ' | b'\t')).count();
        let trailing = raw.bytes().rev().take_while(|b| matches!(b, b' ' | b'\t')).count();
        if leading + trailing >= raw.len() {
            let at = cell.start + raw.len() / 2;
            at..at
        } else {
            cell.start + leading..cell.end - trailing
        }
    }

    pub fn delete_forward(&mut self) -> bool {
        let r = self.selection.range();
        if !r.is_empty() {
            return self.delete_text(r);
        }
        if self.selection.head >= self.len() {
            return true;
        }
        let head = self.selection.head;
        let mut next = self.next_boundary(head);
        // 表格格内：删除不许越过本格边界。越过会吃掉 ` | ` 分隔符，
        // 表格行结构当场破坏 —— 用户报「中间格输入后按 Delete，
        // 光标跳到别处」（重解析后光标落到不可预料的位置）。
        match self.table_delete_context(head) {
            TableDeleteContext::InCell(cell) => {
                if head < cell.start || head >= cell.end {
                    // 内容两端及 padding 都不删；分隔符始终保留。
                    return false;
                }
                next = next.min(cell.end);
            }
            TableDeleteContext::InSeparator => return false, // 分隔符不可删
            TableDeleteContext::NotTable => {}
        }
        self.delete_text(head..next)
    }

    pub fn set_selection(&mut self, sel: Selection) {
        let sel = Selection {
            anchor: self.floor_boundary(sel.anchor),
            head: self.floor_boundary(sel.head),
        };
        if sel == self.selection {
            return;
        }
        self.selection = sel;
        self.undo.separate();
        self.rebuild_markers();
    }

    /// 设置选区，并且**不**吸附到 marker 里。
    /// 用于「已经解析好偏移」的调用方（命中测试、撤销、输入法）。
    pub fn set_selection_raw(&mut self, sel: Selection) {
        let sel = Selection {
            anchor: self.floor_boundary(sel.anchor),
            head: self.floor_boundary(sel.head),
        };
        if self.selection != sel {
            self.undo.separate();
        }
        self.selection = sel;
        self.rebuild_markers();
    }

    /// 插入前必须调：把可能落在 marker 里的偏移拉回内容边界。
    /// 不做这一步的话，在粗体开头打字会插到 `**` 中间，
    /// 结果是 `*a*b*`。
    pub fn snap_offset(&self, offset: usize) -> usize {
        match self.line_of(offset) {
            Some(l) => l.snap_out_of_gaps(offset),
            None => offset,
        }
    }

    /// 把任意字节偏移落到最近的**字符边界**（向前取整）。
    ///
    /// `ropey::byte_to_char` 对落在字符中间的字节不会 panic，它返回
    /// 「该字节所属的那个字符」的序号；再 `char_to_byte` 转回来就得到
    /// 边界。偏移可能来自命中测试或 IME，未必落在边界上，所以要过这一关。
    pub fn floor_boundary(&self, offset: usize) -> usize {
        let offset = offset.min(self.len());
        if offset == 0 {
            return 0;
        }
        self.rope.char_to_byte(self.rope.byte_to_char(offset))
    }

    /// 字节偏移 → rope 的**字符**下标。
    ///
    /// ropey 的 `remove` / `insert` 收的是字符区间与字符位置，
    /// 不是字节。踩过的坑：直接把字节区间喂给 `remove` 会 panic。
    pub(crate) fn char_of(&self, byte: usize) -> usize {
        self.rope.byte_to_char(byte.min(self.len()))
    }

    fn prev_boundary(&self, offset: usize) -> usize {
        self.previous_grapheme(offset)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.next_grapheme(offset)
    }
}
