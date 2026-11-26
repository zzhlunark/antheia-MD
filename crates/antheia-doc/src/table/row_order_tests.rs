//! 表格整行 / 整列移动、删除与复制整表。

use super::*;
use antheia_layout::LayoutParams;

const TABLE: &str = "| 列 A | 列 B |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n| 5 | 6 |\n";

fn doc() -> Document {
    Document::new(TABLE, LayoutParams::default())
}

/// 把光标放到含 `needle` 的那一行第一格。
fn caret_on_line(d: &mut Document, needle: &str) {
    let at = d.source().find(needle).expect("测试数据里找不到这一行") + 2;
    d.set_selection_raw(Selection::caret(at));
}

#[test]
fn move_row_up_swaps_with_the_row_above() {
    let mut d = doc();
    caret_on_line(&mut d, "| 3 |");
    assert!(d.edit_table(TableEdit::MoveRowUp));
    let src = d.source().to_string();
    // `3` 那一行整体上移一行
    assert!(
        src.find("| 3 | 4 |").unwrap() < src.find("| 1 | 2 |").unwrap(),
        "上行之后 3 应在 1 之前，实际:\n{src}"
    );
}

#[test]
fn move_row_down_swaps_with_the_row_below() {
    let mut d = doc();
    caret_on_line(&mut d, "| 1 |");
    assert!(d.edit_table(TableEdit::MoveRowDown));
    let src = d.source().to_string();
    assert!(
        src.find("| 3 | 4 |").unwrap() < src.find("| 1 | 2 |").unwrap(),
        "下行之后 3 应在 1 之前，实际:\n{src}"
    );
}

/// **表头不能上移** —— 这是本组测试里最重要的一条。
///
/// 光标停在表头时按「上移」，必须什么都不做（返回 false），
/// 而不是把表头和数据行交换。
#[test]
fn move_row_up_on_the_header_does_nothing() {
    let mut d = doc();
    caret_on_line(&mut d, "| 列 A |");
    assert_eq!(d.table_position().map(|(r, _)| r), Some(0), "前置条件：在表头");
    assert!(!d.edit_table(TableEdit::MoveRowUp), "表头不该能上移");
    assert!(!d.edit_table(TableEdit::MoveRowDown), "表头不该能下移");
    assert_eq!(d.source(), TABLE, "被拒绝的操作必须一个字节都不改");
    caret_on_line(&mut d, "| 1 |");
    assert!(!d.edit_table(TableEdit::MoveRowUp), "首条数据行不该与表头交换");
    assert_eq!(d.source(), TABLE);
}

/// 最后一行不能再下移。
#[test]
fn move_row_down_on_the_last_row_does_nothing() {
    let mut d = doc();
    caret_on_line(&mut d, "| 5 |");
    assert!(!d.edit_table(TableEdit::MoveRowDown));
    assert_eq!(d.source(), TABLE);
}

/// 交换之后**表格仍然是表格** —— 防的是「换完散架」。
#[test]
fn the_table_still_parses_after_swapping_rows() {
    let mut d = doc();
    caret_on_line(&mut d, "| 3 |");
    assert!(d.edit_table(TableEdit::MoveRowUp));
    // 重新解析：应当仍是一个 Table 块，且 4 行数据（表头 + 分隔 + 3 行）
    let blocks: Vec<_> = d
        .block_doc()
        .blocks
        .iter()
        .filter(|b| matches!(b.kind, BlockKind::Table { .. }))
        .collect();
    assert_eq!(blocks.len(), 1, "交换行之后表格不能拆成两半");
    assert_eq!(blocks[0].rows.len(), 4, "表头 + 3 行数据");
}

#[test]
fn move_column_swaps_cells_alignment_and_caret() {
    let source = "| A | B |\n| :--- | ---: |\n| 1 | 2 |\n";
    let mut d = Document::new(source, LayoutParams::default());
    d.set_selection_raw(Selection::caret(source.find('A').unwrap()));
    assert!(d.edit_table(TableEdit::MoveColumnRight));
    assert_eq!(d.source(), "| B | A |\n| ---: | :--- |\n| 2 | 1 |\n");
    assert_eq!(d.table_position(), Some((0, 1)));
    assert!(d.edit_table(TableEdit::MoveColumnLeft));
    assert_eq!(d.source(), source);
    assert!(!d.edit_table(TableEdit::MoveColumnLeft));
    d.undo();
    assert_eq!(d.source(), "| B | A |\n| ---: | :--- |\n| 2 | 1 |\n");
}

#[test]
fn delete_table_removes_every_line() {
    let mut d = Document::new(
        "前面。\n\n| 列 A | 列 B |\n| --- | --- |\n| 1 | 2 |\n\n后面。\n",
        LayoutParams::default(),
    );
    caret_on_line(&mut d, "| 1 |");
    assert!(d.edit_table(TableEdit::DeleteTable));
    let src = d.source().to_string();
    assert!(!src.contains("| 列 A |"), "表格行必须全部消失，实际:\n{src}");
    assert!(src.contains("前面。"), "表格前面的内容不能动");
    assert!(src.contains("后面。"), "表格后面的内容不能动");
}

/// 复制表：原文不动，表后多出一份**逐字节相同**的副本。
#[test]
fn duplicate_table_appends_an_identical_copy() {
    let mut d = doc();
    caret_on_line(&mut d, "| 1 |");
    assert!(d.edit_table(TableEdit::DuplicateTable));
    let src = d.source().to_string();
    assert!(src.starts_with(TABLE), "原文必须原地不动，实际:\n{src}");
    assert_eq!(
        src.matches("| 列 A | 列 B |").count(),
        2,
        "应当有两份表头"
    );
    // 两份之间要隔一个空行，否则会被解析成同一张表
    let blocks = d
        .block_doc()
        .blocks
        .iter()
        .filter(|b| matches!(b.kind, BlockKind::Table { .. }))
        .count();
    assert_eq!(blocks, 2, "复制出来的必须是**独立的**第二张表");
}
