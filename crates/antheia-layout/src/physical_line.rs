//! 单条物理行的排版计划：行首标记解析、gap 合并、围栏识别。

use super::*;

/// 排一条**物理行**。`raw` 是完整的物理行（含 `> `、`- `、`# ` 这些标记）。
///
/// `mode` 决定**块首**标记（`#`、`>`、` ``` `）露不露，已经由
/// [`UnitPlan::line_mode`] 按行算过；`caret` 决定**行内**标记
/// （`**`、反引号）露不露 —— 只有光标真正进入那个片段时才露。
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan_physical_line(
    src: &str,
    leaf: &Leaf,
    line: Range<usize>,
    raw: &str,
    p: &LayoutParams,
    mode: MarkerMode,
    caret: Option<usize>,
) -> LinePlan {
    // 源码视图：整行原样返回。
    //
    // 之前只把 marker 的可见性切到 `All`，块级样式（标题字号、加粗、
    // 引用底色、缩进圆点）全都还留着 —— 用户看到的是「带着 `#` 的
    // 渲染结果」，自然会问「源码视图为什么看起来一样」。源码视图就是
    // 文件本身：一行一个物理行，等宽、同一字号、同一颜色。
    if mode == MarkerMode::All {
        return source_plan(src, line, p, leaf.top_index);
    }
    let block = leaf.block;
    let metrics = p.metrics_for(&block.kind);
    let base = span_kind_of(&block.kind);
    let mut b = Builder {
        mode,
        out: String::new(),
        runs: Vec::new(),
        gaps: Vec::new(),
        cursor: line.start,
        caret,
        // 光标行 = 块首标记被允许露出来的那一行（[`UnitPlan::line_mode`]
        // 已经把非光标行压成 `Hidden`）。`All` 是源码视图，另外处理。
        caret_on_this_line: mode.show(),
    };
    let indent_px = leaf.ctx.indent_px(p);
    let mut indents = Vec::new();
    // 任务列表项的勾选态。与 `indents` 分开存：光标行是源码态，
    // `indents` 为空，但「已勾选」这件事仍然要知道（用来压暗文字）。
    let mut task_checked: Option<bool> = None;
    let mut decorations = Vec::new();
    if leaf.ctx.quote_depth > 0 {
        decorations.push(if let Some((kind, _)) = leaf.ctx.callout {
            Decoration::CalloutBackground(kind)
        } else {
            Decoration::QuoteBackground
        });
    }

    if let Some((kind, start)) = leaf.ctx.callout
        && line.start <= start
        && start <= line.end
        && mode == MarkerMode::Hidden
    {
        b.gap(line.clone());
        decorations.push(Decoration::CalloutTitle(kind));
        return LinePlan {
            task_checked: None,
            src: line,
            text: String::new(),
            runs: Vec::new(),
            gaps: b.gaps,
            metrics,
            indents: Vec::new(),
            decorations,
            cells: Vec::new(),
            table: None,
            indent_px,
            content_width: (p.content_width - indent_px).max(120.0),
            block_index: leaf.top_index,
        };
    }

    match &block.kind {
        k if is_literal(k) => {
            let (fence, fence_len) = match &block.kind {
                BlockKind::CodeBlock {
                    fence, fence_len, ..
                } => (*fence, *fence_len),
                BlockKind::Mermaid => {
                    if is_fence_line(raw, '~', 3) {
                        ('~', 3)
                    } else {
                        ('`', 3)
                    }
                }
                // 数学块的「围栏」是 `$$`，同样不该显示
                BlockKind::MathBlock => ('$', 2),
                _ => ('\0', 0),
            };
            // 围栏行只有块被激活时才显示
            let is_fence = fence_len > 0 && is_fence_line(raw, fence, fence_len);
            let visible_fence = mode.show();
            if is_fence && !visible_fence {
                b.gap(line.clone());
                if line.start <= block.src.start
                    && let BlockKind::CodeBlock {
                        lang: Some(lang), ..
                    } = &block.kind
                {
                    decorations.push(Decoration::CodeLanguage(lang.clone()));
                }
            } else if matches!(block.kind, BlockKind::MathBlock) {
                if mode.show() {
                    // **激活态 = 源码态**（用户报「点进公式后没有任何代码」）：
                    // 媒体层此时不画公式图（`is_displayed` 对激活块返回
                    // false），源码行就是块的**全部可见内容** —— 每个物理行
                    // （`$$` 围栏、公式、空行）都按原样显示。早先激活时
                    // fence 行与非承载行都被 gap，承载行又是一个整块
                    // math run，结果整块只剩一个空容器。
                    b.push(raw, SpanKind::Marker, InlineStyle::NONE);
                } else {
                    // 数学块（非激活）：**整块内容只放在一个内容行上**，其余
                    // 内容行留空。
                    //
                    // 踩过的坑：早先和代码块一样 `push(raw, Marker, NONE)`，
                    // 而 app 层找公式的判据是「run 带 `style.math`」
                    //（`inline_math::ranges`），整块公式被当成等宽文字画
                    // 出来 —— 用户看到的是 LaTeX 源码而不是公式。
                    //
                    // 为什么「整块只放一行」而不是「每行各自标 math」：
                    // 一块三行公式若每行各自渲染，会变成三个独立公式图
                    // （`\frac` 的分子分母被切两段）—— 比不渲染更糟。
                    // 公式必须**整块**交给 ratex，所以整个 `literal` 塞进
                    // 一个 run，其余行是零高度空行。
                    //
                    // 哪一行承载：**第一个内容行**（源码落在 `literal` 范围
                    // 内的那一行）。`literal` 从 `block.src.start + 2`
                    // （跳过 `$$`）开始，若以换行开头，真正内容从下一字节起；
                    // 这行的起点 = 「literal 里第一个非换行字符」所在行。
                    let lit_start = block.src.start + 2;
                    let first_content = lit_start
                        + block.literal.len().saturating_sub(
                            block.literal.trim_start_matches('\n').len(),
                        );
                    if line.start >= block.src.start
                        && line.end <= block.src.end
                        && line.start <= first_content
                        && first_content <= line.end
                    {
                        // 承载行：整块公式进这一个 run
                        b.push(&block.literal, SpanKind::Marker, InlineStyle::math());
                    } else {
                        b.gap(line.clone());
                    }
                }
            } else {
                b.push(raw, SpanKind::Marker, InlineStyle::NONE);
            }
            decorations.push(match block.kind {
                BlockKind::MathBlock => Decoration::MathBackground,
                _ => Decoration::BlockBackground { radius: p.radius },
            });
        }
        BlockKind::ThematicBreak => {
            if mode.show() {
                b.push(raw, SpanKind::Marker, InlineStyle::NONE);
            } else {
                b.gap(line.clone());
            }
            decorations.push(Decoration::HorizontalRule);
        }
        _ => {
            // ── 1. 行首标记：一律从**源码**识别 ───────────
            // 缩进层级来自块结构（ctx），标记本身看源码。两者分开，
            // 才能同时处理 `> - x`、多行列表项的续行、嵌套标题。
            let bytes = raw.as_bytes();
            let mut i = 0usize;
            while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
                i += 1;
            }
            loop {
                let Some((n, mark)) =
                    parse_lead_marker(&raw[i..], leaf.ctx.footnote, block)
                else {
                    break;
                };
                if n == 0 {
                    break;
                }
                // **标题只剥一层。** 剥掉 `## ` 之后剩下的 `7.` 是标题
                // 正文，不是列表项。
                //
                // 不停的话第二圈会把 `7. ` 再当一次有序列表标记：
                //   源码 `## 7. abc`（9 字节）
                //   → 显示 `## 7. 7. abc`（12 字节）
                // 那 3 个字节是 `IndentMark::Ordered` 额外**插入**的编号，
                // 源码里没有对应位置。于是 `text.len()` 比 `src.len()` 大，
                // 而 `text_index` 只能删不能插 —— 行尾 3 个字符映射不出来，
                // 选中时永远选不上（用户报的「`## 7.` 这种结构最后一个字
                // 选不中」）。
                let heading = matches!(mark, IndentMark::HeadingMark(_));
                // 勾选态要从标记里**抄出来**，不能等读 `indents` ——
                // 光标行是源码态，`indents` 是空的（见 `LinePlan::task_checked`）。
                if let IndentMark::Checkbox { checked } = mark {
                    task_checked = Some(checked);
                }
                // **标记文字与装饰圆点二选一，不能同时出现。**
                //
                // `lead_marker` 会把标记当文字推进 text（`mode.show()`），
                // 而 `indents.push` 又会另外画一个 `•` / `1.`。两个都在，
                // 屏幕上就是「一个圆点 + 一段被挤出左边界的 `- `」——
                // 用户看到的正是「光标在 `-` 前面时，`-` 消失了、变成
                // 一个点」。文字比 `text_left` 更靠左，于是被裁掉，
                // 只剩圆点可见。
                //
                // 所以：标记露出来的时候，装饰就不画。
                if !mode.show() {
                    indents.push(mark);
                }
                b.lead_marker(src, line.start + i, line.start + i + n, mode);
                i += n;
                if heading {
                    break;
                }
            }
            // 行首空白是缩进，不显示
            b.cursor = line.start + i;

            // ── 2. 行内内容 ──────────────────────────────
            for sp in block
                .inlines
                .iter()
                .filter(|s| overlaps(s.src.clone(), line.clone()))
            {
                b.push_span(src, sp, &line, base);
            }
            b.push_tail(src, &line, base);
        }
    }

    // 表格行按单元格排版，不走「一整行文字」那条路。
    if let BlockKind::Table { align, .. } = &block.kind
        && let Some(plan) =
            plan_table_line(
                src, leaf, &line, raw, align, p, mode, metrics, indent_px, caret,
            )
    {
        return plan;
    }

    let text_len = b.out.len();
    let runs = b.finish_runs(text_len);
    let gaps = merge_adjacent(b.gaps);
    let text = b.out;

    LinePlan {
        task_checked,
        src: line,
        text,
        runs,
        gaps,
        metrics,
        indents,
        decorations,
        cells: Vec::new(),
        table: None,
        indent_px,
        content_width: (p.content_width - indent_px).max(120.0),
        block_index: leaf.top_index,
    }
}

