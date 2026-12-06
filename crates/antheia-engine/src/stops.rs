//! 落点：可编辑视图里光标能停的位置。
//!
//! 列表序号、任务框、引用的 `>`、续行的缩进是块的外框，显示成编号、竖条、空白，原文不露出来，
//! 光标也不该进去；列表、引用中间的空行同样不是一行能打字的地方。光标不论怎么来的（方向键、
//! 点击、编辑后的选区、撤销），最后都落到最近的落点上。段落里的 `**` 这类标记不算外框，照常
//! 可以停（光标靠近时露出原文）。代码块、公式、表格、HTML 块按原文编辑，处处可停。

use antheia_md::Block;
use antheia_text::Selection;

use crate::Engine;

/// 一行开头的外框（引用标记、列表记号、任务框、缩进）有多少字节。
pub(crate) fn frame_len(line: &str) -> usize {
    let mut at = 0;
    let bytes = line.as_bytes();
    let skip_space = |at: &mut usize| {
        while matches!(bytes.get(*at), Some(b' ' | b'\t')) {
            *at += 1;
        }
    };
    loop {
        skip_space(&mut at);
        if bytes.get(at) == Some(&b'>') {
            at += 1;
            if bytes.get(at) == Some(&b' ') {
                at += 1;
            }
            continue;
        }
        break;
    }
    // 同一行可以有几层记号（`3. - 甲` 是项里套着的列表）。
    while crate::joins::list_item(&line[at..]) {
        let rest = &line[at..];
        let body = rest.trim_start_matches([' ', '\t']);
        at += rest.len() - body.len();
        at += body.bytes().take_while(|b| b.is_ascii_digit() || matches!(b, b'-' | b'*' | b'+' | b'.' | b')')).count();
        skip_space(&mut at);
        let tail = &line[at..];
        if let Some(t) = ["[ ]", "[x]", "[X]"].iter().find(|t| tail.starts_with(**t))
            && matches!(tail.as_bytes().get(t.len()), Some(b' ' | b'\t') | None)
        {
            at += t.len();
            skip_space(&mut at);
            break;
        }
    }
    at
}

impl Engine {
    /// Home / End：当前显示行的头尾。正文里行头不早于块前缀（列表记号、`>`、`# `）之后。
    pub(crate) fn line_edge(&self, at: usize, forward: bool) -> usize {
        let b = self.buffer();
        let line = b.line_range(b.line_of(at));
        let shown = self.laid().and_then(|l| {
            let (_, y, h) = l.point_of(at)?;
            l.hit(if forward { f32::MAX } else { f32::MIN }, y + h / 2.0)?.source
        });
        let mut edge = shown.filter(|s| line.contains(s) || *s == line.end).unwrap_or(if forward { line.end } else { line.start });
        if !forward && self.stops_apply() && self.live_leaf().is_none_or(|l| l.prose) {
            let text = b.slice(line.clone()).into_owned();
            let frame = frame_len(&text);
            let rest = &text[frame..];
            let hashes = rest.bytes().take_while(|&c| c == b'#').count();
            let heading = if (1..=6).contains(&hashes) && rest.as_bytes().get(hashes) == Some(&b' ') { hashes + 1 } else { 0 };
            edge = edge.max(line.start + frame + heading);
        }
        edge
    }

    fn stops_apply(&self) -> bool {
        self.live && !self.source
    }

    /// `at` 是不是落点。
    pub(crate) fn is_stop(&self, at: usize) -> bool {
        if !self.stops_apply() || self.phantom == Some(at) {
            return true;
        }
        let b = self.buffer();
        if at == 0 && b.len() == 0 || at > b.len() {
            return true;
        }
        let parsed = self.parsed();
        // 按原文编辑的块（代码、公式、表格、HTML）：处处可停。
        let k = parsed.leaves.partition_point(|l| l.range.start <= at);
        if let Some(l) = k.checked_sub(1).map(|k| &parsed.leaves[k])
            && !l.prose
            && (at < l.range.end || at == l.range.end && !b.slice(l.range.clone()).ends_with('\n'))
        {
            // 表格只能停在格子里，不停在 `|`、分隔行上。
            return !l.table || antheia_md::cell_caret::cell_at(&b.slice(l.range.clone()), at - l.range.start).is_some();
        }
        let line = b.line_range(b.line_of(at));
        let text = b.slice(line.clone());
        if text.trim().is_empty() {
            // 空行：顶层的空行是一个空段落，列表、引用里的空行不是。
            // 列表、引用的范围会带上末尾的空行，那些空行已在块外：后面还有这个块的字才算在里面。
            let inside = parsed.ranges.iter().zip(&parsed.blocks).any(|(r, blk)| {
                matches!(blk, Block::List(..) | Block::Quote(..))
                    && r.start < line.start
                    && line.end < r.end
                    && !b.slice(line.end..r.end.min(b.len())).trim().is_empty()
            });
            return !inside;
        }
        at >= line.start + frame_len(&text)
    }

    /// 离 `at` 最近的落点：`forward` 为 `Some` 时按那个方向找，`None` 时先往后（内容起点）。
    pub(crate) fn to_stop(&self, at: usize, forward: Option<bool>) -> usize {
        if self.is_stop(at) {
            return at;
        }
        let b = self.buffer();
        let k = self.parsed().leaves.partition_point(|l| l.range.start <= at);
        if let Some(l) = k.checked_sub(1).map(|k| &self.parsed().leaves[k]).filter(|l| l.table && at < l.range.end) {
            use antheia_md::cell_caret::{Move, step};
            let text = b.slice(l.range.clone()).into_owned();
            if let Move::To(p) = step(&text, at - l.range.start, forward != Some(false)) {
                return l.range.start + p;
            }
        }
        let fwd = |mut p: usize| {
            for _ in 0..4096 {
                if self.is_stop(p) {
                    return Some(p);
                }
                let line = b.line_range(b.line_of(p));
                let text = b.slice(line.clone());
                let start = line.start + frame_len(&text);
                p = if p < start && !text.trim().is_empty() {
                    start
                } else if line.end < b.len() {
                    line.end + 1
                } else {
                    return None;
                };
            }
            None
        };
        let back = |mut p: usize| {
            for _ in 0..4096 {
                if self.is_stop(p) {
                    return Some(p);
                }
                let line = b.line_range(b.line_of(p));
                if line.start == 0 {
                    return None;
                }
                p = line.start - 1;
            }
            None
        };
        let found = match forward {
            Some(false) => back(at).or_else(|| fwd(at)),
            _ => fwd(at).or_else(|| back(at)),
        };
        found.unwrap_or(at)
    }

    /// 把选区两端都挪到落点上；`forward` 是光标移动的方向。
    pub(crate) fn settle_selection(&mut self, forward: Option<bool>) {
        let sel = self.buffer().selection();
        let head = self.to_stop(sel.head, forward);
        let anchor = if sel.is_empty() { head } else { self.to_stop(sel.anchor, forward) };
        if head != sel.head || anchor != sel.anchor {
            self.buffer_mut().set_selection(Selection::new(anchor, head));
        }
    }
}
