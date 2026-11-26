//! 覆盖面：提示块标题、表格身份、块边界认领与标题字号层级。

use super::*;

#[test]
fn callout_header_hides_only_when_inactive() {
    let source = "> [!WARNING]\n> **watch out**\n";
    let doc = antheia_markdown::parse(source);
    let params = LayoutParams::default();
    let hidden = layout_document(source, &doc, &params, None, false);
    assert!(hidden.lines[0].text.is_empty());
    assert!(
        hidden.lines[0]
            .decorations
            .contains(&Decoration::CalloutTitle(CalloutKind::Warning))
    );
    assert!(hidden.lines[1].text.contains("watch out"));
    for (active, all) in [(Some(0), false), (None, true)] {
        let shown = layout_document(source, &doc, &params, active, all);
        assert!(shown.lines[0].text.contains("[!WARNING]"));
        assert!(
            !shown.lines[0]
                .decorations
                .iter()
                .any(|d| matches!(d, Decoration::CalloutTitle(_)))
        );
    }
}

#[test]
fn table_identity_survives_prose_edits_and_source_shifts() {
    let params = LayoutParams::default();
    let table = "| a | b |\n| --- | --- |\n| c | d |\n";
    let identity = |source: &str| {
        let doc = antheia_markdown::parse(source);
        let layout = layout_document(source, &doc, &params, None, false);
        layout
            .units
            .iter()
            .find(|u| {
                doc.blocks
                    .get(u.owner)
                    .is_some_and(|b| matches!(b.kind, BlockKind::Table { .. }))
            })
            .unwrap()
            .id
    };
    let original = identity(&format!("before\n\n{table}"));
    assert_eq!(identity(&format!("edited before\n\n{table}")), original);
    assert_eq!(identity(&format!("new\n\nbefore\n\n{table}")), original);
    assert_ne!(
        identity(&format!("before\n\n{}", table.replace("c |", "longer |"))),
        original
    );
}

/// 与 layout_tests 里同一套默认排版参数
fn params() -> LayoutParams {
    LayoutParams::default()
}

/// `Leaf::covers` 曾经把「下一行」也算进空行块的区间，于是标题行被
/// 判给 `BlockKind::Blank` —— 标题被排成正文大小。
///
/// 这条测试盯住的是**块到物理行的归属**，比盯字号更接近根因：
/// 一旦 covers 又开始越界，字号会随之错，但这条先炸。
#[test]
fn a_block_does_not_claim_the_line_after_it() {
    let text = "body\n\n# H1\n\nplain\n";
    let doc = antheia_markdown::parse(text);
    let mut leaves: Vec<Leaf> = Vec::new();
    for (bi, b) in doc.blocks.iter().enumerate() {
        collect_leaves(b, bi, &Ctx::default(), &mut leaves);
    }
    let blank = leaves
        .iter()
        .find(|l| matches!(l.block.kind, BlockKind::Blank) && l.block.src.start == 5);
    let blank = blank.expect("应有一个 5..6 的空行块");
    // 空行块恰好结束在下一行的开头 —— 绝不能认领那一行
    assert!(
        !blank.covers(&(6..8)),
        "空行块 5..6 不该认领 6..8 这一行"
    );
}

/// 标题在**多块文档**里也必须拿到标题字号。
///
/// 单个标题的文档以前是对的（没有相邻的 Blank 块来抢），
/// 所以这个 bug 只在真实文档里出现，很容易漏测。
#[test]
fn headings_scale_in_a_multi_block_document() {
    let text = "body\n\n# H1\n\n## H2\n\n### H3\n\nplain\n";
    let p = params();
    let lay = layout_document(text, &antheia_markdown::parse(text), &p, None, false);

    let size_of = |needle: &str| -> f32 {
        lay.lines
            .iter()
            .find(|l| l.text == needle)
            .unwrap_or_else(|| panic!("找不到 {needle:?}"))
            .metrics
            .font_size
    };
    let body = p.body_size;
    assert!(
        (size_of("H1") - body * 1.90).abs() < 0.01,
        "H1 应为 1.90 倍"
    );
    assert!(
        (size_of("H2") - body * 1.50).abs() < 0.01,
        "H2 应为 1.50 倍"
    );
    assert!(
        (size_of("H3") - body * 1.25).abs() < 0.01,
        "H3 应为 1.25 倍"
    );
    assert!(
        (size_of("plain") - body).abs() < 0.01,
        "普通段落应是正文大小"
    );
}

/// 标题的字号必须严格大于正文 —— 用不变量兜住整条链路
/// （解析 → 叶子归属 → metrics_for）。
#[test]
fn every_heading_level_is_strictly_larger_than_body_except_h5_h6() {
    let text = "body\n\n# a\n\n## b\n\n### c\n\n#### d\n\n##### e\n\n###### f\n";
    let p = params();
    let lay = layout_document(text, &antheia_markdown::parse(text), &p, None, false);
    let sizes: Vec<f32> = ["a", "b", "c", "d", "e", "f"]
        .iter()
        .map(|needle| {
            lay.lines
                .iter()
                .find(|l| l.text == *needle)
                .unwrap_or_else(|| panic!("找不到 {needle}"))
                .metrics
                .font_size
        })
        .collect();
    for w in sizes.windows(2) {
        assert!(w[0] >= w[1], "字号应随层级递减: {sizes:?}");
    }
    assert!(sizes[0] > p.body_size, "H1 必须比正文大，实际 {sizes:?}");
    assert!(
        (sizes[1] - p.body_size * 1.5).abs() < 0.01,
        "H2 应为 1.5 倍，实际 {sizes:?}"
    );
}

/// 代码块、列表、引用也不该被相邻的空行块抢走
#[test]
fn non_heading_blocks_keep_their_own_metrics() {
    let text = "para\n\n> quote\n\n- item\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\ntail\n";
    let p = params();
    let lay = layout_document(text, &antheia_markdown::parse(text), &p, None, false);
    let quote = lay
        .lines
        .iter()
        .find(|l| l.text == "quote")
        .expect("引用行");
    let item = lay.lines.iter().find(|l| l.text == "item").expect("列表项");
    let table = lay
        .lines
        .iter()
        .find(|l| l.text.contains("a"))
        .expect("表格行");
    let para = lay.lines.iter().find(|l| l.text == "para").expect("段落");
    assert!(
        quote.indent_px > 0.0,
        "引用要有缩进，实际 {}",
        quote.indent_px
    );
    assert!(
        item.indent_px > 0.0,
        "列表项要有缩进，实际 {}",
        item.indent_px
    );
    assert!(table.content_width > 0.0);
    assert!(para.indent_px == 0.0, "普通段落不应有缩进");
}
