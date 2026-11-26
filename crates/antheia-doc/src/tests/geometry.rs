//! 行几何：总高、行 y 前缀和、可见区间、健壮性与 `RowBox`。

use super::*;

#[test]
fn total_height_grows_with_the_document() {
    // "one\n" 有 **2** 行：「one」和末尾换行之后那条空行
    let mut d = doc("one\n");
    let h1 = d.total_height();
    let n1 = d.layout().lines.len();
    assert_eq!(n1, 2);

    d.set_selection_raw(Selection::caret(3));
    d.insert("two\nthree\n");
    let h2 = d.total_height();
    let n2 = d.layout().lines.len();

    // 变成 4 行，高度至少要翻倍（留一点余量，别写死倍数）
    assert_eq!(n2, 4);
    assert!(h2 > h1 * 1.8, "高度应随行数增长: {h1} → {h2}");
}

#[test]
fn y_of_line_is_monotonic() {
    let src = "a\nb\nc\nd\ne\n";
    let d = doc(src);
    let mut prev = -1.0;
    for i in 0..d.layout().lines.len() {
        let y = d.y_of_line(i);
        assert!(y >= prev, "y must not decrease at line {}", i);
        prev = y;
    }
}

#[test]
fn visible_range_covers_the_viewport_plus_overscan() {
    let src: String = (0..200).map(|i| format!("line {i}\n")).collect();
    let d = doc(&src);
    let r = d.visible_range(0.0, 400.0, 2);
    assert!(r.start <= 2);
    assert!(r.end >= 4);
    assert!(r.end <= d.layout().lines.len());
}

#[test]
fn empty_document_has_one_empty_line_for_the_caret_to_live_in() {
    let d = doc("");
    assert_eq!(
        d.layout().lines.len(),
        1,
        "空文档也要有一条空行，光标才有地方待"
    );
    assert!(d.layout().lines[0].text.is_empty());
    assert_eq!(d.visible_range(0.0, 400.0, 2), 0..1);
}

// ── 健壮性 ──────────────────────────────────────────

// ══════════════════════════════════════ 几何（光标错位的根源）══════════════════

#[test]
fn y_of_line_is_a_prefix_sum_and_matches_accumulation() {
    // 前缀和与「逐行累加」必须一致，且单调递增。
    // 之前两套算法各算各的（间距常量不一样），光标因此整体错位。
    let src = "# t\n\n段落一\n\n段落二\n\n- 列表\n";
    let d = doc(src);
    let mut manual = 0.0f32;
    let mut prev: Option<usize> = None;
    for (i, l) in d.layout().lines.iter().enumerate() {
        if let Some(b) = prev
            && b != l.block_index
        {
            manual += d.block_gap();
        }
        prev = Some(l.block_index);
        assert_eq!(d.y_of_line(i), manual, "line {i}");
        manual += l.metrics.line_height;
    }
    assert_eq!(d.total_height(), manual);
}

#[test]
fn block_gap_is_actually_applied_between_blocks() {
    let d = doc("# a\n\nb\n");
    let gap = d.block_gap();
    assert!(gap > 0.0, "块间必须留白");
    // 第二行在第一块之后，y 里必须含一次块间距
    let y0 = d.y_of_line(0);
    let h0 = d.line_height_of(0);
    assert!(d.y_of_line(1) > y0 + h0, "第二行应在第一行之下且留了白");
}

#[test]
fn visible_range_and_y_of_line_agree_on_which_lines_are_visible() {
    // 这是最关键的一条：可见行集合与 y 坐标必须来自同一份数据。
    // 之前两者用不同的间距常量，于是「画出来的行」和「认为可见的行」
    // 不是同一批，光标就落在空白处。
    let src: String = (0..300).map(|i| format!("段落 {i}\n\n")).collect();
    let d = doc(&src);
    let n = d.layout().lines.len();
    for viewport in [200.0f32, 600.0, 1200.0] {
        for scroll in [0.0f32, 500.0, 3000.0] {
            let r = d.visible_range(scroll, viewport, 0);
            for i in r.clone() {
                let top = d.y_of_line(i);
                let bottom = top + d.line_height_of(i);
                // 该行必须与视口相交
                assert!(
                    bottom >= scroll && top <= scroll + viewport,
                    "viewport={viewport} scroll={scroll} line {i} y={top}..{bottom} 不该在 [{scroll}, {}]",
                    scroll + viewport
                );
            }
            assert!(r.start <= r.end.min(n));
        }
    }
}

