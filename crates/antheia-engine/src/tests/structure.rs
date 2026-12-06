use super::*;
use crate::Mark;

#[test]
fn bold_toggles_on_selection() {
    let mut e = open("make this bold", 0);
    e.set_selection(text::Selection::new(5, 9));
    e.toggle_mark(Mark::Strong);
    assert_eq!(e.buffer().text(), "make **this** bold");
    e.toggle_mark(Mark::Strong);
    assert_eq!(e.buffer().text(), "make this bold");
}

#[test]
fn tab_indents_list_item() {
    let mut e = open("- a\n- b", 7);
    e.tab(false);
    assert_eq!(e.buffer().text(), "- a\n  - b");
    e.tab(true);
    assert_eq!(e.buffer().text(), "- a\n- b");
}

#[test]
fn tab_walks_table_cells_and_adds_row() {
    let doc = "| a | b |\n|---|---|\n| 1 | 2 |";
    let mut e = open(doc, 2);
    e.tab(false);
    let sel = e.buffer().selection();
    assert_eq!(&e.buffer().text()[sel.range()], "b");
    e.set_selection(text::Selection::caret(doc.len() - 2));
    e.tab(false);
    assert!(e.buffer().text().lines().count() == 4, "末格 Tab 应新增一行：{:?}", e.buffer().text());
}

#[test]
fn task_toggle_flips_box() {
    let mut e = open("- [ ] todo", 0);
    e.toggle_task(2);
    assert_eq!(e.buffer().text(), "- [x] todo");
}

#[test]
fn double_click_selects_word() {
    let mut e = open("hello brave world", 0);
    e.select_word(8);
    let s = e.buffer().selection();
    assert_eq!(&e.buffer().text()[s.range()], "brave");
}

#[test]
fn insert_table_then_add_column() {
    let mut e = open("", 0);
    e.insert_table(2, 2);
    assert_eq!(e.buffer().text(), "|     |     |\n| --- | --- |\n|     |     |\n");
    assert!(e.in_table());
    assert!(e.table_change(crate::TableChange::ColumnRight));
    assert!(e.buffer().text().lines().next().unwrap().matches('|').count() == 4);
}

#[test]
fn resize_image_writes_width() {
    let mut e = open("![猫](cat.png)", 3);
    assert!(e.resize_image(Some(antheia_md::resize::Width::Percent(50))));
    assert!(e.buffer().text().contains("50%"), "{}", e.buffer().text());
    assert!(e.resize_image(None));
    assert!(e.buffer().text().starts_with("![猫"), "{}", e.buffer().text());
}

#[test]
fn tsv_paste_fills_cells_and_adds_rows() {
    let doc = "| a | b |\n|---|---|\n| 1 | 2 |";
    let mut e = open(doc, doc.len() - 6); // 在「1」那格
    assert!(e.paste_cells("x\ty\nz\tw"));
    assert_eq!(e.buffer().text(), "| a | b |\n|---|---|\n| x | y |\n| z | w |");
}

#[test]
fn inserted_table_shows_rendered() {
    let mut e = open("", 0);
    e.insert_table(3, 3);
    relayout(&mut e);
    let laid = e.laid().unwrap();
    let text: String = laid.blocks.iter().map(|(_, b)| b.text.to_string()).collect();
    assert!(!text.contains('|'), "表格显示成了原文：{text:?}");
}

#[test]
fn filled_table_with_caret_shows_rendered() {
    for (doc, at) in [("| a | b |\n|---|---|\n| 1 | 2 |\n", 2), ("|     |     |\n| --- | --- |\n|     |     |\n", 2)] {
        let e = open(doc, at);
        let parsed = e.parsed();
        let laid = e.laid().unwrap();
        let text: String = laid.blocks.iter().map(|(_, b)| b.text.to_string()).collect();
        assert!(!text.contains('|'), "{doc:?} → {text:?} / {:?}", parsed.blocks);
    }
}

