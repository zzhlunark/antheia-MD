//! 整篇排版入口：层级上下文、未认领行 / 源码视图计划，以及排版单元 `UnitPlan`。

use super::*;

/// 祖先上下文。只用于算缩进。
///
/// **关键设计**：缩进来自「块结构」，而行首标记的识别来自「源码文本」。
/// 两者必须分开 —— `> - 项目` 的块结构是 Quote→ListItem→Paragraph，
/// 光看当前块（Paragraph）既不知道有 `>` 也不知道有 `- `。
/// 之前把标记识别绑在 `block.kind` 上，结果 `> ` 没被吃掉。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Ctx {
    pub(crate) quote_depth: u8,
    pub(crate) list_depth: u8,
    pub(crate) callout: Option<(CalloutKind, usize)>,
    /// 祖先链上有脚注定义块。
    ///
    /// 脚注定义的正文是被它**收在 children 里**的子 Paragraph，子块自己
    /// 的 `kind` 是 `Paragraph`。行首那个 `[^1]: ` 属于父，所以子块必须
    /// 从上下文里知道「我爸是脚注」—— 否则它会以为那是正文的花括号，
    /// 原样显示出来。
    pub(crate) footnote: bool,
}

impl Ctx {
    pub(crate) fn enter(&self, block: &Block) -> Ctx {
        let mut c = *self;
        if let Some(kind) = block.callout {
            c.callout = Some((kind, block.src.start));
        }
        match &block.kind {
            BlockKind::Quote => c.quote_depth = c.quote_depth.saturating_add(1),
            BlockKind::ListItem { depth, .. } => {
                c.list_depth = (*depth as u8).saturating_add(1);
            }
            // 进入脚注定义就置位，出来时 `*self` 是父级副本，自动恢复
            BlockKind::Footnote { .. } => c.footnote = true,
            _ => {}
        }
        c
    }

    pub(crate) fn indent_px(&self, p: &LayoutParams) -> f32 {
        self.quote_depth as f32 * p.quote_indent + self.list_depth as f32 * p.list_indent
    }
}

/// 为整篇文档生成排版计划。
///
/// **按物理行排，而不是按块的 `src` 区间排。** 这是被逼出来的：
/// pulldown-cmark 会把 `> `、`- `、`# ` 从子块的区间里剥掉（`> - 项目`
/// 里 Paragraph 的区间从「`- ` 后面」开始）。于是子块根本看不见那些标记，
/// 行首标记也就无从识别。
/// 而编辑器的心智模型本来就是「一行一行」—— 光标活在物理行里。
/// 所以这里以物理行为单位，`raw` 永远是**完整的物理行**，
/// 行内 span 再按块过滤。
///
/// `active_block` 是「光标所在块的顶层下标」。它被激活时 marker 变为可见
/// —— 这正是 Typora「点哪显哪」的来源。
/// 排整篇文档。
///
/// `show_all_markers` 为真时**所有**标记都显示（源码视图）；
/// 为假时只有光标所在的那个块显示标记（Typora 的编辑视图）。
///
/// 以前这个开关根本不存在 —— marker 的可见性只看光标位置，
/// 于是切到「源码」视图只会改标题栏的标签，标记照样隐藏。
pub fn layout_document(
    src: &str,
    doc: &Doc,
    params: &LayoutParams,
    active_block: Option<usize>,
    show_all_markers: bool,
) -> Layout {
    // 旧入口：不知道光标行，行为与从前一致（按块判断）
    layout_document_with_caret(src, doc, params, active_block, show_all_markers, None)
}

/// 与 [`layout_document`] 相同，但额外知道**光标所在行**。
///
/// 多行的块（引用 / 代码块 / 表格 / 软换行段落）只有光标那一行露标记 ——
/// 见 [`CaretLine`]。不知道光标行时退回旧的按块行为。
pub fn layout_document_with_caret(
    src: &str,
    doc: &Doc,
    params: &LayoutParams,
    active_block: Option<usize>,
    show_all_markers: bool,
    caret_line: Option<CaretLine>,
) -> Layout {
    let plan =
        UnitPlan::build_with_caret(src, doc, params, active_block, show_all_markers, caret_line);
    let mut lines: Vec<LinePlan> = Vec::with_capacity(plan.phys.len());
    let mut units: Vec<UnitSpan> = Vec::with_capacity(plan.drafts.len());
    for d in &plan.drafts {
        let line_start = lines.len();
        plan.plan_into(d, &mut lines);
        units.push(UnitSpan {
            id: d.id,
            content_id: d.content_id,
            src_start: d.src_start,
            byte_len: d.byte_len,
            line_start,
            line_count: lines.len() - line_start,
            owner: d.owner,
            mode: d.mode,
        });
    }
    Layout {
        lines,
        units,
        src_len: src.len(),
        block_count: plan.block_count,
        params_id: plan.pid,
    }
}