#[test]
fn visible_range_is_monotonic_in_scroll() {
    let src: String = (0..300).map(|i| format!("行 {i}\n")).collect();
    let d = doc(&src);
    let mut prev_start = 0usize;
    for scroll in (0..20_000).step_by(500) {
        let r = d.visible_range(scroll as f32, 600.0, 0);
        assert!(r.start >= prev_start, "滚动越往下，可见起点不能往回走");
        prev_start = r.start;
    }
}

#[test]
fn row_boxes_text_left_includes_the_indent() {
    // 之前光标画在「内容左边界」，文字画在「内容左边界 + 缩进」，
    // 列表/引用行的光标横向差一整个缩进。
    let d = doc("- 列表项\n\n> 引用\n");
    let boxes = row_boxes(&d, (0.0, 0.0), 100.0, 0.0, 800.0, 0.0, 0);
    assert!(!boxes.is_empty());
    let list_row = boxes
        .iter()
        .find(|b| b.indent_px > 0.0)
        .expect("应有缩进行");
    assert_eq!(
        list_row.text_left,
        100.0 + list_row.indent_px,
        "text_left 必须包含缩进"
    );
}

#[test]
fn scrolling_past_the_end_keeps_the_last_line_visible() {
    // 一滚过头就返回空的话，视口会整个空掉，看着像程序崩了。
    let d = doc("第一行\n第二行\n第三行\n");
    let r = d.visible_range(1e6, 200.0, 0);
    assert_eq!(r.end, d.layout().lines.len(), "应钳到最后一行");
    assert!(!r.is_empty());
}

#[test]
fn row_boxes_shift_with_scroll_and_origin() {
    // 行数要够多，否则滚动之后视口覆盖的行集合本身就变了。
    let src: String = (0..60).map(|i| format!("第 {i} 行\n")).collect();
    let d = doc(&src);
    // oy 是 GPUI 给的、**已含滚动位移**的内容盒原点
    let at = |scroll, ox, oy| {
        row_boxes(&d, (ox, oy), 50.0, scroll, 700.0, 0.0, 0)
            .into_iter()
            .map(|b| (b.line, (b.y_top, b.text_left, 0.0f32)))
            .collect::<std::collections::BTreeMap<_, _>>()
    };

    let base = at(0.0, 0.0, 0.0);
    let scrolled = at(100.0, 0.0, -100.0);
    let moved = at(0.0, 30.0, 10.0);
    assert!(!base.is_empty());

    // 滚动 100px：同时出现在两者里的行，y 恰好差 100
    for (line, (y, _, _)) in base.iter() {
        if let Some((y2, _, _)) = scrolled.get(line) {
            assert!((y - y2 - 100.0).abs() < 0.01, "line {line}: {y} vs {y2}");
        }
    }
    // 窗口原点右移 30、下移 10：同时出现的行，坐标恰好整体平移
    for (line, (y, x, _)) in base.iter() {
        if let Some((y2, x2, _)) = moved.get(line) {
            assert!((y + 10.0 - y2).abs() < 0.01, "line {line} y: {y} vs {y2}");
            assert!((x + 30.0 - x2).abs() < 0.01, "line {line} x: {x} vs {x2}");
        }
    }
    // 滚动确实换了行（否则上面两条是空转）
    let bk: Vec<_> = base.keys().copied().collect();
    let sk: Vec<_> = scrolled.keys().copied().collect();
    assert!(bk != sk, "滚动后可见行集合应当变化");
}

#[test]
fn row_boxes_pad_top_pushes_content_down() {
    let d = doc("只有一行\n");
    let a = row_boxes(&d, (0.0, 0.0), 0.0, 0.0, 500.0, 0.0, 0);
    let b = row_boxes(&d, (0.0, 0.0), 0.0, 0.0, 500.0, 44.0, 0);
    assert!((a[0].y_top + 44.0 - b[0].y_top).abs() < 0.01);
}

