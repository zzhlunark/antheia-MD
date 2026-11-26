//! 编辑器的纯函数工具：光标换算、选区调整、滚动数学、剪贴板文本。
//!
//! ## 为什么单独一个文件
//!
//! 这里每一个函数都是**给定输入、返回输出**，不读 `Editor` 的任何字段
//! （少数几个接受 `&Editor` 的也只是只读它）。它们能被单独测试，
//! 而事实上 `tests.rs` 里大半的用例都落在这一层。
//!
//! 把这些和「怎么处理按键」混在一份文件里，会让「这个函数会不会改变
//! 状态」这个问题每读一次都要确认一遍。

use super::*;

/// 格内按字素或词移动，只有到达边界后才跨过隐藏的分隔符。
///
/// 返回 `None` 表示「这一步不归表格管」，交给 `move_caret` 的普通分支。
///
/// ## 为什么左右要在这里跨行
///
/// 光标在**行首第一格的开头**再按 ← 时，如果只返回 `None`，`move_caret`
/// 会退回普通逻辑 —— 而普通逻辑在表格行上算出的落点是「这一整行源码的
/// 开头」，也就是当前格开头，于是按 ← 完全没反应。Excel 的行为是「退到
/// 上一行最后一格的末尾」。
///
/// `next_cell` 就是那个「上一行 / 下一行」的出口：它由调用方用 `rows`
/// 算好（**跳过分隔行**、跨表不出界），这里只负责把落点定在格边界上。
/// 早先这里写死成 `cells.get(index + 1)`，于是按 → 到行尾最后一格就
/// 走不动了 —— 用户得先按 ↓ 再按 ←。现在两个方向都能跨界。
pub(crate) fn table_character_target(
    doc: &Document,
    cells: &[PaintedCell],
    head: usize,
    dir: &str,
    ctrl: bool,
    next_cell: Option<&PaintedCell>,
) -> Option<usize> {
    let index = cells
        .iter()
        .position(|c| c.src.contains(&head) || head == c.src.end)?;
    let cell = &cells[index];
    match dir {
        "home" if !ctrl => Some(cell.src.start),
        "end" if !ctrl => Some(cell.src.end),
        // ⚠️ 这里必须用 `and_then` 而不是 `?`：`?` 会在**函数**层面提前
        // 返回 `None`，于是「行首第一格按 ←」永远走不到 `or(next_cell)`，
        // 跨行就废了 —— 症状正是「按 ← 到行首就没反应」。
        "left" if head == cell.src.start => Some(
            index
                .checked_sub(1)
                .and_then(|i| cells.get(i))
                .or(next_cell)?
                .src
                .end,
        ),
        "right" if head == cell.src.end => Some(
            cells.get(index + 1).or(next_cell)?.src.start,
        ),
        "left" => Some(
            if ctrl {
                doc.previous_word(head)
            } else {
                doc.previous_grapheme(head)
            }
            .max(cell.src.start),
        ),
        "right" => Some(
            if ctrl {
                doc.next_word(head)
            } else {
                doc.next_grapheme(head)
            }
            .min(cell.src.end),
        ),
        _ => None,
    }
}

/// 按实际字形反查视觉行上的字节下标，越界时钳到行尾。
pub(crate) fn visual_index_at(line: &WrappedLine, x: Pixels, y: Pixels, line_height: Pixels) -> usize {
    match line.closest_index_for_position(point(x, y), line_height) {
        Ok(i) | Err(i) => i.min(line.len()),
    }
}

/// 上下移动的下一步落点。
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum VerticalTarget {
    /// 同一个逻辑行的另一个视觉行（折行后的行内上下移动）
    SameLine(usize),
    /// 下一个逻辑行的第 0 个视觉行
    NextLine,
    /// 上一个逻辑行的**最后一个**视觉行（行数由调用方给）
    PrevLine,
}

/// 上下移动该落到哪里。
///
/// 抽成纯函数是因为**边界就在这里**：折成 3 行的段落里，光标在第 3 个
/// 视觉行时按 ↓ 必须去下一个逻辑行，而不是原地不动；反过来按 ↑ 也要能
/// 从下一行的第 0 行回到上一行的**最后一个**视觉行。
/// 早先按逻辑行移动时，这几条边界全都不存在 —— 折行出来的行根本到不了。
pub(crate) fn vertical_target(down: bool, sub: usize, visual: usize) -> VerticalTarget {
    // 视觉行数异常（0）时按 1 算：宁可跨行，也不能原地卡住
    let visual = visual.max(1);
    if down {
        if sub + 1 < visual {
            VerticalTarget::SameLine(sub + 1)
        } else {
            VerticalTarget::NextLine
        }
    } else if sub > 0 {
        VerticalTarget::SameLine(sub - 1)
    } else {
        VerticalTarget::PrevLine
    }
}