/// 没被任何块认领的物理行（例如段落之间、文档尾部多出来的空行）：
/// 仍然要产出一条空计划，否则那里的光标无处安放。
pub(crate) fn unclaimed_plan(params: &LayoutParams, src: Range<usize>, raw: Option<&str>) -> LinePlan {
    let (text, runs) = match raw {
        Some(raw) => (raw.to_string(), plain_runs(raw)),
        None => (String::new(), Vec::new()),
    };
    LinePlan {
        task_checked: None,
        src,
        text,
        runs,
        gaps: Vec::new(),
        metrics: if raw.is_some() {
            source_metrics(params)
        } else {
            params.metrics_for(&BlockKind::Blank)
        },
        indents: Vec::new(),
        decorations: Vec::new(),
        cells: Vec::new(),
        table: None,
        indent_px: 0.0,
        content_width: params.content_width,
        block_index: usize::MAX,
    }
}

/// 源码视图（`show_all_markers`）的行度量：等宽、统一字号。
///
/// 编辑视图里每种块有自己的字号（标题 1.9em、代码 0.875em…），那是
/// 渲染结果的一部分。源码视图要的是「文件本身长什么样」，所有行都用
/// 同一套度量，行高才稳定，长文件滚起来也不会忽高忽低。
pub(crate) fn source_metrics(p: &LayoutParams) -> LineMetrics {
    // 0.82 × 正文字号 + 1.5 倍行高：默认 16px 正文 ≈ 13px / 19.5px，
    // 与分栏左栏的 13px / 20px 同一档。
    LineMetrics::new(p.body_size * 0.82, 1.5, p.ascent_ratio, p.descent_ratio)
}

pub(crate) fn plain_runs(text: &str) -> Vec<RunSpec> {
    if text.is_empty() {
        Vec::new()
    } else {
        vec![RunSpec {
            len: text.len(),
            kind: SpanKind::Plain,
            style: antheia_markdown::InlineStyle::NONE,
        }]
    }
}

/// 源码视图的一行：**原样**输出物理行，不做 marker 剔除、不画缩进/底色。
pub(crate) fn source_plan(
    src: &str,
    line: Range<usize>,
    p: &LayoutParams,
    block_index: usize,
) -> LinePlan {
    let text = src.get(line.clone()).unwrap_or("").to_string();
    let runs = plain_runs(&text);
    LinePlan {
        task_checked: None,
        src: line,
        text,
        runs,
        gaps: Vec::new(),
        metrics: source_metrics(p),
        indents: Vec::new(),
        decorations: Vec::new(),
        cells: Vec::new(),
        table: None,
        indent_px: 0.0,
        content_width: p.content_width,
        block_index,
    }
}

/// 一个待排版的单元（还没算出 `lines`）。
pub(crate) struct UnitDraft {
    pub(crate) id: BlockId,
    pub(crate) content_id: BlockId,
    pub(crate) src_start: usize,
    pub(crate) byte_len: usize,
    pub(crate) owner: usize,
    pub(crate) mode: MarkerMode,
    /// 全局物理行下标区间 `line_lo..line_hi`
    line_lo: usize,
    line_hi: usize,
}

impl UnitDraft {
    pub(crate) fn line_count(&self) -> usize {
        self.line_hi - self.line_lo
    }
}

/// 一次排版的中间产物：物理行表 + 叶子 + 每行的归属 + 单元划分。
///
/// 全量与增量两条路都先算出这个，再各自组装 —— 保证「哪些行可见」
/// 「哪一行归哪个叶子」这类判断**只有一份实现**，两条路不可能算出不同的结果。
pub(crate) struct UnitPlan<'a> {
    pub(crate) src: &'a str,
    pub(crate) params: &'a LayoutParams,
    /// 这次排版的参数指纹与顶层块数。两条增量快路径的安全网要用。
    pub(crate) pid: (u64, u64),
    pub(crate) block_count: usize,
    pub(crate) phys: Vec<(Range<usize>, &'a str)>,
    leaves: Vec<Leaf<'a>>,
    /// 每条物理行归属的叶子下标；`None` = 没有任何块认领它。
    best: Vec<Option<usize>>,
    pub(crate) drafts: Vec<UnitDraft>,
    /// 光标所在行。`None` = 不知道（测试 / 阅读模式），此时 marker
    /// 可见性退回**按块**判断，与旧行为逐字节一致。
    caret_line: Option<CaretLine>,
}

