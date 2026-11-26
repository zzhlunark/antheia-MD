//! 表格操作不崩溃冒烟：遍历光标、逐格打字、Tab / Enter / 退格、结构编辑、拖列宽、视图切换、IME、遍历点击。

use super::*;

#[gpui::test]
fn caret_walks_every_offset_of_a_table_without_panicking(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    let len = handle.read_with(&vis, |e, _| e.doc.len()).unwrap();
    for off in 0..=len {
        handle
            .update(&mut vis, |e, _w, _cx| {
                e.doc.set_selection_raw(antheia_doc::Selection::caret(off));
            })
            .unwrap();
        draw(&mut vis);
        // 绘制之后立即反查：命中测试与活动单元格用的就是这些几何
        handle
            .update(&mut vis, |e, _w, _cx| {
                let _ = e.active_cell();
                let _ = e.doc.table_position();
            })
            .unwrap();
    }
}

#[gpui::test]
fn typing_in_every_table_cell_survives(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    let len = handle.read_with(&vis, |e, _| e.doc.len()).unwrap();
    for ch in ["a", "汉", "|", "`"] {
        for off in 0..=len {
            handle
                .update(&mut vis, |e, _w, cx| {
                    e.doc.set_selection_raw(antheia_doc::Selection::caret(off));
                    e.insert_text(ch, cx);
                })
                .unwrap();
            draw(&mut vis);
            undo_all_in(&mut vis, &handle);
        }
    }
}

#[gpui::test]
fn tab_enter_and_backspace_at_every_offset_survive(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    let len = handle.read_with(&vis, |e, _| e.doc.len()).unwrap();
    for off in 0..=len {
        handle
            .update(&mut vis, |e, _w, _cx| {
                e.doc.set_selection_raw(antheia_doc::Selection::caret(off));
            })
            .unwrap();
        // Tab / Shift+Tab / Enter —— 表格里的三类结构键
        vis.simulate_keystrokes("tab");
        draw(&mut vis);
        vis.simulate_keystrokes("shift-tab");
        draw(&mut vis);
        vis.simulate_keystrokes("enter");
        draw(&mut vis);
        undo_all_in(&mut vis, &handle);
        // 在同一位置向前删除一格（常会把 `|` 删掉，表格解体成段落）
        handle
            .update(&mut vis, |e, _w, cx| {
                e.doc.set_selection_raw(antheia_doc::Selection::caret(off));
                e.backspace(cx);
            })
            .unwrap();
        draw(&mut vis);
        undo_all_in(&mut vis, &handle);
    }
}

#[gpui::test]
fn table_structure_edits_from_every_cell_survive(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    let edits = [
        TableEdit::InsertRowBefore,
        TableEdit::InsertRowAfter,
        TableEdit::DeleteRow,
        TableEdit::InsertColumnBefore,
        TableEdit::InsertColumnAfter,
        TableEdit::DeleteColumn,
        TableEdit::Align(antheia_markdown::Align::Center),
    ];
    for row in 0..3usize {
        for col in 0..2usize {
            for edit in edits {
                handle
                    .update(&mut vis, |e, _w, cx| {
                        if caret_in_cell(e, row, col) && e.doc.edit_table(edit) {
                            e.after_edit(cx);
                        }
                    })
                    .unwrap();
                draw(&mut vis);
                undo_all_in(&mut vis, &handle);
            }
        }
    }
}

#[gpui::test]
fn column_resize_gesture_survives(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    // 用上一帧画出来的真实几何找一条列边界
    let boundary = handle
        .read_with(&vis, |e, _| {
            e.rows.iter().find_map(|row| {
                let a = row.cells.get(0)?;
                Some((
                    px(a.x + a.width),
                    px(row.box_.y_top + row.box_.height / 2.0),
                ))
            })
        })
        .unwrap();
    let Some((x, y)) = boundary else {
        return; // 没画出单元格（字体桩异常），跳过
    };
    let start = gpui::point(x, y);
    handle
        .update(&mut vis, |e, _w, _cx| {
            assert!(e.begin_table_resize(start), "列边界应当命中拖动手势");
        })
        .unwrap();
    for dx in [4.0f32, 20.0, -8.0, 40.0] {
        handle
            .update(&mut vis, |e, _w, cx| {
                e.update_table_resize(gpui::point(x + px(dx), y), cx);
            })
            .unwrap();
        draw(&mut vis);
    }
    handle
        .update(&mut vis, |e, _w, _cx| e.end_table_resize())
        .unwrap();
    draw(&mut vis);
}