#[test]
fn bold_in_table_cells_renders() {
    let cells = ["**粗**", "**粗体：**说明", "前**粗**后", "**a** b", "`c` **d**"];
    for cell in cells {
        let doc = format!("| 列 |\n|---|\n| {cell} |\n\n尾");
        for at in [0, doc.len() - 1, 12] {
            let e = open(&doc, at);
            let laid = e.laid().unwrap();
            let text: String = laid.blocks.iter().map(|(_, b)| b.text.to_string()).collect();
            if at != 12 {
                assert!(!text.contains("**"), "{cell:?} 光标 {at} → {text:?}");
            }
        }
    }
}

#[test]
fn wide_table_scrolls_sideways() {
    let head: Vec<String> = (0..14).map(|i| format!("第{i}列标题文字")).collect();
    let doc = format!("|{}|\n|{}|\n|{}|\n", head.join("|"), vec!["---"; 14].join("|"), head.join("|"));
    let mut e = open(&doc, 0);
    let laid = e.laid().unwrap();
    assert!(!laid.blocks[0].1.scrolls.is_empty(), "14 列的表应当可以横向滚动");
    let (x0, y, _) = laid.point_of(doc.len() - 3).unwrap();
    assert!(e.scroll_table(10.0, y, 200.0));
    let (x1, ..) = e.laid().unwrap().point_of(doc.len() - 3).unwrap();
    assert!((x0 - x1 - 200.0).abs() < 1.0, "{x0} → {x1}");
    relayout(&mut e);
    let (x2, ..) = e.laid().unwrap().point_of(doc.len() - 3).unwrap();
    assert!((x1 - x2).abs() < 1.0, "重新排版后保持滚动位置");
}

#[test]
fn caret_cell_reveals_marks() {
    for cell in ["**粗**", "前**粗**后", "**粗体：**说明"] {
        let doc = format!("| 列 | 二 |\n|---|---|\n| {cell} | x |\n");
        let at = doc.find("粗").unwrap() + 3;
        let e = open(&doc, at);
        let laid = e.laid().unwrap();
        let text: String = laid.blocks.iter().map(|(_, b)| b.text.to_string()).collect();
        assert!(text.contains("**"), "{cell:?}：光标在粗体里应显示标记 → {text:?}");
        assert!(!text.contains('|'), "{cell:?}：表格不应退回原文 → {text:?}");
    }
}

#[test]
fn caret_cell_reveals_marks_everywhere() {
    let docs = [
        "| 列 | 二 |\n|---|---|\n| **粗** | x |\n",
        "| 列 | 二 |\n| --- | :---: |\n| a | **粗** |\n| b | c |\n",
        "| **头** | 二 |\n|---|---|\n| a | b |\n",
        "|列|二|\n|-|-|\n|**粗**|x|",
        "| 列 | 二 |\n|---|---|\n| `a|b` **粗** | x |\n",
    ];
    for doc in docs {
        for (i, _) in doc.match_indices("**") {
            for at in [i, i + 2] {
                let e = open(doc, at);
                let text: String = e.laid().unwrap().blocks.iter().map(|(_, b)| b.text.to_string()).collect();
                assert!(text.contains("**") && !text.contains("---"), "{doc:?} @{at} → {text:?}");
            }
        }
    }
}

#[test]
fn deleting_selected_rows_removes_their_source() {
    let doc = "前\n\n| a | b |\n|---|---|\n| 1 | 2 |\n| 3 | 4 |\n\n后";
    let mut e = open(doc, 0);
    e.set_selection(text::Selection::new(doc.find("| 1").unwrap(), doc.find("| 3").unwrap()));
    e.backspace();
    assert_eq!(e.buffer().text(), "前\n\n| a | b |\n|---|---|\n| 3 | 4 |\n\n后");
    e.undo();
    e.set_selection(text::Selection::new(doc.find("2").unwrap(), doc.find("3").unwrap() + 1));
    e.delete_forward();
    assert_eq!(e.buffer().text(), "前\n\n| a | b |\n|---|---|\n| 1 |  |\n|  | 4 |\n\n后");
    e.undo();
    e.set_selection(text::Selection::new(doc.find("| a").unwrap(), doc.find("4 |").unwrap() + 3));
    e.backspace();
    assert_eq!(e.buffer().text(), "前\n\n\n后");
}
