//! 分隔线与 front matter、提示块（callout）标题识别。

use super::*;

// ── front matter ──────────────────────────────────────────────

#[test]
fn commonmark_thematic_break_forms_parse_as_rules() {
    for src in ["---\n", "----\n", "- - -\n", "***\n", "* * *\n", "___\n", "   ---\n"] {
        assert!(
            parse(src)
                .blocks
                .iter()
                .any(|b| matches!(b.kind, BlockKind::ThematicBreak)),
            "{src:?} 应是分隔线"
        );
    }
    assert!(matches!(
        parse("标题\n---\n").blocks[0].kind,
        BlockKind::Heading { level: 2 }
    ));
    assert!(
        !parse("    ---\n")
            .blocks
            .iter()
            .any(|b| matches!(b.kind, BlockKind::ThematicBreak)),
        "四空格缩进应是代码块"
    );
}

#[test]
fn front_matter_becomes_its_own_block() {
    let src = "---\ntitle: 标题\ntags: [a, b]\n---\n\n正文\n";
    let doc = parse(src);
    assert!(
        matches!(doc.blocks[0].kind, BlockKind::FrontMatter),
        "首块应当是 FrontMatter，实际 {:?}",
        doc.blocks[0].kind
    );
    // `---\ntitle: 标题\ntags: [a, b]\n---` 的 UTF-8 字节长度。
    // 注意「标题」两个汉字各占 3 字节，不是字符数。
    assert_eq!(
        doc.blocks[0].src,
        0..34,
        "区间必须覆盖整个 front matter（不含闭合行之后的换行）"
    );
    assert!(doc.blocks[0].literal.contains("title: 标题"));
    // 正文仍然是普通段落，没有被吞掉
    assert!(
        doc.blocks.iter().any(|b| matches!(b.kind, BlockKind::Paragraph)),
        "正文段落必须还在"
    );
}

#[test]
fn front_matter_without_closing_fence_is_not_front_matter() {
    // 未闭合：正在输入 `---` 的中间态，不能整篇变色
    let src = "---\ntitle: x\n";
    let doc = parse(src);
    assert!(
        !doc.blocks
            .iter()
            .any(|b| matches!(b.kind, BlockKind::FrontMatter)),
        "未闭合不该被认成 front matter"
    );
}

#[test]
fn a_thematic_break_followed_by_body_is_not_front_matter() {
    // 用户打一条分隔线，后面跟几屏正文 —— 最常见的误吞场景。
    let src = "---\n\n第一段\n\n第二段\n\n第三段\n\n第四段\n";
    assert_eq!(
        front_matter_span(src),
        None,
        "空行超过上限就必须放弃，否则正文会被整段吞掉"
    );
    let doc = parse(src);
    assert!(
        !doc.blocks
            .iter()
            .any(|b| matches!(b.kind, BlockKind::FrontMatter)),
        "不该被认成 front matter"
    );
}

#[test]
fn front_matter_must_start_at_byte_zero() {
    assert_eq!(front_matter_span("\n---\na: 1\n---\n"), None);
    assert_eq!(front_matter_span(" ---\na: 1\n---\n"), None);
    assert!(front_matter_span("---\na: 1\n---\n").is_some());
}

#[test]
fn front_matter_is_literal_so_yaml_is_not_parsed_as_markdown() {
    // `**粗体**` 在 front matter 里必须原样保留，不能被当成行内标记。
    let src = "---\ntitle: **不是粗体**\n---\n\n正文\n";
    let doc = parse(src);
    let fm = &doc.blocks[0];
    assert!(matches!(fm.kind, BlockKind::FrontMatter));
    assert!(
        fm.inlines.is_empty(),
        "front matter 不该产生任何行内片段，实际 {:?}",
        fm.inlines
    );
    assert!(fm.literal.contains("**不是粗体**"));
}

