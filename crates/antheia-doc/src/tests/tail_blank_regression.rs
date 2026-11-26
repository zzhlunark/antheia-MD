//! 回归：文末连续空行让总高度均匀增长。

use super::*;

/// 文末空行串的总高必须**每行等高**地增长（每 Enter 恰好 +一行高）。
///
/// 内部身份会随数量翻转：第 1、2 个空行是合成行（usize::MAX），
/// 第 3 个起**中间**的变成 Blank 块。间距若跟着身份走，总高就在
/// 阈值处跳 ±2×gap，底部边缘的光标跟随每帧多修一次 —— 用户看到
/// 「插入/删除空行时页面上下滑」（2026-11-07 真机探针实测三次
/// Enter 的滚动量 36.4 / 69.1 / 36.4px）。修法见 `gap_across`：
/// 空行是中性过渡，不产生间距。
#[test]
fn trailing_blank_lines_grow_total_height_uniformly() {
    let mut src = String::new();
    for i in 0..60 {
        src.push_str(&format!(
            "这是第 {i} 段，内容放长一些让它接近一行的宽度限制附近。
"
        ));
    }
    let mut d = Document::new(&src, LayoutParams::default());
    let lh = d.single_line_height_of(0);
    let base = d.total_height();
    for k in 1..=5 {
        let before = d.total_height();
        let end = d.len();
        d.set_selection_raw(Selection::caret(end));
        d.insert("
");
        let delta = d.total_height() - before;
        assert!(
            (delta - lh).abs() < 0.5,
            "第 {k} 个文末空行只该长一行高：Δ={delta:.2}（LH={lh:.2}）"
        );
    }
    // 删掉同一串空行：对称地每行矮一行高，回到起点
    for k in 1..=5 {
        let before = d.total_height();
        let end = d.len();
        d.set_selection_raw(Selection::caret(end));
        d.replace(end - 1, end, "");
        let delta = before - d.total_height();
        assert!(
            (delta - lh).abs() < 0.5,
            "删第 {k} 个文末空行只该矮一行高：Δ={delta:.2}（LH={lh:.2}）"
        );
    }
    assert!(
        (d.total_height() - base).abs() < 0.5,
        "插删一圈应回到原高"
    );
}
