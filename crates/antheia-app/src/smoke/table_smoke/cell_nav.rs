//! 单元格间的方向键移动、跨格拖选与焦点失效。

use super::*;

/// **方向键：格内逐字走，走到格子边界再换格。**
///
/// 表格源码里两格之间隔着 ` | `，那一段是看不见的 —— 如果让光标停进去，
/// 视觉上就是「按一下 → 光标消失了一下」。
#[gpui::test]
fn arrow_keys_walk_characters_then_cross_into_the_next_cell(cx: &mut TestAppContext) {
    let src = "| 列甲 | 列乙 |\n| --- | --- |\n| ab | cd |\n";
    let (mut vis, handle) = editor_with(cx, src);
    let a_cell = handle
        .read_with(&vis, |e, _| cell_src(e, 1, 0))
        .unwrap()
        .unwrap();
    let b_cell = handle
        .read_with(&vis, |e, _| cell_src(e, 1, 1))
        .unwrap()
        .unwrap();
    let caret_at = |vis: &mut VisualTestContext, handle: &gpui::WindowHandle<Editor>| {
        handle.read_with(vis, |e, _| e.doc.selection().head).unwrap()
    };
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(a_cell.start));
        })
        .unwrap();
    draw(&mut vis);
    assert_eq!(caret_at(&mut vis, &handle), a_cell.start);

    // →：ab 里逐字走
    vis.simulate_keystrokes("right");
    draw(&mut vis);
    assert_eq!(caret_at(&mut vis, &handle), a_cell.start + 1, "→ 应在格内走一个字");
    // 再 →：到 a 格末尾
    vis.simulate_keystrokes("right");
    draw(&mut vis);
    assert_eq!(caret_at(&mut vis, &handle), a_cell.end, "→ 应走到本格末尾");
    // 再 →：跨到下一格
    vis.simulate_keystrokes("right");
    draw(&mut vis);
    let at = caret_at(&mut vis, &handle);
    assert_eq!(at, b_cell.start, "→ 在本格末尾应跳到下一格起点");
    assert!(
        !(a_cell.end..b_cell.start).contains(&at),
        "光标不许停进两格之间的隐藏 `|` 里"
    );

    // ←：退回上一格末尾
    vis.simulate_keystrokes("left");
    draw(&mut vis);
    assert_eq!(caret_at(&mut vis, &handle), a_cell.end, "← 应从格首退回上一格末尾");
    // 继续 ←：格内往回走，不会跳进隐藏分隔符
    for _ in 0..2 {
        vis.simulate_keystrokes("left");
        draw(&mut vis);
        let at = caret_at(&mut vis, &handle);
        assert!(
            (a_cell.start..=a_cell.end).contains(&at),
            "← 应始终停在格内：at={at} cell={a_cell:?}"
        );
    }
    assert_eq!(caret_at(&mut vis, &handle), a_cell.start);
}

#[gpui::test]
fn vertical_arrows_keep_the_table_column(cx: &mut TestAppContext) {
    let src = "| 列甲 | 列乙 |\n| --- | --- |\n| ab | cd |\n";
    let (mut vis, handle) = editor_with(cx, src);
    let header = handle
        .read_with(&vis, |e, _| cell_src(e, 0, 1).unwrap().start)
        .unwrap();
    let data = handle
        .read_with(&vis, |e, _| cell_src(e, 1, 1).unwrap())
        .unwrap();
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(header));
        })
        .unwrap();
    draw(&mut vis);
    vis.simulate_keystrokes("down");
    draw(&mut vis);
    let at = handle.read_with(&vis, |e, _| e.doc.selection().head).unwrap();
    assert!((data.start..=data.end).contains(&at), "按 ↓ 应留在第二列：at={at} cell={data:?}");

    vis.simulate_keystrokes("up");
    draw(&mut vis);
    let at = handle.read_with(&vis, |e, _| e.doc.selection().head).unwrap();
    assert!((header..=header + "列乙".len()).contains(&at), "按 ↑ 应回到第二列表头：at={at}");
}

