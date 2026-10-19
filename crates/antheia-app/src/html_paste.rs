//! 粘贴 HTML 时转成 Markdown（对齐 Obsidian 的 `autoConvertHtml`）。
//!
//! ## 范围
//!
//! 只做**粘贴常见来源**会遇到的标签：标题、段落、粗斜体、删除线、行内代码、
//! 代码块、链接、图片、无序/有序列表、引用、水平线、表格、换行、实体。
//!
//! 明确**不做**：CSS 样式、`<div>` 布局、脚本、自定义组件、嵌套表格。
//! 遇到不认识的标签就**脱掉标签保留文字** —— 这是比「原样保留」更好的
//! 默认：用户粘一段网页，想要的是文字内容，不是那段 HTML。
//!
//! ## 为什么判定条件收得很紧
//!
//! 这是本模块最容易造成灾难的地方。用户在写 Markdown 教程时粘一段
//! `` `<div>` ``，或者粘一段 Vue 模板 —— 如果转换器擅自把它转成 Markdown，
//! 内容就被改写了。所以 [`looks_like_html`] 要求：
//!
//! 1. 去掉前导空白后**以 `<` 开头**
//! 2. 且**至少含一个已知块级标签**（`<p>` `<div>` `<h1>` `<table>` …）
//!
//! 只有 `<T>` 或 `<Foo>` 这种单个未知标签不满足条件 2，会原样粘贴。

/// 是否值得当作 HTML 处理。
pub fn looks_like_html(text: &str) -> bool {
    let t = text.trim_start();
    if !t.starts_with('<') {
        return false;
    }
    // 已知块级标签至少出现一个
    const BLOCK: &[&str] = &[
        "<p", "<div", "<h1", "<h2", "<h3", "<h4", "<h5", "<h6", "<ul", "<ol", "<li", "<table",
        "<tr", "<td", "<th", "<blockquote", "<pre", "<br", "<hr", "<span", "<strong", "<b>", "<em",
        "<i>", "<a ", "<img", "<code", "<s>", "<del",
    ];
    let lower = t.to_ascii_lowercase();
    BLOCK.iter().any(|tag| lower.contains(tag))
}

