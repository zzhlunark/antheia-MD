//! 悬浮滚动条：平时一道细线，鼠标靠近时变粗，可以拖动。表格底下的横向滚动条用同一套画法。

use std::time::Instant;

use antheia_theme::motion;
use cpui::{Frame, Rect};

use crate::paint::color;
use crate::palette::Palette;

/// 细、粗两档的宽度，以及鼠标离右缘多近算「靠近」。
const THIN: f32 = 4.0;
const THICK: f32 = 10.0;
const NEAR: f32 = 28.0;
const INSET: f32 = 3.0;
const MIN_THUMB: f32 = 28.0;

/// 竖向滚动条的状态。
#[derive(Default)]
pub struct Bar {
    near: bool,
    since: Option<Instant>,
    /// 拖动中：按下时的指针 y 与当时的滚动位置。
    pub(crate) drag: Option<(f32, f32)>,
    /// 内容总高（含上下留白），排版时更新。
    pub(crate) content: f32,
}

impl Bar {
    /// 指针移动时更新「靠近」状态；状态变了返回 `true`。
    pub fn hover(&mut self, near: bool) -> bool {
        if self.near == near {
            return false;
        }
        self.near = near;
        self.since = Some(Instant::now());
        true
    }

    /// 0 为细、1 为粗；还在变化时返回 `true`。
    pub(crate) fn heat(&self) -> (f32, bool) {
        let target = if self.near || self.drag.is_some() { 1.0 } else { 0.0 };
        let Some(since) = self.since else { return (target, false) };
        let k = motion::progress(since.elapsed(), motion::FAST, motion::ease_out_cubic);
        let from = 1.0 - target;
        (from + (target - from) * k, k < 1.0)
    }

    /// 指针 x 是否在右缘附近。
    pub fn is_near(view: Rect, x: f32) -> bool {
        view.x + view.w - x <= NEAR
    }

    /// 滑块的位置（窗口坐标的 y 与高度）；内容不比视口高时为 `None`。
    pub fn thumb(view: Rect, scroll: f32, content: f32) -> Option<(f32, f32)> {
        let h = view.h;
        if content <= h + 1.0 {
            return None;
        }
        let track = h - INSET * 2.0;
        let len = (track * h / content).max(MIN_THUMB);
        let max = content - h;
        let top = view.y + INSET + (track - len) * (scroll / max).clamp(0.0, 1.0);
        Some((top, len))
    }

    /// 拖动 `dy` 像素对应的滚动距离。
    pub fn drag_ratio(view: Rect, content: f32) -> f32 {
        let h = view.h;
        let track = h - INSET * 2.0;
        let len = (track * h / content).max(MIN_THUMB);
        (content - h) / (track - len).max(1.0)
    }

    /// 画在视口右缘。
    pub fn paint(&self, frame: &mut Frame<'_>, view: Rect, scroll: f32, content: f32, palette: &Palette) {
        let Some((top, len)) = Self::thumb(view, scroll, content) else { return };
        let (heat, _) = self.heat();
        let w = THIN + (THICK - THIN) * heat;
        let alpha = 0.5 + 0.25 * heat + if self.drag.is_some() { 0.15 } else { 0.0 };
        let x = view.x + view.w - INSET - w;
        frame.rect_clipped(Rect::new(x, top, w, len), w / 2.0, color(palette.scrollbar.alpha(alpha)), view);
    }
}

/// 表格底下的横向滚动条（画在 `clip` 的底边上）；`hot` 为指针在上面或正在拖动，画粗一些。
pub fn paint_horizontal(frame: &mut Frame<'_>, clip: Rect, view: Rect, offset: f32, max: f32, content: f32, hot: bool, palette: &Palette) {
    if max <= 0.0 {
        return;
    }
    let w = clip.w;
    let len = (w * w / content).max(MIN_THUMB).min(w);
    let x = clip.x + (w - len) * (offset / max).clamp(0.0, 1.0);
    let h = if hot { THICK - 2.0 } else { THIN };
    let y = clip.y + clip.h - h - 2.0;
    if hot {
        frame.rect_clipped(Rect::new(clip.x, y, clip.w, h), h / 2.0, color(palette.scrollbar.alpha(0.12)), view);
    }
    let alpha = if hot { 0.8 } else { 0.55 };
    frame.rect_clipped(Rect::new(x, y, len, h), h / 2.0, color(palette.scrollbar.alpha(alpha)), view);
}
