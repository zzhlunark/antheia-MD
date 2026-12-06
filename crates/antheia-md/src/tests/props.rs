//! 随机编辑下的不变量：局部重解析只要接手，结果必须与全文解析逐项相同；任何输入都不 panic。

use super::*;
use proptest::prelude::*;

const PIECES: [&str; 22] = [
    "a", "中文", " ", "\n", "\n\n", "# ", "## ", "- ", "1. ", "> ", "**", "*", "`", "```\n",
    "$$", "[x](y)", "![i](p.png)", "| a | b |\n|---|---|\n", "- [ ] ", "<br>", "😀", "\\",
];

fn arb_doc() -> impl Strategy<Value = String> {
    proptest::collection::vec(0usize..PIECES.len(), 0..40)
        .prop_map(|v| v.into_iter().map(|i| PIECES[i]).collect())
}

fn floor(s: &str, mut at: usize) -> usize {
    at = at.min(s.len());
    while !s.is_char_boundary(at) {
        at -= 1;
    }
    at
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn local_reparse_matches_full(doc in arb_doc(), pos in 0usize..400, len in 0usize..12, ins in 0usize..PIECES.len()) {
        let start = floor(&doc, pos);
        let end = floor(&doc, start + len);
        let insert = PIECES[ins];
        let next = format!("{}{insert}{}", &doc[..start], &doc[end..]);
        let new = start..start + insert.len();
        let line_of_byte = |b: usize| memchr::memchr_iter(b'\n', &next.as_bytes()[..b]).count();
        let slice = |r: Range<usize>| next[r].to_owned();
        let mut parsed = parse(&doc);
        if parsed.reparse_local((start..end, new), (next.len(), usize::MAX), line_of_byte, slice) {
            prop_assert_eq!(parsed, parse(&next));
        }
    }

    #[test]
    fn reveal_never_panics(doc in arb_doc(), caret in 0usize..400) {
        let caret = floor(&doc, caret);
        let _ = reveal::reveal(&doc, Some(caret), None);
        let _ = reveal::reveal(&doc, Some(caret), Some("组字"));
    }
}