#[gpui::test]
fn view_mode_cycles_and_zoom_inside_a_table_survive(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    handle
        .update(&mut vis, |e, _w, _cx| {
            let mut at = None;
            'outer: for block in &e.doc.block_doc().blocks {
                for r in &block.rows {
                    if let Some(cell) = r.cell_src.first() {
                        at = Some(cell.start);
                        break 'outer;
                    }
                }
            }
            if let Some(at) = at {
                e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
            }
        })
        .unwrap();
    for _ in 0..4 {
        vis.simulate_keystrokes("ctrl-e");
        draw(&mut vis);
    }
    vis.simulate_keystrokes("ctrl-=");
    draw(&mut vis);
    vis.simulate_keystrokes("ctrl-0");
    draw(&mut vis);
}

/// 中文输入法的真实时序：组字 → 续组 → 上屏，三步各自渲染一帧。
/// 用户「编辑表格闪退」最常见的路径就是这个 —— 组字期间选区被
/// 强制覆盖成组字串，表格的 gap / cell 几何要跟着变两次。
#[gpui::test]
fn ime_composition_in_every_table_cell_survives(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler as _;
    let (mut vis, handle) = editor_with(cx, SRC);
    let len = handle.read_with(&vis, |e, _| e.doc.len()).unwrap();
    for off in 0..=len {
        handle
            .update(&mut vis, |e, _w, _cx| {
                e.doc.set_selection_raw(antheia_doc::Selection::caret(off));
            })
            .unwrap();
        draw(&mut vis);
        handle
            .update(&mut vis, |e, window, cx| {
                e.replace_and_mark_text_in_range(None, "ni", None, window, cx);
            })
            .unwrap();
        draw(&mut vis);
        handle
            .update(&mut vis, |e, window, cx| {
                e.replace_and_mark_text_in_range(None, "nihao", None, window, cx);
            })
            .unwrap();
        draw(&mut vis);
        // 候选窗定位：组字期间每个候选帧都会问一次
        handle
            .update(&mut vis, |e, window, cx| {
                let _ = e.bounds_for_range(0..2, Default::default(), window, cx);
            })
            .unwrap();
        handle
            .update(&mut vis, |e, window, cx| {
                e.replace_text_in_range(None, "你好", window, cx);
            })
            .unwrap();
        draw(&mut vis);
        undo_all_in(&mut vis, &handle);
    }
}

/// 在**上一帧画出来的几何**上做真实点击 / 拖选 —— 命中测试的
/// `index_for_position` 走的是 gpui 排版结果，桩字体也是真排版。
#[gpui::test]
fn clicks_on_every_painted_point_survive(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    let points: Vec<_> = handle
        .read_with(&vis, |e, _| {
            let mut pts = Vec::new();
            for row in &e.rows {
                let y = px(row.box_.y_top + row.box_.height / 2.0);
                let left = px(row.box_.text_left);
                let right = px(row.box_.text_right());
                for t in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
                    pts.push(gpui::point(left + (right - left) * t, y));
                }
                // 单元格中心（表格行才有）
                for cell in &row.cells {
                    pts.push(gpui::point(px(cell.x + cell.width / 2.0), y));
                }
            }
            pts
        })
        .unwrap();
    for p in points {
        vis.simulate_click(p, Default::default());
        draw(&mut vis);
        // 拖选一两像素，覆盖选区绘制
        vis.simulate_mouse_move(p, gpui::MouseButton::Left, Default::default());
        handle
            .update(&mut vis, |e, _w, _cx| {
                e.handle_release();
            })
            .unwrap();
        draw(&mut vis);
    }
}
