//! 光标：几何、预编辑下划线与绘制。

use super::*;

/// 光标。画在**所有东西之上**。
/// 找光标所在的那一行。
/// 被画在上一行的行尾 —— 视觉上就是「光标停在错的地方」。
/// 从后往前则优先取下一行，也就是用户真正的落点。
pub(crate) fn caret_row<'a>(rows: &'a [PaintedRow], caret: usize) -> Option<&'a PaintedRow> {
    rows.iter()
        .rev()
        .find(|r| caret >= r.box_.src_start && caret <= r.box_.src_end)
}

/// 组字串下划线：逐字符边界取 [`caret_geom`]（与光标同一份几何，表格格、
/// 折行、引用都对），同一视觉行上的连成一段。组字串很短，逐点取不贵。
pub(crate) fn paint_preedit_underline(
    range: std::ops::Range<usize>,
    rows: &[PaintedRow],
    color: Hsla,
    window: &mut Window,
) {
    let Some(row) = caret_row(rows, range.start) else {
        return;
    };
    let a = row.plan.text_index(range.start);
    let b = row.plan.text_index(range.end).min(row.plan.text.len());
    let interior = row.plan.text[a..b].char_indices().skip(1);
    let points = std::iter::once(range.start)
        .chain(interior.map(|(i, _)| row.plan.src_index(a + i)))
        .chain(std::iter::once(range.end));
    let mut segs: Vec<(f32, f32, f32, f32)> = Vec::new(); // (y, h, x0, x1)
    for at in points {
        let Some(g) = caret_geom(rows, at) else {
            continue;
        };
        let (x, y, h) = (
            f32::from(g.rect.origin.x),
            f32::from(g.rect.origin.y),
            f32::from(g.rect.size.height),
        );
        match segs.last_mut() {
            Some(s) if (s.0 - y).abs() < 0.5 => s.3 = x,
            _ => segs.push((y, h, x, x)),
        }
    }
    for (y, h, x0, x1) in segs {
        if x1 <= x0 {
            continue;
        }
        window.paint_quad(gpui::PaintQuad {
            bounds: Bounds::new(point(px(x0), px(y + h - 2.0)), size(px(x1 - x0), px(1.0))),
            corner_radii: Corners::all(px(0.0)),
            background: color.into(),
            border_widths: gpui::Edges::all(px(0.0)),
            border_color: clear(),
            border_style: gpui::BorderStyle::Solid,
        });
    }
}

/// 光标矩形（窗口坐标，不含滑动偏移）与它该被裁进的框。
pub(crate) struct CaretGeom {
    pub rect: Bounds<Pixels>,
    /// 表格行：表格可见的横向范围（宽表滚动后格子会被裁掉一截）。
    pub clip: Option<Bounds<Pixels>>,
}

/// **光标几何的唯一出处**：绘制光标、动画目标、IME 候选框、表格菜单锚点
/// 都读这一份。早先绘制在 `paint_caret` 里另外套了引用带的借缩进与表格
/// 裁剪，而 IME 读的 `caret_rect_at` 没套 —— 引用里的空行上、横向滚过
/// 的表格里，候选窗与光标对不上。
pub(crate) fn caret_geom(rows: &[PaintedRow], offset: usize) -> Option<CaretGeom> {
    let row = caret_row(rows, offset)?;
    let lh = px(row.box_.line_height);
    // `caret_pos` 的 y 含折行偏移，折成 N 行的段落里光标落在自己那一行。
    let p = row.caret_pos(offset, lh)?;
    let x = quote_band_caret_x(rows, row).map(px).unwrap_or(p.x);
    let clip = row.is_table().then(|| {
        gpui::Bounds::new(
            point(px(row.box_.text_left), px(row.box_.y_top)),
            size(px(row.plan.content_width.max(0.0)), px(row.box_.height)),
        )
    });
    Some(CaretGeom {
        rect: Bounds::new(point(x, p.y), size(px(CARET_W), lh)),
        clip,
    })
}

pub(crate) fn paint_caret(
    caret: usize,
    rows: &[PaintedRow],
    anim: &crate::editor::CaretAnim,
    ctx: &PaintCtx,
    window: &mut Window,
) {
    if rows.is_empty() {
        return;
    }
    let alpha = anim.alpha;
    if alpha <= 0.01 {
        return;
    }
    // 光标只画在它自己那一行上（首帧 `rows` 还没有光标行时跳过）。
    // 始终用**本帧** `row_boxes` 推导出的几何：光标在哪就画在哪，没有滑动。
    let Some(geom) = caret_geom(rows, caret) else {
        return;
    };
    let lh = geom.rect.size.height;
    let (x, y) = (geom.rect.origin.x, geom.rect.origin.y);

    // Hsla 的 alpha 要**乘**进去，不能直接覆盖主题里那个值
    let base = hsla(ctx.theme.caret);
    let faded = gpui::Hsla {
        h: base.h,
        s: base.s,
        l: base.l,
        a: base.a * alpha,
    };
    // 宽表滚动后光标可能落在被裁掉的格子里 —— 和表格其他绘制一样
    // 在内容矩形内裁剪，不许画到页边距上。
    let paint = |window: &mut Window| {
        window.paint_quad(gpui::PaintQuad {
            bounds: Bounds::new(point(x, y), size(px(CARET_W), lh)),
            corner_radii: Corners::all(px(1.0)),
            background: faded.into(),
            border_widths: gpui::Edges::all(px(0.0)),
            border_color: clear(),
            border_style: gpui::BorderStyle::Solid,
        });
    };
    // 只裁横向：纵向滑动时光标从上一行滑进来，按行带裁会被切掉半截。
    if let Some(clip) = geom.clip {
        let top = clip.top().min(y);
        let bottom = clip.bottom().max(y + lh);
        let clip = gpui::Bounds::new(point(clip.left(), top), size(clip.size.width, bottom - top));
        window.paint_layer(clip, paint);
    } else {
        paint(window);
    }
}
