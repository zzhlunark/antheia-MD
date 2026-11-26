//! 块构造器：消费 pulldown_cmark 事件流，建出顶层块与行内片段，并做目录 / 高亮 / 空行补全的后处理。

use super::*;

mod events;
mod tags;

/// 块构造器。
///
/// 结构化走一遍 `pulldown_cmark` 的事件流。不用递归下降手写 Markdown 解析 ——
/// 上游已经处理了 CommonMark 的全部边界情况（嵌套引用里的代码块、
/// 列表里的 HTML 块……），自己写一遍只会引入 bug。
pub(crate) struct Builder<'a> {
    src: &'a str,
    doc: Doc,
    /// 当前正在填充的块
    cur: Vec<Block>,
    /// 行内样式的栈：`[` 链接、`**` 粗体…
    style_stack: Vec<InlineStyle>,
    /// 代码块 / 数学块的原始文本
    literal: String,
    literal_truncated: bool,
    in_literal: bool,
    /// 当前段落里累积的块级公式源码（升级成 MathBlock 时用）
    display_math: String,
    /// 段落里是否混进了公式之外的东西 —— 混了就不升级
    in_paragraph_extra: bool,
    /// 围栏信息
    fence: char,
    fence_len: usize,
    fence_lang: Option<String>,
    /// 表格：当前行已收完的单元格
    row: Vec<Vec<InlineSpan>>,
    row_src: Vec<Range<usize>>,
    /// 正在攒的那个单元格。表格解析期间 `cur` 上没有块，
    /// 所以行内片段必须先进这里 —— 之前直接 push 到 cur.last() 会被丢掉。
    cell: Vec<InlineSpan>,
    cell_start: usize,
    in_cell: bool,
    in_table: bool,
    table_align: Vec<Align>,
    /// 当前正在收的这一行是不是表头行
    table_header: bool,
    /// 整张表有没有表头 —— 与上面那个是两件事，不能共用一个 flag，
    /// 否则表头行收完把 flag 清掉之后，BlockKind 里也会跟着变成 false。
    table_has_header: bool,
    pending_rows: Vec<TableRow>,
    /// 列表栈：`Some(n)` 为有序（n 是起始编号），`None` 为无序
    list_stack: Vec<Option<u64>>,
}

impl<'a> Builder<'a> {
    pub(crate) fn new(src: &'a str) -> Self {
        Self {
            src,
            doc: Doc::default(),
            cur: Vec::new(),
            style_stack: Vec::new(),
            literal: String::new(),
            literal_truncated: false,
            in_literal: false,
            display_math: String::new(),
            in_paragraph_extra: false,
            fence: '`',
            fence_len: 0,
            fence_lang: None,
            row: Vec::new(),
            row_src: Vec::new(),
            cell: Vec::new(),
            cell_start: 0,
            in_cell: false,
            in_table: false,
            table_align: Vec::new(),
            table_header: false,
            table_has_header: false,
            pending_rows: Vec::new(),
            list_stack: Vec::new(),
        }
    }

    fn style(&self) -> InlineStyle {
        self.style_stack
            .iter()
            .copied()
            .fold(InlineStyle::NONE, |a, s| a.union(s))
    }

    /// 记录一段行内文本。`range` 是它在源码里的位置。
    fn push_inline(&mut self, range: Range<usize>) {
        // 纯空白片段不生成 span：它们不承载样式，只会稀释片段数量。
        let text = &self.src[range.start.min(self.src.len())..range.end.min(self.src.len())];
        if text.trim().is_empty() {
            return;
        }
        // 任何非公式内容都阻止整段升级成数学块，包括公式之前的正文。
        self.in_paragraph_extra = true;
        let style = self.style();
        // 与上一段样式相同就合并（中文段落不合并会有几百段）
        if let Some(last) = self.cur.last_mut()
            && last.inlines.last().map(|s| s.style) == Some(style)
            && last.inlines.last().map(|s| s.src.end) == Some(range.start)
        {
            last.inlines.last_mut().unwrap().src.end = range.end;
            return;
        }
        if self.in_cell {
            // 合并相邻同样式片段（表格单元格里的中文正文同理）
            if let Some(last) = self.cell.last_mut()
                && last.style == style
                && last.src.end == range.start
            {
                last.src.end = range.end;
            } else {
                self.cell.push(InlineSpan { src: range, style });
            }
            return;
        }
        if let Some(last) = self.cur.last_mut() {
            last.inlines.push(InlineSpan { src: range, style });
        }
    }

    fn open(&mut self, start: usize, kind: BlockKind) {
        self.cur.push(Block::new(start..start, kind));
    }

    /// 关闭当前块，把它的 `src.end` 补上。
    fn close(&mut self, end: usize) {
        let Some(mut b) = self.cur.pop() else { return };
        if b.src.end < end {
            b.src.end = end;
        }
        // 内容哈希在 src 区间定稿之后算（TagEnd 处算的是开区间，
        // 少了收尾围栏 —— 测试当场抓住过这个时序）。
        if let BlockKind::CodeBlock { chash, .. } = &mut b.kind {
            *chash = content_hash(self.src[b.src.start..b.src.end].as_bytes());
        }
        match self.cur.last_mut() {
            // 容器块（引用 / 列表项 / 脚注定义）吞掉子块。
            //
            // 脚注定义必须是容器：它的正文是一个子 Paragraph。若不是容器，
            // 正文会被平铺到顶层 `doc.blocks`，于是「这一行属于哪条脚注」
            // 就丢了 —— 而脚注行首的 `[^1]: ` 需要按这个归属决定显隐。
            Some(parent)
                if matches!(
                    parent.kind,
                    BlockKind::Quote | BlockKind::ListItem { .. } | BlockKind::Footnote { .. }
                ) =>
            {
                parent.children.push(b)
            }
            _ => self.doc.blocks.push(b),
        }
    }

