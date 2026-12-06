//! 按显示出来的样子切换粗体、斜体、删除线，像文字处理软件那样：选中的字全是粗体就去掉，
//! 否则整段加上（与选区相交的已有粗体并进来）。
//!
//! 每一步改完都用本编辑器的解析校验：看得见的字一个不变，只有这一种样式按预期变了。
//! 原有的 `<strong>`、`<b>` 等标签当作同样的格式来认，去掉或改写时一律换成 Markdown 标记。

use std::ops::Range;

use super::Toggle;
use crate::{Block, Inline, Style};

/// 一个看得见的字：在原文（这一行）里的范围和样式。
#[derive(Debug, Clone, PartialEq)]
struct Glyph {
    ch: char,
    src: Range<usize>,
    flags: u16,
}

fn flag_of(mark: &str) -> Option<u16> {
    match mark {
        "**" => Some(Style::STRONG),
        "*" => Some(Style::EMPHASIS),
        "~~" => Some(Style::STRIKE),
        _ => None,
    }
}

/// 一种格式在原文里可能的写法：（开，闭）。
fn tokens(flag: u16) -> &'static [(&'static str, &'static str)] {
    match flag {
        Style::STRONG => &[("**", "**"), ("__", "__"), ("<strong>", "</strong>"), ("<b>", "</b>"), ("<STRONG>", "</STRONG>"), ("<B>", "</B>")],
        Style::EMPHASIS => &[("*", "*"), ("_", "_"), ("<em>", "</em>"), ("<i>", "</i>"), ("<EM>", "</EM>"), ("<I>", "</I>")],
        _ => &[("~~", "~~"), ("~", "~"), ("<del>", "</del>"), ("<s>", "</s>"), ("<DEL>", "</DEL>"), ("<S>", "</S>")],
    }
}

fn inlines<'a>(blocks: &'a [Block], out: &mut Vec<&'a Inline>) {
    for b in blocks {
        match b {
            Block::Paragraph(i) | Block::Heading(_, i) => out.push(i),
            Block::Quote(_, bs) | Block::Footnote(_, bs) => inlines(bs, out),
            Block::Details { summary, blocks, .. } => {
                out.push(summary);
                inlines(blocks, out);
            }
            Block::List(_, items) => items.iter().for_each(|it| inlines(&it.blocks, out)),
            Block::Table(_, rows, _) => out.extend(rows.iter().flatten()),
            _ => {}
        }
    }
}

/// 这一行里看得见的字（按原文先后）。
fn glyphs(line: &str) -> Vec<Glyph> {
    let md = crate::parse(line);
    let mut all = Vec::new();
    inlines(&md.blocks, &mut all);
    let mut out = Vec::new();
    for inline in all {
        let mut run = 0;
        for (t, ch) in inline.text.char_indices() {
            while run + 1 < inline.runs.len() && inline.runs[run].end <= t {
                run += 1;
            }
            let flags = inline.runs.get(run).map_or(0, |r| r.style.flags);
            let Some(s) = inline.map.char_source(t) else { continue };
            let s = inline.source + s;
            if line.get(s..s + ch.len_utf8()) == Some(ch.encode_utf8(&mut [0; 4])) {
                out.push(Glyph { ch, src: s..s + ch.len_utf8(), flags });
            }
        }
    }
    out.sort_by_key(|g| g.src.start);
    out
}

/// 选区盖住的字的序号。
fn covered(gs: &[Glyph], sel: &Range<usize>) -> Range<usize> {
    let a = gs.partition_point(|g| g.src.end <= sel.start);
    let b = gs.partition_point(|g| g.src.start < sel.end);
    a..b.max(a)
}

/// 改动后的行是否和预期一致：字不变，`flag` 按 `want` 分布，其它样式不动。
fn check(line: &str, before: &[Glyph], flag: u16, want: &[bool]) -> Option<Vec<Glyph>> {
    let after = glyphs(line);
    let ok = after.len() == before.len()
        && after.iter().zip(before).zip(want).all(|((a, b), &w)| {
            a.ch == b.ch && (a.flags & !flag) == (b.flags & !flag) && (a.flags & flag != 0) == w
        });
    ok.then_some(after)
}

/// 一段连续同样式的字（序号范围）。
fn runs(on: &[bool]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for (i, &v) in on.iter().enumerate() {
        if !v {
            continue;
        }
        match out.last_mut() {
            Some(r) if r.end == i => r.end = i + 1,
            _ => out.push(i..i + 1),
        }
    }
    out
}

/// 去掉第 `run` 段字外面那一对标记（在它前后的空隙里找，校验通过的第一种）。
fn strip(line: &str, gs: &[Glyph], flag: u16, run: Range<usize>) -> Option<(String, Vec<Glyph>)> {
    let lo = if run.start == 0 { 0 } else { gs[run.start - 1].src.end };
    let hi = gs.get(run.end).map_or(line.len(), |g| g.src.start);
    let (open_gap, close_gap) = (lo..gs[run.start].src.start, gs[run.end - 1].src.end..hi);
    let mut want: Vec<bool> = gs.iter().map(|g| g.flags & flag != 0).collect();
    want[run.clone()].iter_mut().for_each(|w| *w = false);
    for &(o, c) in tokens(flag) {
        for a in find_all(line, open_gap.clone(), o) {
            for b in find_all(line, close_gap.clone(), c) {
                let mut s = String::with_capacity(line.len());
                s.push_str(&line[..a]);
                s.push_str(&line[a + o.len()..b]);
                s.push_str(&line[b + c.len()..]);
                if let Some(after) = check(&s, gs, flag, &want) {
                    return Some((s, after));
                }
            }
        }
    }
    None
}

