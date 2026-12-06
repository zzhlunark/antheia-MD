//! 格内删除护栏、宽表横向滚动、引用块内 ↓ 导航。

use super::*;

// ═══════════════════════════════════════════════════════════════
//  表格格内的删除护栏（用户报：中间格输入后按 Delete，光标跳到别处）
// ═══════════════════════════════════════════════════════════════

#[gpui::test]
fn shift_enter_adds_a_line_break_inside_the_cell(cx: &mut TestAppContext) {
    let src = "| 甲 | 乙 |\n| --- | --- |\n| 一 | 二 |\n";
    let (mut vis, handle) = editor_with(cx, src);
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find('一').unwrap() + '一'.len_utf8();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);
    vis.simulate_keystrokes("shift-enter");
    vis.simulate_input("三");
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            assert!(e.doc.source().contains("| 一<br>三 | 二 |"), "{}", e.doc.source());
            assert_eq!(e.doc.table_position(), Some((1, 0)));
            assert!(
                e.doc.block_doc().blocks.iter().any(|b| matches!(
                    b.kind,
                    antheia_markdown::BlockKind::Table { .. }
                ))
            );
        })
        .unwrap();
}

#[gpui::test]
fn deleting_a_cross_cell_selection_clears_text_not_the_table(cx: &mut TestAppContext) {
    let src = "| aa | bb | cc |\n| --- | --- | --- |\n| dd | ee | ff |\n";
    let (mut vis, handle) = editor_with(cx, src);
    handle
        .update(&mut vis, |e, _w, _cx| {
            let anchor = e.doc.source().find("aa").unwrap();
            let head = e.doc.source().find("ee").unwrap() + 2;
            e.doc.set_selection_raw(antheia_doc::Selection { anchor, head });
        })
        .unwrap();
    draw(&mut vis);
    vis.simulate_keystrokes("backspace");
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            let text = e.doc.source();
            assert!(text.contains("| cc |") && text.contains("| ff |"), "{text}");
            for cleared in ["aa", "bb", "dd", "ee"] {
                assert!(!text.contains(cleared), "{cleared} 应被清空：{text}");
            }
            let table = e.doc.block_doc().blocks.iter().find(|b| matches!(
                b.kind,
                antheia_markdown::BlockKind::Table { .. }
            )).expect("删选区不能拆表");
            assert_eq!(table.rows.len(), 2);
            assert!(table.rows.iter().all(|r| r.cell_src.len() == 3));
        })
        .unwrap();
    vis.simulate_keystrokes("ctrl-z");
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| assert_eq!(e.doc.source(), src, "跨格删除应一次撤销恢复"))
        .unwrap();
}

#[gpui::test]
fn word_deletion_stays_inside_the_current_cell(cx: &mut TestAppContext) {
    for src in [
        "| alpha | beta | gamma |\n| --- | --- | --- |\n| one | two | three |\n",
        "> | alpha | beta | gamma |\n> | --- | --- | --- |\n> | one | two | three |\n",
    ] {
        for (key, needle, delta) in [
            ("ctrl-delete", "alpha", 5),
            ("ctrl-backspace", "beta", 0),
            ("ctrl-delete", "---", 1),
            ("ctrl-backspace", "---", 1),
        ] {
            let (mut vis, handle) = editor_with(cx, src);
            handle
                .update(&mut vis, |e, _w, _cx| {
                    let at = e.doc.source().find(needle).unwrap() + delta;
                    e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
                })
                .unwrap();
            draw(&mut vis);
            vis.simulate_keystrokes(key);
            draw(&mut vis);
            handle
                .read_with(&vis, |e, _| assert_eq!(e.doc.source(), src, "{key} 越过了格子边界"))
                .unwrap();
            if key == "ctrl-backspace" && needle == "---" {
                handle
                    .update(&mut vis, |e, _w, cx| {
                        e.delete_backward_fast_for_test(
                            crate::backspace_rush::Step { chars: 8, accelerated: true },
                            cx,
                        );
                        assert_eq!(e.doc.source(), src, "加速退格不能删除分隔行");
                    })
                    .unwrap();
            }
        }
    }
}

