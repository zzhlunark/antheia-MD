use super::*;

/// 返回在行首的块标记简写之后输入空格时要做的修改；不是简写时返回 `None`，按普通输入处理。
///
/// 简写有任务框（见 [`task`]），以及中文输入法输入的全角记号：`》` 换成引用的 `>`，`1。`、
/// `1．`、`1）` 换成有序列表项的 `1.`、`1)`。换成的标记之后带一个空格。
pub fn shorthand(before: &str, after: &str) -> Option<Edit> {
    if let Some(edit) = task(before, after) {
        return Some(edit);
    }
    let p = parse(before);
    if p.marker.is_some() {
        return None;
    }
    let body = p.rest.trim_start_matches([' ', '\t']);
    let text = if !body.is_empty() && body.chars().all(|c| c == '》') {
        format!("{} ", ">".repeat(body.chars().count()))
    } else {
        let digits = body.bytes().take_while(u8::is_ascii_digit).count();
        let delim = match &body[digits..] {
            "。" | "．" => '.',
            "）" => ')',
            _ => return None,
        };
        if digits == 0 || digits > 9 {
            return None;
        }
        format!("{}{delim} ", &body[..digits])
    };
    Some(Edit {
        before: body.len(),
        after: 0,
        text,
    })
}

/// 返回在光标紧跟块标记（光标前只有标记）时按删除键要做的修改；否则返回 `None`，按普通删除
/// 处理。
///
/// `before` 是光标所在行从行首到光标的文字。任务框移除 `[ ]`；列表记号替换为等宽的空格，该项
/// 成为上一项中的另一段（第一项则成为段落）；引用移除最内层的 `>`；标题的 `#` 全部移除。预览中
/// 不显示标记原文，按普通删除会删掉记号后的空格，使 `- 甲` 变为 `-甲`，列表变成段落。
pub fn backspace(before: &str) -> Option<Edit> {
    let p = parse(before);
    let replace = |len: usize, text: String| Edit {
        before: len,
        after: 0,
        text,
    };
    // 标题：行首最多 3 个空格，1 到 6 个 `#`，再是空格。
    let body = p.rest.trim_start_matches(' ');
    let level = body.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&level)
        && p.rest.len() - body.len() <= 3
        && body[level..].starts_with(' ')
        && body[level..].trim().is_empty()
    {
        return Some(replace(p.rest.len(), String::new()));
    }
    if !p.rest.is_empty() {
        return None;
    }
    match &p.marker {
        Some(m) if m.task => {
            let bullet = p.quote.len() + p.indent.len() + m.bullet.len() + m.gap.len();
            Some(replace(before.len() - bullet, String::new()))
        }
        Some(m) => {
            let width = m.bullet.len() + m.gap.len();
            Some(replace(width, " ".repeat(width)))
        }
        None if !p.quote.is_empty() => {
            let outer = outer(p.quote);
            let text = if outer.is_empty() {
                String::new()
            } else {
                format!("{outer} ")
            };
            Some(replace(p.quote.len(), text))
        }
        None => None,
    }
}

/// 返回列表项 `line` 上按 Tab（`outdent` 为假）或 ⇧Tab 时要替换的范围（字节偏移）和文字。
///
/// `above` 是从上一行起向上的各行。范围是缩进，文字是新的缩进；不是列表项时返回 `None`。无法
/// 调整（第一项没有上一项、已在最外层）时替换为原文。只移动该行，子项和续行不随之移动。
/// 有序列表项的范围另含序号，按移动后所在的一层重新编排：成为子项时接在同一层的上一项之后，
/// 没有上一项时从 1 开始；退出一层时接在上一层的那一项之后。
pub fn shift<'a>(
    line: &str,
    above: impl Iterator<Item = &'a str>,
    outdent: bool,
) -> Option<(std::ops::Range<usize>, String)> {
    let p = parse(line);
    let marker = p.marker.as_ref()?;
    let items: Vec<Prefix<'_>> = above
        .take(LOOKBACK)
        .map(parse)
        .filter(|q| q.marker.is_some() && depth(q.quote) == depth(p.quote))
        .collect();
    let (indent, number) = if outdent {
        // 上一层：向上找到的第一个缩进更少的项，移动后接在它之后。
        match items.iter().find(|q| q.indent.len() < p.indent.len()) {
            Some(q) => (
                q.indent.to_owned(),
                q.marker.as_ref().and_then(Marker::number).map(|n| n + 1),
            ),
            None => (String::new(), None),
        }
    } else {
        // 子项的缩进与上一项的内容对齐：`1. ` 之下缩进 3 个空格，`- ` 之下缩进 2 个空格。
        match items.iter().find(|q| q.indent.len() <= p.indent.len()) {
            Some(q) if q.indent.len() == p.indent.len() => {
                let m = q.marker.as_ref()?;
                let indent = format!("{}{}", q.indent, " ".repeat(m.bullet.len() + m.gap.len()));
                // 新的一层里已有的上一项：在上一层的那一项之下、缩进相同的项。
                let sibling = items
                    .iter()
                    .take_while(|r| r.indent.len() >= indent.len())
                    .find(|r| r.indent.len() == indent.len());
                let number = sibling
                    .and_then(|r| r.marker.as_ref())
                    .and_then(Marker::number)
                    .map_or(1, |n| n + 1);
                (indent, Some(number))
            }
            _ => (p.indent.to_owned(), None),
        }
    };
    let start = p.quote.len();
    let end = start + p.indent.len();
    match (marker.number(), number) {
        (Some(_), Some(n)) => {
            let digits = marker.bullet.len() - 1;
            Some((start..end + digits, format!("{indent}{n}")))
        }
        _ => Some((start..end, indent)),
    }
}

