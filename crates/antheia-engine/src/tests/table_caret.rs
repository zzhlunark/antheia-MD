use super::*;
use antheia_text::Selection;

const DOC: &str = "| 阶段 | 声音方向 |\n|---|---|\n| 一 | **强** |\n\n后文";

fn caret(e: &Engine) -> usize {
    e.buffer().selection().head
}

#[test]
fn right_arrow_jumps_to_next_cell() {
    let after_duan = DOC.find("段").unwrap() + "段".len();
    let mut e = open(DOC, after_duan);
    e.move_horizontal(true, Step::Char, false);
    assert_eq!(caret(&e), DOC.find("声").unwrap(), "一次右键就该到「声」前");
    e.move_horizontal(false, Step::Char, false);
    assert_eq!(caret(&e), after_duan);
}

#[test]
fn right_arrow_skips_delimiter_row_and_hidden_marks() {
    let end = DOC.find("方向").unwrap() + "方向".len();
    let mut e = open(DOC, end);
    e.move_horizontal(true, Step::Char, false);
    assert_eq!(caret(&e), DOC.find("一").unwrap());
    e.move_horizontal(true, Step::Char, false);
    e.move_horizontal(true, Step::Char, false);
    let strong = DOC.find("强").unwrap();
    assert!(caret(&e) >= DOC.find("**").unwrap() && caret(&e) <= strong, "进第二格：{}", caret(&e));
    while caret(&e) < DOC.find("\n\n").unwrap() {
        e.move_horizontal(true, Step::Char, false);
    }
    e.move_horizontal(true, Step::Char, false);
    assert!(caret(&e) > DOC.find("\n\n").unwrap(), "走出表格");
}

#[test]
fn home_end_stay_in_cell() {
    let at = DOC.find("音").unwrap();
    let mut e = open(DOC, at);
    e.move_horizontal(false, Step::Line, false);
    assert_eq!(caret(&e), DOC.find("声").unwrap());
    e.move_horizontal(true, Step::Line, false);
    assert_eq!(caret(&e), DOC.find("方向").unwrap() + "方向".len());
}

#[test]
fn backspace_at_cell_start_keeps_pipes() {
    let mut e = open(DOC, DOC.find("声").unwrap());
    e.backspace();
    assert_eq!(e.buffer().text(), DOC);
    let mut e = open(DOC, DOC.find("段").unwrap() + "段".len());
    e.delete_forward();
    assert_eq!(e.buffer().text(), DOC);
}

#[test]
fn shift_enter_in_cell_inserts_br() {
    let mut e = open(DOC, DOC.find("段").unwrap() + "段".len());
    e.enter(true);
    assert!(e.buffer().text().starts_with("| 阶段<br> |"));
}

#[test]
fn source_mode_edits_tables_as_plain_text() {
    let table_end = DOC.find("\n\n").unwrap();
    let mut e = open(DOC, 0);
    e.source = true;
    e.set_selection(text::Selection::caret(table_end));
    for _ in 0..table_end {
        e.backspace();
    }
    assert_eq!(e.buffer().text(), "\n\n后文", "源码模式下退格能一路删掉整张表");

    let mut e = open(DOC, 0);
    e.source = true;
    e.set_selection(text::Selection::new(0, table_end));
    e.insert_text("");
    assert_eq!(e.buffer().text(), "\n\n后文", "选中整张表删除");
}

#[test]
fn deleting_any_selection_in_a_table_is_safe() {
    for doc in ["| a | b |\n|---|---|\n| 1 | 2 |", "| a | b |\n|---|---|\n| 1 | 2 |\n", "| 甲 | 乙 |\n|:-|-:|\n| 1 | **2** |\n| 3 | 4 |\n\n尾", "前\n\n| a |\n|---|\n| 1 |"] {
        let ends: Vec<usize> = (0..=doc.len()).filter(|&i| doc.is_char_boundary(i)).collect();
        for &a in &ends {
            for &b in &ends {
                if a >= b {
                    continue;
                }
                for fwd in [false, true] {
                    let mut e = open(doc, a);
                    e.set_selection(Selection::new(a, b));
                    let _ = e.doomed_rows();
                    if fwd { e.delete_forward() } else { e.backspace() }
                    let _ = e.laid();
                    e.undo();
                    assert_eq!(e.buffer().text(), doc, "撤销回原文 {a}..{b}");
                }
            }
        }
    }
}

#[test]
fn whole_table_selection_deletes_the_table() {
    let doc = "| a | b |\n|---|---|\n| 1 | 2 |";
    let mut e = open(doc, 2);
    e.set_selection(Selection::new(doc.find('a').unwrap(), doc.find('2').unwrap() + 1));
    assert_eq!(e.doomed_rows().map(|d| d.1), Some(0..2));
    e.backspace();
    assert_eq!(e.buffer().text(), "");
}
