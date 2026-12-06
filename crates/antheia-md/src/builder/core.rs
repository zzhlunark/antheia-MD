// 本文件移植自 Winc（https://github.com/DEEIX-AI/Winc，Apache-2.0 License），
// 原文件：crates/winc-preview/src/markdown.rs；按职责拆分，逻辑未改。

use super::*;

impl Builder<'_> {
    pub(crate) fn style(&self) -> Style {
        self.styles.last().copied().unwrap_or_default()
    }

    pub(crate) fn push_style(&mut self, flags: u16, link: Option<u16>) {
        let mut style = self.style();
        style.flags |= flags;
        if let Some(link) = link {
            style.link = link;
        }
        self.styles.push(style);
    }

    /// 当前行内文字；不在段落、标题或单元格里时（紧凑列表的一项）新开一段。
    pub(crate) fn inline(&mut self) -> &mut Inline {
        &mut self
            .inline
            .get_or_insert_with(|| (Leaf::Loose, Inline::default()))
            .1
    }

    pub(crate) fn text(&mut self, text: &str, flags: u16) {
        if let Some(image) = &mut self.image {
            image.alt.push_str(text);
        } else if let Some((_, code)) = &mut self.code {
            let at = code.len();
            code.push_str(text);
            locate(
                &mut self.code_map,
                at,
                text,
                self.source,
                &mut self.cursor,
                self.end,
            );
        } else if let Some(html) = &mut self.html {
            html.push_str(text);
        } else {
            self.resolve_soft(text.chars().next());
            let mut style = self.style();
            style.flags |= flags;
            let inline = &mut self
                .inline
                .get_or_insert_with(|| (Leaf::Loose, Inline::default()))
                .1;
            let at = inline.text.len();
            inline.push(text, style);
            locate(
                &mut inline.map,
                at,
                text,
                self.source,
                &mut self.cursor,
                self.end,
            );
        }
    }

    /// 写入前面的软换行，`next` 是其后的第一个字（见 [`Builder::soft`]）。
    pub(crate) fn resolve_soft(&mut self, next: Option<char>) {
        if !std::mem::take(&mut self.soft) {
            return;
        }
        let style = self.style();
        let soft_at = self.soft_at;
        let lines = matches!(self.inline, Some((Leaf::Paragraph | Leaf::Loose, _)));
        let inline = self.inline();
        let joined =
            inline.text.chars().next_back().is_some_and(is_cjk) && next.is_some_and(is_cjk);
        let text = match (lines, joined) {
            (true, _) => "\n",
            (false, true) => return,
            (false, false) => " ",
        };
        inline.map.push(inline.text.len(), soft_at, 0);
        inline.push(text, style);
    }

    /// 结束一个容器块（引用、列表、`<details>`）。
    ///
    /// 已经嵌套了 [`MAX_NESTING`] 层时不再嵌套，其中的块直接放进外层容器；叶子块的位置在开始时
    /// 已经记录，不再重复记录。
    pub(crate) fn push_container(&mut self, block: Block) {
        if self.stack.len() < MAX_NESTING {
            return self.place(block);
        }
        let blocks = match block {
            Block::Quote(_, blocks) => blocks,
            Block::List(_, items) => items.into_iter().flat_map(|item| item.blocks).collect(),
            Block::Details {
                summary, blocks, ..
            } => std::iter::once(Block::Paragraph(summary))
                .chain(blocks)
                .collect(),
            block => vec![block],
        };
        for block in blocks {
            self.place(block);
        }
    }

    /// 将原文 `range` 逐字作为一个段落放入当前容器，不带样式。
    ///
    /// 用于后面没有空格的块标记（`-`、`1.`、`#`、`>`）：输入空格之前按文字显示。
    pub(crate) fn literal(&mut self, range: Range<usize>) {
        let mut inline = Inline::default();
        inline.push(&self.source[range.clone()], Style::default());
        inline.map.push(0, range.start, range.len());
        self.leaf = Some(range);
        self.push_block(Block::Paragraph(inline));
        self.leaf = None;
    }

    /// 列表项的内容只有 `[ ]`、`[x]` 时按任务项处理：勾选框之后尚未输入文字。
    ///
    /// 解析器要求勾选框之后有内容才识别任务项；输入 `- [ ]` 后即显示勾选框，无需先输入文字。
    pub(crate) fn bare_task(&mut self) {
        let Some(Container::Item(task @ None, blocks)) = self.stack.last_mut() else {
            return;
        };
        let [Block::Paragraph(inline)] = blocks.as_slice() else {
            return;
        };
        let checked = match inline.text.trim() {
            "[ ]" => false,
            "[x]" | "[X]" => true,
            _ => return,
        };
        let item = &self.source[self.start..self.end.max(self.start)];
        let Some(at) = item.find('[') else {
            return;
        };
        *task = Some((checked, self.start + at));
        blocks.clear();
        if !self.in_html {
            self.leaves.pop();
        }
    }

    /// 只有记号的列表项（`- `、`1. `、`- [ ] `）中放一个空段落，位于记号所在行的末尾；返回该项
    /// 是否为记号之后没有空格的空项（见 [`Item::bare`]）。
    ///
    /// 可编辑的预览中光标需要落在某个叶子块里：回车续出的新项在输入文字之前是空项，没有这个
    /// 空段落时光标只能归到下一项，该项改为显示原文，新项和下一项的原文混在一起。
    pub(crate) fn empty_item(&mut self) -> bool {
        let Some(Container::Item(task, blocks)) = self.stack.last() else {
            return false;
        };
        if !blocks.is_empty() || self.in_html {
            return false;
        }
        let task = task.is_some();
        let item = &self.source[self.start..self.end.max(self.start)];
        let line = item.find('\n').unwrap_or(item.len());
        let text = item[..line].trim_end_matches('\r');
        let at = self.start + text.len();
        let marker = text.trim_start();
        if !task && !marker.is_empty() && !marker.ends_with([' ', '\t']) {
            self.literal(at - marker.len()..at);
            return true;
        }
        self.anchor(at);
        false
    }

    /// 在当前容器中放一个空段落，原文位置为 `at`：没有内容的列表项、引用中光标据此定位。
    pub(crate) fn anchor(&mut self, at: usize) {
        let mut inline = Inline::default();
        inline.map.push(0, at, 0);
        self.leaf = Some(at..at);
        self.push_block(Block::Paragraph(inline));
        self.leaf = None;
    }

    /// 引用的最后一行只有 `>`（回车刚续出来的一行）：放一个空段落，光标停在那一行。
    pub(crate) fn trailing_quote_line(&mut self) {
        let block = &self.source[self.start..self.end.max(self.start)];
        let body = block.strip_suffix('\n').unwrap_or(block);
        let Some(cut) = body.rfind('\n') else { return };
        let last = &body[cut + 1..];
        let blank = |l: &str| l.trim_start().starts_with('>') && l.trim_start_matches([' ', '\t', '>']).is_empty();
        let nested = matches!(self.stack.last(), Some(Container::Quote(_, b)) if matches!(b.last(), Some(Block::Quote(..))));
        if blank(last) && !nested {
            self.anchor(self.start + cut + 1 + last.trim_end_matches(['\r']).len());
        }
    }

    /// 当前块的原文第一行是否只由标记字符 `mark` 组成（后面没有空格）；是则返回这些字符的范围。
    pub(crate) fn bare_marks(&self, mark: u8) -> Option<Range<usize>> {
        let block = &self.source[self.start..self.end.max(self.start)];
        let line = block.lines().next().unwrap_or_default();
        let marks = line.trim_start();
        let end = self.start + line.len();
        (!marks.is_empty() && marks.bytes().all(|b| b == mark) && !self.in_html)
            .then(|| end - marks.len()..end)
    }

    pub(crate) fn push_block(&mut self, block: Block) {
        let table = matches!(block, Block::Table(..));
        let leaf = match block {
            Block::Paragraph(_) | Block::Heading(..) => self.leaf.clone().map(|r| (r, true)),
            Block::Code { .. } | Block::Math(..) | Block::Rule(_) | Block::Table(..) => {
                Some((self.start..self.end, false))
            }
            _ => None,
        };
        if let Some((range, prose)) = leaf.filter(|_| !self.in_html) {
            self.leaves.push(LeafRange {
                range,
                prose,
                table,
            });
        }
        self.place(block);
    }

    /// 把块放进最内层的容器；没有打开的容器时作为顶层块。
    pub(crate) fn place(&mut self, block: Block) {
        match self.stack.last_mut() {
            Some(
                Container::Quote(_, blocks)
                | Container::Item(_, blocks)
                | Container::Footnote(_, blocks)
                | Container::Details(_, _, blocks),
            ) => blocks.push(block),
            // 列表和表格里直接只会有项和行，不会走到这里。
            Some(Container::List(..) | Container::Table(..)) | None => {
                self.root.push(block);
                self.ranges.push(self.start_at..self.end.max(self.start_at));
            }
        }
    }

    pub(crate) fn finish_inline(&mut self) {
        self.soft = false;
        let Some((leaf, mut inline)) = self.inline.take() else {
            return;
        };
        escaped_alert(&mut self.stack, &mut inline);
        cjk::strong(&mut inline, self.source);
        emoji::shortcodes(&mut inline);
        autolink::autolink(&mut inline);
        mark::apply(&mut inline, self.source);
        if leaf != Leaf::Cell && inline.align == Align::None {
            inline.align = self.aligns.last().copied().unwrap_or_default();
        }
        // 段落、标题收下之前没有落下的锚点；其余位置的锚点留给下一个段落或标题。
        if matches!(leaf, Leaf::Paragraph | Leaf::Loose | Leaf::Heading(_)) {
            let waiting = std::mem::take(&mut self.ids);
            inline.ids.splice(0..0, waiting);
        } else {
            self.ids.extend(std::mem::take(&mut inline.ids));
        }
        match leaf {
            Leaf::Paragraph | Leaf::Loose => {
                if !inline.is_blank() || !inline.images.is_empty() {
                    self.push_block(Block::Paragraph(inline));
                } else {
                    self.ids.extend(std::mem::take(&mut inline.ids));
                }
            }
            // 只有 `#`、后面没有空格：按文字显示，输入空格后才成为标题。
            Leaf::Heading(level) => match self.bare_marks(b'#') {
                Some(range) if inline.is_blank() && inline.images.is_empty() => {
                    self.literal(range);
                }
                _ => self.push_block(Block::Heading(level, inline)),
            },
            Leaf::Summary => match self.stack.last_mut() {
                Some(Container::Details(_, summary, _)) => *summary = Some(inline),
                _ => self.push_block(Block::Paragraph(inline)),
            },
            Leaf::Cell => {
                if let Some(Container::Table(_, _, row, _)) = self.stack.last_mut() {
                    row.push(inline);
                }
            }
        }
        self.leaf = None;
    }

    /// 正在填表格的一个单元格。
    pub(crate) fn in_cell(&self) -> bool {
        matches!(self.inline, Some((Leaf::Cell, _)))
    }

    pub(crate) fn start_leaf(&mut self, leaf: Leaf) {
        self.finish_inline();
        self.inline = Some((leaf, Inline::default()));
    }

}

/// 引用的第一段以 `[!NOTE]` 这类标记开头而 GFM 没认出来（被 pandoc 转义成 `\\[!NOTE\\]`、写成小写）：
/// 记为提示块，去掉标记。
fn escaped_alert(stack: &mut [Container], inline: &mut Inline) {
    let Some(Container::Quote(kind @ None, blocks)) = stack.last_mut() else { return };
    if !blocks.is_empty() {
        return;
    }
    for (mark, alert) in [
        ("[!NOTE]", Alert::Note),
        ("[!TIP]", Alert::Tip),
        ("[!IMPORTANT]", Alert::Important),
        ("[!WARNING]", Alert::Warning),
        ("[!CAUTION]", Alert::Caution),
    ] {
        // GitHub 不分大小写：`[!tip]` 也算。
        let head = inline.text.get(..mark.len()).filter(|h| h.eq_ignore_ascii_case(mark));
        if let Some(rest) = head.map(|h| &inline.text[h.len()..]) {
            let n = inline.text.len() - rest.trim_start().len();
            *kind = Some(alert);
            inline.drop_prefix(n);
            return;
        }
    }
}