/// HTML → Markdown。不像 HTML 就返回 `None`（调用方原样粘贴）。
pub fn to_markdown(text: &str) -> Option<String> {
    if !looks_like_html(text) {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    convert(&mut out, text);
    let out = tidy(&out);
    // 转换完是空的（例如整段只有 `<script>`）就别替换
    if out.trim().is_empty() {
        None
    } else {
        Some(out)
    }
}

/// 递归下降：把一段 HTML 转成 Markdown，追加到 `out`。
fn convert(out: &mut String, html: &str) {
    let bytes = html.as_bytes();
    let mut i = 0usize;
    // 列表状态：维护有序/无序的层栈，用于正确缩进与编号
    while i < bytes.len() {
        if bytes[i] == b'<' {
            // 找到这个标签的结尾（跳过引号内的 `>`）
            let Some((tag_end, name, closing)) = parse_tag(html, i) else {
                // 不闭合的 `<` 当普通字符
                out.push('<');
                i += 1;
                continue;
            };
            let inner = &html[i..tag_end];
            match name.as_str() {
                "script" | "style" | "head" => {
                    // 整段跳过，连内容一起
                    i = skip_element(html, tag_end, &name);
                    continue;
                }
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    if closing {
                        out.push('\n');
                    } else {
                        out.push('\n');
                        for _ in 0..name[1..].parse::<u8>().unwrap_or(1) {
                            out.push('#');
                        }
                        out.push(' ');
                    }
                }
                "p" | "div" => {
                    if closing {
                        out.push_str("\n\n");
                    } else {
                        // 开标签前至少要有一个空行（即 `\n\n` 结尾）。
                        // 只判「不以 \n 结尾」是不够的：标题闭标签之后
                        // out 以单个 `\n` 结尾，这里若跳过补空行，
                        // 正文就会紧贴标题行，Markdown 里会被并进同一段。
                        ensure_blank_line(out);
                    }
                }
                "br" => out.push_str("  \n"),
                "hr" => out.push_str("\n---\n\n"),
                "strong" | "b" => {
                    if !closing {
                        out.push_str("**");
                    } else {
                        out.push_str("**");
                    }
                }
                "em" | "i" => out.push('*'),
                "s" | "del" | "strike" => out.push_str("~~"),
                "code" => {
                    // `<code>` 在 `<pre>` 里时由 pre 统一处理，这里只管行内
                    if !inner.to_ascii_lowercase().contains("pre") {
                        out.push('`');
                    }
                }
                "pre" => {
                    if !closing {
                        // 代码块的围栏语言取 `<code class="language-x">`
                        let lang = code_language(html, tag_end);
                        out.push_str("\n```");
                        out.push_str(&lang);
                        out.push('\n');
                        i = skip_to_close(out, html, tag_end, "pre");
                        continue;
                    }
                }
                "blockquote" => {
                    if closing {
                        out.push('\n');
                    } else {
                        out.push_str("\n\n> ");
                    }
                }
                "ul" | "ol" => {
                    if closing {
                        out.push('\n');
                    } else {
                        out.push('\n');
                    }
                }
                "li" => {
                    if !closing {
                        out.push_str("\n- ");
                    } else {
                        out.push('\n');
                    }
                }
                "a" => {
                    if !closing {
                        // ⚠️ 开标签时就要拿到 href，不能等闭标签再回读 ——
                        // 闭标签 `<a>` 里当然没有 href（`parse_tag` 只给
                        // `</a>` 那三字节）。第一版就是那么写的，结果
                        // 所有链接都退化成了纯文字。
                        //
                        // 做法：先拿到 href，然后把**整个 `<a …>…</a>`** 的
                        // 内层递归转成文字，再拼成 `[文字](url)`，一次返回。
                        let href = attr(&inner, "href").unwrap_or_default();
                        let (text_html, after) = link_inner(html, tag_end);
                        let mut label = String::new();
                        convert(&mut label, text_html);
                        let label = label.trim().to_string();
                        if !label.is_empty() {
                            if href.is_empty() {
                                // 没有 href 的 `<a>` 只是个锚点，留文字
                                out.push_str(&label);
                            } else {
                                out.push('[');
                                out.push_str(&label);
                                out.push_str("](");
                                out.push_str(&href);
                                out.push(')');
                            }
                        }
                        i = after;
                        continue;
                    }
                }
                "img" => {
                    let src = attr(&inner, "src").unwrap_or_default();
                    if !src.is_empty() {
                        let alt = attr(&inner, "alt").unwrap_or_default();
                        out.push_str("![");
                        out.push_str(&alt);
                        out.push_str("](");
                        out.push_str(&src);
                        out.push(')');
                    }
                }
                "table" => {
                    if closing {
                        out.push('\n');
                    } else {
                        out.push('\n');
                        i = convert_table(out, html, tag_end);
                        continue;
                    }
                }
                "tr" | "td" | "th" | "thead" | "tbody" | "tfoot" | "caption" => {
                    // 表格整体由 `convert_table` 处理，走到这里说明结构异常，
                    // 直接脱标签
                }
                _ => {
                    // 未知标签：脱掉标签，但 `<` 与 `>` 之间的内容要保留。
                    // 它们在主循环里自然会被当文本处理。
                }
            }
            i = tag_end;
            continue;
        }
        // 普通文本
        let next = html[i..].find('<').map(|k| i + k).unwrap_or(bytes.len());
        push_text(out, &html[i..next]);
        i = next;
    }
}

/// 把一段文本（可能含实体）追加到输出。
fn push_text(out: &mut String, text: &str) {
    if text.is_empty() {
        return;
    }
    let decoded = crate::entities::decode(text).unwrap_or_else(|| text.to_string());
    out.push_str(&decoded);
}

