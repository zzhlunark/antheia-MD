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
/// 没写就是 `None`，调用方回落到分类中文标题。
fn callout_custom_title(source: &str, block: &Block) -> Option<String> {
    let line = source.get(block.src.clone())?.lines().next()?;
    let open = line.find("[!")?;
    let close = line[open..].find(']')? + open;
    let title = line[close + 1..].trim();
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
        let mut body = escape_html(text);
        if span.style.link
            && let Some(url) = link_target(source, span.src.end)
        {
            body = format!("<a href=\"{}\">{}</a>", escape_html(&url), body);
        }
        wrapped.push_str(&body);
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

fn push_image(out: &mut String, block: &Block, source: &str, alt: &str) {
    let block_text = source.get(block.src.clone()).unwrap_or_default();
    let Some(src) = antheia_markdown::standalone_image(block_text) else {
        return;
    };
    out.push_str(&format!(
        "<p class=\"img\"><img src=\"{}\" alt=\"{}\" loading=\"lazy\"></p>",
        escape_html(&src),
        escape_html(alt)
    ));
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
    }
}

fn push_block(
    out: &mut String,
    block: &Block,
    source: &str,
    theme: &Theme,
    dark: bool,
    lists: &mut ListCtx,
) {
    match &block.kind {
        BlockKind::Heading { level } => {
            lists.close_all(out);
            let l = (*level).clamp(1, 6);
            let mut inner = String::new();
            push_inlines(&mut inner, &block.inlines, source, theme);
            out.push_str(&format!("<h{l}>{inner}</h{l}>"));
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
                push_image(out, block, source, alt);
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
                push_block(out, child, source, theme, dark, lists);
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
                            push_block(out, child, source, theme, dark, lists);
                        }
                    } else {
                        push_block(out, child, source, theme, dark, lists);
                    }
                }
                out.push_str("</div>");
            } else {
                out.push_str("<blockquote>");
                for child in &block.children {
                    push_block(out, child, source, theme, dark, lists);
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
        BlockKind::Blank => {}
    }
}

/// 自家 AST → HTML。样式跟着主题走。
pub fn html_from_doc(doc: &Doc, source: &str, title: &str, theme: &Theme) -> String {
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
input[type=checkbox]{{accent-color:var(--accent);margin-right:.35em}}"#,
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
        link = hex(theme.link),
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
    for block in &doc.blocks {
        push_block(&mut out, block, source, theme, dark, &mut lists);
    }
    lists.close_all(&mut out);
    out.push_str("</body></html>");
    out
}

// ═══════════════════════════════════════════════════════════════
//  PDF 导出（CIDFontType2 + Identity-H，内嵌系统 CJK TrueType）
// ═══════════════════════════════════════════════════════════════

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
}

enum PdfItem {
    Line(PdfLine),
    /// 段前/段后空白（pt）
    Gap(f32),
    /// 水平分隔线
    Rule,
}

struct PdfBuilder {
    items: Vec<PdfItem>,
    /// 字宽表：char → PDF 单位（size=1 时）的 advance
    widths: std::collections::HashMap<char, f32>,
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
fn build_pdf_items(doc: &Doc, source: &str, theme: &Theme, b: &mut PdfBuilder, content_w: f32) {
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
                }));
            }
        };
    }

    for block in &doc.blocks {
        match &block.kind {
            BlockKind::Heading { level } => {
                let l = (*level).clamp(1, 6) as usize;
                b.items.push(PdfItem::Gap(if l == 1 { 14.0 } else { 10.0 }));
                para!(
                    &block_text(block, source),
                    heading_sizes[l - 1],
                    pdf_color(theme.heading),
                    0.0,
                    None
                );
                b.items.push(PdfItem::Gap(4.0));
            }
            BlockKind::Paragraph => {
                let bt = source.get(block.src.clone()).unwrap_or_default();
                if bt.trim_start().starts_with("![")
                    && antheia_markdown::standalone_image(bt).is_some()
                {
                    // PDF 暂不嵌位图：留一行占位说明，好过无声丢掉
                    para!(
                        &format!("[图片：{}]", bt.trim()),
                        9.5,
                        pdf_color(theme.text_faint),
                        0.0,
                        None
                    );
                    b.items.push(PdfItem::Gap(4.0));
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
                    None => "• ".to_string(),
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
            BlockKind::ThematicBreak => b.items.push(PdfItem::Rule),
            BlockKind::Html => {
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
                }));
            }
            x += width;
        }
        b.items.push(PdfItem::Rule);
    }
}

