//! HTML → Markdown 主转换循环与标签解析辅助（跳过元素、代码语言、属性、链接内文）。

use super::*;

/// 递归下降：把一段 HTML 转成 Markdown，追加到 `out`。
pub(crate) fn convert(out: &mut String, html: &str) {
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
                "strong" | "b" => out.push_str("**"),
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
                        // 开标签时就要拿到 href，不能等闭标签再回读 ——
                        // 闭标签 `<a>` 里当然没有 href（`parse_tag` 只给
                        // `</a>` 那三字节）。第一版就是那么写的，结果
                        // 所有链接都退化成了纯文字。
                        //
                        // 做法：先拿到 href，然后把整个 `<a …>…</a>` 的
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
pub(crate) fn push_text(out: &mut String, text: &str) {
    if text.is_empty() {
        return;
    }
    let decoded = crate::entities::decode(text).unwrap_or_else(|| text.to_string());
    out.push_str(&decoded);
}

/// 解析从 `at` 开始的标签，返回 (标签结束位置, 小写标签名, 是否闭合标签)。
pub(crate) fn parse_tag(html: &str, at: usize) -> Option<(usize, String, bool)> {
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
pub(crate) fn skip_element(html: &str, from: usize, name: &str) -> usize {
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
pub(crate) fn skip_to_close(out: &mut String, html: &str, from: usize, name: &str) -> usize {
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
pub(crate) fn code_language(html: &str, from: usize) -> String {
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

/// 保证输出以空行结尾（末尾至少两个 `\n`）。
///
/// 开头（`out` 为空）不补 —— 文档第一行不需要前置空行。
pub(crate) fn ensure_blank_line(out: &mut String) {
    if out.is_empty() {
        return;
    }
    let trailing = out.bytes().rev().take_while(|b| *b == b'\n').count();
    for _ in trailing..2 {
        out.push('\n');
    }
}

/// 取 `<a …>` 之后、`</a>` 之前的那段 HTML，以及 `</a>` 之后的位置。
pub(crate) fn link_inner(html: &str, from: usize) -> (&str, usize) {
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
pub(crate) fn attr(tag: &str, name: &str) -> Option<String> {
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