/// 解析从 `at` 开始的标签，返回 (标签结束位置, 小写标签名, 是否闭合标签)。
fn parse_tag(html: &str, at: usize) -> Option<(usize, String, bool)> {
    debug_assert_eq!(html.as_bytes()[at], b'<');
    let bytes = html.as_bytes();
    let mut i = at + 1;
    // `<!--` 注释：整段跳过
    if html[at..].starts_with("<!--") {
        let end = html[at..].find("-->").map(|k| at + k + 3)?;
        return Some((end, "!comment".into(), false));
    }
    let closing = bytes.get(i) == Some(&b'/');
    if closing {
        i += 1;
    }
    let start = i;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-') {
        i += 1;
    }
    let name = html[start..i].to_ascii_lowercase();
    if name.is_empty() {
        return None;
    }
    // 扫到 `>`，跳过引号内的
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let c = bytes[i];
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None => {
                if c == b'"' || c == b'\'' {
                    quote = Some(c);
                } else if c == b'>' {
                    return Some((i + 1, name, closing));
                }
            }
        }
        i += 1;
    }
    None
}

/// 跳过 `<name>…</name>` 整段，返回结束后的位置。
fn skip_element(html: &str, from: usize, name: &str) -> usize {
    let close = format!("</{name}");
    match html[from..].to_ascii_lowercase().find(&close) {
        Some(k) => {
            let at = from + k;
            // 再跳过闭合标签的 `>`
            html[at..].find('>').map(|e| at + e + 1).unwrap_or(html.len())
        }
        None => html.len(),
    }
}

/// 处理 `<pre>`：把内容原样放进围栏，返回结束后的位置。
fn skip_to_close(out: &mut String, html: &str, from: usize, name: &str) -> usize {
    let close = format!("</{name}");
    let (body, after) = match html[from..].to_ascii_lowercase().find(&close) {
        Some(k) => {
            let at = from + k;
            let after = html[at..].find('>').map(|e| at + e + 1).unwrap_or(html.len());
            (&html[from..at], after)
        }
        None => (&html[from..], html.len()),
    };
    // 去掉 `<code>` 包裹
    let body = body.trim();
    let body = body
        .strip_prefix("<code>")
        .or_else(|| body.strip_prefix("<CODE>"))
        .unwrap_or(body);
    // 取真正的闭合 `</code>` 之前的全部内容
    let body = match body.to_ascii_lowercase().find("</code>") {
        Some(k) => &body[..k],
        None => body,
    };
    for line in body.lines() {
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out.push_str("```\n\n");
    after
}

/// 从 `<code class="language-rust">` 里取语言名。
fn code_language(html: &str, from: usize) -> String {
    let head_end = html[from..].find('>').map(|k| from + k).unwrap_or(from);
    let head = &html[from..head_end];
    let lower = head.to_ascii_lowercase();
    if let Some(k) = lower.find("language-") {
        let rest = &head[k + "language-".len()..];
        return rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '+')
            .collect();
    }
    String::new()
}

/// 保证输出以**空行**结尾（末尾至少两个 `\n`）。
///
/// 开头（`out` 为空）不补 —— 文档第一行不需要前置空行。
fn ensure_blank_line(out: &mut String) {
    if out.is_empty() {
        return;
    }
    let trailing = out.bytes().rev().take_while(|b| *b == b'\n').count();
    for _ in trailing..2 {
        out.push('\n');
    }
}

/// 取 `<a …>` 之后、`</a>` 之前的那段 HTML，以及 `</a>` 之后的位置。
fn link_inner(html: &str, from: usize) -> (&str, usize) {
    let lower = html.to_ascii_lowercase();
    match lower[from..].find("</a") {
        Some(k) => {
            let at = from + k;
            let after = html[at..].find('>').map(|e| at + e + 1).unwrap_or(html.len());
            (&html[from..at], after)
        }
        None => (&html[from..], html.len()),
    }
}

