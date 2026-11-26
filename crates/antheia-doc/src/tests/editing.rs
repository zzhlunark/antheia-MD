//! 选区、插入 / 删除与撤销 / 重做。

use super::*;

// ── 选区 ────────────────────────────────────────────

#[test]
fn reversed_selection_normalises() {
    let s = Selection { anchor: 9, head: 3 };
    assert!(!s.is_empty());
    assert_eq!(s.range(), 3..9);
    assert_eq!(s.start(), 3);
    assert_eq!(s.end(), 9);
}

// ── 编辑 ────────────────────────────────────────────

#[test]
fn insert_puts_text_at_the_caret() {
    let mut d = doc("");
    d.set_selection_raw(Selection::caret(0));
    assert!(d.insert("hi"));
    assert_eq!(d.text(), "hi");
    assert_eq!(d.selection().head, 2);
}

#[test]
fn typing_in_the_middle_inserts_rather_than_replaces() {
    let mut d = doc("ac");
    d.set_selection_raw(Selection::caret(1));
    d.insert("b");
    assert_eq!(d.text(), "abc");
    assert_eq!(d.selection().head, 2);
}

#[test]
fn typing_over_a_selection_replaces_it() {
    let mut d = doc("hello world");
    d.set_selection_raw(Selection { anchor: 0, head: 5 });
    d.insert("bye");
    assert_eq!(d.text(), "bye world");
    assert_eq!(d.selection().head, 3);
}

#[test]
fn backspace_at_start_of_document_is_a_noop() {
    let mut d = doc("a");
    d.set_selection_raw(Selection::caret(0));
    assert!(d.delete_backward());
    assert_eq!(d.text(), "a", "不该在文档开头插入东西");
}

#[test]
fn delete_at_end_of_document_is_a_noop() {
    let mut d = doc("a");
    d.set_selection_raw(Selection::caret(1));
    assert!(d.delete_forward());
    assert_eq!(d.text(), "a");
}

#[test]
fn backspace_removes_one_character() {
    let mut d = doc("abc");
    d.set_selection_raw(Selection::caret(3));
    d.delete_backward();
    assert_eq!(d.text(), "ab");
}

#[test]
fn backspace_on_a_cjk_character_removes_the_whole_character() {
    // 汉字 3 字节。按字节退格会把字劈成乱码。
    let mut d = doc("中文");
    d.set_selection_raw(Selection::caret(6));
    d.delete_backward();
    assert_eq!(d.text(), "中");
}

#[test]
fn delete_forward_removes_one_character() {
    let mut d = doc("abc");
    d.set_selection_raw(Selection::caret(0));
    d.delete_forward();
    assert_eq!(d.text(), "bc");
}

#[test]
fn delete_forward_on_cjk_removes_the_whole_character() {
    let mut d = doc("中文");
    d.set_selection_raw(Selection::caret(0));
    d.delete_forward();
    assert_eq!(d.text(), "文");
}

#[test]
fn backspace_with_selection_deletes_the_selection() {
    let mut d = doc("hello world");
    d.set_selection_raw(Selection {
        anchor: 5,
        head: 11,
    });
    d.delete_backward();
    assert_eq!(d.text(), "hello");
}

#[test]
fn replace_with_identical_text_is_a_noop() {
    // 否则「无改动」也会污染撤销栈
    let mut d = doc("abc");
    d.set_selection_raw(Selection::caret(1));
    assert!(!d.replace(0, 3, "abc"));
    assert_eq!(d.text(), "abc");
}

#[test]
fn revision_increments_on_every_change() {
    let mut d = doc("a");
    let r0 = d.revision();
    d.set_selection_raw(Selection::caret(1));
    d.insert("b");
    assert!(d.revision() > r0);
}

// ── 撤销 ────────────────────────────────────────────

#[test]
fn undo_restores_the_previous_text() {
    let mut d = doc("hello");
    d.set_selection_raw(Selection::caret(5));
    d.insert(" world");
    assert_eq!(d.text(), "hello world");
    assert!(d.undo());
    assert_eq!(d.text(), "hello");
}

#[test]
fn redo_reapplies_the_undo() {
    let mut d = doc("hello");
    d.set_selection_raw(Selection::caret(5));
    d.insert(" world");
    d.undo();
    assert!(d.redo());
    assert_eq!(d.text(), "hello world");
}

#[test]
fn undo_on_an_empty_stack_returns_false() {
    let mut d = doc("x");
    assert!(!d.undo());
    assert!(!d.redo());
}