    /// 向上冒泡关闭到最外层（用于 End(Paragraph) 这类没有专属容器的标签）。
    fn close_to_top(&mut self, end: usize) {
        while !self.cur.is_empty() {
            let is_container = matches!(
                self.cur.last().unwrap().kind,
                BlockKind::Quote | BlockKind::ListItem { .. } | BlockKind::Footnote { .. }
            );
            self.close(end);
            if !is_container {
                break;
            }
        }
    }

    pub(crate) fn run<I>(mut self, parser: I) -> Doc
    where
        I: Iterator<Item = (Event<'a>, Range<usize>)>,
    {
        for (event, range) in parser {
            self.handle(event, range);
        }
        let end = self.src.len();
        self.close_to_top(end);
        self.fill_gaps();
        self.apply_highlights();
        self.mark_toc();
        self.doc
    }

    /// 把内容是 `[toc]` 的段落改标成 [`BlockKind::Toc`]。
    ///
    /// 放在最后做后处理，而不是在 `Tag::Paragraph` 里判：pulldown 给
    /// `start` 事件时还没有段落文字，判不了「整段只有一个 `[toc]`」。
    fn mark_toc(&mut self) {
        let src = self.src;
        fn walk(b: &mut Block, src: &str) {
            if matches!(b.kind, BlockKind::Paragraph) {
                let text = src.get(b.src.clone()).unwrap_or("");
                if is_toc_line(text) {
                    b.kind = BlockKind::Toc;
                    // 目录块的文字由渲染方实时算出，不留行内片段 ——
                    // 留着会让 `[toc]` 五个字符被当成正文画出来。
                    b.inlines.clear();
                }
            }
            for c in &mut b.children {
                walk(c, src);
            }
        }
        let mut blocks = std::mem::take(&mut self.doc.blocks);
        for b in &mut blocks {
            walk(b, src);
        }
        self.doc.blocks = blocks;
    }

    /// 给 `==文字==` 打上高亮标。放在 Builder 里做后处理
    ///
    /// pulldown-cmark 0.13 **不解析 `==高亮==`** —— 它不是 CommonMark / GFM
    /// 的语法，Typora 和 Obsidian 都是自己实现的。这里也不能靠加一个
    /// `Options` 开关解决。
    ///
    /// 后处理的做法：扫每个块的行内片段，遇到 `==...==` 就把**中间那一段**
    /// 的 `style.highlight` 置真，并把定界符从可见范围里剔出去。
    ///
    /// ## 为什么不做成「独立块」
    ///
    /// `==` 是**行内**语法，可以嵌在任何行内上下文里（粗体内部、链接文字、
    /// 表格单元格）。做成块就得处理块在行内的问题，那是把简单事情复杂化。
    fn apply_highlights(&mut self) {
        let src = self.src;
        // 递归进子块。块的 `inlines` 是扁平的（不含子块），所以要逐层走。
        fn walk(b: &mut Block, src: &str) {
            if !b.inlines.is_empty() {
                let spans = std::mem::take(&mut b.inlines);
                b.inlines = mark_highlights(&spans, src);
            }
            for c in &mut b.children {
                walk(c, src);
            }
            for row in &mut b.rows {
                for cell in &mut row.cells {
                    let spans = std::mem::take(cell);
                    *cell = mark_highlights(&spans, src);
                }
            }
        }
        for b in &mut self.doc.blocks {
            walk(b, src);
        }
    }

    /// 判断代码块在源码里是否被正确闭合。
    ///
    /// 规则：块的最后一行去掉首尾空白后，必须是「至少 `fence_len` 个围栏字符」
    /// 且整行只有围栏字符（CommonMark 允许闭合围栏后跟空白）。
    fn detect_fence_closed(&self, start: usize, end: usize) -> bool {
        if self.fence_len == 0 {
            return true; // 缩进代码块
        }
        let text = self.src.get(start..end).unwrap_or("");
        let Some(last) = text.lines().last() else {
            return false;
        };
        let t = last.trim();
        let n = t.chars().take_while(|c| *c == self.fence).count();
        n >= self.fence_len && t.chars().all(|c| c == self.fence)
    }

    /// 补上事件流没覆盖到的源码区域。
    ///
    /// **这一段是防丢数据的，不是锦上添花。** pulldown-cmark 对空行不产生任何
    /// 事件，而用户敲出来的每一个空行都必须留在文档里 —— 否则一保存就丢。
    /// 所以凡是块与块之间的空隙，一律补成块：纯空白补 `Blank`，含非空白
    /// 补 `Paragraph`（后者意味着有内容被解析器漏掉了，宁可显示出来也不能
    /// 在保存时悄悄删掉）。
    fn fill_gaps(&mut self) {
        let mut gaps: Vec<Range<usize>> = Vec::new();
        let mut cursor = 0usize;
        for b in &self.doc.blocks {
            if b.src.start > cursor {
                gaps.push(cursor..b.src.start);
            }
            cursor = cursor.max(b.src.end);
        }
        if cursor < self.src.len() {
            gaps.push(cursor..self.src.len());
        }
        for gap in gaps {
            let text = &self.src[gap.clone()];
            if text.trim().is_empty() {
                self.doc.blocks.push(Block::new(gap, BlockKind::Blank));
            } else {
                // 解析器漏掉的内容。降级成普通段落渲染，宁可丑不可丢。
                let mut b = Block::new(gap.clone(), BlockKind::Paragraph);
                b.literal = text.to_string();
                self.doc.blocks.push(b);
            }
        }
        self.doc.blocks.sort_by_key(|b| b.src.start);
    }
}
