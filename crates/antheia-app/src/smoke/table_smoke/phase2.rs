//! 表格交互第二阶段：结构快捷键、右键菜单、面板中的表格命令、TSV 剪贴板与插入加号。

use super::*;

// ──────────────────────────────────────────────────────
//  表格交互第二阶段：键位、右键菜单、命令面板、制表符剪贴板
// ──────────────────────────────────────────────────────

const GRID: &str = "| A | B |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n\n尾段。\n";

fn source_of(vis: &mut VisualTestContext, handle: &gpui::WindowHandle<Editor>) -> String {
    handle.read_with(vis, |e, _| e.doc.text()).unwrap()
}

fn position_of(vis: &mut VisualTestContext, handle: &gpui::WindowHandle<Editor>) -> Option<(usize, usize)> {
    handle.read_with(vis, |e, _| e.doc.table_position()).unwrap()
}

/// 每个表格键位：结构改对、光标落在逻辑上的那一格、一次撤销整步退回。
#[gpui::test]
fn table_shortcuts_edit_structure_keep_the_caret_and_undo_in_one_step(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, GRID);
    for (keys, cell, expect) in [
        ("ctrl-enter", (2, 0), "| 1 | 2 |\n|  |  |\n| 3 | 4 |"),
        ("ctrl-shift-enter", (1, 0), "| --- | --- |\n|  |  |\n| 1 | 2 |"),
        ("alt-down", (2, 0), "| 3 | 4 |\n| 1 | 2 |"),
        ("alt-right", (1, 1), "| B | A |"),
        ("ctrl-alt-right", (1, 1), "| A |  | B |"),
        ("ctrl-alt-left", (1, 0), "|  | A | B |"),
        ("ctrl-alt-backspace", (1, 0), "| B |\n| --- |\n| 2 |"),
        ("ctrl-shift-backspace", (1, 0), "| --- | --- |\n| 3 | 4 |"),
        ("ctrl-alt-r", (1, 0), "| ---: | --- |"),
        ("ctrl-alt-c", (1, 0), "| :---: | --- |"),
        ("ctrl-alt-l", (1, 0), "| :--- | --- |"),
    ] {
        handle
            .update(&mut vis, |e, _w, _cx| assert!(caret_in_cell(e, 1, 0)))
            .unwrap();
        draw(&mut vis);
        vis.simulate_keystrokes(keys);
        draw(&mut vis);
        let src = source_of(&mut vis, &handle);
        assert!(src.contains(expect), "{keys}: {src}");
        assert_eq!(position_of(&mut vis, &handle), Some(cell), "{keys}: {src}");
        handle.update(&mut vis, |e, _w, _cx| assert!(e.doc.undo())).unwrap();
        assert_eq!(source_of(&mut vis, &handle), GRID, "{keys} 应一次撤销整步退回");
    }
    // 表格外这些组合保持原义：Ctrl+Enter 仍是换行，不建行。
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(GRID.len() - 1));
        })
        .unwrap();
    vis.simulate_keystrokes("ctrl-enter");
    assert_eq!(source_of(&mut vis, &handle), format!("{GRID}\n"));
}

/// Esc 逐级：格内 → 整格 → 整张表；Ctrl+A 再往上到全文；整表选中后 Delete 删表。
#[gpui::test]
fn escape_and_ctrl_a_expand_cell_then_table_and_delete_removes_the_table(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, GRID);
    let cell = GRID.find("3 |").unwrap();
    let table = 0..GRID.find("\n尾").unwrap();
    handle
        .update(&mut vis, |e, _w, _cx| assert!(caret_in_cell(e, 2, 0)))
        .unwrap();
    draw(&mut vis);
    let selection = |vis: &mut VisualTestContext| {
        handle.read_with(vis, |e, _| e.doc.selection().range()).unwrap()
    };
    vis.simulate_keystrokes("escape");
    assert_eq!(selection(&mut vis), cell..cell + 1);
    vis.simulate_keystrokes("escape");
    assert_eq!(selection(&mut vis), table);
    draw(&mut vis);
    vis.simulate_keystrokes("escape");
    assert_eq!(selection(&mut vis), table, "Esc 到整表为止");
    vis.simulate_keystrokes("ctrl-a");
    assert_eq!(selection(&mut vis), 0..GRID.len());

    handle
        .update(&mut vis, |e, _w, _cx| assert!(caret_in_cell(e, 2, 0)))
        .unwrap();
    vis.simulate_keystrokes("ctrl-a ctrl-a");
    assert_eq!(selection(&mut vis), table);
    vis.simulate_keystrokes("delete");
    draw(&mut vis);
    assert_eq!(source_of(&mut vis, &handle), "\n尾段。\n");
    vis.simulate_keystrokes("ctrl-z");
    assert_eq!(source_of(&mut vis, &handle), GRID);
}

