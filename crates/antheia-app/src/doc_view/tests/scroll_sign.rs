//! 滚动偏移到正数距离的符号转换。

use super::scroll_distance;

    /// `row_boxes` 要的是**非负距离**。这个转换错了两次，钉死它。
#[test]
fn gpui_offset_to_distance_flips_sign() {
    assert_eq!(scroll_distance(0.0), 0.0, "文首");
    assert_eq!(scroll_distance(-100.0), 100.0, "往下滚 100");
    assert_eq!(scroll_distance(-2340.0), 2340.0, "往下滚 2340");
    // 越界值要夹成 0 而不是负数：负的 top 会让 visible_range 从第 0 行起算
    assert_eq!(scroll_distance(78.0), 0.0);
    assert_eq!(scroll_distance(9999.0), 0.0);
}

/// 绝不能写成 `-(x.max(0.0))` —— 那样恒等于 0。
#[test]
fn not_the_wrong_parenthesization() {
    let wrong = |x: f32| -x.max(0.0);
    assert_eq!(wrong(-100.0), 0.0, "这正是当初把滚动弄没的那个写法");
    assert_eq!(scroll_distance(-100.0), 100.0);
}
