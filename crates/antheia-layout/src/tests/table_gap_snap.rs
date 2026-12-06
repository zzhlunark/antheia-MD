//! 表格分隔线 gap 的吸附方向：两侧都是内容时取更近一侧。

use super::*;

/// 表格分隔线的间隙两侧都是内容：吸附取**更近**的一侧。
///
/// 用户报的场景：在中间格末尾按 Delete，删掉的是隔壁格的字、
/// 光标跳到别处 —— 根因是间隙一律吸到右端（进邻格）。
#[test]
fn table_gaps_snap_to_the_nearest_side() {
    let src = "| a | b |\n| - | - |\n| 1 | 2 |";
    let doc = antheia_markdown::parse(src);
    let params = LayoutParams::default();
    let layout = layout_document(src, &doc, &params, None, false);
    // 找表格行（含 gap 的那一行）
    let line = layout
        .lines
        .iter()
        .find(|l| l.table.is_some() && !l.gaps.is_empty())
        .expect("表格行应有隐藏分隔线的 gap");
    let gap = &line.gaps[0];
    // 靠近 gap 左端 → 吸到左端（留在左格）
    assert_eq!(
        line.snap_out_of_gaps(gap.src.start),
        gap.src.start,
        "贴近左端应吸到左端"
    );
    // 靠近 gap 右端 → 吸到右端（进入右格）
    assert_eq!(
        line.snap_out_of_gaps(gap.src.end),
        gap.src.end,
        "贴近右端应吸到右端"
    );
}

/// 非表格的间隙（列表标记、粗体标记）保持原语义：一律吸到右端
/// （内容侧）。回归钉子。
#[test]
fn non_table_gaps_keep_snapping_right() {
    let src = "- 列表项\n";
    let doc = antheia_markdown::parse(src);
    let params = LayoutParams::default();
    let layout = layout_document(src, &doc, &params, None, false);
    let line = layout
        .lines
        .iter()
        .find(|l| !l.gaps.is_empty())
        .expect("列表行应有标记 gap");
    let gap = &line.gaps[0];
    assert_eq!(
        line.snap_out_of_gaps(gap.src.start),
        gap.src.end,
        "非表格 gap 保持吸到右端（内容侧）"
    );
}
