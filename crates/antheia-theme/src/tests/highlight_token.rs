//! 高亮（`==…==`）底色：两套主题里都能承载正文字色，且饱和度足以读作标记。

use super::*;

/// `==高亮==` 的底色在两套主题里都要能承住正文级文字
/// （正文色直接压在它上面，≥ 4.5）。
#[test]
fn highlight_bg_carries_body_text_in_both_appearances() {
    for t in [&DARK, &LIGHT] {
        let r = t.text.contrast(t.highlight);
        assert!(
            r >= 4.5,
            "{}: 正文压在高亮底色上只有 {:.2}:1",
            t.name,
            r
        );
    }
}

/// 高亮必须**读起来是彩色的** —— 用户报过「没有渲染任何东西」。
///
/// 判据用**通道散布**（max−min）而不是亮度对比：标记笔本来就与
/// 纸面同亮度（浅色黄 vs 近白），可见性来自色相，来自饱和度。
/// 页面底色（近中性灰）散布 ≤ 6；高亮必须 ≥ 60 —— 黄色标记笔。
#[test]
fn highlight_is_saturated_enough_to_read_as_a_marker() {
    let spread = |c: Rgb| {
        let (r, g, b) = (c.r, c.g, c.b);
        r.max(g).max(b) - r.min(g).min(b)
    };
    for t in [&DARK, &LIGHT] {
        assert!(
            spread(t.highlight) >= 60,
            "{}: 高亮散布只有 {}，读起来不像标记笔",
            t.name,
            spread(t.highlight)
        );
    }
    // 页面底色本身必须接近中性（否则这条判据没意义）
    assert!(spread(LIGHT.bg) < 20 && spread(DARK.bg) < 20);
}
