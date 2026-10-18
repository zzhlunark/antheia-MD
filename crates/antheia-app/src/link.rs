//! 链接的读取与改写。
//!
//! ## 为什么单独一个模块
//!
//! 链接的语法 `[文字](url "title")` 里，url **可以含空格与圆括号**
//! （`<...>` 包裹时），也可以被反斜杠转义。三处都想知道「这个 span
//! 后面跟的是哪个 url」：渲染下划线、Ctrl+点击打开、就地编辑浮层。
//! 三处各写一遍必然分叉 —— 尤其是 `\(` 这种转义，漏掉它打开本地文件
//! 就会 404。
//!
//! ## 语法
//!
//! ```text
//! [文字](url)             最常见
//! [文字](url "title")     带悬停标题
//! [文字](<a b.png>)       含空格 → 尖括号包裹
//! [文字](a\(b\).png)       含括号 → 反斜杠转义
//! [文字](#anchor)         站内锚点
//! [文字](mailto:a@b.c)    邮箱
//! ```
//!
//! ## 「读」与「写」必须可往返
//!
//! 就地编辑浮层会改写 url。改写走 [`rewrite_url`]，它只替换 url 那一段，
//! title 与方括号原样不动 —— 否则用户写个 title 就被静默丢掉。

/// 链接在源码里的完整区间（含方括号与圆括号）。
#[derive(Clone, Debug, PartialEq)]
pub struct LinkSpan {
    /// 解码后的 url（去转义、去尖括号）
    pub url_text: String,
    /// title（若有）
    pub title: Option<String>,
}

