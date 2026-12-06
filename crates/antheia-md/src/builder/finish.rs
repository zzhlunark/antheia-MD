// 本文件移植自 Winc（https://github.com/DEEIX-AI/Winc，Apache-2.0 License），
// 原文件：crates/winc-preview/src/markdown.rs；按职责拆分，逻辑未改。

use super::*;

impl Builder<'_> {

    pub(crate) fn start_link(&mut self, url: String) {
        let inline = self.inline();
        inline.links.push(url);
        let link = u16::try_from(inline.links.len()).unwrap_or(u16::MAX);
        self.push_style(0, Some(link));
    }

    pub(crate) fn push_image(&mut self, image: Image) {
        let at = self.start;
        self.push_image_at(image, at);
    }

    /// 加入一张图片，`at` 是其原文的开头（`![` 或 `<img` 处）。
    pub(crate) fn push_image_at(&mut self, image: Image, at: usize) {
        self.resolve_soft(Some(IMAGE_MARK));
        let style = self.style();
        let inline = self.inline();
        inline.images.push(image);
        inline.map.push(inline.text.len(), at, 0);
        inline.push(IMAGE_MARK.encode_utf8(&mut [0; 4]), style);
    }

    pub(crate) fn finish(mut self, source: &str) -> Markdown {
        self.finish_inline();
        // 没关上的容器（不会出现，pulldown-cmark 总是成对给出）按顺序收下。
        while !self.stack.is_empty() {
            self.end_any();
        }
        let main = self.root.len();
        if !self.footnotes.is_empty() {
            self.root.push(Block::Rule(None));
            self.ranges.push(source.len()..source.len());
            let mut footnotes = std::mem::take(&mut self.footnotes);
            // 按正文里第一次引用的先后排；没有被引用的放在最后。
            footnotes.sort_by_key(|(label, _, _)| {
                self.notes
                    .iter()
                    .position(|l| l == label)
                    .unwrap_or(usize::MAX)
            });
            for (label, mut blocks, range) in footnotes {
                let number = match self.notes.iter().position(|l| *l == label) {
                    Some(i) => {
                        let number = (i + 1).to_string();
                        backlink(&mut blocks, &number);
                        number
                    }
                    None => label,
                };
                self.root.push(Block::Footnote(number, blocks));
                self.ranges.push(range);
            }
        }
        // 块的起点不早于上一个块的终点：`$$` 收在内容行末尾时，其后段落的起点会从文首算起。
        // 改成该段落叶子的起点，与局部重解析一致。
        for i in 1..main {
            let prev_end = self.ranges[i - 1].end;
            if self.ranges[i].start < prev_end && matches!(self.root[i - 1], Block::Math(..)) {
                let leaf = self.leaves.iter().map(|l| l.range.start).filter(|&s| s >= prev_end).min();
                self.ranges[i].start = leaf.unwrap_or(prev_end).min(self.ranges[i].end);
            }
        }
        let has_toc = toc::contents(&mut self.root[..main]);
        for (block, range) in self.root.iter_mut().zip(&self.ranges) {
            rebase(block, range.start);
        }
        shrink::shrink(&mut self.root);
        self.ranges.shrink_to_fit();
        let mut lines = Vec::with_capacity(self.root.len());
        let (mut line, mut counted) = (0, 0);
        for i in 0..self.root.len() {
            // 脚注没有记起点：算在末尾。起点不会往回走，取不小于上一个的值。
            let at = if i < main {
                self.ranges[i].start
            } else {
                source.len()
            };
            let at = at.max(counted);
            line += memchr::memchr_iter(b'\n', &source.as_bytes()[counted..at]).count();
            counted = at;
            lines.push(line);
        }
        // 原文也计入哈希：只改了标记（列表记号、缩进）时内容不变，块里记下的原文位置却变了。
        let hashes = self
            .root
            .iter()
            .zip(&self.ranges)
            .map(|(block, range)| {
                let mut hasher = DefaultHasher::new();
                block.hash(&mut hasher);
                source.get(range.clone()).hash(&mut hasher);
                hasher.finish()
            })
            .collect();
        // 按起点排好，去掉落在前一个里面的（HTML 块里写的 Markdown 段落）。
        self.leaves
            .sort_by_key(|l| (l.range.start, std::cmp::Reverse(l.range.end)));
        let mut leaves: Vec<LeafRange> = Vec::with_capacity(self.leaves.len());
        for leaf in self.leaves {
            if leaves
                .last()
                .is_none_or(|last| leaf.range.start >= last.range.end)
            {
                leaves.push(leaf);
            }
        }
        Markdown {
            blocks: self.root,
            hashes,
            lines,
            ranges: self.ranges,
            leaves,
            len: source.len(),
            has_link_defs: incremental::has_link_ref_defs(source),
            has_toc,
            blank_lines: false,
        }
    }

    pub(crate) fn end_any(&mut self) {
        let tag = match self.stack.last() {
            Some(Container::Quote(..)) => TagEnd::BlockQuote(None),
            Some(Container::List(..)) => TagEnd::List(false),
            Some(Container::Item(..)) => TagEnd::Item,
            Some(Container::Footnote(..)) => TagEnd::FootnoteDefinition,
            Some(Container::Table(..)) => TagEnd::Table,
            Some(Container::Details(..)) => return self.end_details(),
            None => return,
        };
        self.end(tag);
    }
}
