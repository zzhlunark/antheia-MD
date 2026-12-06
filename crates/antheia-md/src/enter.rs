//! 可编辑的预览中正文（段落、标题）的回车：另起一段，列表新增一项，引用中另起一段；
//! 在空的列表项、空的引用段落上按回车时退出一层。⇧ 回车在段内换行，继续同一项或同一段引用。
//!
//! `backspace` 在光标紧跟列表记号、引用的 `>` 或标题的 `#` 时移除该标记；`shift` 处理 Tab、
//! ⇧Tab 的列表缩进与退出；`fence` 在围栏行末尾补全闭围栏。只读光标所在行及其上方若干行，
//! 不依赖解析结果，因此输入快于后台解析时结果仍正确。

/// 往上找上一层列表项时最多读取的行数（行，取自调参）。
///
/// 列表项之间隔着很多空行时不再向上找，避免每次回车都扫描到文档开头。
const LOOKBACK: usize = 200;

/// 按回车要做的修改：把光标之前 `before` 个字节到光标之后 `after` 个字节替换成 `text`，光标
/// 放在 `text` 之后。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    /// 换掉的字节数（光标之前）。
    pub before: usize,
    /// 换掉的字节数（光标之后）。
    pub after: usize,
    /// 换成的文字（换行是 `\n`，插入时按文档的行尾风格转换）。
    pub text: String,
}

impl Edit {
    fn insert(text: String) -> Self {
        Self {
            before: 0,
            after: 0,
            text,
        }
    }
}

/// 一行开头的块标记（引用、缩进、列表记号、标记之后的内容）。
#[derive(Debug, Default)]
pub(super) struct Prefix<'a> {
    /// 引用的 `>`（连同前后的空格），可以有几层。
    pub(super) quote: &'a str,
    /// 列表项的缩进（引用之后）。
    pub(super) indent: &'a str,
    /// 列表项的记号。
    pub(super) marker: Option<Marker<'a>>,
    /// 标记之后的内容。
    pub(super) rest: &'a str,
}

/// 列表项的记号：`-`、`*`、`+`，或者 `1.`、`1)`；后面的空格；是否为任务列表。
#[derive(Debug)]
pub(super) struct Marker<'a> {
    pub(super) bullet: &'a str,
    pub(super) gap: &'a str,
    pub(super) task: bool,
    /// 任务框是否勾上了。
    pub(super) checked: bool,
}

impl Marker<'_> {
    /// 返回下一项的记号：符号不变，序号加一，任务框为未勾选状态。
    fn next(&self) -> String {
        let bullet = match self.bullet.split_at(self.bullet.len() - 1) {
            (digits, delim) if !digits.is_empty() => match digits.parse::<u64>() {
                Ok(n) => format!("{}{delim}", n + 1),
                Err(_) => self.bullet.to_owned(),
            },
            _ => self.bullet.to_owned(),
        };
        let task = if self.task { "[ ] " } else { "" };
        format!("{bullet}{}{task}", self.gap)
    }

    /// 是否为有序列表项。
    pub(super) fn ordered(&self) -> bool {
        self.bullet.len() > 1
    }

    /// 有序列表项的序号；无序列表项为 `None`。
    fn number(&self) -> Option<u64> {
        self.bullet[..self.bullet.len() - 1].parse().ok()
    }

    /// 记号（连同空格、任务框）占的宽度（字节）：同一项的续行缩进到这里。
    fn width(&self) -> usize {
        self.bullet.len() + self.gap.len() + if self.task { 4 } else { 0 }
    }
}

/// 解析一行开头的块标记；不是列表项时 `marker` 为 `None`，`rest` 是第一个非缩进字符之后的
/// 全部内容。
pub(super) fn parse(line: &str) -> Prefix<'_> {
    let bytes = line.as_bytes();
    let mut at = 0;
    // 引用：每层前面最多 3 个空格，`>` 后面的一个空格算在标记里。
    loop {
        let spaces = bytes[at..].iter().take_while(|&&b| b == b' ').count();
        if spaces > 3 || bytes.get(at + spaces) != Some(&b'>') {
            break;
        }
        at += spaces + 1;
        if matches!(bytes.get(at), Some(b' ' | b'\t')) {
            at += 1;
        }
    }
    let quote = &line[..at];
    let indent_len = bytes[at..]
        .iter()
        .take_while(|&&b| b == b' ' || b == b'\t')
        .count();
    let indent = &line[at..at + indent_len];
    let body = &line[at + indent_len..];
    let digits = body.bytes().take_while(u8::is_ascii_digit).count();
    let bullet_len = match body.as_bytes().first() {
        Some(b'-' | b'*' | b'+') => 1,
        Some(b'0'..=b'9')
            if digits <= 9 && matches!(body.as_bytes().get(digits), Some(b'.' | b')')) =>
        {
            digits + 1
        }
        _ => 0,
    };
    let gap_len = body.as_bytes()[bullet_len..]
        .iter()
        .take_while(|&&b| b == b' ' || b == b'\t')
        .count();
    if bullet_len == 0 || gap_len == 0 {
        return Prefix {
            quote,
            rest: &line[at..],
            ..Default::default()
        };
    }
    let after = &body[bullet_len + gap_len..];
    let task = ["[ ] ", "[x] ", "[X] "]
        .iter()
        .any(|t| after.starts_with(t))
        || ["[ ]", "[x]", "[X]"].contains(&after);
    let checked = task
        && after
            .as_bytes()
            .get(1)
            .is_some_and(|b| b.eq_ignore_ascii_case(&b'x'));
    let rest = if task {
        after.get(4..).unwrap_or("")
    } else {
        after
    };
    Prefix {
        quote,
        indent,
        marker: Some(Marker {
            bullet: &body[..bullet_len],
            gap: &body[bullet_len..bullet_len + gap_len],
            task,
            checked,
        }),
        rest,
    }
}

