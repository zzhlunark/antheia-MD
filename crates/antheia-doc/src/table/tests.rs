//! 表格单元测试：跨行删除、插行 / 结构编辑与撤销、Tab / 回车、引用表格，以及任务框切换。

use super::*;
use antheia_layout::LayoutParams;

#[test]
fn delete_across_the_last_row_without_a_final_pipe_or_newline() {
    let source = "| A | B |\n| --- | --- |\n甲 | 乙";
    let mut doc = Document::new(source, LayoutParams::default());
    doc.set_selection_raw(Selection {
        anchor: source.find('甲').unwrap(),
        head: source.len(),
    });
    assert!(doc.delete_forward());
    assert_eq!(doc.source(), "| A | B |\n| --- | --- |\n|  |  |");
    assert!(doc.table_position().is_some());
    assert!(doc.undo());
    assert_eq!(doc.source(), source);
}

/// **新开一行之后，光标必须落在第一格里，且打字不能破坏表格格式。**
///
/// 用户原话：「利用回车再加一行，那么这时候我在第一格输入，
/// 会自动跳到第二格」。
///
/// 根因：`edit_table` 重建表格后把光标设到 `cell.start`，但
/// `cell_src` 的两端**含边界空格**（`|  |  |` 里第一格是 `"  "`），
/// 所以 `cell.start` 是 `|` 紧后面那一位。第一个字插进去就变成
/// `|X  |  |`，`| ` 的格式被破坏，重新解析后列边界全变。
#[test]
fn insert_row_after_puts_caret_at_a_writable_position_in_column_zero() {
    let mut d = Document::new(
        "| 列 A | 列 B |\n| --- | --- |\n| 1 | 2 |\n",
        LayoutParams::default(),
    );
    // 光标放到最后一行第一格（`| 1 |` 里的 `1`）
    let at = d.source().find("| 1 |").unwrap() + 2;
    d.set_selection_raw(Selection::caret(at));
    assert_eq!(d.table_position(), Some((1, 0)), "前置条件：光标在数据行第一格");

    // 在最后一行按回车 → 新开一行
    assert!(d.table_newline());
    assert_eq!(
        d.source(),
        "| 列 A | 列 B |\n| --- | --- |\n| 1 | 2 |\n|  |  |\n",
        "应当新开一行空行"
    );

    // 新行建好之后，光标所在格必须是第一列
    assert_eq!(
        d.table_position(),
        Some((2, 0)),
        "新行的光标必须在第一格。源码: {:?}",
        d.source()
    );

    // 输入一个字：必须进第一格，且不破坏 `| ` 格式
    d.insert("X");
    assert_eq!(
        d.source(),
        "| 列 A | 列 B |\n| --- | --- |\n| 1 | 2 |\n| X |  |\n",
        "输入的字必须进第一格，且表格格式完好"
    );
    assert_eq!(d.table_position(), Some((2, 0)), "打字后仍在第一格");
}

