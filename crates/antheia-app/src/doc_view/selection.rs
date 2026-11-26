//! 选区与搜索高亮：单元格填充、区间矩形与可见文字跨度。

use super::*;

/// 一个格子在画面上要上的底色种类。
/// `selection` 就一个色值）。先分种类，再按种类取色，绘制阶段才知道
/// 该不该把整格涂满。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CellFill {
        WholeCell,
        Text,
}

/// 选区 `[s, e)` 落在本格上要用哪种底色；`None` = 不相交，不画。
///
/// 抽成纯函数是因为这里的边界判据踩过坑：
/// - 空格子的 `src` 是**退化区间** `[n, n]`，按普通格子的开区间判
///   （`e <= cs || s >= ce`）永远不相交 —— 整行空格子的高亮全部丢失
///   （用户报的 bug）。空格子改成「选区**经过**它的位置就整格填涂」。
/// - 非空格子：选区完整盖住 → 整格（与矩形选区同款，整格填涂没有
///   映射环节、天然不会错位）；只选了一段 → 逐字映射（`Text` 路径）。
pub(crate) fn cell_fill_for(src: std::ops::Range<usize>, s: usize, e: usize) -> Option<CellFill> {
    let (cs, ce) = (src.start, src.end);
    if cs == ce {
        return (s <= cs && e >= ce).then_some(CellFill::WholeCell);
    }
    if e <= cs || s >= ce {
        return None;
    }
    if s <= cs && e >= ce {
        Some(CellFill::WholeCell)
    } else {
        Some(CellFill::Text)
    }
}

/// 画表格里**一个格子**的选区。
/// `fill == WholeCell`：整格上底色（矩形选区 / 三击选整格）。
/// `fill == Text`：只把 `[s, e)` 与本格相交的那一段涂上。
/// 本行的高度内）。表格选区**绝不能按整行画**：行 `text` 是各单元格
/// 原因，新的矩形选区沿用同一条规矩。
pub(crate) fn paint_cell_fill(
    row: &PaintedRow,
    cell: &PaintedCell,
    s: usize,
    e: usize,
    fill: CellFill,
    color: Hsla,
    window: &mut Window,
) {
    let lh = px(row.box_.line_height);
    let top = px(row.box_.y_top);
    // 整格：一个矩形就够了。**不做圆角**：相邻格连在一起时要看起来是
    // 一整块，圆角会在交界处露出缝隙。
    if fill == CellFill::WholeCell {
        window.paint_quad(gpui::PaintQuad {
            bounds: Bounds::new(
                point(px(cell.x + 1.0), top),
                size(px((cell.width - 2.0).max(1.0)), px(row.box_.height)),
            ),
            corner_radii: Corners::all(px(0.0)),
            background: color.into(),
            border_widths: gpui::Edges::all(px(0.0)),
            border_color: clear(),
            border_style: gpui::BorderStyle::Solid,
        });
        return;
    }
    let Some(line) = cell.lines.first() else {
        return;
    };
    // 格内的两个下标：`cell.text` 是从 `cell.src` 去掉 marker 后的文字，
    // 而 `c_from` / `c_to` 也要跟着去掉前面的 marker。直接把源码偏移
    // 当文字下标用，遇到格里有 `**粗体**` 就会整体右移（这正是
    // `caret_pos` 与命中测试统一读 `text_at` 的原因）。
    let plan = &row.plan;
    let c_from = plan
        .text_index(s.max(cell.src.start))
        .saturating_sub(cell.text_at);
    let c_to = plan
        .text_index(e.min(cell.src.end))
        .saturating_sub(cell.text_at);
    if c_from >= c_to {
        return;
    }
    let Some(p0) = line.position_for_index(c_from, lh) else {
        return;
    };
    let Some(p1) = line.position_for_index(c_to, lh) else {
        return;
    };
    // gpui 的一个 `WrappedLine` 装着折行后的所有视觉行，`position_for_index`
    // 给的 `y` 是「第几个视觉行」。同一次选区的两端落在同一视觉行时画
    // 一条，跨行时逐行画两段 —— 早先只画一段，折行的格子里选区会
    // 从第一个视觉行一直拖到最后一个视觉行，盖住中间没选中的字。
    let left = px(cell.text_x());
    let vh = px(row.visual_height());
    if f32::from(p0.y) == f32::from(p1.y) {
        window.paint_quad(gpui::PaintQuad {
            bounds: Bounds::new(
                point(left + p0.x, top + p0.y),
                size(p1.x - p0.x, vh),
            ),
            corner_radii: Corners::all(px(0.0)),
            background: color.into(),
            border_widths: gpui::Edges::all(px(0.0)),
            border_color: clear(),
            border_style: gpui::BorderStyle::Solid,
        });
        return;
    }
    // 跨视觉行：首行从起点到格右边界，末行从格左边界到终点，中间整行涂满。
    let cell_right = px(cell.x + cell.width - CELL_PAD_X);
    let y0 = f32::from(p0.y);
    let y1 = f32::from(p1.y);
    let mut y = y0;
    while y <= y1 {
        let (x0, x1) = if y == y0 {
            (left + p0.x, cell_right)
        } else if y == y1 {
            (left, left + p1.x)
        } else {
            (left, cell_right)
        };
        if x1 > x0 {
            window.paint_quad(gpui::PaintQuad {
                bounds: Bounds::new(point(x0, top + px(y)), size(x1 - x0, vh)),
                corner_radii: Corners::all(px(0.0)),
                background: color.into(),
                border_widths: gpui::Edges::all(px(0.0)),
                border_color: clear(),
                border_style: gpui::BorderStyle::Solid,
            });
        }
        y += f32::from(vh);
    }
}

