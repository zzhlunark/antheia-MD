//! HTML 块级输出：表格、代码、公式、Mermaid、提示块、标题编号与 `push_block`。

use super::*;

pub(crate) fn push_table(out: &mut String, block: &Block, source: &str, theme: &Theme) {
    let BlockKind::Table { align, has_header } = &block.kind else {
        return;
    };
    let align_of = |i: usize| -> &'static str {
        match align.get(i) {
            Some(Align::Center) => "center",
            Some(Align::Right) => "right",
            _ => "left",
        }
    };
    out.push_str("<table>");
    for (ri, row) in block.rows.iter().enumerate() {
        let header = *has_header && ri == 0;
        if header {
            out.push_str("<thead><tr>");
        } else if ri == 1 || (ri == 0 && !*has_header) {
            out.push_str("<tbody>");
        }
        out.push_str("<tr>");
        for (ci, cell) in row.cells.iter().enumerate() {
            let mut inner = String::new();
            push_inlines(&mut inner, cell, source, theme);
            if header {
                out.push_str(&format!(
                    "<th style=\"text-align:{}\">{}</th>",
                    align_of(ci),
                    inner
                ));
            } else {
                out.push_str(&format!(
                    "<td style=\"text-align:{}\">{}</td>",
                    align_of(ci),
                    inner
                ));
            }
        }
        out.push_str("</tr>");
        if header {
            out.push_str("</thead>");
        }
    }
    if block.rows.len() > 1 {
        out.push_str("</tbody>");
    }
    out.push_str("</table>");
}

pub(crate) fn push_code(out: &mut String, block: &Block, source: &str) {
    let BlockKind::CodeBlock { lang, .. } = &block.kind else {
        return;
    };
    // 超大代码块 AST 不留正文，从源码区间补（掐头去尾：两行围栏）。
    let literal = if block.literal.is_empty() {
        source
            .get(block.src.clone())
            .map(|s| {
                let lines: Vec<&str> = s.lines().skip(1).collect();
                let n = lines.len().saturating_sub(1);
                lines[..n].join("\n")
            })
            .unwrap_or_default()
    } else {
        block.literal.clone()
    };
    let cls = lang
        .as_ref()
        .map(|l| format!(" class=\"language-{}\"", escape_html(l)))
        .unwrap_or_default();
    out.push_str(&format!(
        "<pre><code{}>{}</code></pre>",
        cls,
        escape_html(&literal)
    ));
}

pub(crate) fn push_math_block(out: &mut String, block: &Block, theme: &Theme) {
    match antheia_math::render_svg(&block.literal, 16.0, [theme.text.r, theme.text.g, theme.text.b])
    {
        Ok(svg) => out.push_str(&format!("<div class=\"math-block\">{svg}</div>")),
        Err(_) => out.push_str(&format!(
            "<pre class=\"math-src\">$${}$$</pre>",
            escape_html(&block.literal)
        )),
    }
}

#[cfg(feature = "mermaid")]
pub(crate) fn push_mermaid(out: &mut String, block: &Block, dark: bool) {
    if block.literal.len() > 1024 * 1024 {
        out.push_str(&format!(
            "<pre class=\"mermaid-src\">{}</pre>",
            escape_html(&block.literal)
        ));
        return;
    }
    let theme_name = if dark { "dark" } else { "default" };
    let source = format!(
        "---\nconfig:\n  theme: {theme_name}\n  htmlLabels: false\n  flowchart:\n    htmlLabels: false\n---\n{}",
        block.literal
    );
    let control = merman::OperationControl::new().with_deadline(std::time::Duration::from_secs(5));
    let rendered = merman::Renderer::new()
        .render(merman::RenderRequest::svg(
            &source,
            control,
            merman::SvgRequest::default(),
        ))
        .ok()
        .and_then(|o| match o {
            merman::RenderOutput::Svg(Some(svg)) => Some(svg.svg().to_string()),
            _ => None,
        });
    match rendered {
        Some(svg) => out.push_str(&format!("<div class=\"mermaid\">{svg}</div>")),
        None => out.push_str(&format!(
            "<pre class=\"mermaid-src\">{}</pre>",
            escape_html(&block.literal)
        )),
    }
}

#[cfg(not(feature = "mermaid"))]
pub(crate) fn push_mermaid(out: &mut String, block: &Block) {
    out.push_str(&format!(
        "<pre class=\"mermaid-src\">{}</pre>",
        escape_html(&block.literal)
    ));
}

pub(crate) fn push_callout_class(kind: CalloutKind) -> &'static str {
    match kind {
        CalloutKind::Note => "callout-note",
        CalloutKind::Tip => "callout-tip",
        CalloutKind::Important => "callout-important",
        CalloutKind::Warning => "callout-warning",
        CalloutKind::Caution => "callout-caution",
        CalloutKind::Custom => "callout-custom",
    }
}

