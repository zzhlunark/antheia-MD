//! 光标所在的叶子块：它按原文显示（露出标记），其余块按排版显示。
//!
//! 移植自 Winc `live_caret.rs` 的 `live_leaf`。引擎的解析总是同步的，没有解析之后的改动
//! （`Drift` 恒为 `NONE`），因此省掉了全部位置换算。

use std::ops::Range;

use antheia_md::Markdown;
use antheia_text::Buffer;

/// 光标所在的叶子块。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LiveLeaf {
    /// 所在顶层块的序号。
    pub block: usize,
    /// 顶层块的范围（字节）。
    pub range: Range<usize>,
    /// 叶子块的范围；光标在其后的空行上时延伸到光标所在行。
    pub leaf: Range<usize>,
    /// 叶子块不含其后空行时的终点。
    pub parsed_end: usize,
    /// 是否正文（段落、标题）。
    pub prose: bool,
    /// 是否表格。
    pub table: bool,
    /// 光标是否在段落、标题之后的空行上。
    pub blank: bool,
    /// 光标位置。
    pub at: usize,
    /// 光标在代码块、公式的首行或末两行时的行号（围栏行只在光标在其上时显示）。
    pub edge: Option<usize>,
}

/// 求光标 `caret` 所在的叶子块；文档为空或没有块时为 `None`。
pub(crate) fn live_leaf(parsed: &Markdown, buffer: &Buffer, caret: usize) -> Option<LiveLeaf> {
    let rope = buffer.rope();
    let len = rope.len_bytes();
    let caret = buffer.floor_boundary(caret);
    let i = parsed.leaves.partition_point(|l| l.range.start <= caret);
    let line = rope.byte_to_line(caret);
    let line_start = rope.line_to_byte(line);
    let line_end = rope
        .try_line_to_byte(line + 1)
        .map_or(len, |b| b.saturating_sub(1).max(caret))
        .min(len);
    // 空的列表项（这一行只有序号、`>`）：没有要露出的原文，整块照排好的样子显示。
    let here = buffer.slice(line_start..line_end);
    let frame = crate::stops::frame_len(&here);
    if frame > 0 && here[frame..].trim().is_empty() && !parsed.leaves.iter().any(|l| (line_start..=line_end).contains(&l.range.start)) {
        return None;
    }
    let block_of = |at: usize| {
        parsed.ranges.iter().rposition(|r| r.start <= at && at < r.end.max(r.start + 1))
    };
    // 叶子块的终点，含同一行末尾的空格。
    let tail = |p: &Range<usize>| {
        let open = p.end > p.start && p.end <= len && rope.byte(p.end - 1) != b'\n';
        let spaces = if p.end < len {
            rope.bytes_at(p.end).take_while(|b| matches!(b, b' ' | b'\t')).count()
        } else {
            0
        };
        // 以换行结尾的块（分隔线、代码块）：下一行的行首已经不是它了。
        if open { p.end + spaces } else { p.end.saturating_sub(1).max(p.start) }
    };
    let current = |r: &Range<usize>| r.start.min(len)..r.end.min(len).max(r.start.min(len));
    let prev = i.checked_sub(1).map(|k| &parsed.leaves[k]).map(|l| (l, current(&l.range)));
    let next = parsed.leaves.get(i).map(|l| (l, current(&l.range)));
    let (kind, found, leaf, gap) = match (prev, next) {
        (Some((l, p)), _) if caret <= tail(&p) => (l, p.clone(), p.start..tail(&p), false),
        // 光标在块的标记上（`>`、`[!NOTE]`、列表序号），尚未到第一个叶子块。
        (_, Some((l, n))) if block_of(n.start).is_some() && block_of(n.start) == block_of(caret) => {
            // 从这一行的内容起点算起，外框（序号、`>`）不进原文显示。
            (l, n.clone(), (line_start + frame).min(n.start)..n.end, false)
        }
        // 光标在叶子块之后的空行上：范围延伸到光标所在行。
        (Some((l, p)), _) => (l, p.clone(), p.start..line_end, true),
        (None, Some((l, n))) => (l, n.clone(), n, false),
        (None, None) => return None,
    };
    let prose = gap || kind.prose;
    let table = !gap && kind.table;
    let before = buffer.slice(line_start..caret.max(line_start));
    let blank = line_start > found.start && kind.prose && before.chars().all(char::is_whitespace);
    let block = block_of(found.start)?;
    let range = &parsed.ranges[block];
    let range = range.start.min(len)..range.end.min(len).max(leaf.end.min(len));
    let snap = |at: usize| buffer.floor_boundary(at);
    let leaf = snap(leaf.start)..snap(leaf.end).max(snap(leaf.start));
    let range = snap(range.start)..snap(range.end).max(snap(range.start));
    let last = rope.byte_to_line(leaf.end.min(len));
    let edge = (!prose && !table && (line <= rope.byte_to_line(leaf.start) || line + 1 >= last))
        .then_some(line);
    Some(LiveLeaf { block, range, leaf, parsed_end: found.end, prose, table, blank, at: caret, edge })
}