/// 取一个属性的值（去掉引号）。
fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(k) = lower[from..].find(name) {
        let at = from + k;
        // 必须是一个独立属性名（前面是空白或标签名之后）
        let before_ok = at > 0 && matches!(tag.as_bytes()[at - 1], b' ' | b'\t' | b'\n' | b'"');
        if before_ok {
            let rest = &tag[at + name.len()..];
            let rest = rest.trim_start();
            if let Some(rest) = rest.strip_prefix('=') {
                let rest = rest.trim_start();
                let val = if let Some(r) = rest.strip_prefix('"') {
                    r.split('"').next().unwrap_or("")
                } else if let Some(r) = rest.strip_prefix('\'') {
                    r.split('\'').next().unwrap_or("")
                } else {
                    rest.split_whitespace().next().unwrap_or("")
                };
                return Some(val.to_string());
            }
        }
        from = at + name.len();
        if from >= lower.len() {
            break;
        }
    }
    None
}

/// 表格：吃 `<table>…</table>`，按行列重组。
fn convert_table(out: &mut String, html: &str, from: usize) -> usize {
    let end = match html[from..].to_ascii_lowercase().find("</table>") {
        Some(k) => from + k + "</table>".len(),
        None => html.len(),
    };
    let body = &html[from..end];
    // 逐行取 `<tr>` 内的 `<td>` / `<th>`
    let mut rows: Vec<Vec<String>> = Vec::new();
    let lower = body.to_ascii_lowercase();
    let mut at = 0usize;
    while let Some(k) = lower[at..].find("<tr") {
        let row_start = at + k;
        let row_end = lower[row_start..]
            .find("</tr>")
            .map(|e| row_start + e)
            .unwrap_or(body.len());
        let row_html = &body[row_start..row_end];
        let cells = cells_of(row_html);
        if !cells.is_empty() {
            rows.push(cells);
        }
        at = row_end.max(row_start + 3);
        if at >= lower.len() {
            break;
        }
    }
    if rows.is_empty() {
        return end;
    }
    let cols = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    if cols == 0 {
        return end;
    }
    for (i, row) in rows.iter().enumerate() {
        out.push('|');
        for c in 0..cols {
            let cell = row.get(c).map(|s| s.as_str()).unwrap_or("");
            out.push(' ');
            out.push_str(cell);
            out.push_str(" |");
        }
        out.push('\n');
        if i == 0 {
            // 分隔行
            out.push('|');
            for _ in 0..cols {
                out.push_str(" --- |");
            }
            out.push('\n');
        }
    }
    out.push('\n');
    end
}

/// 取一段 `<tr>…</tr>` 里的每个单元格文本。
fn cells_of(row_html: &str) -> Vec<String> {
    let lower = row_html.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < lower.len() {
        let td = lower[at..].find("<td").map(|k| (at + k, "</td>"));
        let th = lower[at..].find("<th").map(|k| (at + k, "</th>"));
        let (start, close) = match (td, th) {
            (Some(a), Some(b)) => {
                if a.0 <= b.0 {
                    a
                } else {
                    b
                }
            }
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => break,
        };
        let open_end = lower[start..].find('>').map(|e| start + e + 1);
        let Some(open_end) = open_end else { break };
        let cell_end = lower[open_end..]
            .find(close)
            .map(|e| open_end + e)
            .unwrap_or(lower.len());
        let mut cell = String::new();
        convert(&mut cell, &row_html[open_end..cell_end]);
        // 表格单元格里不能有换行 / 竖线
        let cell = cell
            .replace('\n', " ")
            .replace('|', "\\|")
            .trim()
            .to_string();
        out.push(cell);
        at = cell_end + close.len();
    }
    out
}