/// HTML 导出时收集标题，用来生成目录（TOC）。
///
/// 单独一个类型而不是往 `push_block` 里塞参数：`push_block` 已经 6 个参数了，
/// 再加「可变地收集标题」会让它的签名更难读；而且 PDF 那边也要同样的信息。
#[derive(Default)]
pub(crate) struct Headings {
    /// (级别 1..6, 纯文本, 锚点 id)
    items: Vec<(u8, String, usize)>,
    next: usize,
}

impl Headings {
    fn next_id(&mut self) -> usize {
        let id = self.next;
        self.next += 1;
        id
    }

    fn push(&mut self, level: u8, text: &str, id: usize) {
        let text = text.trim();
        if text.is_empty() {
            return; // 空标题不进目录（点了也不知道跳哪）
        }
        self.items.push((level, text.to_string(), id));
    }

    /// 生成嵌套的 `<ul>` 目录。
    ///
    /// 标题级别可能跳号（`#` 后面直接跟 `###`），所以**不能**按
    /// 「级别差 = 嵌套深度」硬套 —— 那样会生成不闭合的标签。
    ///
    /// 做法：栈里存每一层对应的标题级别。遍历时按级别收敛 ——
    /// **每弹出一层就补一个 `</ul>`，每压入一层就补一个 `<ul>`**。
    /// 开闭严格配对，所以天然闭合，不需要猜「上一个 li 关没关」。
    ///
    /// `<li>` 刻意不写 `</li>`：HTML 允许省略，浏览器会自己收。
    /// 少写一个结束标签比多写一个错的更安全。
    pub(crate) fn to_html(&self, min_count: usize) -> String {
        if self.items.len() < min_count {
            return String::new();
        }
        let mut out = String::from("<nav class=\"toc\"><div class=\"toc-title\">目录</div>");
        let mut stack: Vec<u8> = Vec::new();
        for (level, text, id) in &self.items {
            // 收敛：把所有「不比本标题浅」的层关掉
            while stack.last().is_some_and(|&top| *level <= top) {
                stack.pop();
                out.push_str("</ul>");
            }
            // 开层：栈空 或 本标题比栈顶深 —— 都要开一层
            out.push_str("<ul>");
            stack.push(*level);
            out.push_str(&format!(
                "<li><a href=\"#h{id}\">{}</a>",
                escape_html(text)
            ));
        }
        while stack.pop().is_some() {
            out.push_str("</ul>");
        }
        out.push_str("</nav>");
        out
    }
}

/// 行内片段拼成纯文本（给目录用：标题里的 `**粗体**`、`` `代码` `` 都只取文字）。
pub(crate) fn plain_text(inlines: &[InlineSpan], source: &str) -> String {
    let mut s = String::new();
    for span in inlines {
        let raw = source.get(span.src.clone()).unwrap_or_default();
        s.push_str(raw);
    }
    // 去掉行内标记符号本身（它们是语法，不是标题文字）
    s.replace(['*', '`', '_', '~'], "").trim().to_string()
}