/// 这一行是不是围栏行。
///
/// **不能要求整行都是围栏字符**：开启行 ` ```rust ` 后面跟着语言名。
/// 只看行首的围栏串是否够长。这也符合 CommonMark —— 够长的围栏串就能闭合。
pub(crate) fn is_fence_line(raw: &str, fence: char, fence_len: usize) -> bool {
    let t = raw.trim_start();
    t.chars().take_while(|c| *c == fence).count() >= fence_len
}

/// 解析一个行首标记。返回 `(消耗字节数, 绘制用的标记)`。
///
/// 只认 CommonMark 认可的写法，避免把 `*强调*`、`1+1`、`a-b` 误判成列表。
pub(crate) fn parse_lead_marker(s: &str, in_footnote: bool, block: &Block) -> Option<(usize, IndentMark)> {
    let b = s.as_bytes();
    if b.is_empty() {
        return None;
    }
    // 脚注定义的 `[^id]: `。
    //
    // 它在屏幕上应该只剩 id（渲染层另外画一个上标数字），否则用户看到
    // 的是「正文里突然冒出 `[^1]: 这是脚注内容。」这种源码味很重的一行。
    // 和列表 marker 一样：不活跃时藏，光标行露。
    //
    // 脚注定义的正文收在父块的 `children` 里（markdown crate 的 `close`
    // 把 Footnote 当容器）。子块自己是 Paragraph，所以判据走调用方传入的
    // 「祖先链上有脚注定义」这个上下文标志，而不是子块自己的 kind。
    if b[0] == b'[' && b.get(1) == Some(&b'^') {
        // 只在脚注定义的**子孙行**上生效：正文里的 `[^x]` 不是块首标记，
        // 让别处的文本被吃掉就是数据损坏。
        if !in_footnote {
            return None;
        }
        let close = s.find(']')?;
        if s.as_bytes().get(close + 1) != Some(&b':') {
            return None;
        }
        let after = &s[close + 2..];
        let sp = after.len() - after.trim_start_matches([' ', '\t']).len();
        return Some((close + 2 + sp, IndentMark::FootnoteMark));
    }
    // 引用：`>` 后可跟空格
    if b[0] == b'>' {
        let after = &s[1..];
        let sp = after.len() - after.trim_start_matches([' ', '\t']).len();
        return Some((1 + sp, IndentMark::QuoteBar));
    }
    // 标题井号：1~6 个，后跟空格或行尾
    if b[0] == b'#' {
        let hashes = s.chars().take_while(|c| *c == '#').count();
        let level = match block.kind {
            BlockKind::Heading { level } => level as usize,
            _ => hashes,
        };
        if !(1..=6).contains(&hashes) || hashes != level {
            return None;
        }
        let after = &s[hashes..];
        if after.is_empty() {
            return Some((hashes, IndentMark::HeadingMark(level as u8)));
        }
        if !after.starts_with([' ', '\t']) {
            return None; // `#标题` 不是标题
        }
        let sp = after.len() - after.trim_start_matches([' ', '\t']).len();
        return Some((hashes + sp, IndentMark::HeadingMark(level as u8)));
    }
    // 列表：无序 `-` `*` `+`，有序 `数字.` `数字)`
    let unordered = matches!(b[0], b'-' | b'*' | b'+');
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    let ordered = digits > 0 && digits <= 9 && matches!(b.get(digits), Some(b'.' | b')'));
    if !unordered && !ordered {
        return None;
    }
    let mut i = if unordered { 1 } else { digits + 1 };
    let after_sign = &s[i..];
    let sp = after_sign.len() - after_sign.trim_start_matches([' ', '\t']).len();
    if sp == 0 && !after_sign.is_empty() {
        return None; // `-项目` 不是列表项
    }
    i += sp;
    // 任务框 `[ ]` / `[x]`
    let tail = &s[i..];
    if tail.as_bytes().first() == Some(&b'[') && tail.len() >= 3 && tail.as_bytes()[2] == b']' {
        let checked = match tail.as_bytes()[1] {
            b'x' | b'X' => Some(true),
            b' ' => Some(false),
            _ => None,
        };
        if let Some(checked) = checked {
            let rest = &tail[3..];
            let sp2 = rest.len() - rest.trim_start_matches([' ', '\t']).len();
            return Some((i + 3 + sp2, IndentMark::Checkbox { checked }));
        }
    }
    if ordered {
        Some((
            i,
            IndentMark::Ordered {
                text: format!("{}.", &s[..digits]),
            },
        ))
    } else {
        Some((i, IndentMark::Bullet))
    }
}

pub(crate) fn overlaps(a: Range<usize>, b: Range<usize>) -> bool {
    a.start < b.end.max(b.start + 1) && b.start <= a.end
}

/// 合并相邻的 gap。连续的标记之间不该留碎片，
/// 否则方向键会在零宽区间里反复横跳。
pub(crate) fn merge_adjacent(gaps: Vec<Gap>) -> Vec<Gap> {
    let mut out: Vec<Gap> = Vec::with_capacity(gaps.len());
    for g in gaps {
        match out.last_mut() {
            Some(last) if last.src.end == g.src.start && last.at == g.at => {
                last.src.end = g.src.end
            }
            _ => out.push(g),
        }
    }
    out
}
