//! 上下移动保持视觉列的单元测试。

use super::*;

#[test]
fn table_arrows_walk_graphemes_before_crossing_cells() {
    let doc = Document::new(
        "| a\u{301}bc | xy |\n| --- | --- |\n",
        antheia_layout::LayoutParams::default(),
    );
    let cells: Vec<_> = doc.layout().lines[0]
        .cells
        .iter()
        .enumerate()
        .map(|(col, c)| PaintedCell {
            col,
            src: c.src.clone(),
            text_at: c.text_at,
            x: 0.0,
            width: 100.0,
            align: antheia_markdown::Align::Left,
            lines: Rc::new(Vec::new()),
            formulas: Vec::new(),
        })
        .collect();
    let first = &cells[0].src;
    assert_eq!(
        table_character_target(&doc, &cells, first.start, "right", false, None),
        Some(first.start + 3)
    );
    assert_eq!(
        table_character_target(&doc, &cells, first.start + 3, "left", false, None),
        Some(first.start)
    );
    assert_eq!(
        table_character_target(&doc, &cells, first.end, "left", false, None),
        Some(first.end - 1)
    );
    assert_eq!(
        table_character_target(&doc, &cells, first.end, "right", false, None),
        Some(cells[1].src.start)
    );
    assert_eq!(
        table_character_target(&doc, &cells, cells[1].src.start, "left", false, None),
        Some(first.end)
    );
    assert_eq!(
        table_character_target(&doc, &cells, first.start + 3, "home", false, None),
        Some(first.start)
    );
    assert_eq!(
        table_character_target(&doc, &cells, first.start + 3, "end", false, None),
        Some(first.end)
    );
    assert_eq!(
        table_character_target(&doc, &cells, first.start + 3, "home", true, None),
        None
    );

    // ── 跨行 ─────────────────────────────────────────
    // 行尾最后一格按 → 要走到**下一行第一格**的开头，
    // 行首第一格按 ← 要退到**上一行最后一格**的末尾。
    // 早先这两步返回 `None`，于是落到 `move_caret` 的普通分支上，
    // 光标原地不动 —— 用户得先按 ↓ 再按 ← 才能到下一行。
    let last = cells.last().unwrap();
    let mk = |col: usize, src: Range<usize>| PaintedCell {
        col,
        src,
        text_at: 0,
        x: 0.0,
        width: 100.0,
        align: antheia_markdown::Align::Left,
        lines: Rc::new(Vec::new()),
        formulas: Vec::new(),
    };
    let prev_last = mk(1, 0..2);
    let next_first = mk(0, 40..43);
    assert_eq!(
        table_character_target(&doc, &cells, last.src.end, "right", false, Some(&next_first)),
        Some(next_first.src.start),
        "行尾 → 应跨到下一行第一格的开头"
    );
    assert_eq!(
        table_character_target(&doc, &cells, first.start, "left", false, Some(&prev_last)),
        Some(prev_last.src.end),
        "行首 ← 应跨到上一行最后一格的末尾"
    );
    // 本行还有邻居时，**优先本行**，不许被跨行抢走
    assert_eq!(
        table_character_target(&doc, &cells, first.end, "right", false, Some(&next_first)),
        Some(cells[1].src.start),
        "本行右边还有格子时不该跨行"
    );
}

/// **回归**：折行出来的视觉行必须能上下走到。
///
/// 踩过的坑：`move_vertical` 按**逻辑行**走，而折行是 gpui 字形层内部
/// 的事（`layout().lines` 与 `row_boxes` 里，一条逻辑行仍然只有一条）——
/// 于是「一行字超出宽度折到下一行」之后，光标按 ↓ 直接跳到下一个
/// 逻辑行，折行出来的那几行**永远到不了**。
#[test]
fn a_wrapped_line_is_walked_visual_row_by_visual_row() {
    // 一个逻辑行折成 3 个视觉行
    assert_eq!(vertical_target(true, 0, 3), VerticalTarget::SameLine(1));
    assert_eq!(vertical_target(true, 1, 3), VerticalTarget::SameLine(2));
    // 最后一行再按 ↓ 才跨到下一个逻辑行 —— 这正是原来缺的那一步
    assert_eq!(vertical_target(true, 2, 3), VerticalTarget::NextLine);
    // ↑ 对称
    assert_eq!(vertical_target(false, 2, 3), VerticalTarget::SameLine(1));
    assert_eq!(vertical_target(false, 1, 3), VerticalTarget::SameLine(0));
    assert_eq!(vertical_target(false, 0, 3), VerticalTarget::PrevLine);
}

/// 不折行（1 个视觉行）时行为与旧版一致：↓ 直接跨到下一逻辑行。
#[test]
fn single_row_lines_still_cross_lines() {
    assert_eq!(vertical_target(true, 0, 1), VerticalTarget::NextLine);
    assert_eq!(vertical_target(false, 0, 1), VerticalTarget::PrevLine);
}

/// 视觉行数异常（0）不能原地卡住 —— 宁可跨行。
#[test]
fn a_zero_visual_row_count_still_moves() {
    assert_eq!(vertical_target(true, 0, 0), VerticalTarget::NextLine);
    assert_eq!(vertical_target(false, 0, 0), VerticalTarget::PrevLine);
}