impl<'a> UnitPlan<'a> {
    /// 建一份排版中间产物。
    ///
    /// `caret_line` 是**光标所在行**；`None` 表示不知道（阅读模式、
    /// 不知道光标位置的调用方），此时 marker 可见性退回**按块**判断。
    pub(crate) fn build_with_caret(
        src: &'a str,
        doc: &'a Doc,
        params: &'a LayoutParams,
        active_block: Option<usize>,
        show_all_markers: bool,
        caret_line: Option<CaretLine>,
    ) -> Self {
        let pid = params_id(params);
        let mut leaves: Vec<Leaf> = Vec::new();
        for (bi, block) in doc.blocks.iter().enumerate() {
            collect_leaves(block, bi, &Ctx::default(), &mut leaves);
        }
        let phys = all_source_lines(src);

        // ── 把「哪一行归哪个叶子」一次算完 ────────────────────
        //
        // 原来是每条物理行都 `leaves.iter().filter(covers)` 全扫一遍，
        // 也就是 O(物理行数 × 叶子数)。20000 行的文档约 1 万个叶子，
        // 那是 2×10⁸ 次区间判断 —— 实测这一段就要 330ms，而且是超线性的
        // （2000 行 2.2ms → 20000 行 330ms，约 n^1.8）。
        // 用户感知就是「打开大文档卡一下」。
        //
        // 改成：**每个叶子只去看自己真正覆盖的那几条物理行**。
        // `Σ(叶子跨度)` 对正常文档是 O(行数 × 嵌套深度)，而嵌套深度是小常数。
        //
        // 一个物理行可能同时被多个叶子块认领：外层列表项的 `src` 会横跨它
        // 下面所有嵌套内容（`- 外层\n  - 内层` 里外层是 0..20，内层是 11..20，
        // 两条物理行都被外层覆盖）。`assign_leaves_to_lines` 挑**最具体**的那个，
        // 否则内层永远拿不到自己的缩进。
        let best = assign_leaves_to_lines(&leaves, &phys);

        // ── 把物理行切成「排版单元」 ──────────────────────────
        //
        // 连续、且归属同一个顶层块的行合成一个单元。**不重新切行**：
        // 单元就是这些已经切好的物理行本身，所以块边界与行边界不一致时
        // （代码块 `src` 不含尾换行、紧随其后的 `Blank` 起点落在行中间）
        // 也不会多算出行。
        let mut drafts: Vec<UnitDraft> = Vec::new();
        let mut i = 0usize;
        while i < phys.len() {
            let owner = best[i].map(|k| leaves[k].top_index);
            let mut j = i + 1;
            while j < phys.len() && best[j].map(|k| leaves[k].top_index) == owner {
                j += 1;
            }
            let mode = unit_mode(owner.unwrap_or(usize::MAX), active_block, show_all_markers);
            let start = phys[i].0.start;
            let end = phys[j - 1].0.end;
            let text = src.get(start..end).unwrap_or("");
            let block = owner.map(|bi| &doc.blocks[bi]);
            // 光标在本单元的第几行（不在则 None）—— 要进 id，见 `unit_id`。
            //
            // **不属于任何块的合成空行单元不加这个分量**：空行既没有
            // 标记要隐藏，也不会被 `relayout_active_blocks` 盯上
            // （那条路只遍历「有 owner 的块」）。给它加分量会让
            // 增量与全量算出不同的 id —— 属性测试立刻会炸。
            let caret_in_unit = match (owner, caret_line) {
                // 只有光标**真的落在本单元里**才算。值取「光标压在第几个
                // 行内片段上」—— 既不随打字漂移，又能在跨片段时变化。
                // 见 `unit_id` 里那段关于两个极端的说明。
                (Some(_), Some(cl)) => {
                    let inl: &[antheia_markdown::InlineSpan] =
                        block.map(|b| b.inlines.as_slice()).unwrap_or(&[]);
                    (i..j)
                        .find(|&k| cl.is_line(&phys[k].0))
                        .map(|k| (k - i, inline_segment_index(src, inl, cl.caret)))
                }
                _ => None,
            };
            drafts.push(UnitDraft {
                id: unit_id(block, text, mode, pid, caret_in_unit),
                content_id: unit_content_id(block, text, pid),
                src_start: start,
                byte_len: end - start,
                owner: owner.unwrap_or(usize::MAX),
                mode,
                line_lo: i,
                line_hi: j,
            });
            i = j;
        }

        Self {
            src,
            params,
            pid,
            block_count: doc.blocks.len(),
            phys,
            leaves,
            best,
            drafts,
            caret_line,
        }
    }

