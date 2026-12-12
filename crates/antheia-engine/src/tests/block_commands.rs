use super::*;

#[test]
fn heading_replaces_only_the_current_line_and_undoes_once() {
    let original = "前段\n\n## 中文 😀\n\n后段";
    let mut e = open(original, original.find('中').unwrap());
    e.set_heading(3);
    assert_eq!(e.buffer().text(), "前段\n\n### 中文 😀\n\n后段");
    assert_eq!(e.buffer().selection().head, "前段\n\n### 中文 😀".len());
    assert_eq!(e.history().undo_len(), 1);
    e.undo().unwrap();
    assert_eq!(e.buffer().text(), original);

    e.set_heading(0);
    assert_eq!(e.buffer().text(), "前段\n\n中文 😀\n\n后段");
}

#[test]
fn link_replaces_a_unicode_range_and_clamps_at_document_end() {
    let mut e = open("前😀后", 0);
    e.insert_link("前".len().."前😀".len(), "猫", "https://example.com");
    assert_eq!(e.buffer().text(), "前[猫](https://example.com)后");
    assert_eq!(
        e.buffer().selection().head,
        "前[猫](https://example.com)".len()
    );
    e.undo().unwrap();
    assert_eq!(e.buffer().text(), "前😀后");

    e.insert_link(usize::MAX..usize::MAX, "尾", "local.md");
    assert_eq!(e.buffer().text(), "前😀后[尾](local.md)");
    assert_eq!(e.buffer().selection().head, e.buffer().len());
}

#[test]
fn fenced_block_wraps_selection_and_keeps_the_caret_inside() {
    for (doc, start, end, expected, caret) in [
        ("中文", 0, 6, "```\n中文\n```\n", "```\n中文".len()),
        (
            "前文😀后文",
            "前文".len(),
            "前文😀".len(),
            "前文\n\n```\n😀\n```\n后文",
            "前文\n\n```\n😀".len(),
        ),
    ] {
        let mut e = open(doc, 0);
        e.set_selection(text::Selection::new(end, start));
        e.insert_block("```\n", "\n```");
        assert_eq!(e.buffer().text(), expected);
        assert_eq!(e.buffer().selection(), text::Selection::caret(caret));
        assert_eq!(e.history().undo_len(), 1);
        e.undo().unwrap();
        assert_eq!(e.buffer().text(), doc);
    }
}

#[test]
fn line_prefix_includes_the_line_where_selection_ends() {
    let mut e = open("甲\n乙\n丙", 0);
    let end = "甲\n乙\n".len();
    e.set_selection(text::Selection::new(end, 0));
    e.toggle_line_prefix("1. ");
    assert_eq!(e.buffer().text(), "1. 甲\n2. 乙\n3. 丙");
    assert_eq!(e.buffer().selection().head, e.buffer().len());
    e.undo().unwrap();
    assert_eq!(e.buffer().text(), "甲\n乙\n丙");

    let numbered = "  3. 甲\n  8. 乙";
    let mut e = open(numbered, 0);
    e.source = true;
    e.set_selection(text::Selection::new(numbered.len(), 0));
    e.toggle_line_prefix("1. ");
    assert_eq!(e.buffer().text(), "  甲\n  乙");
    e.undo().unwrap();
    assert_eq!(e.buffer().text(), numbered);
}

#[test]
fn paste_text_builds_a_table_outside_and_fills_cells_inside() {
    let mut e = open("", 0);
    e.paste_text("名字\t内容\r\n甲\t乙\r\n");
    assert_eq!(
        e.buffer().text(),
        "| 名字 | 内容 |\n| --- | --- |\n| 甲 | 乙 |\n\n"
    );
    assert_eq!(e.buffer().selection().head, e.buffer().len());
    e.undo().unwrap();
    assert_eq!(e.buffer().text(), "");

    let table = "| a | b |\n|---|---|\n| 1 | 2 |";
    let mut e = open(table, table.find('1').unwrap());
    e.paste_text("中\t文\n😀\t末");
    assert_eq!(
        e.buffer().text(),
        "| a | b |\n|---|---|\n| 中 | 文 |\n| 😀 | 末 |"
    );
    assert_eq!(e.history().undo_len(), 1);
    e.undo().unwrap();
    assert_eq!(e.buffer().text(), table);
}

#[test]
fn paste_text_keeps_non_table_tsv_and_source_table_paste_as_text() {
    let mut e = open("原文", 0);
    e.set_selection(text::Selection::new(0, "原文".len()));
    e.paste_text("a\tb");
    assert_eq!(e.buffer().text(), "a\tb");

    let table = "| a | b |\n|---|---|\n| 1 | 2 |";
    let mut e = open(table, table.find('1').unwrap());
    e.source = true;
    e.paste_text("x\ty\nz\tw");
    assert_eq!(
        e.buffer().text(),
        "| a | b |\n|---|---|\n| x\ty\nz\tw1 | 2 |"
    );
}
