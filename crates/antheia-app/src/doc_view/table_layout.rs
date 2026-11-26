//! 表格排版：列宽测量、冻结与单元格 shaping。

use super::*;

/// 量列宽时最多看多少行。
/// 在首帧会把两千个单元格全部排版一遍，界面直接卡住。
/// 超过上限就只量前 `MAX` 行 —— 列宽略窄一点，但首屏立刻能出来。
pub(crate) const MAX_MEASURE_ROWS: usize = 300;

/// 光标所在表格的冻结列宽（STABILITY R4，见 `layout_table_cells`）。
#[derive(Clone, Debug)]
pub(crate) struct TableFreeze {
    /// 表格的顶层块下标（光标在表内时它不会变）
    pub(crate) block: usize,
    /// 冻结时表格的 content_id
    pub(crate) content_id: antheia_layout::BlockId,
    pub(crate) widths: Vec<f32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct TableCacheKey {
    pub(crate) id: antheia_layout::BlockId,
    pub(crate) theme: u32,
    pub(crate) font: u32,
    pub(crate) mode: u32,
    pub(crate) math: u64,
}

/// 给表格行算好每个单元格的横坐标与排版结果。
/// 同一列取最宽的那格，再据此定列宽。只量当前可见行会让滚动时列宽跳动。
pub(crate) fn layout_table_cells(
    cache: &mut ShapeCache,
    layout: &Layout,
    rows: &mut [PaintedRow],
    ctx: &PaintCtx,
    window: &Window,
    col_cache: &mut HashMap<TableCacheKey, Vec<f32>>,
    loaded_widths: &mut std::collections::HashMap<antheia_layout::BlockId, Vec<f32>>,
    table_scroll: &std::collections::HashMap<antheia_layout::BlockId, f32>,
    _generation: u64,
    active: Option<usize>,
    freeze: &mut Option<TableFreeze>,
) {
    // ── 列宽冻结（STABILITY R4）──────────────────────────────
    //
    // 光标在表格里时列宽**冻结**：格内打字改了内容 → content_id 变 →
    // 缓存 miss，早先会立刻按新文字重量列宽，整张表随每个按键横向抖。
    // 冻结期间 miss 一律沿用冻结值（列数变了才重量）；离开表格后，
    // 没被用户拖过的列宽丢弃、按最终内容重量一次。
    let leaving = freeze.as_ref().is_some_and(|f| Some(f.block) != active);
    if leaving {
        let f = freeze.take().unwrap();
        if !loaded_widths.contains_key(&f.content_id) {
            col_cache.retain(|k, _| k.id != f.content_id);
        }
    }
    // 块指纹不含绝对偏移，普通段落编辑或前方插入行都不令列宽失效。
    for row in rows.iter_mut() {
        let Some(spec) = row.plan.table.clone() else {
            continue;
        };
        if spec.delimiter || row.plan.cells.is_empty() {
            continue;
        }
        let block = row.plan.block_index;
        let unit_index = layout
            .units
            .partition_point(|u| u.line_start <= row.line)
            .saturating_sub(1);
        let Some(unit) = layout.units.get(unit_index) else {
            continue;
        };
        // 键用 **content_id**（不含标记可见性与光标分量，见
        // `UnitSpan::content_id`）：光标进出表格、在格间移动都不换键。
        let key = TableCacheKey {
            id: unit.content_id,
            theme: ctx.theme_epoch,
            font: ctx.fonts.epoch,
            mode: ctx.view_mode as u32,
            math: ctx.math_epoch,
        };
        row.table_key = Some(key);
        let in_table = active == Some(block);
        if !col_cache.contains_key(&key) {
            let frozen = freeze
                .as_ref()
                .filter(|f| in_table && f.block == block && f.widths.len() == row.plan.cells.len());
            // 冻结中内容变了（格内打字）：用户拖过的列宽跟着新 id 走，
            // 否则一离开表格就会被当成「没拖过」丢掉。
            if let Some(f) = frozen
                && f.content_id != key.id
                && let Some(w) = loaded_widths.remove(&f.content_id)
            {
                loaded_widths.insert(key.id, w);
            }
            // 缓存 miss 时先看磁盘存档里有没有这张表拖过的列宽
            //（BACKLOG F-05）：重开文件、换主题/字号之后 key 会变，
            // 但 content_id 不变 —— 存档按 id 命中，列宽因此跨会话成立。
            let w = match (loaded_widths.get(&key.id), frozen) {
                (Some(w), _) => w.clone(),
                (None, Some(f)) => f.widths.clone(),
                (None, None) => measure_columns(cache, layout, block, ctx, window),
            };
            // 每张表只保留当前排版参数的缓存；手动列宽由 loaded_widths 保存。
            col_cache.retain(|cached, _| cached.id != key.id);
            col_cache.insert(key, w);
        }
        let cols = &col_cache[&key];
        if in_table
            && freeze
                .as_ref()
                .is_none_or(|f| f.block != block || f.content_id != key.id || &f.widths != cols)
        {
            *freeze = Some(TableFreeze {
                block,
                content_id: key.id,
                widths: cols.clone(),
            });
        }
        // 宽表水平滚动：总宽超出可用宽度（`plan.content_width`，从
        // text_left 起算）才有得滚。cells 的 x 在这里**一次性**减成
        // 屏幕位 —— 之后绘制、命中、光标全部读 PaintedCell 派生
        // （见 `PaintedRow::table_scroll`），不存在第二份补偿。
        let total: f32 = cols.iter().sum();
        let overflow = (total - row.plan.content_width).max(0.0);
        // 滚动量的键与写入端（`table_scroll_target` → `table_key.id`）、
        // 清理端（`prune_table_cols`）统一用 **content_id**：R4 改造时
        // 读取端漏改，键位不一致导致横滚永远不生效（实测复现）。
        let scroll = table_scroll
            .get(&unit.content_id)
            .copied()
            .unwrap_or(0.0)
            .clamp(0.0, overflow);
        let mut x = row.box_.text_left - scroll;
        let mut painted = Vec::with_capacity(row.plan.cells.len());
        for (i, cell) in row.plan.cells.iter().enumerate() {
            let w = cols.get(i).copied().unwrap_or(CELL_MIN_W);
            let align = spec
                .align
                .get(i)
                .copied()
                .unwrap_or(antheia_markdown::Align::None);
            let inner_width = (w - CELL_PAD_X * 2.0).max(24.0);
            let (lines, formulas) =
                shape_cell(cache, cell, spec.header, i, block, inner_width, ctx, window);
            painted.push(PaintedCell {
                col: i,
                src: cell.src.clone(),
                x,
                width: w,
                align,
                text_at: cell.text_at,
                lines,
                formulas,
            });
            x += w;
        }
        row.cells = painted;
    }
    // 不删除离开视口的表格缓存：用户手工拖出的列宽必须在滚动离开再回来后
    // 继续生效。缓存只包含每张表少量 f32，文档编辑/主题变化时由 Editor
    // 主动清空，避免把视图状态与文档生命周期混在一起。
}

/// 量出某张表每一列的自然宽度。
/// 滚到下面时列宽会突然变一次。
pub(crate) fn measure_columns(
    cache: &mut ShapeCache,
    layout: &Layout,
    block: usize,
    ctx: &PaintCtx,
    window: &Window,
) -> Vec<f32> {
    let mut out: Vec<f32> = Vec::new();
    let mut measured = 0usize;
    // ⚠️ 这里**不能用 partition_point**：空行的 `block_index` 是 usize::MAX
    // （不属于任何块），交错在块与块之间 —— 这个键不单调，二分会落到
    // 空行上，`take_while` 立刻断掉，量出空表 → 全部列宽被钳到
    // CELL_MIN_W。用户看到的「表格变得非常窄」就是它（2026-10-08 把
    // 线性扫描改二分时引入）。行表按文档序排，块的第一行用线性找；
    // 量宽只在列宽缓存缺失时跑，不是每帧成本。
    let first = layout
        .lines
        .iter()
        .position(|p| p.block_index == block)
        .unwrap_or(layout.lines.len());
    for (_, plan) in layout
        .lines
        .iter()
        .enumerate()
        .skip(first)
        .take_while(|(_, p)| p.block_index == block)
    {
        if plan.table.as_ref().is_some_and(|t| t.delimiter) {
            continue;
        }
        if measured >= MAX_MEASURE_ROWS {
            break;
        }
        measured += 1;
        for (i, cell) in plan.cells.iter().enumerate() {
            // 量自然宽度时禁用折行，否则长文本会被错误地量成视口宽度。
            let header = plan.table.as_ref().is_some_and(|t| t.header);
            let (lines, _) = shape_cell(cache, cell, header, i, block, f32::INFINITY, ctx, window);
            let natural = lines
                .iter()
                .map(|l| f32::from(l.width()))
                .fold(0.0f32, f32::max);
            let w = natural + CELL_PAD_X * 2.0;
            if out.len() <= i {
                out.resize(i + 1, 0.0);
            }
            out[i] = out[i].max(w);
        }
    }
    for w in out.iter_mut() {
        *w = w.max(CELL_MIN_W);
    }
    out
}

/// 单元格排版。编辑视图按列宽折行，量列宽时传入无穷宽度以取得自然宽度。
pub(crate) fn shape_cell(
    cache: &mut ShapeCache,
    cell: &antheia_layout::CellPlan,
    header: bool,
    col: usize,
    owner: usize,
    cell_width: f32,
    ctx: &PaintCtx,
    window: &Window,
) -> (Rc<Vec<WrappedLine>>, Vec<crate::inline_math::FormulaSpan>) {
    let font_size = ctx.theme.typography.body_size * 0.94;
    let formula_width = if cell_width.is_finite() {
        cell_width
    } else {
        1000.0
    };
    let formulas = formula_spans(
        &cell.text,
        &cell.runs,
        font_size,
        formula_width,
        owner,
        ctx,
    );
    let key = ShapeKey {
        line: 0,
        text_hash: fnv1a(cell.text.as_bytes()),
        style_hash: run_hash(&cell.runs) ^ formula_hash(&formulas) ^ u64::from(header),
        width: cell_width.to_bits(),
        font_size: font_size.to_bits(),
        theme_epoch: ctx.theme_epoch,
        font_epoch: ctx.fonts.epoch,
        view_mode: ctx.view_mode as u32,
        sub: col as u32 + 1,
    };
    if let Some(v) = cache.get(key) {
        return (v, formulas);
    }
    let runs = mask_formula_runs(build_cell_runs(cell, header, ctx), &formulas);
    let shaped = window
        .text_system()
        .shape_text(
            SharedString::from(cell.text.clone()),
            px(font_size),
            &runs,
            if cell_width.is_finite() {
                Some(px(cell_width))
            } else {
                None
            },
            None,
        )
        .unwrap_or_default();
    let rc = Rc::new(apply_formula_layout(
        shaped.into_vec(),
        &formulas,
        if cell_width.is_finite() {
            Some(px(cell_width))
        } else {
            None
        },
    ));
    cache.put(key, rc.clone());
    (rc, formulas)
}

/// 表头格一律至少半粗（semibold）：量列宽与排版走同一份 runs，光标几何自洽。
pub(crate) fn build_cell_runs(cell: &antheia_layout::CellPlan, header: bool, ctx: &PaintCtx) -> Vec<TextRun> {
    let mut runs = Vec::with_capacity(cell.runs.len());
    for spec in &cell.runs {
        if spec.len == 0 {
            continue;
        }
        let mut font = font_for(spec.kind, spec.style, &ctx.fonts);
        if header {
            if font.weight < gpui::FontWeight::SEMIBOLD {
                font.weight = gpui::FontWeight::SEMIBOLD;
            }
        }
        let color = color_for(spec.kind, &ctx.theme);
        let (bg, underline, strike) = decorations_for(spec, &ctx.theme);
        runs.push(TextRun {
            len: spec.len,
            font,
            color,
            background_color: bg,
            underline,
            strikethrough: strike,
        });
    }
    runs
}
