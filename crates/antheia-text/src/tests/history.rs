use crate::*;

fn type_str(b: &mut Buffer, s: &str) {
    for ch in s.chars() {
        let at = b.selection().head;
        b.apply(Transaction::single(Edit::insert(at, ch.to_string())), EditKind::Type);
    }
}

#[test]
fn typing_a_word_is_one_step() {
    let mut b = Buffer::new("");
    type_str(&mut b, "hello");
    assert_eq!(b.history().undo_len(), 1);
    b.undo();
    assert_eq!(b.text(), "");
}

#[test]
fn space_then_new_word_splits_steps() {
    let mut b = Buffer::new("");
    type_str(&mut b, "hello world");
    b.undo();
    assert_eq!(b.text(), "hello ");
    b.undo();
    assert_eq!(b.text(), "");
}

#[test]
fn newline_is_its_own_step() {
    let mut b = Buffer::new("");
    type_str(&mut b, "ab\ncd");
    b.undo();
    assert_eq!(b.text(), "ab\n");
}

#[test]
fn backspace_run_merges_and_restores() {
    let mut b = Buffer::new("abcdef");
    b.set_selection(Selection::caret(6));
    for _ in 0..3 {
        let h = b.selection().head;
        b.apply(Transaction::single(Edit::delete(h - 1..h)), EditKind::Delete);
    }
    assert_eq!(b.text(), "abc");
    assert_eq!(b.history().undo_len(), 1);
    b.undo();
    assert_eq!(b.text(), "abcdef");
    assert_eq!(b.selection(), Selection::caret(6));
}

#[test]
fn forward_delete_run_merges() {
    let mut b = Buffer::new("abcdef");
    for _ in 0..3 {
        b.apply(Transaction::single(Edit::delete(1..2)), EditKind::Delete);
    }
    assert_eq!(b.text(), "aef");
    assert_eq!(b.history().undo_len(), 1);
    b.undo();
    assert_eq!(b.text(), "abcdef");
}

#[test]
fn moving_caret_seals_merge() {
    let mut b = Buffer::new("");
    type_str(&mut b, "ab");
    b.set_selection(Selection::caret(0));
    b.set_selection(Selection::caret(2));
    type_str(&mut b, "cd");
    assert_eq!(b.history().undo_len(), 2);
}

#[test]
fn new_edit_clears_redo() {
    let mut b = Buffer::new("");
    type_str(&mut b, "ab");
    b.undo();
    assert_eq!(b.history().redo_len(), 1);
    type_str(&mut b, "x");
    assert_eq!(b.history().redo_len(), 0);
}
