//! 表格行的排版计划：单元格切分、对齐与分隔行识别。

use super::*;

/// 表格的一行 → 带单元格的排版计划。
///
/// 返回 `None` 表示这个块虽然是 Table，但这一行对不上任何一条
/// `TableRow`（编辑过程中的半截行），此时退回普通文字排版。
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan_table_line(
    src: &str,
    leaf: &Leaf,
    line: &Range<usize>,
    raw: &str,
    align: &[Align],
    p: &LayoutParams,
    mode: MarkerMode,
    metrics: LineMetrics,
    indent_px: f32,
    caret: Option<usize>,
) -> Option<LinePlan> {
    let block = leaf.block;
    let is_delimiter = is_table_delimiter(raw);

    // ── 源码视图：表格按纯文本显示 ──────────────────────
    //
    // 表格是唯一**完全绕过 `plan.text`** 的块：它的内容装在 `cells` 里，
    // 由渲染层按列宽重排成真正的表格。所以「让标记显示」对它无效 ——
    // 源码视图里它照样渲染成表格，用户看到的就是「源码视图还显示渲染
    // 结果」。
    //
    // 直接返回 `None`，交给上面的调用方按普通段落处理：`| a | b |`
    // 原样显示出来，这才是源码视图该有的样子。
    if mode == MarkerMode::All {
        return None;
    }

    // 分隔行在 WYSIWYG 里不显示，但必须留一个空计划给光标。
    // 它不在 `rows` 里（pulldown-cmark 把它当表头语法的一部分，不产出行），
    // 所以要在 row 匹配之前单独处理。
    if is_delimiter {
        // 行高压到最小：它不显示，就不该在表头和数据行之间留一条空行。
        // 行高仍然 > 0，光标停上来时也有地方落。
        let flat = LineMetrics::new(metrics.font_size, 0.22, p.ascent_ratio, p.descent_ratio);
        return Some(LinePlan {
            task_checked: None,
            src: line.clone(),
            text: String::new(),
            runs: Vec::new(),
            // 整行都是「不显示」的内容：光标进去会被吸附回行首，
            // 而行首恰好是分隔行开头，不会插到 `---` 中间。
            gaps: vec![Gap {
                src: line.clone(),
                at: 0,
            }],
            metrics: flat,
            indents: Vec::new(),
            decorations: Vec::new(),
            cells: Vec::new(),
            table: Some(TableSpec {
                align: align.to_vec(),
                header: false,
                delimiter: true,
                row_index: 0,
                total_rows: block.rows.len(),
            }),
            indent_px,
            content_width: (p.content_width - indent_px).max(120.0),
            block_index: leaf.top_index,
        });
    }

    // 找到这一行属于表格里的第几条 row。
    //
    // 用「整行跨度」而不是第一个单元格：分隔行 `| --- | --- |` 不在
    // `rows` 里（上面已单独处理），只看 cell_src 会匹配不上，
    // 数据行就掉回普通文字排版，屏幕上重新冒出 `| --- | --- |`。
    let row_index = block
        .rows
        .iter()
        .position(|r| match row_span(r) {
            Some((a, b)) => a <= line.end && line.start <= b,
            None => false,
        })?;
    let mut cells: Vec<CellPlan> = Vec::with_capacity(block.rows[row_index].cells.len());
    let mut text = String::new();
    let mut runs: Vec<RunSpec> = Vec::new();
    let mut gaps: Vec<Gap> = Vec::new();

    let row = &block.rows[row_index];
    let mut prev_end = line.start;
    for (ci, inlines) in row.cells.iter().enumerate() {
        let cell_src = row.cell_src.get(ci).cloned().unwrap_or(prev_end..prev_end);
        // 单元格两侧的空白与 `|` 都不显示 → 记成 gap。
        // 光标落进去会被 `snap_out_of_gaps` 拉到单元格内容边界。
        let mut content_start = cell_src.start;
        let mut content_end = cell_src.end;
        while content_start < content_end && src.as_bytes().get(content_start) == Some(&b' ') {
            content_start += 1;
        }
        while content_end > content_start && src.as_bytes().get(content_end - 1) == Some(&b' ') {
            content_end -= 1;
        }
        // 上一单元格内容末尾 → 本单元格内容开头之间的一切都不显示：
        // 开头的 `| `、中间的 ` | `、结尾的 ` |`。
        // **行首那一段也必须记成 gap**，否则光标能停在 `|` 上 ——
        // 那是个看不见的字符，光标会显得莫名其妙地偏在行外。
        if content_start > prev_end {
            gaps.push(Gap {
                src: prev_end..content_start,
                at: text.len(),
            });
        }

        let cell_range = content_start..content_end;
        let mut cb = Builder {
            mode,
            out: String::new(),
            runs: Vec::new(),
            gaps: Vec::new(),
            cursor: content_start,
            // 表格单元格内也按行内规则：光标在这个单元格的这段里才露标记
            caret,
            caret_on_this_line: mode.show(),
        };
        for sp in inlines
            .iter()
            .filter(|sp| overlaps(sp.src.clone(), cell_range.clone()))
        {
            cb.push_span(src, sp, &cell_range, SpanKind::Plain);
        }
        cb.push_tail(src, &cell_range, SpanKind::Plain);

        let text_at = text.len();
        text.push_str(&cb.out);
        let inner_gaps: Vec<Gap> = cb
            .gaps
            .iter()
            .map(|g| Gap {
                src: g.src.clone(),
                at: g.at + text_at,
            })
            .collect();
        gaps.extend(inner_gaps);
        // 行级 runs 就是各单元格 runs 的顺序拼接（RunSpec 没有 `at`，
        // 靠前面的 len 累加隐式定位）
        let cell_runs = cb.finish_runs(cb.out.len());
        for r in &cell_runs {
            runs.push(RunSpec {
                kind: r.kind,
                style: r.style,
                len: r.len,
            });
        }
        cells.push(CellPlan {
            src: content_start..content_end,
            text: cb.out,
            runs: cell_runs,
            gaps: Vec::new(),
            text_at,
        });
        prev_end = content_end;
    }
    // 最后一个单元格之后的收尾（`| `）
    if line.end > prev_end {
        gaps.push(Gap {
            src: prev_end..line.end,
            at: text.len(),
        });
    }

    Some(LinePlan {
        task_checked: None,
        src: line.clone(),
        text,
        runs,
        gaps: merge_adjacent(gaps),
        metrics,
        indents: Vec::new(),
        decorations: Vec::new(),
        cells,
        table: Some(TableSpec {
            align: align.to_vec(),
            header: row.header,
            delimiter: false,
            row_index,
            total_rows: block.rows.len(),
        }),
        indent_px,
        content_width: (p.content_width - indent_px).max(120.0),
        block_index: leaf.top_index,
    })
}

/// 一条 `TableRow` 覆盖的源码跨度。
pub(crate) fn row_span(row: &antheia_markdown::TableRow) -> Option<(usize, usize)> {
    let start = row.cell_src.iter().map(|c| c.start).min()?;
    let end = row.cell_src.iter().map(|c| c.end).max()?;
    Some((start, end))
}

/// `| --- | :---: |` 这条分隔行？
pub(crate) fn is_table_delimiter(raw: &str) -> bool {
    let t = raw.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    t.split('|').all(|c| {
        let c = c.trim();
        !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':' | ' '))
    }) && t.contains('-')
}