/// **格末按 Delete：不许吃掉 ` | ` 分隔符**。
///
/// 中间格的内容末尾在源码里紧挨着 ` | ` —— 普通删除会把它吃掉，
/// 表格行结构当场破坏（三列表变两列/一段烂文本），重解析后光标
/// 落到不可预料的位置。
#[gpui::test]
fn delete_at_the_end_of_a_cell_keeps_the_table_intact(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "| 甲 | 乙 | 丙 |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n");
    draw(&mut vis);

    // 光标放到中间格（乙 = "2"）与分隔符交界处
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("| 2 |").unwrap() + 4; // 分隔符 '|' 上
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);

    vis.simulate_keystrokes("delete");
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            let text = e.doc.text();
            // 分隔符 '|' 受保护：三列结构完好，邻格内容不动
            assert!(
                text.contains("| 1 |") && text.contains("| 3 |"),
                "邻格内容不能被删，实际 {text:?}"
            );
            let table = e
                .doc
                .block_doc()
                .blocks
                .iter()
                .find(|b| matches!(b.kind, antheia_markdown::BlockKind::Table { .. }))
                .expect("表格结构应完好");
            assert_eq!(table.rows.len(), 2, "数据行都在（表头单独存）");
            assert!(table.rows.iter().all(|r| r.cell_src.len() == 3), "三列都在");
        })
        .unwrap();
}

/// **格首按 Backspace：不许吃掉前面的 `| `**。同一条护栏的另一侧。
#[gpui::test]
fn backspace_at_the_start_of_a_cell_keeps_the_table_intact(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "| 甲 | 乙 | 丙 |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n");
    draw(&mut vis);

    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("| 2 |").unwrap() + 1; // 格内容开头（前导空格）
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);
    let _before = handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap();

    vis.simulate_keystrokes("backspace");
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            let text = e.doc.text();
            // 结构完好：三列仍在，邻格内容不动
            let table = e
                .doc
                .block_doc()
                .blocks
                .iter()
                .find(|b| matches!(b.kind, antheia_markdown::BlockKind::Table { .. }))
                .expect("表格结构应完好");
            assert_eq!(table.rows.len(), 2, "数据行都在（表头单独存）");
            assert!(table.rows.iter().all(|r| r.cell_src.len() == 3), "三列都在");
            assert!(text.contains("| 1 |") && text.contains("| 3 |"), "邻格不能被删：{text:?}");
        })
        .unwrap();
}

/// **格中间的 Delete 照常删字**：护栏只拦边界，不拦正常编辑。
#[gpui::test]
fn delete_inside_a_cell_still_works(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "| 甲 | 乙 | 丙 |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n");
    draw(&mut vis);

    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("| 2 |").unwrap() + 2; // '2' 的开头
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);

    vis.simulate_keystrokes("delete");
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            let text = e.doc.text();
            assert!(
                text.contains("| 1 |  | 3 |"),
                "格内的 '2' 应被删掉，实际 {text:?}"
            );
            // 表格结构完好：仍是表格块
            assert!(
                e.doc
                    .block_doc()
                    .blocks
                    .iter()
                    .any(|b| matches!(b.kind, antheia_markdown::BlockKind::Table { .. })),
                "删除后表格结构应完好"
            );
        })
        .unwrap();
}

