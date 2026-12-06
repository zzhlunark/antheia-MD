//! 光标与回车：曾经出过问题的场景。
use super::*;

fn enter_at_end(doc: &str) -> String {
    let mut e = open(doc, doc.len());
    e.enter(false);
    e.buffer().text()
}

#[test]
fn quote_enter_continues_then_exits() {
    assert_eq!(enter_at_end("> abc"), "> abc\n>\n> ");
    let mut e = open("> abc", 5);
    e.enter(false);
    relayout(&mut e);
    e.enter(false);
    assert_eq!(e.buffer().text(), "> abc\n\n");
}

#[test]
fn list_enter_continues_then_exits() {
    assert_eq!(enter_at_end("- a"), "- a\n- ");
    assert_eq!(enter_at_end("1. a"), "1. a\n2. ");
    assert_eq!(enter_at_end("- [ ] a"), "- [ ] a\n- [ ] ");
}

fn down_until_stuck(doc: &str, start: usize) -> Vec<usize> {
    let mut e = open(doc, start);
    let mut seen = vec![start];
    let mut goal = None;
    for _ in 0..20 {
        goal = e.move_vertical(true, false, goal);
        relayout(&mut e);
        let h = e.buffer().selection().head;
        if seen.last() == Some(&h) { break; }
        seen.push(h);
    }
    seen
}

#[test]
fn down_leaves_heading_and_table() {
    let doc = "# 标题\n\n正文一\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n结尾";
    let path = down_until_stuck(doc, 2);
    assert_eq!(*path.last().unwrap() >= doc.len() - "结尾".len(), true, "应能一路走到结尾：{path:?}");
}

#[test]
fn up_leaves_table() {
    let doc = "开头\n\n| a | b |\n|---|---|\n| 1 | 2 |";
    let mut e = open(doc, doc.len() - 3);
    let mut goal = None;
    for _ in 0..6 {
        goal = e.move_vertical(false, false, goal);
        relayout(&mut e);
    }
    assert!(e.buffer().selection().head <= "开头".len(), "{}", e.buffer().selection().head);
}

#[test]
fn backspace_on_continued_quote_line_joins_back() {
    let mut e = open("> abc\n> ", 8);
    e.backspace();
    relayout(&mut e);
    assert_eq!(e.buffer().text(), "> abc");
    assert_eq!(e.buffer().selection().head, 5);
}

#[test]
fn down_at_end_of_table_adds_paragraph() {
    let doc = "| a | b |\n|---|---|\n| 1 | 2 |";
    let mut e = open(doc, doc.len() - 2);
    e.move_vertical(true, false, None);
    assert_eq!(e.buffer().text(), format!("{doc}\n\n"));
    assert_eq!(e.buffer().selection().head, doc.len() + 2);
}

#[test]
fn bold_next_to_punctuation_still_bold() {
    let doc = "这是“重点”内容";
    let a = doc.find('“').unwrap();
    let b = doc.find('”').unwrap() + '”'.len_utf8();
    let mut e = open(doc, 0);
    e.set_selection(text::Selection::new(a, b));
    e.toggle_mark(crate::Mark::Strong);
    let t = e.buffer().text();
    assert_eq!(t, "这是**“重点”**内容");
    assert!(antheia_md::format::active(&t, a + 2..b + 2, "**"), "紧挨标点的 ** 也要成立");
    // 再按一次去掉，不叠加标记。
    e.toggle_mark(crate::Mark::Strong);
    assert_eq!(e.buffer().text(), doc);
    let mut e = open("make this bold", 0);
    e.set_selection(text::Selection::new(5, 9));
    e.toggle_mark(crate::Mark::Strong);
    assert_eq!(e.buffer().text(), "make **this** bold");
}

#[test]
fn indent_moves_children_too() {
    let doc = "- a\n- b\n  - c\n- d";
    let mut e = open(doc, 5);
    e.tab(false);
    assert_eq!(e.buffer().text(), "- a\n  - b\n    - c\n- d");
    e.tab(true);
    assert_eq!(e.buffer().text(), doc);
}