/// 返回引用的层数。
fn depth(quote: &str) -> usize {
    quote.bytes().filter(|&b| b == b'>').count()
}

/// 返回去掉最内层之后的引用标记。
fn outer(quote: &str) -> &str {
    quote
        .rfind('>')
        .map_or("", |i| &quote[..i])
        .trim_end_matches(' ')
        .trim_end_matches('\t')
}

/// 返回在正文里按回车要做的修改。
///
/// `before` 是光标所在的行从行首到光标的文字，`after` 是光标到行尾（不含换行符）的文字，
/// `next` 是下一行（没有时为 `None`），`above` 从上一行起往上的各行。
pub fn enter<'a>(
    before: &str,
    after: &str,
    next: Option<&str>,
    above: impl Iterator<Item = &'a str>,
) -> Edit {
    let mut above = above.peekable();
    let prev = above.peek().copied();
    let p = parse(before);
    let empty = p.rest.trim().is_empty() && after.trim().is_empty();
    match &p.marker {
        // 空的嵌套项：退到上一层，记号延续上一层的编号。
        Some(m) if empty && !p.indent.is_empty() => {
            let parent = above.take(LOOKBACK).map(parse).find(|q| {
                q.marker.is_some()
                    && depth(q.quote) == depth(p.quote)
                    && q.indent.len() < p.indent.len()
            });
            let text = match parent {
                Some(q) => format!(
                    "{}{}{}",
                    p.quote,
                    q.indent,
                    q.marker.as_ref().map_or_else(|| m.next(), Marker::next)
                ),
                None => format!("{}{}", p.quote, m.next()),
            };
            Edit {
                before: before.len(),
                after: after.len(),
                text,
            }
        }
        // 空的项：结束列表，另起一段。
        Some(_) if empty => Edit {
            before: before.len(),
            after: after.len(),
            text: format!("{}\n{}", p.quote.trim_end(), p.quote),
        },
        Some(m) => Edit::insert(format!("\n{}{}{}", p.quote, p.indent, m.next())),
        // 空的引用段落：退出一层引用。
        // 上一行是回车留下的分隔行（只有 `>`）时一并去掉，不留空的引用行。
        None if !p.quote.is_empty() && empty => {
            let outer = outer(p.quote);
            let inner = if outer.is_empty() {
                String::new()
            } else {
                format!("{outer} ")
            };
            let gap = prev
                .filter(|l| l.trim_end() == p.quote.trim_end())
                .map_or(0, |l| l.len() + 1);
            Edit {
                before: before.len() + gap,
                after: after.len(),
                text: format!("{outer}\n{inner}"),
            }
        }
        // 引用里回车：引用中另起一段，下一行带上 `> `，中间用只有 `>` 的一行分开；空的引用行
        // 再回车退出。⇧ 回车才是段内换行。
        None if !p.quote.is_empty() => {
            Edit::insert(format!("\n{}\n{}", p.quote.trim_end(), p.quote))
        }
        // 空行上：只多一行。
        None if empty => Edit::insert("\n".to_owned()),
        // 列表项的续行里回车：和在项的首行里一样，后面的字成为新的一项。
        None if p.rest.starts_with([' ', '\t']) && !before.trim().is_empty() => {
            let ind = p.rest.len() - p.rest.trim_start().len();
            let parent = above.take(LOOKBACK).map(parse).find(|q| {
                q.marker.is_some() && depth(q.quote) == depth(p.quote) && q.indent.len() < ind
            });
            match parent.and_then(|q| q.marker.as_ref().map(|m| format!("\n{}{}{}", p.quote, q.indent, m.next()))) {
                Some(text) => Edit::insert(text),
                None => Edit { before: 0, after: usize::from(after.is_empty() && next.is_some()), text: "\n\n".to_owned() },
            }
        }
        // 光标在一行文字的开头（标题在 `#` 之后）：上方多一行空行，这一行原样下移，光标随之
        // 下移；位于段落的续行开头时把段落分成两段。
        None if before.is_empty() => Edit::insert("\n".to_owned()),
        None if heading_marker(before) => Edit {
            before: before.len(),
            after: 0,
            text: format!("\n{before}"),
        },
        // 段落、标题：另起一段。光标在行尾、其后还有一行时，把这一行末尾的换行也替换掉：下一行
        // 属于同一段时成为新的一段，光标落在它的开头；下一行是空行时光标所在的新空行之后不多出
        // 一个空行。
        None => {
            let joined = after.is_empty() && next.is_some();
            Edit {
                before: 0,
                after: usize::from(joined),
                text: "\n\n".to_owned(),
            }
        }
    }
}

mod lists;
mod keys;
pub use lists::*;
pub use keys::*;

#[cfg(test)]
mod tests;