pub(crate) fn push_block(
    out: &mut String,
    block: &Block,
    source: &str,
    theme: &Theme,
    dark: bool,
    lists: &mut ListCtx,
    base_dir: &std::path::Path,
    headings: &mut Headings,
) {
    match &block.kind {
        // 脚注定义：渲染成 `<aside id="fn-1">`，正文里的
        // `<sup><a href="#fn-1">¹</a></sup>` 点它跳转。
        //
        // 为什么用 aside 而不是 div：aside 的语义就是「与主体相关但
        // 可单独剥离的内容」，屏幕阅读器会念「补充说明」而不是继续正文。
        BlockKind::Footnote { id } => {
            lists.close_all(out);
            let mut inner = String::new();
            push_inlines(&mut inner, &block.inlines, source, theme);
            out.push_str(&format!(
                "<aside class=\"footnote\" id=\"fn-{id}\" role=\"doc-footnote\">
<span class=\"footnote-num\" id=\"fnref-{id}\"><a href=\"#fnref-{id}\">{id}</a></span>
{inner}
</aside>"
            ));
        }
        // `[toc]` 目录块：把整篇的标题清单渲染成嵌套 `<ul>`，放在
        // 原文里 `[toc]` 所在的位置。
        //
        // 条目来自 `headings` —— 调用方必须**先**把全文扫一遍收齐标题，
        // 才能在这一步拿到完整清单（见 `to_html_document` 的两遍渲染）。
        BlockKind::Toc => {
            lists.close_all(out);
            // 少于 3 个标题不给目录：两个标题的文档，目录比正文还长
            let inner = headings.to_html(3);
            if inner.is_empty() {
                // 标题不够时留一行提示，而不是留白 —— 用户写了 `[toc]`
                // 却什么都没出现，会以为是 bug
                out.push_str(
                    "<nav class=\"toc\"><p class=\"toc-empty\">（目录：标题少于 3 个）</p></nav>",
                );
            } else {
                // `to_html` 已经自带 `<nav class="toc">…</nav>`，不要再包一层
                out.push_str(&inner);
            }
        }
        BlockKind::Heading { level } => {
            lists.close_all(out);
            let l = (*level).clamp(1, 6);
            let mut inner = String::new();
            push_inlines(&mut inner, &block.inlines, source, theme);
            // 给每个标题一个稳定锚点，目录才能跳转。
            // 用**自增序号**而不是标题文字：中文标题做 slug 要处理
            // 空格/标点/重复/URL 编码，而序号天然唯一、天然是合法 fragment。
            let id = headings.next_id();
            headings.push(l, &plain_text(&block.inlines, source), id);
            out.push_str(&format!("<h{l} id=\"h{id}\">{inner}</h{l}>"));
        }
        BlockKind::Paragraph => {
            lists.close_all(out);
            let block_text = source.get(block.src.clone()).unwrap_or_default();
            if block_text.trim_start().starts_with("![")
                && antheia_markdown::standalone_image(block_text).is_some()
            {
                let alt = block
                    .inlines
                    .first()
                    .and_then(|s| source.get(s.src.clone()))
                    .unwrap_or_default();
                push_image(out, block, source, alt, base_dir);
                return;
            }
            let mut inner = String::new();
            push_inlines(&mut inner, &block.inlines, source, theme);
            if inner.trim().is_empty() {
                return;
            }
            out.push_str(&format!("<p>{inner}</p>"));
        }
        BlockKind::ListItem {
            depth,
            marker,
            checked,
            ..
        } => {
            let ordered = marker.contains('.') || marker.contains(')');
            lists.push_item(out, *depth, ordered);
            out.push_str(match checked {
                Some(true) => "<input type=\"checkbox\" checked disabled> ",
                Some(false) => "<input type=\"checkbox\" disabled> ",
                None => "",
            });
            let mut inner = String::new();
            push_inlines(&mut inner, &block.inlines, source, theme);
            out.push_str(&inner);
            for child in &block.children {
                push_block(out, child, source, theme, dark, lists, base_dir, headings);
            }
            // </li> 由后续 push_item / close_all 负责闭合
        }
        BlockKind::Quote => {
            lists.close_all(out);
            if let Some(kind) = block.callout {
                let title =
                    callout_custom_title(source, block).unwrap_or_else(|| kind.label().to_string());
                out.push_str(&format!(
                    "<div class=\"callout {}\"><div class=\"callout-title\">{}</div>",
                    push_callout_class(kind),
                    escape_html(&title)
                ));
                for (i, child) in block.children.iter().enumerate() {
                    if i == 0 {
                        // 第一个子块要掐掉标记行（自定义标题就在那行上）
                        if child.kind == BlockKind::Paragraph {
                            let stripped = strip_callout_marker_line(&child.inlines, source, block);
                            let mut inner = String::new();
                            push_inlines(&mut inner, &stripped, source, theme);
                            if !inner.trim().is_empty() {
                                out.push_str(&format!("<p>{inner}</p>"));
                            }
                        } else {
                            push_block(out, child, source, theme, dark, lists, base_dir, headings);
                        }
                    } else {
                        push_block(out, child, source, theme, dark, lists, base_dir, headings);
                    }
                }
                out.push_str("</div>");
            } else {
                out.push_str("<blockquote>");
                for child in &block.children {
                    push_block(out, child, source, theme, dark, lists, base_dir, headings);
                }
                out.push_str("</blockquote>");
            }
        }
        BlockKind::CodeBlock { .. } => {
            lists.close_all(out);
            push_code(out, block, source);
        }
        BlockKind::Table { .. } => {
            lists.close_all(out);
            push_table(out, block, source, theme);
        }
        BlockKind::MathBlock => {
            lists.close_all(out);
            push_math_block(out, block, theme);
        }
        BlockKind::Mermaid => {
            lists.close_all(out);
            #[cfg(feature = "mermaid")]
            push_mermaid(out, block, dark);
            #[cfg(not(feature = "mermaid"))]
            push_mermaid(out, block);
        }
        BlockKind::ThematicBreak => {
            lists.close_all(out);
            out.push_str("<hr>");
        }
        BlockKind::Html => {
            lists.close_all(out);
            out.push_str(&format!(
                "<pre class=\"html-raw\">{}</pre>",
                escape_html(&block.literal)
            ));
        }
        // front matter 是**元信息**，不是正文。导出 HTML 时渲染成
        // `<pre class="front-matter">`：既能看见，又不干扰正文排版。
        // 想拿干净正文的人可以删掉这块，或者在 CSS 里 `display:none`。
        BlockKind::FrontMatter => {
            lists.close_all(out);
            out.push_str(&format!(
                "<pre class=\"front-matter\">{}</pre>",
                escape_html(&block.literal)
            ));
        }
        BlockKind::Blank => {}
    }
}
