//! 块底色：代码块 / 引用 / 提示块背景的分组与绘制。

use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum BlockBackground {
    Code,
    Math,
    Quote,
    Callout(antheia_markdown::CalloutKind),
}

pub(crate) fn background_kind(row: &PaintedRow) -> Option<BlockBackground> {
    if row.media {
        return None;
    }
    row.plan.decorations.iter().rev().find_map(|d| match d {
        Decoration::BlockBackground { .. } => Some(BlockBackground::Code),
        Decoration::MathBackground => Some(BlockBackground::Math),
        Decoration::QuoteBackground => Some(BlockBackground::Quote),
        Decoration::CalloutBackground(kind) => Some(BlockBackground::Callout(*kind)),
        _ => None,
    })
}

pub(crate) fn background_runs(rows: &[PaintedRow]) -> Vec<(usize, usize, BlockBackground)> {
    let mut runs = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        let Some(kind) = background_kind(&rows[i]) else {
            i += 1;
            continue;
        };
        let mut end = i;
        let mut j = i + 1;
        while j < rows.len() {
            if background_kind(&rows[j]) == Some(kind)
                && (background_left(&rows[j], kind) - background_left(&rows[i], kind)).abs() < 0.5
            {
                end = j;
            } else if !(!rows[j].media
                && rows[j].plan.text.is_empty()
                && rows[j].plan.decorations.is_empty()
                && rows[j].plan.indents.is_empty()
                && rows[j].plan.table.is_none())
            {
                break;
            }
            j += 1;
        }
        runs.push((i, end, kind));
        i = end + 1;
    }
    runs
}

pub(crate) fn background_left(row: &PaintedRow, kind: BlockBackground) -> f32 {
    if matches!(kind, BlockBackground::Quote | BlockBackground::Callout(_)) {
        // 子列表只缩进文字，不应切断外层引用的底色和竖线。
        row.box_.text_left - row.box_.indent_px + 6.0
    } else {
        row.box_.text_left - CODE_BG_PAD
    }
}

/// 引用底色带内部空行的光标缩进。
///
/// 两引用之间的空行不属于任何引用块，但被 [`background_runs`] 并进了
/// 引用底色带（共享背景）。光标若按段落边距画，会落在引用框**左边框
/// 上** —— 视觉上「跳出引用框」（用户报的 bug）。空行自己没有缩进
/// 信息，从带内**上 / 下最近的引用行**借 `text_left`。
///
/// 只有一侧是引用行的不算：那不是「带内空行」，而是引用前后的段落
/// 分隔空行，光标就该停在段落边距上。
pub(crate) fn quote_band_caret_x(rows: &[PaintedRow], row: &PaintedRow) -> Option<f32> {
    if row.is_table() || !row.plan.text.is_empty() {
        return None;
    }
    let idx = rows.iter().position(|r| std::ptr::eq(r, row))?;
    for (start, end, kind) in background_runs(rows) {
        if !matches!(kind, BlockBackground::Quote | BlockBackground::Callout(_)) {
            continue;
        }
        if !(start <= idx && idx <= end) {
            continue;
        }
        let above = rows[start..idx]
            .iter()
            .rposition(|r| !r.plan.text.is_empty())
            .map(|i| start + i);
        let below = rows[idx + 1..=end]
            .iter()
            .position(|r| !r.plan.text.is_empty())
            .map(|i| idx + 1 + i);
        let (a, b) = (above?, below?);
        // 借**更浅**的一侧：引用带的基础缩进。带内可能嵌着更深的子列表
        // （`> - 项目`），按它的深度借会把光标放进列表层级里。
        let src = if rows[a].box_.text_left <= rows[b].box_.text_left { a } else { b };
        return Some(rows[src].box_.text_left);
    }
    None
}

pub(crate) fn paint_block_backgrounds(
    rows: &[PaintedRow],
    ctx: &PaintCtx,
    media: &crate::media::MediaState,
    active: Option<usize>,
    window: &mut Window,
) {
    for (start, end, kind) in background_runs(rows) {
        let first = &rows[start];
        let last = &rows[end];
        if media.is_displayed(first.plan.block_index, active, ctx.view_mode) {
            continue;
        }
        let (color, bar) = match kind {
            BlockBackground::Code => (hsla(ctx.theme.code_bg), None),
            BlockBackground::Math => {
                let mut c = hsla(ctx.theme.text);
                c.a = 0.06;
                (c, None)
            }
            BlockBackground::Quote => {
                let mut c = hsla(ctx.theme.quote_bar);
                c.a = 0.12;
                (c, Some(hsla(ctx.theme.quote_bar)))
            }
            BlockBackground::Callout(kind) => {
                let c = callout_colors(kind, ctx);
                // bg 是不透明实色（10% 色调预算已在主题里合成好），
                // 不再在这里乘透明度 —— 半透明会让「垫在什么底色上」
                // 不确定，AA 对比度就没法在单测里钉死。
                (hsla(c.bg), Some(hsla(c.bar)))
            }
        };
        let left = background_left(first, kind);
        let height = last.box_.y_bottom() - first.box_.y_top;
        window.paint_quad(gpui::PaintQuad {
            bounds: Bounds::new(
                point(px(left), px(first.box_.y_top)),
                size(px(first.box_.text_right() + CODE_BG_PAD - left), px(height)),
            ),
            corner_radii: Corners::all(px(ctx.theme.radius_md.min(8.0))),
            background: color.into(),
            border_widths: gpui::Edges::all(px(0.0)),
            border_color: clear(),
            border_style: gpui::BorderStyle::Solid,
        });
        if let Some(color) = bar {
            window.paint_quad(gpui::PaintQuad {
                bounds: Bounds::new(
                    point(px(left), px(first.box_.y_top)),
                    size(px(3.0), px(height)),
                ),
                corner_radii: Corners::all(px(1.5)),
                background: color.into(),
                border_widths: gpui::Edges::all(px(0.0)),
                border_color: clear(),
                border_style: gpui::BorderStyle::Solid,
            });
        }
    }
}
