//! 滚动条的**几何计算**。
//!
//! ## 为什么单独抽出来
//!
//! 用户反复报「滚动条拖不动」。查下来有两层原因：
//!
//! 1. 滑块的 `on_mouse_down` 只做一次性跳转，**没有 `on_mouse_move`** ——
//!    按住拖动从来没有生效过（见 `editor::render_scrollbar` 的说明）；
//! 2. 滑块长度、位置、反解三处各写一套比例，滑动时容易算偏。
//!
//! 这个模块只负责第 2 件事：把几何算法独立成纯函数，两个方向严格互逆。
//! 渲染与拖动都在 `editor::render_scrollbar` 里，这里不碰任何 UI 类型。
//!
//! ## 唯一一组量
//!
//! ```text
//! ratio     = 视口高 / 内容总高              （可见比例）
//! thumb_h   = clamp(track_h * ratio, MIN..=track_h)
//! thumb_top = (已滚 / 可滚总量) * (track_h - thumb_h)
//! ```
//!
//! 注意滑块的可走行程是 `track_h - thumb_h` 而不是 `track_h` ——
//! 用后者会让滑块到底时把轨道撑破，或者永远差最后一截拖不到底。

/// 滚动条占用的宽度（含轨道）。滑块的横向内缩由调用方决定。
pub const SCROLLBAR_W: f32 = 10.0;

/// 滑块的最小长度。太短的滑块几乎点不中，也很难和轨道区分。
pub const MIN_THUMB_H: f32 = 28.0;

/// 滑块几何。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollbarMetrics {
    /// 滑块顶部距轨道顶部的距离
    pub thumb_top: f32,
    /// 滑块长度
    pub thumb_h: f32,
    /// 轨道总长
    pub track_h: f32,
}

/// 计算滑块长度。三个函数共用，保证口径一致。
fn thumb_height(viewport_h: f32, content_h: f32, track_h: f32) -> f32 {
    let ratio = (viewport_h / content_h).clamp(0.0, 1.0);
    (track_h * ratio).clamp(MIN_THUMB_H.min(track_h), track_h)
}

/// 由视口/内容高度与已滚距离算出滑块几何。
///
/// `scrolled` 是**已滚的正距离**（`-scroll.offset().y`），不是 gpui 的
/// 负平移量 —— 符号搞反会让滑块跑到反方向，这个坑在别处踩过。
///
/// 内容装得下视口时返回 `None`（不该显示滚动条）。
pub fn scrollbar_metrics(
    viewport_h: f32,
    content_h: f32,
    scrolled: f32,
    track_h: f32,
) -> Option<ScrollbarMetrics> {
    if !(viewport_h > 0.0 && content_h > 0.0 && track_h > 0.0) {
        return None;
    }
    if content_h <= viewport_h + 0.5 {
        return None;
    }
    let thumb_h = thumb_height(viewport_h, content_h, track_h);
    let max_scroll = (content_h - viewport_h).max(1.0);
    let progress = (scrolled / max_scroll).clamp(0.0, 1.0);
    // 可走行程是「轨道长 - 滑块长」
    let thumb_top = progress * (track_h - thumb_h);
    Some(ScrollbarMetrics {
        thumb_top,
        thumb_h,
        track_h,
    })
}

/// 拖动滑块时反解「应当滚到哪」（正距离）。
///
/// 与 [`scrollbar_metrics`] **严格互逆**：把它的 `thumb_top` 喂回来，
/// 得到的正是当初的 `scrolled`（在夹取范围内）。
pub fn scroll_for_thumb_top(viewport_h: f32, content_h: f32, thumb_top: f32, track_h: f32) -> f32 {
    if !(viewport_h > 0.0 && content_h > 0.0 && track_h > 0.0) {
        return 0.0;
    }
    let thumb_h = thumb_height(viewport_h, content_h, track_h);
    let travel = (track_h - thumb_h).max(1.0);
    let max_scroll = (content_h - viewport_h).max(0.0);
    (thumb_top / travel).clamp(0.0, 1.0) * max_scroll
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 内容装得下视口 → 不画滚动条。
    #[test]
    fn no_scrollbar_when_content_fits() {
        assert_eq!(scrollbar_metrics(800.0, 800.0, 0.0, 800.0), None);
        assert_eq!(scrollbar_metrics(800.0, 500.0, 0.0, 800.0), None);
    }

    /// 顶部时滑块贴顶，底部时滑块贴底。
    #[test]
    fn thumb_sits_at_both_ends() {
        let m = scrollbar_metrics(800.0, 4000.0, 0.0, 800.0).unwrap();
        assert_eq!(m.thumb_top, 0.0, "在顶部时滑块应当贴顶");

        let m = scrollbar_metrics(800.0, 4000.0, 3200.0, 800.0).unwrap();
        // 可走行程 = 轨道 - 滑块
        let expected = m.track_h - m.thumb_h;
        assert!(
            (m.thumb_top - expected).abs() < 0.01,
            "在底部时滑块底面应当贴底：top={} 期望 {}",
            m.thumb_top,
            expected
        );
    }

    /// **来回换算必须自洽。** 拖到某处后，用同一位置反解应当回到原处。
    #[test]
    fn metrics_and_reverse_are_inverse() {
        let (vh, ch, track) = (800.0, 5000.0, 800.0);
        for scrolled in [0.0, 500.0, 1500.0, 3000.0, 4199.0, 4200.0] {
            let m = scrollbar_metrics(vh, ch, scrolled, track).unwrap();
            let back = scroll_for_thumb_top(vh, ch, m.thumb_top, track);
            assert!(
                (back - scrolled).abs() < 1.0,
                "scrolled={scrolled} → thumb_top={} → back={back}",
                m.thumb_top
            );
        }
    }

    /// 拖到底必须真的到底 —— 早先用 `track_h` 当行程，最后一截永远拖不到。
    #[test]
    fn dragging_to_the_track_bottom_reaches_the_document_end() {
        let (vh, ch, track) = (800.0, 5000.0, 800.0);
        let max_scroll = ch - vh;
        let m = scrollbar_metrics(vh, ch, max_scroll, track).unwrap();
        // 把滑块顶到「轨道底 - 滑块高」
        let at_bottom = scroll_for_thumb_top(vh, ch, track - m.thumb_h, track);
        assert!(
            (at_bottom - max_scroll).abs() < 1.0,
            "拖到轨道底部应当滚到最后：{at_bottom} vs {max_scroll}"
        );
    }

    /// 滑块不能短于下限（否则几乎点不中）。
    #[test]
    fn thumb_respects_the_minimum_height() {
        // 内容极长 → 按比例算出来的滑块会非常短
        let m = scrollbar_metrics(800.0, 800_000.0, 0.0, 800.0).unwrap();
        assert_eq!(m.thumb_h, MIN_THUMB_H);
    }

    /// 越界输入不能 panic、也不能产生 NaN。
    #[test]
    fn degenerate_inputs_are_safe() {
        assert_eq!(scrollbar_metrics(0.0, 100.0, 0.0, 100.0), None);
        assert_eq!(scrollbar_metrics(100.0, 0.0, 0.0, 100.0), None);
        assert_eq!(scrollbar_metrics(100.0, 100.0, 0.0, 0.0), None);
        assert_eq!(scroll_for_thumb_top(0.0, 100.0, 10.0, 100.0), 0.0);
        // 滚过头也不该产生越界值
        let m = scrollbar_metrics(800.0, 4000.0, 99999.0, 800.0).unwrap();
        assert!(m.thumb_top.is_finite());
    }
}
