//! 表格列宽持久化与折行单元格的 ↑ / ↓ 导航。

use super::*;

// ═══════════════════════════════════════════════════════════════
//  表格列宽持久化（BACKLOG F-05）
// ═══════════════════════════════════════════════════════════════

/// **重开文件后，拖好的列宽还在。**
///
/// 完整链路：画一帧（列宽缓存就位）→ 改宽度并落盘 → 新开一个编辑器
/// 打开同一份文件 → 画一帧。第二个编辑器的列宽必须来自磁盘存档
/// （第一列被改成 400px，而自然测量只会给出几十 px 的窄列），
/// 而且块指纹要一致 —— 同一份没改过的表格，`BlockId` 不应不同。
#[gpui::test]
fn column_widths_survive_reopening_the_file(cx: &mut TestAppContext) {
    const SRC: &str = "| 甲 | 乙 | 丙 |\n| --- | --- | --- |\n| 一 | 二 | 三 |\n";
    let path = std::env::temp_dir().join(format!(
        "antheia-f05-{}-{:?}.md",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::write(&path, SRC).unwrap();

    let (mut vis, handle) = editor_with(cx, SRC);
    handle
        .update(&mut vis, |e, _w, cx| {
            e.open_path(path.clone(), cx);
        })
        .unwrap();
    // open_path 的文件读取是异步落地的，不排空的话 path 还没挂上
    vis.run_until_parked();
    draw(&mut vis);
    let (saved_id, saved_widths) = handle
        .update(&mut vis, |e, _w, _cx| {
            let key = *e.table_cols.keys().next().expect("画完一帧应有列宽缓存");
            let id = (key.id.0, key.id.1);
            // 直接把缓存改成「拖过的样子」—— 这正是 update_table_resize
            // 松手时留下的状态；随后的落盘与真实手势共用同一条路径。
            e.table_cols.get_mut(&key).unwrap()[0] = 400.0;
            e.refresh_persisted_table_widths();
            let widths = e.table_cols[&key].clone();
            (id, widths)
        })
        .unwrap();

    // 新开一个编辑器打开同一份文件
    let handle2 = cx.add_window(|_window, cx| Editor::new(cx));
    handle2
        .update(cx, |e, _w, cx| {
            e.open_path(path.clone(), cx);
        })
        .unwrap();
    cx.run_until_parked();
    let mut vis2 = VisualTestContext::from_window(handle2.into(), cx);
    draw(&mut vis2);
    handle2
        .read_with(&vis2, |e, _| {
            assert!(
                !e.table_widths_loaded.is_empty(),
                "打开文件时应把磁盘存档装进来"
            );
            let key = *e.table_cols.keys().next().expect("重开后画一帧应有列宽缓存");
            assert_eq!(
                (key.id.0, key.id.1),
                saved_id,
                "同一份没改过的表格重开后块指纹应一致"
            );
            assert_eq!(
                e.table_cols[&key], saved_widths,
                "重开后的列宽应来自磁盘存档，而不是重新自然测量"
            );
            assert_eq!(e.table_cols[&key][0], 400.0, "拖宽的那一列要保持在 400px");
        })
        .unwrap();
    let _ = std::fs::remove_file(&path);
}

// ═══════════════════════════════════════════════════════════════
//  折行单元格的 ↑/↓ 导航（用户报：格内容两行时 ↓ 既不能换行也不能换格）
// ═══════════════════════════════════════════════════════════════

/// 光标在折行格的第一视觉行，按 ↓ 应到**本格第二视觉行**（不出格）。
#[gpui::test]
fn down_moves_within_a_wrapped_cell_first(cx: &mut TestAppContext) {
    // 单元格内容足够长 → 列宽（约 1/3 视口）内必然折行。
    // NoopTextSystem 每字符 600 单位、字号 16 → 100 字 ≈ 960px，
    // 列宽 ~300px → 折 3 行以上。
    let cell: String = "格内文字。".repeat(60);
    let src = format!("| 甲 | 乙 |\n| --- | --- |\n| {cell} | 短 |\n");
    let (mut vis, handle) = editor_with(cx, &src);
    draw(&mut vis);

    // 把甲列压窄（等价于用户拖列宽）—— 格内容随之折行。
    handle
        .update(&mut vis, |e, _w, _cx| {
            let key = e.rows.iter().find_map(|r| r.table_key).expect("应有表格键");
            e.table_cols.insert(key, vec![300.0, 600.0]);
        })
        .unwrap();
    draw(&mut vis);

    // 光标放进甲列格首
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("格内文字").unwrap();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
            assert!(e.table_vertical_move_available_for_test(), "光标应落在格内");
        })
        .unwrap();
    draw(&mut vis);
    // 确认格子真的折行了（否则测试对象不存在）
    handle
        .read_with(&vis, |e, _| {
            let (ri, ci) = e.table_focus().unwrap();
            let cell = &e.rows[ri].cells[ci];
            assert!(
                cell.visual_lines() >= 2,
                "前置：格内容应折成多行，实际 {} 行",
                cell.visual_lines()
            );
        })
        .unwrap();

    let (cell_range, off0) = handle
        .read_with(&vis, |e, _| {
            let head = e.doc.selection().head;
            let (ri, ci) = e.table_focus().unwrap();
            let row = &e.rows[ri];
            let cell = &row.cells[ci];
            (cell.src.clone(), head)
        })
        .unwrap();

    // 按 ↓：应移动到本格的第二视觉行 —— 仍在同一格内
    vis.simulate_keystrokes("down");
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            let head = e.doc.selection().head;
            assert!(
                cell_range.contains(&head),
                "第一次 ↓ 应留在本格内：{head} 不在 {cell_range:?}"
            );
            assert!(head > off0, "应向下移动：{off0} → {head}");
        })
        .unwrap();

    // 格有 10 个视觉行（60 字 × 列宽 300px ≈ 每行 10 字）。把格内
    // 走完再按一次 ↓：应换到下一行同列格（格内容首）。
    let visuals = handle
        .read_with(&vis, |e, _| {
            let (ri, ci) = e.table_focus().unwrap();
            e.rows[ri].cells[ci].visual_lines()
        })
        .unwrap();
    for _ in 0..visuals {
        vis.simulate_keystrokes("down");
        draw(&mut vis);
    }
    handle
        .read_with(&vis, |e, _| {
            let head = e.doc.selection().head;
            assert!(
                !cell_range.contains(&head),
                "走完格内 {visuals} 行再按 ↓ 应换到下一格：{head} 仍在 {cell_range:?}"
            );
        })
        .unwrap();
}

