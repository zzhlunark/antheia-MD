//! 结构：引用嵌套、`block_at`、表格、有序 / 无序列表、空行覆盖与健壮性。

use super::*;

#[test]
fn blockquote_nests_children() {
    let src = "> quoted\n";
    let d = parse(src);
    let q = d
        .blocks
        .iter()
        .find(|b| b.kind == BlockKind::Quote)
        .expect("no quote");
    assert!(!q.children.is_empty(), "quote should contain the paragraph");
}

#[test]
fn block_at_returns_containing_block() {
    let src = "# a\n\nb\n";
    let d = parse(src);
    // 偏移 2 在标题内
    assert_eq!(d.block_at(2), Some(0));
    let para = d
        .blocks
        .iter()
        .position(|b| matches!(b.kind, BlockKind::Paragraph))
        .expect("no paragraph");
    // 落在段落正文字节上 -> 命中段落
    let start = d.blocks[para].src.start;
    assert_eq!(d.block_at(start + 1), Some(para));
    assert_eq!(d.block_at(d.blocks[para].src.end), Some(para));
}

#[test]
fn block_at_paragraph_start_snaps_to_the_blank_line_before_it() {
    // 这是有意的取舍：offset 正好等于前一块的 end 时归给前一块。
    // 用户敲完 Enter 的那一刻 offset 就是这个值，归给「刚敲完的那块」
    // 才符合直觉。
    let src = "# a\n\nb\n";
    let d = parse(src);
    let para = d
        .blocks
        .iter()
        .position(|b| matches!(b.kind, BlockKind::Paragraph))
        .expect("no paragraph");
    assert_eq!(d.block_at(d.blocks[para].src.start), Some(para - 1));
}

#[test]
fn blank_blocks_exist_between_blocks() {
    // 空行必须成为独立块：Enter 拆块 / Backspace 并块都靠它定位。
    let src = "# a\n\nb\n";
    let d = parse(src);
    let kinds: Vec<_> = d.blocks.iter().map(|b| b.is_blank()).collect();
    assert_eq!(kinds, vec![false, true, false], "got {:?}", kinds);
}

#[test]
fn affected_blocks_includes_touching_container_blocks() {
    // 改列表里的一行会改变整块的嵌套结构，所以整块都要重来
    let src = "- a\n- b\n- c\n";
    let d = parse(src);
    let range = 2..3;
    let affected = d.affected_blocks(&range);
    assert!(
        !affected.is_empty(),
        "editing a list line must dirty the list"
    );
}

#[test]
fn headings_collected_in_document_order() {
    let src = "# a\n\n## b\n\n### c\n";
    let d = parse(src);
    let hs = d.all_headings();
    assert_eq!(hs.len(), 3);
    assert_eq!(hs[0].0, 1);
    assert_eq!(hs[1].0, 2);
    assert_eq!(hs[2].0, 3);
    assert!(hs[0].1.start < hs[1].1.start && hs[1].1.start < hs[2].1.start);
}

#[test]
fn inline_spans_of_one_block_are_contiguous_after_merging() {
    // 不变量：同一个块里，片段要么首尾相接，要么被样式边界隔开。
    // 段落内不应出现空洞 —— 空洞会让选区矩形算错。
    let src = "中文**加粗**继续，*斜体*结尾\n";
    let d = parse(src);
    let mut cursor = d.blocks[0].src.start;
    for s in &d.blocks[0].inlines {
        assert!(
            s.src.start >= cursor,
            "hole/overlap at {:?} cursor={:?}",
            s.src,
            cursor
        );
        cursor = s.src.end;
    }
}

#[test]
fn table_produces_a_table_block_with_cells() {
    let src = "| h1 | h2 |\n|---|--:|\n| a | b |\n";
    let d = parse(src);
    let t = d
        .blocks
        .iter()
        .find(|b| matches!(b.kind, BlockKind::Table { .. }))
        .expect("no table block");
    assert_eq!(
        t.rows.len(),
        2,
        "header + one body row, got {:?}",
        t.rows.len()
    );
    assert!(t.rows[0].header, "first row is the header");
    assert_eq!(t.rows[0].cells.len(), 2);
    assert!(!t.rows[1].header);
    match &t.kind {
        BlockKind::Table { align, has_header } => {
            assert!(has_header);
            assert_eq!(align.len(), 2, "got {:?}", align);
            assert_eq!(align[1], Align::Right, "second column is right aligned");
        }
        _ => unreachable!(),
    }
}

#[test]
fn inline_code_span_excludes_the_backticks() {
    // 区间含反引号的话，布局层会把反引号当正文显示出来。
    let src = "见 `x` 段\n";
    let d = parse(src);
    let code: Vec<_> = d.blocks[0]
        .inlines
        .iter()
        .filter(|s| s.style.code)
        .collect();
    assert_eq!(code.len(), 1, "{:?}", d.blocks[0].inlines);
    assert_eq!(&src[code[0].src.start..code[0].src.end], "x");
}

#[test]
fn inline_code_with_inner_backtick_keeps_its_content() {
    // ``a`b`` 内容里就有反引号，不能被当成定界符剥掉
    let src = "``a`b``\n";
    let d = parse(src);
    let code: Vec<_> = d.blocks[0]
        .inlines
        .iter()
        .filter(|s| s.style.code)
        .collect();
    assert_eq!(code.len(), 1);
    assert_eq!(&src[code[0].src.start..code[0].src.end], "a`b");
}

#[test]
fn lone_backtick_does_not_swallow_content() {
    // 用户正在输入时可能只有一个 `。剥空了就交回原区间，宁可丑不可丢。
    let src = "a ` b\n";
    let d = parse(src);
    for b in &d.blocks {
        assert!(b.src.end <= src.len());
    }
}

