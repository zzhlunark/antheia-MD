//! pandoc 的「简单表」「多行表」（以 `----` 分列，不写竖线）和「网格表」（`+---+` 画格子）。
//!
//! 解析前把这些表在原文里换成等长的空白（换行符保留），交给 pulldown 解析其余部分；解析后在
//! 相应位置插入表格块。位置、引用链接定义都不受影响。光标进入这类表格时显示原文。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;

use crate::{Align, Block, Inline, LeafRange, Markdown};

/// 一张识别出的表。
pub(crate) struct Table {
    /// 在原文中的字节范围（整行，不含最后的换行符）。
    pub range: Range<usize>,
    aligns: Vec<Align>,
    /// 各行各列：单元格文字在原文中的范围（可能跨多行：多行表）。
    rows: Vec<Vec<Vec<Range<usize>>>>,
}

/// 一行里的各段 `-`：起止列（字节）。至少两段、每段至少 2 个 `-` 才算分列线。
fn dash_groups(line: &str) -> Option<Vec<Range<usize>>> {
    let mut groups = Vec::new();
    let mut start = None;
    for (i, b) in line.bytes().enumerate() {
        match (b, start) {
            (b'-', None) => start = Some(i),
            (b'-', Some(_)) => {}
            (b' ', Some(s)) => {
                groups.push(s..i);
                start = None;
            }
            (b' ', None) => {}
            _ => return None,
        }
    }
    if let Some(s) = start {
        groups.push(s..line.len());
    }
    (groups.len() >= 2 && groups.iter().all(|g| g.len() >= 2)).then_some(groups)
}

/// 整行只有一段 `-`（多行表的上下边框）。
fn border(line: &str) -> bool {
    let t = line.trim();
    t.len() >= 3 && t.bytes().all(|b| b == b'-') && line.starts_with(' ') | line.starts_with('-')
}

