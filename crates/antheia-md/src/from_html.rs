//! 把剪贴板中的 HTML 转换为 Markdown：按元素语义转换，不应用样式表。
//!
//! 容忍不配对的标签、不关闭的 `<br>`、`<img>` 和不加引号的属性；未识别的元素只保留文字，
//! `script`、`style`、`head` 等元素的内容不输出。

use crate::convert::destination;

/// 转换结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Converted {
    /// Markdown 原文。
    pub text: String,
    /// 是否含有文字以外的结构（标题、列表、链接、强调、表格、代码、图片、引用）。
    pub rich: bool,
    /// HTML 中显示的文字，去掉了全部空白：用来与同时放在剪贴板里的纯文本核对。
    pub plain: String,
}

/// 把 HTML `html` 转换为 Markdown。
pub fn from_html(html: &str) -> Converted {
    let mut w = Writer::default();
    for token in Tokens(html) {
        match token {
            Token::Open(name, attrs) => w.open(&name, attrs),
            Token::Close(name) => w.close(&name),
            Token::Text(text) => w.text(&super::html::decode_entities(text)),
        }
    }
    w.finish()
}

/// HTML 中的一项：开始标签（小写名字与属性原文）、结束标签或文字（实体未解码）。
enum Token<'a> {
    Open(String, &'a str),
    Close(String),
    Text(&'a str),
}

/// 依次读出 HTML 中的各项；跳过注释、文档类型声明和处理指令，不构成标签的 `<` 作为文字。
struct Tokens<'a>(&'a str);

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            let rest = self.0;
            if rest.is_empty() {
                return None;
            }
            let Some(at) = rest.find('<') else {
                self.0 = "";
                return Some(Token::Text(rest));
            };
            if at > 0 {
                self.0 = &rest[at..];
                return Some(Token::Text(&rest[..at]));
            }
            if let Some(comment) = rest.strip_prefix("<!--") {
                self.0 = comment.find("-->").map_or("", |end| &comment[end + 3..]);
                continue;
            }
            let close = rest.starts_with("</");
            let body = &rest[1 + usize::from(close)..];
            let name_len = body
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                .unwrap_or(body.len());
            if body.starts_with(['!', '?']) {
                self.0 = body.find('>').map_or("", |end| &body[end + 1..]);
                continue;
            }
            if name_len == 0 || !body.starts_with(|c: char| c.is_ascii_alphabetic()) {
                self.0 = &rest[1..];
                return Some(Token::Text("<"));
            }
            let end = tag_end(body).unwrap_or(body.len());
            self.0 = body.get(end + 1..).unwrap_or("");
            let name = body[..name_len].to_ascii_lowercase();
            return Some(match close {
                true => Token::Close(name),
                false => Token::Open(name, &body[name_len..end]),
            });
        }
    }
}

