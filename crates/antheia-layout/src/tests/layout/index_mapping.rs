//! 坐标映射：`text_index` / `src_index` 往返、gap 吸附、CJK 字节偏移。

use super::*;

// ══════════════════════════════════════ 坐标映射 ══════════════════════════════

/// 逐字符（而不是逐字节）检查映射单调且落在边界上。
fn check_char_positions(l: &LinePlan, src: &str) {
    let mut prev = None;
    for (ci, _) in l.text.char_indices() {
        let s = l.src_index(ci);
        assert!(
            src.is_char_boundary(s),
            "text char {} -> src {} splits a char",
            ci,
            s
        );
        if let Some(p) = prev {
            assert!(s > p, "not increasing at text char {}", ci);
        }
        prev = Some(s);
    }
}

#[test]
fn index_roundtrip_holds_for_many_documents() {
    let docs = [
        "# 标题\n",
        "普通段落\n",
        "- **粗** 项\n",
        "> 引用 `code`\n",
        "a [l](u) b ~~s~~ c\n",
        "中文**加粗**继续\n",
        "1. one\n2. two\n",
        "- [ ] todo\n- [x] done\n",
        "![img](p.png)\n",
        "行尾两空格  \n",
        "no markers at all\n",
    ];
    for src in docs {
        let doc = antheia_markdown::parse(src);
        let lay = layout_document(src, &doc, &params(), None, false);
        for l in &lay.lines {
            check_roundtrip(l);
        }
    }
}

#[test]
fn line_start_maps_to_text_index_zero() {
    for src in ["# 标题\n", "- 项\n", "> 引用\n", "普通\n"] {
        let l = plan(src);
        assert_eq!(l.text_index(l.src.start), 0, "src={:?}", src);
    }
}

#[test]
fn text_index_inside_a_marker_snaps_to_the_content_boundary() {
    // `# 标题`：gap 是 0..2。落在 gap 里的偏移一律映射到 text 的 0。
    let l = plan("# 标题\n");
    assert!(l.is_marker(1), "offset 1 should be inside the marker");
    assert_eq!(l.text_index(0), 0);
    assert_eq!(l.text_index(1), 0, "gap 内部必须吸附到边界");
    assert_eq!(l.text_index(2), 0);
}

#[test]
fn marker_interior_is_detected() {
    let l = plan("**粗**\n");
    assert!(l.is_marker(1));
    assert!(!l.is_marker(0), "gap 起点算内容边界");
    assert!(!l.is_marker(2), "gap 终点算内容边界");
}

#[test]
fn adjacent_text_positions_map_to_distinct_source_positions() {
    // 若两个相邻的字符映射到同一个源码偏移，光标按右键会「卡住」。
    let l = plan("a **b** c\n");
    let mut prev = None;
    for i in 0..=l.text.len() {
        if !l.text.is_char_boundary(i) {
            continue;
        }
        let s = l.src_index(i);
        if let Some(p) = prev {
            assert!(s > p, "not strictly increasing at {}: {} then {}", i, p, s);
        }
        prev = Some(s);
    }
}

#[test]
fn src_index_is_monotonically_increasing() {
    let l = plan("a **b** `c` [d](e)\n");
    let mut prev = 0usize;
    for i in 0..=l.text.len() {
        if !l.text.is_char_boundary(i) {
            continue;
        }
        let s = l.src_index(i);
        assert!(s >= prev, "went backwards at {}: {} then {}", i, prev, s);
        prev = s;
    }
}

#[test]
fn editing_at_a_snapped_position_never_lands_inside_a_marker() {
    // 在每个可停靠的文本位置反查源码偏移，都必须落在内容里而不是标记里。
    for src in [
        "# 标题\n",
        "a **b** c\n",
        "- `x`\n",
        "> **y**\n",
        "![i](p)\n",
    ] {
        let l = plan(src);
        for i in 0..=l.text.len() {
            if !l.text.is_char_boundary(i) {
                continue;
            }
            let s = l.src_index(i);
            assert!(
                !l.is_marker(s),
                "src={:?} text_idx={} -> src={} inside marker",
                src,
                i,
                s
            );
        }
    }
}

