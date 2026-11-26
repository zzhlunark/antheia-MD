//! 选中项跟随滚动的单元测试。

use super::*;

#[cfg(test)]
mod palette_scroll_tests {
    use super::{follow_offset, LIST_MAX_H, ROW_H};

    /// 选中行已经在可视区内 → 不该动，返回 None。
    ///
    /// 这是「按上下键时列表乱跳」的防线：不该滚的时候坚决不滚。
    #[test]
    fn no_scroll_when_selection_is_already_visible() {
        // 可视 10 行，当前在顶部，选中第 3 行
        assert_eq!(follow_offset(3, 28.0, 280.0, 0.0), None);
    }

    /// 选中行在下方出界 → 把它贴到底部。
    #[test]
    fn scrolls_down_when_selection_goes_below() {
        // 可视 5 行（140px），选中第 6 行（top=168, bottom=196）
        let got = follow_offset(6, 28.0, 140.0, 0.0).expect("应当需要滚动");
        // 期望：bottom(196) - view(140) = 56
        assert!((got - 56.0).abs() < 0.01, "应当滚 56，实际 {got}");
    }

    /// 选中行在上方出界 → 滚回它。
    #[test]
    fn scrolls_up_when_selection_goes_above() {
        // 已滚到 200，选中第 2 行（top=56）在可视区上方
        let got = follow_offset(2, 28.0, 140.0, 200.0).expect("应当需要滚动");
        assert!((got - 56.0).abs() < 0.01, "应当回到 56，实际 {got}");
    }

    /// **符号必须是「距离」不是 gpui 的负平移量。**
    ///
    /// 这个 bug 踩过：`ScrollHandle::offset().y` 是 [-max, 0]，
    /// 直接拿去和正数比较，永远判成「在上方」，列表会被滚到底。
    #[test]
    fn offset_is_a_positive_distance_not_a_negative_translation() {
        // 已滚 140px、可视 5 行：第 6 行（top=168, bottom=196）已经落在
        // [140, 280] 里，**不该滚**。如果谁把符号弄反了，`cur` 会算成
        // -140，第 6 行就会被判成「在上方」而把列表滚回去 —— 这条断言
        // 就会失败。
        assert_eq!(
            follow_offset(6, 28.0, 140.0, 140.0),
            None,
            "第 6 行已经在可视区内，不该滚动"
        );

        // 继续往下走到第 10 行（top=280, bottom=308）—— 确实出界了
        let got = follow_offset(10, 28.0, 140.0, 140.0).expect("应当需要滚动");
        assert!(
            got > 0.0,
            "返回的必须是正的距离（非负），实际 {got} —— 若为负说明符号又写反了"
        );
        // 期望：bottom(308) - view(140) = 168
        assert!((got - 168.0).abs() < 0.01, "应当滚 168，实际 {got}");
    }

    /// 参数退化时不崩、不乱滚。
    #[test]
    fn degenerate_sizes_do_not_scroll() {
        assert_eq!(follow_offset(5, 0.0, 100.0, 0.0), None, "行高为 0");
        assert_eq!(follow_offset(5, 28.0, 0.0, 0.0), None, "可视高度为 0");
    }

    /// 从第 0 行一路按 ↓ 走到底：每一行都必须能被看见。
    #[test]
    fn every_row_becomes_visible_when_walking_down() {
        let view_h = LIST_MAX_H;
        let mut cur = 0.0f32;
        for sel in 0..60usize {
            if let Some(d) = follow_offset(sel, ROW_H, view_h, cur) {
                cur = d;
            }
            let top = sel as f32 * ROW_H;
            let bottom = top + ROW_H;
            assert!(
                top >= cur - 0.01 && bottom <= cur + view_h + 0.01,
                "走到第 {sel} 行时它不在可视区（top={top} bottom={bottom} cur={cur}）"
            );
        }
    }
}