/// 已有内容的格子里新开行，光标同样要落在干净位置。
#[test]
fn insert_row_before_does_not_break_the_row_format() {
    let mut d = Document::new(
        "| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n",
        LayoutParams::default(),
    );
    let at = d.source().find("| 甲 |").unwrap() + 2;
    d.set_selection_raw(Selection::caret(at));
    assert!(d.edit_table(TableEdit::InsertRowBefore));
    d.insert("Z");
    // 只在空格表头上面插行时，新行成为表头（分隔行仍在第二行）。
    // 这里只关心「光标位置能干净写字」，格式细节不是本测试的目标。
    assert_eq!(
        d.source(),
        "| Z |  |\n| --- | --- |\n| 甲 | 乙 |\n| 1 | 2 |\n",
        "插行后光标所在格必须能干净地写字"
    );
}
fn doc() -> Document {
    let mut d = Document::new(
        "| head | value |\n| --- | ---: |\n| a\\|b | **two** |\n",
        LayoutParams::default(),
    );
    d.set_selection_raw(Selection::caret(d.source().find("a\\|b").unwrap()));
    d
}
#[test]
fn structural_edits_preserve_content_and_are_one_undo() {
    for edit in [
        TableEdit::InsertRowBefore,
        TableEdit::InsertRowAfter,
        TableEdit::DeleteRow,
        TableEdit::InsertColumnBefore,
        TableEdit::InsertColumnAfter,
        TableEdit::DeleteColumn,
        TableEdit::Align(Align::Center),
    ] {
        let mut d = doc();
        let original = d.text();
        assert!(d.edit_table(edit));
        assert!(d.table_position().is_some());
        d.undo();
        assert_eq!(d.text(), original);
    }
    let mut d = doc();
    d.edit_table(TableEdit::InsertColumnAfter);
    assert!(d.text().contains("a\\|b") && d.text().contains("**two**"));
}
#[test]
fn tab_appends_rows_and_enter_keeps_column() {
    let mut d = doc();
    d.table_tab(false);
    assert_eq!(d.table_position(), Some((1, 1)));
    let old = d.text();
    d.table_tab(false);
    assert_eq!(d.table_position(), Some((2, 0)));
    d.undo();
    assert_eq!(d.text(), old);
    d.set_selection_raw(Selection::caret(d.source().find("value").unwrap()));
    d.table_newline();
    assert_eq!(d.table_position(), Some((1, 1)));
}
#[test]
fn quoted_tables_keep_prefixes_and_crlf() {
    let source = "> | a | b |\r\n> | --- | --- |\r\n> | c | d |\r\n";
    let mut d = Document::new(source, LayoutParams::default());
    d.set_selection_raw(Selection::caret(source.find("c |").unwrap()));
    assert!(d.edit_table(TableEdit::InsertRowAfter));
    assert!(d.text().contains("\r\n> |  |  |"));
    assert_eq!(d.table_position(), Some((2, 0)));
    d.undo();
    assert_eq!(d.text(), source);
}
#[test]
fn nested_tasks_toggle_without_moving_selection() {
    let source = "> - [ ] first\n>   - [X] child\n";
    let mut d = Document::new(source, LayoutParams::default());
    let at = source.find("child").unwrap();
    d.set_selection_raw(Selection::caret(at));
    assert!(d.toggle_task_at(at));
    assert_eq!(d.selection().head, at);
    assert!(d.text().contains("- [ ] child"));
    assert!(d.text().contains("[ ] first"));
    d.undo();
    assert_eq!(d.text(), source);
}

/// 光标在**别处**时勾选另一条，光标必须一动不动。
///
/// 这是用户报的那个「点一下勾选框，光标跳到下一行」。界面层曾经有一份
/// 独立的块级重写实现（按 `block_index` 找到整块源码再整体 `replace`），
/// 那份没有保存/恢复选区 —— 而 `replace` 换了字符会改变文档长度，
/// `Document` 会把光标钳到新长度上，看起来就是「跳到行尾/下一行」。
///
/// 所以这里把「光标在远处」这个条件写死进测试：只在光标就在勾选行上
/// 时测，两份实现都能过，测不出差别。
#[test]
fn toggling_a_task_moves_no_caret() {
    let source = "- [ ] 第一件事\n- [ ] 第二件事\n\n最后一段。\n";
    let mut d = Document::new(source, LayoutParams::default());
    // 光标放在离两条任务都很远的最后一段里
    let caret = source.find("最后").unwrap() + 6;
    d.set_selection_raw(Selection::caret(caret));

    // 勾第一条（光标不在它上面）
    let first = source.find("第一件事").unwrap();
    assert!(d.toggle_task_at(first));
    assert_eq!(d.selection().head, caret, "勾选第一条后光标动了");
    assert!(d.text().contains("- [x] 第一件事"));

    // 再勾第二条
    let second = d.text().find("第二件事").unwrap();
    assert!(d.toggle_task_at(second));
    assert_eq!(d.selection().head, caret, "勾选第二条后光标动了");
    assert!(d.text().contains("- [x] 第二件事"));

    // 撤销也要把光标留住
    d.undo();
    assert_eq!(d.selection().head, caret, "撤销后光标动了");
}