/// Typora：打一行 `| a | b |` 回车即成表，光标落在第一个数据格。
#[gpui::test]
fn typing_a_pipe_row_then_enter_builds_a_table(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    vis.simulate_input("| 名称 | 数量 |");
    vis.simulate_keystrokes("enter");
    draw(&mut vis);
    assert_eq!(
        source_of(&mut vis, &handle),
        "| 名称 | 数量 |\n| --- | --- |\n|  |  |\n"
    );
    assert_eq!(position_of(&mut vis, &handle), Some((1, 0)));
    vis.simulate_input("苹果");
    vis.simulate_keystrokes("tab");
    vis.simulate_input("3");
    draw(&mut vis);
    assert!(source_of(&mut vis, &handle).contains("| 苹果 | 3 |"));
    assert_eq!(position_of(&mut vis, &handle), Some((1, 1)));
}

/// Ctrl+T 在光标处插入 3×3 表格；光标已在表格里时不嵌套建表。
#[gpui::test]
fn ctrl_t_inserts_a_three_by_three_table(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    vis.simulate_keystrokes("ctrl-t");
    draw(&mut vis);
    let src = source_of(&mut vis, &handle);
    assert_eq!(src, "|  |  |  |\n| --- | --- | --- |\n|  |  |  |\n|  |  |  |\n");
    assert_eq!(position_of(&mut vis, &handle), Some((0, 0)));
    vis.simulate_keystrokes("ctrl-t");
    assert_eq!(source_of(&mut vis, &handle), src);
}

/// 右键一格：光标落进那一格、菜单打开；点一项执行并收起，退场播完后摘掉。
#[gpui::test]
fn right_click_opens_the_table_menu_on_that_cell(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, GRID);
    let p = handle.read_with(&vis, |e, _| cell_center(e, 2, 1).unwrap()).unwrap();
    vis.simulate_mouse_down(p, gpui::MouseButton::Right, Default::default());
    vis.simulate_mouse_up(p, gpui::MouseButton::Right, Default::default());
    draw(&mut vis);
    assert_eq!(position_of(&mut vis, &handle), Some((2, 1)));
    let labels = handle
        .read_with(&vis, |e, _| {
            e.context_menu
                .as_ref()
                .map(|m| {
                    m.entries
                        .iter()
                        .filter_map(|entry| match entry {
                            crate::context_menu::MenuEntry::Item { label, shortcut, enabled, .. } => {
                                Some((label.to_string(), shortcut.to_string(), *enabled))
                            }
                            crate::context_menu::MenuEntry::Separator => None,
                        })
                        .collect::<Vec<_>>()
                })
                .expect("右键表格应打开菜单")
        })
        .unwrap();
    assert!(labels.contains(&("在下方插入行".into(), "Ctrl+Enter".into(), true)));
    assert!(labels.contains(&("下移行".into(), "Alt+↓".into(), false)), "末行不能下移");
    assert!(labels.contains(&("右移列".into(), "Alt+→".into(), false)), "末列不能右移");
    assert!(labels.iter().any(|(l, _, _)| l == "删除表格"));

    // 键盘也能用：↓ 选第一项（在上方插入行），Enter 执行。
    vis.simulate_keystrokes("down enter");
    draw(&mut vis);
    assert!(source_of(&mut vis, &handle).contains("| 1 | 2 |\n|  |  |\n| 3 | 4 |"));
    assert_eq!(position_of(&mut vis, &handle), Some((2, 1)), "新行同一列");
    let closing = handle
        .read_with(&vis, |e, _| e.context_menu.as_ref().map(|m| m.closing))
        .unwrap();
    assert_eq!(closing, Some(true), "执行后菜单开始退场");
    cx.executor()
        .advance_clock(crate::motion::MICRO + std::time::Duration::from_millis(20));
    vis.run_until_parked();
    assert!(handle.read_with(&vis, |e, _| e.context_menu.is_none()).unwrap());

    // 表格外右键不弹表格菜单，弹的是正文菜单（剪切 / 复制 / 粘贴 / 全选）。
    let outside = handle
        .read_with(&vis, |e, _| {
            let last = e.rows.last().unwrap();
            gpui::point(px(last.box_.text_left + 4.0), px(last.box_.y_top + 4.0))
        })
        .unwrap();
    vis.simulate_mouse_down(outside, gpui::MouseButton::Right, Default::default());
    draw(&mut vis);
    let labels = handle
        .read_with(&vis, |e, _| {
            e.context_menu.as_ref().map(|m| {
                m.entries
                    .iter()
                    .filter_map(|entry| match entry {
                        crate::context_menu::MenuEntry::Item { label, .. } => Some(label.to_string()),
                        crate::context_menu::MenuEntry::Separator => None,
                    })
                    .collect::<Vec<_>>()
            })
        })
        .unwrap();
    assert_eq!(labels, Some(vec!["剪切".into(), "复制".into(), "粘贴".into(), "全选".into()]));
}

