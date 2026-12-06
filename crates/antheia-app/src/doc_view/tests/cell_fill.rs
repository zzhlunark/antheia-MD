//! 选区穿过表格单元格时的整格 / 文字填充判定。
//!
//! 格子选区的命中判据。空格子退化区间这处边界踩过坑，钉死。

use super::{cell_fill_for, CellFill};

/// 空格子的 src 是退化区间 `[n, n]`：选区**经过**它的位置就要整格
/// 填涂 —— 按开区间判永远不相交，整行空格子全部漏涂（用户报的 bug）。
#[test]
fn empty_cell_is_hit_when_the_selection_passes_through_it() {
    let n = 40;
    assert_eq!(cell_fill_for(n..n, 10, 50), Some(CellFill::WholeCell));
    assert_eq!(cell_fill_for(n..n, n, 50), Some(CellFill::WholeCell));
    assert_eq!(cell_fill_for(n..n, 10, n), Some(CellFill::WholeCell));
    // 选区没扫到它 / 越过它 → 不画
    assert_eq!(cell_fill_for(n..n, 10, 30), None);
    assert_eq!(cell_fill_for(n..n, 50, 80), None);
}

/// 非空格子：完整盖住 → 整格；选了一段 → 逐字；贴着边 → 不相交。
#[test]
fn covered_cell_is_whole_and_partial_is_text() {
    assert_eq!(cell_fill_for(30..90, 10, 100), Some(CellFill::WholeCell));
    assert_eq!(cell_fill_for(30..90, 40, 60), Some(CellFill::Text));
    assert_eq!(cell_fill_for(30..90, 10, 40), Some(CellFill::Text));
    assert_eq!(cell_fill_for(30..90, 90, 120), None, "开区间：贴着格尾不算");
    assert_eq!(cell_fill_for(30..90, 10, 30), None, "贴着格首不算");
}
