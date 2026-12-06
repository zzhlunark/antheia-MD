// 本文件移植自 Winc（https://github.com/DEEIX-AI/Winc，Apache-2.0 License），
// 原文件：crates/winc-preview/src/markdown.rs；按职责拆分，逻辑未改。

use super::*;

impl Builder<'_> {
    pub(crate) fn event(&mut self, event: Event<'_>) {
        let attr_ok = std::mem::take(&mut self.attr_ok);
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => {
                self.attr_ok = matches!(tag, TagEnd::Link | TagEnd::Image);
                self.end(tag)
            }
            Event::Text(text) => {
                // pandoc 导出的属性写法（`[链接](url){.uri}`、`` `<b>`{=html} ``）：属性本身不显示。
                let t = if attr_ok { strip_attr(&text) } else { &text };
                if !t.is_empty() {
                    self.text(t, 0);
                }
            }
            // `` `<b>`{=html} ``：pandoc 的原始 HTML，按 HTML 处理而不是显示成代码。
            Event::Code(text) if self.source.get(self.end..).is_some_and(|s| s.starts_with("{=html}")) => {
                self.attr_ok = true;
                match &mut self.html {
                    Some(block) => block.push_str(&text),
                    None => self.html(&text, false),
                }
            }
            Event::Code(text) => {
                self.text(&text, Style::CODE);
                self.attr_ok = true;
            }
            Event::InlineMath(text) => self.text(&text, Style::MATH),
            // `$$…$$` 单独成一块居中显示；写在表格里的、写成 `\(…\)` 的留在行内。
            Event::DisplayMath(text) => {
                let source = self.source.get(self.start..self.end).unwrap_or_default();
                let (inline, text) = delims::restore(source, &text);
                if inline || self.in_cell() {
                    self.text(&text, Style::MATH);
                } else {
                    self.finish_inline();
                    self.push_block(Block::Math(text.trim().to_owned(), self.start));
                }
            }
            Event::Html(html) | Event::InlineHtml(html) => match &mut self.html {
                Some(block) => block.push_str(&html),
                None => self.html(&html, false),
            },
            Event::FootnoteReference(label) => {
                let n = match self.notes.iter().position(|l| *l == *label) {
                    Some(i) => i + 1,
                    None => {
                        self.notes.push(label.to_string());
                        self.notes.len()
                    }
                };
                // 编号是跳到脚注的链接；脚注末尾的 ↩ 跳回来（见 [`Builder::finish`]）。
                self.resolve_soft(Some('['));
                self.start_link(format!("#fn-{n}"));
                self.text(&format!("[{n}]"), Style::NOTE);
                self.styles.pop();
            }
            Event::SoftBreak if self.inline.is_some() && self.image.is_none() => {
                self.soft = true;
                self.soft_at = self.start;
            }
            Event::SoftBreak if self.image.is_some() => self.text(" ", 0),
            // 段落被单独成行的公式分开后，后半段不以空格开头。
            Event::SoftBreak => {}
            Event::HardBreak => self.text("\n", 0),
            Event::Rule => {
                self.finish_inline();
                self.push_block(Block::Rule(Some(self.start)));
            }
            Event::TaskListMarker(checked) => {
                if let Some(Container::Item(task, _)) = self.stack.last_mut() {
                    *task = Some((checked, self.start));
                }
            }
        }
    }

    pub(crate) fn start(&mut self, tag: Tag<'_>) {
        match tag {
            // HTML 的 `<td>` 里空一行写的 Markdown：接在单元格里，另起一行。
            Tag::Paragraph if self.in_cell() => {
                if self.inline().text.trim().is_empty() {
                    self.inline = Some((Leaf::Cell, Inline::default()));
                } else {
                    self.text("\n", 0);
                }
            }
            Tag::Paragraph => self.start_leaf(Leaf::Paragraph),
            Tag::Heading { level, .. } => self.start_leaf(Leaf::Heading(heading_level(level))),
            // 空单元格没有可对照的文字，因此记录内容应在的位置（左侧 `|` 之后一个空格处，
            // 规则同 `cells::cells`），使可编辑的预览中可以点击进入。
            Tag::TableCell => {
                self.start_leaf(Leaf::Cell);
                self.inline().source = (self.start + 1).min(self.end);
            }
            Tag::BlockQuote(kind) => {
                self.finish_inline();
                self.stack
                    .push(Container::Quote(kind.map(alert), Vec::new()));
            }
            Tag::CodeBlock(kind) => {
                self.finish_inline();
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split(|c: char| c.is_whitespace() || c == ',' || c == '{')
                        .next()
                        .unwrap_or_default()
                        .to_owned(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((lang, String::new()));
                self.code_map = SourceMap::default();
            }
            Tag::MetadataBlock(_) => {
                self.finish_inline();
                self.code = Some(("yaml".to_owned(), String::new()));
                self.code_map = SourceMap::default();
                self.front = true;
            }
            Tag::HtmlBlock => {
                // HTML 表格的单元格可以跨几个 HTML 块（中间空一行写 Markdown），不在这里结束。
                if !self.in_cell() {
                    self.finish_inline();
                }
                self.html = Some(String::new());
                self.html_images = 0;
                self.in_html = true;
            }
            Tag::List(start) => {
                self.finish_inline();
                self.stack.push(Container::List(start, Vec::new()));
            }
            Tag::Item => {
                self.finish_inline();
                self.stack.push(Container::Item(None, Vec::new()));
            }
            Tag::FootnoteDefinition(label) => {
                self.finish_inline();
                self.stack
                    .push(Container::Footnote(label.to_string(), Vec::new()));
            }
            Tag::Table(aligns) => {
                self.finish_inline();
                let aligns = aligns.into_iter().map(align).collect();
                self.stack
                    .push(Container::Table(aligns, Vec::new(), Vec::new(), true));
            }
            Tag::TableHead | Tag::TableRow => {}
            Tag::Emphasis => self.push_style(Style::EMPHASIS, None),
            Tag::Strong => self.push_style(Style::STRONG, None),
            Tag::Strikethrough => self.push_style(Style::STRIKE, None),
            Tag::Link {
                link_type,
                dest_url,
                ..
            } => self.start_link(link_url(link_type, &dest_url)),
            Tag::Image { dest_url, .. } => {
                self.image = Some(Image {
                    url: dest_url.to_string(),
                    ..Image::default()
                });
            }
            // 没有打开的扩展。
            Tag::Superscript
            | Tag::Subscript
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition => {}
        }
    }

    pub(crate) fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph if self.in_cell() => {}
            TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::TableCell => self.finish_inline(),
            TagEnd::BlockQuote(_) => {
                self.finish_inline();
                let bare = self.bare_marks(b'>');
                let empty = matches!(
                    self.stack.last(),
                    Some(Container::Quote(None, blocks)) if blocks.is_empty()
                );
                // 没有内容的引用（`> `）中放一个空段落，位于第一行的末尾，光标据此定位。
                if empty && bare.is_none() && !self.in_html {
                    let block = &self.source[self.start..self.end.max(self.start)];
                    let line = block.lines().next().unwrap_or_default();
                    self.anchor(self.start + line.len());
                } else if !empty && bare.is_none() && !self.in_html {
                    self.trailing_quote_line();
                }
                if let Some(Container::Quote(kind, blocks)) = self.stack.pop() {
                    // 只有 `>`、后面没有空格：按文字显示，输入空格后才成为引用。
                    match bare {
                        Some(range) if empty => self.literal(range),
                        _ => self.push_container(Block::Quote(kind, blocks)),
                    }
                }
            }
            TagEnd::CodeBlock | TagEnd::MetadataBlock(_) => {
                if let Some((lang, mut text)) = self.code.take() {
                    if text.ends_with('\n') {
                        text.pop();
                    }
                    // front matter 是简单的「键: 值」时显示成一张表。
                    let table = std::mem::take(&mut self.front)
                        .then(|| front::table(&text))
                        .flatten();
                    let block = match table {
                        Some(table) => table,
                        // 语言为 math 的围栏代码块是单独成行的公式。
                        None if lang.eq_ignore_ascii_case("math") => Block::Math(text, self.start),
                        None => Block::Code {
                            lang,
                            text,
                            map: std::mem::take(&mut self.code_map),
                        },
                    };
                    self.push_block(block);
                }
            }
            TagEnd::HtmlBlock => {
                if let Some(html) = self.html.take() {
                    self.html(&html, true);
                    if !self.in_cell() {
                        self.finish_inline();
                    }
                }
                self.in_html = false;
                self.leaves.push(LeafRange {
                    range: self.start..self.end,
                    prose: false,
                    table: false,
                });
            }
            TagEnd::List(_) => {
                self.finish_inline();
                if let Some(Container::List(start, items)) = self.stack.pop() {
                    self.push_container(Block::List(start, items));
                }
            }
            TagEnd::Item => {
                self.finish_inline();
                self.bare_task();
                let bare = self.empty_item();
                if let Some(Container::Item(task, blocks)) = self.stack.pop()
                    && let Some(Container::List(_, items)) = self.stack.last_mut()
                {
                    items.push(Item {
                        task: task.map(|(checked, _)| checked),
                        task_source: task.map_or(0, |(_, at)| at),
                        blocks,
                        bare,
                    });
                }
            }
            TagEnd::FootnoteDefinition => {
                self.finish_inline();
                if let Some(Container::Footnote(label, blocks)) = self.stack.pop() {
                    self.footnotes.push((label, blocks, self.start..self.end));
                }
            }
            TagEnd::Table => {
                self.finish_inline();
                if let Some(Container::Table(aligns, rows, _, head)) = self.stack.pop() {
                    self.push_block(Block::Table(aligns, rows, head));
                }
            }
            TagEnd::TableHead | TagEnd::TableRow => {
                self.finish_inline();
                if let Some(Container::Table(_, rows, row, _)) = self.stack.last_mut() {
                    rows.push(std::mem::take(row));
                }
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link => {
                self.styles.pop();
            }
            TagEnd::Image => {
                if let Some(mut image) = self.image.take() {
                    resize::alt_size(&mut image);
                    self.push_image(image);
                }
            }
            TagEnd::Superscript
            | TagEnd::Subscript
            | TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition => {}
        }
    }

}

/// 去掉开头的 pandoc 属性块 `{.class}`、`{#id}`、`{=format}`。
fn strip_attr(text: &str) -> &str {
    let Some(rest) = text.strip_prefix('{') else { return text };
    let Some(end) = rest.find('}') else { return text };
    let inner = &rest[..end];
    let ok = end <= 64 && inner.starts_with(['.', '#', '=']) && !inner.contains(['{', '\n']);
    if ok { &rest[end + 1..] } else { text }
}
