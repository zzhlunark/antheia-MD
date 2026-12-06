use super::*;
use crate::Typing;

const ON: Typing = Typing { auto_pair: true, smart_punct: true };

#[test]
fn brackets_pair_skip_and_delete() {
    let mut e = open("", 0);
    e.type_text("(", ON);
    assert_eq!(e.buffer().text(), "()");
    assert!(e.delete_pair());
    assert_eq!(e.buffer().text(), "");
    e.type_text("(", ON);
    e.type_text("a", ON);
    e.type_text(")", ON);
    assert_eq!(e.buffer().text(), "(a)");
    assert_eq!(e.buffer().selection().head, 3);
}

#[test]
fn wraps_selection_and_keeps_apostrophe() {
    let mut e = open("word", 0);
    e.set_selection(text::Selection::new(0, 4));
    e.type_text("`", ON);
    assert_eq!(e.buffer().text(), "`word`");
    let mut e = open("don", 3);
    e.type_text("'", ON);
    assert_eq!(e.buffer().text(), "don'");
}

#[test]
fn smart_dash_and_ellipsis() {
    let mut e = open("a-", 2);
    e.type_text("-", ON);
    e.type_text("-", ON);
    assert_eq!(e.buffer().text(), "a—");
    let mut e = open("..", 2);
    e.type_text(".", ON);
    assert_eq!(e.buffer().text(), "…");
}
