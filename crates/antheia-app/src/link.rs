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

    // 两种情况：`<...>` 包裹，或裸写到匹配的 `)`
    let (url_raw, title) = if let Some(rest2) = rest.strip_prefix('<') {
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
        let (title, _) = parse_title(after);
        (url.to_string(), title)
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
        (url_only.to_string(), title)
    };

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

/// 点开一个链接时它指向什么。分类是纯函数，点击路径只按它分派：
/// 站内锚点跳标题、`.md` 开新标签、其它本地文件交给系统默认程序、
/// 网址交给默认浏览器。
#[derive(Clone, Debug, PartialEq)]
pub enum LinkTarget {
    /// `#标题`：本文档内跳转（不含 `#`）
    Anchor(String),
    /// 交给系统按协议打开：http(s)、mailto、`obsidian://` 一类自定义协议。
    /// 裸 `www.` 开头补 `https://`（否则系统把它当成文件名找）。
    Web(String),
    /// 本地 Markdown：在新标签里打开；`#锚点`（若有）留给打开后跳转
    Markdown { path: std::path::PathBuf, anchor: Option<String> },
    /// 其它本地文件：系统默认程序
    LocalFile(std::path::PathBuf),
}

/// 把链接 url 分类。相对路径按**当前文档所在目录**解析（与渲染图片同一规则）；
/// 文档还没保存（`doc_dir = None`）时原样保留，交给系统时会报「找不到文件」。
pub fn classify(url: &str, doc_dir: Option<&std::path::Path>) -> LinkTarget {
    let url = url.trim();
    if let Some(anchor) = url.strip_prefix('#') {
        return LinkTarget::Anchor(anchor.to_string());
    }
    // `C:\a.md` / `C:/a.md` 的 `C:` 长得像协议名，要先认成盘符路径。
    let drive = url.len() >= 3
        && url.as_bytes()[0].is_ascii_alphabetic()
        && url.as_bytes()[1] == b':'
        && matches!(url.as_bytes()[2], b'/' | b'\\');
    let local = if drive || url.starts_with("\\\\") {
        url.to_string()
    } else if let Some(rest) = strip_scheme(url, "file") {
        // file:///C:/a.md → C:/a.md；file:///home/a.md → /home/a.md
        let rest = rest.trim_start_matches('/');
        let rest = if rest.len() >= 2 && rest.as_bytes()[1] == b':' {
            rest.to_string()
        } else {
            format!("/{rest}")
        };
        percent_decode(&rest)
    } else if has_scheme(url) {
        return LinkTarget::Web(url.to_string());
    } else if url.len() > 4 && url[..4].eq_ignore_ascii_case("www.") {
        return LinkTarget::Web(format!("https://{url}"));
    } else {
        percent_decode(url)
    };
    let (file, anchor) = match local.rfind('#') {
        Some(i) => (&local[..i], Some(local[i + 1..].to_string()).filter(|a| !a.is_empty())),
        None => (local.as_str(), None),
    };
    // 盘符 / UNC 已是绝对路径（在非 Windows 上 `Path` 认不出来，显式跳过拼接）
    let path = resolve(file, if drive || url.starts_with("\\\\") { None } else { doc_dir });
    let is_md = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "md" | "markdown" | "mdown" | "mkd"));
    if is_md {
        LinkTarget::Markdown { path, anchor }
    } else {
        LinkTarget::LocalFile(path)
    }
}

/// `scheme:` 前缀（RFC 3986：字母开头，后面字母数字 `+-.`，至少两个字符 ——
/// 单个字母是盘符）。
fn has_scheme(url: &str) -> bool {
    let Some(colon) = url.find(':') else {
        return false;
    };
    let name = &url[..colon];
    name.len() >= 2
        && name.as_bytes()[0].is_ascii_alphabetic()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

fn strip_scheme<'a>(url: &'a str, scheme: &str) -> Option<&'a str> {
    let (name, rest) = url.split_once(':')?;
    name.eq_ignore_ascii_case(scheme).then_some(rest)
}

/// 相对路径拼到文档目录上，并按字面消掉 `.` / `..`（不碰文件系统：
/// 链接指向的文件可能不存在，`canonicalize` 会直接失败）。
fn resolve(file: &str, doc_dir: Option<&std::path::Path>) -> std::path::PathBuf {
    use std::path::{Component, PathBuf};
    let raw = PathBuf::from(file.replace('\\', "/"));
    let joined = match doc_dir {
        Some(dir) if raw.is_relative() && !file.starts_with('/') && !file.starts_with('\\') => {
            dir.join(&raw)
        }
        _ => raw,
    };
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// `%20` 一类的百分号转义解码（只解合法的两位十六进制，解出非 UTF-8 时原样保留）。
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push(h * 16 + l);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

fn hex(c: u8) -> Option<u8> {
    (c as char).to_digit(16).map(|d| d as u8)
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

    /// 点击链接的分派：协议、裸 www、盘符、file://、相对路径、百分号转义。
    #[test]
    fn classifies_link_targets() {
        use std::path::{Path, PathBuf};
        let dir = Path::new("/docs/notes");
        let c = |u: &str| classify(u, Some(dir));
        assert_eq!(c("#安装"), LinkTarget::Anchor("安装".into()));
        assert_eq!(c("https://a.com/?x=1&y=2"), LinkTarget::Web("https://a.com/?x=1&y=2".into()));
        assert_eq!(c("mailto:a@b.com"), LinkTarget::Web("mailto:a@b.com".into()));
        assert_eq!(c("obsidian://open?v=1"), LinkTarget::Web("obsidian://open?v=1".into()));
        assert_eq!(c("www.example.com"), LinkTarget::Web("https://www.example.com".into()));
        assert_eq!(
            c("./sub/b.md#第二节"),
            LinkTarget::Markdown {
                path: PathBuf::from("/docs/notes/sub/b.md"),
                anchor: Some("第二节".into())
            }
        );
        assert_eq!(
            c("../My%20Note.MD"),
            LinkTarget::Markdown { path: PathBuf::from("/docs/My Note.MD"), anchor: None }
        );
        assert_eq!(c("img/a b.png"), LinkTarget::LocalFile(PathBuf::from("/docs/notes/img/a b.png")));
        assert_eq!(c("/abs/x.pdf"), LinkTarget::LocalFile(PathBuf::from("/abs/x.pdf")));
        // 盘符不是协议（`C:` 只有一个字母）
        assert!(matches!(c("C:\\x\\y.md"), LinkTarget::Markdown { .. }));
        assert!(matches!(c("C:/x/report.pdf"), LinkTarget::LocalFile(_)));
        assert_eq!(
            classify("file:///home/u/a%20b.txt", None),
            LinkTarget::LocalFile(PathBuf::from("/home/u/a b.txt"))
        );
        // 未保存的文档：相对路径原样保留
        assert_eq!(classify("b.md", None), LinkTarget::Markdown { path: PathBuf::from("b.md"), anchor: None });
    }
}