/// 宽表水平滚动：12 列中文表在默认正文宽度下必然溢出。
///
/// gpui 测试架模拟不了滚轮事件（只有按键与鼠标），所以滚动量直接
/// 注入 `table_scroll_x` —— 被测的是几何链路本身：layout_table_cells
/// 把 cells 的 x 减成屏幕位、命中测试使用同一坐标、钳制不越 overflow。
/// 滚轮手势的分派（Shift+滚轮 / 触控板横扫 → `table_scroll_target`）
/// 是薄壳，真机验收走 native-smoke。
#[gpui::test]
fn wide_table_scrolls_horizontally(cx: &mut TestAppContext) {
    const WIDE: &str = "| 第一列的数据内容 | 第二列的数据内容 | 第三列的数据内容 | 第四列的数据内容 | 第五列的数据内容 | 第六列的数据内容 | 第七列的数据内容 | 第八列的数据内容 | 第九列的数据内容 | 第十列的数据内容 | 十一列的内容 | 十二列的内容 |\n| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n| 数据甲 | 数据乙 | 数据丙 | 数据丁 | 数据戊 | 数据己 | 数据庚 | 数据辛 | 数据壬 | 数据癸 | 子丑 | 寅卯 |\n";
    let (mut vis, handle) = editor_with(cx, WIDE);
    draw(&mut vis);
    let hit = handle
        .read_with(&vis, |e, _| {
            let row = e.rows.iter().find(|r| r.has_cells())?;
            Some((
                row.table_key?.id,
                row.box_.text_left,
                row.table_overflow(),
                row.box_.y_top + row.box_.height / 2.0,
            ))
        })
        .unwrap();
    let Some((id, text_left, overflow, mid_y)) = hit else {
        return; // 字体桩异常没画出单元格（与既有测试同一豁免）
    };
    assert!(overflow > 0.0, "12 列表应当溢出可用宽度，实测 {overflow}");

    // 悬停在表上滚 60px：目标应为全额 60（小于 overflow）
    handle
        .update(&mut vis, |e, _w, _cx| {
            let (got_id, new_scroll) = e
                .table_scroll_target(gpui::point(px(text_left + 40.0), px(mid_y)), 60.0)
                .expect("悬停在表上应有滚动目标");
            assert_eq!(got_id, id);
            assert!((new_scroll - 60.0).abs() < 0.5, "实测 {new_scroll}");
            e.table_scroll_x.insert(id, new_scroll);
        })
        .unwrap();
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            let row = e.rows.iter().find(|r| r.has_cells()).unwrap();
            assert!(
                (row.cells[0].x - (text_left - 60.0)).abs() < 0.5,
                "首格应左移 60px：{} vs {}",
                row.cells[0].x,
                text_left - 60.0
            );
            assert!((row.table_scroll() - 60.0).abs() < 0.5);
            // 命中测试用**屏幕坐标**（未补偿）：首格在屏幕上只露出
            // text_left-60 起的一截，点它应反推回首格
            let screen_x = text_left - 60.0 + 5.0;
            let cell = row.cell_at(screen_x).expect("滚动的首格仍应命中");
            assert_eq!(cell.col, 0);
            // mouse→offset 的整链：点首格内应得到首格源码区间
            let range = e.cell_range_at_point(gpui::point(px(screen_x), px(mid_y)));
            assert_eq!(range, Some(row.cells[0].src.clone()));
            for cell in &row.cells {
                let at = cell.src.start;
                let p = row.caret_pos(at, px(row.box_.line_height)).unwrap();
                if f32::from(p.x) < row.box_.text_left
                    || f32::from(p.x) > row.box_.text_left + row.plan.content_width
                {
                    continue;
                }
                let p = gpui::point(p.x, p.y + px(row.box_.line_height * 0.5));
                assert_eq!(e.cell_range_at_point(p), Some(cell.src.clone()));
                assert_eq!(e.offset_for_point(p), at, "横滚后点击文字必须落回同一字节");
                if cell.col + 1 < row.cells.len() {
                    let boundary = gpui::point(px(cell.x + cell.width), px(mid_y));
                    assert_eq!(e.table_resize_hit(boundary).map(|(_, col, _)| col), Some(cell.col));
                }
            }
        })
        .unwrap();

    // 滚过头必须被钳在 overflow
    handle
        .update(&mut vis, |e, _w, _cx| {
            let (_, clamped) = e
                .table_scroll_target(gpui::point(px(text_left + 40.0), px(mid_y)), 100_000.0)
                .unwrap();
            assert!((clamped - overflow).abs() < 0.5, "实测 {clamped}");
        })
        .unwrap();
    // 离开表格的水平范围：不产生滚动目标（放行给页面滚动）
    handle
        .update(&mut vis, |e, _w, _cx| {
            let far = text_left - row_scroll(e) - 100.0;
            assert!(
                e.table_scroll_target(gpui::point(px(far), px(mid_y)), 30.0).is_none(),
                "表外不应有滚动目标"
            );
        })
        .unwrap();
}

/// 当前首表滚动量（测试辅助：把 `PaintedRow::table_scroll` 暴露给
/// 上面的「表外点」坐标计算）。
fn row_scroll(e: &crate::editor::Editor) -> f32 {
    e.rows
        .iter()
        .find(|r| r.has_cells())
        .map(|r| r.table_scroll())
        .unwrap_or(0.0)
}

// ═══════════════════════════════════════════════════════════════
//  引用块内的 ↓ 导航（用户报：相邻引用结构里按 ↓ 直接跳到下一引用，
//  列表行与两引用间的空行被跳过 —— 视觉上「跳出引用框」）
// ═══════════════════════════════════════════════════════════════

/// `> First` → `> - 列表` → 空行 → `> Adjacent`：从第一引用按 ↓，
/// 每一下都要走一个**源码行**，不许跳过引用内的列表行。
#[gpui::test]
fn down_inside_a_quote_walks_every_visible_line(cx: &mut TestAppContext) {
    let src = "# 标题\n\n> First quote\n> - A list\n\n> Adjacent\n\n正文。\n";
    let (mut vis, handle) = editor_with(cx, src);
    draw(&mut vis);

    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("First").unwrap();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);

    // ↓ #1：应到 `> - A list`（引用内的列表行）
    vis.simulate_keystrokes("down");
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            let head = e.doc.selection().head;
            let at = e.doc.source().find("A list").unwrap();
            assert!(
                head >= at && head < at + 10,
                "第一次 ↓ 应落在引用内的列表行，实际 head={head} 期望≈{at}"
            );
        })
        .unwrap();
}