#[test]
fn front_matter_only_document_parses() {
    let src = "---\ntitle: x\n---";
    let doc = parse(src);
    let fm: Vec<_> = doc
        .blocks
        .iter()
        .filter(|b| matches!(b.kind, BlockKind::FrontMatter))
        .collect();
    assert_eq!(fm.len(), 1, "有且只有一个 front matter 块");
    assert_eq!(fm[0].src, 0..src.len(), "整篇都是 front matter");
    // front matter 之后的块只能是空壳（空行被 pulldown 丢掉后可能
    // 残留零长块），不能有实质内容。
    let rest: Vec<_> = doc.blocks[1..]
        .iter()
        .filter(|b| !b.src.is_empty() && !matches!(b.kind, BlockKind::Blank))
        .collect();
    assert!(rest.is_empty(), "除 front matter 外不该有实质内容，实际 {rest:?}");
}

/// pulldown 只认「标记独占一行」；同行自定义标题与 Obsidian 的折叠
/// 标志（`]-`）都靠源码级 `detect_callout_head` 补认 —— 这也让
/// README 承诺的「`[!NOTE]` 后可跟自定义标题」真正生效（此前
/// pulldown 对它返回 None，标题分支根本没机会跑）。
#[test]
fn callout_head_is_detected_from_source_inclusively() {
    for (src, kind_expected, folded) in [
        ("> [!NOTE]\n> 内容\n", true, false),
        ("> [!NOTE] 标题\n> 内容\n", true, false),
        ("> [!NOTE]-\n> 内容\n", true, true),
        ("> [!NOTE]- 标题\n> 内容\n", true, true),
        ("> [!TIP]-\n> 内容\n", true, true),
        // `-` 必须紧贴闭合 `]`：标题里碰巧出现 `]-` 不算折叠
        ("> [!NOTE] 注意]-\n> 内容\n", true, false),
        // 正文里出现 `[!NOTE]` 不是 callout —— 必须在行头
        ("> 正文提到 [!NOTE]\n> 内容\n", false, false),
        // 未收录类型照样是提示块（Obsidian 行为），折叠标志照认
        ("> [!FOO]-\n> 内容\n", true, true),
        ("> [!FOO] 部署\n> 内容\n", true, false),
        ("> [!info]\n> 内容\n", true, false),
        // 名字得像个单词：空白 / 空 / 过长不算
        ("> [!FOO BAR]\n> 内容\n", false, false),
        ("> [!]\n> 内容\n", false, false),
    ] {
        let doc = parse(src);
        assert_eq!(
            doc.blocks[0].callout.is_some(),
            kind_expected,
            "callout 判定：{src:?}"
        );
        assert_eq!(doc.blocks[0].callout_fold, folded, "折叠标志：{src:?}");
    }
}

/// 自定义类型落到 `Custom` 变体；名字不进枚举，显示层从源码提取。
#[test]
fn unknown_callout_types_become_custom() {
    let doc = parse("> [!FOO]-\n> 内容\n");
    assert_eq!(doc.blocks[0].callout, Some(CalloutKind::Custom));
    let doc = parse("> [!FOO BAR]\n> 内容\n");
    assert_eq!(doc.blocks[0].callout, None);
}

#[test]
fn callouts_keep_container_ranges_and_nested_tables() {
    for (tag, kind) in [
        ("NOTE", CalloutKind::Note),
        ("tip", CalloutKind::Tip),
        ("IMPORTANT", CalloutKind::Important),
        ("WARNING", CalloutKind::Warning),
        ("CAUTION", CalloutKind::Caution),
    ] {
        let source = format!(
            "> [!{tag}]\n> text\n>\n> | a | b |\n> | --- | --- |\n> | c | d |\n\nend\n"
        );
        let doc = parse(&source);
        let quote = &doc.blocks[0];
        assert_eq!(quote.kind, BlockKind::Quote);
        assert_eq!(quote.callout, Some(kind));
        assert!(
            quote
                .children
                .iter()
                .any(|b| matches!(b.kind, BlockKind::Table { .. }))
        );
        assert!(
            doc.blocks
                .windows(2)
                .all(|b| b[0].src.end <= b[1].src.start)
        );
    }
    assert_eq!(
        parse("> [!UNKNOWN]\n> text\n").blocks[0].callout,
        Some(CalloutKind::Custom)
    );
}
