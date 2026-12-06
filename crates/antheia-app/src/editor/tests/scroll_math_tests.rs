//! 滚动换算（偏移、视口、跟随）的单元测试。

use super::scroll_offset_for_line;

const VH: f32 = 600.0;
const PAD: f32 = 44.0;

/// 已经在视口里 → 不该动
#[test]
fn visible_line_does_not_scroll() {
    // 实际行坐标包含顶部留白：344..372，仍在 0..600 的视口里。
    assert_eq!(scroll_offset_for_line(300.0, 28.0, 0.0, VH, PAD), None);
}

/// 目标在**下面** → 平移量要变成负的（往下滚）
#[test]
fn line_below_viewport_scrolls_down() {
    let off = scroll_offset_for_line(5000.0, 28.0, 0.0, VH, PAD).expect("应该滚");
    assert!(off < 0.0, "往下滚时平移量必须是负的，实际 {off}");
    // 滚完之后这一行的**底**应贴在视口下沿内侧
    let row_top = PAD + off + 5000.0;
    let expect_top = VH - 28.0 * 0.5 - 28.0;
    assert!(
        (row_top - expect_top).abs() < 0.5,
        "滚完后行顶应在 {expect_top} 附近，实际 {row_top}"
    );
}

/// 上沿分支**绝不能返回正的平移量**。
///
/// gpui 把平移量夹在 `[-max, 0]`，给正值会被夹回 0 ——
/// 那样这一帧等于什么都没做，表现为「跳不过去」。
#[test]
fn never_requests_a_positive_offset() {
    // 文档开头、滚动在 0 时，y 很小的行会落在上沿余量之上
    let off = scroll_offset_for_line(10.0, 28.0, 0.0, VH, PAD);
    if let Some(v) = off {
        assert!(v <= 0.0, "平移量不能为正，实际 {v}");
    }
    // 给一个非法的正 offset，也不能变成正
    let off = scroll_offset_for_line(10.0, 28.0, 500.0, VH, PAD);
    if let Some(v) = off {
        assert!(v <= 0.0, "平移量不能为正，实际 {v}");
    }
}

// ── 平滑滚动 ─────────────────────────────────────────

/// 幂等：已经在正确位置就不该反复调
#[test]
fn scroll_converges() {        let mut off = 0.0f32;
    for _ in 0..8 {
        match scroll_offset_for_line(4000.0, 28.0, off, VH, PAD) {
            Some(next) => off = next,
            None => break,
        }
    }
    assert_eq!(
        scroll_offset_for_line(4000.0, 28.0, off, VH, PAD),
        None,
        "反复调用应收敛到「不用滚」，实际停在 {off}"
    );
}

/// 视口无效时不要乱动
#[test]
fn degenerate_viewport_is_ignored() {
    assert_eq!(scroll_offset_for_line(100.0, 28.0, 0.0, 0.0, PAD), None);
    assert_eq!(scroll_offset_for_line(100.0, 0.0, 0.0, VH, PAD), None);
}

/// 折行很高的一行（一个段落折成 8 行）也能正确处理
#[test]
fn tall_wrapped_row_is_handled() {
    let h = 28.0 * 8.0;
    let off = scroll_offset_for_line(9000.0, h, 0.0, VH, PAD).expect("应该滚");
    let row_top = PAD + off + 9000.0;
    let row_bottom = row_top + h;
    assert!(row_top >= 0.0, "行顶应在上沿之下，实际 {row_top}");
    assert!(
        row_bottom <= VH + 0.5,
        "行底应在下沿之上，实际 {row_bottom}"
    );
}