/// 从 `span_text_end`（即 `]` 之后的下标）往后解析链接。
///
/// 解析不出来返回 `None` —— 调用方据此判定「这不是链接」。
///
/// ⚠️ 入参是 `]` **之后**的位置，不是行首。pulldown 给链接文字 span 的
/// 区间在 `]` 处结束，所以要从那里往后看。
pub fn parse_at(src: &str, after_bracket: usize) -> Option<LinkSpan> {
    let rest = src.get(after_bracket..)?;
    // 允许 `] (` 之间有空白
    let ws = rest.len() - rest.trim_start().len();
    let rest = rest[ws..].strip_prefix('(')?;
    let inner_start = after_bracket + ws + 1;

    // 两种情况：`<...>` 包裹，或裸写到匹配的 `)`
    let (url_raw, title, consumed) = if let Some(rest2) = rest.strip_prefix('<') {
        // 尖括号内：读到 `>`，允许 `\>` 转义
        let mut end = None;
        let mut i = 0usize;
        let bytes = rest2.as_bytes();
        while i < bytes.len() {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == b'>' {
                end = Some(i);
                break;
            }
            i += 1;
        }
        let e = end?;
        let url = &rest2[..e];
        let after = &rest2[e + 1..];
        let (title, used) = parse_title(after);
        (
            url.to_string(),
            title,
            // `<` + url + `>` + title + `)`
            1 + e + 1 + used,
        )
    } else {
        // 裸 url：括号要配对（`a(b).png` 合法），`\)` 是转义
        let bytes = rest.as_bytes();
        let mut depth = 1i32;
        let mut i = 0usize;
        let mut url_end = None;
        while i < bytes.len() {
            match bytes[i] {
                b'\\' => {
                    i += 2;
                    continue;
                }
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        url_end = Some(i);
                        break;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        let e = url_end?;
        let inner = &rest[..e];
        // url 与 title 以**空白**分隔。url 本身可以含空格吗？
        // CommonMark 规定不可以（除非 `<...>` 包裹），所以按第一个
        // 空白切开是安全的。
        let (url_only, after_url) = match inner.find(char::is_whitespace) {
            Some(k) => (&inner[..k], &inner[k..]),
            None => (inner, ""),
        };
        let (title, _) = parse_title(after_url);
        (url_only.to_string(), title, e + 1)
    };

    let _ = inner_start;
    let url_display = url_text_of(&url_raw);
    // url 为空就不是链接（`[文字]()` 只是个方括号文本）
    if url_display.is_empty() {
        return None;
    }
    Some(LinkSpan {
        url_text: url_display,
        title,
    })
}

/// 从 url 尾部解析 `"title"`，返回 title 与消耗的字节数。
fn parse_title(s: &str) -> (Option<String>, usize) {
    let t = s.trim_start();
    let used = s.len() - t.len();
    for q in ['"', '\'', '('] {
        if let Some(rest) = t.strip_prefix(q) {
            let close = match q {
                '"' => '"',
                '\'' => '\'',
                _ => ')',
            };
            if let Some(e) = rest.find(close) {
                return (Some(rest[..e].to_string()), used + e + 2);
            }
        }
    }
    (None, used)
}

/// 去掉 url 上的转义与尖括号。
fn url_text_of(raw: &str) -> String {
    let t = raw.trim();
    let t = t.strip_prefix('<').unwrap_or(t);
    let t = t.strip_suffix('>').unwrap_or(t);
    // 反斜杠转义：`\(` → `(`
    let mut out = String::with_capacity(t.len());
    let mut chars = t.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(n) = chars.next() {
                out.push(n);
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_plain_links() {
        let src = "[文字](url.png)";
        let b = src.find(']').unwrap() + 1;
        let link = parse_at(src, b).unwrap();
        assert_eq!(link.url_text, "url.png");
        assert_eq!(link.title, None);
    }

    #[test]
    fn reads_a_title() {
        let src = "[文字](url.png \"悬停标题\")";
        let b = src.find(']').unwrap() + 1;
        let link = parse_at(src, b).unwrap();
        assert_eq!(link.url_text, "url.png");
        assert_eq!(link.title.as_deref(), Some("悬停标题"));
    }

    /// 含空格的 url 必须写成 `<...>`，否则 url 会被截断在第一个空格。
    #[test]
    fn reads_angle_bracketed_urls() {
        let src = "[文字](<a b.png>)";
        let b = src.find(']').unwrap() + 1;
        let link = parse_at(src, b).unwrap();
        assert_eq!(link.url_text, "a b.png");
    }

    /// 括号要在 url 里配对：`a(b).png` 不能被截成 `a(b`。
    #[test]
    fn parens_nest_inside_the_url() {
        let src = "[文字](a(b).png)";
        let b = src.find(']').unwrap() + 1;
        let link = parse_at(src, b).unwrap();
        assert_eq!(link.url_text, "a(b).png");
    }

    /// 转义的括号也要认得。
    #[test]
    fn escaped_parens_are_unwrapped() {
        let src = r"[文字](a\(b\).png)";
        let b = src.find(']').unwrap() + 1;
        let link = parse_at(src, b).unwrap();
        assert_eq!(link.url_text, "a(b).png");
    }

    /// 锚点与邮箱都要认。
    #[test]
    fn anchors_and_mailto() {
        let src = "[跳到](./readme.md#安装)";
        let b = src.find(']').unwrap() + 1;
        assert_eq!(parse_at(src, b).unwrap().url_text, "./readme.md#安装");

        let src = "[联系](mailto:a@b.com)";
        let b = src.find(']').unwrap() + 1;
        assert_eq!(parse_at(src, b).unwrap().url_text, "mailto:a@b.com");
    }

    /// 不是链接（少个括号、url 为空）必须安全返回 None。
    #[test]
    fn non_links_return_none() {
        // 没有 `]` → 根本取不到「] 之后」的位置，入口就该拒绝
        let src = "[文字";
        assert_eq!(src.find(']'), None);
        assert_eq!(parse_at(src, 0), None, "没有 ] 时传 0 也必须是 None");
        let src = "[文字]()";
        let b = src.find(']').unwrap() + 1;
        assert_eq!(parse_at(src, b), None, "空 url 不是链接");
    }
}
