//! 容器标签：块与行内样式的开始 / 结束处理。

use super::*;

impl<'a> Builder<'a> {
    pub(crate) fn start(&mut self, tag: Tag<'a>, range: Range<usize>) {
        match tag {
            Tag::Paragraph => {
                // **每个段落开始时重置「本段含非公式内容」旗标。**
                //
                // 踩过的坑（`$$` 公式在特定文档里不出块）：这个旗标只在
                // `TagEnd::Paragraph` 里清，而标题、列表项、代码块、mermaid
                // 的结束**都不走那个分支**。于是：
                //
                //   `# 标题`（有行内文本 → 旗标置 true，Heading 结束不清）
                //   → `$$...$$` 段落开始 → 旗标还是 true → 拒绝升级成
                //   MathBlock → 公式显示成源码。
                //
                // 症状是「有时能显示有时不能」，取决于公式前一个块是不是
                // 段落 —— 那种最难排查的组合。在段首重置是唯一可靠的位置：
                // 旗标的语义就是「**本段**含非公式内容」，段首天然该是 false。
                self.in_paragraph_extra = false;
                self.open(range.start, BlockKind::Paragraph);
            }
            Tag::Heading { level, .. } => {
                let level = heading_level(level);
                self.open(range.start, BlockKind::Heading { level });
            }
            Tag::BlockQuote(kind) => {
                self.open(range.start, BlockKind::Quote);
                // pulldown 的 `scan_blockquote_tag` 要求标记**独占一行**
                // （`]` 后面只许空白 + 行尾），于是两种真实世界常见的写法
                // 它都不认：同行自定义标题（`> [!WARNING] 标题`）与 Obsidian
                // 的折叠标志（`> [!NOTE]-`）。这里从**源码第一行**补认 ——
                // 剥掉 `>` 与空格后必须以 `[!X]` 开头，大小写不敏感，
                // `-` 必须紧贴闭合 `]`。pulldown 认出的 kind 优先，
                // 折叠标志只可能来自源码检测。
                let detected = self.detect_callout_head(range.start);
                let (callout, fold) = match kind {
                    Some(k) => (Some(k.into()), detected.is_some_and(|(_, f)| f)),
                    None => match detected {
                        Some((k, f)) => (Some(k), f),
                        None => (None, false),
                    },
                };
                let cur = self.cur.last_mut().unwrap();
                cur.callout = callout;
                cur.callout_fold = fold;
            }
            Tag::CodeBlock(kind) => {
                // 围栏字符与长度必须从**源码**读，不能从 `info` 串读。
                // pulldown-cmark 给的 `Fenced(info)` 里 `info` 是语言名
                // （"rust" / "js"），**不含围栏本身**。
                // 踩过的坑：把 info 的首字符当围栏，于是 ```rust 被认成 'r'、
                // ~~~js 被认成 'j'，围栏闭合判断全错。
                let line = self.src[range.start.min(self.src.len())..]
                    .lines()
                    .next()
                    .unwrap_or("");
                let trimmed = line.trim_start();
                let (fence, fence_len, lang) = match kind {
                    CodeBlockKind::Fenced(info) => {
                        let f = trimmed
                            .chars()
                            .next()
                            .filter(|c| *c == '`' || *c == '~')
                            .unwrap_or('`');
                        let n = trimmed.chars().take_while(|c| *c == f).count();
                        (f, n, normalize_lang(&info))
                    }
                    // 缩进代码块没有围栏，闭合性恒为真
                    CodeBlockKind::Indented => (' ', 0, None),
                };
                self.fence = fence;
                self.fence_len = fence_len;
                self.fence_lang = lang.clone();
                self.literal.clear();
                self.literal_truncated = false;
                self.in_literal = true;
                let is_mermaid = fence_len > 0
                    && lang
                        .as_deref()
                        .map(|l| l.eq_ignore_ascii_case("mermaid"))
                        .unwrap_or(false);
                let kind = if is_mermaid {
                    BlockKind::Mermaid
                } else {
                    BlockKind::CodeBlock {
                        lang,
                        fence: fence,
                        fence_len,
                        closed: false,
                        chash: 0,
                    }
                };
                self.open(range.start, kind);
            }
            Tag::List(start) => {
                // Some(n) = 有序，None = 无序。之前硬编码 ordered:false，
                // 导致有序列表的编号没被抽走，屏幕上会露出 "1. 第一"。
                self.list_stack.push(start);
            }
            Tag::Item => {
                // 只数**列表**层级。引用不能算进来：引用的缩进由布局层
                // 按祖先结构单独算，若混进 depth 就会在 `> - x` 上重复缩进。
                let depth = self
                    .cur
                    .iter()
                    .filter(|b| matches!(b.kind, BlockKind::ListItem { .. }))
                    .count() as u8;
                let ordered = self.list_stack.last().is_some_and(|s| s.is_some());
                self.open(
                    range.start,
                    BlockKind::ListItem {
                        depth,
                        ordered,
                        marker: String::new(),
                        checked: None,
                    },
                );
            }
            Tag::Emphasis => self.style_stack.push(InlineStyle::italic()),
            Tag::Superscript => self.style_stack.push(InlineStyle::sup()),
            Tag::Subscript => self.style_stack.push(InlineStyle::sub()),
            Tag::Strong => self.style_stack.push(InlineStyle::bold()),
            Tag::Strikethrough => self.style_stack.push(InlineStyle::strike()),
            Tag::Link { .. } => self.style_stack.push(InlineStyle {
                link: true,
                ..InlineStyle::NONE
            }),
            Tag::Image { .. } => self.style_stack.push(InlineStyle {
                link: true,
                ..InlineStyle::NONE
            }),
            Tag::Table(aligns) => {
                self.in_table = true;
                // 列对齐信息只在 Start(Table) 上给一次，必须在这里抓住。
                self.table_align = aligns
                    .iter()
                    .map(|a| match a {
                        pulldown_cmark::Alignment::None => Align::None,
                        pulldown_cmark::Alignment::Left => Align::Left,
                        pulldown_cmark::Alignment::Center => Align::Center,
                        pulldown_cmark::Alignment::Right => Align::Right,
                    })
                    .collect();
                self.table_header = false;
            }
            Tag::TableHead => {
                self.table_header = true;
                self.table_has_header = true;
            }
            Tag::TableRow => {
                self.row.clear();
                self.row_src.clear();
            }
            Tag::TableCell => {
                self.cell.clear();
                self.cell_start = range.start;
                self.in_cell = true;
            }
            // 以下标签在本项目里当普通内容处理，只保持结构平衡。
            Tag::HtmlBlock => self.open(range.start, BlockKind::Html),
            Tag::FootnoteDefinition(label) => {
                // 脚注定义开一个块。它内部仍会有 Paragraph 等子块 ——
                // `open` 的语义就是把当前容器与之互换，所以这里可以
                // 直接复用，不需要特殊处理子结构。
                let id = label.to_string();
                self.open(range.start, BlockKind::Footnote { id });
            }
            Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::MetadataBlock(_) => {}
        }
    }

