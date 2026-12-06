//! `TextRun` 构建：字体、颜色、装饰与 emoji 短码替换后的 run 重排。

use super::*;

/// 把排版计划翻成 gpui 的 `TextRun`。
pub(crate) fn build_runs(plan: &LinePlan, ctx: &PaintCtx) -> Vec<TextRun> {
    // 源码视图：整行等宽、单色。排版层已经给出原样物理行，这里不能再
    // 按 SpanKind 换字体/颜色 —— 那会把源码又画成「带标记的渲染结果」。
    if ctx.view_mode == ViewMode::Source {
        if plan.text.is_empty() {
            return Vec::new();
        }
        return vec![TextRun {
            len: plan.text.len(),
            font: ctx.fonts.mono.clone(),
            color: hsla(ctx.theme.text),
            background_color: None,
            underline: None,
            strikethrough: None,
        }];
    }
    // 已勾选的任务项：整行文字压暗。
    //
    // 勾掉一件事之后，视线应该落到**还没做**的那些上。压暗比加删除线好：
    // 删除线会和用户自己写的 `~~删除线~~` 撞在一起，分不清哪个是「做完
    // 了」哪个是「划掉了」。
    //
    // 只压暗到 `text_muted`，不是彻底变灰到看不见 —— 已完成的条目该退到
    // 背景里，但还得读得出来（回看「这件事我做没做」比什么都重要）。
    //
    // ## 读 `task_checked` 而不是 `indents`
    //
    // `indents` 只在**标记隐藏**时才生成 —— 光标所在行是源码态（露出
    // `- [x] `），`indents` 是空的。早先这里读 `indents`，于是出现
    // 「用鼠标点勾选框，点完光标还在那一行，文字不变灰」：点完光标落在
    // 那一行，`indents` 空了，灰也跟着没了。
    //
    // `task_checked` 与显示模式无关，光标行照样有值。
    //
    // 只认同行的勾选态：多层嵌套列表里外层的已完成不影响内层，否则
    // 一个 `- [x] parent` 会把整棵子树都压暗。
    let done = plan.task_checked == Some(true);
    let color_for = |kind: SpanKind| {
        if done {
            hsla(ctx.theme.text_muted)
        } else {
            color_for(kind, &ctx.theme)
        }
    };
    if ctx.scroll_trace && plan.runs.iter().any(|r| r.style.math) {
        crate::session::append_debug_log("MATHRUN syn-branch entered");
    }
    // **激活的数学块不走语法高亮**：它的源码（LaTeX）此时是块的
    // 全部可见内容（媒体层不画公式图），语法分支的配色在这里反而
    // 看不清 —— 按普通文字（text 色）清晰显示。
    let is_active_math = plan.runs.iter().any(|r| r.style.math)
        && ctx.active == Some(plan.block_index);
    if !is_active_math
        && let Some(highlights) = ctx.syntax.get(&plan.src.start)
        && highlights.iter().map(|h| h.len).sum::<usize>() == plan.text.len()
    {
        if ctx.scroll_trace && plan.runs.iter().any(|r| r.style.math) {
            crate::session::append_debug_log("MATHRUN syn-branch return");
        }
        return highlights
            .iter()
            .map(|h| {
                let style = InlineStyle {
                    code: true,
                    bold: h.bold,
                    italic: h.italic,
                    ..InlineStyle::NONE
                };
                TextRun {
                    len: h.len,
                    font: font_for(SpanKind::Literal, style, &ctx.fonts),
                    // 代码块里不会有任务项，但既然压暗是「整行」的语义，
                    // 这里跟着走一次，免得以后语法高亮扩到别的块上时漏掉
                    color: if done {
                        hsla(ctx.theme.text_muted)
                    } else {
                        gpui::rgb(
                            ((h.color[0] as u32) << 16)
                                | ((h.color[1] as u32) << 8)
                                | h.color[2] as u32,
                        )
                        .into()
                    },
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }
            })
            .collect();
    }
    let mut runs = Vec::with_capacity(plan.runs.len());
    for spec in &plan.runs {
        if spec.len == 0 {
            continue;
        }
        let font = font_for(spec.kind, spec.style, &ctx.fonts);
        // **二分实验**：激活的数学块源码强制红字 —— 有红字 = 在画（颜色
        // /遮挡问题）；无红字 = 没画（被 skip / shape 吞）。定位完删除。
        let color = if is_active_math && spec.style.math {
            gpui::rgb(0xFF2020).into()
        } else {
            color_for(spec.kind)
        };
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
    if ctx.scroll_trace && plan.runs.iter().any(|r| r.style.math) {
        let spans = formula_spans(&plan.text, &plan.runs, 0.0, 0.0, usize::MAX, ctx);
        crate::session::append_debug_log(&format!(
            "MATHRUN win text_len={} runs={} formulas_for_active={}",
            plan.text.len(),
            runs.len(),
            spans.len(),
        ));
    }
    runs
}

/// 短码替换：**先在短码边界切开 runs，再逐段替换。**
/// （`replace` 在半个 `:smile:` 上找不到完整短码）。run 的边界由
/// 排版器决定（样式变化处），短码的位置由用户决定，两者没有关系。
/// 切分只在含短码的行发生，普通行走原路径（`hits` 为空时直接返回）。
pub(crate) fn rescale_runs(
    runs: Vec<TextRun>,
    hits: &[(usize, usize, usize)],
    old: &str,
) -> Vec<TextRun> {
    if hits.is_empty() {
        return runs;
    }
    // 旧偏移 → 新偏移的一维表。
    //
    // 短码内部的所有位置都映射到「短码替换后的起点」，短码之后的
    // 位置按累计增减平移。run 的边界经这张表换算：
    // - 边界不在短码内 → 平移
    // - 边界落在短码内 → 映射到短码新起点，于是短码整体归**前一个**
    //   run 的尾巴，后一个 run 从短码之后开始
    //
    // 这样 run 条数不变、总长必然等于新字符串长度（表是单调不减的，
    // 且 old.len() 映射到 new.len()）。跨 run 的短码不会漏也不会重复。
    let mut map = vec![0usize; old.len() + 1];
    let mut produced = 0usize;
    let mut consumed = 0usize;
    let mut k = 0usize;
    while consumed < old.len() {
        if k < hits.len() && hits[k].0 == consumed {
            let (_, len, elen) = hits[k];
            // 短码在「新文本」里的起点 = 已经产生的字节数。
            // 走到这里时，短码之前的文字已经在 else 分支里逐一消耗过，
            // 所以 `produced` 正好等于短码前文字的**新**长度。
            let emoji_at = produced;
            for i in consumed..consumed + len {
                if i <= old.len() {
                    map[i] = emoji_at;
                }
            }
            produced += elen;
            consumed += len;
            k += 1;
            continue;
        }
        map[consumed] = produced;
        produced += 1;
        consumed += 1;
    }
    // 最后一个偏移单独收尾：`consumed == old.len()` 时**不能再自增**，
    // 否则 map[old.len()] 会比真实的新长度多 1（症状：总长超出一个字节，
    // gpui 多读一格）。
    map[old.len()] = produced;
    let last = map.len() - 1;
    let mut out = Vec::with_capacity(runs.len());
    let mut at = 0usize;
    for run in runs {
        let from = map[at.min(last)];
        let to = map[(at + run.len).min(last)];
        out.push(TextRun {
            len: to.saturating_sub(from),
            ..run
        });
        at += run.len;
    }
    out
}

pub(crate) fn font_for(kind: SpanKind, style: InlineStyle, fonts: &Fonts) -> gpui::Font {
    // 行内代码与 marker 永远等宽
    let base = match kind {
        SpanKind::InlineCode | SpanKind::Marker | SpanKind::Literal => &fonts.mono,
        _ if style.code => &fonts.mono,
        _ => &fonts.body,
    };
    if base.family == fonts.mono.family {
        return if style.bold {
            fonts.mono_bold.clone()
        } else {
            base.clone()
        };
    }
    match (style.bold, style.italic) {
        (true, true) => fonts.body_bold_italic.clone(),
        (true, false) => fonts.body_bold.clone(),
        (false, true) => fonts.body_italic.clone(),
        (false, false) => base.clone(),
    }
}

pub(crate) fn color_for(kind: SpanKind, theme: &Theme) -> Hsla {
    match kind {
        SpanKind::Plain => hsla(theme.text),
        SpanKind::Heading(_) => hsla(theme.heading),
        // marker 用等宽的灰色：一眼能看出「这是标记」
        SpanKind::Marker => hsla(theme.marker),
        SpanKind::Quote => hsla(theme.quote_text),
        SpanKind::InlineCode => hsla(theme.inline_code_fg),
        SpanKind::Literal => hsla(theme.code_fg),
        SpanKind::Html => hsla(theme.text_faint),
        // 脚注用强调色：它要在一段正文里被认出来「这里有个注」
        SpanKind::Footnote => hsla(theme.accent),
    }
}

pub(crate) type RunDecorations = (
    Option<Hsla>,
    Option<UnderlineStyle>,
    Option<StrikethroughStyle>,
);

pub(crate) fn decorations_for(spec: &antheia_layout::RunSpec, theme: &Theme) -> RunDecorations {
    // 高亮优先于行内代码底色：`==` 和 `` ` `` 同时套着时，更外层的
    // 那个（`==`）说了算，否则代码底色会盖住高亮，用户看不出来自己
    // 套的是哪个样式。
    // `==高亮==`：主题令牌 highlight（黄色标记笔，不透明实色）。
    // 早先用 accent @ 0.28 —— 用户报「没有渲染任何东西」：太淡，
    // 且语义不对（高亮是标记笔，不是主题强调色的淡影）。
    let bg = if spec.style.highlight {
        Some(hsla(theme.highlight))
    } else {
        match spec.kind {
            SpanKind::InlineCode => Some(hsla(theme.inline_code_bg)),
            _ => None,
        }
    };
    let strike = spec.style.strike.then(|| StrikethroughStyle {
        color: Some(hsla(theme.text)),
        thickness: px(2.0),
    });
    let underline = spec.style.link.then(|| UnderlineStyle {
        color: Some(hsla(theme.link)),
        thickness: px(1.0),
        wavy: false,
    });
    (bg, underline, strike)
}