/// **矩形选区**：从 A 格拖到 B 格（或 Shift+点击），中间覆盖的格子整格上色。
///
/// 这里验证的是「绘制要什么」的那一半：`Document::table_selection()` 给出的
/// 行列范围。真正画色块的动作在 `paint_selection` 里，它读的就是这个
/// 范围 —— 如果范围错了，画出来一定错。
#[gpui::test]
fn dragging_across_cells_produces_a_rectangular_span(cx: &mut TestAppContext) {
    let src = "| 列甲 | 列乙 | 列丙 |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n| 4 | 5 | 6 |\n";
    let (mut vis, handle) = editor_with(cx, src);

    // 从第 0 行第 0 格拖到第 1 行第 1 格
    let start = handle
        .read_with(&vis, |e, _| cell_center(e, 0, 0))
        .unwrap()
        .expect("应画出了单元格");
    let end = handle
        .read_with(&vis, |e, _| cell_center(e, 1, 1))
        .unwrap()
        .expect("应画出了单元格");
    vis.simulate_mouse_down(start, gpui::MouseButton::Left, Default::default());
    draw(&mut vis);
    vis.simulate_mouse_move(end, gpui::MouseButton::Left, Default::default());
    draw(&mut vis);
    vis.simulate_mouse_up(end, gpui::MouseButton::Left, Default::default());
    draw(&mut vis);

    let span = handle
        .read_with(&vis, |e, _| e.doc.table_selection())
        .unwrap()
        .expect("跨格拖选应产生矩形选区");
    // 表头在源码第 0 行，第一数据行在分隔行之后。
    assert!(span.contains(0, 0) && span.contains(0, 1));
    assert!(span.contains(2, 0) && span.contains(2, 1));
    assert!(
        !span.contains(0, 2),
        "矩形选区不该扩到没拖到的第 2 列：{span:?}"
    );

    // 单格里的普通拖选**不是**矩形选区（那是格内选字）
    let p = handle
        .read_with(&vis, |e, _| cell_point_at(e, 1, 2, 0.1))
        .unwrap()
        .expect("应画出了单元格");
    let q = handle
        .read_with(&vis, |e, _| cell_point_at(e, 1, 2, 0.9))
        .unwrap()
        .expect("应画出了单元格");
    vis.simulate_mouse_down(p, gpui::MouseButton::Left, Default::default());
    draw(&mut vis);
    vis.simulate_mouse_move(q, gpui::MouseButton::Left, Default::default());
    draw(&mut vis);
    vis.simulate_mouse_up(q, gpui::MouseButton::Left, Default::default());
    draw(&mut vis);
    assert!(
        handle
            .read_with(&vis, |e, _| e.doc.table_selection())
            .unwrap()
            .is_none(),
        "同一格里的拖选是格内选字，不应变成整格矩形选区"
    );
}

/// **括号边界**：表格里逗号分隔的方括号（`[a]` 之类）在普通文本里会被
/// 当成「跨行选中的括号」，但矩形选区必须只认格子。这条同时保证
/// `Document::table_selection()` 在「选区从表格拖到表格外」时返回 `None`，
/// 从而退回普通线性选区。
#[gpui::test]
fn a_selection_running_out_of_the_table_stays_a_linear_selection(cx: &mut TestAppContext) {
    let src = "| 列甲 | 列乙 |\n| --- | --- |\n| 1 | 2 |\n\n尾段文字\n";
    let (mut vis, handle) = editor_with(cx, src);
    let in_cell = handle
        .read_with(&vis, |e, _| cell_center(e, 1, 0))
        .unwrap()
        .expect("应画出了单元格");
    let outside = handle
        .read_with(&vis, |e, _| {
            e.rows
                .iter()
                .find(|r| !r.is_table() && !r.lines.is_empty())
                .map(|r| gpui::point(px(r.box_.text_left + 2.0), px(r.box_.y_top + 2.0)))
        })
        .unwrap()
        .expect("应画出了表格外的行");
    vis.simulate_mouse_down(in_cell, gpui::MouseButton::Left, Default::default());
    draw(&mut vis);
    vis.simulate_mouse_move(outside, gpui::MouseButton::Left, Default::default());
    draw(&mut vis);
    vis.simulate_mouse_up(outside, gpui::MouseButton::Left, Default::default());
    draw(&mut vis);
    assert!(
        handle
            .read_with(&vis, |e, _| e.doc.table_selection())
            .unwrap()
            .is_none(),
        "拖到表格外必须是普通线性选区，不能是矩形选区"
    );
    assert!(
        !handle
            .read_with(&vis, |e, _| e.doc.selection())
            .unwrap()
            .is_empty(),
        "拖选本身仍然要产生选区"
    );
}

/// **编辑之后焦点不能残留成过期坐标。**
///
/// `TableFocus` 里存的是字节区间，在表格上方插入文字会让整张表后移。
/// `after_edit` 必须把它清掉，让「当前格」回退到现算（光标所在格）。
#[gpui::test]
fn editing_clears_the_stored_table_focus_so_it_cannot_go_stale(cx: &mut TestAppContext) {
    let src = "| 列甲 | 列乙 |\n| --- | --- |\n| 1 | 2 |\n";
    let (mut vis, handle) = editor_with(cx, src);
    let p = handle
        .read_with(&vis, |e, _| cell_center(e, 1, 1))
        .unwrap()
        .expect("应画出了单元格");
    vis.simulate_click(p, Default::default());
    draw(&mut vis);
    assert!(
        handle
            .read_with(&vis, |e, _| e.table_focus.is_some())
            .unwrap(),
        "点击之后应有焦点格"
    );
    handle
        .update(&mut vis, |e, _w, cx| {
            // 在表格**内部**（第二行的第二个字后面）插一个字符：
            // 整张表后面的偏移都会变，存下来的焦点区间立刻过期，
            // 但光标仍然落在这一格里 —— 正好能验「清掉 + 现算」两条。
            let at = e.doc.selection().head;
            e.doc.replace(at, at, "x");
            e.after_edit(cx);
            assert!(
                e.table_focus.is_none(),
                "编辑后必须清掉存下来的焦点区间，否则它是过期坐标"
            );
        })
        .unwrap();
    draw(&mut vis);
    // 回退到现算：光标仍在第 1 格，所以焦点格依然是第 1 格
    let f = handle
        .read_with(&vis, |e, _| e.table_focus())
        .unwrap()
        .expect("光标仍在格内，应能现算出焦点");
    assert_eq!(f.1, 1, "编辑后焦点应回退到光标所在格");
}