/// 单测放在 `smoke/table_smoke/` 里，拿不到它。包一层薄转发，
/// 逻辑仍然只有一份。
#[cfg(test)]
pub fn span_for_visual_line_pub(
    line: &gpui::WrappedLine,
    from_t: usize,
    to_t: usize,
    line_height: gpui::Pixels,
    vi: usize,
    text_left: f32,
    text_right: f32,
) -> Option<(gpui::Pixels, gpui::Pixels)> {
    span_for_visual_line(line, from_t, to_t, line_height, vi, text_left, text_right)
}

/// 失焦时的选区色：直接用主题里的**次级选中色**（Apple
/// `secondarySelectedControlColor` 的等价物，主题已按
/// systemGray 55% 调好）。不要在 `selection` 上乘 alpha —— 那是
/// 第二份「失焦该多淡」的口径，迟早和主题分叉。
///
/// 选区。画在**块底色之上、文字之下**。
/// 而不是 Excel 那样的色块。
pub(crate) fn paint_selection(
    doc: &antheia_doc::Document,
    layout: &Layout,
    rows: &[PaintedRow],
    focused: bool,
    preedit: Option<std::ops::Range<usize>>,
    ctx: &PaintCtx,
    window: &mut Window,
) {
    if rows.is_empty() {
        return;
    }
    // 组字中选区覆盖着组字串（上屏整段替换靠它），但那不是用户选中的
    // 文字：画成选区底色就是「拼音被选中了」。改画输入法惯用的下划线。
    if let Some(range) = preedit {
        paint_preedit_underline(range, rows, hsla(ctx.theme.text), window);
        return;
    }
    let color = hsla_alpha(if focused {
        ctx.theme.selection
    } else {
        ctx.theme.selection_inactive
    });
    if let Some(span) = doc.table_selection() {
        // 整格选中用淡 accent 填充（与文字选区区分：这是「格」被选中）。
        let color = crate::theme_bridge::rgba(ctx.theme.accent, if focused { 0.16 } else { 0.08 });
        for row in rows {
            if !row.is_table() {
                continue;
            }
            // 与 paint_table_row 同一裁剪：滚动后的整格填充也不许出界
            let clip = gpui::Bounds::new(
                point(px(row.box_.text_left), px(row.box_.y_top)),
                size(px(row.plan.content_width.max(0.0)), px(row.box_.height)),
            );
            window.paint_layer(clip, |window| {
                for cell in &row.cells {
                    if span.contains(row.line, cell.col) {
                        paint_cell_fill(
                            row,
                            cell,
                            cell.src.start,
                            cell.src.end,
                            CellFill::WholeCell,
                            color,
                            window,
                        );
                    }
                }
            });
        }
    } else {
        paint_range(doc.selection().range(), layout, rows, color, window);
    }
}