/// 标签里引号之外的第一个 `>` 的位置。
fn tag_end(body: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in body.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

/// 返回属性 `key` 的值（实体已解码）。
fn attr(attrs: &str, key: &str) -> Option<String> {
    super::html::attribute(&format!(" {attrs}"), key)
}

/// 包含后续内容的块：引用，或列表中的一项（续行缩进 `indent` 个空格）。
#[derive(Debug, Clone, Copy, PartialEq)]
enum Frame {
    Quote,
    List { ordered: bool, next: u32 },
    Item { indent: usize },
}

/// 行内的强调、代码或链接。
#[derive(Debug, Clone, PartialEq)]
enum Span {
    /// 强调：结束标签名和标记（`**`、`*`、`~~`）。
    Mark(String, &'static str),
    Code,
    Link(String),
    /// 不改变样式的标签（如 `<b style="font-weight:normal">`），仅用于配对。
    Plain(String),
}

#[derive(Default)]
struct Writer {
    out: String,
    rich: bool,
    stack: Vec<Frame>,
    /// 列表项第一块的记号，写出后清空。
    marker: Option<String>,
    /// 上一块是否位于列表项中：是时下一项不加空行。
    after_item: bool,
    /// 上一块续行的前缀；块之间的空行只保留两块共有的前缀。
    last_prefix: String,
    /// 尚未写出的行内文字。
    inline: String,
    spans: Vec<(Span, usize)>,
    heading: Option<usize>,
    /// 预排版文字的内容和语言。
    pre: Option<(String, String)>,
    table: Option<Table>,
    /// 位于内容不输出的元素中的层数。
    skip: usize,
    /// 见 [`Converted::plain`]。
    plain: String,
}

#[derive(Default)]
struct Table {
    rows: Vec<Vec<String>>,
    /// 当前单元格的内容在行内缓冲中的开始位置。
    cell: Option<usize>,
    /// 嵌套表格的层数：嵌套的表格只保留文字。
    nested: usize,
}

/// 是否为块元素（段落、标题、列表、引用等）。
fn is_block(name: &str) -> bool {
    matches!(
        name,
        "h1" | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "p"
            | "div"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "main"
            | "figure"
            | "figcaption"
            | "dt"
            | "dd"
            | "address"
            | "center"
            | "nav"
            | "aside"
            | "blockquote"
            | "ul"
            | "ol"
            | "li"
            | "pre"
            | "hr"
    )
}

/// 是否为内容不输出的元素。
fn is_skipped(name: &str) -> bool {
    matches!(name, "script" | "style" | "head" | "title" | "template")
}

/// 地址 `url` 是否为绝对地址（带协议或 `mailto:`）；相对地址不写成链接和图片。
fn absolute(url: &str) -> bool {
    let url = url.trim().to_ascii_lowercase();
    url.contains("://") || url.starts_with("mailto:")
}

fn span_name(span: &Span) -> &str {
    match span {
        Span::Mark(name, _) | Span::Plain(name) => name,
        Span::Code => "code",
        Span::Link(_) => "a",
    }
}

/// 返回 `class` 中 `language-`、`lang-` 之后的语言名。
fn code_lang(attrs: &str) -> String {
    let class = attr(attrs, "class").unwrap_or_default();
    (class.split_whitespace())
        .find_map(|c| {
            c.strip_prefix("language-")
                .or_else(|| c.strip_prefix("lang-"))
        })
        .unwrap_or_default()
        .to_owned()
}

fn longest_run(text: &str, c: char) -> usize {
    let (mut best, mut run) = (0, 0);
    for ch in text.chars() {
        run = if ch == c { run + 1 } else { 0 };
        best = best.max(run);
    }
    best
}

/// 转义会被解析为标记的字符：反斜杠、`*`、反引号、方括号、`<`、`~`、`$`，以及不在词中的 `_`。
fn escape(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        let inside_word = |k: Option<&char>| k.is_some_and(|c| c.is_alphanumeric());
        let underscore = c == '_'
            && !(inside_word(i.checked_sub(1).and_then(|k| chars.get(k)))
                && inside_word(chars.get(i + 1)));
        if matches!(c, '\\' | '*' | '`' | '[' | ']' | '<' | '~' | '$') || underscore {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// 去掉 `text` 两端的空白和换行（`\` 加换行）。
fn trim_breaks(text: &str) -> &str {
    let mut text = text.trim();
    loop {
        let trimmed = (text.strip_prefix("\\\n").map(str::trim_start)).or_else(|| {
            text.strip_suffix('\\')
                .filter(|t| !escaped(t))
                .map(str::trim_end)
        });
        match trimmed {
            Some(t) => text = t,
            None => return text,
        }
    }
}

/// `text` 末尾是否有奇数个反斜杠，即紧随其后的字符被转义。
fn escaped(text: &str) -> bool {
    text.bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1
}

/// 段首像标题、引用或列表记号时在前面加反斜杠。
fn escape_start(text: &str) -> String {
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    let listy = (digits > 0 && text[digits..].starts_with(". "))
        || ["- ", "+ ", "> ", "#"].iter().any(|p| text.starts_with(p));
    match listy {
        true => format!("\\{text}"),
        false => text.to_owned(),
    }
}

mod writer;

#[cfg(test)]
mod tests;
