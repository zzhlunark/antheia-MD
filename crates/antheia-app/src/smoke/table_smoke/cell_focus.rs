//! Excel 式表格焦点：点选单元格、格内精确落点、双击 / 三击、Tab 与 Enter 走格。

use super::*;

// ═══════════════════════════════════════════════════════════════
//  Excel 式表格焦点
// ═══════════════════════════════════════════════════════════════
//
// 用户在真机上提的：「表格的焦点可以优化，就和 Excel 的鼠标点击选中一样，
// 并且可以精确到具体的位置」。
//
// 下面这几条覆盖四件事：
// 1. 点某格 → 整格变成当前格、再点另一格焦点转移
// 2. 点格子里的任意 x → 光标落在**那个字符之间**（而不是跳回格首），
//    多字节字符不能被切开
// 3. 双击选格内词、三击选整格
// 4. Tab / Shift+Tab / Enter / ↑↓ 在单元格之间走
//
// 表格几何只从上一帧画出来的 `e.rows` 取 —— 与真机点击走的是同一份数据，
// 所以这里不需要（也不应该）自己再推一遍「格子应该在哪个 x」。

/// **点击选中单元格，再点另一格时焦点转移。**
///
/// 这是 Excel 最核心的一条：点下去那一整格就成为「当前格」，不管点在
/// 格子里的哪个位置（左边缘、中间、右边缘都算这一格）。
#[gpui::test]
fn clicking_a_cell_selects_it_and_clicking_another_moves_the_focus(cx: &mut TestAppContext) {
    let src = "| 列甲 | 列乙 |\n| --- | --- |\n| 一 | 二 |\n| 三 | 四 |\n";
    let (mut vis, handle) = editor_with(cx, src);

    // 第 0 行（表头）、第 1 格
    let p = handle
        .read_with(&vis, |e, _| cell_center(e, 0, 1))
        .unwrap()
        .expect("应画出了表格单元格");
    vis.simulate_click(p, Default::default());
    draw(&mut vis);
    let (ri, ci) = handle
        .read_with(&vis, |e, _| e.table_focus())
        .unwrap()
        .expect("点进表格后应有焦点格");
    assert_eq!(ci, 1, "点的是第 1 行第 1 格");
    let _ = ri;
    let active = handle.read_with(&vis, |e, _| e.active_cell()).unwrap();
    assert_eq!(active.map(|(_, c)| c), Some(1), "当前格高亮应落在第 1 格");

    // 再点第 1 行第 0 格 → 焦点必须转移
    let p = handle
        .read_with(&vis, |e, _| cell_center(e, 1, 0))
        .unwrap()
        .expect("应画出了表格单元格");
    vis.simulate_click(p, Default::default());
    draw(&mut vis);
    let active = handle.read_with(&vis, |e, _| e.active_cell()).unwrap();
    assert_eq!(active.map(|(_, c)| c), Some(0), "焦点应转移到第 0 格");

    // 点在**格子的左边缘**（离左边框 1px）也必须算这一格 ——
    // 早先按「离格子中心最近」判列，点边缘会串到邻格。
    //
    // 「点到哪一格」经 `cell_range_at_point` 单独验：这里**直接调
    // `handle_click`**。原因：`click_count == 1` 才会走「单击放光标」，
    // gpui 的测试窗口 `simulate_click` 恒发 `click_count: 1`，而单击
    // 落在格子**内容之外**（左内边距）本来就会把光标放到格子的字符
    // 边界上 —— 那是命中测试的正常表现，不是「串格」。
    let (col, edge, nearest) = handle
        .read_with(&vis, |e, _| {
            let r = e.rows.iter().filter(|r| r.has_cells()).nth(1)?;
            let c = r.cells.last()?;
            let p = gpui::point(px(c.x + 1.0), px(r.box_.y_top + r.box_.height / 2.0));
            // 再拿一个「真实点出来的字节」做交叉验证
            let off = e.offset_for_point(p);
            Some((c.col, p, r.cell_index_at(off)))
        })
        .unwrap()
        .expect("应画出了单元格");
    assert_eq!(
        nearest,
        Some(col),
        "点格子左边缘时命中测试必须落在这一格（按 x 区间判，不按中心距离）"
    );
    handle
        .update(&mut vis, |e, _w, cx| {
            e.handle_click(edge, false, 1, cx);
        })
        .unwrap();
    draw(&mut vis);
    let active = handle.read_with(&vis, |e, _| e.active_cell()).unwrap();
    assert_eq!(
        active.map(|(_, c)| c),
        Some(col),
        "点格子左边缘也必须选中这一格"
    );
}

