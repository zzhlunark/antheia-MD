//! 文档视图：**自绘一切**的自定义 Element。
//!
//! ## 一次 shaping，四个需求共用
//!
//! ```text
//! for 行 in 可见行:
//!     WrappedLine = shape_text(text, font_size, runs, wrap_width)   ← 唯一的排版
//!     ├─ 画字形        line.paint(origin, …)
//!     ├─ 光标 x        position_for_index(byte, line_height) → (x, y)
//!     ├─ 选区矩形      同上，取区间两端
//!     └─ 命中测试      index_for_position(point, line_height) → byte
//! ```
//!
//! 画出来的和点出来的出自同一套度量，结构上不可能不一致。
//!
//! ## 坐标系：只有一套，而且只有一处产生
//!
//! 每帧开头调一次 `antheia_doc::row_boxes()`，它把「哪些行可见」与
//! 「每行在窗口里的位置」**一次算完**，之后绘制、光标、选区、命中测试、
//! IME 候选框定位全部读同一份 [`RowBox`]。
//!
//! 之前这几件事各算各的，导致三个必现 bug：
//!
//! - 文字画在 `origin.x + left + indent_px`，光标却画在 `origin.x + left`
//!   → **列表/引用行的光标横向差一整个缩进**
//! - 「哪些行可见」用一套 y 累加、「行画在哪」用另一套（间距常量都不同）
//!   → **纵向漂移，滚得越多偏得越多**
//! - IME 候选框返回元素原点 + 零尺寸（占位没实现）
//!   → **候选窗飞到别处**

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use antheia_doc::{RowBox, row_boxes};
use antheia_layout::{Decoration, IndentMark, Layout, LinePlan, SpanKind};
use antheia_markdown::InlineStyle;
use antheia_theme::Theme;
use gpui::prelude::*;
use gpui::{
    App, Bounds, Corners, Element, ElementId, Entity, FocusHandle, GlobalElementId, Hsla,
    InspectorElementId, LayoutId, PathBuilder, Pixels, Point, SharedString, StrikethroughStyle,
    Style, TextAlign, TextRun, UnderlineStyle, Window, WrappedLine, point, px, size,
};

use crate::editor::{Editor, PaintedCell, PaintedRow, ViewMode};
use crate::theme_bridge::{Fonts, hsla, hsla_alpha, transparent as clear};

mod backgrounds;
mod caret;
mod element;
mod frame;
mod gutter;
mod labels;
mod media_overlay;
mod probes;
mod row_paint;
mod runs;
mod selection;
mod shape_cache;
mod shaping;
mod table_layout;

pub(crate) use backgrounds::*;
pub(crate) use caret::*;
pub(crate) use frame::*;
pub(crate) use gutter::*;
pub(crate) use labels::*;
pub(crate) use media_overlay::*;
pub(crate) use probes::*;
pub(crate) use row_paint::*;
pub(crate) use runs::*;
pub(crate) use selection::*;
pub(crate) use shape_cache::*;
pub(crate) use shaping::*;
pub(crate) use table_layout::*;

/// 视口内边距。
pub const PAD_X: f32 = 28.0;
pub const PAD_TOP: f32 = 44.0;
/// 底部留白：光标停在最后一行时不该贴着窗口下沿。
pub const PAD_BOTTOM: f32 = 220.0;
/// 光标宽度（px）。
pub const CARET_W: f32 = 2.0;
/// 代码块底色比文字左右各多出这么多，看起来有呼吸。
pub const CODE_BG_PAD: f32 = 12.0;

/// 标题栏高度（与 `Editor::render_titlebar` 里的 `.h(px(34.0))` 保持一致）。
pub const TITLEBAR_H: f32 = 34.0;

/// 视口上下各多算几行，避免快速滚动时露白。
pub const OVERSCAN_LINES: usize = 3;

/// 一帧绘制需要的全部参数。
pub struct PaintCtx {
    pub syntax: crate::syntax::Highlights,
    pub formulas: crate::inline_math::Formulas,
    pub math_epoch: u64,
    pub active: Option<usize>,
    pub theme: Theme,
    pub theme_epoch: u32,
    pub fonts: Fonts,
    pub view_mode: ViewMode,
    /// 列表缩进参考线开关（来自设置）。
    pub indent_guides: bool,
    /// 滚动溯源（`ANTHEIA_SCROLL_TRACE=1`）：媒体/公式块的绘制诊断。
    pub scroll_trace: bool,
}

// ═══════════════════════════════════════════════════════════════
//  Element
// ═══════════════════════════════════════════════════════════════

pub struct DocView {
    pub editor: Entity<Editor>,
}

impl DocView {
    pub fn new(editor: Entity<Editor>) -> Self {
        Self { editor }
    }
}

/// 视口宽度减去左右留白，并按主题行宽（46em）封顶。
pub fn usable_width(viewport_w: Pixels, theme: &Theme) -> f32 {
    let measure = theme.typography.measure_em * theme.typography.body_size;
    let avail = f32::from(viewport_w) - PAD_X * 2.0;
    let w = avail.min(measure.max(280.0));
    w.max(200.0)
}

pub fn body_width(viewport_w: Pixels, theme: &Theme, show_gutter: bool) -> f32 {
    (usable_width(viewport_w, theme) - gutter_inset(show_gutter)).max(120.0)
}

/// 内容区左边距（居中后）。
pub fn content_left(viewport_w: Pixels, theme: &Theme) -> f32 {
    let avail = f32::from(viewport_w) - PAD_X * 2.0;
    let w = usable_width(viewport_w, theme);
    PAD_X + (avail - w).max(0.0) / 2.0
}

/// 行号栏占的横向空间（含它与正文之间的空隙）。
/// 更糟。所以开启时把它**从可用宽度里扣掉**、正文整体右移，
/// 与「内容居中」的自适应逻辑一致：窗口再窄也只是行号栏跟着变窄。
/// 使用，否则正文与行号栏会错位。
pub const GUTTER_W: f32 = 48.0;

/// 行号栏与正文之间再留的空隙。
pub const GUTTER_GAP: f32 = 10.0;

/// 在**已有**内容左边距的基础上，为行号栏再让出多少。
/// 关掉行号栏时返回 0 —— 调用方不用写 if，几何只有一处判断。
pub fn gutter_inset(show: bool) -> f32 {
    if show { GUTTER_W + GUTTER_GAP } else { 0.0 }
}

// ─────────────────────────────────────────────────────────────
//  shaping
// ─────────────────────────────────────────────────────────────

/// **gpui 的滚动偏移 → 距文首的距离。**
/// 里自己夹：`scroll_offset.y.clamp(-scroll_max, px(0.))`）。
/// offset 越负 = 滚得越下。
/// 而 `row_boxes` / `visible_range` 要的是**正数距离**。两者差一个负号，
/// 负偏移先取 max 变成 0，再取负还是 0 —— 等于什么都没做。
pub fn scroll_distance(offset_y: f32) -> f32 {
    (-offset_y).max(0.0)
}

/// 单元格左右各留的内边距。
/// 左边界」的**唯一**来源，绘制与光标都必须读它。
pub(crate) const CELL_PAD_X: f32 = 12.0;
/// 一列最少有多宽。
pub(crate) const CELL_MIN_W: f32 = 56.0;

#[cfg(test)]
mod tests;
