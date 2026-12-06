//! 中文里常见的 `**粗体：**说明`：收尾的 `**` 前面是标点、后面紧跟文字，按 CommonMark 不算
//! 闭合，整段原样显示。这里把这种成对留下来的 `**` 补成粗体。

use super::{Inline, Run, Style};

fn is_punct(c: char) -> bool {
    c.is_ascii_punctuation() || (!c.is_alphanumeric() && !c.is_whitespace())
}

/// `source` 是整篇原文，用来排除写成 `\*\*` 的星号。
pub(super) fn strong(inline: &mut Inline, source: &str) {
    if !inline.text.contains("**") {
        return;
    }
    let escaped = |at: usize| {
        inline.map.source(at).is_some_and(|s| s > 0 && source.as_bytes().get(s - 1) == Some(&b'\\'))
            || inline.map.source(at).is_none_or(|s| source.as_bytes().get(s) != Some(&b'*'))
    };
    // 找成对的 `**`：同一段普通文字里，中间不空，且至少有一侧贴着标点（正是解析器放弃的情形）。
    let mut pairs = Vec::new();
    for (range, style) in inline.runs() {
        if style.has(Style::CODE) || style.has(Style::MATH) || style.has(Style::STRONG) {
            continue;
        }
        let piece = &inline.text[range.clone()];
        let marks: Vec<usize> = piece
            .match_indices("**")
            .map(|(i, _)| range.start + i)
            .filter(|&i| !escaped(i))
            .collect();
        let mut k = 0;
        while k + 1 < marks.len() {
            let (a, b) = (marks[k], marks[k + 1]);
            let inner = &inline.text[a + 2..b];
            let first = inner.chars().next();
            let last = inner.chars().next_back();
            let ok = b >= a + 3
                && !inner.starts_with(char::is_whitespace)
                && !inner.ends_with(char::is_whitespace)
                && (first.is_some_and(is_punct) || last.is_some_and(is_punct));
            if ok {
                pairs.push((a, b));
                k += 2;
            } else {
                k += 1;
            }
        }
    }
    if pairs.is_empty() {
        return;
    }
    let old = std::mem::take(&mut inline.text);
    let old_runs = std::mem::take(&mut inline.runs);
    let mut runs: Vec<Run> = Vec::new();
    let mut push = |text: &mut String, piece: &str, style: Style| {
        if piece.is_empty() {
            return;
        }
        text.push_str(piece);
        match runs.last_mut() {
            Some(r) if r.style == style => r.end = text.len(),
            _ => runs.push(Run { end: text.len(), style }),
        }
    };
    let mut from = 0;
    for run in &old_runs {
        let mut at = from;
        while at < run.end {
            let pair = pairs.iter().find(|&&(a, b)| (a..b + 2).contains(&at));
            let (end, style, skip) = match pair {
                Some(&(a, _)) if at == a => (a + 2, run.style, true),
                Some(&(_, b)) if at == b => (b + 2, run.style, true),
                Some(&(_, b)) => (b.min(run.end), Style { flags: run.style.flags | Style::STRONG, ..run.style }, false),
                None => {
                    let next = pairs.iter().map(|&(a, _)| a).filter(|&a| a > at).min().unwrap_or(usize::MAX);
                    (next.min(run.end), run.style, false)
                }
            };
            if !skip {
                push(&mut inline.text, &old[at..end], style);
            }
            at = end;
        }
        from = run.end;
    }
    inline.runs = runs.into();
    for &(a, b) in pairs.iter().rev() {
        inline.map.replace(b..b + 2, 0);
        inline.map.replace(a..a + 2, 0);
    }
}

/// 原文 `plain` 里会被 [`strong`] 补成粗体的 `**…**`（含两侧标记）。`skip` 排除代码、已有元素里的位置。
pub(super) fn spans(plain: &str, skip: impl Fn(usize) -> bool) -> Vec<std::ops::Range<usize>> {
    let marks: Vec<usize> = plain
        .match_indices("**")
        .map(|(i, _)| i)
        .filter(|&i| !skip(i) && !(i > 0 && plain.as_bytes()[i - 1] == b'\\'))
        .collect();
    let mut out = Vec::new();
    let mut k = 0;
    while k + 1 < marks.len() {
        let (a, b) = (marks[k], marks[k + 1]);
        let inner = &plain[a + 2..b];
        let ok = b >= a + 3
            && !inner.contains('\n')
            && !inner.starts_with(char::is_whitespace)
            && !inner.ends_with(char::is_whitespace)
            && (inner.chars().next().is_some_and(is_punct) || inner.chars().next_back().is_some_and(is_punct));
        if ok {
            out.push(a..b + 2);
            k += 2;
        } else {
            k += 1;
        }
    }
    out
}