#[test]
fn row_boxes_are_sorted_and_non_overlapping() {
    let src: String = (0..200).map(|i| format!("段落 {i}\n\n")).collect();
    let d = doc(&src);
    let boxes = row_boxes(&d, (0.0, 0.0), 40.0, 0.0, 700.0, 20.0, 2);
    for w in boxes.windows(2) {
        assert!(w[0].line < w[1].line, "行号必须递增");
        assert!(w[0].y_bottom() <= w[1].y_top + 0.01, "相邻行不能重叠");
    }
}

#[test]
fn row_box_helpers_behave() {
    let d = doc("x\n");
    let b = row_boxes(&d, (0.0, 100.0), 20.0, 0.0, 400.0, 10.0, 0).remove(0);
    assert_eq!(b.y_top, 110.0);
    assert_eq!(b.src_start, 0, "第一行的源码起点就是 0");
    assert!(b.contains_y(110.0));
    assert!(b.contains_y(b.y_bottom() - 0.01));
    assert!(!b.contains_y(b.y_bottom()));
    assert!((b.text_right() - b.text_left - b.content_width).abs() < 0.01);
}

#[test]
fn degenerate_documents_do_not_panic() {
    for src in ["", "\n", "\n\n\n", "#", "**", "|", "- ", "```", "$", "\t"] {
        let mut d = doc(src);
        d.set_selection_raw(Selection::caret(d.len()));
        d.insert("x");
        d.delete_backward();
        d.set_selection_raw(Selection {
            anchor: 0,
            head: d.len(),
        });
        d.delete_forward();
        d.undo();
        d.undo();
        d.redo();
        let _ = d.total_height();
        let _ = d.visible_range(0.0, 300.0, 1);
        let _ = d.line_of(d.len().saturating_sub(1));
    }
}

#[test]
fn selection_is_clamped_to_the_document() {
    let mut d = doc("abc");
    d.set_selection_raw(Selection {
        anchor: 0,
        head: 9999,
    });
    assert_eq!(d.selection().head, 3);
}

#[test]
fn multibyte_text_survives_edit_cycles() {
    let mut d = doc("中文 abc 🎉");
    let original = d.text();
    for _ in 0..20 {
        d.set_selection_raw(Selection::caret(d.len()));
        d.insert("x");
        d.delete_backward();
    }
    assert_eq!(d.text(), original);
}

#[test]
fn open_time_is_actually_measured() {
    // 之前 stats.layout_us 在 new() 里写死 0，等于没测。
    // 「没量过的数字不许写进结论」——这条测试就是为了防止它再退化。
    let src: String = (0..2000)
        .map(|i| format!("段落 {i} 一些中文内容\n\n"))
        .collect();
    let d = doc(&src);
    assert!(d.stats().layout_us > 0, "打开耗时必须被记录");
    assert!(d.stats().lines > 2000, "行数 {:?}", d.stats().lines);
}

#[test]
fn row_boxes_carry_source_ranges() {
    let d = Document::new("a\nb", LayoutParams::default());
    let bs = row_boxes(&d, (0.0, 0.0), 0.0, 0.0, 1000.0, 0.0, 0);
    assert_eq!(bs.len(), 2);
    // 两行合起来必须正好盖满全文，否则命中测试会漏掉某个字节
    // "a\nb" 的空行不单独成行，所以第二行从 2（换行之后）开始
    assert_eq!(bs[0].src_start, 0);
    assert_eq!(bs[0].src_end, 1);
    assert_eq!(bs[1].src_start, 2);
    assert_eq!(bs[1].src_end, 3);
    assert_eq!(bs.last().unwrap().src_end, d.len());
}

#[test]
fn row_box_hit_range_is_contiguous_and_ordered() {
    let text = "first\n\n> quote\n\n- item\n\nlast";
    let d = Document::new(text, LayoutParams::default());
    let bs = row_boxes(&d, (0.0, 0.0), 0.0, 0.0, 1000.0, 0.0, 0);
    assert!(!bs.is_empty());
    // 行号递增
    for w in bs.windows(2) {
        assert_eq!(w[1].line, w[0].line + 1, "行号必须连续");
        assert!(w[1].src_start >= w[0].src_end, "源码区间不能倒流或重叠");
    }
    assert_eq!(bs[0].src_start, 0);
    assert_eq!(bs.last().unwrap().src_end, d.len(), "末行必须盖到文末");
}
