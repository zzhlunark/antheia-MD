//! 随机文档与随机编辑：解析始终等于全文解析；任意光标位置都能排版、不 panic。

use super::*;
use proptest::prelude::*;
use text::{Edit, EditKind, Selection, Transaction};

const PIECES: [&str; 20] = [
    "a", "中文", " ", "\n", "\n\n", "# ", "- ", "1. ", "> ", "**", "*", "`", "```\n", "$x$",
    "[l](u)", "| a | b |\n|---|---|\n", "- [ ] ", "😀", "$$\n", "~~",
];

fn arb_doc() -> impl Strategy<Value = String> {
    proptest::collection::vec(0usize..PIECES.len(), 0..30).prop_map(|v| v.into_iter().map(|i| PIECES[i]).collect())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn edits_keep_parse_exact_and_layout_total(doc in arb_doc(), ops in proptest::collection::vec((0usize..300, 0usize..6, 0usize..PIECES.len()), 1..8)) {
        let mut e = open(&doc, 0);
        for (pos, len, ins) in ops {
            let start = e.buffer().floor_boundary(pos);
            let end = e.buffer().floor_boundary(start + len);
            e.apply(Transaction::single(Edit::replace(start..end, PIECES[ins])), EditKind::Other);
            prop_assert_eq!(&**e.parsed(), &crate::parse::full(e.buffer()));
            let caret = e.buffer().floor_boundary(pos / 2);
            e.set_selection(Selection::caret(caret));
            relayout(&mut e);
            let laid = e.laid().unwrap();
            prop_assert!(laid.height.is_finite());
            let _ = laid.hit(10.0, laid.height / 2.0);
        }
    }
}