/// 返回在源代码中按回车要做的修改：列表项续一项，引用中下一行继续同一段引用；空的列表项、
/// 空的引用退出一层（同 [`enter`]）。不在列表项或引用中时返回 `None`，按普通方式换行。
pub fn source<'a>(
    before: &str,
    after: &str,
    next: Option<&str>,
    above: impl Iterator<Item = &'a str>,
) -> Option<Edit> {
    let p = parse(before);
    if p.marker.is_none() && p.quote.is_empty() {
        return None;
    }
    let empty = p.rest.trim().is_empty() && after.trim().is_empty();
    if p.marker.is_none() && !empty {
        return Some(Edit::insert(line_break(before)));
    }
    Some(enter(before, after, next, above))
}

/// 在空的引用段落上退出引用时，上一行 `prev` 是否为同一层的空引用行（回车另起一段时留下的
/// 分隔），应一并去掉；去掉后引用的末尾不多出一个空行。
pub fn quote_gap(before: &str, after: &str, prev: Option<&str>) -> bool {
    let p = parse(before);
    let empty = p.rest.trim().is_empty() && after.trim().is_empty();
    if p.marker.is_some() || p.quote.is_empty() || !empty {
        return false;
    }
    prev.is_some_and(|line| {
        let q = parse(line);
        q.marker.is_none() && q.rest.trim().is_empty() && depth(q.quote) == depth(p.quote)
    })
}

/// 依次读完 `lines`（从文档开头起）之后，是否位于围栏代码块（```` ``` ````、`~~~`）或公式块
/// （`$$`）之中。引用中的围栏同样计算。
pub fn inside_fence<'a>(lines: impl Iterator<Item = &'a str>) -> bool {
    // 打开的围栏：符号和长度；公式块的符号记为 `$`。
    let mut open: Option<(u8, usize)> = None;
    for line in lines {
        let p = parse(line);
        let body = p.rest.trim_start_matches(' ');
        if p.rest.len() - body.len() > 3 {
            continue;
        }
        let Some(&first) = body.as_bytes().first() else {
            continue;
        };
        let run = body.bytes().take_while(|&b| b == first).count();
        match open {
            Some((b'$', _)) if body.trim_end() == "$$" => open = None,
            Some((c, n)) if c == first && run >= n && body[run..].trim().is_empty() => open = None,
            Some(_) => {}
            None if matches!(first, b'`' | b'~') && run >= 3 => open = Some((first, run)),
            None if body.trim_end() == "$$" => open = Some((b'$', 2)),
            None => {}
        }
    }
    open.is_some()
}

/// 返回 ⇧ 回车要插入的文字：段内换行。
///
/// 位于列表项或引用中时，下一行继续同一项或同一段引用，行首带引用的 `>` 和与内容对齐的缩进。
pub fn line_break(before: &str) -> String {
    let p = parse(before);
    let indent = match &p.marker {
        Some(m) => format!("{}{}", p.indent, " ".repeat(m.width())),
        None => String::new(),
    };
    format!("\n{}{indent}", p.quote)
}

/// 返回在开围栏（```` ```rust ````、`~~~`、`$$`）末尾按回车时要插入到光标前后的文字。
///
/// 插入后光标位于两行围栏之间的空行。不是围栏、光标后还有文字、下方已有闭围栏时返回 `None`。
/// `below` 是下方的各行：代码块下方第一个围栏行只含反引号或波浪号时为闭围栏，带语言标识时是
/// 下一个代码块的开头，当前代码块未闭合。公式在下一个空行之前出现 `$$` 即为已闭合。
pub fn fence<'a>(
    before: &str,
    after: &str,
    below: impl Iterator<Item = &'a str>,
) -> Option<(String, String)> {
    if !after.trim().is_empty() {
        return None;
    }
    let p = parse(before);
    let body = p.rest.trim_start_matches(' ');
    if p.rest.len() - body.len() > 3 {
        return None;
    }
    let body = body.trim_end();
    let strip = |line: &'a str| line.trim_start_matches([' ', '\t', '>']);
    let fence = if body == "$$" {
        let closed = below
            .take_while(|l| !l.trim().is_empty())
            .any(|l| l.trim_end().ends_with("$$"));
        (!closed).then(|| "$$".to_owned())?
    } else {
        let c = body.chars().next().filter(|c| matches!(c, '`' | '~'))?;
        let n = body.chars().take_while(|&x| x == c).count();
        if n < 3 || (c == '`' && body[n..].contains('`')) {
            return None;
        }
        let next = below
            .map(strip)
            .find(|l| l.starts_with(&c.to_string().repeat(3)));
        let closed = next.is_some_and(|l| {
            let l = l.trim_end();
            l.chars().all(|x| x == c) && l.len() >= n
        });
        (!closed).then(|| c.to_string().repeat(n))?
    };
    let prefix = &line_break(before)[1..];
    Some((format!("\n{prefix}"), format!("\n{prefix}{fence}")))
}

