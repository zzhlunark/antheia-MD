//! 只读查询：源码 / 选区 / 行几何读取、可见区间、大纲与脚注跳转。

use super::*;

impl Document {
    // ── 读 ──────────────────────────────────────────────

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// 读取与 AST 对应的源码。大文档在调用期间从 Rope 生成临时连续快照；
    /// 小文档则直接借用常驻快照。
    pub fn source(&self) -> Cow<'_, str> {
        match &self.last_text {
            Some(source) => Cow::Borrowed(source),
            None => Cow::Owned(self.rope.to_string()),
        }
    }

    /// 读取源码的一个区间。大文档优先走 Rope 的局部切片，避免为了渲染
    /// 一个代码块、图片或提示标题而复制整篇文档。
    pub fn source_range(&self, range: Range<usize>) -> Cow<'_, str> {
        if let Some(source) = &self.last_text {
            return Cow::Borrowed(source.get(range).unwrap_or_default());
        }
        Cow::Owned(self.rope.byte_slice(range).to_string())
    }

    pub fn break_undo_group(&mut self) {
        self.undo.separate();
    }

    pub fn begin_undo_group(&mut self) {
        self.undo.begin_group();
    }
    pub fn end_undo_group(&mut self) {
        self.undo.end_group();
    }

    pub fn cancel_undo_group(&mut self) {
        if let Some(ops) = self.undo.group.take()
            && !ops.is_empty()
        {
            self.apply_op(&UndoOp::Batch(ops), false);
            self.undo.separate();
        }
    }

    /// 借用 rope，不复制。给排版/绘制用。
    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn len(&self) -> usize {
        self.rope.len_bytes()
    }
    pub fn is_empty(&self) -> bool {
        self.rope.len_chars() == 0
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn selection(&self) -> Selection {
        self.selection
    }
    pub fn layout(&self) -> &Layout {
        &self.layout
    }
    pub fn block_doc(&self) -> &Doc {
        &self.doc
    }
    /// F-10：解析路径计数器（诊断用）。
    pub fn parse_diag(&self) -> ParseDiag {
        self.parse_diag
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }
    pub fn can_undo(&self) -> bool {
        self.undo.can_undo()
    }
    pub fn can_redo(&self) -> bool {
        self.undo.can_redo()
    }

    pub fn slice(&self, r: Range<usize>) -> String {
        if r.start >= r.end || r.end > self.len() {
            return String::new();
        }
        self.rope.byte_slice(r.start..r.end).to_string()
    }

    /// 光标所在行覆盖的顶层块。`None` 表示空行、文档为空或阅读模式。
    ///
    /// **不能用 `block_at(self.selection.head)`**：那条接口为 Enter 编辑
    /// 语义有意把块尾归给前一块。若直接拿来画，按回车落到块后的空行时，
    /// 前一块仍是「激活」状态 —— 公式/引用源码会留在新行，引用底色和
    /// 光标也会错位。这里改按光标物理行起点精确找块，编辑语义仍由
    /// `block_at` 独立负责。
    ///
    /// **阅读模式恒返回 `None`** —— 阅读模式下一行标记都不该露出来，
    /// 而「没有激活块」正好就是全部隐藏。复用这条既有的通路，
    /// 比给排版层再加一个模式切换简单得多。
    pub fn active_block(&self) -> Option<usize> {
        if self.read_only {
            return None;
        }
        let line = self.line_range(self.reveal_at());
        self.doc.block_covering(line.start)
    }

    /// 露标记判据用的位置：**没有选区**用 head；**有选区**用锚点。
    ///
    /// 拖选时 head 一路扫过文档 —— 标记要是跟着 head 走，扫过的每一行
    /// 都会当场变源码、重新折行，内容跳来跳去（用户报「选中跳来跳去」，
    /// 要 Typora 那种舒服的选中）。Typora 的做法：选区期间源码停在
    /// **按下那一刻**的行（锚点），被扫过的其他行保持渲染态，丝滑不跳。
    ///
    /// 选区塌缩（单击/方向键）后 anchor == head，自动回到 head 判据。
    fn reveal_at(&self) -> usize {
        let at = if self.selection.anchor == self.selection.head {
            self.selection.head
        } else {
            self.selection.anchor
        };
        at.min(self.len())
    }

    /// 光标所在**行**的源码字节区间。`None` 表示该按块判断（阅读模式）。
    ///
    /// 为什么需要它：`active_block` 只到「块」这一级。一个多行的引用块、
    /// 代码块、表格或软换行段落是**一个**块，只用块做判据就会整块一起亮。
    /// Obsidian 与 Typora 都只亮光标那一行 —— 这才是「丝滑」的来源。
    ///
    /// 阅读模式返回 `None`：那里一行标记都不显示，按块判断正好也就是全隐藏。
    ///
    /// 复用了既有的 `line_range`（它已经正确处理了「最后一行没有尾换行」
    /// 与 CRLF）—— 另写一份重复的边界算术是找 bug。
    pub fn caret_line(&self) -> Option<antheia_layout::CaretLine> {
        if self.read_only {
            return None;
        }
        let at = self.reveal_at();
        let r = self.line_range(at);
        Some(antheia_layout::CaretLine {
            start: r.start,
            end: r.end,
            caret: at,
        })
    }

    /// 切换阅读模式。
    pub fn set_read_only(&mut self, on: bool) {
        if self.read_only == on {
            return;
        }
        self.read_only = on;
        // 激活块与「光标行」都变了，标记可见性要重算。
        // **两个字段必须一起清** —— 只清 `last_active` 的话，
        // `rebuild` 之后 `last_caret_line` 是过期值，下一次
        // `rebuild_markers` 会误判成「没变」而提前返回。
        self.last_active = None;
        self.last_caret_line = None;
        self.rebuild();
    }

    /// 该字节偏移所在的排版行**下标**。
    ///
    /// 跳转（大纲、光标跟随）要的是下标：光标可能落在任何一行，
    /// 而「当前画出来的行」只包含视口内那几十行 —— 用后者算跳转
    /// 会导致跳到视口外的目标时**什么都不发生**。
    pub fn line_index_of(&self, offset: usize) -> Option<usize> {
        self.layout.line_at(offset)
    }

    /// 该字节偏移所在的排版行。
    pub fn line_of(&self, offset: usize) -> Option<&LinePlan> {
        self.layout
            .line_at(offset)
            .and_then(|i| self.layout.lines.get(i))
    }

    /// 全部行的总高度（含块之间的额外留白）。
    pub fn total_height(&self) -> f32 {
        let n = self.line_y.len();
        if n == 0 {
            return 0.0;
        }
        self.line_y[n - 1] + self.height_at(n - 1)
    }

    /// 某逻辑行的 y 偏移（相对内容顶，不含视口内边距）。
    pub fn y_of_line(&self, index: usize) -> f32 {
        self.line_y.get(index).copied().unwrap_or(0.0)
    }

    /// 某逻辑行的高度。
    /// 某逻辑行的**实际**高度（含折行后的多个视觉行）。
    ///
    /// 这里必须是真实高度而不是单行行高：绘制时一行要占
    /// `视觉行数 × 行高`，几何要是按单行算，折行的段落就会盖住后面的行。
    pub fn line_height_of(&self, index: usize) -> f32 {
        self.height_at(index)
    }

    /// 当前有多少行带着「实测行高」覆盖（`measured_heights` 里的行数）。
    ///
    /// 这个数字不只是诊断，它**决定每条按键走哪条路**：
    /// 非零 → `rebuild` 要给每个单元建一份 `old_spans` 映射
    /// （20000 行约 1.2ms，比排版本身贵一个数量级）。
    ///
    /// 所以它应当**恒为 0 或很小**：只有真被行内公式/图片撑高的那几行
    /// 才该出现在里面。折行**不算** —— 折行是排版自己就知道的事，
    /// 不需要实测来盖。回归护栏见
    /// `wrap_height_tests::a_wrapped_line_is_not_a_measured_height`
    /// 与 `antheia_app::perf_guard_smoke`。
    /// 块间距的当前值（测试用）。
    #[doc(hidden)]
    pub fn block_gap_for_test(&self) -> f32 {
        self.block_gap
    }

    /// 块数（测试用）。
    #[doc(hidden)]
    pub fn block_count(&self) -> usize {
        self.doc.blocks.len()
    }

    pub fn measured_height_lines(&self) -> usize {
        self.measured_heights.values().map(|h| h.len()).sum()
    }

    /// 全部行的折行数之和。诊断用：这个值在一帧之间跳变，就说明
    /// 折行数被错误地作废或平移了（表现为整屏内容跳一下）。
    /// 撤销栈深度（调试用）：角标上它是「这版改动有多少步可回退」。
    pub fn undo_depth(&self) -> usize {
        self.undo.done.len()
    }

    /// 测试专用：丢弃全文快照，强制后续编辑走**轻量凭证**路径
    /// （PERF-03）。生产里这只发生在 >8MiB 的文档上；测试用小文档
    /// 走同一条代码路径，免得为测试构造 8MiB 字符串。
    #[cfg(test)]
    pub(crate) fn test_disable_snapshot(&mut self) {
        self.last_text = None;
        // 丢快照的瞬间，凭证里还缺「旧文档是否含引用定义」—— 补上
        self.prev_had_refdef = self.source().contains("]:");
    }

    pub fn visual_lines_total(&self) -> usize {
        self.line_visual.iter().sum()
    }

    /// 折行数向量与行数是否对得上。诊断用：对不上说明 `shift_wrap_counts`
    /// 或 `reindex` 漏了一次长度同步。
    pub fn wrap_state_consistent(&self) -> bool {
        self.line_visual.len() == self.layout.lines.len()
    }

    /// 第 `index` 行**单个视觉行**的高度（不含折行叠加）。
    ///
    /// 读**基线**高度（`line_base_h`），不是 `line_h` —— 后者会被
    /// 折行 / 媒体的实测高度覆盖。`RowBox.line_height` 与滚动跟随
    /// 都拿它当「一个视觉行有多高」用；被覆盖后字形会按几倍行距散开
    /// （表格拉窄后特别高的元凶）。
    pub fn single_line_height_of(&self, index: usize) -> f32 {
        self.line_base_h.get(index).copied().unwrap_or(0.0)
    }

    /// 第 `index` 行的顶部在**文档坐标系**里的 y（与滚动无关）。
    ///
    /// 行过渡动画要用它算「这一行挪了多少」。用文档坐标而不是窗口坐标，
    /// 是因为滚动本身也会改窗口坐标 —— 那会让「滚动」被误认成「行位移」，
    /// 于是滚动时整屏文字都在做动画。
    pub fn line_top_of(&self, index: usize) -> f32 {
        self.line_y.get(index).copied().unwrap_or(0.0)
    }

    /// 逻辑行数。
    pub fn line_count(&self) -> usize {
        self.line_y.len()
    }

    /// 某逻辑行所属的顶层块。
    pub fn block_of_line(&self, index: usize) -> Option<usize> {
        match self.line_block.get(index).copied() {
            // 0xFFFF_FFFF = 不属于任何块（段落之间的空行、文末空行）
            Some(NO_BLOCK) | None => None,
            Some(b) => Some(b as usize),
        }
    }

    /// 块之间的额外间距。
    pub fn block_gap(&self) -> f32 {
        self.block_gap
    }

    /// 找到与 `[top, top + height)` 相交的逻辑行区间。
    ///
    /// 二分 + 前缀和，O(log n)。之前是线性扫描，而且间距算法与
    /// `y_of_line` 不一致（那正是光标错位的原因之一）。
    ///
    /// 滚动位置超过文档底部时，**钳到最后一行**（而不是返回空）——
    /// 否则一滚过头整个视口就空了，看着像程序崩了。
    pub fn visible_range(&self, top: f32, height: f32, overscan_lines: usize) -> Range<usize> {
        let n = self.line_y.len();
        if n == 0 {
            return 0..0;
        }
        if top >= self.total_height() {
            let start = n.saturating_sub(1 + overscan_lines);
            return start..n;
        }
        // 第一个满足 line_y[i] + line_h[i] >= top 的 i
        let start = match self
            .line_y
            .binary_search_by(|y| y.partial_cmp(&top).unwrap_or(std::cmp::Ordering::Equal))
        {
            Ok(i) => i,
            Err(i) => i.min(n - 1),
        };
        // 第一个满足 line_y[i] > bottom 的 i
        let bottom = top + height;
        let end = match self
            .line_y
            .binary_search_by(|y| y.partial_cmp(&bottom).unwrap_or(std::cmp::Ordering::Equal))
        {
            Ok(i) => i + 1,
            Err(i) => i,
        };
        let end = end.max(start + 1).min(n);
        start.saturating_sub(overscan_lines)..(end + overscan_lines).min(n)
    }
}