/// 给第 `run` 段字加上 `mark`（在前后空隙里挑校验通过的位置，先试紧贴文字的）。
fn wrap(line: &str, gs: &[Glyph], flag: u16, mark: &str, run: Range<usize>, want: &[bool]) -> Option<(String, Vec<Glyph>)> {
    let lo = if run.start == 0 { 0 } else { gs[run.start - 1].src.end };
    let hi = gs.get(run.end).map_or(line.len(), |g| g.src.start);
    let opens: Vec<usize> = boundaries(line, lo..gs[run.start].src.start).rev().collect();
    let closes: Vec<usize> = boundaries(line, gs[run.end - 1].src.end..hi).collect();
    for &a in &opens {
        for &b in &closes {
            let s = format!("{}{mark}{}{mark}{}", &line[..a], &line[a..b], &line[b..]);
            if let Some(after) = check(&s, gs, flag, want) {
                return Some((s, after));
            }
        }
    }
    None
}

/// 空隙里（含两端）能插入的位置。
fn boundaries(line: &str, r: Range<usize>) -> impl DoubleEndedIterator<Item = usize> + '_ {
    (r.start..=r.end).filter(move |&i| line.is_char_boundary(i))
}

fn find_all(line: &str, r: Range<usize>, tok: &str) -> Vec<usize> {
    let slice = &line[r.clone()];
    slice.match_indices(tok).map(|(i, _)| r.start + i).collect()
}

/// 按显示切换；不认识的标记、找不到字、或校验不过时返回 `None`（交给按原文的切换）。
pub(super) fn toggle(line: &str, sel: Range<usize>, mark: &str) -> Option<Toggle> {
    let flag = flag_of(mark)?;
    let gs = glyphs(line);
    let on: Vec<bool> = gs.iter().map(|g| g.flags & flag != 0).collect();
    let cov = covered(&gs, &sel);
    let mut want = on.clone();
    let target = if cov.is_empty() {
        // 光标在一段粗体中间：去掉这一段（两端的位置交给按原文的切换）。
        let i = gs.partition_point(|g| g.src.end <= sel.start);
        let inside = i > 0 && i < gs.len() && on[i - 1] && on[i] && gs[i - 1].src.end == sel.start && gs[i].src.start == sel.start;
        if !inside {
            return None;
        }
        let r = runs(&on).into_iter().find(|r| r.contains(&i))?;
        want[r.clone()].iter_mut().for_each(|w| *w = false);
        r
    } else {
        let all = gs[cov.clone()].iter().zip(&on[cov.clone()]).all(|(g, &f)| f || g.ch.is_whitespace());
        if all {
            want[cov.clone()].iter_mut().for_each(|w| *w = false);
        } else {
            // 两端的空白留在标记外面。
            let a = (cov.start..cov.end).find(|&i| !gs[i].ch.is_whitespace())?;
            let b = (cov.start..cov.end).rev().find(|&i| !gs[i].ch.is_whitespace())? + 1;
            want[a..b].iter_mut().for_each(|w| *w = true);
        }
        cov.clone()
    };
    // 与目标相交的已有各段整段去掉，再按预期重新加。
    let touched: Vec<Range<usize>> = runs(&on)
        .into_iter()
        .filter(|r| r.start <= target.end && target.start <= r.end)
        .collect();
    let (mut text, mut cur) = (line.to_owned(), gs.clone());
    for r in touched.iter().rev() {
        (text, cur) = strip(&text, &cur, flag, r.clone())?;
    }
    let lo = touched.iter().map(|r| r.start).chain([target.start]).min().unwrap_or(0);
    let hi = touched.iter().map(|r| r.end).chain([target.end]).max().unwrap_or(0);
    let mut state: Vec<bool> = cur.iter().map(|g| g.flags & flag != 0).collect();
    for r in runs(&want).into_iter().filter(|r| r.start < hi && lo < r.end).rev() {
        state[r.clone()].iter_mut().for_each(|w| *w = true);
        (text, cur) = wrap(&text, &cur, flag, mark, r, &state)?;
    }
    // 选区仍盖住原来那些字；光标留在原来那个字前面。
    let select = if cov.is_empty() {
        let i = gs.partition_point(|g| g.src.end <= sel.start);
        let at = cur.get(i).map_or(text.len(), |g| g.src.start);
        at..at
    } else {
        let a = (cov.start..cov.end).find(|&i| !gs[i].ch.is_whitespace()).unwrap_or(cov.start);
        let b = (cov.start..cov.end).rev().find(|&i| !gs[i].ch.is_whitespace()).map_or(cov.end, |i| i + 1);
        cur[a].src.start..cur[b - 1].src.end
    };
    let p = line.bytes().zip(text.bytes()).take_while(|(x, y)| x == y).count();
    let p = (0..=p).rev().find(|&i| line.is_char_boundary(i) && text.is_char_boundary(i)).unwrap_or(0);
    let max_s = line.len().min(text.len()) - p;
    let s = line.bytes().rev().zip(text.bytes().rev()).take(max_s).take_while(|(x, y)| x == y).count();
    let s = (0..=s).rev().find(|&i| line.is_char_boundary(line.len() - i) && text.is_char_boundary(text.len() - i)).unwrap_or(0);
    Some(Toggle { range: p..line.len() - s, text: text[p..text.len() - s].to_owned(), select })
}

/// 选区里看得见的字是否全有 `mark` 这种格式。
pub(super) fn active(line: &str, sel: Range<usize>, mark: &str) -> Option<bool> {
    let flag = flag_of(mark)?;
    let gs = glyphs(line);
    let cov = covered(&gs, &sel);
    let mut any = false;
    for g in &gs[cov] {
        if g.ch.is_whitespace() {
            continue;
        }
        any = true;
        if g.flags & flag == 0 {
            return Some(false);
        }
    }
    Some(any)
}