/// 找出原文中的 pandoc 表格。围栏代码块里的不算。
pub(crate) fn find(text: &str) -> Vec<Table> {
    if !text.contains("--") {
        return Vec::new();
    }
    let mut lines: Vec<(usize, &str)> = Vec::new();
    let mut at = 0;
    for l in text.split('\n') {
        lines.push((at, l));
        at += l.len() + 1;
    }
    let mut out = Vec::new();
    let mut fence: Option<&str> = None;
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i].1;
        let t = l.trim_start();
        if let Some(f) = fence {
            if t.starts_with(f) {
                fence = None;
            }
            i += 1;
            continue;
        }
        if t.starts_with("```") || t.starts_with("~~~") {
            fence = Some(&t[..3]);
            i += 1;
            continue;
        }
        if let Some((tbl, next)) = grid(&lines, i) {
            out.push(tbl);
            i = next;
            continue;
        }
        // 多行表：边框 → 表头若干行 → 分列线 → 行（空行分隔）→ 边框。
        if border(l) && i + 2 < lines.len() {
            if let Some((tbl, next)) = multiline(&lines, i) {
                out.push(tbl);
                i = next;
                continue;
            }
        }
        // 简单表：表头一行 → 分列线 → 行，直到空行。
        if i >= 1
            && let Some(groups) = dash_groups(l)
            && !lines[i - 1].1.trim().is_empty()
            && (i < 2 || lines[i - 2].1.trim().is_empty())
        {
            let header = i - 1;
            let mut end = i + 1;
            while end < lines.len() && !lines[end].1.trim().is_empty() {
                end += 1;
            }
            if end > i + 1 {
                let mut rows = vec![cells(&lines[header..header + 1], &groups)];
                for r in i + 1..end {
                    rows.push(cells(&lines[r..r + 1], &groups));
                }
                let aligns = aligns(lines[header].1, &groups);
                let range = lines[header].0..lines[end - 1].0 + lines[end - 1].1.len();
                out.push(Table { range, aligns, rows });
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn multiline(lines: &[(usize, &str)], top: usize) -> Option<(Table, usize)> {
    // 分列线：边框之后第一条分列线；中间是表头。
    let sep = (top + 1..lines.len().min(top + 8)).find(|&k| dash_groups(lines[k].1).is_some())?;
    if lines[top + 1..sep].iter().any(|l| l.1.trim().is_empty()) || sep == top + 1 {
        return None;
    }
    let groups = dash_groups(lines[sep].1)?;
    let bottom = (sep + 1..lines.len()).find(|&k| border(lines[k].1))?;
    let mut rows = vec![cells(&lines[top + 1..sep], &groups)];
    let mut k = sep + 1;
    while k < bottom {
        if lines[k].1.trim().is_empty() {
            k += 1;
            continue;
        }
        let start = k;
        while k < bottom && !lines[k].1.trim().is_empty() {
            k += 1;
        }
        rows.push(cells(&lines[start..k], &groups));
    }
    let aligns = aligns(lines[top + 1].1, &groups);
    let range = lines[top].0..lines[bottom].0 + lines[bottom].1.len();
    Some((Table { range, aligns, rows }, bottom + 1))
}

/// 网格表的边线：`+` 开头结尾，中间只有 `-`、`=`、`:`、`+`。返回各个 `+` 的位置。
fn grid_rule(line: &str) -> Option<Vec<usize>> {
    let t = line.trim_end();
    if !t.starts_with('+') || !t.ends_with('+') || t.len() < 3 {
        return None;
    }
    if !t.bytes().all(|b| matches!(b, b'+' | b'-' | b'=' | b':')) {
        return None;
    }
    let plus: Vec<usize> = t.match_indices('+').map(|(i, _)| i).collect();
    (plus.len() >= 2).then_some(plus)
}

fn grid(lines: &[(usize, &str)], top: usize) -> Option<(Table, usize)> {
    let plus = grid_rule(lines[top].1)?;
    let cols = plus.len() - 1;
    let mut rows = Vec::new();
    let mut head = false;
    let mut aligns = vec![Align::None; cols];
    let mut k = top + 1;
    let mut pending: Vec<Vec<Range<usize>>> = vec![Vec::new(); cols];
    loop {
        let (at, l) = *lines.get(k)?;
        if grid_rule(l).is_some() {
            // 一行结束。表头分隔线用 `=`，对齐写在它（没有表头时写在顶边）上。
            if pending.iter().any(|c| !c.is_empty()) || !rows.is_empty() || l.contains('=') {
                rows.push(std::mem::take(&mut pending));
                pending = vec![Vec::new(); cols];
            }
            if l.contains('=') {
                head = true;
                aligns = grid_aligns(l, &plus);
            }
            k += 1;
            if k >= lines.len() || !lines[k].1.starts_with(['+', '|']) {
                break;
            }
            continue;
        }
        if !l.starts_with('|') {
            return None;
        }
        for c in 0..cols {
            let from = col_byte(l, plus[c] + 1);
            let to = col_byte(l, plus[c + 1]).max(from);
            let piece = &l[from..to];
            let body = piece.trim();
            if !body.is_empty() {
                let lead = piece.len() - piece.trim_start().len();
                pending[c].push(at + from + lead..at + from + lead + body.len());
            }
        }
        k += 1;
    }
    if !head {
        aligns = grid_aligns(lines[top].1, &plus);
    }
    rows.retain(|r| !r.is_empty());
    if rows.is_empty() {
        return None;
    }
    let last = k - 1;
    let range = lines[top].0..lines[last].0 + lines[last].1.len();
    Some((Table { range, aligns, rows }, k))
}

fn grid_aligns(rule: &str, plus: &[usize]) -> Vec<Align> {
    plus.windows(2)
        .map(|w| {
            let seg = &rule[w[0] + 1..w[1]];
            match (seg.starts_with(':'), seg.ends_with(':')) {
                (true, true) => Align::Center,
                (true, false) => Align::Left,
                (false, true) => Align::Right,
                _ => Align::None,
            }
        })
        .collect()
}

/// 按分列线切出各列（每列从本组起点到下一组起点，末列到行尾）；多行时每列各行各一段。
fn cells(lines: &[(usize, &str)], groups: &[Range<usize>]) -> Vec<Vec<Range<usize>>> {
    (0..groups.len())
        .map(|c| {
            lines
                .iter()
                .filter_map(|&(at, l)| {
                    let from = if c == 0 { 0 } else { col_byte(l, groups[c].start) };
                    let to = groups.get(c + 1).map_or(l.len(), |g| col_byte(l, g.start)).max(from);
                    let piece = &l[from..to];
                    let lead = piece.len() - piece.trim_start().len();
                    let body = piece.trim();
                    (!body.is_empty()).then(|| at + from + lead..at + from + lead + body.len())
                })
                .collect()
        })
        .collect()
}

/// 字符的显示宽度：中日韩文字和全角符号占两格。pandoc 按显示列对齐表格。
fn width(c: char) -> usize {
    let u = c as u32;
    let wide = matches!(u, 0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1F64F | 0x1F900..=0x1F9FF | 0x20000..=0x3FFFD);
    if wide { 2 } else { 1 }
}

/// 显示列 `col` 在 `line` 里对应的字节位置（落在宽字符中间时取它的起点）。
fn col_byte(line: &str, col: usize) -> usize {
    let mut w = 0;
    for (i, c) in line.char_indices() {
        if w >= col {
            return i;
        }
        w += width(c);
        if w > col {
            return i;
        }
    }
    line.len()
}

/// 表头文字与分列线的相对位置决定对齐：贴左为左对齐，贴右为右对齐，两边都不贴为居中。
fn aligns(header: &str, groups: &[Range<usize>]) -> Vec<Align> {
    groups
        .iter()
        .map(|g| {
            let seg = &header[col_byte(header, g.start)..col_byte(header, g.end).max(col_byte(header, g.start))];
            if seg.trim().is_empty() {
                return Align::None;
            }
            let left = !seg.starts_with(' ');
            let right = !seg.ends_with(' ') && g.end <= header.chars().map(width).sum::<usize>();
            match (left, right) {
                (true, false) | (true, true) => Align::Left,
                (false, true) => Align::Right,
                (false, false) => Align::Center,
            }
        })
        .collect()
}

/// 把表格遮成一段等长的 HTML 注释（保留换行）：解析器把它当一个不显示的块，表格两侧的
/// 列表、引用不会隔着它连成一块。
pub(crate) fn mask(text: &str, tables: &[Table]) -> String {
    let mut bytes = text.as_bytes().to_vec();
    for t in tables {
        let r = t.range.clone();
        for b in &mut bytes[r.clone()] {
            if *b != b'\n' {
                *b = b' ';
            }
        }
        let end = r.start + text[r.clone()].trim_end().len();
        if end >= r.start + 7 {
            bytes[r.start..r.start + 4].copy_from_slice(b"<!--");
            bytes[end - 3..end].copy_from_slice(b"-->");
        }
    }
    // 只换了 ASCII 与多字节字符的全部字节，结果仍是合法 UTF-8。
    String::from_utf8(bytes).unwrap_or_else(|_| text.to_owned())
}

/// 把识别出的表格按位置插入解析结果。
pub(crate) fn insert(md: &mut Markdown, text: &str, tables: Vec<Table>) {
    for t in tables {
        let rows: Vec<Vec<Inline>> = t
            .rows
            .iter()
            .map(|row| row.iter().map(|pieces| cell(text, &t.range, pieces)).collect())
            .collect();
        let block = Block::Table(t.aligns, rows, true);
        let at = md.ranges.partition_point(|r| r.start < t.range.start);
        // 表格被遮成空行后，前一块（比如列表）会把这些空行算进自己的范围：截到表格之前。
        if at > 0 && md.ranges[at - 1].end > t.range.start {
            md.ranges[at - 1].end = t.range.start;
            let mut h = DefaultHasher::new();
            md.blocks[at - 1].hash(&mut h);
            text.get(md.ranges[at - 1].clone()).hash(&mut h);
            md.hashes[at - 1] = h.finish();
        }
        for l in md.leaves.iter_mut().filter(|l| l.range.start < t.range.start && l.range.end > t.range.start) {
            l.range.end = t.range.start;
        }
        let mut h = DefaultHasher::new();
        block.hash(&mut h);
        text.get(t.range.clone()).hash(&mut h);
        let line = text[..t.range.start].bytes().filter(|&b| b == b'\n').count();
        md.blocks.insert(at, block);
        md.hashes.insert(at, h.finish());
        md.lines.insert(at, line);
        md.ranges.insert(at, t.range.clone());
        let leaf = md.leaves.partition_point(|l| l.range.start < t.range.start);
        md.leaves.insert(leaf, LeafRange { range: t.range, prose: false, table: false });
    }
}

/// 一格：各段文字用空格连起来，按行内语法解析；原文位置相对表格起点。
fn cell(text: &str, table: &Range<usize>, pieces: &[Range<usize>]) -> Inline {
    let Some(first) = pieces.first() else { return Inline { source: 0, ..Inline::default() } };
    let joined = pieces.iter().map(|r| &text[r.clone()]).collect::<Vec<_>>().join(" ");
    let md = crate::builder::parse(&joined);
    let mut inline = match md.blocks.into_iter().next() {
        Some(Block::Paragraph(i)) => i,
        _ => Inline { text: joined.clone(), ..Inline::default() },
    };
    // 只有第一段的位置是准的（多行单元格的后续行不再对照）。
    inline.source = first.start - table.start + md.ranges.first().map_or(0, |r| r.start);
    inline
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_table_becomes_a_table() {
        let src = "前\n\n  对齐方式     语法      预期\n  ---------- --------- ------\n  左对齐      `:---`       左\n  右对齐      `---:`       右\n\n后";
        let md = crate::parse(src);
        let Some(Block::Table(aligns, rows, true)) = md.blocks.iter().find(|b| matches!(b, Block::Table(..))) else { panic!("{:?}", md.blocks) };
        assert_eq!(aligns.len(), 3);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1][0].text, "左对齐");
        assert_eq!(rows[1][1].text, ":---");
        assert!(md.ranges.windows(2).all(|w| w[0].start <= w[1].start));
    }

    #[test]
    fn multiline_table_joins_cell_lines() {
        let src = "  ------------------------\n  功能     备注\n  -------- ---------------\n  标题     多级\n           标题\n\n  表格     粗体\n  ------------------------\n";
        let md = crate::parse(src);
        let Some(Block::Table(_, rows, _)) = md.blocks.iter().find(|b| matches!(b, Block::Table(..))) else { panic!("{:?}", md.blocks) };
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1][1].text, "多级 标题");
    }

    #[test]
    fn grid_table_becomes_a_table() {
        let src = "+------+--------+\n| 名称 | 说明   |\n+:=====+=======:+\n| 甲   | 第一行 |\n|      | 第二行 |\n+------+--------+\n| 乙   | **粗** |\n+------+--------+\n";
        let md = crate::parse(src);
        let Some(Block::Table(aligns, rows, true)) = md.blocks.iter().find(|b| matches!(b, Block::Table(..))) else { panic!("{:?}", md.blocks) };
        assert_eq!(aligns, &vec![Align::Left, Align::Right]);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1][1].text, "第一行 第二行");
        assert_eq!(rows[2][1].text, "粗");
    }

    #[test]
    fn thematic_break_is_not_a_table() {
        let md = crate::parse("段落\n\n- - -\n\n文字\n");
        assert!(!md.blocks.iter().any(|b| matches!(b, Block::Table(..))));
    }
}
