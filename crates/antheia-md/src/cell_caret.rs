//! 表格里的光标落点。表格一直以渲染的样子显示，光标只该停在格子里的文字上：
//! `|`、对齐用的空格和表头下面那一行都不是落点，方向键从一格的末尾直接走到下一格的开头。

use std::ops::Range;

use crate::cells::{cells, is_delimiter};

/// 表格原文 `text` 中所有格子的内容范围，按行、列的顺序。空格子是一个位置。
pub fn stops(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    for line in text.split('\n') {
        if !is_delimiter(line) && !line.trim().is_empty() {
            out.extend(cells(line).into_iter().map(|c| start + c.content.start..start + c.content.end));
        }
        start += line.len() + 1;
    }
    out
}

/// 横向走一步的去处。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    /// 表格里的位置（相对 `text`）。
    To(usize),
    /// 走出表格的开头。
    Before,
    /// 走出表格的末尾。
    After,
}

/// 光标在 `caret` 处向前（`forward`）或向后走一个字符。
pub fn step(text: &str, caret: usize, forward: bool) -> Move {
    let stops = stops(text);
    let here = stops.iter().position(|s| s.start <= caret && caret <= s.end);
    let Some(i) = here else {
        // 光标在 `|` 或空白里：先落到最近的格子。
        return if forward {
            stops.iter().find(|s| s.start >= caret).map_or(Move::After, |s| Move::To(s.start))
        } else {
            stops.iter().rev().find(|s| s.end <= caret).map_or(Move::Before, |s| Move::To(s.end))
        };
    };
    let s = &stops[i];
    if forward {
        if caret < s.end {
            let next = text[caret..].chars().next().map_or(caret, |c| caret + c.len_utf8());
            Move::To(next.min(s.end))
        } else {
            stops.get(i + 1).map_or(Move::After, |n| Move::To(n.start))
        }
    } else if caret > s.start {
        let prev = text[..caret].chars().next_back().map_or(caret, |c| caret - c.len_utf8());
        Move::To(prev.max(s.start))
    } else {
        i.checked_sub(1).map_or(Move::Before, |p| Move::To(stops[p].end))
    }
}

/// `caret` 所在格子的内容范围（Home / End、双击、退格的边界）。
pub fn cell_at(text: &str, caret: usize) -> Option<Range<usize>> {
    stops(text).into_iter().find(|s| s.start <= caret && caret <= s.end)
}