/// 走完折行格再按 ↓，应落到**下一行同列**格 —— 既有测试只验「离开了
/// 本格」，没验列号：用户报的就是「落到右边的格子」。
#[gpui::test]
fn down_past_a_wrapped_cell_lands_in_the_same_column_below(cx: &mut TestAppContext) {
    let cell: String = "格内文字。".repeat(60);
    let src = format!(
        "| 甲 | 乙 |\n| --- | --- |\n| {cell} | 短 |\n| 底一 | 底二 |\n尾段。\n"
    );
    let (mut vis, handle) = editor_with(cx, &src);
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, _cx| {
            let key = e.rows.iter().find_map(|r| r.table_key).expect("应有表格键");
            e.table_cols.insert(key, vec![300.0, 600.0]);
        })
        .unwrap();
    draw(&mut vis);

    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("格内文字").unwrap();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);

    let wrapped_ri = handle
        .read_with(&vis, |e, _| {
            let (ri, ci) = e.table_focus().unwrap();
            assert_eq!(ci, 0, "前置：光标应在甲列");
            ri
        })
        .unwrap();
    let visuals = handle
        .read_with(&vis, |e, _| {
            let (ri, ci) = e.table_focus().unwrap();
            e.rows[ri].cells[ci].visual_lines()
        })
        .unwrap();
    assert!(visuals >= 2, "前置：格内容应折行，实际 {visuals} 行");

    // 走完格内所有视觉行（visuals - 1 次 ↓，目标列贴格左沿：落点逐个停在
    // 折行点上，按记住的视觉行往下走），再多按一次 ↓：换到下一行**同列**格。
    for _ in 0..visuals {
        vis.simulate_keystrokes("down");
        draw(&mut vis);
    }
    handle
        .read_with(&vis, |e, _| {
            let head = e.doc.selection().head;
            let next_ri = e.rows[wrapped_ri + 1..]
                .iter()
                .position(|r| r.has_cells())
                .map(|i| wrapped_ri + 1 + i)
                .expect("下一可见行应存在");
            let (ri, ci) = e
                .table_focus()
                .unwrap_or_else(|| panic!("↓ 后应在格内，head={head}"));
            assert_eq!(ri, next_ri, "应落到下一可见行");
            assert_eq!(ci, 0, "应落到同列（甲），而不是右边的格子");
            let range = e.rows[ri].cells[ci].src.clone();
            assert!(
                range.contains(&head),
                "光标应在新格内：{head} 不在 {range:?}"
            );
        })
        .unwrap();
}