/// **精确到具体位置**：点格子里的不同 x，光标应落在不同的字符之间，
/// 并且永远是合法 UTF-8 字符边界（汉字不能被切开）。
#[gpui::test]
fn clicking_inside_a_cell_lands_between_characters(cx: &mut TestAppContext) {
    // 一格里放中文：每个字 3 字节，点偏了就很容易「点中间却跳到格首」
    let src = "| 列甲 | 列乙 |\n| --- | --- |\n| 甲乙丙丁 | 二 |\n";
    let (mut vis, handle) = editor_with(cx, src);

    let mut heads: Vec<usize> = Vec::new();
    for frac in [0.05f32, 0.3, 0.6, 0.95] {
        let p = handle
            .read_with(&vis, |e, _| cell_point_at(e, 1, 0, frac))
            .unwrap()
            .expect("应画出了单元格");
        vis.simulate_click(p, Default::default());
        draw(&mut vis);
        let (head, cell) = handle
            .read_with(&vis, |e, _| (e.doc.selection().head, cell_src(e, 1, 0)))
            .unwrap();
        let cell = cell.expect("第 1 行第 0 格的源码区间");
        // ① 必须落在这一格里（不是跑到隔壁格、也不是跳到文档别处）
        assert!(
            head >= cell.start && head <= cell.end,
            "点 x={frac} 时光标 {head} 不在本格 {cell:?} 内"
        );
        // ② 必须是字符边界 —— 不是就说明把「甲乙丙丁」里的汉字切开了
        let text = handle.read_with(&vis, |e, _| e.doc.source().to_string()).unwrap();
        assert!(
            text.is_char_boundary(head),
            "光标 {head} 不在字符边界上（汉字被切开）"
        );
        heads.push(head);
    }
    // ③ **真的精确到了位置**：从左到右点，光标必须单调右移，
    //    而不是四个位置全跳回格首（那正是改造前的行为）。
    assert!(
        heads.windows(2).all(|w| w[1] >= w[0]),
        "从左到右点，光标应单调右移：{heads:?}"
    );
    assert!(
        heads.first() != heads.last(),
        "点在格内的不同位置应落到不同字符之间，实际都是 {heads:?}"
    );
    // ④ 真正落在字与字之间：格内文字「甲乙丙丁」有 4 个字 + 起点，
    //    最右侧那一击至少要走到第 2 个字之后。
    let cell = handle.read_with(&vis, |e, _| cell_src(e, 1, 0)).unwrap().unwrap();
    assert!(
        *heads.last().unwrap() >= cell.start + "甲乙".len(),
        "点格子右半边应走过至少两个字：head={:?} cell={cell:?}",
        heads.last()
    );
}

/// **双击选格内的词，三击选整格。**
///
/// 表格里**不能**直接套用普通文本的 `word_at` / `line_range`：
/// 表格一行是 `| a | b |`，`line_range` 会把整行（含竖线与邻格）都选进去。
///
/// 这里用 `handle_click(..., clicks, ...)` 直接喂双击/三击次数：gpui 的
/// 测试窗口只会发 `click_count: 1`（没有真实的多击状态机），而
/// `handle_click` 收到的 `clicks` 正是真机上由系统数出来的那个值。
#[gpui::test]
fn double_click_selects_the_word_and_triple_click_selects_the_whole_cell(
    cx: &mut TestAppContext,
) {
    let src = "| 列甲 | 列乙 |\n| --- | --- |\n| alpha beta | 二 |\n";
    let (mut vis, handle) = editor_with(cx, src);

    // ── 双击：选中格内的一个词 ──────────────────────────
    let p = handle
        .read_with(&vis, |e, _| cell_point_at(e, 1, 0, 0.1))
        .unwrap()
        .expect("应画出了单元格");
    handle
        .update(&mut vis, |e, _w, cx| e.handle_click(p, false, 2, cx))
        .unwrap();
    draw(&mut vis);
    let (sel, cell) = handle
        .read_with(&vis, |e, _| (e.doc.selection(), cell_src(e, 1, 0)))
        .unwrap();
    let cell = cell.unwrap();
    assert!(!sel.is_empty(), "双击应选中一个词");
    assert!(
        sel.start() >= cell.start && sel.end() <= cell.end,
        "双击的选区 {:?} 越出了格子 {cell:?}",
        sel.range()
    );
    let picked = handle
        .read_with(&vis, |e, _| e.doc.slice(sel.range()))
        .unwrap();
    assert_eq!(picked, "alpha", "双击应只选中「alpha」这个词：{picked:?}");

    // ── 三击：选中整格 ─────────────────────────────────
    handle
        .update(&mut vis, |e, _w, cx| e.handle_click(p, false, 3, cx))
        .unwrap();
    draw(&mut vis);
    let (sel, cell) = handle
        .read_with(&vis, |e, _| (e.doc.selection(), cell_src(e, 1, 0)))
        .unwrap();
    let cell = cell.unwrap();
    assert_eq!(
        sel.range(),
        cell,
        "三击应选中整个格子（且不含竖线与邻格）"
    );
    // 选中的文本里绝不能出现表格的分隔符 —— 那说明按整行选了
    let picked = handle
        .read_with(&vis, |e, _| e.doc.slice(sel.range()))
        .unwrap();
    assert!(
        !picked.contains('|'),
        "三击选整格不该把竖线选进来：{picked:?}"
    );
}