#[test]
fn snap_out_of_gaps_moves_the_caret_onto_the_content_side() {
    // 吸附到 gap 的**右端**（内容侧），不是左端（标记前）。
    //
    // 原来吸附到左端，于是光标停在 `#` 之前；在那里按回车得到
    // `\n# 标题`，标题语法被拆散。落到右端（2）则正好在「标」前面，
    // 是标题内容的起点。
    let l = plan("# 标题\n");
    assert_eq!(l.snap_out_of_gaps(0), 2, "`#` 前的位置应落到内容起点");
    assert_eq!(l.snap_out_of_gaps(1), 2, "gap 内部落到内容起点");
    assert_eq!(l.snap_out_of_gaps(2), 2, "内容起点本身不动");
    assert_eq!(l.snap_out_of_gaps(3), 3, "内容区不受影响");
}

/// **落在行内标记边界时，回车不能把标记剖开。**
///
/// 用户原话：「换行之后会把那一行最后一个字带上」。
///
/// `普通**加粗**文字` 里第二个 `**` 是 gap `14..16`。光标停在 14
/// （`粗` 之后、`**` 之前）看着合法，但源码里粗体还没闭合 ——
/// 在那里插换行会得到 `普通**加粗` + `**文字`，上一行缺个 `**`，
/// 渲染时星号凭空出现，「粗」看起来像被推到了新行。
///
/// 吸附到右端（16）则得到完整的两行，视觉上什么都没移动。
#[test]
fn snapping_never_leaves_an_inline_marker_unclosed() {
    let src = "普通**加粗**文字\n";
    let l = plan(src);
    // 第二个 `**` 的位置：11..14 是「粗」，14..16 是 `**`
    assert_eq!(l.snap_out_of_gaps(14), 16, "应吸附到 `**` 之后");
    assert_eq!(l.snap_out_of_gaps(15), 16, "`**` 内部同样吸附到之后");
    // 第一个 `**`（6..8）：吸附到 8，落进粗体内容起点
    assert_eq!(l.snap_out_of_gaps(6), 8);
    assert_eq!(l.snap_out_of_gaps(7), 8);
}

#[test]
fn cjk_offsets_are_bytes_but_never_split_a_character() {
    // 汉字 3 字节。整套坐标系是**字节**，但任何可停靠的位置
    // 都必须落在字符边界上 —— 否则光标会插进汉字中间，
    // 屏幕上表现为「半个字」。
    //
    // 注意不是每个字节偏移都是字符边界（汉字中间的字节不是），
    // 所以这里遍历的是「字符边界」而不是「所有字节」。
    let src = "中文**加粗**结束\n";
    let l = plan(src);
    assert_eq!(l.text, "中文加粗结束");
    let mut checked = 0;
    for i in 0..=l.text.len() {
        if !l.text.is_char_boundary(i) {
            continue;
        }
        let s = l.src_index(i);
        assert!(
            src.is_char_boundary(s),
            "text {} -> src {} splits a character",
            i,
            s
        );
        checked += 1;
    }
    check_char_positions(&l, src);
    // 6 个汉字 = 6 个起点 + 1 个末尾位置
    assert_eq!(checked, 7, "should have visited every char boundary");
    check_roundtrip(&l);
}

#[test]
fn gaps_are_sorted_and_disjoint() {
    for src in ["a **b** `c` ~~d~~ [e](f)\n", "**a** and **b** and `c`\n"] {
        let l = plan(src);
        let mut prev_end = 0;
        for g in &l.gaps {
            assert!(g.src.start >= prev_end, "gap overlap in {:?}", l.gaps);
            assert!(g.src.start < g.src.end, "empty gap {:?}", g);
            prev_end = g.src.end;
        }
    }
}

#[test]
fn gap_at_is_exactly_the_text_index_of_the_gap_start() {
    // gap.at 必须是 gap 起点在 text 里的位置。这里错一位，
    // 整张映射表就系统性偏移，光标会「整体偏一个字符」。
    for src in [
        "a **b** c\n",
        "# t\n",
        "- **x**\n",
        "> `y` z\n",
        "a `b` `c` d\n",
        "**a** and **b**\n",
        "![i](p) x\n",
    ] {
        let l = plan(src);
        for g in &l.gaps {
            assert_eq!(
                l.text_index(g.src.start),
                g.at,
                "src={:?} gap={:?} at={}",
                src,
                g.src,
                g.at
            );
        }
    }
}