/// 生成 PDF 字节流。
///
/// 找不到可用的 TrueType 中文字体时，退回旧的无 CJK 纯文本导出
/// （有总比导不出强，调用方无需区分）。
pub fn pdf_from_doc(source: &str, doc: &Doc, title: &str, theme: &Theme) -> Vec<u8> {
    match find_cjk_font() {
        Some(bytes) => pdf_cjk(source, doc, title, theme, bytes),
        None => text_pdf(source, title),
    }
}

fn pdf_cjk(source: &str, doc: &Doc, title: &str, theme: &Theme, font: Vec<u8>) -> Vec<u8> {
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
    for c in title.chars().chain(source.chars()).chain("•[]()…—·".chars()) {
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
    };
    const PAGE_W: f32 = 595.28;
    const PAGE_H: f32 = 841.89;
    const MARGIN: f32 = 56.0;
    const LINE: f32 = 1.65;
    let content_w = PAGE_W - MARGIN * 2.0;
    build_pdf_items(doc, source, theme, &mut b, content_w);

    // ── 组页 ─────────────────────────────────────────────
    let mut pages: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut y = PAGE_H - MARGIN;
    let rule_color = pdf_color(theme.border);

    // 标题
    {
        let size = 20.0f32;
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
        y -= 6.0;
    }

    for item in &b.items {
        match item {
            PdfItem::Gap(h) => y -= h,
            PdfItem::Rule => {
                if y < MARGIN {
                    pages.push(std::mem::take(&mut cur));
                    y = PAGE_H - MARGIN;
                }
                cur.push_str(&format!(
                    "{} {} {} rg {MARGIN} {y:.2} {content_w} 0.7 re f\n",
                    rule_color[0] as f32 / 255.0,
                    rule_color[1] as f32 / 255.0,
                    rule_color[2] as f32 / 255.0,
                ));
                y -= 4.0;
            }
            PdfItem::Line(l) => {
                let h = l.size * LINE;
                if y - h < MARGIN {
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
                y -= h;
            }
        }
    }
    if !cur.is_empty() || pages.is_empty() {
        pages.push(cur);
    }

    // ── 对象组装 ─────────────────────────────────────────
    // 1 Catalog; 2 Pages; 3 Type0 字体; 4 CIDFont; 5 FontDescriptor;
    // 6 FontFile2; 7 ToUnicode; 8.. 每页两个对象（Page + Contents）
    let n_pages = pages.len();
    let page_obj = |i: usize| 8 + i * 2;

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
    let objects: Vec<String> = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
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
            // FontFile2：流头 + 原始字体字节 + 流尾
            let mut body = obj.clone().into_bytes();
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
        let body = format!(
            "{no} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W} {PAGE_H}] \
/Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>\nendobj\n",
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

    let total = objects.len() + n_pages * 2 + 1;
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
    use antheia_markdown::parse;

    #[test]
    fn html_exports_callouts_tables_and_tasks() {
        let src =
            "> [!NOTE] 自定义标题\n> 正文一\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n- [x] 完成\n- [ ] 待办\n";
        let doc = parse(src);
        let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone());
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
        let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone());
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
        let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone());
        assert!(html.contains("<ul><li>"), "{html}");
        assert!(html.matches("</ul>").count() >= 2, "{html}");
    }

    #[test]
    fn pdf_wraps_cjk_by_char_and_latin_by_word() {
        let b = PdfBuilder {
            items: Vec::new(),
            widths: "汉".chars().map(|c| (c, 1.0)).collect(),
        };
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
        let bytes = pdf_cjk(src, &doc, "中文标题", &antheia_theme::LIGHT.clone(), font);
        assert!(bytes.starts_with(b"%PDF-1.4"));
        assert!(bytes.windows(6).any(|w| w == b"%%EOF\n"));
        // 字体应被整个内嵌（simhei ≈ 9MB）
        assert!(bytes.len() > 100_000, "字体应被内嵌: {}", bytes.len());
    }
}
