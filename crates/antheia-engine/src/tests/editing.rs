use super::*;
use std::sync::Arc;
use text::{Edit, EditKind, Transaction};

#[test]
fn typing_at_end_reuses_untouched_blocks() {
    let mut doc = String::new();
    for i in 0..200 {
        doc.push_str(&format!("Paragraph number {i} with some text.\n\n"));
    }
    let mut e = open(&doc, doc.len());
    let before: Vec<_> = e.laid().unwrap().blocks.iter().map(|(_, b)| Arc::clone(b)).collect();
    let at = e.buffer().len();
    e.apply(Transaction::single(Edit::insert(at, "x")), EditKind::Type);
    relayout(&mut e);
    let after = &e.laid().unwrap().blocks;
    let reused = before.iter().zip(after).filter(|(a, (_, b))| Arc::ptr_eq(a, b)).count();
    assert!(reused >= before.len() - 2, "只应重排光标附近的块，复用了 {reused}/{}", before.len());
    assert!(e.stats.0 >= 1, "文末打字应走局部重解析");
}

#[test]
fn parse_stays_equal_to_full_after_edits() {
    let mut e = open("- a\n- b\n\n> quote\n\n```rs\nfn x() {}\n```\n", 0);
    let edits = [(3, "\n- c"), (0, "# T\n\n"), (12, "**"), (5, "")];
    for (at, ins) in edits {
        let at = e.buffer().floor_boundary(at);
        e.apply(Transaction::single(Edit::insert(at, ins)), EditKind::Other);
        let full = crate::parse::full(e.buffer());
        assert_eq!(**e.parsed(), full);
    }
}

#[test]
fn undo_restores_layout_height() {
    let mut e = open("one\n\ntwo\n", 0);
    let h0 = e.laid().unwrap().height;
    e.apply(Transaction::single(Edit::insert(3, "\n\nthree")), EditKind::Other);
    relayout(&mut e);
    assert!(e.laid().unwrap().height > h0);
    e.undo();
    e.set_selection(text::Selection::caret(0));
    relayout(&mut e);
    assert!((e.laid().unwrap().height - h0).abs() < 0.5);
}
