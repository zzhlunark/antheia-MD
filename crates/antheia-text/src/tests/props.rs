//! 随机编辑：撤销全部回到原文，重做全部回到终稿；选区始终在字符边界上。

use crate::*;
use proptest::prelude::*;

fn arb_text() -> impl Strategy<Value = String> {
    const PIECES: [&str; 8] = ["a", "b", " ", "\n", "中", "😀", "#", "*"];
    proptest::collection::vec(0usize..PIECES.len(), 0..40)
        .prop_map(|v| v.into_iter().map(|i| PIECES[i]).collect::<String>())
}

proptest! {
    #[test]
    fn undo_redo_roundtrip(init in arb_text(), ops in proptest::collection::vec((0usize..64, 0usize..4, arb_text(), 0u8..3), 1..30)) {
        let mut b = Buffer::new(&init);
        let mut states = vec![b.text()];
        for (pos, len, ins, kind) in ops {
            let start = b.floor_boundary(pos);
            let end = b.floor_boundary(start + len);
            let kind = [EditKind::Type, EditKind::Delete, EditKind::Other][kind as usize];
            b.history().seal();
            if b.apply(Transaction::single(Edit::replace(start..end, ins)), kind).is_some() {
                states.push(b.text());
            }
            let sel = b.selection();
            prop_assert_eq!(b.floor_boundary(sel.head), sel.head);
        }
        let last = b.text();
        while b.undo().is_some() {}
        prop_assert_eq!(b.text(), init);
        while b.redo().is_some() {}
        prop_assert_eq!(b.text(), last);
    }

    #[test]
    fn merged_typing_undoes_to_start(init in arb_text(), word in "[a-z]{1,30}") {
        let mut b = Buffer::new(&init);
        let at = b.len();
        b.set_selection(Selection::caret(at));
        for ch in word.chars() {
            let h = b.selection().head;
            b.apply(Transaction::single(Edit::insert(h, ch.to_string())), EditKind::Type);
        }
        while b.undo().is_some() {}
        prop_assert_eq!(b.text(), init);
    }
}