/// 插入/删除前该用的选区。
///
/// **有选区就保持选区**（只把端点拉出 marker）；空选区才是那个光标点。
/// 抽成纯函数是为了能单测 —— 「全选之后删不掉」这个 bug 就出在这里：
/// 早先无条件写成 `Selection::caret(head)`，把整篇选区塌成了一个光标点，
/// 于是「删掉整篇」变成「删掉最后一个字符」。
/// 剪贴板里的表格文本（Excel / WPS / 网页表格复制的 TSV）→
/// Markdown 表格。判据：≥2 行、每行 ≥2 列（列数取最大，短行补空），
/// 否则返回 `None` 交给普通文本粘贴。
pub fn tsv_to_markdown_table(text: &str) -> Option<String> {
    let text = text.trim_end_matches(['\r', '\n']);
    let lines: Vec<&str> = text.split('\n').collect();
    if lines.len() < 2 {
        return None;
    }
    let rows: Vec<Vec<&str>> = lines.iter().map(|l| l.split('\t').collect()).collect();
    let cols = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    if cols < 2 || rows.iter().any(|r| r.len() < 2) {
        // 没有第二列的「表格」只是带缩进的普通文本
        return None;
    }
    let esc = |s: &str| s.replace('|', "\\|").trim().to_string();
    let mut out = String::new();
    let header: Vec<String> = (0..cols)
        .map(|i| esc(rows[0].get(i).copied().unwrap_or("")))
        .collect();
    out.push_str(&format!("| {} |\n", header.join(" | ")));
    out.push_str(&format!("| {} |\n", vec!["---"; cols].join(" | ")));
    for row in &rows[1..] {
        let cells: Vec<String> = (0..cols)
            .map(|i| esc(row.get(i).copied().unwrap_or("")))
            .collect();
        out.push_str(&format!("| {} |\n", cells.join(" | ")));
    }
    Some(out)
}

pub(crate) fn snap_for_edit(doc: &Document) -> Selection {
    let sel = doc.selection();
    if sel.is_empty() {
        Selection::caret(doc.snap_offset(sel.head))
    } else {
        Selection {
            anchor: doc.snap_offset(sel.anchor),
            head: doc.snap_offset(sel.head),
        }
    }
}

/// 把区间夹进 `limit`。
///
/// 双击选词时 `word_at` 可能返回一个**比格子还宽**的区间（表格源码
/// `| a\u{301}bc |` 里，`|` 与空格在某些字体下会被并成一个词）。
/// 夹一次保证「格内选格内的」，而不是顺手把竖线选进去。
///
/// 空区间（`start >= end`）返回整个 `limit` —— 双击一个空单元格应该
/// 选中这一格，而不是什么也不选。
pub(crate) fn clamp_range(range: Range<usize>, limit: &Range<usize>) -> Range<usize> {
    let start = range.start.max(limit.start).min(limit.end);
    let end = range.end.min(limit.end).max(limit.start);
    if start >= end {
        limit.clone()
    } else {
        start..end
    }
}

pub(crate) fn prev_char(doc: &Document, offset: usize) -> usize {
    doc.previous_grapheme(offset)
}

pub(crate) fn next_char(doc: &Document, offset: usize) -> usize {
    doc.next_grapheme(offset)
}

// ═══════════════════════════════════════════════════════════════
//  Render
// ═══════════════════════════════════════════════════════════════

/// 当前选区所在的**链接整体区间**（`[文字](url)` 的方括号起点 → `)`）。
pub(crate) fn caret_range(editor: &Editor) -> std::ops::Range<usize> {
    let caret = editor.doc.selection().head;
    // 往前找最近的未闭合 `[`
    let src = editor.doc.source();
    let bytes = src.as_bytes();
    let mut i = caret.min(src.len());
    while i > 0 {
        i -= 1;
        if bytes[i] == b'[' {
            // 找到起点，往后找配对的 `]`，再往后找 `)`
            if let Some(close) = src[i..].find("](") {
                let paren_start = i + close + 1;
                if let Some(end_rel) = src[paren_start..].find(')') {
                    return i..paren_start + end_rel + 1;
                }
            }
            return i..caret;
        }
        if bytes[i] == b'\n' {
            break;
        }
    }
    caret..caret
}

