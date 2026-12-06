//! 插入空表格：结构合法、独立成块、尺寸夹紧。

use super::*;

// ──────────────────────────────────────────────────────
//  插入空表格
// ──────────────────────────────────────────────────────

/// 插入 3×3 表格：表头 + 分隔 + 2 数据行，光标在第一个表头格。
#[test]
fn insert_table_builds_a_valid_gfm_table() {
    let mut d = doc("", 0);
    assert!(d.insert_table(3, 3));
    assert_eq!(
        d.text(),
        "|  |  |  |\n| --- | --- | --- |\n|  |  |  |\n|  |  |  |\n",
        "3 行 3 列 = 表头 + 分隔 + 2 数据行"
    );
    assert_eq!(d.table_position(), Some((0, 0)), "光标应在第一个表头格");
}

/// 表格能补前后空行（贴着已有文字插入时）。
#[test]
fn insert_table_keeps_the_table_a_separate_block() {
    let mut d = doc("上一段文字\n", 0);
    caret_at_line_end(&mut d, 0);
    println!("caret={} line_range={:?}", d.selection().head, d.line_range(d.selection().head));
    assert!(d.insert_table(2, 2));
    assert!(
        d.text().contains("上一段文字\n\n|"),
        "表格前必须有空行，否则会和上一段合成一块：{:?}",
        d.text()
    );
    d.insert("X");
    assert!(
        d.text().contains("上一段文字\n\n| X |"),
        "补空行后光标仍应落在第一个表头格：{:?}",
        d.text()
    );
}

/// 行列数会被夹到合理范围，不会造出巨型表格。
#[test]
fn insert_table_clamps_absurd_dimensions() {
    let mut d = doc("", 0);
    d.insert_table(0, 0);
    assert_eq!(
        d.text(),
        "|  |\n| --- |\n",
        "0 行 0 列也要夹到 1×1"
    );
}
