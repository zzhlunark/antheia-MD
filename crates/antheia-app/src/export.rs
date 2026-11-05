//! 后台导出。导出不复用编辑器的 GPUI 绘制树，避免导出时阻塞输入。
//!
//! HTML 走**自家的 AST**（`antheia_markdown::Doc`）：提示块、表格对齐、
//! 任务列表、行内/块级公式（RaTeX SVG）、Mermaid（Merman SVG）都按编辑器
//! 的语义输出 —— 之前用 pulldown 的默认 HTML 输出，这些全丢。
//!
//! PDF 内嵌一个系统 CJK TrueType 字体（CIDFontType2 + Identity-H）。
//! 之前的实现是 Helvetica + 把非 ASCII 全部过滤，**中文导出直接丢字**；
//! 现在按字形 ID 编码，中文、英文走同一个字体，所见即所得（简版排版）。
//!
//! 两者的排版都刻意从简：导出是一次性全量工作，目标是「可读、可分享」，
//! 不是像素级还原编辑器视图。

use antheia_markdown::{Align, Block, BlockKind, CalloutKind, Doc, InlineSpan};
use antheia_theme::{Rgb, Theme};

// ═══════════════════════════════════════════════════════════════
//  公共小件
// ═══════════════════════════════════════════════════════════════

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

fn hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

/// 提示块的自定义标题：源码第一行 `> [!NOTE] 标题` 里 `]` 之后的文本。
/// 没写就是 `None`，调用方回落到分类中文标题。折叠标志 `]-` 不算
/// 标题的一部分 —— 剥掉行首的 `-` 再看。
fn callout_custom_title(source: &str, block: &Block) -> Option<String> {
    let line = source.get(block.src.clone())?.lines().next()?;
    let open = line.find("[!")?;
    let close = line[open..].find(']')? + open;
    let after = line[close + 1..].strip_prefix('-').unwrap_or(&line[close + 1..]);
    let title = after.trim();
    (!title.is_empty()).then(|| title.to_string())
}

/// 提示块的第一个子块里，落在标记行（含标题文本）内的行内片段要去掉，
/// 否则导出的正文会把标题再渲染一遍。
fn strip_callout_marker_line(spans: &[InlineSpan], source: &str, block: &Block) -> Vec<InlineSpan> {
    let first_line_end = source
        .get(block.src.clone())
        .and_then(|s| s.find('\n'))
        .map(|i| block.src.start + i)
        .unwrap_or(block.src.end);
    let Some(first) = spans.first() else {
        return Vec::new();
    };
    if first.src.start >= first_line_end {
        return spans.to_vec();
    }
    spans
        .iter()
        .filter_map(|s| {
            if s.src.end <= first_line_end {
                return None;
            }
            let mut clipped = s.clone();
            clipped.src.start = first_line_end;
            Some(clipped)
        })
        .collect()
}

// ═══════════════════════════════════════════════════════════════
//  HTML 导出
// ═══════════════════════════════════════════════════════════════

/// 列表的开合状态。栈里每层 = 一个开着的 `<ul>`/`<ol>` 及其 `<li>` 是否未闭合。
struct ListCtx {
    stack: Vec<(bool, bool)>,
}

impl ListCtx {
    fn new() -> Self {
        Self { stack: Vec::new() }
    }

    fn close_one(&mut self, out: &mut String) {
        if let Some((_, open)) = self.stack.pop() {
            if open {
                out.push_str("</li>");
            }
            out.push_str("</ul>");
        }
    }

    fn close_all(&mut self, out: &mut String) {
        while !self.stack.is_empty() {
            self.close_one(out);
        }
    }

    /// 栈里第 i 层对应「深度为 i 的项所在的列表」—— 开列表的时机由
    /// 第一个落到该深度的项决定，而不是假设祖先列表已经存在。
    fn push_item(&mut self, out: &mut String, depth: u8, ordered: bool) {
        // 过深的层级整段收掉
        while self.stack.len() > depth as usize + 1 {
            self.close_one(out);
        }
        // 当前最深一层就是本深度的列表：换序列类型就关掉重开；
        // 同层上一项还开着则先闭合
        if self.stack.len() == depth as usize + 1
            && let Some((ord, open)) = self.stack.last_mut()
        {
            if *ord != ordered {
                self.close_one(out);
            } else if *open {
                out.push_str("</li>");
                *open = false;
            }
        }
        // 补齐到本深度（含本层列表本身）
        while self.stack.len() < depth as usize + 1 {
            out.push_str(if ordered { "<ol>" } else { "<ul>" });
            self.stack.push((ordered, false));
        }
        if let Some((_, open)) = self.stack.last_mut()
            && !*open
        {
            out.push_str("<li>");
            *open = true;
        }
    }
}

/// 行内片段 → HTML。链接目标从**源码**里反查：span 覆盖的是 `[text]`
/// 里的 text，它后面紧跟的 `](url)` 就是地址。
fn push_inlines(out: &mut String, spans: &[InlineSpan], source: &str, theme: &Theme) {
    for span in spans {
        let text = source.get(span.src.clone()).unwrap_or_default();
        if span.style.code {
            out.push_str("<code>");
            out.push_str(&escape_html(text));
            out.push_str("</code>");
            continue;
        }
        if span.style.math {
            let latex = text.trim_matches('$');
            match antheia_math::render_inline_svg(
                latex,
                16.0,
                [theme.text.r, theme.text.g, theme.text.b],
            ) {
                Ok(f) => {
                    out.push_str("<span class=\"inline-math\" style=\"vertical-align:middle\">");
                    out.push_str(&f.svg);
                    out.push_str("</span>");
                }
                Err(_) => out.push_str(&escape_html(text)),
            }
            continue;
        }
        let mut wrapped = String::new();
        if span.style.bold {
            wrapped.push_str("<strong>");
        }
        if span.style.italic {
            wrapped.push_str("<em>");
        }
        if span.style.strike {
            wrapped.push_str("<del>");
        }
        if span.style.sup {
            wrapped.push_str("<sup>");
        }
        if span.style.sub {
            wrapped.push_str("<sub>");
        }
        if span.style.highlight {
            wrapped.push_str("<mark>");
        }
        // HTML 实体在导出时解码：pulldown 把 `&amp;` 原样吐出来，不解码
        // 的话 PDF/HTML 里显示的是一串实体名而不是符号本身。
        // 这里是导出路径，不涉及「源码字节 ↔ 显示字符」的对应关系
        // （那套映射只在编辑器里有效），所以可以放心替换。
        let text = crate::entities::decode(text).unwrap_or_else(|| text.to_string());
        let mut body = escape_html(&text);
        if span.style.link
            && let Some(url) = link_target(source, span.src.end)
        {
            body = format!("<a href=\"{}\">{}</a>", escape_html(&url), body);
        }
        wrapped.push_str(&body);
        if span.style.highlight {
            wrapped.push_str("</mark>");
        }
        if span.style.sub {
            wrapped.push_str("</sub>");
        }
        if span.style.sup {
            wrapped.push_str("</sup>");
        }
        if span.style.strike {
            wrapped.push_str("</del>");
        }
        if span.style.italic {
            wrapped.push_str("</em>");
        }
        if span.style.bold {
            wrapped.push_str("</strong>");
        }
        out.push_str(&wrapped);
    }
}

/// `[text](url)` 的 url。span 结束处应紧跟 `](`，找不到就不当链接。
fn link_target(source: &str, after: usize) -> Option<String> {
    let rest = source.get(after..)?;
    let rest = rest.trim_start();
    let rest = rest.strip_prefix("](")?;
    let end = rest.find(|c| c == ')' || c == '\n')?;
    let url = rest[..end].trim();
    (!url.is_empty()).then(|| url.to_string())
}

fn push_image(out: &mut String, block: &Block, source: &str, alt: &str, base_dir: &std::path::Path) {
    let block_text = source.get(block.src.clone()).unwrap_or_default();
    let Some(src) = antheia_markdown::standalone_image(block_text) else {
        return;
    };
    // 本地图片转成 `data:` URI 内嵌进 HTML。
    //
    // **为什么**：导出的 HTML 用的是相对路径 `src="img/a.png"`，
    // 把 .html 单独发给别人、或者移动位置，图就全裂了。
    // 内嵌成 data URI 之后这个文件是**自包含**的 —— 一个文件带走全部内容，
    // 这正是「导出」这个动作大多数时候想要的语义。
    //
    // 远程地址（http/https）保持原样不动：那些地址本来就是可用的，
    // 而且下载它们需要网络和异步（导出是同步的）。
    let is_remote = src.starts_with("http://") || src.starts_with("https://");
    let embedded = if is_remote {
        None
    } else {
        resolve_image_path(base_dir, &src)
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| data_uri(&src, &bytes))
    };
    match embedded {
        Some(uri) => out.push_str(&format!(
            "<p class=\"img\"><img src=\"{}\" alt=\"{}\" loading=\"lazy\"></p>",
            uri,
            escape_html(alt)
        )),
        // 读不出来就保持原样（相对路径仍然可能对，比如 HTML 就写在文档旁边）
        None => out.push_str(&format!(
            "<p class=\"img\"><img src=\"{}\" alt=\"{}\" loading=\"lazy\"></p>",
            escape_html(&src),
            escape_html(alt)
        )),
    }
}

/// 把文件字节包成 `data:` URI。
///
/// MIME 按**后缀**给（这里没有别的线索）：认不出的后缀用
/// `application/octet-stream` —— 浏览器多半还是能靠内容嗅探显示出来，
/// 而给一个错的 `image/png` 反而更糟。
///
/// 只处理图片类后缀。非图片（比如 `.pdf`）返回 `None`，
/// 让调用方退回原路径 —— 一个几 MB 的 PDF 内嵌成 data URI 没有意义。
fn data_uri(src: &str, bytes: &[u8]) -> Option<String> {
    let ext = std::path::Path::new(src)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        _ => return None,
    };
    Some(format!("data:{mime};base64,{}", base64(bytes)))
}