    pub(crate) fn end(&mut self, tag: TagEnd, range: Range<usize>) {
        match tag {
            TagEnd::Paragraph => {
                // 整段都是块级公式 → 升级成 MathBlock。
                // 否则 pulldown 会把它当普通段落，`$$` 会原样显示出来。
                if !self.display_math.is_empty()
                    && !self.in_paragraph_extra
                    && let Some(b) = self
                        .cur
                        .iter_mut()
                        .rev()
                        .find(|b| matches!(b.kind, BlockKind::Paragraph))
                {
                    b.kind = BlockKind::MathBlock;
                    b.literal = std::mem::take(&mut self.display_math);
                    b.inlines.clear();
                }
                self.display_math.clear();
                self.in_paragraph_extra = false;
                self.close_to_top(range.end);
            }
            TagEnd::Heading(_) => {
                self.close(range.end);
            }
            TagEnd::BlockQuote(_) => self.close(range.end),
            TagEnd::CodeBlock => {
                self.in_literal = false;
                let literal = std::mem::take(&mut self.literal);
                // 借用顺序：先只读地算闭合性（它要读 self.src 与块起点），
                // 再拿可变借用写回。写反了就是 E0502。
                let closed = self
                    .cur
                    .last()
                    .map(|b| self.detect_fence_closed(b.src.start, range.end))
                    .unwrap_or(true);
                if let Some(b) = self.cur.last_mut() {
                    // 普通代码块的渲染和语法高亮都按 b.src 回读源码；Mermaid
                    // 仍需 literal 交给图表渲染，小代码块保留旧 API 行为。
                    let is_mermaid = matches!(b.kind, BlockKind::Mermaid);
                    let limit = if is_mermaid {
                        MAX_MERMAID_LITERAL_BYTES
                    } else {
                        MAX_CODE_LITERAL_BYTES
                    };
                    if !self.literal_truncated && literal.len() <= limit
                    {
                        b.literal = literal;
                    }
                    if let BlockKind::CodeBlock { closed: c, .. } = &mut b.kind {
                        *c = closed;
                    }
                }
                self.close(range.end);
            }
            TagEnd::List(_) => {
                self.list_stack.pop();
            }
            TagEnd::Item => {
                // 把开头那个列表标记（`-` / `1.` / `- [ ]`）记下来，
                // 渲染时要靠它画出 bullet 圆点或数字。
                if let Some(b) = self.cur.last_mut()
                    && let BlockKind::ListItem { marker, .. } = &mut b.kind
                {
                    if let Some(first) = self.src[b.src.start..].lines().next() {
                        // 标记由「项目符号 + 可选编号 + 可选任务框 + 空格」组成。
                        // 逐字符判定太啰嗦，实践中更稳的做法是：
                        // 取行首连续属于「标记字符集」的前缀。
                        // 踩过的坑：字符集写成 "-+. " 时，"3. 第三" 的首字符
                        // '3' 不在里面，end 变成 0，标记整个丢了。
                        const MARKER_CHARS: &str = "-*+0123456789.)]xX \t";
                        let t = first.trim_start();
                        let end = t
                            .find(|c: char| !MARKER_CHARS.contains(c))
                            .unwrap_or(t.len());
                        // 标记里**保留**标记后的那个空格：`- ` 与 `-` 的区别在于
                        // 前者吃掉空格后仍是零宽，后者若也吃掉空格，
                        // `-项目` 就会连「-」和内容之间的分隔一起吞掉。
                        // 只有当标记后没有空格时才不补。
                        let mut m = t[..end].to_string();
                        if m.is_empty() {
                            m.push(' ');
                        }
                        *marker = m;
                    }
                }
                self.close(range.end);
            }
            TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Link
            | TagEnd::Image => {
                self.style_stack.pop();
            }
            TagEnd::TableCell => {
                // 单元格结束 → 收进当前行。
                // 表格解析期间 cur 上没有块，所以行内片段先进 self.cell；
                // 这里必须真的收走，否则整个单元格的内容会被丢掉。
                let start = self.cell_start;
                self.row.push(std::mem::take(&mut self.cell));
                self.row_src.push(start..range.end.max(start));
                self.in_cell = false;
            }
            TagEnd::TableHead | TagEnd::TableRow => {
                // 一行结束 → 收成一个 TableRow。必须在 TagEnd::Table 之前，
                // 否则表格块还没建出来，行会丢（上一版正是这个顺序错的）。
                if self.in_table {
                    let cells = std::mem::take(&mut self.row);
                    let cell_src = std::mem::take(&mut self.row_src);
                    let header = self.table_header;
                    self.pending_rows.push(TableRow {
                        cells,
                        cell_src,
                        header,
                    });
                    // 表头行结束就不再是表头了，否则正文行也会被当表头渲染
                    if header {
                        self.table_header = false;
                    }
                }
            }
            TagEnd::Table => {
                self.in_table = false;
                let align = std::mem::take(&mut self.table_align);
                let has_header = std::mem::take(&mut self.table_has_header);
                let rows = std::mem::take(&mut self.pending_rows);
                let mut b = Block::new(
                    range.start..range.end,
                    BlockKind::Table { align, has_header },
                );
                b.rows = rows;
                // 表格和段落一样归属外层容器，否则引用区间会与表格顶层区间重叠。
                match self.cur.last_mut() {
                    Some(parent)
                        if matches!(parent.kind, BlockKind::Quote | BlockKind::ListItem { .. }) =>
                    {
                        parent.children.push(b);
                    }
                    _ => self.doc.blocks.push(b),
                }
            }
            // 以下这些在本项目里全部「当普通内容渲染」，所以只需要
            // 保持样式栈平衡，不产生额外块。
            TagEnd::HtmlBlock => self.close_to_top(range.end),
            TagEnd::FootnoteDefinition => self.close_to_top(range.end),
            TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::MetadataBlock(_) => self.close_to_top(range.end),
            TagEnd::Superscript | TagEnd::Subscript => {
                self.style_stack.pop();
            }
        }
    }
}
