use crate::*;

#[test]
fn apply_reports_ranges_and_bumps_generation() {
    let mut b = Buffer::new("hello world");
    let a = b.apply(Transaction::single(Edit::replace(6..11, "rust")), EditKind::Other).unwrap();
    assert_eq!(b.text(), "hello rust");
    assert_eq!(a.old, 6..11);
    assert_eq!(a.new, 6..10);
    assert_eq!(a.generation, 1);
}

#[test]
fn multi_edit_transaction_uses_pre_edit_coords() {
    let mut b = Buffer::new("a|b|c");
    let tx = Transaction::new(vec![Edit::replace(1..2, "--"), Edit::replace(3..4, "==")]);
    b.apply(tx, EditKind::Other);
    assert_eq!(b.text(), "a--b==c");
    b.undo();
    assert_eq!(b.text(), "a|b|c");
    b.redo();
    assert_eq!(b.text(), "a--b==c");
}

#[test]
fn invalid_transactions_do_not_mutate_buffer_or_history() {
    let mut b = Buffer::new("a😀b");
    b.set_selection(Selection::caret(1));
    b.apply(Transaction::single(Edit::insert(1, "x")), EditKind::Other);
    b.undo();
    let (text, selection, generation, undo, redo) = (
        b.text(),
        b.selection(),
        b.generation(),
        b.history().undo_len(),
        b.history().redo_len(),
    );

    for tx in [
        Transaction::single(Edit::insert(2, "x")),
        Transaction::single(Edit::insert(100, "x")),
        Transaction::single(Edit::replace(3..2, "x")),
        Transaction::new(vec![Edit::delete(0..10), Edit::delete(2..3), Edit::delete(4..5)]),
    ] {
        assert!(b.try_apply(tx, EditKind::Other).is_err());
        assert_eq!(b.text(), text);
        assert_eq!(b.selection(), selection);
        assert_eq!(b.generation(), generation);
        assert_eq!(b.history().undo_len(), undo);
        assert_eq!(b.history().redo_len(), redo);
    }
}

#[test]
fn selection_follows_insert() {
    let mut b = Buffer::new("abc");
    b.set_selection(Selection::caret(1));
    b.apply(Transaction::single(Edit::insert(1, "XY")), EditKind::Type);
    assert_eq!(b.selection(), Selection::caret(3));
}

#[test]
fn boundaries_and_utf16() {
    let b = Buffer::new("a中😀b");
    assert_eq!(b.floor_boundary(2), 1);
    assert_eq!(b.ceil_boundary(2), 4);
    assert_eq!(b.next_char(1), 4);
    assert_eq!(b.prev_char(8), 4);
    assert_eq!(b.utf16_of(8), 4); // a=1, 中=1, 😀=2
    assert_eq!(b.byte_of_utf16(4), 8);
}

#[test]
fn line_ranges_exclude_newline() {
    let b = Buffer::new("one\ntwo\n");
    assert_eq!(b.line_count(), 3);
    assert_eq!(b.line_range(0), 0..3);
    assert_eq!(b.line_range(1), 4..7);
    assert_eq!(b.line_range(2), 8..8);
    assert_eq!(b.line_of(5), 1);
}

#[test]
fn map_offset_rules() {
    let tx = Transaction::new(vec![Edit::insert(2, "xx"), Edit::replace(4..6, "y")]);
    assert_eq!(tx.map_offset(1, true), 1);
    assert_eq!(tx.map_offset(2, false), 2);
    assert_eq!(tx.map_offset(2, true), 4);
    assert_eq!(tx.map_offset(3, true), 5);
    assert_eq!(tx.map_offset(5, false), 6);
    assert_eq!(tx.map_offset(5, true), 7);
    assert_eq!(tx.map_offset(6, true), 7);
    assert_eq!(tx.map_offset(8, true), 9);
}
