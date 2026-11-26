//! 脚注定义成块、引用保留在正文。

use super::*;

/// `[^1]: 内容` 必须是独立的 Footnote 块，不是普通段落。
#[test]
fn a_footnote_definition_is_its_own_block() {
    let src = "正文[^1]\n\n[^1]: 这是脚注内容。\n";
    let doc = parse(src);
    let fns: Vec<_> = doc
        .blocks
        .iter()
        .filter(|b| matches!(b.kind, BlockKind::Footnote { .. }))
        .collect();
    assert_eq!(fns.len(), 1, "应当有一个脚注块，实际 {:?}", doc.blocks.iter().map(|b| b.kind.clone()).collect::<Vec<_>>());
    if let BlockKind::Footnote { id } = &fns[0].kind {
        assert_eq!(id, "1");
    }
    // 脚注的内容收在 **children** 里（Footnote 是容器块）。
    // 这是「这一行属于哪条脚注」的唯一依据 —— 行首的 `[^1]: `
    // 要按它决定显隐，所以内容不能是顶层平铺块。
    let has_content = !fns[0].inlines.is_empty()
        || fns[0]
            .children
            .iter()
            .any(|c| !c.inlines.is_empty() || !c.literal.is_empty());
    assert!(has_content, "脚注内容不能丢，children={:?}", fns[0].children.len());
    // 脚注块自身必须覆盖 `[^1]: ...` 那段源码 —— 否则拖动光标
    // 到脚注上时选不中它，用户会觉得「这几行点不动」。
    assert_eq!(&src[fns[0].src.clone()][..3], "[^1");
}

/// 多个脚注要各自成块。
#[test]
fn several_footnotes_stay_separate() {
    let doc = parse("甲[^a]乙[^b]\n\n[^a]: 注甲\n[^b]: 注乙\n");
    let ids: Vec<String> = doc
        .blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Footnote { id } => Some(id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(ids, vec!["a".to_string(), "b".to_string()]);
}

/// 脚注引用本身仍留在正文里（渲染层要把它变成上标数字）。
#[test]
fn the_reference_survives_in_the_body() {
    let src = "正文[^1]结尾";
    let doc = parse(src);
    let body = doc.blocks.iter().find(|b| matches!(b.kind, BlockKind::Paragraph)).unwrap();
    let joined: String = body
        .inlines
        .iter()
        .map(|s| src[s.src.clone()].to_string())
        .collect();
    assert!(joined.contains("[^1]"), "引用要留在正文里，实际「{joined}」");
}