/// 选区落在**某一行可见文字**上的那一段（行内字节偏移）。
/// 返回 `None` 表示「这一行一点都不该涂」。抽成纯函数是为了能直接测 ——
/// 它踩过两次坑（见下），而那两次的现场都在这个函数里。
/// （源码区间一样）。光标停在折行后的第二行时 `from_t == to_t`，
/// 这一行 → 整行选中」，于是视觉行 0 被整行涂成选区色。
/// 表现为「光标在第二行，蓝色框住了上面一整行」。
/// 它**不知道 `text` 有多长**。而 `row_end` 常常越过可见文字的末尾：
/// 额外字节。于是算出的 `to_t > text.len()`。
/// 画不出来。表现就是「跨多行拖选嵌套列表时，中间那些行不高亮」——
/// 都取到了整行边界**。
pub(crate) fn selection_text_span(
    plan: &antheia_layout::LinePlan,
    row_start: usize,
    row_end: usize,
    sel: std::ops::Range<usize>,
) -> Option<(usize, usize)> {
    // 与这一行完全没有交叠
    if sel.end <= row_start || sel.start > row_end {
        return None;
    }
    let max_t = plan.text.len();
    let from_t = plan.text_index(sel.start.max(row_start)).min(max_t);
    let to_t = plan.text_index(sel.end.min(row_end)).min(max_t);
    // 空区间：一个像素都不要画
    if from_t >= to_t {
        return None;
    }
    Some((from_t, to_t))
}

pub(crate) fn paint_range(
    range: std::ops::Range<usize>,
    layout: &Layout,
    rows: &[PaintedRow],
    color: Hsla,
    window: &mut Window,
) {
    if range.is_empty() {
        return;
    }
    let s = range.start;
    let e = range.end;

    for row in rows {
        let Some(plan) = layout.lines.get(row.line) else {
            continue;
        };
        let row_start = row.box_.src_start;
        let row_end = row.box_.src_end;
        let lh = px(row.box_.line_height);

        // **空段落不画高亮**（用户定的）：plan.text 为空时
        // `selection_text_span` 本来就会给零宽区间而跳过 —— 空行保持
        // 这个行为，选区扫过空行时不留任何高亮痕迹。
        if plan.text.is_empty() && !row.is_table() {
            continue;
        }

        // 表格行必须**按单元格**画选区。
        // 行 `text` 是各单元格文字的拼接，用它算出来的是一条
        // 从行首拉到行尾的长条 —— 视觉上完全不对，
        // 而且竖线两侧的空白也被算进选区里。
        //
        // ⚠️ 这条分支必须排在 `selection_text_span` 之前：一整行空格子
        // 的行 `text` 为空，span 会给 None 把整行跳过 —— 格子级高亮
        // 全部丢失（用户报的「整行空格子选中没有高亮」）。格子级绘制
        // 只用源码区间 `s/e`，不依赖 span。
        if row.is_table() {
            // 与 paint_table_row 同一裁剪：滚动后的选区不许画到页边距
            let clip = gpui::Bounds::new(
                point(px(row.box_.text_left), px(row.box_.y_top)),
                size(px(row.plan.content_width.max(0.0)), px(row.box_.height)),
            );
            window.paint_layer(clip, |window| {
                for cell in &row.cells {
                    let Some(fill) = cell_fill_for(cell.src.clone(), s, e) else {
                        continue;
                    };
                    paint_cell_fill(row, cell, s, e, fill, color, window);
                }
            });
            continue;
        }

        let Some((from_t, to_t)) = selection_text_span(plan, row_start, row_end, range.clone())
        else {
            continue;
        };

        // **逐个视觉行**画。一个逻辑行折成 N 行时，`row.lines` 仍然只有
        // 1 条（gpui 把折行藏在 `WrappedLine` 的 `wrap_boundaries` 里），
        // 按 `lines.len()` 循环只会画第一行 —— 折行后的选区整段缺失，
        // 看起来像「选了但没高亮」。
        let Some(line) = row.lines.first() else {
            continue;
        };
        // 选区是否覆盖了整行。判据用**源码区间**而不是视觉位置：
        //
        // * `s <= row_start` —— 选区从本行开头或之前开始
        // * `e >= row_end`   —— 选区一直到本行末尾（含行尾 `\n` 处）
        //
        // ## 折行的段落要额外处理
        //
        // 折行时 `row.lines` 只有一条 `WrappedLine`，各个视觉行共享同一个
        // `row.box_`。选区覆盖整段时，`from_t`/`to_t` 就是整段的首尾，
        // 而 `span_for_visual_line` 对**中间那些视觉行**两端都取不到位置
        // （起点在第一行、终点在最后一行）→ `(None, None)`。
        //
        // 这正是用户报的「单行文本多行显示时，选中之后中间行不发蓝」：
        // 段落明明整段被选中，中间的视觉行却一个像素都不画。
        //
        // 所以：要么选区覆盖整行（多行选区的中间行），要么覆盖整段
        // （折行段落的中间视觉行），`(None, None)` 分支就应当涂满。
        for vi in 0..row.visual_lines() {
            let y = px(row.box_.y_top) + lh * vi as f32;
            let Some((x0, x1)) = span_for_visual_line(
                line,
                from_t,
                to_t,
                lh,
                vi,
                row.box_.text_left,
                row.box_.text_right(),
            ) else {
                continue;
            };
            if x1 <= x0 {
                continue;
            }
            window.paint_quad(gpui::PaintQuad {
                bounds: Bounds::new(point(x0, y), size(x1 - x0, lh)),
                corner_radii: Corners::all(px(0.0)),
                background: color.into(),
                border_widths: gpui::Edges::all(px(0.0)),
                border_color: clear(),
                border_style: gpui::BorderStyle::Solid,
            });
        }
    }
}