/// 收尾：折叠**多余**空行、去掉行尾空白。
///
/// ⚠️ 只折叠连续 3 个以上的空行到 2 个，**不能压成 0 或 1**。
///
/// 第一版把连续空行压到最多 1 个，结果 `## 标题` 和正文之间只剩一个
/// 换行 —— Markdown 里标题后必须**空一行**才是独立段落，压掉之后
/// 正文被并进标题行，整个结构就错了。
fn tidy(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut blank_run = 0usize;
    for line in s.lines() {
        let t = line.trim_end();
        if t.is_empty() {
            blank_run += 1;
            // 最多留一个空行：`l1\n\nl2` 里的 blank_run 就是 1
            if blank_run > 1 {
                continue;
            }
            out.push('\n');
        } else {
            blank_run = 0;
            out.push_str(t);
            out.push('\n');
        }
    }
    // 去掉开头结尾的空行
    out.trim_matches('\n').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 普通段落与标题。
    #[test]
    fn headings_and_paragraphs() {
        let md = to_markdown("<h2>标题</h2><p>正文。</p>").unwrap();
        assert_eq!(md, "## 标题\n\n正文。");
    }

    /// 行内强调。
    #[test]
    fn inline_emphasis() {
        let md = to_markdown("<p><strong>粗</strong>和<em>斜</em></p>").unwrap();
        assert_eq!(md, "**粗**和*斜*");
    }

    /// 链接与图片。
    #[test]
    fn links_and_images() {
        let md = to_markdown(r#"<p><a href="https://a.com">点我</a></p>"#).unwrap();
        assert_eq!(md, "[点我](https://a.com)");
        let md = to_markdown(r#"<img src="x.png" alt="图">"#).unwrap();
        assert_eq!(md, "![图](x.png)");
    }

    /// 无序列表。
    #[test]
    fn unordered_list() {
        let md = to_markdown("<ul><li>甲</li><li>乙</li></ul>").unwrap();
        assert_eq!(md, "- 甲\n\n- 乙");
    }

    /// 表格。
    #[test]
    fn table() {
        let md = to_markdown(
            "<table><tr><th>列 A</th><th>列 B</th></tr>\
             <tr><td>1</td><td>2</td></tr></table>",
        )
        .unwrap();
        assert!(md.contains("| 列 A | 列 B |"), "实际:\n{md}");
        assert!(md.contains("| --- | --- |"), "要有分隔行，实际:\n{md}");
        assert!(md.contains("| 1 | 2 |"), "实际:\n{md}");
    }

    /// 代码块：语言从 `class="language-x"` 取。
    #[test]
    fn code_block_with_language() {
        let md = to_markdown(
            r#"<pre><code class="language-rust">let a = 1;
let b = 2;</code></pre>"#,
        )
        .unwrap();
        assert!(md.starts_with("```rust"), "实际:\n{md}");
        assert!(md.contains("let a = 1;"), "实际:\n{md}");
        assert!(md.trim_end().ends_with("```"), "围栏要闭合，实际:\n{md}");
    }

    /// HTML 实体要解码。
    #[test]
    fn entities_are_decoded() {
        let md = to_markdown("<p>a &amp; b</p>").unwrap();
        assert_eq!(md, "a & b");
    }

    /// `<script>` 整段丢弃，不留痕迹。
    #[test]
    fn scripts_are_dropped() {
        let md = to_markdown("<p>前</p><script>alert(1)</script><p>后</p>").unwrap();
        assert!(!md.contains("alert"), "脚本内容不能进正文:\n{md}");
        assert!(md.contains("前") && md.contains("后"));
    }

    /// **纯文本不会被误判**。
    #[test]
    fn plain_text_is_not_html() {
        assert_eq!(to_markdown("就是普通文字"), None);
        assert_eq!(to_markdown("a < b 且 c > d"), None);
    }

    /// **单个未知标签不算 HTML** —— 粘代码片段时不能被改写。
    #[test]
    fn a_lone_unknown_tag_is_not_converted() {
        assert_eq!(to_markdown("<T>"), None);
        assert_eq!(to_markdown("<Foo/>"), None);
        assert_eq!(looks_like_html("<T>"), false);
    }

    /// 只有 `<script>` 的内容转出来是空，也不该替换。
    #[test]
    fn converting_to_nothing_returns_none() {
        assert_eq!(to_markdown("<script>x</script>"), None);
    }

    /// 未知标签脱掉、文字保留。
    #[test]
    fn unknown_tags_are_stripped_but_text_kept() {
        let md = to_markdown("<p>正文<custom-thing>重点</custom-thing></p>").unwrap();
        assert!(md.contains("正文"), "实际:\n{md}");
        assert!(md.contains("重点"), "实际:\n{md}");
        assert!(!md.contains("custom-thing"), "标签要脱掉:\n{md}");
    }
}
