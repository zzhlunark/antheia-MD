//! 行内片段下标在同一 span 内稳定。

use super::*;

/// 片段序号：段外 `0`，第 n 段 `n`。
#[test]
fn segment_index_is_stable_inside_one_span() {
    let src = "前 **粗** 后\n";
    let doc = antheia_markdown::parse(src);
    let inl = &doc.blocks[0].inlines;
    // 段外
    assert_eq!(inline_segment_index(src, inl, 0), 0);
    assert_eq!(inline_segment_index(src, inl, 12), 0);
    // 段内（含紧贴星号两侧）—— 必须**同一个值**，否则段内打字会让 id
    // 一直变，实测行高就过继不过去
    let a = inline_segment_index(src, inl, 4);
    assert_ne!(a, 0, "光标在 `**` 上应算作在段内");
    for at in 4..=11 {
        assert_eq!(inline_segment_index(src, inl, at), a, "段内移动不该改变序号（at={at}）");
    }
}