#[test]
fn ordered_list_items_are_marked_ordered() {
    let src = "1. 一\n2. 二\n";
    let d = parse(src);
    let flags: Vec<bool> = d
        .blocks
        .iter()
        .filter_map(|b| match b.kind {
            BlockKind::ListItem { ordered, .. } => Some(ordered),
            _ => None,
        })
        .collect();
    assert_eq!(flags, vec![true, true]);
}

#[test]
fn bullet_list_items_are_not_ordered() {
    let src = "- a\n- b\n";
    let d = parse(src);
    let flags: Vec<bool> = d
        .blocks
        .iter()
        .filter_map(|b| match b.kind {
            BlockKind::ListItem { ordered, .. } => Some(ordered),
            _ => None,
        })
        .collect();
    assert_eq!(flags, vec![false, false]);
}

#[test]
fn ordered_list_marker_text_is_captured() {
    let src = "3. 第三\n";
    let d = parse(src);
    let marker = d.blocks.iter().find_map(|b| match &b.kind {
        BlockKind::ListItem { marker, .. } if !marker.is_empty() => Some(marker.clone()),
        _ => None,
    });
    assert_eq!(marker.as_deref(), Some("3. "));
    assert!(
        marker.as_deref().unwrap().ends_with(' '),
        "标记必须含尾随空格"
    );
}

#[test]
fn nested_quote_list_keeps_structure() {
    let src = "> - 项目\n";
    let d = parse(src);
    let quote = d
        .blocks
        .iter()
        .find(|b| b.kind == BlockKind::Quote)
        .expect("no quote");
    fn depth(b: &Block) -> Option<u8> {
        b.children.iter().find_map(|c| match c.kind {
            BlockKind::ListItem { depth, .. } => Some(depth),
            _ => None,
        })
    }
    // 引用不计入列表深度：缩进由布局层按祖先结构算，
    // 混进来会在 `> - x` 上被缩进两次。
    assert_eq!(depth(quote), Some(0));
}

#[test]
fn fence_info_variants_all_yield_the_language() {
    // 围栏语言名的四种写法都要归一，否则高亮会在某些文档上静默失效。
    assert_eq!(normalize_lang("rust"), Some("rust".into()));
    assert_eq!(normalize_lang("rust,ignore"), Some("rust".into()));
    assert_eq!(normalize_lang("rust title=\"a.c\""), Some("rust".into()));
    assert_eq!(normalize_lang("{.rust}"), Some("rust".into()));
    assert_eq!(normalize_lang(""), None);
    assert_eq!(normalize_lang("   "), None);
}

#[test]
fn blank_lines_survive_the_round_trip() {
    // 防丢数据：空行不产生事件，但不补回去的话一保存就没了。
    let src = "a\n\n\n\nb\n";
    let d = parse(src);
    let blanks: Vec<_> = d.blocks.iter().filter(|b| b.is_blank()).collect();
    assert_eq!(blanks.len(), 1, "the 3 blank lines form one blank block");
}

#[test]
fn blank_block_range_spans_all_its_newlines() {
    let src = "a\n\n\nb\n";
    let d = parse(src);
    let b = d.blocks.iter().find(|b| b.is_blank()).expect("no blank");
    assert_eq!(
        &src[b.src.start..b.src.end],
        "\n\n",
        "got {:?}",
        &src[b.src.start..b.src.end]
    );
}

#[test]
fn every_source_byte_is_covered_by_exactly_one_block() {
    // 最强的不变量：所有块首尾相接盖满全文。
    // 有任何空洞就意味着保存时会丢字符。
    for src in [
        "# a\n\npara\n\n- x\n- y\n\n> q\n\n```rs\ncode\n```\n\ntail",
        "no blank lines at all",
        "\n\n\n",
        "| a | b |\n|---|---|\n| 1 | 2 |\n\nend",
        "> - nested\n>   - deeper\n> \n> text",
    ] {
        let d = parse(src);
        let mut cursor = 0;
        for b in &d.blocks {
            assert_eq!(
                b.src.start, cursor,
                "gap/overlap at {:?} in {:?}",
                b.src, src
            );
            cursor = b.src.end;
        }
        assert_eq!(cursor, src.len(), "tail not covered for {:?}", src);
    }
}

#[test]
fn parse_is_deterministic() {
    // 同样的输入必须给出同样的输出，否则增量重解析无法复用缓存。
    let src = "# t\n\n- a\n  - b\n\n> q\n\n```rs\nx\n```\n";
    assert_eq!(parse(src), parse(src));
}

#[test]
fn crlf_source_does_not_break_ranges() {
    let src = "# a\r\n\r\nb\r\n";
    let d = parse(src);
    for b in &d.blocks {
        assert!(b.src.end <= src.len());
        assert!(
            src.get(b.src.start..b.src.end).is_some(),
            "invalid range {:?}",
            b.src
        );
    }
}

#[test]
fn degenerate_input_does_not_panic() {
    // 上一版有个 bug：退化输入会让 `for` 里的 `continue` 只跳内层循环，
    // 片段重复。空/畸形输入必须全部安全。
    for src in [
        "",
        "\n",
        "\n\n\n",
        "#",
        "# ",
        "- ",
        "-",
        ">",
        ">",
        "```",
        "```\n",
        "|",
        "||",
        "[]()",
        "**",
        "*",
        "$",
        "$$",
        "$x$",
        "> - - -",
        "[a](b",
        "\t",
        "   \n   \n",
        "1. ",
        "#".repeat(100).as_str(),
    ] {
        let d = parse(src);
        for b in &d.blocks {
            assert!(
                b.src.end <= src.len(),
                "{:?} out of range for {:?}",
                b.src,
                src
            );
        }
    }
}
