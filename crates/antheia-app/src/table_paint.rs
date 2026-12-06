//! 表格绘制：圆角外框、表头底色、1 设备像素网格线、当前格描边（focus_ring）。
//!
//! 几何全部读 `PaintedRow` / `PaintedCell`（来自 `row_boxes()` 与
//! `layout_table_cells`），这里只决定「线画在哪个设备像素上」。
//!
//! **像素对齐**：每条线的位置先按窗口缩放因子取整到设备像素，粗细恰好
//! 1 个设备像素。早先竖线画在 `x - 0.5`、横线有 1px 与 1.5px 两种，
//! 在 125% / 150% 缩放下落在半像素上被抗锯齿糊成两种深浅（用户报
//! 「内线粗细不一」）。
//!
//! 一张表由若干逻辑行拼成，每行只画自己那一段外框：首行带上圆角与上沿，
//! 末行带下圆角与下沿，中间行只有左右两边 —— 各段左右边落在同一设备像素
//! 列上，拼起来就是一个完整的圆角矩形。表头与数据行之间那条隐藏的分隔
//! 行（`| --- |`，几像素高）并进表头：底色、竖线、外框一直画到它底下。

use gpui::{App, Bounds, Corners, Edges, Hsla, TextAlign, Window, point, px, size};

use crate::doc_view::{PaintCtx, paint_formulas};
use crate::editor::PaintedRow;
use crate::theme_bridge::{hsla, transparent as clear};

/// 当前格描边粗细（逻辑像素）。
const ACTIVE_OUTLINE: f32 = 1.5;

/// 一行表格的网格（窗口坐标，已对齐到设备像素）。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RowGrid {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
    /// 1 个设备像素的逻辑宽度
    pub hair: f32,
    /// 内部竖线的左边（每条宽 `hair`）
    pub columns: Vec<f32>,
    /// 底部内横线的上边；末行没有（外框收尾）
    pub rule: Option<f32>,
}

/// `edges`：除最后一格外每格的右边界。`bottom` 已含表头吞下的分隔行。
pub(crate) fn row_grid(left: f32, right: f32, top: f32, bottom: f32, edges: &[f32], last: bool, scale: f32) -> RowGrid {
    let snap = |v: f32| (v * scale).round() / scale;
    let hair = 1.0 / scale;
    let bottom = snap(bottom);
    RowGrid {
        left: snap(left),
        right: snap(right),
        top: snap(top),
        bottom,
        hair,
        columns: edges.iter().map(|&x| snap(x - hair / 2.0)).collect(),
        rule: (!last).then(|| bottom - hair),
    }
}

/// 分隔行（`| --- |`）紧跟在表头后面时，表头要往下吞掉的高度。
fn header_extension(rows: &[PaintedRow], ri: usize) -> f32 {
    let row = &rows[ri];
    match rows.get(ri + 1) {
        Some(next)
            if row.plan.table.as_ref().is_some_and(|t| t.header)
                && next.plan.table.as_ref().is_some_and(|t| t.delimiter) =>
        {
            next.box_.y_bottom() - row.box_.y_bottom()
        }
        _ => 0.0,
    }
}

fn grid_of(rows: &[PaintedRow], ri: usize, window: &Window) -> RowGrid {
    let row = &rows[ri];
    let spec = row.plan.table.as_ref().expect("由调用方保证");
    let left = row.box_.text_left - row.table_scroll();
    let total_w: f32 = row.cells.iter().map(|c| c.width).sum();
    let edges: Vec<f32> = row
        .cells
        .iter()
        .take(row.cells.len().saturating_sub(1))
        .map(|c| c.x + c.width)
        .collect();
    row_grid(
        left,
        left + total_w,
        row.box_.y_top,
        row.box_.y_bottom() + header_extension(rows, ri),
        &edges,
        spec.row_index + 1 >= spec.total_rows,
        window.scale_factor(),
    )
}

/// 宽表滚动后整个表格（底色、线、文字）都裁在正文矩形内。
fn clip_of(row: &PaintedRow, g: &RowGrid) -> Bounds<gpui::Pixels> {
    Bounds::new(
        point(px(row.box_.text_left), px(g.top)),
        size(px(row.plan.content_width.max(0.0) + g.hair), px(g.bottom - g.top)),
    )
}

fn corners(first: bool, last: bool, r: f32) -> Corners<gpui::Pixels> {
    Corners {
        top_left: px(if first { r } else { 0.0 }),
        top_right: px(if first { r } else { 0.0 }),
        bottom_left: px(if last { r } else { 0.0 }),
        bottom_right: px(if last { r } else { 0.0 }),
    }
}

fn fill(window: &mut Window, x: f32, y: f32, w: f32, h: f32, color: Hsla) {
    window.paint_quad(gpui::PaintQuad {
        bounds: Bounds::new(point(px(x), px(y)), size(px(w), px(h))),
        corner_radii: Corners::all(px(0.0)),
        background: color.into(),
        border_widths: Edges::all(px(0.0)),
        border_color: clear(),
        border_style: gpui::BorderStyle::Solid,
    });
}

