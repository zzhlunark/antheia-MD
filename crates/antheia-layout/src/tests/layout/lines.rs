//! 行查找与行序：`line_at`、行区间有序不重叠、退化输入不 panic。

use super::*;

// ══════════════════════════════════════ 块定位 ══════════════════════════════

#[test]
fn line_at_finds_the_right_logical_line() {
    // 「第一行」= 3 个汉字 = 9 字节
    let src = "第一行\n第二行\n第三行\n";
    let doc = antheia_markdown::parse(src);
    let lay = layout_document(src, &doc, &params(), None, false);
    // 4 = 三行 + 末尾空行
    assert_eq!(lay.lines.len(), 4, "got {}", lay.lines.len());
    assert_eq!(lay.line_at(0), Some(0));
    assert_eq!(lay.line_at(5), Some(0), "5 仍在第一行内");
    assert_eq!(lay.line_at(12), Some(1), "第二行内");
    assert_eq!(lay.line_at(21), Some(2), "第三行内");
}

#[test]
fn binary_line_lookup_preserves_linear_boundary_semantics() {
    for src in [
        "",
        "a\r\nb\r\n",
        "# 标题\n\n段落\n\n- a\n- b\n\n```rs\nx\n```\n",
    ] {
        let layout =
            layout_document(src, &antheia_markdown::parse(src), &params(), None, false);
        for offset in 0..=src.len() + 1 {
            let mut expected = None;
            for (i, line) in layout.lines.iter().enumerate() {
                if offset < line.src.start {
                    break;
                }
                expected = Some(i);
                if offset <= line.src.end {
                    break;
                }
            }
            assert_eq!(
                layout.line_at(offset),
                expected,
                "source={src:?}, offset={offset}"
            );
        }
    }
}

#[test]
fn layout_lines_are_ordered_and_never_overlap() {
    // 行区间不含行尾 `\n`，所以相邻两行之间允许 1 字节的换行间隙，
    // 但不能重叠、不能乱序。
    let src = "# 标题\n\n段落\n\n- a\n- b\n\n> 引\n\n```rs\nx\n```\n\n尾\n";
    let doc = antheia_markdown::parse(src);
    let lay = layout_document(src, &doc, &params(), None, false);
    let mut prev_end = 0usize;
    for l in &lay.lines {
        assert!(
            l.src.start >= prev_end,
            "overlap: {:?} after {}",
            l.src,
            prev_end
        );
        assert!(
            src.get(l.src.clone()).is_some(),
            "invalid range {:?}",
            l.src
        );
        prev_end = l.src.end;
    }
    // 每行的 text 必须等于它 src 切片去掉标记后的结果 —— 用反向验证：
    // 没有任何文本字节被凭空制造或丢弃。
    for l in &lay.lines {
        let src_bytes = &src[l.src.start..l.src.end];
        let removed: usize = l.gaps.iter().map(|g| g.src.len()).sum();
        let kept: usize = src_bytes.len() - removed;
        assert_eq!(kept, l.text.len(), "kept bytes mismatch for {:?}", l.src);
    }
}

#[test]
fn degenerate_input_never_panics() {
    for src in [
        "",
        "\n",
        "\n\n",
        "#",
        "# ",
        "#".repeat(80).as_str(),
        "- ",
        ">",
        "> > > x",
        "**",
        "*",
        "~~",
        "`",
        "$",
        "[]()",
        "![](",
        "a **b",
        "|a|b|",
        "```",
        "~~~\n",
        "\t\t",
        "   \n  \n",
        "- [ ]",
        "1.",
        "[a](",
        "$x",
    ] {
        let doc = antheia_markdown::parse(src);
        let lay = layout_document(src, &doc, &params(), None, false);
        for l in &lay.lines {
            let covered: usize = l.runs.iter().map(|r| r.len).sum();
            assert_eq!(covered, l.text.len(), "src={:?}", src);
            check_roundtrip(l);
        }
    }
}