/// 表格命令只在光标位于表格时出现在命令面板里，执行走同一条路径。
#[gpui::test]
fn table_commands_appear_in_the_palette_only_inside_a_table(cx: &mut TestAppContext) {
    use crate::command_palette::{COMMANDS, CommandKind};
    let (mut vis, handle) = editor_with(cx, GRID);
    let table_hits = |vis: &mut VisualTestContext| {
        handle
            .read_with(vis, |e, _| {
                e.palette
                    .filtered("表格")
                    .into_iter()
                    .filter(|&i| matches!(COMMANDS[i].kind, CommandKind::Table(_)))
                    .count()
            })
            .unwrap()
    };
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(GRID.len() - 1));
        })
        .unwrap();
    draw(&mut vis);
    vis.simulate_keystrokes("ctrl-k");
    assert_eq!(table_hits(&mut vis), 0, "表格外不列表格命令");
    vis.simulate_keystrokes("escape");

    handle
        .update(&mut vis, |e, _w, _cx| assert!(caret_in_cell(e, 1, 0)))
        .unwrap();
    draw(&mut vis);
    vis.simulate_keystrokes("ctrl-k");
    assert_eq!(table_hits(&mut vis), 15);
    let index = COMMANDS
        .iter()
        .position(|c| c.kind == CommandKind::Table(TableEdit::InsertColumnAfter))
        .unwrap();
    handle
        .update(&mut vis, |e, window, cx| e.run_palette_command(index, window, cx))
        .unwrap();
    draw(&mut vis);
    assert!(source_of(&mut vis, &handle).contains("| A |  | B |"));
    assert_eq!(position_of(&mut vis, &handle), Some((1, 1)));
}

/// 多格选区复制为制表符文本；制表符文本粘进格子按格铺开并自动补行列。
#[gpui::test]
fn multi_cell_copy_is_tsv_and_tsv_paste_fills_cells(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, GRID);
    handle
        .update(&mut vis, |e, window, cx| {
            e.doc.set_selection_raw(antheia_doc::Selection {
                anchor: GRID.find("1 |").unwrap(),
                head: GRID.find("4 |").unwrap() + 1,
            });
            e.do_copy(&crate::editor::Copy, window, cx);
        })
        .unwrap();
    let copied = vis.update(|_, cx| cx.read_from_clipboard().and_then(|i| i.text()));
    assert_eq!(copied.as_deref(), Some("1\t2\n3\t4"));

    handle
        .update(&mut vis, |e, _w, _cx| assert!(caret_in_cell(e, 2, 1)))
        .unwrap();
    draw(&mut vis);
    vis.update(|_, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("x\ty\r\nz\tw\r\n".into()))
    });
    handle
        .update(&mut vis, |e, window, cx| e.do_paste(&crate::editor::Paste, window, cx))
        .unwrap();
    draw(&mut vis);
    let src = source_of(&mut vis, &handle);
    assert!(
        src.starts_with("| A | B |  |\n| --- | --- | --- |\n| 1 | 2 |  |\n| 3 | x | y |\n|  | z | w |\n"),
        "{src}"
    );
    assert_eq!(position_of(&mut vis, &handle), Some((2, 1)));
    vis.simulate_keystrokes("ctrl-z");
    assert_eq!(source_of(&mut vis, &handle), GRID);
}

/// 悬停表格边缘出现「＋」：左侧槽两行交界 → 插行；下沿两列交界 → 插列。
#[gpui::test]
fn hovering_a_table_edge_offers_a_plus_that_inserts_there(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, GRID);
    let (row_edge, col_edge) = handle
        .read_with(&vis, |e, _| {
            let rows: Vec<_> = e.rows.iter().filter(|r| r.is_table()).collect();
            let header = rows[0];
            let last = rows[rows.len() - 1];
            let first = &last.cells[0];
            (
                gpui::point(px(header.cells[0].x - 11.0), px(header.box_.y_top + header.box_.height)),
                gpui::point(px(first.x + first.width), px(last.box_.y_top + last.box_.height + 6.0)),
            )
        })
        .unwrap();
    let hint_click = |vis: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>, edit: TableEdit| {
        vis.simulate_mouse_move(at, None, Default::default());
        draw(vis);
        let hint = handle
            .read_with(vis, |e, _| e.table_insert_hint)
            .unwrap()
            .expect("边缘应出现「＋」");
        assert_eq!(hint.edit, edit);
        let center = gpui::point(px(hint.x), px(hint.y));
        vis.simulate_mouse_down(center, gpui::MouseButton::Left, Default::default());
        vis.simulate_mouse_up(center, gpui::MouseButton::Left, Default::default());
        draw(vis);
    };
    hint_click(&mut vis, row_edge, TableEdit::InsertRowAfter);
    assert!(source_of(&mut vis, &handle).starts_with("| A | B |\n| --- | --- |\n|  |  |\n| 1 | 2 |"));
    assert_eq!(position_of(&mut vis, &handle), Some((1, 0)));
    vis.simulate_keystrokes("ctrl-z");
    draw(&mut vis);
    assert_eq!(source_of(&mut vis, &handle), GRID);

    hint_click(&mut vis, col_edge, TableEdit::InsertColumnAfter);
    assert!(source_of(&mut vis, &handle).starts_with("| A |  | B |"));
    assert_eq!(position_of(&mut vis, &handle), Some((2, 1)));
}