/// 底色层（阶段 1，排在搜索高亮与选区之前）：表头底色，上沿两角按外框圆角裁。
pub(crate) fn paint_table_under(rows: &[PaintedRow], ri: usize, ctx: &PaintCtx, window: &mut Window) {
    let row = &rows[ri];
    let spec = row.plan.table.as_ref().expect("由调用方保证");
    if !spec.header {
        return;
    }
    let g = grid_of(rows, ri, window);
    let first = spec.row_index == 0;
    let last = spec.row_index + 1 >= spec.total_rows;
    window.paint_layer(clip_of(row, &g), |window| {
        window.paint_quad(gpui::PaintQuad {
            bounds: Bounds::new(point(px(g.left), px(g.top)), size(px(g.right - g.left), px(g.bottom - g.top))),
            corner_radii: corners(first, last, ctx.theme.radius_md),
            background: hsla(ctx.theme.table_header_bg).into(),
            border_widths: Edges::all(px(0.0)),
            border_color: clear(),
            border_style: gpui::BorderStyle::Solid,
        });
    });
}

/// 文字层（阶段 2）：格内文字 → 网格线 → 外框 → 当前格描边。
/// `focused` 是本行里当前格的**格下标**。
pub(crate) fn paint_table_row(
    rows: &[PaintedRow],
    ri: usize,
    ctx: &PaintCtx,
    focused: Option<usize>,
    window: &mut Window,
    cx: &mut App,
) {
    let row = &rows[ri];
    let spec = row.plan.table.as_ref().expect("由调用方保证");
    let lh = px(row.box_.line_height);
    let g = grid_of(rows, ri, window);
    let first = spec.row_index == 0;
    let last = spec.row_index + 1 >= spec.total_rows;
    let line_color = hsla(ctx.theme.table_border);
    window.paint_layer(clip_of(row, &g), |window| {
        for cell in &row.cells {
            let Some(line) = cell.lines.first() else { continue };
            // 文字左边界只有 `text_x` 一个来源 —— 光标与命中测试读的是同一个值。
            let origin = point(px(cell.text_x()), px(row.box_.y_top));
            let _ = line.paint(origin, lh, TextAlign::Left, None, window, cx);
            paint_formulas(line, &cell.formulas, origin, lh, window);
        }
        for &x in &g.columns {
            fill(window, x, g.top, g.hair, g.bottom - g.top, line_color);
        }
        if let Some(y) = g.rule {
            fill(window, g.left, y, g.right - g.left, g.hair, line_color);
        }
        window.paint_quad(gpui::PaintQuad {
            bounds: Bounds::new(point(px(g.left), px(g.top)), size(px(g.right - g.left), px(g.bottom - g.top))),
            corner_radii: corners(first, last, ctx.theme.radius_md),
            background: clear().into(),
            border_widths: Edges {
                top: px(if first { g.hair } else { 0.0 }),
                bottom: px(if last { g.hair } else { 0.0 }),
                left: px(g.hair),
                right: px(g.hair),
            },
            border_color: line_color,
            border_style: gpui::BorderStyle::Solid,
        });
        if let Some(cell) = focused.and_then(|i| row.cells.get(i)) {
            let i = cell.col;
            // 描边落在格线以内：左右各让开所在那条线，上下让开横线。
            let x0 = if i == 0 { g.left + g.hair } else { g.columns[i - 1] + g.hair };
            let x1 = g.columns.get(i).copied().unwrap_or(g.right - g.hair);
            let y1 = g.rule.unwrap_or(g.bottom - g.hair);
            let y0 = g.top + if first { g.hair } else { 0.0 };
            window.paint_quad(gpui::PaintQuad {
                bounds: Bounds::new(point(px(x0), px(y0)), size(px(x1 - x0), px(y1 - y0))),
                corner_radii: Corners::all(px(ctx.theme.radius_sm * 0.75)),
                background: clear().into(),
                border_widths: Edges::all(px(ACTIVE_OUTLINE)),
                // 主题是黑白灰：accent 是近黑 / 近白，1.5px 描边太重；
                // focus_ring 是同族的中灰，正是「低调的当前格」。
                border_color: hsla(ctx.theme.focus_ring),
                border_style: gpui::BorderStyle::Solid,
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 任意缩放下：每条线都在设备像素格上、粗细恰为 1 设备像素，
    /// 相邻两行的外框左右边落在同一列上（拼起来不错位）。
    #[test]
    fn grid_lines_land_on_device_pixels() {
        for scale in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
            let on_grid = |v: f32| ((v * scale) - (v * scale).round()).abs() < 1e-3;
            let a = row_grid(100.3, 420.7, 50.2, 77.9, &[180.45, 300.55], false, scale);
            let b = row_grid(100.3, 420.7, 77.9, 103.6, &[180.45, 300.55], true, scale);
            assert!((a.hair * scale - 1.0).abs() < 1e-5);
            for v in [a.left, a.right, a.top, a.bottom, a.rule.unwrap()]
                .into_iter()
                .chain(a.columns.iter().copied())
            {
                assert!(on_grid(v), "scale {scale}: {v} 不在设备像素上");
            }
            assert_eq!((a.left, a.right, a.columns.clone()), (b.left, b.right, b.columns.clone()));
            assert_eq!(a.bottom, b.top, "上一行的底就是下一行的顶");
            assert_eq!(b.rule, None, "末行由外框收尾");
        }
    }
}