impl Document {
    /// 大纲：所有标题，文档顺序。
    ///
    /// ## 为什么只扫**块**不扫行
    ///
    /// 早先的写法 `for line in &self.layout.lines`：20000 行文档上
    /// 每次按键都白跑一遍 2 万个 `LinePlan`，而且每命中一个标题还要
    /// `byte_slice(...).to_string()` 分配一次。用户实测
    /// （ANTHEIA_TRACE）打开侧栏时 `outline` 一项 341~694µs ——
    /// 全文档只有几十个标题，那 99% 的迭代都是空转。
    ///
    /// 标题是**块级**的，`self.doc.blocks` 才是它的自然容器：
    /// 遍历块表和遍历行表给出同一个集合（标题行不可能有多个），
    /// 但块数通常比行数少一个量级。
    ///
    /// 标题文字仍然取**源码**并剥掉 `#`，不是取排版后的 `line.text` ——
    /// `text` 里的 marker 取决于光标在不在这个块，那样大纲会随光标
    /// 移动而变来变去。
    /// 脚注跳转（BACKLOG 对标 Typora）：`at` 落在正文 `[^id]` 引用上 →
    /// 返回同名定义块的源码起点；落在**定义块里** → 返回正文第一个该
    /// id 引用的起点（双向）；都不在 → `None`。点击入口只管跳。
    pub fn footnote_jump_target(&self, at: usize) -> Option<usize> {
        // 定义块 → 正文第一个引用（不属于任何 Footnote 块的匹配）
        for b in &self.doc.blocks {
            if let BlockKind::Footnote { id } = &b.kind
                && b.src.start <= at
                && at < b.src.end
            {
                let needle = format!("[^{id}]");
                let src: String = self.source().into_owned();
                let mut from = 0usize;
                while let Some(pos) = src[from..].find(&needle) {
                    let hit = from + pos;
                    let inside_def = self.doc.blocks.iter().any(|d| {
                        matches!(&d.kind, BlockKind::Footnote { id: fid } if fid == id)
                            && d.src.start <= hit
                            && hit < d.src.end
                    });
                    if !inside_def {
                        return Some(hit);
                    }
                    from = hit + needle.len();
                }
                return None;
            }
        }
        // 正文引用 → 定义块起点
        let line = self.line_range(at);
        let text = self.source_range(line.clone());
        let base = at - line.start;
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while i + 1 < bytes.len() {
            if bytes[i] == b'[' && bytes[i + 1] == b'^' {
                let Some(close_rel) = text[i + 2..].find(']') else { break };
                let end = i + 2 + close_rel;
                if base >= i && base <= end + 1 {
                    let id = &text[i + 2..end];
                    for b in &self.doc.blocks {
                        if let BlockKind::Footnote { id: fid } = &b.kind
                            && fid == id
                        {
                            return Some(b.src.start);
                        }
                    }
                }
                i = end + 1;
            } else {
                i += 1;
            }
        }
        None
    }

    pub fn outline(&self) -> Vec<OutlineItem> {
        let mut out = Vec::new();
        for block in &self.doc.blocks {
            let antheia_markdown::BlockKind::Heading { level } = block.kind else {
                continue;
            };
            let raw = self.rope.byte_slice(block.src.clone()).to_string();
            let title = raw.trim_start().trim_start_matches('#').trim();
            if title.is_empty() {
                continue;
            }
            out.push(OutlineItem {
                level,
                title: title.to_string(),
                offset: block.src.start,
            });
        }
        out
    }

    /// 排版代数。每次 `rebuild` 递增，仅在重排时变化；
    /// 只改光标位置（`rebuild_markers`）不会让它变。
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn last_source_edit(&self) -> Option<antheia_markdown::Edit> {
        self.last_source_edit
    }

    pub fn params(&self) -> LayoutParams {
        self.params
    }
}
