//! 表格交互：管道行转表格、选区逐级扩展、TSV 复制粘贴、结构编辑后光标留在逻辑格。

use super::*;
use antheia_layout::LayoutParams;

const TABLE: &str = "| 列 A | 列 B |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n";

fn doc_at(source: &str, needle: &str) -> Document {
    let mut d = Document::new(source, LayoutParams::default());
    d.set_selection_raw(Selection::caret(source.find(needle).unwrap()));
    d
}

#[test]
fn a_pipe_line_becomes_a_table_with_the_caret_in_the_first_body_cell() {
    let source = "前文\n\n| a | b |";
    let mut d = Document::new(source, LayoutParams::default());
    d.set_selection_raw(Selection::caret(source.len()));
    assert!(d.pipe_line_to_table());
    assert_eq!(d.source(), "前文\n\n| a | b |\n| --- | --- |\n|  |  |\n");
    assert_eq!(d.table_position(), Some((1, 0)));
    d.insert("X");
    assert!(d.source().contains("\n| X |  |\n"), "{}", d.source());
    d.undo();
    d.undo();
    assert_eq!(d.source(), source, "建表是一个撤销步");
}

#[test]
fn a_pipe_line_keeps_following_text_out_of_the_table_and_quotes_keep_their_prefix() {
    let source = "|a|b|\n后文\n";
    let mut d = Document::new(source, LayoutParams::default());
    d.set_selection_raw(Selection::caret(5));
    assert!(d.pipe_line_to_table());
    assert_eq!(d.source(), "| a | b |\n| --- | --- |\n|  |  |\n\n后文\n");
    assert_eq!(d.table_position(), Some((1, 0)));

    let source = "> | 甲 | 乙 |\n";
    let mut d = Document::new(source, LayoutParams::default());
    d.set_selection_raw(Selection::caret(source.len() - 1));
    assert!(d.pipe_line_to_table());
    assert_eq!(d.source(), "> | 甲 | 乙 |\n> | --- | --- |\n> |  |  |\n");
    assert_eq!(d.table_position(), Some((1, 0)));
}

#[test]
fn pipes_in_code_or_mid_line_are_left_alone() {
    for (source, at) in [
        ("```\n| a | b |\n```\n", 13),
        ("a | b |\n", 7),
        ("| a | b |\n", 3),
        ("| \\|\n", 4),
    ] {
        let mut d = Document::new(source, LayoutParams::default());
        d.set_selection_raw(Selection::caret(at));
        assert!(!d.pipe_line_to_table(), "{source:?}");
        assert_eq!(d.source(), source);
    }
}

#[test]
fn selection_expands_cell_then_table_then_document() {
    let source = format!("前\n\n{TABLE}\n后\n");
    let mut d = doc_at(&source, "3 |");
    let cell = source.find("3 |").unwrap();
    let table = source.find("| 列").unwrap()..source.find("\n后").unwrap();
    assert!(d.expand_table_selection(false));
    assert_eq!(d.selection().range(), cell..cell + 1);
    assert!(d.expand_table_selection(false));
    assert_eq!(d.selection().range(), table);
    assert_eq!(d.table_position(), Some((0, 0)), "整表选中时头仍在表内");
    assert!(!d.expand_table_selection(false), "Esc 到整表为止");
    assert!(d.expand_table_selection(true));
    assert_eq!(d.selection().range(), 0..source.len());
    // 整表选中后 Delete 删掉整张表。
    let mut d = doc_at(&source, "3 |");
    d.expand_table_selection(false);
    d.expand_table_selection(false);
    assert!(d.delete_selected_table());
    assert!(!d.source().contains('|'), "{}", d.source());
    d.undo();
    assert_eq!(d.source(), source);
}

#[test]
fn a_rectangular_selection_copies_as_tsv_and_tsv_pastes_into_cells() {
    let mut d = Document::new(TABLE, LayoutParams::default());
    d.set_selection_raw(Selection {
        anchor: TABLE.find("1 |").unwrap(),
        head: TABLE.find("4 |").unwrap() + 1,
    });
    assert_eq!(d.table_selection_tsv().as_deref(), Some("1\t2\n3\t4"));
    d.set_selection_raw(Selection::caret(TABLE.find("4 |").unwrap()));
    assert_eq!(d.table_selection_tsv(), None);

    let mut d = doc_at(TABLE, "4 |");
    assert!(d.paste_table_grid("x\ty|z\tw\np\tq\n"));
    assert_eq!(
        d.source(),
        "| 列 A | 列 B |  |  |\n| --- | --- | --- | --- |\n| 1 | 2 |  |  |\n| 3 | x | y\\|z | w |\n|  | p | q |  |\n"
    );
    assert_eq!(d.table_position(), Some((2, 1)), "光标留在粘贴起点那一格");
    d.undo();
    assert_eq!(d.source(), TABLE, "粘贴是一个撤销步");
    assert!(!d.paste_table_grid("单行"));
    // 整张 Markdown 表粘进格子：拆格、去分隔行、保留转义。
    let mut d = doc_at(TABLE, "4 |");
    assert!(d.paste_table_grid("| 甲 | a\\|b |\n| --- | --- |\n| 丙 | 丁 |\n"));
    assert!(d.source().ends_with("| 3 | 甲 | a\\|b |\n|  | 丙 | 丁 |\n"), "{}", d.source());
}

#[test]
fn structural_edits_keep_the_caret_in_the_logical_cell() {
    // 对齐与移动：光标跟着「那一格」走，格内偏移不变。
    let source = "| A | B |\n| --- | --- |\n| 甲乙 | 2 |\n| 3 | 4 |\n";
    let at = source.find("乙").unwrap();
    for (edit, cell) in [
        (TableEdit::Align(Align::Right), (1, 0)),
        (TableEdit::MoveRowDown, (2, 0)),
        (TableEdit::MoveColumnRight, (1, 1)),
    ] {
        let mut d = Document::new(source, LayoutParams::default());
        d.set_selection_raw(Selection::caret(at));
        assert!(d.edit_table(edit));
        assert_eq!(d.table_position(), Some(cell), "{edit:?}");
        assert_eq!(&d.source()[d.selection().head..d.selection().head + 3], "乙", "{edit:?}");
    }
    // 插入：落进新格。
    for (edit, cell) in [
        (TableEdit::InsertColumnAfter, (1, 1)),
        (TableEdit::InsertColumnBefore, (1, 0)),
        (TableEdit::InsertRowBefore, (1, 0)),
        (TableEdit::DeleteColumn, (1, 0)),
    ] {
        let mut d = Document::new(source, LayoutParams::default());
        d.set_selection_raw(Selection::caret(at));
        assert!(d.edit_table(edit));
        assert_eq!(d.table_position(), Some(cell), "{edit:?}");
        d.undo();
        assert_eq!(d.source(), source, "{edit:?} 是一个撤销步");
    }
}
