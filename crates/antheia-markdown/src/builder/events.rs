//! 事件分发：文本 / 行内代码 / 公式 / 脚注引用等叶子事件，以及提示块标题识别。

use super::*;

impl<'a> Builder<'a> {
    pub(crate) fn handle(&mut self, event: Event<'a>, range: Range<usize>) {
        match event {
            Event::Start(tag) => self.start(tag, range),
            Event::End(tag) => self.end(tag, range),
            Event::Text(t) => {
                if self.in_literal {
                    // 普通代码块的正文稍后会按源码区间读取；解析阶段也不要
                    // 先把超大正文攒进临时 String，避免打开大文件时出现一
                    // 个额外的峰值副本。Mermaid 仍需完整文本交给图表渲染。
                    let is_mermaid = self
                        .fence_lang
                        .as_deref()
                        .is_some_and(|lang| lang.eq_ignore_ascii_case("mermaid"));
                    // 多留一个字节作为「超出上限」哨兵，结束时丢弃整段缓存，
                    // 不会把截断正文误暴露给调用方。
                    let limit = if is_mermaid {
                        MAX_MERMAID_LITERAL_BYTES
                    } else {
                        MAX_CODE_LITERAL_BYTES
                    };
                    let room = (limit + 1).saturating_sub(self.literal.len());
                    if room > 0 {
                        let mut end = room.min(t.len());
                        while end > 0 && !t.is_char_boundary(end) {
                            end -= 1;
                        }
                        self.literal.push_str(&t[..end]);
                        if end < t.len() {
                            self.literal_truncated = true;
                        }
                    } else {
                        self.literal_truncated = true;
                    }
                } else {
                    self.push_inline(range);
                }
            }
            Event::Code(_) => {
                // **区间含反引号**。pulldown-cmark 给 `` `x` `` 的 range 是
                // 整个 `` `x` ``，不剥掉的话反引号会被当正文显示出来。
                // 剥在解析层而不是布局层：布局层看到的 src 区间应当永远
                // 等于「用户会看到的字符」。
                self.style_stack.push(InlineStyle::code());
                self.push_inline(trim_delims(&self.src, range.clone(), '`'));
                self.style_stack.pop();
            }
            Event::InlineMath(_) => {
                self.style_stack.push(InlineStyle::math());
                self.push_inline(trim_delims(&self.src, range.clone(), '$'));
                self.style_stack.pop();
            }
            Event::DisplayMath(t) => {
                // 块级公式（`$$...$$`）。
                //
                // pulldown-cmark 把它作为段落里的一个文本事件发出来，
                // 不带 Start/End 标记。以前这里只 `push_inline`，结果整块
                // 仍然是 Paragraph，`$$` 原样显示出来 —— 数学块从来没被识别过。
                //
                // 做法：记住见过公式，段落收尾时把整个块升级成 MathBlock，
                // 内容进 literal。块里若还夹着别的普通文本就**不升级**，
                // 宁可当普通段落显示，也不要把非公式内容吞进 literal。
                if !self.in_literal && self.display_math.is_empty() {
                    self.display_math.push_str(&t);
                } else {
                    self.in_paragraph_extra = true;
                    self.push_inline(range.clone());
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                // 折行不产生样式变化，但要把片段切开，否则
                // 「一个段落只有一个 span」会让选区高亮跨行时算出错误的 x。
                if let Some(b) = self.cur.last_mut()
                    && let Some(last) = b.inlines.last_mut()
                {
                    last.src.end = last.src.end.min(range.start);
                }
            }
            Event::Rule => {
                self.open(range.start, BlockKind::ThematicBreak);
                self.close(range.end);
            }
            Event::Html(_) => {
                self.open(range.start, BlockKind::Html);
                if range.len() <= MAX_CODE_LITERAL_BYTES
                    && let Some(b) = self.cur.last_mut()
                {
                    b.literal = self.src[range.start..range.end].to_string();
                }
                self.close(range.end);
            }
            Event::FootnoteReference(_) => {
                // 脚注引用：`[^1]`。
                //
                // pulldown 把整个 `[^id]` 作为一个事件发出来（含方括号）。
                // 这里**保持区间完整**地推进去，不剥定界符 —— 剥了之后
                // 光标定位会错位：删掉 `[` 时该字符已经不在 span 里了。
                //
                // 显示层负责把 `[^` 与 `]` 藏起来，只留数字上标。
                // 这是本项目「解析层保真、渲染层裁饰」的一贯分工。
                //
                // 注意 `push_trimmed`：span 的 src 指向**剥掉定界符后的
                // 内容**（即 `1`），这样 layout 的 `left_marker_len` /
                // `right_marker_len` 才能在 span 外侧看到 `[^` 与 `]`，
                // 按「光标在才露」的规则决定显隐。span.src 与源码字符
                // 不连通时用这条路径。
                self.style_stack.push(InlineStyle::footnote());
                // 剥不出来（正在输入 `[^`）就退回原区间，原样显示
                let inner = footnote_inner(&self.src, range.clone()).unwrap_or(range.clone());
                self.push_inline(inner);
                self.style_stack.pop();
            }
            Event::TaskListMarker(checked) => {
                if let Some(b) = self.cur.last_mut()
                    && let BlockKind::ListItem { checked: c, .. } = &mut b.kind
                {
                    *c = Some(checked);
                }
            }
            Event::InlineHtml(_) => {
                self.push_inline(range);
            }
        }
    }

    /// 从引用第一行认 callout 头（`> [!X]` / `> [!X] 标题` / `> [!X]-`）。
    /// 返回 (kind, 是否默认收起)。剥掉 `>` 与空格后必须以 `[!X]` 开头，
    /// 五种 kind 大小写不敏感；`-` 必须紧贴闭合 `]`（Obsidian 语法），
    /// `> [!NOTE] 注意]-` 这种标题里碰巧出现 `]-` 的不算。
    pub(crate) fn detect_callout_head(&self, quote_start: usize) -> Option<(CalloutKind, bool)> {
        let head_end = self.src[quote_start..]
            .find('\n')
            .map_or(self.src.len(), |p| quote_start + p);
        let mut head = &self.src[quote_start..head_end];
        loop {
            let t = head.trim_start();
            match t.strip_prefix('>') {
                Some(rest) => head = rest,
                None => {
                    head = t;
                    break;
                }
            }
        }
        let body = head.strip_prefix("[!")?;
        let close = body.find(']')?;
        let kind = match &body[..close] {
            n if n.eq_ignore_ascii_case("NOTE") => CalloutKind::Note,
            n if n.eq_ignore_ascii_case("TIP") => CalloutKind::Tip,
            n if n.eq_ignore_ascii_case("IMPORTANT") => CalloutKind::Important,
            n if n.eq_ignore_ascii_case("WARNING") => CalloutKind::Warning,
            n if n.eq_ignore_ascii_case("CAUTION") => CalloutKind::Caution,
            // 未收录的类型照样是提示块（Obsidian 行为）。名字得像个
            // 单词：非空、无空白、不过长、不含括号 —— `[!FOO BAR]`、
            // `[!]` 这种不算，回落成普通引用。
            n if !n.is_empty()
                && n.len() <= 32
                && !n.chars().any(char::is_whitespace)
                && !n.contains('[') =>
            CalloutKind::Custom,
            _ => return None,
        };
        let after = &body[close + 1..];
        let fold = after.starts_with('-');
        Some((kind, fold))
    }
}
