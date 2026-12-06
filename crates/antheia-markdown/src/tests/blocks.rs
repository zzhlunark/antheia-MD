//! 块与行内基础：块区间、段落 / 空行、行内样式、任务列表、围栏代码与 mermaid。

use super::*;

#[test]
fn empty_source_yields_no_blocks() {
    let d = parse("");
    assert!(d.blocks.is_empty(), "got {:?}", d.blocks);
}

#[test]
fn heading_block_covers_its_source() {
    let src = "# 你好\n";
    let d = parse(src);
    assert_eq!(d.blocks.len(), 1);
    assert_eq!(d.blocks[0].kind, BlockKind::Heading { level: 1 });
    assert_eq!(d.blocks[0].src, 0..src.len());
}

#[test]
fn block_ranges_are_sorted_and_non_overlapping() {
    // 增量重解析全靠这个不变量。乱序或重叠会让「只重解析受影响的块」
    // 退化成「重解析整个文档」，性能直接崩。
    let src = "# t\n\npara one\n\n- a\n- b\n\n> q\n\n```rs\nlet x=1;\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
    let d = parse(src);
    let mut prev_end = 0;
    for b in &d.blocks {
        assert!(b.src.start >= prev_end, "overlap at {:?}", b.src);
        assert!(b.src.end <= src.len(), "out of range {:?}", b.src);
        assert!(
            b.src.start < b.src.end || b.is_blank(),
            "empty range {:?}",
            b
        );
        prev_end = b.src.end;
    }
}

#[test]
fn paragraphs_and_blank_lines_are_separate_blocks() {
    let src = "one\n\ntwo\n";
    let d = parse(src);
    let paras: Vec<_> = d
        .blocks
        .iter()
        .filter(|b| matches!(b.kind, BlockKind::Paragraph))
        .collect();
    assert_eq!(paras.len(), 2);
    // 空行必须是独立块：Enter 拆块 / Backspace 并块都靠它
    assert!(d.blocks.iter().any(|b| b.is_blank()));
}

#[test]
fn inline_bold_and_italic_produce_separate_spans_with_source_ranges() {
    let src = "a **b** *c*\n";
    let d = parse(src);
    let p = &d.blocks[0];
    let styled: Vec<_> = p.inlines.iter().filter(|s| s.style != InlineStyle::NONE).collect();
    assert_eq!(styled.len(), 2, "got {:?}", p.inlines);
    // 片段里的文本必须是它声明的字节区间
    for s in styled {
        let text = &src[s.src.start..s.src.end];
        assert!(
            text.contains('b') || text.contains('c'),
            "bad span {:?}",
            text
        );
    }
}

#[test]
fn inline_code_is_marked_as_code() {
    let src = "see `x = 1`\n";
    let d = parse(src);
    assert!(
        d.blocks[0].inlines.iter().any(|s| s.style.code),
        "no code span in {:?}",
        d.blocks[0].inlines
    );
}

#[test]
fn nested_bold_italic_union_styles() {
    let src = "***x***\n";
    let d = parse(src);
    let strong_italic: Vec<_> = d.blocks[0]
        .inlines
        .iter()
        .filter(|s| s.style.bold && s.style.italic)
        .collect();
    assert_eq!(strong_italic.len(), 1, "got {:?}", d.blocks[0].inlines);
}

#[test]
fn task_list_item_records_checked_state() {
    let src = "- [x] done\n- [ ] todo\n";
    let d = parse(src);
    let states: Vec<Option<bool>> = d
        .blocks
        .iter()
        .filter_map(|b| match b.kind {
            // 普通列表项是 None，任务列表项是 Some(勾没勾)
            BlockKind::ListItem { checked, .. } => Some(checked),
            _ => None,
        })
        .filter(|c| c.is_some())
        .collect();
    assert_eq!(states, vec![Some(true), Some(false)]);
}

#[test]
fn list_item_depth_increases_with_nesting() {
    let src = "- a\n  - b\n    - c\n";
    let d = parse(src);
    fn collect(b: &Block, out: &mut Vec<u8>) {
        if let BlockKind::ListItem { depth, .. } = b.kind {
            out.push(depth);
        }
        for c in &b.children {
            collect(c, out);
        }
    }
    let mut depths = Vec::new();
    for b in &d.blocks {
        collect(b, &mut depths);
    }
    assert_eq!(depths, vec![0, 1, 2], "got {:?}", depths);
}

#[test]
fn fenced_code_captures_literal_and_language() {
    let src = "```rust\nfn main() {}\n```\n";
    let d = parse(src);
    let b = &d.blocks[0];
    assert_eq!(
        b.kind,
        BlockKind::CodeBlock {
            lang: Some("rust".into()),
            fence: '`',
            fence_len: 3,
            closed: true,
            chash: content_hash(&src.as_bytes()[b.src.clone()])
        }
    );
    assert!(b.literal.contains("fn main()"), "literal={:?}", b.literal);
}

#[test]
fn oversized_fenced_code_does_not_duplicate_body_in_ast() {
    let body = "x".repeat(MAX_CODE_LITERAL_BYTES + 1);
    let src = format!("```text\n{body}\n```\n");
    let d = parse(&src);
    let b = &d.blocks[0];
    assert!(matches!(b.kind, BlockKind::CodeBlock { .. }));
    assert!(b.literal.is_empty(), "大代码块不应再复制 literal");
    assert!(src[b.src.clone()].contains(&body));
}

#[test]
fn oversized_unicode_code_does_not_leave_a_truncated_literal() {
    let body = "中".repeat(MAX_CODE_LITERAL_BYTES / 3 + 2);
    let src = format!("```text\n{body}\n```\n");
    let d = parse(&src);
    assert!(d.blocks[0].literal.is_empty());
}

#[test]
fn mermaid_fence_is_its_own_block_kind() {
    let src = "```mermaid\ngraph TD;\n```\n";
    let d = parse(src);
    assert_eq!(d.blocks[0].kind, BlockKind::Mermaid);
}

#[test]
fn unclosed_fence_is_marked_not_closed() {
    // 输入过程中围栏几乎总是未闭合的，这个状态必须能被渲染层区分，
    // 否则每敲一个字符代码块都会闪一下。
    let src = "```py\nprint(1)\n";
    let d = parse(src);
    match &d.blocks[0].kind {
        BlockKind::CodeBlock { closed, lang, .. } => {
            assert!(!closed, "should be open");
            assert_eq!(lang.as_deref(), Some("py"));
        }
        other => panic!("unexpected kind {:?}", other),
    }
}

#[test]
fn tilde_fence_is_distinguished_from_backtick() {
    let src = "~~~js\nlet a=1;\n~~~\n";
    let d = parse(src);
    match &d.blocks[0].kind {
        BlockKind::CodeBlock {
            fence, fence_len, ..
        } => {
            assert_eq!(*fence, '~');
            assert_eq!(*fence_len, 3);
        }
        other => panic!("unexpected kind {:?}", other),
    }
}