/// **Tab / Shift+Tab 在单元格之间走，跨行会绕过去。**
#[gpui::test]
fn tab_walks_cells_forward_and_wraps_to_the_next_row(cx: &mut TestAppContext) {
    let src = "| 列甲 | 列乙 | 列丙 |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n| 4 | 5 | 6 |\n";
    let (mut vis, handle) = editor_with(cx, src);

    // 从表头第一格开始
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = cell_src(e, 0, 0).unwrap().start;
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);

    let mut walked: Vec<(usize, usize)> = Vec::new();
    for _ in 0..5 {
        vis.simulate_keystrokes("tab");
        draw(&mut vis);
        let f = handle.read_with(&vis, |e, _| e.table_focus()).unwrap();
        walked.push(f.expect("Tab 之后应仍在表格里"));
    }
    // 三次 Tab 走到本行最后一格，第四次绕到下一行第一格
    let cells: Vec<usize> = walked.iter().map(|(_, c)| *c).collect();
    assert_eq!(cells, vec![1, 2, 0, 1, 2], "Tab 应逐格前进并跨行回绕：{cells:?}");
    // 而且必须跳过 `| --- |` 分隔行（它在 WYSIWYG 里根本不画）
    let rows_seen: Vec<usize> = walked.iter().map(|(r, _)| *r).collect();
    assert_ne!(rows_seen[2], rows_seen[0], "第四次 Tab 应换到下一行");

    // Shift+Tab 原路退回
    vis.simulate_keystrokes("shift-tab");
    draw(&mut vis);
    let f = handle.read_with(&vis, |e, _| e.table_focus()).unwrap();
    assert_eq!(f.map(|(_, c)| c), Some(1), "Shift+Tab 应退回上一格");

    // 行首 Shift+Tab 应绕到**上一行最后一格**。
    //
    // 注意上一行是表头（源码上隔着一条 `| --- |` 分隔行），而分隔行在
    // WYSIWYG 里不画 —— 所以「上一行」必须是**看得见的那一行**，
    // 这正是 `next_table_row` 要跳过分隔行的原因。
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = cell_src(e, 1, 0).unwrap().start;
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
            // 清掉显式焦点，让「当前格」跟着光标现算
            e.table_focus = None;
        })
        .unwrap();
    draw(&mut vis);
    vis.simulate_keystrokes("shift-tab");
    draw(&mut vis);
    let f = handle.read_with(&vis, |e, _| e.table_focus()).unwrap();
    let (row, col) = f.expect("Shift+Tab 后应仍在表格里");
    let last_col = handle.read_with(&vis, |e, _| cell_count(e, 0)).unwrap();
    assert_eq!(col, last_col - 1, "行首 Shift+Tab 应绕到上一行最后一格");
    assert_eq!(row, 0, "绕过去的应是**上一可见表格行**（表头），不是分隔行");
}

/// **Enter 向下走一格；到底再按才新开一行。**
#[gpui::test]
fn enter_moves_down_one_row_and_adds_a_row_at_the_bottom(cx: &mut TestAppContext) {
    let src = "| 列甲 | 列乙 |\n| --- | --- |\n| 1 | 2 |\n";
    let (mut vis, handle) = editor_with(cx, src);
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = cell_src(e, 0, 0).unwrap().start;
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);
    let before_rows = handle
        .read_with(&vis, |e, _| e.rows.iter().filter(|r| r.has_cells()).count())
        .unwrap();

    // 表头 → 数据行（同列）
    vis.simulate_keystrokes("enter");
    draw(&mut vis);
    let f = handle.read_with(&vis, |e, _| e.table_focus()).unwrap();
    assert_eq!(f.map(|(_, c)| c), Some(0), "Enter 应保持在同一列");
    let after_rows = handle
        .read_with(&vis, |e, _| e.rows.iter().filter(|r| r.has_cells()).count())
        .unwrap();
    assert_eq!(after_rows, before_rows, "中途 Enter 不该新增行");

    // 已经最后一行，再 Enter → 新增一行（文档层 `table_newline`）
    vis.simulate_keystrokes("enter");
    draw(&mut vis);
    let text = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
    let now_rows = handle
        .read_with(&vis, |e, _| e.rows.iter().filter(|r| r.has_cells()).count())
        .unwrap();
    assert_eq!(
        now_rows,
        before_rows + 1,
        "最后一格 Enter 应新增一行：text={text:?}"
    );
}