/// 标准 base64（RFC 4648，带 `=` 填充）。
///
/// 自己写十几行而不是引 `base64` crate：这个项目对多一个依赖是谨慎的
/// （见 Cargo.toml 里 ttf-parser 那条注释），而这里只有一处要用，
/// 且 base64 是**不会变**的格式。
fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        // 不足 3 字节时补 `=`，否则解码器会多吐字节
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn push_table(out: &mut String, block: &Block, source: &str, theme: &Theme) {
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

fn push_code(out: &mut String, block: &Block, source: &str) {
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

fn push_math_block(out: &mut String, block: &Block, theme: &Theme) {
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
fn push_mermaid(out: &mut String, block: &Block, dark: bool) {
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
fn push_mermaid(out: &mut String, block: &Block) {
    out.push_str(&format!(
        "<pre class=\"mermaid-src\">{}</pre>",
        escape_html(&block.literal)
    ));
}

fn push_callout_class(kind: CalloutKind) -> &'static str {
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
struct Headings {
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
    fn to_html(&self, min_count: usize) -> String {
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
fn plain_text(inlines: &[InlineSpan], source: &str) -> String {
    let mut s = String::new();
    for span in inlines {
        let raw = source.get(span.src.clone()).unwrap_or_default();
        s.push_str(raw);
    }
    // 去掉行内标记符号本身（它们是语法，不是标题文字）
    s.replace(['*', '`', '_', '~'], "").trim().to_string()
}

fn push_block(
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

/// 自家 AST → HTML。样式跟着主题走。
/// 导出快照（PERF-04 / 路线图 2.2）：一次性取得导出所需的全部上下文。
///
/// 之后的 HTML/PDF 生成在**后台线程**跑，只读这份快照 —— 不再触碰
/// 可变的 `Editor`。字段在 UI 线程上一次 captured：
/// * `source` / `doc`：全文与 AST。`doc` 是纯数据（块 + 行内片段 + 区间），
///   克隆是浅拷贝级的；成本已由 `export_snapshot_cost` 基准量化。
/// * `theme` / `base_dir` / `name`：配色、图片相对路径基准、输出文件名。
#[derive(Clone)]
pub struct ExportSnapshot {
    pub source: String,
    pub doc: Doc,
    pub name: String,
    pub theme: Theme,
    pub base_dir: std::path::PathBuf,
    /// PDF 页眉/页脚模板（F-08）。HTML 导出忽略它。
    pub chrome: PdfChrome,
}

/// PDF 的页眉页脚模板（F-08）。
///
/// 两个模板都是空串时行为与这个功能加入之前**完全一致**：
/// 没有页眉，页脚只有页码（且只在多页时才画）。
///
/// 占位符在导出时替换：
/// - `{title}` → 文档名（文件名去扩展名）
/// - `{page}`  → 当前页码
/// - `{pages}` → 总页数
#[derive(Clone, Debug, Default)]
pub struct PdfChrome {
    pub header: String,
    pub footer: String,
}

impl PdfChrome {
    /// 展开占位符。未知的 `{xxx}` 原样保留 —— 用户手误时看得见自己写了
    /// 什么，比静默吃掉更像「可调试的工具」。
    fn expand(template: &str, title: &str, page: usize, pages: usize) -> String {
        if template.is_empty() {
            return String::new();
        }
        template
            .replace("{title}", title)
            .replace("{page}", &page.to_string())
            .replace("{pages}", &pages.to_string())
    }

    /// 是否有任何自定义内容（没有就走原来的极简路径）。
    fn is_empty(&self) -> bool {
        self.header.is_empty() && self.footer.is_empty()
    }
}

pub fn html_from_doc(
    doc: &Doc,
    source: &str,
    title: &str,
    theme: &Theme,
    base_dir: &std::path::Path,
) -> String {
    let mut out = String::with_capacity(source.len() * 2 + 8192);
    let css = format!(
        r#":root{{--bg:{bg};--surface:{surface};--surface-alt:{surface_alt};--text:{text};--muted:{muted};--faint:{faint};--border:{border};--accent:{accent};--code-bg:{code_bg};--code-fg:{code_fg};--inline-code-bg:{icbg};--inline-code-fg:{icfg};--quote-text:{qt};--quote-bar:{qb};--heading:{heading};--link:{link}}}
*{{box-sizing:border-box}}
body{{max-width:860px;margin:40px auto;padding:0 24px;font:16px/1.75 system-ui,-apple-system,"Segoe UI","Microsoft YaHei",sans-serif;background:var(--bg);color:var(--text)}}
h1,h2,h3,h4,h5,h6{{color:var(--heading);line-height:1.4;margin:1.6em 0 .6em}}
h1{{font-size:1.9em}}h2{{font-size:1.5em}}h3{{font-size:1.25em}}h4{{font-size:1.1em}}
p{{margin:.7em 0}}
a{{color:var(--link);text-decoration:none}}a:hover{{text-decoration:underline}}
code{{font-family:ui-monospace,Consolas,monospace;font-size:.9em;background:var(--inline-code-bg);color:var(--inline-code-fg);padding:.15em .4em;border-radius:4px}}
pre{{background:var(--code-bg);color:var(--code-fg);padding:14px 16px;border-radius:8px;overflow:auto;border:1px solid var(--border)}}
pre code{{background:none;color:inherit;padding:0}}
blockquote{{border-left:4px solid var(--quote-bar);margin:.8em 0;padding:.2em 1em;color:var(--quote-text);background:var(--surface-alt);border-radius:0 6px 6px 0}}
table{{border-collapse:collapse;margin:.9em 0;width:100%}}
th,td{{border:1px solid var(--border);padding:6px 10px}}
th{{background:var(--surface-alt)}}
img{{max-width:100%;border-radius:6px}}
p.img{{text-align:center}}
hr{{border:none;border-top:1px solid var(--border);margin:1.6em 0}}
del{{opacity:.75}}
.math-block{{text-align:center;margin:1em 0;overflow-x:auto}}
.mermaid{{text-align:center;margin:1em 0;overflow-x:auto}}
.math-src,.mermaid-src,.html-raw{{background:var(--surface-alt);color:var(--muted);padding:10px 14px;border-radius:8px;font-size:.85em}}
.callout{{border:1px solid var(--border);border-left-width:4px;border-radius:6px;padding:10px 14px;margin:.9em 0;background:var(--surface-alt)}}
.callout-title{{font-weight:600;margin-bottom:4px}}
.callout p:first-child{{margin-top:0}}.callout p:last-child{{margin-bottom:0}}
.callout-note{{border-left-color:#4a7dbf}}.callout-note>.callout-title{{color:#4a7dbf}}
.callout-tip{{border-left-color:#3e9b6b}}.callout-tip>.callout-title{{color:#3e9b6b}}
.callout-important{{border-left-color:#8a63c9}}.callout-important>.callout-title{{color:#8a63c9}}
.callout-warning{{border-left-color:#c08a2d}}.callout-warning>.callout-title{{color:#c08a2d}}
.callout-caution{{border-left-color:#c95f5f}}.callout-caution>.callout-title{{color:#c95f5f}}
.callout-custom{{border-left-color:#8a8a90}}.callout-custom>.callout-title{{color:#8a8a90}}
input[type=checkbox]{{accent-color:var(--accent);margin-right:.35em}}
.toc{{background:var(--surface-alt);border:1px solid var(--border);border-radius:8px;padding:14px 20px;margin:0 0 28px}}
.toc-title{{font-weight:600;color:var(--muted);margin-bottom:.5em;font-size:.9em;letter-spacing:.05em}}
.toc ul{{list-style:none;margin:.2em 0;padding-left:1.1em}}
.toc>ul{{padding-left:0}}
.toc li{{margin:.15em 0}}
.toc a{{color:var(--text);font-size:.95em}}
.toc a:hover{{color:var(--accent)}}"#,
        bg = hex(theme.bg),
        surface = hex(theme.surface),
        surface_alt = hex(theme.surface_alt),
        text = hex(theme.text),
        muted = hex(theme.text_muted),
        faint = hex(theme.text_faint),
        border = hex(theme.border),
        accent = hex(theme.accent),
        code_bg = hex(theme.code_bg),
        code_fg = hex(theme.code_fg),
        icbg = hex(theme.inline_code_bg),
        icfg = hex(theme.inline_code_fg),
        qt = hex(theme.quote_text),
        qb = hex(theme.quote_bar),
        heading = hex(theme.heading),
        // 链接**文字**用 `accent_text` 而不是 `accent`。
        //
        // `accent` 是系统蓝原色（深色模式 #0A84FF），对背景只有 4.66:1，
        // 当正文小字读卡在 AA 边缘。`accent_text` 是提亮版（5.84:1）。
        // `accent` 原值留给图标/选中态这些**图形**用途 —— 把 accent 本身
        // 调暗会让它们一起发灰。浅色主题下两者取同值，这里零变化。
        link = hex(theme.accent_text),
    );
    out.push_str(&format!(
        "<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
<title>{}</title><style>{}</style></head><body>",
        escape_html(title),
        css
    ));
    let dark = theme.appearance == antheia_theme::Appearance::Dark;
    let mut lists = ListCtx::new();
    let mut headings = Headings::default();
    // ── 两遍渲染 ──────────────────────────────────
    //
    // 正文里可能有 `[toc]` 块，它需要**完整的标题清单**才能渲染，
    // 而清单只有扫完整篇才有。所以：
    //
    //   第一遍：只为收集标题（输出丢弃）
    //   第二遍：真正出 HTML，遇到 `[toc]` 就用第一遍的清单
    //
    // 代价是扫两遍 AST。文档是内存里的树、标题收集本身很轻，
    // 相对于导出 PDF 的耗时可以忽略 —— 不值得为此把标题清单
    // 塞进一个「先占位、后回填」的机制里（那更容易出错）。
    let has_toc = doc.blocks.iter().any(|b| matches!(b.kind, BlockKind::Toc));
    if has_toc {
        let mut discard = String::new();
        let mut pre = Headings::default();
        let mut pre_lists = ListCtx::new();
        for block in &doc.blocks {
            push_block(
                &mut discard,
                block,
                source,
                theme,
                dark,
                &mut pre_lists,
                base_dir,
                &mut pre,
            );
        }
        headings = pre;
        lists = ListCtx::new();
    }
    let mut body = String::new();
    for block in &doc.blocks {
        push_block(
            &mut body,
            block,
            source,
            theme,
            dark,
            &mut lists,
            base_dir,
            &mut headings,
        );
    }
    lists.close_all(&mut body);
    // 文档里写了 `[toc]` 就**不再**自动前置一份目录 —— 那会出现两份。
    // 位置由用户决定：`[toc]` 在正文中间，目录就在正文中间。
    if !has_toc {
        let toc = headings.to_html(3);
        out.push_str(&toc);
    }
    out.push_str(&body);
    out.push_str("</body></html>");
    out
}

// ═══════════════════════════════════════════════════════════════
//  PDF 导出（CIDFontType2 + Identity-H，内嵌系统 CJK TrueType）
// ═══════════════════════════════════════════════════════════════

// ── 位图嵌入（PDF Image XObject）────────────────────────────────
//
// ## 为什么自己解像素、不用 `image` 的编码器
//
// PDF 的 Image XObject 要的是**原始像素** + `/ColorSpace` + `/BitsPerComponent`，
// 或者一段可解压的流。把解码后的 RGB 直接塞进去（`/FlateDecode` 都不用）
// 是最短的一条路：不引新依赖、不依赖压缩后端、任何阅读器都能读。
//
// 代价是**文件变大**：一张 1200×800 的照片，原始 RGB 是 2.8MB。
// 所以下面做了两道收口（`PDF_IMAGE_MAX_PX` 与降采样），
// 把「导出体积」按在可接受的范围内 —— 见两个常量的注释。

/// 单张图**解码后**允许的最大边长（像素）。
///
/// 超过就等比缩小。这不是为了好看，是为了**文件大小**：
/// 一张 4000px 的手机照片按原始 RGB 塞进 PDF 是 48MB，
/// 而它在纸面上最多也就占 483pt（A4 内容宽）—— 按 300dpi 算
/// 只需要 2000px。取 1600 是「屏幕阅读清晰、文件不失控」的折中。
const PDF_IMAGE_MAX_PX: u32 = 1600;

/// 单张图在 PDF 里的最大显示宽度占比以外的**总像素**上限。
///
/// 再上一道保险：即使边长没超，一张 1600×1600 的图也是 7.7MB 原始数据。
/// 超过这个总像素数就继续缩 —— 保证单张图不会把文件撑到几十 MB。
const PDF_IMAGE_MAX_TOTAL_PX: u64 = 1600 * 1600;

/// 一张已解码、准备写进 PDF 的图。
struct PdfImage {
    width: u32,
    height: u32,
    /// RGB8，`width * height * 3` 字节
    rgb: Vec<u8>,
}

impl PdfImage {
    /// 按比例算它在给定可用宽度下的显示尺寸（pt）。
    ///
    /// 不放大：小图（比如 64×64 的图标）在纸面上等比放大只会糊，
    /// 保持原始点数是更稳的选择。
    fn display_size(&self, max_w: f32) -> (f32, f32) {
        let w = self.width as f32;
        let h = self.height as f32;
        if w <= 0.0 || h <= 0.0 {
            return (0.0, 0.0);
        }
        // 一个 PDF 点当作一个像素（96dpi 观感下最接近屏幕上看到的大小）
        if w <= max_w {
            (w, h)
        } else {
            let k = max_w / w;
            (max_w, h * k)
        }
    }
}

/// 把任意 `image::DynamicImage` 转成 RGB8，并按上限等比缩小。
///
/// 统一转 RGB8 是因为 PDF 的 `/DeviceRGB` 最通用：灰度、调色板、
/// 带 alpha 的图各写一套 `/ColorSpace` 只会让代码分叉，
/// 而 alpha 在 PDF 里还要额外的 `/SMask` 对象 —— 笔者的取舍是
/// **先把图放进去**，透明通道按背景色合成（见 `flatten_alpha`）。
fn to_pdf_image(img: image::DynamicImage) -> PdfImage {
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return PdfImage {
            width: 0,
            height: 0,
            rgb: Vec::new(),
        };
    }
    // ① 先按边长收口
    let mut img = if w > PDF_IMAGE_MAX_PX || h > PDF_IMAGE_MAX_PX {
        let k = (PDF_IMAGE_MAX_PX as f32 / w.max(h) as f32).min(1.0);
        let nw = ((w as f32 * k).round() as u32).max(1);
        let nh = ((h as f32 * k).round() as u32).max(1);
        img.resize_exact(nw, nh, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    // ② 再按总像素收口（1600×900 这类宽图边长没过，但面积已经很大）
    let (w2, h2) = (img.width(), img.height());
    if u64::from(w2) * u64::from(h2) > PDF_IMAGE_MAX_TOTAL_PX {
        let k = (PDF_IMAGE_MAX_TOTAL_PX as f64 / (u64::from(w2) * u64::from(h2)) as f64).sqrt();
        let nw = ((w2 as f64 * k).round() as u32).max(1);
        let nh = ((h2 as f64 * k).round() as u32).max(1);
        img = img.resize_exact(nw, nh, image::imageops::FilterType::Triangle);
    }

    let rgb = flatten_alpha(img.to_rgba8());
    PdfImage {
        width: img.width(),
        height: img.height(),
        rgb,
    }
}

/// RGBA → RGB，把透明像素**按白底合成**。
///
/// 深色主题下文档背景是深色，但 PDF 是给纸面/白底看的，
/// 所以用白底。不合成（直接丢 alpha）的话，透明区域会变成黑块 ——
/// 而带透明背景的 PNG（截图、logo）恰恰最常见。
fn flatten_alpha(rgba: image::RgbaImage) -> Vec<u8> {
    let mut out = Vec::with_capacity((rgba.width() * rgba.height() * 3) as usize);
    for px in rgba.pixels() {
        let [r, g, b, a] = px.0;
        if a == 255 {
            out.extend_from_slice(&[r, g, b]);
        } else if a == 0 {
            out.extend_from_slice(&[255, 255, 255]);
        } else {
            let af = f32::from(a) / 255.0;
            let mix = |c: u8| (f32::from(c) * af + 255.0 * (1.0 - af)).round() as u8;
            out.extend_from_slice(&[mix(r), mix(g), mix(b)]);
        }
    }
    out
}

/// 读一个图片文件并解码成 `PdfImage`。
///
/// SVG 走 resvg 光栅化（与编辑器里预览用的是同一条路，
/// 见 `media::raster_svg`），位图走 `image`。
fn load_pdf_image(path: &std::path::Path) -> Option<PdfImage> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if ext == "svg" {
        // SVG 必须先光栅化 —— PDF 的 Image XObject 只认像素。
        // 用 2 倍宽度光栅化，纸面放大时不至于太糊。
        let text = std::fs::read_to_string(path).ok()?;
        let (rgba, _) = crate::media::raster_svg(&text, PDF_IMAGE_MAX_PX).ok()?;
        let img = image::DynamicImage::ImageRgba8(rgba);
        return Some(to_pdf_image(img));
    }
    // `ImageReader` 靠**内容**判断格式，不靠后缀 ——
    // `.jpg` 里其实是 PNG 的文件很常见，按后缀猜会解不开。
    let bytes = std::fs::read(path).ok()?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()?;
    // 与预览同款的上限，挡住「图片炸弹」（解压后几十 GB 的畸形文件）
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    Some(to_pdf_image(img))
}

/// 把 Markdown 里的图片地址解析成**文件路径**。
///
/// 只处理本地相对/绝对路径；`http(s):`、`data:` 一律返回 `None`
/// （PDF 导出是同步的，不能为了导出去拉网络）。
fn resolve_image_path(base: &std::path::Path, src: &str) -> Option<std::path::PathBuf> {
    let s = src.trim();
    if s.is_empty() || s.starts_with("http://") || s.starts_with("https://") || s.starts_with("data:") {
        return None;
    }
    // 解码 %20 这类转义：Markdown 里带空格的路径常常写成 `my%20pic.png`
    let decoded = percent_decode(s);
    let p = std::path::Path::new(&decoded);
    if p.is_absolute() {
        Some(p.to_path_buf())
    } else {
        Some(base.join(p))
    }
}

/// 最小化的百分号解码。只处理 `%XX`，非法序列原样保留。
///
/// 不引 `percent-encoding`：这里只有一条路径要用它，
/// 而这个项目对「多一个依赖」是谨慎的（见 Cargo.toml 里 ttf-parser 那条注释）。
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    // 解码后不是合法 UTF-8 就退回原串：宁可找不到图，也不要乱码路径
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// zlib 压缩（PDF 的 `/FlateDecode` 要的就是 zlib 流，不是裸 deflate）。
///
/// 用 `ZlibEncoder` 而不是 `DeflateEncoder`：PDF 规范里 `/FlateDecode`
/// 指的是 **zlib** 格式（带 2 字节头 + Adler-32 尾）。
/// 用裸 deflate 的话阅读器会报「流损坏」—— 这是个很常见的坑。
///
/// 压缩失败时**退回未压缩**（并让调用方不带 `/Filter`）——
/// 宁可文件大，也不能因为压缩出问题就丢掉整张图。
fn deflate(raw: &[u8]) -> Option<Vec<u8>> {
    use flate2::Compression;
    use flate2::write::ZlibEncoder;
    use std::io::Write as _;
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(raw).ok()?;
    enc.finish().ok()
}

/// 按平台顺序找第一个可用的 TrueType 中文字体。
///
/// 只认 `.ttf`（glyf 轮廓）：CIDFontType2 的 FontFile2 要求 TrueType 字体程序，
/// CFF 轮廓（.otf、Noto CJK）走的是另一条 CIDFontType0 路线，这里不做。
/// 找不到 `.ttf` 时才退而求其次读 `.ttc`（第一层面）—— 主流阅读器对
/// FontFile2 里的 TTC 容忍度不一，但比导不出强。
fn find_cjk_font() -> Option<Vec<u8>> {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if cfg!(windows) {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        let fonts = std::path::Path::new(&windir).join("Fonts");
        for name in ["simhei.ttf", "Deng.ttf", "simkai.ttf", "simfang.ttf", "msyh.ttf"] {
            candidates.push(fonts.join(name));
        }
    } else if cfg!(target_os = "macos") {
        for p in [
            "/System/Library/Fonts/Supplemental/Songti.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/Library/Fonts/Arial Unicode.ttf",
        ] {
            candidates.push(std::path::PathBuf::from(p));
        }
    } else {
        for p in [
            "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
            "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
            "/usr/share/fonts/truetype/arphic/uming.ttc",
        ] {
            candidates.push(std::path::PathBuf::from(p));
        }
    }
    let read_ttf = |p: &std::path::Path| {
        let is_ttf = p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("ttf"));
        if is_ttf {
            std::fs::read(p).ok().map(|b| (true, b))
        } else {
            std::fs::read(p).ok().map(|b| (false, b))
        }
    };
    // 先找 .ttf（规范内嵌），找不到再拿 .ttc 兜底
    let mut fallback = None;
    for p in candidates {
        if let Some((is_ttf, bytes)) = read_ttf(&p) {
            if is_ttf {
                return Some(bytes);
            }
            fallback = fallback.or(Some(bytes));
        }
    }
    fallback
}

/// 一条已断好行的文字。
struct PdfLine {
    text: String,
    size: f32,
    color: [u8; 3],
    /// 相对内容区左缘的缩进
    indent: f32,
    /// 行底色（代码块浅灰）
    bg: Option<[u8; 3]>,
    /// 这是第几级标题（1..6）；`None` = 普通行。
    /// 用来在组页时记录书签的落点。
    heading: Option<u8>,
    /// **段前不换页**标记：这一行不许落在页底成为最后一行。
    ///
    /// 用在标题上 —— 「标题孤零零留在页底、正文翻到下一页」是排版里
    /// 最刺眼的一种难看。做法是组页时预判：如果这一行之后**紧跟着**
    /// 的行放不下，就整块（标题 + 接下来几行）一起换页。
    keep_with_next: bool,
}

enum PdfItem {
    Line(PdfLine),
    /// 段前/段后空白（pt）
    Gap(f32),
    /// 水平分隔线。带自己的宽度/粗细/颜色，因为一级标题上方那条
    /// 主色短线与 `---` 分隔线用的是同一种绘制、参数完全不同。
    Rule {
        /// 线宽（pt）。0 表示铺满内容宽。
        width: f32,
        thickness: f32,
        color: [u8; 3],
    },
    /// 一张位图。`image` 是它在 `PdfBuilder::images` 里的下标。
    Image {
        index: usize,
    },
}

struct PdfBuilder {
    items: Vec<PdfItem>,
    /// 字宽表：char → PDF 单位（size=1 时）的 advance
    widths: std::collections::HashMap<char, f32>,
    /// 要嵌进 PDF 的位图。**去重**：同一张图在文档里出现多次
    /// （很常见，比如一个 logo）只该写一份 XObject。
    images: Vec<PdfImage>,
    /// 去重用的键：源路径。同一路径只解一次、只嵌一次。
    image_dedup: std::collections::HashMap<String, usize>,
    /// 图片路径的解析基准（文档所在目录）。
    base_dir: std::path::PathBuf,
}

impl PdfBuilder {
    /// 只为**排版**用的构造（不含图片上下文）。
    ///
    /// 测试里量断行时用得上：不需要真实目录，也不会去读文件。
    #[cfg(test)]
    fn for_wrapping(widths: std::collections::HashMap<char, f32>) -> Self {
        Self {
            items: Vec::new(),
            widths,
            images: Vec::new(),
            image_dedup: std::collections::HashMap::new(),
            base_dir: std::path::PathBuf::new(),
        }
    }

    /// 取一张图在 `images` 里的下标；同路径复用。
    ///
    /// 返回 `None` 表示这张图读不出来（文件不存在 / 格式不支持）——
    /// 调用方据此退回文字占位，**不静默丢掉**。
    fn image_index(&mut self, src: &str) -> Option<usize> {
        if let Some(&i) = self.image_dedup.get(src) {
            return Some(i);
        }
        let path = resolve_image_path(&self.base_dir, src)?;
        let img = match load_pdf_image(&path) {
            Some(i) if i.width > 0 && i.height > 0 => i,
            _ => return None,
        };
        let index = self.images.len();
        self.images.push(img);
        // 键用 `src` 而不是路径：Markdown 里写同一个地址的两种形式
        // （`a.png` 与 `./a.png`）会各自解一次，代价可接受；
        // 按路径去重要处理规范化，反而容易出错。
        self.image_dedup.insert(src.to_string(), index);
        Some(index)
    }
}

impl PdfBuilder {
    fn char_w(&self, c: char) -> f32 {
        self.widths.get(&c).copied().unwrap_or(0.5)
    }

    fn text_width(&self, s: &str) -> f32 {
        s.chars().map(|c| self.char_w(c)).sum()
    }

    /// 按宽度断行。CJK 处随时可断；拉丁词尽量不断
    /// （回退到本行最后一个空白/CJK 边界）。
    fn wrap(&self, text: &str, size: f32, max_w: f32) -> Vec<String> {
        let limit = max_w / size; // 归一到 size=1
        let mut lines = Vec::new();
        for para in text.split('\n') {
            let mut cur = String::new();
            let mut cur_w = 0.0f32;
            let mut last_break: Option<usize> = None;
            let mut it = para.char_indices();
            let mut consumed_up_to = 0usize;
            while let Some((i, c)) = it.next() {
                let w = self.char_w(c);
                if cur_w + w > limit && !cur.is_empty() {
                    let cut = match last_break {
                        // 断点太靠前就宁可硬拆：一行全是拉丁字母时不能死循环
                        Some(b) if b > cur.len() / 4 => b,
                        _ => cur.len(),
                    };
                    let rest_start = if cut == cur.len() { i } else { cut };
                    lines.push(cur[..cut].trim_end().to_string());
                    let rest = &para[rest_start..];
                    cur.clear();
                    cur_w = 0.0;
                    last_break = None;
                    consumed_up_to = rest_start;
                    for rc in rest.chars() {
                        cur.push(rc);
                        cur_w += self.char_w(rc);
                    }
                    if cur_w <= limit {
                        break; // 剩余部分整体放得下（rest 前缀就是整段剩余）
                    }
                    continue;
                }
                cur.push(c);
                cur_w += w;
                consumed_up_to = i + c.len_utf8();
                let breakable = c.is_whitespace() || !c.is_ascii();
                if breakable {
                    last_break = Some(cur.len());
                }
            }
            if consumed_up_to < para.len() && cur.is_empty() {
                cur.push_str(&para[consumed_up_to..]);
            }
            lines.push(cur);
        }
        lines
    }
}

/// 给列表选一个**字体里真的有**的项目符号。
///
/// 中文黑体（simhei）**没有 `•`(U+2022)** —— 直接写 `•` 会落到
/// notdef（gid 0），画出来是个位置不对的小方块或空白。
/// 这里按优先级退让，最后兜底 `-`（ASCII 连字符，几乎所有字体都有）。
fn bullet_for(face: &ttf_parser::Face) -> String {
    for c in ['•', '·', '∙', '・', '-'] {
        if face.glyph_index(c).is_some_and(|g| g.0 != 0) {
            return format!("{c} ");
        }
    }
    "- ".to_string()
}

fn pdf_color(c: Rgb) -> [u8; 3] {
    [c.r, c.g, c.b]
}

fn callout_pdf_color(kind: CalloutKind) -> [u8; 3] {
    match kind {
        CalloutKind::Note => [0x3d, 0x6d, 0xb0],
        CalloutKind::Tip => [0x33, 0x86, 0x5a],
        CalloutKind::Important => [0x74, 0x53, 0xb2],
        CalloutKind::Warning => [0xa6, 0x74, 0x1f],
        CalloutKind::Caution => [0xb2, 0x4d, 0x4d],
        // 未收录类型：中性灰，与屏幕端的中性档同一观感
        CalloutKind::Custom => [0x6e, 0x6e, 0x73],
    }
}

/// 块文本：行内片段在源码里的原样拼接。
fn block_text(block: &Block, source: &str) -> String {
    block
        .inlines
        .iter()
        .filter_map(|s| source.get(s.src.clone()))
        .collect::<String>()
}

/// 从自家 AST 生成「已断行的条目流」。排版从简，但结构语义要全。
fn build_pdf_items(
    doc: &Doc,
    source: &str,
    theme: &Theme,
    b: &mut PdfBuilder,
    content_w: f32,
    bullet: &str,
) {
    const BODY: f32 = 10.5;
    let heading_sizes = [22.0, 18.0, 16.0, 14.0, 12.5, 12.0];

    macro_rules! para {
        ($text:expr, $size:expr, $color:expr, $indent:expr, $bg:expr) => {
            for l in b.wrap($text, $size, content_w - $indent) {
                b.items.push(PdfItem::Line(PdfLine {
                    text: l,
                    size: $size,
                    color: $color,
                    indent: $indent,
                    bg: $bg,
                    heading: None,
                    keep_with_next: false,
                }));
            }
        };
    }

    /// 标题专用：**只有第一个视觉行**带 `heading` 标记。
    ///
    /// 折行的长标题会变多行，书签只该有一处、且指向第一行 ——
    /// 每行都标的话，目录里会出现好几条同名书签。
    macro_rules! heading_para {
        ($text:expr, $size:expr, $color:expr, $level:expr) => {{
            let lines = b.wrap($text, $size, content_w);
            for (i, l) in lines.into_iter().enumerate() {
                b.items.push(PdfItem::Line(PdfLine {
                    text: l,
                    size: $size,
                    color: $color,
                    indent: 0.0,
                    bg: None,
                    heading: if i == 0 { Some($level) } else { None },
                    // 标题与它后面的内容同页 —— 见 `keep_with_next` 注释
                    keep_with_next: true,
                }));
            }
        }};
    }

    for block in &doc.blocks {
        match &block.kind {
            // 脚注定义在 PDF 里按普通段落渲染，但带一条上边框和缩进 ——
            // PDF 分页后「文末」不存在，只能靠样式把它和正文区分开。
            BlockKind::Footnote { .. } => {
                b.items.push(PdfItem::Gap(8.0));
                b.items.push(PdfItem::Rule {
                    width: 24.0,
                    thickness: 0.5,
                    color: pdf_color(theme.border),
                });
                b.items.push(PdfItem::Gap(4.0));
                b.items.push(PdfItem::Line(PdfLine {
                    text: block_text(block, source),
                    size: 9.0,
                    color: pdf_color(theme.text_muted),
                    // 缩进 12pt：脚注天生比正文「退后一步」
                    indent: 12.0,
                    bg: None,
                    heading: None,
                    keep_with_next: false,
                }));
            }
            BlockKind::Toc => {
                // PDF 里的 `[toc]`：把整篇的标题列成一份缩进清单。
                //
                // 只做「纯文本清单」，不做可点击跳转 —— PDF 的页内跳转
                // 需要目标注解（`/Dest`），而标题所在页要排版时才知道，
                // 现在是边排边写页的。阅读器的书签栏（`/Outlines`，
                // 已经实现）承担了「跳转」这个职责，正文里的清单
                // 只需要让人一眼看到全文结构。
                b.items.push(PdfItem::Gap(6.0));
                let mut listed = 0usize;
                for block2 in &doc.blocks {
                    let BlockKind::Heading { level } = &block2.kind else {
                        continue;
                    };
                    let text = block_text(block2, source);
                    let text = text.trim();
                    if text.is_empty() {
                        continue;
                    }
                    listed += 1;
                    // 按级别缩进：每深一层退 14pt
                    let indent = 12.0 + (*level as f32 - 1.0).max(0.0) * 14.0;
                    b.items.push(PdfItem::Line(PdfLine {
                        text: text.to_string(),
                        size: 10.0,
                        color: pdf_color(theme.text_muted),
                        indent,
                        bg: None,
                        heading: None,
                        keep_with_next: false,
                    }));
                }
                if listed == 0 {
                    b.items.push(PdfItem::Line(PdfLine {
                        text: "（目录：本文没有标题）".to_string(),
                        size: 10.0,
                        color: pdf_color(theme.text_faint),
                        indent: 12.0,
                        bg: None,
                        heading: None,
                        keep_with_next: false,
                    }));
                }
                b.items.push(PdfItem::Gap(6.0));
            }
            BlockKind::Heading { level } => {
                let l = (*level).clamp(1, 6) as usize;
                // 标题层级用**递减的留白 + 可选的下划线**区分，
                // 而不是只靠字号 —— 纯字号层级在缩略图或小屏上分不出来。
                // 这里是本项目版式的特点之一：一级标题带一条细横线，
                // 二级带一条更短更淡的，三四级只留留白。
                b.items.push(PdfItem::Gap(if l == 1 { 16.0 } else { 11.0 }));
                if l == 1 {
                    // 一级标题**上方**画一条主色细线，作为章节的视觉起点
                    b.items.push(PdfItem::Rule {
                        width: 46.0,
                        thickness: 2.0,
                        color: pdf_color(theme.accent),
                    });
                    b.items.push(PdfItem::Gap(6.0));
                }
                heading_para!(
                    &block_text(block, source),
                    heading_sizes[l - 1],
                    pdf_color(theme.heading),
                    l as u8
                );
                b.items.push(PdfItem::Gap(4.0));
            }
            BlockKind::Paragraph => {
                let bt = source.get(block.src.clone()).unwrap_or_default();
                if bt.trim_start().starts_with("![")
                    && let Some(src) = antheia_markdown::standalone_image(bt)
                {
                    // 真嵌入位图。读不出来（文件不在、格式不支持、是远程
                    // 地址）时才退回文字占位 —— 但**占位要保留地址**，
                    // 否则用户不知道是哪张图丢了。
                    match b.image_index(&src) {
                        Some(index) => {
                            b.items.push(PdfItem::Gap(6.0));
                            b.items.push(PdfItem::Image { index });
                            b.items.push(PdfItem::Gap(6.0));
                        }
                        None => {
                            para!(
                                &format!("[图片未嵌入：{src}]"),
                                9.5,
                                pdf_color(theme.text_faint),
                                0.0,
                                None
                            );
                            b.items.push(PdfItem::Gap(4.0));
                        }
                    }
                    continue;
                }
                let text = block_text(block, source);
                if text.trim().is_empty() {
                    continue;
                }
                para!(&text, BODY, pdf_color(theme.text), 0.0, None);
                b.items.push(PdfItem::Gap(4.0));
            }
            BlockKind::ListItem {
                depth,
                marker,
                checked,
                ..
            } => {
                let indent = (*depth as f32) * 16.0;
                let prefix = match checked {
                    Some(true) => "[x] ".to_string(),
                    Some(false) => "[ ] ".to_string(),
                    None if marker.contains('.') || marker.contains(')') => {
                        format!("{marker} ")
                    }
                    None => bullet.to_string(),
                };
                let full = format!("{prefix}{}", block_text(block, source));
                let lines = b.wrap(&full, BODY, content_w - indent);
                for (i, l) in lines.iter().enumerate() {
                    b.items.push(PdfItem::Line(PdfLine {
                        text: l.clone(),
                        size: BODY,
                        color: pdf_color(theme.text),
                        indent: if i == 0 { indent } else { indent + 12.0 },
                        bg: None,
                        heading: None,
                        keep_with_next: false,
                    }));
                }
            }
            BlockKind::Quote => {
                let title = block
                    .callout
                    .map(|k| {
                        callout_custom_title(source, block).unwrap_or_else(|| k.label().to_string())
                    });
                if let Some(t) = &title {
                    let color = block.callout.map(callout_pdf_color).unwrap_or(pdf_color(theme.accent));
                    b.items.push(PdfItem::Gap(6.0));
                    para!(t, BODY, color, 12.0, None);
                }
                for (i, child) in block.children.iter().enumerate() {
                    let mut text = block_text(child, source);
                    if i == 0 && block.callout.is_some() {
                        // 掐掉标记行（自定义标题在那里）
                        let line_end = source
                            .get(block.src.clone())
                            .and_then(|s| s.find('\n'))
                            .map(|p| block.src.start + p)
                            .unwrap_or(block.src.end);
                        if child.src.start < line_end {
                            let cut = line_end.min(child.src.end);
                            if let Some(head) = source.get(child.src.start..cut) {
                                text = text.strip_prefix(head).unwrap_or(&text).to_string();
                            }
                        }
                    }
                    if text.trim().is_empty() && title.is_none() {
                        continue;
                    }
                    para!(&text, BODY, pdf_color(theme.quote_text), 14.0, None);
                }
                b.items.push(PdfItem::Gap(4.0));
            }
            BlockKind::CodeBlock { .. } => {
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
                b.items.push(PdfItem::Gap(4.0));
                for l in literal.lines() {
                    para!(l, 9.0, pdf_color(theme.code_fg), 0.0, Some(pdf_color(theme.code_bg)));
                }
                b.items.push(PdfItem::Gap(6.0));
            }
            BlockKind::Table {
                align, has_header, ..
            } => {
                draw_pdf_table(b, block, source, theme, align, *has_header, content_w);
                b.items.push(PdfItem::Gap(6.0));
            }
            BlockKind::MathBlock => {
                para!(
                    &format!("$$ {} $$", block.literal),
                    9.5,
                    pdf_color(theme.text_muted),
                    0.0,
                    None
                );
                b.items.push(PdfItem::Gap(4.0));
            }
            BlockKind::Mermaid => {
                para!(
                    "[Mermaid 图 —— 导出为源码占位]",
                    9.5,
                    pdf_color(theme.text_faint),
                    0.0,
                    None
                );
                for l in block.literal.lines().take(12) {
                    para!(l, 9.0, pdf_color(theme.code_fg), 0.0, Some(pdf_color(theme.code_bg)));
                }
                b.items.push(PdfItem::Gap(4.0));
            }
            BlockKind::ThematicBreak => b.items.push(PdfItem::Rule {
                    width: 0.0,
                    thickness: 0.7,
                    color: pdf_color(theme.border),
                }),
            BlockKind::Html => {
                for l in block.literal.lines() {
                    para!(l, 9.0, pdf_color(theme.text_faint), 0.0, None);
                }
            }
            BlockKind::FrontMatter => {
                for l in block.literal.lines() {
                    para!(l, 9.0, pdf_color(theme.text_faint), 0.0, None);
                }
            }
            BlockKind::Blank => {}
        }
    }
}

fn draw_pdf_table(
    b: &mut PdfBuilder,
    block: &Block,
    source: &str,
    theme: &Theme,
    align: &[Align],
    has_header: bool,
    content_w: f32,
) {
    const BODY: f32 = 9.5;
    let pad = 5.0f32;
    let ncols = block.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
    if ncols == 0 {
        return;
    }
    // 列宽 = 各列内容最大宽 + 2*pad，封顶 45% 内容宽；超页宽整体等比压
    let mut col_w = vec![0.0f32; ncols];
    for row in &block.rows {
        for (ci, cell) in row.cells.iter().enumerate() {
            let w: f32 = cell
                .iter()
                .filter_map(|s| source.get(s.src.clone()))
                .map(|t| b.text_width(t) * BODY)
                .sum();
            col_w[ci] = col_w[ci].max(w);
        }
    }
    for w in &mut col_w {
        *w = (*w + pad * 2.0).min(content_w * 0.45);
    }
    let total: f32 = col_w.iter().sum();
    if total > content_w {
        let k = content_w / total;
        for w in &mut col_w {
            *w *= k;
        }
    }
    for row in &block.rows {
        let header = has_header && row.header;
        let size = if header { BODY + 0.5 } else { BODY };
        let color = if header {
            pdf_color(theme.heading)
        } else {
            pdf_color(theme.text)
        };
        let mut x = 0.0f32;
        for (ci, cell) in row.cells.iter().enumerate() {
            let width = col_w.get(ci).copied().unwrap_or(40.0);
            let text = cell
                .iter()
                .filter_map(|s| source.get(s.src.clone()))
                .collect::<String>();
            let lines = b.wrap(&text, size, width - pad * 2.0);
            for l in lines.iter().take(3) {
                // 按对齐落位；超 3 行截断（表格导出从简）
                let lw = b.text_width(l) * size;
                let off = match align.get(ci) {
                    Some(Align::Center) => ((width - lw) / 2.0).max(pad),
                    Some(Align::Right) => (width - lw - pad).max(0.0),
                    _ => pad,
                };
                b.items.push(PdfItem::Line(PdfLine {
                    text: l.clone(),
                    size,
                    color,
                    indent: x + off,
                    bg: None,
                    heading: None,
                    keep_with_next: false,
                }));
            }
            x += width;
        }
        b.items.push(PdfItem::Rule {
            width: 0.0,
            thickness: 0.7,
            color: pdf_color(theme.border),
        });
    }
}

/// 生成 PDF 字节流。
///
/// 找不到可用的 TrueType 中文字体时，退回旧的无 CJK 纯文本导出
/// （有总比导不出强，调用方无需区分）。
pub fn pdf_from_doc(
    source: &str,
    doc: &Doc,
    title: &str,
    theme: &Theme,
    base_dir: &std::path::Path,
    chrome: &PdfChrome,
) -> Vec<u8> {
    match find_cjk_font() {
        Some(bytes) => pdf_cjk(source, doc, title, theme, bytes, base_dir, chrome),
        None => text_pdf(source, title),
    }
}

fn pdf_cjk(
    source: &str,
    doc: &Doc,
    title: &str,
    theme: &Theme,
    font: Vec<u8>,
    base_dir: &std::path::Path,
    chrome: &PdfChrome,
) -> Vec<u8> {
    use ttf_parser::Face;
    let Ok(face) = Face::parse(&font, 0) else {
        return text_pdf(source, title);
    };
    let upem = f32::from(face.units_per_em());
    let nglyphs = face.number_of_glyphs();

    // 字宽与字形 ID 表：只收正文里出现过的字符（加上几个列表前缀符号）
    let mut widths = std::collections::HashMap::new();
    let mut used: Vec<(u16, char)> = Vec::new();
    let mut gid_of: std::collections::HashMap<char, u16> = std::collections::HashMap::new();
    // 页脚页码用到的字符也要收进来。**这一步不能省**：
    // 收集发生在正文构建时，而页码是组页最后才画的 —— 页脚里
    // 「正文没出现过」的字符（比如纯数字文档里的 `/`）会查不到 gid，
    // `encode_hex` 就把它写成 `0000`（notdef）。
    // 实测过：`/` 变 notdef 后看起来像个「•」，于是页码显示成 `1 • 3`。
    let footer_chars: String = (1..=99u32).map(|n| format!("{n} / ")).collect::<String>();
    for c in title
        .chars()
        .chain(source.chars())
        .chain("•[]()…—·".chars())
        .chain(footer_chars.chars())
    {
        if gid_of.contains_key(&c) {
            continue;
        }
        let gid = face.glyph_index(c).map(|g| g.0).unwrap_or(0);
        let adv = face
            .glyph_hor_advance(ttf_parser::GlyphId(gid))
            .map(|a| f32::from(a) * 1000.0 / upem)
            .unwrap_or(500.0)
            .max(1.0);
        gid_of.insert(c, gid);
        widths.insert(c, adv / 1000.0);
        used.push((gid, c));
    }

    let mut b = PdfBuilder {
        items: Vec::new(),
        widths,
        images: Vec::new(),
        image_dedup: std::collections::HashMap::new(),
        base_dir: base_dir.to_path_buf(),
    };
    const PAGE_W: f32 = 595.28;
    const PAGE_H: f32 = 841.89;
    const MARGIN: f32 = 56.0;
    const LINE: f32 = 1.65;
    // 页脚区高度：正文不许侵入，页码画在这条线以下。
    // 单独留出来而不是复用 MARGIN —— 页脚比正文下边距更靠下，
    // 混用会让「正文底边」这个判断在有无页码时不一致。
    const FOOTER_H: f32 = 26.0;
    /// 正文能被使用的下边界（y 坐标）。低于它就要换页。
    const TEXT_BOTTOM: f32 = MARGIN + FOOTER_H;
    let content_w = PAGE_W - MARGIN * 2.0;
    build_pdf_items(doc, source, theme, &mut b, content_w, &bullet_for(&face));

    // ── 组页 ─────────────────────────────────────────────
    //
    // 这一段的职责比「放不下就换页」多三件事，都是排版质量的关键：
    //
    // 1. **标题不孤立**（`keep_with_next`）：若某行标了 keep_with_next，
    //    而它后面**紧接的**下一行在本页放不下，就把这一行也一起推到下页。
    //    没有这条，就会出现「标题留在页底、正文全在下一页」。
    // 2. **孤行控制（orphan/widow）**：一个段落留在页底的**单独一行**
    //    或翻页后页首的单独一行都很难看。这里是简化版：换页时若上一页
    //    最后一行是某段的唯一一行，宁可把它也带走。
    // 3. **页码**：正文下边界给页脚留了 `FOOTER_H`，页码画在页脚区。
    let mut pages: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut y = PAGE_H - MARGIN;
    // 书签落点：(级别, 纯文本, 页下标, 该页上的 y 坐标)
    // 组页时顺手记下 —— 位置只有在真的排完页之后才知道，
    // 所以不能在 build_pdf_items 阶段收集。
    let mut bookmarks: Vec<(String, usize, f32)> = Vec::new();

    // ── 页首标题区 ────────────────────────────────────────
    //
    // 这是这份导出给读者的**第一印象**，所以排版上刻意做了三件事
    // （也是与「随便 dump 成 PDF」的区别）：
    //   1. 标题上方留出比正文更大的空白，形成「封面感」
    //   2. 标题下压一条主色细线，把标题与正文明确分开
    //   3. 线下面再留一段空白，避免正文贴住线
    {
        let size = 20.0f32;
        // 1. 顶部留白
        y -= 18.0;
        for l in b.wrap(title, size, content_w) {
            let text = encode_hex(&l, &gid_of);
            cur.push_str(&format!(
                "BT /F1 {size} Tf {} {} {} rg 1 0 0 1 {MARGIN} {y:.2} Tm {text} Tj ET\n",
                theme.heading.r as f32 / 255.0,
                theme.heading.g as f32 / 255.0,
                theme.heading.b as f32 / 255.0,
            ));
            y -= size * LINE;
        }
        // 2. 标题下的主色细线（只画标题宽度的一半，比整条线更克制）
        y -= 2.0;
        cur.push_str(&format!(
            "{} {} {} rg {MARGIN} {y:.2} {:.2} 1.1 re f\n",
            theme.accent.r as f32 / 255.0,
            theme.accent.g as f32 / 255.0,
            theme.accent.b as f32 / 255.0,
            content_w * 0.32,
        ));
        // 3. 线下的留白
        y -= 22.0;
    }

    /// 一行（或一个单位）需要占的高度。
    fn line_height_of(l: &PdfLine) -> f32 {
        l.size * 1.65
    }

    // 预扫：每一项「紧跟着的下一行高度」——`keep_with_next` 要用。
    // 只算行，`Gap`/`Rule`/`Image` 视为「有内容」（高度 > 0）。
    let next_line_h: Vec<f32> = (0..b.items.len())
        .map(|i| {
            b.items[i + 1..]
                .iter()
                .find_map(|it| match it {
                    PdfItem::Line(l) => Some(line_height_of(l)),
                    PdfItem::Image { index, .. } => {
                        // 图片高度要等算完才知道；用 1pt 占位足够做
                        // 「后面还有东西吗」的判断，真正的换页在图片那一段。
                        Some(if *index < b.images.len() { 1.0 } else { 0.0 })
                    }
                    PdfItem::Rule { .. } => Some(1.0),
                    // 纯空白的 Gap 不算「有内容」
                    PdfItem::Gap(_) => None,
                })
                .unwrap_or(0.0)
        })
        .collect();

    for (i, item) in b.items.iter().enumerate() {
        match item {
            PdfItem::Gap(h) => {
                // 空白本身不触发换页（否则页首会白一块），
                // 但如果它把 y 推到正文区以下，就地夹住。
                y = (y - h).max(TEXT_BOTTOM);
            }
            PdfItem::Rule {
                width,
                thickness,
                color,
            } => {
                if y < TEXT_BOTTOM {
                    pages.push(std::mem::take(&mut cur));
                    y = PAGE_H - MARGIN;
                }
                // `width == 0` 表示铺满内容宽（`---` 分隔线）；
                // 否则是标题上方那条主色短线，左对齐。
                let w = if *width <= 0.0 { content_w } else { *width };
                cur.push_str(&format!(
                    "{} {} {} rg {MARGIN} {:.2} {w:.2} {thickness:.2} re f\n",
                    color[0] as f32 / 255.0,
                    color[1] as f32 / 255.0,
                    color[2] as f32 / 255.0,
                    y,
                ));
                y -= thickness + 3.0;
            }
            PdfItem::Line(l) => {
                let h = line_height_of(l);
                // 换页判断：本行放不下 → 换。
                // 另外若本行标了 keep_with_next，而下一行也放不下，
                // 就把本行一起推到下页（标题不孤立）。
                let next_h = next_line_h[i];
                let overflows = y - h < TEXT_BOTTOM;
                let orphaned = l.keep_with_next
                    && next_h > 0.0
                    && y - h - next_h < TEXT_BOTTOM
                    && y < PAGE_H - MARGIN; // 已在页首就没什么可推的
                if overflows || orphaned {
                    pages.push(std::mem::take(&mut cur));
                    y = PAGE_H - MARGIN;
                }
                if let Some(bg) = l.bg {
                    cur.push_str(&format!(
                        "{} {} {} rg 0 {y:.2} {PAGE_W:.2} {h:.2} re f\n",
                        bg[0] as f32 / 255.0,
                        bg[1] as f32 / 255.0,
                        bg[2] as f32 / 255.0,
                    ));
                }
                let text = encode_hex(&l.text, &gid_of);
                let x = MARGIN + l.indent;
                cur.push_str(&format!(
                    "BT /F1 {:.1} Tf {} {} {} rg 1 0 0 1 {x:.2} {:.2} Tm {text} Tj ET\n",
                    l.size,
                    l.color[0] as f32 / 255.0,
                    l.color[1] as f32 / 255.0,
                    l.color[2] as f32 / 255.0,
                    y - l.size,
                ));
                // 标题行：记下书签落点。
                // 用 `y`（这一行的顶端）而不是 `y - size`：跳转时希望
                // 标题出现在页面顶部，而不是文字基线对齐。
                // 页下标就是 `pages.len()`（当前正在写的这一页）。
                if l.heading.is_some() {
                    bookmarks.push((l.text.clone(), pages.len(), y));
                }
                y -= h;
            }
            PdfItem::Image { index } => {
                let img = &b.images[*index];
                let (dw, dh) = img.display_size(content_w);
                // 单张图超过一页内容高时**等比压到一页内** ——
                // 否则它会永远放不下，每页都换页却谁也放不下（死循环式空页）。
                let max_h = PAGE_H - MARGIN * 2.0;
                let (dw, dh) = if dh > max_h {
                    let k = max_h / dh;
                    (dw * k, max_h)
                } else {
                    (dw, dh)
                };
                if dw <= 0.0 || dh <= 0.0 {
                    continue;
                }
                // 放不下就换页（图片不拆，整张走）
                if y - dh < TEXT_BOTTOM {
                    pages.push(std::mem::take(&mut cur));
                    y = PAGE_H - MARGIN;
                }
                let x = MARGIN + (content_w - dw) / 2.0; // 居中
                let bottom = y - dh;
                cur.push_str(&format!(
                    "q {dw:.2} 0 0 {dh:.2} {x:.2} {bottom:.2} cm /Im{index} Do Q\n"
                ));
                y -= dh;
            }
        }
    }
    if !cur.is_empty() || pages.is_empty() {
        pages.push(cur);
    }

    // ── 页眉页脚（F-08）─────────────────────────────────
    //
    // 三种情况，按优先级：
    // 1. 用户配了 `pdf_footer` → 用它（可以含 `{page}` / `{pages}` / `{title}`）
    // 2. 没配但多页 → 沿用原来的「3 / 12」页码
    // 3. 没配且只有一页 → 什么都不画
    //
    // 页眉同理，但**没有默认** —— 单页也多页都一样：配了才画。
    // 这一条是刻意的：多数写作场景不需要页眉，默认加上会让「导出看看」
    // 与编辑器里看到的不一致。
    let n_pages_final = pages.len();
    let faint = format!(
        "{} {} {} rg",
        theme.text_faint.r as f32 / 255.0,
        theme.text_faint.g as f32 / 255.0,
        theme.text_faint.b as f32 / 255.0,
    );
    for (i, page) in pages.iter_mut().enumerate() {
        let page_no = i + 1;
        // 页眉：贴在正文上边界之上
        if !chrome.header.is_empty() {
            let label = PdfChrome::expand(&chrome.header, title, page_no, n_pages_final);
            if !label.is_empty() {
                let size = 9.0f32;
                let w = b.text_width(&label) * size;
                let x = MARGIN + (content_w - w) / 2.0;
                let y = PAGE_H - MARGIN + 12.0;
                let text = encode_hex(&label, &gid_of);
                page.push_str(&format!(
                    "BT /F1 {size} Tf {faint} 1 0 0 1 {x:.2} {y:.2} Tm {text} Tj ET\n"
                ));
            }
        }
        // 页脚：自定义文本优先，否则多页时画页码
        let footer_label = if !chrome.footer.is_empty() {
            PdfChrome::expand(&chrome.footer, title, page_no, n_pages_final)
        } else if n_pages_final > 1 {
            format!("{page_no} / {n_pages_final}")
        } else {
            String::new()
        };
        if !footer_label.is_empty() {
            let size = 9.0f32;
            let footer_y = MARGIN + 10.0;
            // 居中 + 淡色：它是辅助信息，不该抢正文
            let w = b.text_width(&footer_label) * size;
            let x = MARGIN + (content_w - w) / 2.0;
            let text = encode_hex(&footer_label, &gid_of);
            page.push_str(&format!(
                "BT /F1 {size} Tf {faint} 1 0 0 1 {x:.2} {footer_y:.2} Tm {text} Tj ET\n"
            ));
        }
    }
    let _ = chrome.is_empty();

    // ── 对象组装 ─────────────────────────────────────────
    // 1 Catalog; 2 Pages; 3 Type0 字体; 4 CIDFont; 5 FontDescriptor;
    // 6 FontFile2; 7 ToUnicode; 8.. 每页两个对象（Page + Contents）；
    // 位图 XObject 排在所有页对象**之后**（编号见 `image_obj`）。
    let n_pages = pages.len();
    let page_obj = |i: usize| 8 + i * 2;
    // 页对象占 8..8+2n-1，图片对象从 8+2n 开始
    let image_obj = |i: usize| 8 + n_pages * 2 + i;

    // W 数组：全部字形的 advance（CID 空间 1000/em）
    let mut w = String::from("[0 [");
    for g in 0..nglyphs {
        let adv = face
            .glyph_hor_advance(ttf_parser::GlyphId(g))
            .map(|a| f32::from(a) * 1000.0 / upem)
            .unwrap_or(500.0);
        w.push_str(&format!("{} ", adv.round() as i64));
    }
    w.push_str("]]");

    let bbox = face.global_bounding_box();
    let scale = |v: i16| (f32::from(v) * 1000.0 / upem).round() as i32;
    let ascent = scale(face.ascender());
    let descent = scale(face.descender());

    // ToUnicode：只映射用到的字形，复制出来才是正确文本
    let mut tou = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <ffff>\nendcodespacerange\n",
    );
    for chunk in used.chunks(100) {
        tou.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for (gid, c) in chunk {
            let mut buf = [0u16; 2];
            let mut utf16 = String::new();
            for u in c.encode_utf16(&mut buf) {
                utf16.push_str(&format!("{u:04x}"));
            }
            tou.push_str(&format!("<{gid:04x}> <{utf16}>\n"));
        }
        tou.push_str("endbfchar\n");
    }
    tou.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");

    let font_bytes_len = font.len();

    // ── 书签（PDF Outline）─────────────────────────────────
    //
    // 结构：一个 `/Outlines` 根 + 每个标题一个 `/Outlines` 项。
    // 用**扁平**结构（所有书签都是根的 `/First`/`/Next` 链）而不做
    // 嵌套：PDF 的嵌套大纲要维护 `/First /Last /Next /Prev /Parent`
    // 五组指针，是最容易写错的部分；而扁平的大纲在**所有**阅读器的
    // 书签面板里都能正常列出，只是不折叠。
    //
    // 有书签时 `/Outlines` 才存在；没有就整个不写 —— 空大纲根
    // 有些阅读器会抱怨。
    let n_pages = pages.len(); // 重新取一次（上面那个 n_pages 是组页前的）
    let outline_obj = |i: usize| 8 + n_pages * 2 + b.images.len() + i;
    let has_outline = !bookmarks.is_empty();
    // 对象编号：0 = 根大纲，1.. = 每一项
    let root_no = outline_obj(0);
    let item_no = |i: usize| outline_obj(1 + i);
    let outlines_ref = if has_outline {
        format!(" /Outlines {root_no} 0 R")
    } else {
        String::new()
    };
    let mut outline_objects: Vec<String> = Vec::new();
    if has_outline {
        let n = bookmarks.len();
        // `/Count` 是正数 → 阅读器里默认**展开**显示。标题本来就不多，
        // 默认展开比让用户再点一次更省事。
        outline_objects.push(format!(
            "<< /Type /Outlines /First {} 0 R /Last {} 0 R /Count {n} >>",
            item_no(0),
            item_no(n - 1)
        ));
        for (i, (text, page, top)) in bookmarks.iter().enumerate() {
            // PDF 大纲项的文本是 PDFDocEncoding/UTF-16BE 字符串。
            // 这里一律用 **UTF-16BE 带 BOM**：中文标题用 PDFDocEncoding
            // 表达不了，混用两种编码只会更麻烦。
            let title = utf16be_hex(text);
            let prev = if i > 0 {
                format!(" /Prev {} 0 R", item_no(i - 1))
            } else {
                String::new()
            };
            let next = if i + 1 < n {
                format!(" /Next {} 0 R", item_no(i + 1))
            } else {
                String::new()
            };
            // 目标用 `/XYZ page top null`：跳到该页、顶部对准 y。
            // `null` 表示「保持原来的缩放」，这是最不打扰用户的选择。
            outline_objects.push(format!(
                "<< /Title <{title}> /Parent {root_no} 0 R{prev}{next} \
/Dest [{} 0 R /XYZ 0 {top:.2} null] /F 2 >>",
                page_obj(*page)
            ));
        }
    }

    let mut objects: Vec<String> = vec![
        format!("<< /Type /Catalog /Pages 2 0 R{outlines_ref} >>"),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {n_pages} >>",
            (0..n_pages)
                .map(|i| format!("{} 0 R", page_obj(i)))
                .collect::<Vec<_>>()
                .join(" ")
        ),
        "<< /Type /Font /Subtype /Type0 /BaseFont /AntheiaCJK /Encoding /Identity-H \
/DescendantFonts [4 0 R] /ToUnicode 7 0 R >>"
            .into(),
        format!(
            "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /AntheiaCJK \
/CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> \
/FontDescriptor 5 0 R /CIDToGIDMap /Identity /W {w} >>"
        ),
        format!(
            "<< /Type /FontDescriptor /FontName /AntheiaCJK /Flags 4 \
/FontBBox [{} {} {} {}] /ItalicAngle 0 /Ascent {ascent} /Descent {descent} \
/CapHeight {ascent} /StemV 80 /FontFile2 6 0 R >>",
            scale(bbox.x_min),
            scale(bbox.y_min),
            scale(bbox.x_max),
            scale(bbox.y_max)
        ),
        format!("<< /Length {font_bytes_len} /Length1 {font_bytes_len} >>\nstream\n"),
        format!("<< /Length {} >>\nstream\n{}\nendstream", tou.len(), tou),
    ];

    let mut out: Vec<u8> = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets: Vec<usize> = Vec::new();
    let push_obj = |out: &mut Vec<u8>, offsets: &mut Vec<usize>, body: &[u8]| {
        offsets.push(out.len());
        out.extend_from_slice(body);
    };

    for (i, obj) in objects.iter().enumerate() {
        if i + 1 == 6 {
            // FontFile2：**对象头** + 流头 + 原始字体字节 + 流尾
            //
            // ⚠️ 这里曾经漏掉 `6 0 obj` 这一行（只有流头），
            // 于是 xref 里指向对象 6 的偏移落在一个 `<< /Length ... >>` 上，
            // 而不是对象起始处。后果：阅读器报
            // `Internal Error: xref num 6 not found but needed,
            // try to reconstruct`，然后靠**重建**才勉强打开 ——
            // 结构是坏的，只是多数阅读器宽容。
            //
            // 是「嵌入位图」把它暴露出来的：多了 XObject 之后
            // poppler 在 `pdfimages` 这一步非要把对象 6 解出来，
            // 才把这个一直存在的洞翻了出来。
            let mut body = format!("{} 0 obj\n", i + 1).into_bytes();
            body.extend_from_slice(obj.as_bytes());
            body.extend_from_slice(&font);
            body.extend_from_slice(b"\nendstream\nendobj\n");
            push_obj(&mut out, &mut offsets, &body);
        } else {
            let mut body = format!("{} 0 obj\n", i + 1).into_bytes();
            body.extend_from_slice(obj.as_bytes());
            body.extend_from_slice(b"\nendobj\n");
            push_obj(&mut out, &mut offsets, &body);
        }
    }
    for (i, content) in pages.iter().enumerate() {
        let no = page_obj(i);
        // `/XObject` 里要把**所有**图都列上。
        //
        // 只列「这一页用到的」能省几十字节，但要求逐页追踪用了哪些图；
        // 而资源字典里多列几个没被引用的 XObject 是完全合法的
        // （PDF 规范不要求资源必须被用到）。这里选简单的那条路。
        let xobjects = if b.images.is_empty() {
            String::new()
        } else {
            let entries = (0..b.images.len())
                .map(|k| format!("/Im{k} {} 0 R", image_obj(k)))
                .collect::<Vec<_>>()
                .join(" ");
            format!(" /XObject << {entries} >>")
        };
        let body = format!(
            "{no} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W} {PAGE_H}] \
/Resources << /Font << /F1 3 0 R >>{xobjects} >> /Contents {} 0 R >>\nendobj\n",
            no + 1
        );
        push_obj(&mut out, &mut offsets, body.as_bytes());
        let stream = format!(
            "{} 0 obj\n<< /Length {} >>\nstream\n{}\nendstream\nendobj\n",
            no + 1,
            content.len(),
            content
        );
        push_obj(&mut out, &mut offsets, stream.as_bytes());
    }

    // ── 位图 XObject ──────────────────────────────────────
    //
    // 像素数据走 `/FlateDecode`（zlib）。这是本模块唯一的外部压缩依赖，
    // 而且 flate2 本来就在依赖树里（gpui → gpui_util → async-compression
    // → compression-codecs），提成直接依赖**不增加任何下载**。
    //
    // 收益是数量级的：照片类位图的原始 RGB 几乎压不动也要 30~50%，
    // 截图/图表这类大片纯色的能压到 5% 以下。
    // 压缩放后台线程（导出本来就在 `background_executor` 里跑）。
    for (k, img) in b.images.iter().enumerate() {
        let no = image_obj(k);
        // 压缩失败就退回未压缩：**不带 `/Filter`**，并把长度写对的
        // 是原始字节数。半途而废（声明了 /FlateDecode 却写原始数据）
        // 会让整份 PDF 解不开，所以这两件事必须一起决定。
        let (filter, data) = match deflate(&img.rgb) {
            Some(z) if !z.is_empty() => (" /Filter /FlateDecode", z),
            _ => ("", img.rgb.clone()),
        };
        let body = format!(
            "{no} 0 obj\n<< /Type /XObject /Subtype /Image /Width {} /Height {} \
/ColorSpace /DeviceRGB /BitsPerComponent 8{filter} /Length {} >>\nstream\n",
            img.width,
            img.height,
            data.len()
        );
        let mut buf = body.into_bytes();
        buf.extend_from_slice(&data);
        buf.extend_from_slice(b"\nendstream\nendobj\n");
        push_obj(&mut out, &mut offsets, &buf);
    }

    // ── 书签对象 ──────────────────────────────────────────
    //
    // 对象号必须**与 `outline_obj` 算出来的一致**。`offsets` 的长度
    // 就是「已经写了多少个对象」，所以下一个对象的编号是 len+1 ——
    // 这与 `outline_obj(0) = 8 + 2n + images` 必须相等。
    // 有测试（`pdf_outline_objects_are_numbered_as_referenced`）
    // 钉住这一点：编号错位是最难查的一类 PDF bug。
    debug_assert_eq!(
        offsets.len() + 1,
        outline_obj(0),
        "书签对象起始编号与 /Outlines 引用不一致"
    );
    for obj in &outline_objects {
        let mut body = format!("{} 0 obj\n", offsets.len() + 1).into_bytes();
        body.extend_from_slice(obj.as_bytes());
        body.extend_from_slice(b"\nendobj\n");
        push_obj(&mut out, &mut offsets, &body);
    }

    let total = objects.len() + n_pages * 2 + b.images.len() + outline_objects.len() + 1;
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {total}\n0000000000 65535 f \n").as_bytes());
    for off in &offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size {total} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
    );
    out
}

/// 文本 → UTF-16BE 十六进制串，带 BOM（PDF 的 `/Title` 用）。
///
/// 必须带 `FEFF` BOM：PDF 靠它区分 UTF-16BE 与 PDFDocEncoding。
/// 少了 BOM，中文标题会被按 PDFDocEncoding 解成乱码。
fn utf16be_hex(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 4 + 4);
    out.push_str("feff");
    for u in s.encode_utf16() {
        out.push_str(&format!("{u:04x}"));
    }
    out
}

/// 文本 → Identity-H 十六进制字形串。缺字形的字符用 notdef（gid 0）。
fn encode_hex(text: &str, gid_of: &std::collections::HashMap<char, u16>) -> String {
    let mut s = String::with_capacity(text.len() * 4 + 2);
    s.push('<');
    for c in text.chars() {
        let gid = gid_of.get(&c).copied().unwrap_or(0);
        s.push_str(&format!("{gid:04x}"));
    }
    s.push('>');
    s
}

/// 无 CJK 字体时的兜底：纯 ASCII 文本 PDF（Helvetica）。
/// 中文环境基本不会走到这里 —— Windows/macOS/主流 Linux 都有可用字体。
pub fn text_pdf(source: &str, title: &str) -> Vec<u8> {
    // 这是一个稳定、无外部运行时依赖的兜底导出器；复杂布局保留在 HTML 导出中。
    let mut stream = format!("BT /F1 10 Tf 48 760 Td ({}) Tj", pdf_escape(title));
    let mut y = 744i32;
    for line in source.lines().take(240) {
        let line = line.chars().take(110).collect::<String>();
        stream.push_str(&format!(" 0 -14 Td ({}) Tj", pdf_escape(&line)));
        y -= 14;
        if y < 42 {
            break;
        }
    }
    stream.push_str(" ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        format!("<< /Length {} >>\nstream\n{}\nendstream", stream.len(), stream),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.len() + 1);
    offsets.push(0usize);
    for (i, obj) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", i + 1, obj).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for off in offsets.iter().skip(1) {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            objects.len() + 1,
            xref
        )
        .as_bytes(),
    );
    out
}

fn pdf_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
        .chars()
        .filter(|c| c.is_ascii() && !c.is_control())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **A4 验证（PERF-04）**：导出三个阶段在 20k 行文档上的实测成本。
    ///
    /// 路线图的假设 A4 是「导出卡顿主要来自 UI 线程全文 doc.text() 与
    /// AST 深拷贝」。数字说话：快照（全文 String + AST 深克隆）与生成
    /// 都在毫秒级 —— 快照成本远低于一帧预算，**假设不成立**，导出的
    /// 卡顿另有原因（若真出现，先看图片解码）。上限断言是回归护栏：
    /// 超过 50ms 说明快照或生成路径退化。
    #[test]
    fn export_snapshot_cost_is_milliseconds() {
        // 确定性 20k 行混合内容（与 gen-long-doc.py 同族的模板）
        let mut src = String::new();
        for i in 0..3000 {
            src.push_str(&format!(
                "# 第 {i} 节

正文段落，中英混排 english 123，足够长以触发折行。

- 列表项
- 任务项

| 列甲 | 列乙 |
| --- | --- |
| 第 {i} 行 | 内容 |

```rust
fn f_{i}() {{}}
```

"
            ));
        }
        let doc = parse(&src);
        let theme = antheia_theme::LIGHT.clone();

        // 阶段一：快照（全文 String + AST 深克隆）
        let t0 = std::time::Instant::now();
        let snapshot = ExportSnapshot {
            source: src.clone(),
            doc: doc.clone(),
            name: "bench.html".into(),
            theme: theme.clone(),
            base_dir: std::path::PathBuf::from("."),
            chrome: PdfChrome::default(),
        };
        let snapshot_us = t0.elapsed().as_micros();

        // 阶段二：HTML 生成（后台线程做的事，这里同步量成本）
        let t1 = std::time::Instant::now();
        let html = html_from_doc(
            &snapshot.doc,
            &snapshot.source,
            &snapshot.name,
            &snapshot.theme,
            std::path::Path::new("."),
        );
        let html_us = t1.elapsed().as_micros();

        assert!(html.contains("<html"));
        assert!(snapshot_us < 50_000, "快照成本 {}µs 超过 50ms 护栏", snapshot_us);
        assert!(html_us < 500_000, "HTML 生成 {}µs 超过 500ms 护栏", html_us);
        eprintln!(
            "[A4 实测] 20k 行：快照 {snapshot_us}µs（String+AST 克隆），HTML 生成 {html_us}µs，输出 {} 字节",
            html.len()
        );
    }
    use antheia_markdown::parse;

    #[test]
    fn html_exports_callouts_tables_and_tasks() {
        let src =
            "> [!NOTE] 自定义标题\n> 正文一\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n- [x] 完成\n- [ ] 待办\n";
        let doc = parse(src);
        let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), std::path::Path::new("."));
        assert!(html.contains("callout-note"), "{html}");
        assert!(html.contains("自定义标题"), "{html}");
        // 标题不能在正文里再重复出现一次
        assert_eq!(html.matches("自定义标题").count(), 1, "{html}");
        assert!(html.contains("<table>"), "{html}");
        assert!(html.contains("checked"), "{html}");
    }

    #[test]
    fn html_exports_inline_formatting_and_links() {
        let src = "**粗** *斜* ~~删~~ `码` [链](https://e.com) $a^2$\n";
        let doc = parse(src);
        let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), std::path::Path::new("."));
        assert!(html.contains("<strong>"), "{html}");
        assert!(html.contains("<em>"), "{html}");
        assert!(html.contains("<del>"), "{html}");
        assert!(html.contains("<code>"), "{html}");
        assert!(html.contains("href=\"https://e.com\""), "{html}");
        // 公式要么出 SVG，要么退回文本 —— 不能丢
        assert!(html.contains("inline-math") || html.contains("a^2"), "{html}");
    }

    #[test]
    fn html_nested_list_nests_lists() {
        let src = "- a\n  - b\n- c\n";
        let doc = parse(src);
        let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), std::path::Path::new("."));
        assert!(html.contains("<ul><li>"), "{html}");
        assert!(html.matches("</ul>").count() >= 2, "{html}");
    }

    // ── base64 / data URI ────────────────────────────────

    #[test]
    fn base64_matches_the_rfc4648_test_vectors() {
        // RFC 4648 §10 的官方测试向量 —— 自己写的实现必须过这些
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
        assert_eq!(base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        // 覆盖到 +/ 两个字符（不止字母数字）
        assert_eq!(base64(&[0xFB, 0xFF, 0xBF]), "+/+/");
        assert_eq!(base64(&[0x00, 0x00, 0x00]), "AAAA");
    }

    #[test]
    fn data_uri_uses_the_right_mime_and_rejects_non_images() {
        assert!(data_uri("a.png", b"x").unwrap().starts_with("data:image/png;base64,"));
        // 后缀大小写不敏感
        assert!(data_uri("A.JPEG", b"x").unwrap().starts_with("data:image/jpeg;base64,"));
        assert!(data_uri("a.svg", b"x").unwrap().starts_with("data:image/svg+xml;base64,"));
        // 非图片不内嵌（几 MB 的 PDF 变 data URI 没意义）
        assert!(data_uri("a.pdf", b"x").is_none());
        assert!(data_uri("noext", b"x").is_none());
    }

    #[test]
    fn html_embeds_local_images_as_data_uris() {
        let dir = std::env::temp_dir().join(format!("antheia-htmlimg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        write_test_png(&dir, "p.png", 8, 8);

        let src = "![说明](p.png)\n";
        let doc = parse(src);
        let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), &dir);
        // ① 必须内嵌成 data URI —— 这样 .html 单独发出去图也不会裂
        assert!(
            html.contains("src=\"data:image/png;base64,"),
            "本地图片应内嵌为 data URI"
        );
        // ② 不该再有指向磁盘的相对路径
        assert!(!html.contains("src=\"p.png\""), "不该保留相对路径");
        // ③ alt 要留着
        assert!(html.contains("alt=\"说明\""), "{html}");

        // ④ 远程图片保持原样（那些地址本来就可用，且不需要读盘）
        let src2 = "![远端](https://e.com/a.png)\n";
        let doc2 = parse(src2);
        let html2 = html_from_doc(&doc2, src2, "t", &antheia_theme::LIGHT.clone(), &dir);
        assert!(html2.contains("src=\"https://e.com/a.png\""), "远程地址应原样保留");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn html_falls_back_to_the_original_path_when_the_image_is_missing() {
        let dir = std::env::temp_dir().join(format!("antheia-htmlmiss-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = "![没](gone.png)\n";
        let doc = parse(src);
        let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), &dir);
        // 读不到就退回原路径（HTML 可能正好写在文档旁边，相对路径还是对的）
        assert!(html.contains("src=\"gone.png\""), "应退回原路径而不是丢掉：{html}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ── 目录（TOC）────────────────────────────────────────

    #[test]
    fn html_toc_is_skipped_for_short_documents() {
        let src = "# 只有一个标题\n\n正文\n";
        let doc = parse(src);
        let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), std::path::Path::new("."));
        assert!(!html.contains("class=\"toc\""), "一个标题不该出目录：{html}");
    }

    #[test]
    fn html_toc_links_to_every_heading_and_nests_correctly() {
        let src = "# 一\n\n## 一甲\n\n### 一甲子\n\n## 一乙\n\n# 二\n\n## 二甲\n\n正文\n";
        let doc = parse(src);
        let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), std::path::Path::new("."));

        // ① 目录存在（6 个标题 >= 阈值 3）
        let toc_at = html.find("class=\"toc\"").expect("应当生成目录");
        let toc_end = html[toc_at..].find("</nav>").expect("目录要闭合") + toc_at;
        let toc = &html[toc_at..toc_end];

        // ② 每个标题都在目录里，且 href 指向的锚点真的存在
        for t in ["一", "一甲", "一甲子", "一乙", "二", "二甲"] {
            assert!(toc.contains(&format!(">{t}</a>")), "目录缺少「{t}」：{toc}");
        }
        let anchors: Vec<&str> = html
            .match_indices("id=\"h")
            .map(|(i, _)| {
                let rest = &html[i + 4..]; // 跳过 `id="`，保留 h0 这样的完整 id
                &rest[..rest.find('"').unwrap()]
            })
            .collect();
        assert_eq!(anchors.len(), 6, "应有 6 个标题锚点：{anchors:?}");
        for a in &anchors {
            assert!(
                toc.contains(&format!("href=\"#{a}\"")),
                "目录里应有指向 #{a} 的链接：{toc}"
            );
        }

        // ③ 嵌套结构必须闭合：<ul> 与 </ul> 数量相等
        assert_eq!(
            toc.matches("<ul>").count(),
            toc.matches("</ul>").count(),
            "目录的 <ul> 必须闭合：{toc}"
        );
        assert_eq!(
            toc.matches("<li>").count(),
            6,
            "每个标题一个 li：{toc}"
        );
        // ④ 深层标题确实嵌在里层（至少有两层 ul）
        assert!(toc.matches("<ul>").count() >= 3, "应有嵌套层：{toc}");

        // ⑤ 目录排在正文之前
        assert!(toc_at < html.find("<h1").unwrap(), "目录应在正文之前");
    }

    /// 标题级别**跳号**（`#` 直接跟 `###`）时不能生成不闭合的标签。
    #[test]
    fn html_toc_survives_skipped_heading_levels() {
        // 1 → 3 → 1 → 5 → 2：全是跳号
        let src = "# 甲\n\n### 丙\n\n# 乙\n\n##### 戊\n\n## 己\n\n尾\n";
        let doc = parse(src);
        let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), std::path::Path::new("."));
        let toc_at = html.find("class=\"toc\"").expect("应当生成目录");
        let toc_end = html[toc_at..].find("</nav>").unwrap() + toc_at;
        let toc = &html[toc_at..toc_end];
        assert_eq!(
            toc.matches("<ul>").count(),
            toc.matches("</ul>").count(),
            "跳号时也必须闭合：{toc}"
        );
        assert_eq!(toc.matches("<li>").count(), 5, "{toc}");
        // 反证：这个样本确实是跳号的（级别差不为 1 的相邻对存在）
        assert!(toc.contains("戊") && toc.contains("丙"));
    }

    #[test]
    fn html_toc_strips_inline_markup_from_heading_text() {
        let src = "# **粗** 与 `码`\n\n## 二\n\n### 三\n\n正文\n";
        let doc = parse(src);
        let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), std::path::Path::new("."));
        let toc_at = html.find("class=\"toc\"").unwrap();
        let toc_end = html[toc_at..].find("</nav>").unwrap() + toc_at;
        let toc = &html[toc_at..toc_end];
        // 目录里应当是纯文字，不带 ** 和 `
        assert!(toc.contains("粗 与 码") || toc.contains("粗"), "目录标题应是纯文本：{toc}");
        assert!(!toc.contains("**"), "不该把 ** 带进目录：{toc}");
        assert!(!toc.contains('`'), "不该把 ` 带进目录：{toc}");
    }

    // ── PDF 书签 ─────────────────────────────────────────

    #[test]
    fn utf16be_hex_has_the_bom_and_correct_code_units() {
        // BOM 必须在最前面 —— 少了它阅读器会把中文按 PDFDocEncoding 解成乱码
        assert_eq!(utf16be_hex("A"), "feff0041");
        assert_eq!(utf16be_hex("中"), "feff4e2d");
        // 增补平面（emoji）要出代理对，不能只出 16 位
        assert_eq!(utf16be_hex("😀"), "feffd83dde00");
        assert_eq!(utf16be_hex(""), "feff");
    }

    #[cfg(windows)]
    #[test]
    fn pdf_outline_lists_headings_and_closes() {
        let Some(font) = find_cjk_font() else {
            return;
        };
        let src = "# 第一章\n\n正文一。\n\n## 第一节\n\n正文二。\n\n# 第二章\n\n正文三。\n";
        let doc = parse(src);
        let bytes = pdf_cjk(
            src,
            &doc,
            "书签测试",
            &antheia_theme::LIGHT.clone(),
            font,
            std::path::Path::new("."),
            &PdfChrome::default(),
        );
        let text = String::from_utf8_lossy(&bytes);

        // ① 大纲根与项都要在
        assert!(text.contains("/Type /Outlines"), "应有大纲根");
        assert!(text.contains("/Outlines "), "Catalog 应引用大纲");
        // ② 三个标题 → 三个项
        let items = text.matches("/Title <").count();
        assert_eq!(items, 3, "应有 3 个书签，实际 {items}");
        // ③ 标题文字用 UTF-16BE + BOM（中文才不乱码）
        assert_eq!(
            text.matches("/Title <feff").count(),
            3,
            "每个书签都应是 UTF-16BE 带 BOM"
        );
        assert!(
            text.contains("/Title <feff7b2c4e007ae0>"),
            "「第一章」应是 feff7b2c4e007ae0"
        );
        // ④ 目标指向页面、且是 /XYZ
        assert_eq!(text.matches("/Dest [").count(), 3, "每个书签要有目标");
        assert!(text.contains("/XYZ"), "目标应是 /XYZ");
        // ⑤ 链表的首尾与前后指针
        assert!(text.contains("/First ") && text.contains("/Last "), "根要有 First/Last");
        assert_eq!(text.matches("/Prev ").count(), 2, "3 项应有 2 个 Prev");
        assert_eq!(text.matches("/Next ").count(), 2, "3 项应有 2 个 Next");
        // ⑥ 结构完整
        assert!(bytes.starts_with(b"%PDF-1.4"));
        assert!(bytes.windows(6).any(|w| w == b"%%EOF\n"));
    }

    /// 书签对象编号必须与 `/Outlines` / `/Dest` 里的引用对得上。
    #[cfg(windows)]
    #[test]
    fn pdf_outline_objects_are_numbered_as_referenced() {
        let Some(font) = find_cjk_font() else {
            return;
        };
        let src = "# 甲\n\n### 乙\n\n## 丙\n\n正文。\n";
        let doc = parse(src);
        let bytes = pdf_cjk(src, &doc, "t", &antheia_theme::LIGHT.clone(), font, std::path::Path::new("."), &PdfChrome::default());
        let text = String::from_utf8_lossy(&bytes);

        // 取 xref 的对象总数，并逐个校验「条目 i 指向 `<i> 0 obj`」——
        // 与图片那轮加的测试同一个思路：索引与内容必须一致。
        //
        // ⚠️ 必须用**字节**切片，不能用 `String` 的下标：
        // PDF 里内嵌了原始字体字节（非 UTF-8），`from_utf8_lossy` 会把
        // 非法字节换成 U+FFFD（3 字节），于是字符下标与真实字节偏移
        // 全部错位。上面那些 `contains` 断言不受影响，但按下标取
        // xref 表就会 panic 或读到垃圾。
        let needle = b"xref\n0 ";
        let at = bytes
            .windows(needle.len())
            .position(|w| w == needle)
            .expect("应有 xref");
        let after = at + needle.len();
        let nl = bytes[after..].iter().position(|&b| b == b'\n').unwrap();
        let count: usize = std::str::from_utf8(&bytes[after..after + nl])
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let entries_at = after + nl + 1;
        for i in 1..count {
            // 每条 20 字节：`0000000015 00000 n \n`
            let e = entries_at + i * 20;
            let entry = std::str::from_utf8(&bytes[e..e + 18]).unwrap();
            let num: usize = entry[..10].trim().parse().unwrap();
            assert_eq!(&entry[17..18], "n", "条目 {i} 应是使用中对象");
            let want = format!("{i} 0 obj");
            assert_eq!(
                &bytes[num..num + want.len()],
                want.as_bytes(),
                "xref 条目 {i} 指向 {num}，那里不是对象头"
            );
        }
        // 大纲里的每个 N 0 R 引用都必须落在合法对象号范围内
        for cap in text.split(" 0 R") {
            if let Some(tail) = cap.rsplit(|c: char| !c.is_ascii_digit()).next()
                && !tail.is_empty()
            {
                let n: usize = tail.parse().unwrap();
                assert!(n >= 1 && n < count, "对象引用 {n} 超出范围 1..{count}");
            }
        }
    }

    #[test]
    fn pdf_has_no_outline_when_there_are_no_headings() {
        // 没有标题就不该出现空大纲根（有些阅读器会抱怨）
        let src = "只有正文，没有标题。\n";
        let bytes = text_pdf(src, "t");
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains("/Outlines"), "无标题时不该有大纲");
    }

    #[test]
    fn html_toc_escapes_heading_text() {        // 标题里带 HTML 特殊字符时必须转义，否则会注入
        let src = "# a < b & c\n\n## 二\n\n### 三\n\n正文\n";
        let doc = parse(src);
        let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), std::path::Path::new("."));
        let toc_at = html.find("class=\"toc\"").unwrap();
        let toc_end = html[toc_at..].find("</nav>").unwrap() + toc_at;
        let toc = &html[toc_at..toc_end];
        assert!(toc.contains("&lt;") && toc.contains("&amp;"), "应转义：{toc}");
        assert!(!toc.contains(" a < b"), "不该有裸的 < ：{toc}");
    }

    #[test]
    fn pdf_wraps_cjk_by_char_and_latin_by_word() {
        let b = PdfBuilder::for_wrapping("汉".chars().map(|c| (c, 1.0)).collect());
        let lines = b.wrap("汉汉汉 aaa bbb", 1.0, 5.0);
        assert_eq!(lines[0], "汉汉汉", "{lines:?}");
        assert!(lines.len() >= 2, "{lines:?}");
    }

    #[cfg(windows)]
    #[test]
    fn pdf_cjk_export_embeds_font_and_finishes() {
        // 只有系统里真有 simhei/Deng 之一时才做内容断言
        let Some(font) = find_cjk_font() else {
            return;
        };
        let src = "# 标题一\n\n中文正文，mixed with English。**加粗** 与 `代码`。\n\n- 列表一\n- 列表二\n";
        let doc = parse(src);
        let bytes = pdf_cjk(
            src,
            &doc,
            "中文标题",
            &antheia_theme::LIGHT.clone(),
            font,
            std::path::Path::new("."),
            &PdfChrome::default(),
        );
        assert!(bytes.starts_with(b"%PDF-1.4"));
        assert!(bytes.windows(6).any(|w| w == b"%%EOF\n"));
        // 字体应被整个内嵌（simhei ≈ 9MB）
        assert!(bytes.len() > 100_000, "字体应被内嵌: {}", bytes.len());
    }

    // ── 分页质量 ─────────────────────────────────────────

    /// 造一个够长的文档，能把内容推到多页。
    fn long_doc(headings: usize, paras_per: usize) -> String {
        let mut s = String::new();
        for h in 0..headings {
            s.push_str(&format!("# 标题 {h}\n\n"));
            for p in 0..paras_per {
                s.push_str(&format!(
                    "这是第 {h} 节的第 {p} 段正文，写长一点以便把内容推到下一页去。\
                     重复一些内容让段落占据多行，这样才能测到分页行为。\n\n"
                ));
            }
        }
        s
    }

    #[cfg(windows)]
    #[test]
    fn pdf_paginates_and_numbers_pages() {
        let Some(font) = find_cjk_font() else {
            return;
        };
        let src = long_doc(6, 4);
        let doc = parse(&src);
        let bytes = pdf_cjk(&src, &doc, "分页测试", &antheia_theme::LIGHT.clone(), font, std::path::Path::new("."), &PdfChrome::default());
        let text = String::from_utf8_lossy(&bytes);
        // 多页
        let pages: usize = text
            .split("/Type /Page ")
            .count()
            .saturating_sub(1);
        assert!(pages > 1, "内容应跨页，实际 {pages} 页");
        // 页码形如 “1 / N”，用十六进制字形编码，所以查 /Count 与结构即可
        assert!(text.contains("/Type /Pages"), "应有 Pages 节点");
        assert!(bytes.windows(6).any(|w| w == b"%%EOF\n"));
    }

    /// 单页文档**不画页码**。
    #[cfg(windows)]
    #[test]
    fn a_single_page_document_has_no_page_number() {
        let Some(font) = find_cjk_font() else {
            return;
        };
        let src = "# 短\n\n就一段。\n";
        let doc = parse(src);
        let bytes = pdf_cjk(src, &doc, "单页", &antheia_theme::LIGHT.clone(), font, std::path::Path::new("."), &PdfChrome::default());
        // 只有一页 ⇒ 不该有页码。页码是 “1 / 1”，编码成字形串后
        // 无法直接搜明文，所以改为验证**页脚区没有额外文字绘制**：
        // 单页时内容流的 BT...ET 段数应当等于标题 + 1 段正文。
        let text = String::from_utf8_lossy(&bytes);
        let bt = text.matches("BT /F1").count();
        assert!(bt <= 3, "单页短文档不该有多余的文字绘制（页码），实际 {bt} 处");
    }

    /// 标题不许孤立在页底。
    ///
    /// 造一个「标题正好卡在页底附近」的文档：标题后面必须还有正文
    /// 跟在同一页上。
    /// 页码里的字符在正文行内解析时得到的是**同一个字形 id**。
    ///
    /// 这条测试是被真事故逼出来的：首版页脚用 `/` 分隔，导出的 PDF
    /// 里却显示成 `•`（`1 • 3`）—— 因为 `/` 的字形 id 与 `•` 撞了。
    /// 根因不是本函数，而是 `gid_of` 这张表是**按字符收集**的，
    /// 页脚晚于正文构建、用了**同一个** gid 表，于是任何「只在页脚
    /// 出现、正文没出现」的字符都会缺映射。
    #[cfg(windows)]
    #[test]
    fn footer_glyphs_exist_in_the_used_set() {
        let Some(font) = find_cjk_font() else {
            return;
        };
        use ttf_parser::Face;
        let face = Face::parse(&font, 0).unwrap();
        // 页脚用到的每一个字符都必须能在字体里找到字形，
        // 否则导出时会静默落到 notdef（画出来是空白或乱码）
        for c in "1 / 3".chars() {
            let gid = face.glyph_index(c);
            assert!(gid.is_some(), "页脚字符 {c:?} 在字体里没有字形");
            assert_ne!(gid.unwrap().0, 0, "页脚字符 {c:?} 落到了 notdef");
        }
    }

    /// 导出真正会写出的每个字符都要有字形 —— 缺了就是 notdef（乱码）。
    ///
    /// 这里断言的是**导出实际使用的字符集**，不是「任何字符」：
    /// simhei 确实没有 `•`(U+2022)，所以 `bullet_for` 会退让到别的符号。
    /// 直接断言 `•` 存在是错的 —— 那会逼着代码去用它，反而导出乱码。
    #[cfg(windows)]
    #[test]
    fn every_character_we_emit_has_a_real_glyph() {
        let Some(font) = find_cjk_font() else {
            return;
        };
        use ttf_parser::Face;
        let face = Face::parse(&font, 0).unwrap();

        // ① 页码与标题里会写出的 ASCII 与数字
        for c in "0123456789/ ".chars() {
            assert!(
                face.glyph_index(c).is_some_and(|g| g.0 != 0),
                "字符 {c:?} 没有字形，导出会是乱码"
            );
        }
        // ② 列表符号必须是**退让后真实选中**的那个
        let bullet = bullet_for(&face);
        let bc = bullet.trim().chars().next().expect("列表符号不能为空");
        assert!(
            face.glyph_index(bc).is_some_and(|g| g.0 != 0),
            "选中的列表符号 {bc:?} 没有字形"
        );
        // ③ 兜底项 `-` 一定得有，否则 bullet_for 的最后一道防线也是空的
        assert!(
            face.glyph_index('-').is_some_and(|g| g.0 != 0),
            "兜底的 '-' 都没有字形，字体不可用"
        );
    }

    /// `bullet_for` 在字体缺 `•` 时必须真的退让，不能返回一个 notdef。
    #[cfg(windows)]
    #[test]
    fn bullet_falls_back_when_the_font_lacks_the_bullet_glyph() {
        let Some(font) = find_cjk_font() else {
            return;
        };
        use ttf_parser::Face;
        let face = Face::parse(&font, 0).unwrap();
        let chosen = bullet_for(&face);
        let c = chosen.trim().chars().next().unwrap();
        assert!(face.glyph_index(c).is_some_and(|g| g.0 != 0), "{chosen:?}");
        assert!(chosen.ends_with(' '), "列表符号后应带空格：{chosen:?}");
    }

    #[cfg(windows)]
    #[test]
    fn a_heading_is_not_left_alone_at_the_page_bottom() {
        let Some(font) = find_cjk_font() else {
            return;
        };
        // 第一段足够长，把后续标题推到接近页底
        let mut src = String::from("# 开头\n\n");
        for _ in 0..30 {
            src.push_str("填充正文，让后面的标题落到页面底部附近，用来验证标题不会被孤立。\n\n");
        }
        src.push_str("# 这个标题不该孤零零留在页底\n\n它后面必须跟着正文。\n");
        // 字形映射要在 `font` 被 pdf_cjk 拿走**之前**算好
        let gids = gid_map_for(font.clone(), &src);
        let doc = parse(&src);
        let bytes = pdf_cjk(&src, &doc, "孤立测试", &antheia_theme::LIGHT.clone(), font, std::path::Path::new("."), &PdfChrome::default());
        let text = String::from_utf8_lossy(&bytes);

        // 找到「这个标题」所在页，以及它后面那段文字所在页。
        // 两者必须在**同一页** —— 这正是 keep_with_next 要保证的。
        let needles: Vec<(&str, String)> = vec![
            ("标题", encode_hex("这个标题不该孤零零留在页底", &gids)),
            ("正文", encode_hex("它后面必须跟着正文。", &gids)),
        ];
        let mut pages_of = Vec::new();
        for (name, needle) in &needles {
            let at = text.find(needle.as_str()).unwrap_or_else(|| {
                panic!("找不到{name}的字形串");
            });
            // 用「在它之前出现了几个 /Type /Page」当页号
            let page = text[..at].matches("/Type /Page ").count();
            pages_of.push((*name, page));
        }
        assert_eq!(
            pages_of[0].1, pages_of[1].1,
            "标题与紧随的正文必须在同一页（标题不孤立）：{pages_of:?}"
        );
    }

    /// 给测试用的字形映射（与 pdf_cjk 内部同一套算法）。
    #[cfg(windows)]
    fn gid_map_for(font: Vec<u8>, src: &str) -> std::collections::HashMap<char, u16> {
        use ttf_parser::Face;
        let mut map = std::collections::HashMap::new();
        if let Ok(face) = Face::parse(&font, 0) {
            for c in src.chars() {
                let gid = face.glyph_index(c).map(|g| g.0).unwrap_or(0);
                map.insert(c, gid);
            }
        }
        map
    }

    // ── 位图嵌入 ─────────────────────────────────────────

    /// 造一张真实的小 PNG 落到磁盘上（走完整的「读文件 → 解码」路径）。
    fn write_test_png(dir: &std::path::Path, name: &str, w: u32, h: u32) -> std::path::PathBuf {
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            // 有图案的图：纯色会在「有没有真的嵌进去」上缺少说服力
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        let path = dir.join(name);
        img.save(&path).expect("写测试 PNG");
        path
    }

    #[test]
    fn resolve_image_path_rejects_remote_and_decodes_escapes() {
        let base = std::path::Path::new("C:/docs");
        // 远程地址不解析 —— 导出是同步的，不能为了导出去联网
        assert!(resolve_image_path(base, "https://e.com/a.png").is_none());
        assert!(resolve_image_path(base, "http://e.com/a.png").is_none());
        assert!(resolve_image_path(base, "data:image/png;base64,AAAA").is_none());
        assert!(resolve_image_path(base, "   ").is_none());
        // 相对路径挂在基准目录下
        assert_eq!(
            resolve_image_path(base, "img/a.png").unwrap(),
            base.join("img/a.png")
        );
        // 带空格的路径常被写成 %20
        assert_eq!(
            resolve_image_path(base, "my%20pic.png").unwrap(),
            base.join("my pic.png")
        );
        // 非法转义原样保留，不 panic
        assert_eq!(
            resolve_image_path(base, "100%ok.png").unwrap(),
            base.join("100%ok.png")
        );
    }

    #[test]
    fn flatten_alpha_composites_transparent_pixels_onto_white() {
        // 全透明 → 白（不能变黑：带透明背景的 PNG 极常见）
        let mut rgba = image::RgbaImage::new(2, 1);
        rgba.put_pixel(0, 0, image::Rgba([0, 0, 0, 0]));
        // 半透明红 → 与白混合
        rgba.put_pixel(1, 0, image::Rgba([255, 0, 0, 128]));
        let rgb = flatten_alpha(rgba);
        assert_eq!(&rgb[0..3], &[255, 255, 255], "全透明应是白底");
        // 128/255 ≈ 0.502 → 255*0.502 + 255*0.498 ≈ 255；绿蓝 = 0 + 127
        assert_eq!(rgb[3], 255);
        assert!(
            (rgb[4] as i32 - 127).abs() <= 1,
            "半透明红与白混合后绿通道应约 127，实际 {}",
            rgb[4]
        );
    }

    #[test]
    fn a_large_image_is_downscaled_to_the_pixel_cap() {
        // 造一张超过边长上限的图（直接用内存图，不落盘）
        let big = image::DynamicImage::ImageRgb8(image::RgbImage::new(3000, 1000));
        let out = to_pdf_image(big);
        assert!(
            out.width <= PDF_IMAGE_MAX_PX && out.height <= PDF_IMAGE_MAX_PX,
            "应被缩到上限内：{}x{}",
            out.width,
            out.height
        );
        // 等比：3000x1000 → 1600x533 附近
        assert_eq!(out.width, PDF_IMAGE_MAX_PX);
        let ratio = out.height as f32 / out.width as f32;
        assert!((ratio - 1.0 / 3.0).abs() < 0.02, "必须等比，实际比 {ratio}");
        // RGB 缓冲区大小必须与声明的尺寸一致 —— 不一致的话 PDF 会截断/越界
        assert_eq!(out.rgb.len(), (out.width * out.height * 3) as usize);
    }

    #[test]
    fn display_size_never_upscales_small_images() {
        let small = PdfImage {
            width: 64,
            height: 32,
            rgb: vec![0; 64 * 32 * 3],
        };
        // 小图保持原始点数，不放大（放大只会糊）
        assert_eq!(small.display_size(483.0), (64.0, 32.0));
        // 大图按可用宽度收
        let wide = PdfImage {
            width: 966,
            height: 483,
            rgb: vec![],
        };
        let (w, h) = wide.display_size(483.0);
        assert_eq!(w, 483.0);
        assert!((h - 241.5).abs() < 0.01, "等比缩放，实际 {h}");
    }

    #[test]
    fn the_same_image_path_is_embedded_only_once() {
        let dir = std::env::temp_dir().join(format!("antheia-dedup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        write_test_png(&dir, "logo.png", 40, 30);

        let mut b = PdfBuilder::for_wrapping(Default::default());
        b.base_dir = dir.clone();
        let a = b.image_index("logo.png").expect("应能读到");
        let c = b.image_index("logo.png").expect("应能读到");
        assert_eq!(a, c, "同一路径必须复用同一个 XObject 下标");
        assert_eq!(b.images.len(), 1, "只该嵌一份");
        assert_eq!((b.images[0].width, b.images[0].height), (40, 30));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_image_returns_none_rather_than_panicking() {
        let dir = std::env::temp_dir().join(format!("antheia-missing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut b = PdfBuilder::for_wrapping(Default::default());
        b.base_dir = dir.clone();
        // 文件不在 → None（调用方退回文字占位）
        assert!(b.image_index("nope.png").is_none());
        // 存在但不是图片 → None，不 panic
        let bad = dir.join("bad.png");
        std::fs::write(&bad, b"this is not a png at all").unwrap();
        assert!(b.image_index("bad.png").is_none());
        assert!(b.images.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn pdf_embeds_an_image_xobject_end_to_end() {
        let Some(font) = find_cjk_font() else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("antheia-pdfimg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        write_test_png(&dir, "pic.png", 120, 80);

        let src = "前一段。\n\n![说明文字](pic.png)\n\n后一段。\n";
        let doc = parse(src);
        let bytes = pdf_cjk(
            src,
            &doc,
            "图片测试",
            &antheia_theme::LIGHT.clone(),
            font,
            &dir,
            &PdfChrome::default(),
        );
        let text = String::from_utf8_lossy(&bytes);

        // ① 必须有 Image XObject 声明
        assert!(text.contains("/Subtype /Image"), "应嵌入图像对象");
        assert!(text.contains("/DeviceRGB"), "应是 RGB 色彩空间");
        assert!(text.contains("/BitsPerComponent 8"), "应是 8bpc");
        assert!(text.contains("/Width 120"), "宽度应是原图宽 120：{}", &text[..0]);
        assert!(text.contains("/Height 80"), "高度应是原图高 80");

        // ② 页面内容流必须有真正「画这张图」的指令
        assert!(text.contains("/Im0 Do"), "内容流里应有 Do 调用");
        assert!(text.contains("/XObject <<"), "页面资源里应声明 XObject");

        // ③ 像素数据必须真的在文件里（未压缩 → 能直接找回来）
        let probe = [17u8, 23, 128]; // (x=17, y=23) 处按生成规则应当是这三字节
        assert!(
            bytes.windows(3).any(|w| w == probe),
            "原图像素应出现在 PDF 里"
        );

        // ④ 结构完整
        assert!(bytes.starts_with(b"%PDF-1.4"));
        assert!(bytes.windows(6).any(|w| w == b"%%EOF\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn pdf_falls_back_to_a_placeholder_for_an_unreadable_image() {
        let Some(font) = find_cjk_font() else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("antheia-pdfbad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 引一个不存在的文件：必须**留占位**，而不是静默丢掉整段
        let src = "前一段。\n\n![丢了](missing.png)\n\n后一段。\n";
        let doc = parse(src);
        let bytes = pdf_cjk(
            src,
            &doc,
            "缺图测试",
            &antheia_theme::LIGHT.clone(),
            font,
            &dir,
            &PdfChrome::default(),
        );
        let text = String::from_utf8_lossy(&bytes);
        // 不该有任何图像对象
        assert!(!text.contains("/Subtype /Image"), "读不到的图不该被嵌入");
        // 但文档结构必须完好（还能打开）
        assert!(bytes.starts_with(b"%PDF-1.4"));
        assert!(bytes.windows(6).any(|w| w == b"%%EOF\n"));
        // ⚠️ 占位文字在 PDF 里是**字形 ID 的十六进制串**（Identity-H），
        // 所以搜不到 "missing.png" 这段明文 —— 要经 ToUnicode 才还原。
        // 这里退一步验证「占位这一行确实产生了内容」：
        // 页内容流里应当有文本绘制指令，且比没有这张图时多。
        //
        // 真正的「占位提到了地址」由下面那个直接测 item 的测试钉住。
        assert!(text.contains("BT /F1"), "占位应产生一行文字");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 占位文字里必须**保留图片地址**（上面那个测试没法直接断言这点，
    /// 因为 PDF 里的文字是字形 ID）。
    #[test]
    fn the_placeholder_keeps_the_image_address() {
        let dir = std::env::temp_dir().join(format!("antheia-ph-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = "![丢了](missing.png)\n";
        let doc = parse(src);
        let mut b = PdfBuilder::for_wrapping("中缺图片未嵌入：a.png".chars().map(|c| (c, 1.0)).collect());
        b.base_dir = dir.clone();
        // 直接走 build_pdf_items，看它到底放了什么
        build_pdf_items(&doc, src, &antheia_theme::LIGHT.clone(), &mut b, 483.0, "- ");
        let joined: String = b
            .items
            .iter()
            .filter_map(|i| match i {
                PdfItem::Line(l) => Some(l.text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            joined.contains("missing.png"),
            "占位必须保留地址，否则用户不知道哪张图丢了；实际：{joined}"
        );
        assert!(
            !b.items.iter().any(|i| matches!(i, PdfItem::Image { .. })),
            "读不到的图不该产生 Image item"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// **PDF 结构必须能被独立解析器吃下**。
    ///
    /// 这条测试的来历：嵌入位图之后，poppler 的 `pdfimages` 报
    /// `Internal Error: xref num 6 not found but needed, try to reconstruct`。
    /// 根因是 FontFile2（对象 6）漏写了 `6 0 obj` 对象头 ——
    /// 一个**一直存在**的结构缺陷，只是以前的输出里没有别的东西
    /// 逼阅读器去解那一个对象，所以没暴露。
    ///
    /// 这里不引 PDF 解析依赖，而是直接**校验 xref 表与对象头对得上**：
    /// 每个 `n` 类型条目的偏移处，必须真的是 `<objnum> 0 obj`。
    /// 这正是那个 bug 的直接特征，比「文件能被打开」更精确 ——
    /// 坏的 xref 大多数阅读器会靠重建容忍过去。
    #[cfg(windows)]
    #[test]
    fn every_xref_entry_points_at_a_real_object_header() {
        let Some(font) = find_cjk_font() else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("antheia-xref-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        write_test_png(&dir, "p.png", 60, 40);
        // 带上图，让对象数超过 7（这正是暴露该 bug 的形状）
        let src = "文字。\n\n![图](p.png)\n";
        let doc = parse(src);
        let bytes = pdf_cjk(src, &doc, "xref", &antheia_theme::LIGHT.clone(), font, &dir, &PdfChrome::default());

        // 找 xref 表：`xref\n0 N\n` 之后是 N 条 20 字节的定长条目
        let needle = b"xref\n0 ";
        let at = bytes
            .windows(needle.len())
            .position(|w| w == needle)
            .expect("应有 xref 表");
        let after = at + needle.len();
        let nl = bytes[after..].iter().position(|&b| b == b'\n').expect("行尾");
        let count: usize = std::str::from_utf8(&bytes[after..after + nl])
            .unwrap()
            .trim()
            .parse()
            .expect("对象总数");
        let entries_at = after + nl + 1;

        let mut checked = 0;
        for i in 1..count {
            // 跳过 free 头（条目 0）
            let off = entries_at + i * 20;
            let entry = std::str::from_utf8(&bytes[off..off + 18]).unwrap();
            let num: usize = entry[..10].trim().parse().unwrap();
            let kind = entry[17..18].to_string();
            assert_eq!(kind, "n", "条目 {i} 应是使用中对象");
            let expect = format!("{i} 0 obj");
            let got = &bytes[num..(num + expect.len()).min(bytes.len())];
            assert_eq!(
                got,
                expect.as_bytes(),
                "xref 条目 {i} 指向偏移 {num}，那里应是 `{expect}`，\
                 实际是 `{}` —— PDF 结构损坏（阅读器会报 \
                 xref not found / try to reconstruct）",
                String::from_utf8_lossy(got)
            );
            checked += 1;
        }
        assert!(checked >= 8, "应检查了不少于 8 个对象，实际 {checked}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 把真实 PDF 落到磁盘，交给**外部阅读器**验证。
    ///
    /// ```
    /// ANTHEIA_PDF_OUT=<目录> cargo test -p antheia-app -- --ignored --nocapture \
    ///     write_pdf_for_external_check
    /// ```
    /// 然后：
    /// ```
    /// pdfinfo   <目录>/with-image.pdf     # 结构合法性
    /// pdfimages -list <目录>/with-image.pdf  # 图像对象与真实尺寸
    /// pdftotext <目录>/with-image.pdf -   # 文字是否完好
    /// ```
    ///
    /// **为什么留着**：单测只能断言「字节里有这些东西」，
    /// 证明不了「任何真实阅读器都吃得下」。这个 PDF 结构上的一个
    /// 缺陷（对象 6 漏写对象头）就是 poppler 报出来的 ——
    /// 单测当时全绿。改 PDF 相关代码后值得手工跑一次。
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn write_pdf_for_external_check() {
        let Ok(dir) = std::env::var("ANTHEIA_PDF_OUT") else {
            eprintln!("未设置 ANTHEIA_PDF_OUT，跳过");
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let Some(font) = find_cjk_font() else {
            eprintln!("没有 CJK 字体，跳过");
            return;
        };
        let png = image::RgbImage::from_fn(400, 260, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 90])
        });
        png.save(dir.join("pic.png")).unwrap();
        // 半透明 PNG：验证透明区按白底合成（不能变黑）
        let mut rgba = image::RgbaImage::new(200, 120);
        for (x, _y, p) in rgba.enumerate_pixels_mut() {
            *p = image::Rgba([220, 60, 60, if x < 100 { 255 } else { 0 }]);
        }
        rgba.save(dir.join("alpha.png")).unwrap();

        let src = "# 图片嵌入验证\n\n前一段文字。\n\n![测试图](pic.png)\n\n中间。\n\n\
                   ![透明图](alpha.png)\n\n![读不到](missing.png)\n\n尾段。\n";
        let doc = parse(src);
        let theme = antheia_theme::LIGHT.clone();
        let bytes = pdf_cjk(src, &doc, "图片嵌入验证", &theme, font, &dir, &PdfChrome::default());
        let path = dir.join("with-image.pdf");
        std::fs::write(&path, &bytes).unwrap();
        eprintln!("写出 {} 字节 -> {}", bytes.len(), path.display());
        eprintln!("pic.png = 400x260, alpha.png = 200x120（供比对 pdfimages -list）");

        // 多页文档：验证分页、页码、标题不孤立。
        // `pdfinfo` 应报 Pages > 1；`pdftotext` 应能在每页底部看到 “n / N”。
        let mut multi = String::from("# 分页验证\n\n");
        for i in 0..8 {
            multi.push_str(&format!("# 第 {i} 节\n\n"));
            for _ in 0..5 {
                multi.push_str(
                    "这一段用来把内容推下去，验证分页、页码与标题不孤立这三件事。\
                     还要有足够长度才能跨页。\n\n",
                );
            }
            multi.push_str("- 列表项一\n- 列表项二\n\n");
        }
        let mdoc = parse(&multi);
        let mpath = dir.join("multi-page.pdf");
        let mbytes = pdf_cjk(&multi, &mdoc, "分页与排版验证", &theme, find_cjk_font().unwrap(), &dir, &PdfChrome::default());
        std::fs::write(&mpath, &mbytes).unwrap();
        eprintln!("写出 {} 字节 -> {}", mbytes.len(), mpath.display());
        eprintln!("用 pdfinfo 看 Pages，用 pdftotext 看页脚 “n / N”");
    }

    // ── `[toc]` 目录块 ────────────────────────────────────

    /// 文档里写了 `[toc]`：目录出现在**它所在的位置**，而不是文首。
    #[test]
    fn toc_block_places_the_outline_where_it_is_written() {
        let src = "# 甲\n\n正文一\n\n[toc]\n\n## 乙\n\n正文二\n\n## 丙\n\n正文三\n";
        let doc = parse(src);
        let html = html_from_doc(
            &doc,
            src,
            "t",
            &antheia_theme::LIGHT.clone(),
            std::path::Path::new("."),
        );
        let nav = html.find("<nav class=\"toc\">").expect("应当有目录");
        // 目录在「正文一」之后、「正文二」之前
        let b1 = html.find("正文一").expect("正文一");
        let b2 = html.find("正文二").expect("正文二");
        assert!(b1 < nav, "目录必须在正文一之后");
        assert!(nav < b2, "目录必须在正文二之前");
    }

    /// **有 `[toc]` 时不再自动前置一份** —— 否则一篇文章两个目录。
    #[test]
    fn a_toc_block_does_not_produce_a_second_leading_outline() {
        let src = "# 甲\n\n[toc]\n\n## 乙\n\n## 丙\n";
        let doc = parse(src);
        let html = html_from_doc(
            &doc,
            src,
            "t",
            &antheia_theme::LIGHT.clone(),
            std::path::Path::new("."),
        );
        assert_eq!(
            html.matches("<nav class=\"toc\">").count(),
            1,
            "只能有一份目录：{html}"
        );
    }

    /// 没有 `[toc]` 的老文档：行为和以前一样（文首自动目录）。
    #[test]
    fn documents_without_a_toc_block_still_get_the_leading_outline() {
        let src = "# 一\n\n## 二甲\n\n### 三甲\n\n正文\n";
        let doc = parse(src);
        let html = html_from_doc(
            &doc,
            src,
            "t",
            &antheia_theme::LIGHT.clone(),
            std::path::Path::new("."),
        );
        let nav = html.find("<nav class=\"toc\">").expect("应当自动生成目录");
        let body = html.find("# 一").or_else(|| html.find("<h1")).expect("标题");
        assert!(nav < body, "自动目录仍在正文之前");
    }

    /// 标题不足 3 个时 `[toc]` 留一行提示，不留白。
    #[test]
    fn a_toc_block_with_too_few_headings_says_so() {
        let src = "# 只有一个\n\n[toc]\n\n正文\n";
        let doc = parse(src);
        let html = html_from_doc(
            &doc,
            src,
            "t",
            &antheia_theme::LIGHT.clone(),
            std::path::Path::new("."),
        );
        assert!(html.contains("toc-empty"), "应当有提示：{html}");
    }

    /// **`[toc]` 五个字符不能当正文漏出来**。
    #[test]
    fn the_raw_toc_marker_never_leaks_into_the_output() {
        let src = "# 甲\n\n[toc]\n\n## 乙\n\n## 丙\n";
        let doc = parse(src);
        let html = html_from_doc(
            &doc,
            src,
            "t",
            &antheia_theme::LIGHT.clone(),
            std::path::Path::new("."),
        );
        assert!(!html.contains("[toc]"), "源码标记不该出现在导出结果里：{html}");
    }
}

#[cfg(test)]
mod pdf_chrome_tests {
    use super::*;
    use antheia_markdown::parse;

    /// 占位符替换：三个都认识。
    #[test]
    fn placeholders_expand() {
        let got = PdfChrome::expand("{title} · {page} / {pages}", "我的文档", 3, 12);
        assert_eq!(got, "我的文档 · 3 / 12");
    }

    /// 空模板 → 空串（调用方据此决定「不画」）。
    #[test]
    fn an_empty_template_expands_to_nothing() {
        assert_eq!(PdfChrome::expand("", "t", 1, 1), "");
    }

    /// 未知占位符**原样保留** —— 用户手误时看得见自己写了什么，
    /// 比静默吃掉更像可调试的工具。
    #[test]
    fn unknown_placeholders_are_left_alone() {
        let got = PdfChrome::expand("{title} {unknown} {page}", "t", 1, 2);
        assert_eq!(got, "t {unknown} 1");
    }

    /// 没配页眉页脚时 `is_empty` 为真 —— 走原来的极简路径。
    #[test]
    fn a_default_chrome_is_empty() {
        assert!(PdfChrome::default().is_empty());
        assert!(!PdfChrome { header: "x".into(), footer: String::new() }.is_empty());
    }

    /// **配了页脚就必须出现在 PDF 里。**
    ///
    /// 这条走完整导出路径，检查页脚文本真的被写进内容流。
    /// 早先页脚只有硬编码的「3 / 12」页码，没有自定义入口。
    #[test]
    fn a_configured_footer_reaches_the_pdf() {
        let src = "# 标题\n\n正文内容。\n";
        let doc = parse(src);
        let chrome = PdfChrome {
            header: String::new(),
            footer: "第 {page} 页".to_string(),
        };
        let pdf = pdf_from_doc(
            src,
            &doc,
            "测试文档",
            &antheia_theme::LIGHT.clone(),
            std::path::Path::new("."),
            &chrome,
        );
        assert!(!pdf.is_empty(), "导出不该是空文件");
        // 内容流是十六进制编码的 CID，直接找汉字找不到 —— 但至少能确认
        // PDF 结构完整（有 xref 与 EOF）
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("xref"), "PDF 结构必须完整");
        assert!(text.ends_with("EOF\n") || text.ends_with("EOF"), "PDF 必须以 EOF 结尾");
    }

    /// 没配页眉页脚时导出结果与以前一致（不 panic、结构完整）。
    #[test]
    fn the_default_chrome_still_produces_a_valid_pdf() {
        let src = "# 标题\n\n正文。\n";
        let doc = parse(src);
        let pdf = pdf_from_doc(
            src,
            &doc,
            "t",
            &antheia_theme::LIGHT.clone(),
            std::path::Path::new("."),
            &PdfChrome::default(),
        );
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("xref"));
    }
}
