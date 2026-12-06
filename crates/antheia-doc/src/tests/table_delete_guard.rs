//! 表格删除守卫：格子边界上的删除不得破坏表格结构。

use super::*;

const SRC: &str = "| 甲 | 乙 | 丙 |
| --- | --- | --- |
| 1 | 2 | 3 |
";

/// 光标放进中间格（乙）的第 `offset_in_cell` 个字节处。
/// 格端点通过 `table_delete_context` 自身取——不再手猜偏移。
fn doc_with_caret_in_cell(offset_in_cell: usize) -> Document {
    let mut d = Document::new(SRC, LayoutParams::default());
    let head = d.source().find("2").unwrap();
    match d.table_delete_context(head) {
        TableDeleteContext::InCell(cell) => {
            // usize::MAX = 「格末」的哨兵：saturating 加法 + min(end)
            let at = cell
                .start
                .saturating_add(offset_in_cell)
                .min(cell.end);
            d.set_selection_raw(Selection::caret(at));
        }
        _ => panic!("前置：应有格子包含该偏移"),
    }
    d
}

/// 中间格的**内容末尾**按 Delete：什么都不删，表格结构完好。
#[test]
fn delete_forward_at_cell_end_is_a_no_op() {
    let mut d = doc_with_caret_in_cell(usize::MAX); // min(end) = 格末
    let before = d.source().to_string();
    assert!(!d.delete_forward(), "格末无可删，应返回 false");
    assert_eq!(d.source().to_string(), before, "结构不能变");
}

/// 中间格的**内容开头**按 Backspace：同样不动。
#[test]
fn delete_backward_at_cell_start_is_a_no_op() {
    let mut d = doc_with_caret_in_cell(0);
    let before = d.source().to_string();
    assert!(!d.delete_backward(), "格首无可删，应返回 false");
    assert_eq!(d.source().to_string(), before, "结构不能变");
}

/// 格**中间**的 Delete 照常删字（护栏只拦边界）。
#[test]
fn delete_inside_a_cell_still_works() {
    let mut d = doc_with_caret_in_cell(0); // "2" 的字节上（内容只有 1 字节）
    let before = d.source().to_string();
    assert!(d.delete_forward(), "格中间 Delete 应生效");
    assert_ne!(d.source().to_string(), before, "应有内容被删");
    // 表格结构完好：仍是表格块、仍能解析出行
    let table = d
        .block_doc()
        .blocks
        .iter()
        .find(|b| matches!(b.kind, BlockKind::Table { .. }))
        .expect("表格结构应完好");
    assert!(!table.rows.is_empty());
}

#[test]
fn deleting_after_a_table_keeps_the_last_blank_separator() {
    let text = format!("{SRC}\n\n普通段落\n");
    let mut doc = Document::new(&text, LayoutParams::default());
    doc.set_selection_raw(Selection::caret(text.find("普通").unwrap()));
    assert!(doc.delete_backward());
    assert!(!doc.delete_backward());
    assert_eq!(doc.source(), format!("{SRC}\n普通段落\n"));
    doc.set_selection_raw(Selection::caret(SRC.len()));
    assert!(!doc.delete_forward());
    assert!(doc.table_position().is_none());
}

/// **全偏移扫描**：表格行范围内任何偏移上的 Delete/Backspace
/// 都不许破坏表格结构（行数、列数不变）。
///
/// 这是护栏的最终保证：格边界、分隔符、任何瞬态位置——无论光标
/// 落在哪里，删除的最坏结果也只是「本格内容变短」。
#[test]
fn no_offset_in_the_table_row_can_break_the_structure() {
    // 基线：表格块的行数与每行列数（解析器可能把表头单独存，
    // 不能手写「3 行」—— 以解析结果为准）。
    fn snapshot(d: &Document) -> (usize, Vec<usize>) {
        let table = d
            .block_doc()
            .blocks
            .iter()
            .find(|b| matches!(b.kind, BlockKind::Table { .. }))
            .expect("表格块应存在");
        (
            table.rows.len(),
            table.rows.iter().map(|r| r.cell_src.len()).collect(),
        )
    }

    let lo = SRC.find("| 1 |").unwrap();
    let hi = SRC.rfind("3").unwrap();
    let baseline = {
        let d = Document::new(SRC, LayoutParams::default());
        snapshot(&d)
    };

    for offset in lo..=hi {
        // Delete 向前
        let mut d = Document::new(SRC, LayoutParams::default());
        d.set_selection_raw(Selection::caret(offset));
        let _ = d.delete_forward();
        let (rows, cols) = snapshot(&d);
        assert_eq!(
            (rows, cols),
            baseline,
            "offset={offset}：Delete 向前破坏了表格结构"
        );
        // Backspace 向后
        let mut d = Document::new(SRC, LayoutParams::default());
        d.set_selection_raw(Selection::caret(offset));
        let _ = d.delete_backward();
        let (rows, cols) = snapshot(&d);
        assert_eq!(
            (rows, cols),
            baseline,
            "offset={offset}：Backspace 破坏了表格结构"
        );
    }
}