/// 勾选**子任务**不能碰父任务，反之亦然。
///
/// 界面层曾经用「顶层块下标」定位要勾哪一行 —— 而父任务和它的
/// 子任务属于**同一个顶层块**，下标完全一样，于是点子的框、
/// 勾上了父的。这里钉住底层的行为：按行起点定位时必须精确。
#[test]
fn toggling_a_child_leaves_its_parent_alone() {
    let source = "- [ ] parent\n  - [ ] child\n    - [ ] grand\n";
    let mut d = Document::new(source, LayoutParams::default());

    // 点子任务那一行
    assert!(d.toggle_task_at(source.find("child").unwrap()));
    assert_eq!(d.text(), "- [ ] parent\n  - [x] child\n    - [ ] grand\n");

    // 点孙任务那一行
    let grand = d.text().find("grand").unwrap();
    assert!(d.toggle_task_at(grand));
    assert_eq!(
        d.text(),
        "- [ ] parent\n  - [x] child\n    - [x] grand\n"
    );

    // 点父任务那一行
    assert!(d.toggle_task_at(0));
    assert_eq!(
        d.text(),
        "- [x] parent\n  - [x] child\n    - [x] grand\n"
    );
}

/// 父任务已勾选时，点子任务仍然只动子任务。
#[test]
fn a_checked_parent_does_not_absorb_a_child_toggle() {
    let source = "- [x] parent\n  - [ ] child\n";
    let mut d = Document::new(source, LayoutParams::default());
    assert!(d.toggle_task_at(source.find("child").unwrap()));
    assert_eq!(d.text(), "- [x] parent\n  - [x] child\n");
}

/// **光标停在任务行上时，`task_checked` 照样要有值。**
///
/// 这一条是「用鼠标点勾选框，点完光标还在那一行，文字不变灰」的
/// 回归测试。光标行是源码态 —— 标记露出来、`indents` 是空的 ——
/// 但「已勾选」这个事实必须还能读到，否则整行压暗就失效了。
#[test]
fn a_caret_row_still_reports_its_checked_state() {
    let source = "- [x] done\n- [ ] todo\n";
    let mut d = Document::new(source, LayoutParams::default());

    // 光标停在第一条上
    d.set_selection_raw(Selection { anchor: 3, head: 3 });
    let line = &d.layout().lines[0];
    assert!(
        line.indents.is_empty(),
        "光标行应该露出源码、没有装饰标记"
    );
    assert_eq!(line.task_checked, Some(true), "光标行丢了勾选态");

    // 光标移到第二条：第一条不再有装饰，但仍然报已完成
    let caret = source.find("todo").unwrap();
    d.set_selection_raw(Selection { anchor: caret, head: caret });
    let lay = d.layout();
    assert_eq!(lay.lines[0].task_checked, Some(true));
    assert_eq!(lay.lines[1].task_checked, Some(false));
}

/// 普通段落行 `task_checked` 必须是 `None`，不能被误认成未勾选。
///
/// `None` 与 `Some(false)` 的区别很重要：前者根本不画勾选框，
/// 后者要画一个空框。
#[test]
fn a_plain_paragraph_is_not_a_task() {
    let d = Document::new("普通文字\n", LayoutParams::default());
    assert_eq!(d.layout().lines[0].task_checked, None);
}

/// 嵌套任务：每一行报自己的勾选态，父子互不干扰。
#[test]
fn nested_tasks_report_their_own_state() {
    let source = "- [x] parent\n  - [ ] child\n";
    let d = Document::new(source, LayoutParams::default());
    let lay = d.layout();
    assert_eq!(lay.lines[0].task_checked, Some(true));
    assert_eq!(lay.lines[1].task_checked, Some(false));
}

/// 勾选改的是**选区**意义上的光标，所以有选中范围时也要原样保留。
#[test]
fn toggling_a_task_keeps_a_selection() {
    let source = "- [ ] 待办\n\n选中的这段话。\n";
    let mut d = Document::new(source, LayoutParams::default());
    let sel_start = source.find("选中").unwrap();
    let sel_end = source.find("这段话").unwrap() + "这段话".len();
    d.set_selection_raw(Selection {
        anchor: sel_start,
        head: sel_end,
    });
    assert!(d.toggle_task_at(source.find("待办").unwrap()));
    assert_eq!(d.selection().anchor, sel_start);
    assert_eq!(d.selection().head, sel_end);
}