/// 行首「有序列表前缀」的长度（`12. ` → 4，`3) ` → 3），没有则 `None`。
///
/// 抽成函数是因为它有两个使用者：识别当前行（切到 `1. `）和**换族**
/// （从 `1. ` 切到 `- ` 时也要先摘掉它）。两处各写一遍必然分叉。
pub(crate) fn ordered_prefix_len(line: &str) -> Option<usize> {
    let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    let rest = &line[digits..];
    if rest.starts_with(". ") || rest.starts_with(") ") {
        Some(digits + 2)
    } else {
        None
    }
}

/// 算出把「内容坐标 `y`、高度 `h` 的一行」滚进视口所需的平移量。
///
/// 返回 `None` 表示这一行已经在视口里，不用动。
///
/// ## 单位
///
/// `offset` 是 gpui 的内容盒**平移量**（范围 `[-max, 0]`，越负越靠下），
/// 内容坐标 `Y` 因此显示在窗口的 `offset + Y` 处。
/// 于是「把 `y` 放到目标 `target`」就是 `offset = target - y`。
///
/// 抽成纯函数是因为这段算术很容易把符号搞反，而符号错了的表现是
/// 「滚不动」或者「跳到反方向」—— 光看界面很难判断是哪一种。
pub fn scroll_offset_for_line(
    y: f32,
    h: f32,
    cur_offset: f32,
    vh: f32,
    pad_top: f32,
) -> Option<f32> {
    if vh <= 1.0 || h <= 0.0 {
        return None;
    }
    let margin = h * 0.5;
    // row_boxes 已把顶部留白加到行坐标里；换回文档坐标时必须减去它。
    let want_top = margin - pad_top;
    let want_bottom = vh - margin - pad_top;

    // 内容坐标 `y` 的行显示在窗口的 `cur_offset + y` 处。
    //
    // 注意是 **`+`** 不是 `-`：`cur_offset` 本身就是平移量。
    // 写成 `-cur_offset + y` 时，「已经在视口内」与「需要滚动」的判断
    // 全部反掉，而且前几个用例因为分支判据恰好一样而看不出来 ——
    // 只有「反复调用应收敛」那条抓住了它。
    let row_top = cur_offset + y;
    let row_bottom = row_top + h;

    if row_top < want_top {
        // 行在上沿之上 → 把内容往下拉。
        // **不能返回正的 offset**：gpui 的合法范围是 `[-max, 0]`，
        // 给正值会被夹回 0，于是这里等于什么也没做。
        Some((want_top - y).min(0.0))
    } else if row_bottom > want_bottom {
        // 行在下沿之下 → 把内容往上推。
        // 同样夹成非正数：视口比 `2 * margin + h` 还矮时，
        // `want_bottom - h - y` 会算出正值。上面那支夹了、这支没夹，
        // 就是两边的行为不一致。
        Some((want_bottom - h - y).min(0.0))
    } else {
        None
    }
}


/// 要放进剪贴板的文本。
///
/// Typora 的行为：**有选区就复制选区；没有选区就复制当前整行**
/// （像终端那样，方便把一行 Markdown 拎出来）。
///
/// 复制的是**源码**而不是渲染后的样子 —— 粘到别处仍然是可编辑的 Markdown，
/// 星号、竖线都不该丢。
pub fn clipboard_text(doc: &antheia_doc::Document) -> String {
    let sel = doc.selection();
    // 多格矩形选区：制表符文本，粘进 Excel / WPS 就是同样的格子。
    if let Some(tsv) = doc.table_selection_tsv() {
        return tsv;
    }
    if !sel.is_empty() {
        return doc.slice(sel.start()..sel.end());
    }
    // 光标在表格里且没有选区：复制**整张表**的源码（Typora 同款块级
    // 复制）—— 表格是一组行组成的块，单复一行粘到别处连分隔行都
    // 没有，拼不成一张表。
    if let Some(range) = doc.table_src_at(sel.head) {
        return doc.slice(range);
    }
    let range = doc.line_range(sel.head);
    let mut line = doc.slice(range);
    // 带上行尾换行，粘到别处不会和下一行粘成一坨（终端的惯例）
    if !line.ends_with('\n') {
        line.push('\n');
    }
    line
}