    /// 排一个单元，直接写进 `out`。
    /// **不要返回 `Vec`**：一个单元常常只有一两行，而 20000 行的文档有
    /// 一万多个单元 —— 每个单元一次临时 `Vec` 就是一万多次堆分配，
    /// 实测让全量排版白白慢了 1.8ms。
    pub(crate) fn plan_into(&self, d: &UnitDraft, out: &mut Vec<LinePlan>) {
        for li in d.line_lo..d.line_hi {
            let (pr, raw) = &self.phys[li];
            match self.best[li] {
                Some(k) => out.push(plan_physical_line(
                    self.src,
                    &self.leaves[k],
                    pr.clone(),
                    raw,
                    self.params,
                    self.line_mode(li, d.mode),
                    self.caret_line.map(|c| c.caret),
                )),
                None => out.push(unclaimed_plan(
                    self.params,
                    pr.clone(),
                    (d.mode == MarkerMode::All).then_some(*raw),
                )),
            }
        }
    }

    /// 这一条物理行该用哪个 marker 模式。
    ///
    /// 单元的 `mode` 是**按块**算的，而一个多行块（引用 / 代码块 / 表格 /
    /// 软换行段落）是**一个**单元。直接用块级的 mode，整块就会一起亮 ——
    /// 光标在引用的第一行，`>` 在每一行上都冒出来。
    ///
    /// Obsidian 与 Typora 都只亮**光标那一行**，所以这里再往下分一层：
    /// 有 caret 信息时，只有真正包含光标的那一行用单元的 mode，
    /// 其余行一律 `Hidden`。
    ///
    /// **放在「行」这一层而不是去切分单元**，是因为单元还承担着别的职责 ——
    /// `TableCacheKey` 用 `unit.id`、增量复用按单元下标配对。切单元会让
    /// 一张表格的每一行拿到不同的 id，列宽缓存全部失效，表格列宽塌掉。
    /// （第一版就是这么写的，`table_smoke` 立刻抓出来了。）
    #[inline]
    fn line_mode(&self, li: usize, unit_mode: MarkerMode) -> MarkerMode {
        // 源码视图（全显示）不细分
        if unit_mode == MarkerMode::All {
            return MarkerMode::All;
        }
        let Some(cl) = self.caret_line else {
            return unit_mode;
        };
        if cl.is_line(&self.phys[li].0) {
            // 光标行无条件露标记，理由见 [`caret_line_mode`]。
            caret_line_mode()
        } else if unit_mode == MarkerMode::Visible
            && self.best[li].is_some_and(|k| {
                matches!(
                    self.leaves[k].block.kind,
                    BlockKind::MathBlock | BlockKind::Mermaid
                )
            })
        {
            // **激活的媒体块（数学 / mermaid）整块可见**：激活时媒体层
            // 不画图（`media::is_displayed`），源码行是块的唯一内容 ——
            // 非光标行被压成 Hidden 的话整块就只剩一个空容器
            // （用户报「点进公式后没有任何代码」）。普通激活块的非
            // 光标行保持 Hidden（标记只露光标行）。
            MarkerMode::Visible
        } else {
            MarkerMode::Hidden
        }
    }

    /// 把单元排进一个**已存在的切片**：原地覆盖，不分配、不搬动。
    ///
    /// 原地更新路径用它。`out.len()` 必须等于单元的行数（调用方已校验）。
    pub(crate) fn plan_slice(&self, d: &UnitDraft, out: &mut [LinePlan]) {
        debug_assert_eq!(out.len(), d.line_count());
        for (offset, li) in (d.line_lo..d.line_hi).enumerate() {
            let (pr, raw) = &self.phys[li];
            out[offset] = match self.best[li] {
                Some(k) => plan_physical_line(
                    self.src,
                    &self.leaves[k],
                    pr.clone(),
                    raw,
                    self.params,
                    self.line_mode(li, d.mode),
                    self.caret_line.map(|c| c.caret),
                ),
                None => unclaimed_plan(
                    self.params,
                    pr.clone(),
                    (d.mode == MarkerMode::All).then_some(*raw),
                ),
            };
        }
    }
}