/// 折行格在**表格最后一行**时，走完格内按 ↓ 应走出表格落到下方段落
/// —— 用户报的「跳到右边的格子」另一个候选路径（`table_vertical_move`
/// 的出表分支走 `move_vertical`）。
#[gpui::test]
fn down_from_the_last_table_row_exits_below_not_sideways(cx: &mut TestAppContext) {
    let cell: String = "格内文字。".repeat(60);
    let src = format!("| 甲 | 乙 |\n| --- | --- |\n| {cell} | 短 |\n尾段。\n");
    let (mut vis, handle) = editor_with(cx, &src);
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, _cx| {
            let key = e.rows.iter().find_map(|r| r.table_key).expect("应有表格键");
            e.table_cols.insert(key, vec![300.0, 600.0]);
        })
        .unwrap();
    draw(&mut vis);

    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("格内文字").unwrap();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);

    let visuals = handle
        .read_with(&vis, |e, _| {
            let (ri, ci) = e.table_focus().unwrap();
            e.rows[ri].cells[ci].visual_lines()
        })
        .unwrap();

    for _ in 0..=visuals {
        vis.simulate_keystrokes("down");
        draw(&mut vis);
    }
    handle
        .read_with(&vis, |e, _| {
            let head = e.doc.selection().head;
            let tail = e.doc.source().find("尾段").unwrap();
            assert!(
                head >= tail,
                "走完最后一行的折行格再按 ↓ 应走出表格到下方段落，实际 head={head} < {tail}"
            );
        })
        .unwrap();
}

/// ↑ 在折行格的第一视觉行按下去，应走到上一行同列格。
#[gpui::test]
fn up_at_the_top_of_a_wrapped_cell_moves_to_the_previous_row(cx: &mut TestAppContext) {
    let cell: String = "格内文字。".repeat(60);
    let src = format!("| 甲 | 乙 |\n| --- | --- |\n| 短 | {cell} |\n| 短2 | 短3 |\n");
    let (mut vis, handle) = editor_with(cx, &src);
    draw(&mut vis);

    // 光标放进乙列（折行格）的中间偏后位置
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("格内文字").unwrap() + 30;
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);

    vis.simulate_keystrokes("up");
    vis.simulate_keystrokes("up");
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            let head = e.doc.selection().head;
            let src = e.doc.source();
            // 走到上一行了：甲列格内容（"短"）之前的表头/上一行区域
            assert!(
                head < src.find("格内文字").unwrap(),
                "↑ 应走出折行格到上一行，实际 {head}"
            );
        })
        .unwrap();
}