#[test]
fn consecutive_typing_merges_into_one_undo_step() {
    // 打字要能一次撤销一整个词，不然体验极其糟糕
    let mut d = doc("");
    for c in "hello".chars() {
        d.set_selection_raw(Selection::caret(d.len()));
        d.insert(&c.to_string());
    }
    assert_eq!(d.text(), "hello");
    assert!(d.undo());
    assert_eq!(d.text(), "", "一个词应当是一步撤销");
}

#[test]
fn consecutive_backspaces_merge_into_one_step() {
    // 反向连续：退格删三个字应当一步撤销。
    // 只处理正向连续的话，这里会变成三步。
    let mut d = doc("abcdef");
    d.set_selection_raw(Selection::caret(6));
    d.delete_backward();
    d.delete_backward();
    d.delete_backward();
    assert_eq!(d.text(), "abc");
    assert!(d.undo());
    assert_eq!(d.text(), "abcdef", "三次退格应当一步撤销");
}

#[test]
fn a_large_edit_is_never_merged_into_the_previous_one() {
    // 大块替换并进去会让「撤销」变成「整篇回退」
    let mut d = doc("a");
    d.set_selection_raw(Selection::caret(1));
    d.insert("b");
    assert_eq!(d.text(), "ab");
    d.set_selection_raw(Selection::caret(0));
    d.replace(0, d.len(), &"x".repeat(64));
    assert_eq!(d.text(), "x".repeat(64));
    assert!(d.undo());
    assert_eq!(
        d.text(),
        "ab",
        "大编辑必须自成一步，撤销后回到 ab 而不是更早"
    );
    assert!(d.undo());
    assert_eq!(d.text(), "a", "再撤一步才回到最初");
}

#[test]
fn a_new_edit_clears_the_redo_stack() {
    let mut d = doc("a");
    d.set_selection_raw(Selection::caret(1));
    d.insert("b");
    d.undo();
    assert!(d.can_redo());
    d.set_selection_raw(Selection::caret(1));
    d.insert("c");
    assert!(!d.can_redo(), "新编辑之后不能还能重做旧分支");
}

#[test]
fn undo_memory_is_proportional_to_the_change_not_the_document() {
    // 旧版存整篇快照：500 KB 文档 × 200 步 = 100 MB。
    // 这里验证单步的体积只与改动量有关。
    let big = "x".repeat(200_000);
    let mut d = doc(&big);
    d.set_selection_raw(Selection::caret(0));
    d.insert("a");
    let bytes: usize = d.undo.done.iter().map(undo_op_bytes).sum();
    assert!(bytes < 64, "一步撤销只应占几个字节，实际 {}", bytes);
}

#[test]
fn undo_history_byte_budget_discards_old_edits_but_keeps_the_latest() {
    let mut stack = UndoStack::default();
    stack.push(UndoOp::Replace {
        start: 0,
        old: String::new(),
        new: "a".repeat(6 * 1024 * 1024),
    });
    stack.separate();
    stack.push(UndoOp::Replace {
        start: 0,
        old: String::new(),
        new: "b".repeat(4 * 1024 * 1024),
    });

    assert_eq!(stack.done.len(), 1, "应淘汰更旧的大编辑");
    assert!(matches!(
        &stack.done[0],
        UndoOp::Replace { new, .. } if new.starts_with('b') && new.len() == 4 * 1024 * 1024
    ));
    assert!(stack.pop().is_some());
    let retained_bytes: usize = stack
        .done
        .iter()
        .chain(stack.undone.iter())
        .map(undo_op_bytes)
        .sum();
    assert!(retained_bytes <= MAX_UNDO_BYTES);
    assert!(stack.redo().is_some());
}

#[test]
fn one_oversized_undo_step_remains_available() {
    let mut stack = UndoStack::default();
    stack.push(UndoOp::Replace {
        start: 0,
        old: String::new(),
        new: "x".repeat(MAX_UNDO_BYTES + 1),
    });
    assert_eq!(stack.done.len(), 1);
    assert!(stack.pop().is_some());
    assert!(stack.can_redo());
}

#[test]
fn many_edits_stay_within_the_undo_cap() {
    let mut d = doc("");
    for i in 0..MAX_UNDO + 120 {
        d.set_selection_raw(Selection::caret(d.len()));
        d.insert(&format!("{i} "));
    }
    let mut steps = 0;
    while d.undo() {
        steps += 1;
        assert!(steps <= MAX_UNDO, "撤销步数必须被上限约束");
    }
    assert!(steps <= MAX_UNDO);
}
