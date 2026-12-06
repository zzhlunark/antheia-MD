//! 滚动：任意偏移下可见区间覆盖视口、帧间无缝。

use super::*;

/// 造一篇各种行高都有的长文档：标题/正文/表格/代码/列表/空行。
fn long_doc() -> String {
    let mut s = String::new();
    for i in 1..=40 {
        s.push_str(&format!("## 小节 {i}\n"));
        s.push_str(&format!(
            "这是第 {i} 节的正文，包含中文与 English mixed text。\n"
        ));
        if i % 4 == 0 {
            s.push_str("| 名称 | 数量 | 单价 |\n| --- | ---: | :---: |\n");
            s.push_str(&format!("| 项目{i} | {i} | {i}.50 |\n"));
        }
        if i % 5 == 0 {
            s.push_str("```rust\nfn f() {}\n```\n");
        }
        if i % 3 == 0 {
            s.push_str(&format!("- 列表项 {i}\n"));
        }
        s.push('\n');
    }
    s
}

/// **滚动不变量**：任意滚动偏移下，可见区间必须完整覆盖视口。
///
/// 用户看到的「滚到某个位置东西不见了」几乎都是这条被破坏：
/// 视口里有一段没有任何 `RowBox`，那一段的行就整个不画。
#[test]
fn every_scroll_offset_covers_the_whole_viewport() {
    let d = Document::new(&long_doc(), LayoutParams::default());
    let total = d.total_height();
    let vh = 700.0f32;
    let pad_top = 44.0f32;
    let left = 300.0f32;

    let mut checked = 0;
    let mut off = 0.0f32;
    while off <= total {
        let boxes = row_boxes(&d, (0.0, 0.0), left, off, vh, pad_top, 3);
        assert!(!boxes.is_empty(), "scroll={off} 一行都没算出来");

        // 视口在内容坐标系里的上下边界
        let view_top = off - pad_top;
        let view_bottom = off + vh;

        // 视口内每一行都必须在 boxes 里
        for i in 0..d.layout().lines.len() {
            let y = d.y_of_line(i);
            let h = d.line_height_of(i);
            if y + h < view_top || y > view_bottom {
                continue;
            }
            assert!(
                boxes.iter().any(|b| b.line == i),
                "scroll={off}：第 {i} 行 (y={y:.1}..{:.1}) 落在视口 \
                 [{view_top:.1}, {view_bottom:.1}] 内却没被算出来",
                y + h
            );
        }

        // 行必须按 y 递增，且相邻不重叠
        for w in boxes.windows(2) {
            assert!(
                w[1].y_top >= w[0].y_top,
                "scroll={off}：行 y 必须递增 ({} → {})",
                w[0].y_top,
                w[1].y_top
            );
        }
        checked += 1;
        off += 13.0;
    }
    assert!(checked > 500, "应该检查了很多个偏移量，实际 {checked}");
}

/// 相邻两帧之间滚动，行集合不能出现「空洞」：
/// 前一帧底部可见的行，在后一帧的前一行之前必须已经出现过。
#[test]
fn consecutive_frames_have_no_gaps_between_them() {
    let d = Document::new(&long_doc(), LayoutParams::default());
    let vh = 600.0f32;
    let mut off = 0.0f32;
    let mut prev_max: i64 = -1;
    while off <= d.total_height() {
        let boxes = row_boxes(&d, (0.0, 0.0), 300.0, off, vh, 44.0, 3);
        let min = boxes.first().map(|b| b.line).unwrap_or(0) as i64;
        let max = boxes.last().map(|b| b.line).unwrap_or(0) as i64;
        assert!(
            min <= prev_max + 1,
            "scroll={off}：上一帧到第 {prev_max} 行，这帧却从第 {min} 行开始，中间漏了"
        );
        prev_max = max;
        off += 7.0;
    }
}

/// 行高极小（隐藏的表格分隔行）不能让前缀和失去单调性
#[test]
fn zero_and_tiny_heights_keep_prefix_sums_monotonic() {
    let text = "| a | b |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n";
    let d = Document::new(text, LayoutParams::default());
    for i in 0..d.layout().lines.len() {
        assert!(d.line_height_of(i) > 0.0, "第 {i} 行高度必须为正");
        if i > 0 {
            assert!(
                d.y_of_line(i) >= d.y_of_line(i - 1),
                "第 {i} 行 y 必须不小于上一行"
            );
        }
    }
}