/// 求选区在某个视觉行上的横向区间（窗口坐标）。
/// 由调用方决定是「到行尾」还是「从行首」。
/// 一次文字选区在**某一个视觉行**上的水平区间。
/// `vi` 是视觉行序号（0 起）。返回 `None` 表示这个视觉行上没有选区。
/// 就返回 `(left, left)` 空区间。这个判据对**部分跨行的选区**是错的：
/// 于是用户看到「只有第一行和最后一行是蓝色的，中间是白的」。
/// 中间行整行涂；终点行从行首涂到终点；终点行之后的视觉行不涂。
/// （表格选区早就这么用了，见 `paint_cell_fill`）。
pub(crate) fn span_for_visual_line(
    line: &WrappedLine,
    from_t: usize,
    to_t: usize,
    line_height: Pixels,
    vi: usize,
    text_left: f32,
    text_right: f32,
) -> Option<(Pixels, Pixels)> {
    let lh = f32::from(line_height);
    let p_from = line.position_for_index(from_t, line_height)?;
    let p_to = line.position_for_index(to_t, line_height)?;
    let v_from = f32::from(p_from.y) / lh;
    let v_to = f32::from(p_to.y) / lh;
    let left = px(text_left);
    let right = px(text_right);
    // 容差 0.5：`position_for_index` 的 y 可能有半个像素的偏移，
    // 严格相等会把同一视觉行误判成不同行。
    let same = |a: f32, b: f32| (a - b).abs() < 0.5;
    match vi {
        // 起点行与终点行是同一个视觉行：只画两端之间
        _ if same(v_from, v_to) && same(v_from, vi as f32) => {
            Some((left + p_from.x, left + p_to.x))
        }
        // 起点所在的那个视觉行：从起点涂到行尾
        _ if same(v_from, vi as f32) => Some((left + p_from.x, right)),
        // 终点所在的那个视觉行：从行首涂到终点
        _ if same(v_to, vi as f32) => Some((left, left + p_to.x)),
        // 中间行：整行涂满
        _ if vi > 0 && v_from < vi as f32 && v_to > vi as f32 => Some((left, right)),
        _ => None,
    }
}
