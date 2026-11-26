//! 单行 shaping：公式占位与排版、语法高亮哈希。

use super::*;

/// 排一行。**只需要 `&Window`** —— `TextSystem::shape_text` 是 `&self`，
/// 所以它能在持有 `Entity::read` 借用的情况下跑。
pub(crate) fn shape_line(
    cache: &mut ShapeCache,
    plan: &LinePlan,
    _line_index: usize,
    ctx: &PaintCtx,
    content_w: f32,
    window: &Window,
) -> (Rc<Vec<WrappedLine>>, Vec<crate::inline_math::FormulaSpan>) {
    let content_w = content_w.min(plan.content_width);
    if ctx.scroll_trace && plan.runs.iter().any(|r| r.style.math) {
        crate::session::append_debug_log(&format!(
            "SHAPEDRV math line text_len={} runs={} active={:?}",
            plan.text.len(),
            plan.runs.len(),
            ctx.active
        ));
    }
    if plan.table.is_some() {
        return (Rc::new(Vec::new()), Vec::new());
    }
    // 源码视图不渲染行内公式：`$x^2$` 就该原样显示。
    let formulas = if ctx.view_mode == ViewMode::Source {
        Vec::new()
    } else {
        formula_spans(
            &plan.text,
            &plan.runs,
            plan.metrics.font_size,
            content_w,
            plan.block_index,
            ctx,
        )
    };
    let key = ShapeKey {
        // 字形只依赖文字、样式和宽度；前面的文字增删不能令代码行失效。
        line: 0,
        text_hash: fnv1a(plan.text.as_bytes()),
        style_hash: run_hash(&plan.runs) ^ highlight_hash(plan, ctx) ^ formula_hash(&formulas),
        width: content_w.to_bits(),
        font_size: plan.metrics.font_size.to_bits(),
        theme_epoch: ctx.theme_epoch,
        font_epoch: ctx.fonts.epoch,
        view_mode: ctx.view_mode as u32,
        sub: 0,
    };
    if let Some(v) = cache.get(key) {
        return (v, formulas);
    }
    // ── Emoji 短码：`:smile:` → `😄` ──────────────────
    //
    // 与行内公式同一处动手（都在「喂给 shape_text 之前」），前提一样：
    // **源码字节一个都不动**。光标定位、选区高亮、保存继续走
    // `plan.text`，于是「删掉 `:smile:` 要按 7 次退格」和删 `**粗**`
    // 的体验一致 —— 用户改源码，看见渲染结果。
    //
    // **源码视图不替换**：那是「看源码」的模式，`:smile:` 就该是
    // `:smile:`，把它变成 😄 就又在显示渲染结果了。
    //
    // 必须重切 runs：gpui 要求所有 run 的 `len` 之和等于字符串长度，
    // 替换后字符串短了几个字节，沿用旧 runs 会越界读。
    // hits: (起点, 短码字节数, emoji 字节数)
    let source_view = ctx.view_mode == ViewMode::Source;
    let emoji_hits: Vec<(usize, usize, usize)> = if source_view {
        Vec::new()
    } else {
        crate::emoji::spans(&plan.text)
            .into_iter()
            .map(|(s, l, e)| (s, l, e.len()))
            .collect()
    };
    let (text, runs) = if emoji_hits.is_empty() {
        (plan.text.clone(), build_runs(plan, ctx))
    } else {
        let new_text = crate::emoji::replace(&plan.text).unwrap();
        let runs = rescale_runs(build_runs(plan, ctx), &emoji_hits, &plan.text);
        (new_text, runs)
    };
    let runs = mask_formula_runs(runs, &formulas);
    let shaped = window
        .text_system()
        .shape_text(
            SharedString::from(text),
            px(plan.metrics.font_size),
            &runs,
            Some(px(content_w)),
            None,
        )
        .unwrap_or_default();
    let rc = Rc::new(apply_formula_layout(
        shaped.into_vec(),
        &formulas,
        Some(px(content_w)),
    ));
    cache.put(key, rc.clone());
    (rc, formulas)
}

pub(crate) fn formula_spans(
    text: &str,
    runs: &[antheia_layout::RunSpec],
    font_size: f32,
    width: f32,
    owner: usize,
    ctx: &PaintCtx,
) -> Vec<crate::inline_math::FormulaSpan> {
    if ctx.view_mode == ViewMode::Source
        || ctx.active == Some(owner)
        || !runs.iter().any(|r| r.style.math)
    {
        return Vec::new();
    }
    let color = ctx.theme.math_fg;
    crate::inline_math::spans(
        text,
        runs,
        font_size,
        [color.r, color.g, color.b],
        width,
        &ctx.formulas,
    )
}

pub(crate) fn formula_hash(spans: &[crate::inline_math::FormulaSpan]) -> u64 {
    spans.iter().fold(0, |h, s| {
        (h ^ s.range.start as u64
            ^ ((s.formula.width * s.scale).to_bits() as u64).rotate_left(32)
            ^ s.formula.height.to_bits() as u64)
            .wrapping_mul(0x1000_0000_01b3)
    })
}

pub(crate) fn mask_formula_runs(
    mut runs: Vec<TextRun>,
    spans: &[crate::inline_math::FormulaSpan],
) -> Vec<TextRun> {
    let mut at = 0;
    for run in &mut runs {
        if spans
            .iter()
            .any(|s| s.range.start == at && s.range.end == at + run.len)
        {
            run.color = clear();
            run.background_color = None;
            run.underline = None;
            run.strikethrough = None;
        }
        at += run.len;
    }
    runs
}

pub(crate) fn apply_formula_layout(
    mut lines: Vec<WrappedLine>,
    spans: &[crate::inline_math::FormulaSpan],
    width: Option<Pixels>,
) -> Vec<WrappedLine> {
    if let Some(line) = lines.first_mut()
        && !spans.is_empty()
    {
        let objects: Vec<_> = spans
            .iter()
            .map(|s| {
                (
                    s.range.clone(),
                    px(s.formula.width * s.scale + 4.0),
                    px(s.formula.baseline * s.scale + 1.0),
                    px((s.formula.height - s.formula.baseline) * s.scale + 1.0),
                )
            })
            .collect();
        *line = line.clone().with_inline_objects(&objects, width);
    }
    lines
}

pub(crate) fn paint_formulas(
    line: &WrappedLine,
    spans: &[crate::inline_math::FormulaSpan],
    origin: Point<Pixels>,
    lh: Pixels,
    window: &mut Window,
) {
    let baseline = (lh - line.ascent() - line.descent()) / 2.0 + line.ascent();
    for span in spans {
        let Some(pos) = line.position_for_index(span.range.start, lh) else {
            continue;
        };
        let formula = &span.formula;
        let bounds = Bounds::new(
            point(
                origin.x + pos.x + px(2.0),
                origin.y + pos.y + baseline - px(formula.baseline * span.scale),
            ),
            size(
                px(formula.width * span.scale),
                px(formula.height * span.scale),
            ),
        );
        window
            .paint_image(
                bounds,
                Corners::all(px(0.0)),
                formula.image.clone(),
                0,
                false,
            )
            .ok();
    }
}

pub(crate) fn highlight_hash(plan: &LinePlan, ctx: &PaintCtx) -> u64 {
    let Some(highlights) = ctx.syntax.get(&plan.src.start) else {
        return 0;
    };
    if highlights.iter().map(|h| h.len).sum::<usize>() != plan.text.len() {
        return 0;
    }
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    highlights.hash(&mut hash);
    hash.finish()
}
