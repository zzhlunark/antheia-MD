//! 视觉行排版计划：**纯数据，不含任何 gpui 类型**。
//!
//! 这一层回答三个问题：
//! 1. 一条源码行去掉 Markdown 标记之后，**真正要显示的文字**是什么；
//! 2. 源码里每一段标记字节（gap）在排版后的坐标系里落在哪；
//! 3. 这行的字号、行高、缩进、装饰是什么。
//!
//! ## 为什么 marker 要「剔除」而不是「画成透明」
//!
//! 旧版（Slint）把 `#`、`**` 用透明色画出来。硬伤是：marker 的字体与字号
//! 必须与正文一致才不会错位，于是「加粗标题」立刻错位（marker 用非粗体、
//! 标题用粗体，字宽就变了）。旧项目 `docs/NEXT-PLAN.md` 的「硬伤 2」就是这个。
//!
//! 这里的做法是：**marker 根本不参与排版**，只在坐标系里记一条零宽 gap。
//! 于是
//! - 光标紧贴正文（Typora 手感）；
//! - 标题可以用任意字号字重，marker 宽度无关紧要；
//! - 左右方向键一次跳过整个 marker，而不是在零宽区间里挪半天。
//!
//! 代价是字节↔文本的映射要自己算，即 [`LinePlan::text_index`] /
//! [`LinePlan::src_index`]。这段逻辑不复杂但极易写错，所以下面有 20 多个
//! 单测专门盯着它。

use std::ops::Range;

use antheia_markdown::{Align, Block, BlockKind, Doc, InlineStyle, InlineSpan};

/// 字号与行高。不同块类型差很多（标题 1.9em vs 行内代码 0.9em），
/// 所以每行都要带一份，不能全局取一个值。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineMetrics {
    pub font_size: f32,
    pub line_height: f32,
    /// 相对行顶的基线偏移
    pub baseline: f32,
    pub ascent: f32,
    pub descent: f32,
}

impl LineMetrics {
    pub fn new(font_size: f32, line_height_ratio: f32, ascent_ratio: f32, descent_ratio: f32) -> Self {
        Self {
            font_size,
            line_height: font_size * line_height_ratio,
            baseline: font_size * ascent_ratio,
            ascent: font_size * ascent_ratio,
            descent: font_size * descent_ratio,
        }
    }
}

/// 左侧缩进层级的一格。列表 bullet 与引用竖线都画在这里，
/// **不进文本流** —— bullet 若进文本流，光标就能停在圆点中间。
///
/// 刻意不带 level：缩进层级由 `Ctx` 统一算出，这里再存一份就成了第二个
/// 真相来源，两边不一致时缩进会跳。
#[derive(Clone, Debug, PartialEq)]
pub enum IndentMark {
    Bullet,
    Ordered { text: String },
    Checkbox { checked: bool },
    QuoteBar,
    HeadingMark(u8),
}

/// 行内片段的样式意图。渲染层再把它翻译成颜色与字体。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpanKind {
    Plain,
    Heading(u8),
    /// Markdown 标记本身。只在块被激活时出现。
    Marker,
    Quote,
    InlineCode,
    /// 代码块 / 数学块的字面量
    Literal,
    Html,
}

/// 一段文字的排版意图。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunSpec {
    /// 覆盖 `text` 的字节数
    pub len: usize,
    pub kind: SpanKind,
    pub style: InlineStyle,
}

/// 被剔除的标记区间。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gap {
    /// 在源码里的区间
    pub src: Range<usize>,
    /// 在本行 `text` 里的插入位置
    pub at: usize,
}

/// 行装饰。全部是「与文字无关的形状」。
#[derive(Clone, Debug, PartialEq)]
pub enum Decoration {
    HorizontalRule,
    /// 代码块 / mermaid 的底色矩形
    BlockBackground { radius: f32 },
    MathBackground,
}

/// 表格里的**一个单元格**。
///
/// 表格必须按单元格排版，不能当一整行文字画：列宽取决于各列最宽的
/// 单元格，而那要等每个单元格各自 shaping 完才知道。
#[derive(Clone, Debug, PartialEq, Default)]
pub struct CellPlan {
    /// 单元格内容在源码里的区间（不含两侧的空格与 `|`）
    pub src: Range<usize>,
    /// 去掉 marker 之后要显示的文字
    pub text: String,
    pub runs: Vec<RunSpec>,
    /// 该单元格的 marker 区间（`**粗体**` 的星号之类）
    pub gaps: Vec<Gap>,
    /// 本单元格文字在整行 `text` 里的起始下标。
    /// 行 `text` 就是各单元格文字的顺序拼接，中间的 `|` 与空格
    /// 全部落在 `LinePlan::gaps` 里 —— 于是既能用现有的
    /// `text_index`/`src_index` 做字节映射，又能让绘制按单元格走。
    pub text_at: usize,
}

/// 表格的列级信息（由表头分隔行给出）。
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TableSpec {
    /// 每列对齐方式
    pub align: Vec<Align>,
    /// 本行是不是表头（决定背景与字重）
    pub header: bool,
    /// 本行是不是 `| --- | --- |` 那条分隔行。
    ///
    /// 它是纯源码产物，WYSIWYG 里不显示，但**仍要占一行**，
    /// 否则光标停在这一行时就无处安放。
    pub delimiter: bool,
    /// 本行在整个表格里的序号，从 0 开始
    pub row_index: usize,
    /// 这张表一共有几行数据行（不含分隔行）。
    /// 绘制时靠它判断「当前是不是最后一行」，好画底边线。
    pub total_rows: usize,
}

/// 一条源码行的排版计划。
#[derive(Clone, Debug, PartialEq)]
pub struct LinePlan {
    /// 本行覆盖的源码区间（不含行尾 `\n`）
    pub src: Range<usize>,
    /// 剔除 marker 之后真正要显示的文字
    pub text: String,
    /// 覆盖 `text` 的片段，len 之和 == text.len()
    pub runs: Vec<RunSpec>,
    /// 被剔除的 marker 区间，按 `src.start` 升序且互不重叠
    pub gaps: Vec<Gap>,
    pub metrics: LineMetrics,
    pub indents: Vec<IndentMark>,
    pub decorations: Vec<Decoration>,
    /// 表格行才有内容；普通行为空。
    pub cells: Vec<CellPlan>,
    /// 表格行才有内容
    pub table: Option<TableSpec>,
    /// 行左边距（px，已含全部缩进）
    pub indent_px: f32,
    /// 内容区宽度（px），折行按它算
    pub content_width: f32,
    /// 所属**顶层**块的下标 —— 增量失效时靠它定位要重排哪些行
    pub block_index: usize,
}

/// marker 是否可见。
///
/// - `Hidden`：非激活块隐藏标记 —— Typora 的编辑视图就是这样，
///   光标所在的那个块才露出 `##`、`- ` 这些标记
/// - `Visible`：只给激活的那一行用
/// - `All`：**全部**显示 —— 源码视图
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkerMode {
    Hidden,
    Visible,
    All,
}

impl MarkerMode {
    /// 这一行的标记该不该显示。
    ///
    /// `mode` 本身已经编码好了答案（`layout_document` 按「是不是激活块 /
    /// 是不是源码视图」算出来的），所以这里**不能再传 active 进去** ——
    /// 传了 `true` 会让 `Hidden` 也显示，编辑视图就废了。
    #[inline]
    fn show(self) -> bool {
        !matches!(self, MarkerMode::Hidden)
    }
}

// ═══════════════════════════════════════════════════════════════
//  坐标映射 —— 本 crate 最关键、也最容易写错的部分
// ═══════════════════════════════════════════════════════════════

impl LinePlan {
    /// 源码字节偏移 → 本行 `text` 的字节偏移。
    ///
    /// 若偏移落在某个 gap **内部**，返回 gap 的插入位置（即标记之前那个位置）。
    /// 这就是「零宽 gap」的自然语义：标记内部没有可停靠的位置。
    pub fn text_index(&self, src_off: usize) -> usize {
        if self.gaps.is_empty() {
            return src_off.saturating_sub(self.src.start);
        }
        let mut removed = 0usize;
        for g in &self.gaps {
            if src_off < g.src.start {
                break;
            }
            if src_off < g.src.end {
                return g.at; // 落在标记里 → 吸附到标记前的内容边界
            }
            removed += g.src.len();
        }
        src_off.saturating_sub(self.src.start).saturating_sub(removed)
    }

    /// 本行 `text` 的字节偏移 → 源码字节偏移。
    ///
    /// 判据是 `>=` 而不是 `>`：当 `text_idx` 正好等于某个 gap 的 `at` 时，
    /// 必须取「标记之后」的那个位置。
    ///
    /// 踩过的坑：用 `>` 的话，`**b**` 的 text 位置 0 会被映射到源码 2，
    /// 也就是 `**` 的**内部** —— 用户在粗体开头打字就会插到 `*` 中间，
    /// 结果是 `*a*b*`。取标记之后的位置（3）才是「在 b 前面打字」。
    pub fn src_index(&self, text_idx: usize) -> usize {
        let mut removed = 0usize;
        for g in &self.gaps {
            if text_idx >= g.at {
                removed += g.src.len();
            } else {
                break;
            }
        }
        self.src.start + text_idx + removed
    }

    /// 该源码偏移是否落在标记内部（不含 gap 两端）。
    pub fn is_marker(&self, src_off: usize) -> bool {
        self.gaps.iter().any(|g| src_off > g.src.start && src_off < g.src.end)
    }

    /// 把可能落在标记里的偏移拉到最近的内容边界。
    /// 插入文字前必须先过这一关，否则会插到 `**` 中间去。
    pub fn snap_out_of_gaps(&self, src_off: usize) -> usize {
        for g in &self.gaps {
            if src_off >= g.src.start && src_off <= g.src.end {
                return g.src.start;
            }
        }
        src_off
    }

    pub fn text_len(&self) -> usize {
        self.text.len()
    }
}

// ═══════════════════════════════════════════════════════════════
//  构建
// ═══════════════════════════════════════════════════════════════

/// 排版参数。由 app 层从 `antheia_theme::Theme` 算好传进来，
/// 这样本 crate 不需要知道任何颜色。
#[derive(Clone, Copy, Debug)]
pub struct LayoutParams {
    pub content_width: f32,
    pub body_size: f32,
    pub line_height: f32,
    pub ascent_ratio: f32,
    pub descent_ratio: f32,
    pub heading_scale: [f32; 6],
    pub code_scale: f32,
    pub inline_code_scale: f32,
    pub list_indent: f32,
    pub quote_indent: f32,
    pub radius: f32,
}

impl Default for LayoutParams {
    fn default() -> Self {
        Self {
            content_width: 720.0,
            body_size: 16.0,
            line_height: 1.75,
            ascent_ratio: 0.8,
            descent_ratio: 0.2,
            heading_scale: [1.9, 1.5, 1.25, 1.1, 1.0, 0.92],
            code_scale: 0.875,
            inline_code_scale: 0.9,
            list_indent: 22.0,
            quote_indent: 22.0,
            radius: 8.0,
        }
    }
}

impl LayoutParams {
    fn metrics_for(&self, kind: &BlockKind) -> LineMetrics {
        let (size, lh) = match kind {
            BlockKind::Heading { level } => {
                let i = ((*level).clamp(1, 6) - 1) as usize;
                // 标题行高必须收紧：1.9em 的字配 1.75 行高会散成一团
                (self.body_size * self.heading_scale[i], (self.line_height * 0.82).max(1.15))
            }
            BlockKind::CodeBlock { .. } | BlockKind::Mermaid | BlockKind::MathBlock => {
                (self.body_size * self.code_scale, self.line_height * 0.9)
            }
            BlockKind::Table { .. } => (self.body_size * 0.94, self.line_height * 0.9),
            _ => (self.body_size, self.line_height),
        };
        LineMetrics::new(size, lh, self.ascent_ratio, self.descent_ratio)
    }
}

/// 整篇文档的排版结果。
#[derive(Clone, Debug, Default)]
pub struct Layout {
    /// 逻辑行（= 源码行）的排版计划
    pub lines: Vec<LinePlan>,
}

impl Layout {
    /// 定位源码偏移所在的逻辑行。
    pub fn line_at(&self, src_off: usize) -> Option<usize> {
        let mut best = None;
        for (i, l) in self.lines.iter().enumerate() {
            if src_off < l.src.start {
                break;
            }
            if src_off <= l.src.end {
                return Some(i);
            }
            best = Some(i);
        }
        best
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
}

/// 祖先上下文。只用于算缩进。
///
/// **关键设计**：缩进来自「块结构」，而行首标记的识别来自「源码文本」。
/// 两者必须分开 —— `> - 项目` 的块结构是 Quote→ListItem→Paragraph，
/// 光看当前块（Paragraph）既不知道有 `>` 也不知道有 `- `。
/// 之前把标记识别绑在 `block.kind` 上，结果 `> ` 没被吃掉。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Ctx {
    quote_depth: u8,
    list_depth: u8,
}

impl Ctx {
    fn enter(&self, block: &Block) -> Ctx {
        let mut c = *self;
        match &block.kind {
            BlockKind::Quote => c.quote_depth = c.quote_depth.saturating_add(1),
            BlockKind::ListItem { depth, .. } => {
                c.list_depth = (*depth as u8).saturating_add(1);
            }
            _ => {}
        }
        c
    }

    fn indent_px(&self, p: &LayoutParams) -> f32 {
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
    let mut leaves: Vec<Leaf> = Vec::new();
    for (bi, block) in doc.blocks.iter().enumerate() {
        collect_leaves(block, bi, &Ctx::default(), &mut leaves);
    }

    let phys = all_source_lines(src);
    let mut lines: Vec<LinePlan> = Vec::new();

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
    let best_per_line = assign_leaves_to_lines(&leaves, &phys, src);

    for (li, (pr, raw)) in phys.iter().enumerate() {
        // 一个物理行可能同时被多个叶子块认领：外层列表项的 `src`
        // 会横跨它下面所有嵌套内容（`- 外层\n  - 内层` 里外层是 0..20，
        // 内层是 11..20，两条物理行都被外层覆盖）。
        // 必须挑**最具体**的那个，否则内层永远拿不到自己的缩进。
        let best = best_per_line[li];

        match best {
            Some(leaf) => {
                let mode = if show_all_markers {
                    MarkerMode::All
                } else if active_block == Some(leaf.top_index) {
                    MarkerMode::Visible
                } else {
                    MarkerMode::Hidden
                };
                lines.push(plan_physical_line(src, leaf, pr.clone(), raw, params, mode));
            }
            // 没被任何块认领的物理行（例如文档尾部多出来的空行）：
            // 仍然要产出一条空计划，否则那里的光标无处安放。
            None => lines.push(LinePlan {
                src: pr.clone(),
                text: String::new(),
                runs: Vec::new(),
                gaps: Vec::new(),
                metrics: params.metrics_for(&BlockKind::Blank),
                indents: Vec::new(),
                decorations: Vec::new(),
                cells: Vec::new(),
                table: None,
                indent_px: 0.0,
                content_width: params.content_width,
                block_index: usize::MAX,
            }),
        }
    }

    // 物理行本来就是按 src.start 升序产出的，不需要再排。
    Layout { lines }
}

/// 一个「承载行内内容的叶子块」+ 它在顶层块里的位置。
struct Leaf<'a> {
    block: &'a Block,
    top_index: usize,
    ctx: Ctx,
}

impl Leaf<'_> {
    /// 这个叶子块是否认领某条物理行。
    ///
    /// 用「物理行中点是否落在块区间内」判定。空块（如只含一个 `\n` 的
    /// Blank）区间可能为空，此时退化成起点相等判断。
    fn covers(&self, line: &Range<usize>, src: &str) -> bool {
        let b = &self.block.src;
        if b.start == b.end {
            // 空区间：认领恰好落在它起点的物理行
            return line.start == b.start || (line.start <= b.start && b.start < line.end);
        }
        let _ = src;
        // 真正的区间相交：**两端都要伸进对方内部**。
        //
        // 这里必须是 `<` 而不是 `<=`。用 `<=` 时，一个恰好在下一行开头
        // 处结束的块（最典型的是 `Blank`）会把下一行也认领走：
        //
        // ```text
        // 源码 "body" + 空行 + "# H1"：
        //   block0 Paragraph 0..5
        //   block1 Blank     5..6
        //   block2 Heading   6..19
        // 物理行 0..4  "body"  -> Paragraph
        // 物理行 5..5  ""      -> Paragraph, Blank
        // 物理行 6..18 "# H1"  -> Blank(!), Heading
        // ```
        //
        //
        // 而 `layout_document` 用「区间更小者更具体」来挑最合适的叶子，
        // Blank 的区间(1)当然比 Heading(13)小，于是**标题行被判给了空行块**，
        // 排版时按 `BlockKind::Blank` 取字号 → 标题被当成正文大小。
        //
        // 段落看不出问题，是因为空行与正文的字号本来就一样，
        // 于是这个 bug 只在标题（以及其它有专属字号的块）上暴露。
        b.start < line.end && line.start < b.end
    }
}

/// 递归收集叶子块，顺带算好每一层的缩进上下文。
///
/// **一个块可能同时有自己的行内内容和子块** —— 外层列表项就是这样：
/// `- 外层\n  - 内层` 里，外层项的 `inlines` 是「外层」，`children` 是
/// 内层那个嵌套列表。所以「有 inlines 就当叶子、否则就递归」这种二选一
/// 会把内层整棵子树丢掉（症状是内层不缩进）。
/// 正确做法：两者都做。
fn collect_leaves<'a>(block: &'a Block, top_index: usize, ctx: &Ctx, out: &mut Vec<Leaf<'a>>) {
    let ctx = ctx.enter(block);
    // 纯容器（引用）自己不产出行；没有子块的块（段落、空行）自己就是叶子
    if !block.inlines.is_empty() || block.children.is_empty() {
        out.push(Leaf { block, top_index, ctx });
    }
    for ch in &block.children {
        collect_leaves(ch, top_index, &ctx, out);
    }
}

/// 全文的物理行。
///
/// **末尾的换行不产生新行。** `split('\n')` 对 `"a\n"` 会给出
/// `["a", ""]`，多出来的那个空段会被误当成第 2 行 —— 于是每份以换行
/// 结尾的文档都会凭空多一行、光标能停到文档外。
/// 源码 → 物理行。
///
/// **必须保留末尾换行之后那条空行。**
///
/// `"hello\n"` 按 `\n` 切出来是 `["hello", ""]`。以前这里把结尾那个空串
/// 当成「切分产生的假货」丢掉了，于是文档最后一个字节（也就是
/// `src.len()`）不属于任何行 —— 而那正是**在行尾按下回车后光标所在的位置**：
/// ```text
/// "hello"  +  Enter  →  "hello\n"  +  光标在 6
///                                     ↑ 没有行包含 6 → 光标不画
/// ```
/// 症状就是「回车到下一行最前面，光标不见了」。
///
/// `split('\n')` 本身不会多产行：`""` 切出 1 行，`"a\n"` 切出 2 行，
/// 都与源码行数一致，所以这里不需要任何过滤。
fn all_source_lines(src: &str) -> Vec<(Range<usize>, &str)> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for line in src.split('\n') {
        let end = start + line.len();
        out.push((start..end, line));
        start = end + 1;
    }
    out
}

fn span_kind_of(kind: &BlockKind) -> SpanKind {
    match kind {
        BlockKind::Heading { level } => SpanKind::Heading(*level),
        BlockKind::Quote => SpanKind::Quote,
        BlockKind::CodeBlock { .. } | BlockKind::Mermaid | BlockKind::MathBlock => SpanKind::Literal,
        BlockKind::Html => SpanKind::Html,
        _ => SpanKind::Plain,
    }
}

fn is_literal(kind: &BlockKind) -> bool {
    matches!(
        kind,
        BlockKind::CodeBlock { .. } | BlockKind::Mermaid | BlockKind::MathBlock | BlockKind::Html
    )
}

/// 排一条**物理行**。`raw` 是完整的物理行（含 `> `、`- `、`# ` 这些标记）。
fn plan_physical_line(
    src: &str,
    leaf: &Leaf,
    line: Range<usize>,
    raw: &str,
    p: &LayoutParams,
    mode: MarkerMode,
) -> LinePlan {
    let block = leaf.block;
    let metrics = p.metrics_for(&block.kind);
    let base = span_kind_of(&block.kind);
    let mut b = Builder { mode, out: String::new(), runs: Vec::new(), gaps: Vec::new(), cursor: line.start };
    let indent_px = leaf.ctx.indent_px(p);
    let mut indents = Vec::new();
    let mut decorations = Vec::new();

    match &block.kind {
        k if is_literal(k) => {
            let (fence, fence_len) = match &block.kind {
                BlockKind::CodeBlock { fence, fence_len, .. } => (*fence, *fence_len),
                BlockKind::Mermaid => ('`', 3),
                // 数学块的「围栏」是 `$$`，同样不该显示
                BlockKind::MathBlock => ('$', 2),
                _ => ('\0', 0),
            };
            // 围栏行只有块被激活时才显示
            let is_fence = fence_len > 0 && is_fence_line(raw, fence, fence_len);
            let visible_fence = mode.show();
            if is_fence && !visible_fence {
                b.gap(line.clone());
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
                let Some((n, mark)) = parse_lead_marker(&raw[i..], block) else { break };
                if n == 0 {
                    break;
                }
                indents.push(mark);
                b.lead_marker(src, line.start + i, line.start + i + n, mode);
                i += n;
            }
            // 行首空白是缩进，不显示
            b.cursor = line.start + i;

            // ── 2. 行内内容 ──────────────────────────────
            for sp in block.inlines.iter().filter(|s| overlaps(s.src.clone(), line.clone())) {
                b.push_span(src, sp, &line, base);
            }
            b.push_tail(src, &line, base);
        }
    }

    // 表格行按单元格排版，不走「一整行文字」那条路。
    if let BlockKind::Table { align, .. } = &block.kind
        && let Some(plan) = plan_table_line(src, leaf, &line, raw, align, p, mode, metrics, indent_px)
    {
        return plan;
    }

    let text_len = b.out.len();
    let runs = b.finish_runs(text_len);
    let gaps = merge_adjacent(b.gaps);
    let text = b.out;

    LinePlan {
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

/// 表格的一行 → 带单元格的排版计划。
///
/// 返回 `None` 表示这个块虽然是 Table，但这一行对不上任何一条
/// `TableRow`（编辑过程中的半截行），此时退回普通文字排版。
fn plan_table_line(
    src: &str,
    leaf: &Leaf,
    line: &Range<usize>,
    raw: &str,
    align: &[Align],
    p: &LayoutParams,
    mode: MarkerMode,
    metrics: LineMetrics,
    indent_px: f32,
) -> Option<LinePlan> {
    let block = leaf.block;
    let is_delimiter = is_table_delimiter(raw);

    // 找到这一行属于表格里的第几条 row。
    //
    // 用「整行跨度」而不是第一个单元格：分隔行 `| --- | --- |` 根本不在
    // `rows` 里（pulldown-cmark 把它当表头语法的一部分，不产出行），
    // 只看 cell_src 会一条都匹配不上，分隔行就会掉回普通文字排版，
    // 屏幕上重新冒出 `| --- | --- |`。
    let row_index = block
        .rows
        .iter()
        .position(|r| match row_span(r) {
            Some((a, b)) => a <= line.end && line.start <= b,
            None => false,
        })
        // 匹配不上但确实是分隔行 → 仍然按分隔行处理
        .or(if is_delimiter { Some(usize::MAX) } else { None })?;
    let row_index = if row_index == usize::MAX { 0 } else { row_index };
    let mut cells: Vec<CellPlan> = Vec::with_capacity(block.rows[row_index].cells.len());
    let mut text = String::new();
    let mut runs: Vec<RunSpec> = Vec::new();
    let mut gaps: Vec<Gap> = Vec::new();

    // 分隔行在 WYSIWYG 里不显示，但必须留一个空计划给光标。
    if is_delimiter {
        // 行高压到最小：它不显示，就不该在表头和数据行之间留一条空行。
        // 行高仍然 > 0，光标停上来时也有地方落。
        let flat = LineMetrics::new(
            metrics.font_size,
            0.22,
            p.ascent_ratio,
            p.descent_ratio,
        );
        return Some(LinePlan {
            src: line.clone(),
            text: String::new(),
            runs: Vec::new(),
            // 整行都是「不显示」的内容：光标进去会被吸附回行首，
            // 而行首恰好是分隔行开头，不会插到 `---` 中间。
            gaps: vec![Gap { src: line.clone(), at: 0 }],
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

    let row = block.rows.get(row_index).expect("上面已保证 row_index 有效");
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
            gaps.push(Gap { src: prev_end..content_start, at: text.len() });
        }

        let cell_range = content_start..content_end;
        let mut cb = Builder {
            mode,
            out: String::new(),
            runs: Vec::new(),
            gaps: Vec::new(),
            cursor: content_start,
        };
        for sp in inlines.iter().filter(|sp| overlaps(sp.src.clone(), cell_range.clone())) {
            cb.push_span(src, sp, &cell_range, SpanKind::Plain);
        }
        cb.push_tail(src, &cell_range, SpanKind::Plain);

        let text_at = text.len();
        text.push_str(&cb.out);
        let inner_gaps: Vec<Gap> = cb
            .gaps
            .iter()
            .map(|g| Gap { src: g.src.clone(), at: g.at + text_at })
            .collect();
        gaps.extend(inner_gaps);
        // 行级 runs 就是各单元格 runs 的顺序拼接（RunSpec 没有 `at`，
        // 靠前面的 len 累加隐式定位）
        let cell_runs = cb.finish_runs(cb.out.len());
        for r in &cell_runs {
            runs.push(RunSpec { kind: r.kind, style: r.style, len: r.len });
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
        gaps.push(Gap { src: prev_end..line.end, at: text.len() });
    }

    Some(LinePlan {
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
fn row_span(row: &antheia_markdown::TableRow) -> Option<(usize, usize)> {
    let start = row.cell_src.iter().map(|c| c.start).min()?;
    let end = row.cell_src.iter().map(|c| c.end).max()?;
    Some((start, end))
}

/// `| --- | :---: |` 这条分隔行？
fn is_table_delimiter(raw: &str) -> bool {
    let t = raw.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    t.split('|').all(|c| {
        let c = c.trim();
        !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':' | ' '))
    }) && t.contains('-')
}

/// 这一行是不是围栏行。
///
/// **不能要求整行都是围栏字符**：开启行 ` ```rust ` 后面跟着语言名。
/// 只看行首的围栏串是否够长。这也符合 CommonMark —— 够长的围栏串就能闭合。
fn is_fence_line(raw: &str, fence: char, fence_len: usize) -> bool {
    let t = raw.trim_start();
    t.chars().take_while(|c| *c == fence).count() >= fence_len
}

/// 解析一个行首标记。返回 `(消耗字节数, 绘制用的标记)`。
///
/// 只认 CommonMark 认可的写法，避免把 `*强调*`、`1+1`、`a-b` 误判成列表。
fn parse_lead_marker(s: &str, block: &Block) -> Option<(usize, IndentMark)> {
    let b = s.as_bytes();
    if b.is_empty() {
        return None;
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
        Some((i, IndentMark::Ordered { text: format!("{}.", &s[..digits]) }))
    } else {
        Some((i, IndentMark::Bullet))
    }
}

fn overlaps(a: Range<usize>, b: Range<usize>) -> bool {
    a.start < b.end.max(b.start + 1) && b.start <= a.end
}

/// 合并相邻的 gap。连续的标记之间不该留碎片，
/// 否则方向键会在零宽区间里反复横跳。
fn merge_adjacent(gaps: Vec<Gap>) -> Vec<Gap> {
    let mut out: Vec<Gap> = Vec::with_capacity(gaps.len());
    for g in gaps {
        match out.last_mut() {
            Some(last) if last.src.end == g.src.start && last.at == g.at => last.src.end = g.src.end,
            _ => out.push(g),
        }
    }
    out
}

/// 逐段构建 text 与 runs，并记录所有被剔除的 gap。
struct Builder {
    mode: MarkerMode,
    out: String,
    runs: Vec<RunSpec>,
    gaps: Vec<Gap>,
    /// 已处理到的源码位置
    cursor: usize,
}

impl Builder {
    /// 处理一段行首标记。返回标记之后的源码位置。
    /// 可见时当普通 marker 文字，不可见时记一条 gap。
    fn lead_marker(&mut self, src: &str, from: usize, to: usize, mode: MarkerMode) -> usize {
        let to = to.min(src.len());
        if to <= from {
            return from;
        }
        if mode.show() {
            if let Some(t) = src.get(from..to) {
                self.push(t, SpanKind::Marker, InlineStyle::NONE);
            }
        } else {
            self.gap(from..to);
        }
        self.cursor = to;
        to
    }

    fn push(&mut self, s: &str, kind: SpanKind, style: InlineStyle) {
        if s.is_empty() {
            return;
        }
        if let Some(last) = self.runs.last_mut()
            && last.kind == kind
            && last.style == style
        {
            last.len += s.len();
        } else {
            self.runs.push(RunSpec { len: s.len(), kind, style });
        }
        self.out.push_str(s);
    }

    fn gap(&mut self, r: Range<usize>) {
        let at = self.out.len();
        self.gaps.push(Gap { src: r, at });
    }

    /// 一个带样式的行内片段，连同它左右的标记。
    fn push_span(&mut self, src: &str, sp: &InlineSpan, line: &Range<usize>, base: SpanKind) {
        let start = sp.src.start.clamp(line.start, line.end);
        let end = sp.src.end.clamp(start, line.end);

        // **顺序至关重要**：必须先算出左侧标记的起点，再补前面的普通文字。
        // 反过来（先补文字再剥标记）会把 `**` 当普通文字推进 text 里 ——
        // 症状是屏幕上冒出 `**粗`，而这正是整套方案要消灭的东西。
        let left = if self.mode == MarkerMode::Hidden {
            left_marker_len(src, start, sp.style).unwrap_or(0)
        } else {
            0
        };
        let content_start = start.saturating_sub(left);

        // 标记之前的普通文字（例如 `a **b**` 的 `a `）
        if content_start > self.cursor {
            if let Some(t) = src.get(self.cursor..content_start) {
                self.push(t, base, InlineStyle::NONE);
            }
            self.cursor = content_start;
        }

        // 左侧标记
        if left > 0 && start >= self.cursor {
            self.gap(start - left..start);
        }

        // 内容
        if let Some(t) = src.get(start..end) {
            let kind = if sp.style.code { SpanKind::InlineCode } else { base };
            self.push(t, kind, sp.style);
        }
        self.cursor = end;

        // 右侧标记
        if self.mode == MarkerMode::Hidden {
            if let Some(n) = right_marker_len(src, end, sp.style) {
                self.gap(end..end + n);
                self.cursor = end + n;
            }
        }
    }

    /// 补上最后一个 span 之后的普通文字。
    ///
    /// 行尾空白必须成 gap 而不是普通文字：否则两空格换行会被算进 text，
    /// 光标能停在它中间，而那里屏幕上什么都没有。
    fn push_tail(&mut self, src: &str, line: &Range<usize>, base: SpanKind) {
        if self.cursor >= line.end {
            return;
        }
        if let Some(t) = src.get(self.cursor..line.end) {
            let only_ws = t.trim().is_empty();
            if self.mode.show() || !only_ws {
                self.push(t, base, InlineStyle::NONE);
            } else {
                self.gap(self.cursor..line.end);
            }
        }
        self.cursor = line.end;
    }

    /// 兜底：保证 runs 盖满全文。
    ///
    /// gpui 那边少一段不会报错，只会安静地少画几个字节 —— 必须在自测里堵住。
    fn finish_runs(&mut self, text_len: usize) -> Vec<RunSpec> {
        let covered: usize = self.runs.iter().map(|r| r.len).sum();
        if covered < text_len {
            self.runs.push(RunSpec { len: text_len - covered, kind: SpanKind::Plain, style: InlineStyle::NONE });
        }
        std::mem::take(&mut self.runs)
    }
}

/// 内容片段左侧的标记字节数。
///
/// pulldown-cmark 已经判定这是粗体/斜体/行内代码，所以标记一定存在，
/// 只需要确定它有几个字节：紧贴内容左侧的同类连续字符。
fn left_marker_len(src: &str, content_start: usize, style: InlineStyle) -> Option<usize> {
    let before = src.get(..content_start)?;
    let last = before.chars().last()?;
    let delim: &[char] = if style.bold || style.italic {
        if last != '*' && last != '_' {
            return None;
        }
        &['*', '_']
    } else if style.strike {
        if last != '~' {
            return None;
        }
        &['~']
    } else if style.code {
        if last != '`' {
            return None;
        }
        &['`']
    } else if style.math {
        if last != '$' {
            return None;
        }
        &['$']
    } else if style.link {
        if before.ends_with("![") {
            return Some(2); // 图片：多一个 `!`
        }
        if last == '[' {
            return Some(1);
        }
        return None;
    } else {
        return None;
    };
    let run = before.chars().rev().take_while(|c| delim.contains(c)).count();
    (run > 0).then_some(run)
}

/// 内容片段右侧的标记字节数。
fn right_marker_len(src: &str, content_end: usize, style: InlineStyle) -> Option<usize> {
    let after = src.get(content_end..)?;
    if style.link {
        // `](url)` 或 `](url "title")`，括号要配平。
        // 用户正在输入时括号常常没配平 → 只吃掉 `]`，剩下的当普通文字。
        if !after.starts_with(']') {
            return None;
        }
        let rest = &after[1..];
        if !rest.starts_with('(') {
            return Some(1);
        }
        let mut depth = 0i32;
        for (i, c) in rest.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(1 + i + c.len_utf8());
                    }
                }
                _ => {}
            }
        }
        return Some(1);
    }
    let delim: &[char] = if style.bold || style.italic {
        &['*', '_']
    } else if style.strike {
        &['~']
    } else if style.code {
        &['`']
    } else if style.math {
        &['$']
    } else {
        return None;
    };
    let run = after.chars().take_while(|c| delim.contains(c)).count();
    (run > 0).then_some(run)
}

/// 判断一段源码是否全是空白。
pub fn is_blank(src: &str) -> bool {
    src.trim().is_empty()
}

#[cfg(test)]
mod coverage_tests {
    use super::*;
    /// 与 layout_tests 里同一套默认排版参数
    fn params() -> LayoutParams {
        LayoutParams::default()
    }

    /// `Leaf::covers` 曾经把「下一行」也算进空行块的区间，于是标题行被
    /// 判给 `BlockKind::Blank` —— 标题被排成正文大小。
    ///
    /// 这条测试盯住的是**块到物理行的归属**，比盯字号更接近根因：
    /// 一旦 covers 又开始越界，字号会随之错，但这条先炸。
    #[test]
    fn a_block_does_not_claim_the_line_after_it() {
        let text = "body\n\n# H1\n\nplain\n";
        let doc = antheia_markdown::parse(text);
        let mut leaves: Vec<Leaf> = Vec::new();
        for (bi, b) in doc.blocks.iter().enumerate() {
            collect_leaves(b, bi, &Ctx::default(), &mut leaves);
        }
        let blank = leaves.iter().find(|l| matches!(l.block.kind, BlockKind::Blank) && l.block.src.start == 5);
        let blank = blank.expect("应有一个 5..6 的空行块");
        // 空行块恰好结束在下一行的开头 —— 绝不能认领那一行
        assert!(
            !blank.covers(&(6..8), text),
            "空行块 5..6 不该认领 6..8 这一行"
        );
    }

    /// 标题在**多块文档**里也必须拿到标题字号。
    ///
    /// 单个标题的文档以前是对的（没有相邻的 Blank 块来抢），
    /// 所以这个 bug 只在真实文档里出现，很容易漏测。
    #[test]
    fn headings_scale_in_a_multi_block_document() {
        let text = "body\n\n# H1\n\n## H2\n\n### H3\n\nplain\n";
        let p = params();
        let lay = layout_document(text, &antheia_markdown::parse(text), &p, None, false);

        let size_of = |needle: &str| -> f32 {
            lay.lines
                .iter()
                .find(|l| l.text == needle)
                .unwrap_or_else(|| panic!("找不到 {needle:?}"))
                .metrics
                .font_size
        };
        let body = p.body_size;
        assert!((size_of("H1") - body * 1.90).abs() < 0.01, "H1 应为 1.90 倍");
        assert!((size_of("H2") - body * 1.50).abs() < 0.01, "H2 应为 1.50 倍");
        assert!((size_of("H3") - body * 1.25).abs() < 0.01, "H3 应为 1.25 倍");
        assert!((size_of("plain") - body).abs() < 0.01, "普通段落应是正文大小");
    }

    /// 标题的字号必须严格大于正文 —— 用不变量兜住整条链路
    /// （解析 → 叶子归属 → metrics_for）。
    #[test]
    fn every_heading_level_is_strictly_larger_than_body_except_h5_h6() {
        let text = "body\n\n# a\n\n## b\n\n### c\n\n#### d\n\n##### e\n\n###### f\n";
        let p = params();
        let lay = layout_document(text, &antheia_markdown::parse(text), &p, None, false);
        let sizes: Vec<f32> = ["a", "b", "c", "d", "e", "f"]
            .iter()
            .map(|needle| {
                lay.lines.iter().find(|l| l.text == *needle)
                    .unwrap_or_else(|| panic!("找不到 {needle}")).metrics.font_size
            })
            .collect();
        for w in sizes.windows(2) {
            assert!(w[0] >= w[1], "字号应随层级递减: {sizes:?}");
        }
        assert!(sizes[0] > p.body_size, "H1 必须比正文大，实际 {sizes:?}");
        assert!((sizes[1] - p.body_size * 1.5).abs() < 0.01, "H2 应为 1.5 倍，实际 {sizes:?}");
    }

    /// 代码块、列表、引用也不该被相邻的空行块抢走
    #[test]
    fn non_heading_blocks_keep_their_own_metrics() {
        let text = "para\n\n> quote\n\n- item\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\ntail\n";
        let p = params();
        let lay = layout_document(text, &antheia_markdown::parse(text), &p, None, false);
        let quote = lay.lines.iter().find(|l| l.text == "quote").expect("引用行");
        let item = lay.lines.iter().find(|l| l.text == "item").expect("列表项");
        let table = lay.lines.iter().find(|l| l.text.contains("a")).expect("表格行");
        let para = lay.lines.iter().find(|l| l.text == "para").expect("段落");
        assert!(quote.indent_px > 0.0, "引用要有缩进，实际 {}", quote.indent_px);
        assert!(item.indent_px > 0.0, "列表项要有缩进，实际 {}", item.indent_px);
        assert!(table.content_width > 0.0);
        assert!(para.indent_px == 0.0, "普通段落不应有缩进");
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    fn params() -> LayoutParams {
        LayoutParams { content_width: 600.0, ..Default::default() }
    }

    /// 排一条源码（单行），返回第一行的计划。
    fn plan(src: &str) -> LinePlan {
        let doc = antheia_markdown::parse(src);
        layout_document(src, &doc, &params(), None, false).lines.remove(0)
    }

    fn plan_active(src: &str) -> LinePlan {
        let doc = antheia_markdown::parse(src);
        layout_document(src, &doc, &params(), Some(0), false).lines.remove(0)
    }

    // ══════════════════════════════════════ 标记剔除 ══════════════════════════════

    #[test]
    fn heading_hides_the_hashes() {
        let l = plan("# 标题\n");
        assert_eq!(l.text, "标题");
        assert_eq!(l.gaps.len(), 1);
        assert_eq!(&"# 标题\n"[l.gaps[0].src.clone()], "# ");
    }

    #[test]
    fn bold_markers_are_stripped() {
        let l = plan("**粗**\n");
        assert_eq!(l.text, "粗");
        // 左右各一条 gap
        assert_eq!(l.gaps.len(), 2, "gaps={:?}", l.gaps);
        assert_eq!(l.gaps[0].src, 0..2);
        assert_eq!(l.gaps[1].src, 5..7);
    }

    #[test]
    fn plain_text_survives_intact() {
        let l = plan("没有标记的一段话\n");
        assert_eq!(l.text, "没有标记的一段话");
        assert!(l.gaps.is_empty());
    }

    #[test]
    fn mixed_inline_markers_all_stripped() {
        let l = plan("a **b** c *d* ~~e~~ `f`\n");
        assert_eq!(l.text, "a b c d e f");
    }

    #[test]
    fn underscore_bold_also_stripped() {
        let l = plan("__粗__\n");
        assert_eq!(l.text, "粗");
    }

    #[test]
    fn triple_emphasis_strips_all_six() {
        // pulldown-cmark 会同时报 bold 与 italic，标记是 `***`
        let l = plan("***x***\n");
        assert_eq!(l.text, "x", "gaps={:?}", l.gaps);
    }

    #[test]
    fn inline_code_stripped_and_marked() {
        let l = plan("见 `x = 1` 段\n");
        assert_eq!(l.text, "见 x = 1 段");
        assert!(l.runs.iter().any(|r| r.kind == SpanKind::InlineCode));
    }

    #[test]
    fn link_hides_brackets_and_url() {
        let l = plan("看 [文档](https://example.com/a(b)) 这里\n");
        assert_eq!(l.text, "看 文档 这里");
    }

    #[test]
    fn link_with_title_stripped() {
        let l = plan("[x](y \"标题\")\n");
        assert_eq!(l.text, "x");
    }

    #[test]
    fn unclosed_link_keeps_url_as_text() {
        // 用户正在输入时 `](` 常常没闭合。此时 URL 必须当普通文字显示，
        // 否则屏幕上会凭空少一段字符 —— 用户看着都觉得「我明明打了字」。
        let l = plan("[x](htt\n");
        assert!(l.text.contains("htt"), "got {:?}", l.text);
    }

    #[test]
    fn image_alt_is_the_visible_text() {
        let l = plan("![替代文字](a.png)\n");
        assert_eq!(l.text, "替代文字");
    }

    #[test]
    fn strikethrough_stripped() {
        let l = plan("~~删掉~~\n");
        assert_eq!(l.text, "删掉");
    }

    #[test]
    fn list_bullet_is_not_in_the_text() {
        // bullet 若进文本流，光标就会停在圆点中间
        let l = plan("- 项目\n");
        assert_eq!(l.text, "项目");
        assert_eq!(l.indents, vec![IndentMark::Bullet]);
        assert!(l.indent_px > 0.0);
    }

    #[test]
    fn ordered_list_marker_is_drawn_not_typed() {
        let l = plan("1. 第一\n");
        assert_eq!(l.text, "第一");
        assert!(
            l.indents.iter().any(|i| matches!(i, IndentMark::Ordered { text } if text.starts_with('1'))),
            "got {:?}",
            l.indents
        );
    }

    #[test]
    fn task_list_checkbox_is_drawn_not_typed() {
        let l = plan("- [x] 完成\n");
        assert_eq!(l.text, "完成");
        assert_eq!(l.indents, vec![IndentMark::Checkbox { checked: true }]);
    }

    #[test]
    fn nested_list_indents_more_than_a_flat_one() {
        // 注意：缩进 2 格的 `- x`（不足 4 格）仍是**顶层**列表，
        // 真正嵌套要靠前一行建立父列表。所以这里用两行的文档来比。
        let p = params();
        let src = "- 外层\n  - 内层\n";
        let doc = antheia_markdown::parse(src);
        let lay = layout_document(src, &doc, &params(), None, false);
        // 3 = 两行 + 末尾换行之后那条空行（光标要能停在那儿）
        assert_eq!(lay.lines.len(), 3, "got {}", lay.lines.len());
        assert_eq!(lay.lines[0].indent_px, p.list_indent);
        assert_eq!(lay.lines[1].indent_px, p.list_indent * 2.0, "内层应缩进两级");
        assert_eq!(lay.lines[1].text, "内层");
    }

    #[test]
    fn quote_bar_indents_and_hides_gt() {
        let l = plan("> 引用\n");
        assert_eq!(l.text, "引用");
        assert_eq!(l.indents, vec![IndentMark::QuoteBar]);
    }

    #[test]
    fn quote_containing_list_keeps_both_indents() {
        let l = plan("> - 项目\n");
        assert_eq!(l.text, "项目");
        assert!(l.indents.contains(&IndentMark::QuoteBar), "got {:?}", l.indents);
        assert!(l.indents.contains(&IndentMark::Bullet), "got {:?}", l.indents);
    }

    #[test]
    fn thematic_break_renders_empty_with_a_rule() {
        let l = plan("---\n");
        assert_eq!(l.text, "");
        assert_eq!(l.decorations, vec![Decoration::HorizontalRule]);
    }

    // ══════════════════════════════════════ 激活态 ══════════════════════════════

    #[test]
    fn active_block_shows_its_markers() {
        let l = plan_active("# 标题\n");
        assert_eq!(l.text, "# 标题");
        assert!(l.gaps.is_empty(), "激活时不该有 gap");
    }

    #[test]
    fn inactive_block_still_hides_markers_when_another_block_is_active() {
        let src = "# 一\n\n# 二\n";
        let doc = antheia_markdown::parse(src);
        let lay = layout_document(src, &doc, &params(), Some(0), false);
        assert!(lay.lines[0].text.starts_with('#'), "激活块应显示标记");
        let second = lay.lines.iter().find(|l| l.text.contains("二")).unwrap();
        assert_eq!(second.text, "二", "非激活块必须仍然隐藏标记");
    }

    // ══════════════════════════════════════ 代码块 ══════════════════════════════

    #[test]
    fn fenced_code_lines_have_real_source_ranges() {
        // 围栏行也要有真实 src —— 用户经常去改 ```rust 里的语言名
        let src = "```rust\nfn main() {}\n```\n";
        let doc = antheia_markdown::parse(src);
        let lay = layout_document(src, &doc, &params(), None, false);
        // 4 = 三个围栏行 + 末尾空行
        assert_eq!(lay.lines.len(), 4, "got {}", lay.lines.len());
        for l in &lay.lines {
            assert!(src.get(l.src.clone()).is_some(), "bad range {:?}", l.src);
        }
        assert!(lay.lines[1].text.contains("fn main"), "got {:?}", lay.lines[1].text);
        // 围栏行未激活时是空的
        assert_eq!(lay.lines[0].text, "");
        assert_eq!(lay.lines[2].text, "");
    }

    #[test]
    fn code_block_lines_keep_their_exact_content() {
        let src = "```\n  缩进保留\n\ttab 保留\n```\n";
        let doc = antheia_markdown::parse(src);
        let lay = layout_document(src, &doc, &params(), None, false);
        assert_eq!(lay.lines[1].text, "  缩进保留");
        assert_eq!(lay.lines[2].text, "\ttab 保留");
    }

    #[test]
    fn code_line_text_matches_its_source_slice() {
        // 不变量：字面量行的 text 必须逐字节等于 src 的对应切片
        let src = "```py\nif x:\n    pass\n```\n";
        let doc = antheia_markdown::parse(src);
        let lay = layout_document(src, &doc, &params(), None, false);
        for l in &lay.lines {
            if l.text.is_empty() {
                continue;
            }
            assert_eq!(&src[l.src.start..l.src.end], l.text, "mismatch at {:?}", l.src);
        }
    }

    // ══════════════════════════════════════ runs 不变量 ══════════════════════════════

    #[test]
    fn runs_always_cover_the_whole_text() {
        // gpui 那边少一段不会报错，只会安静地少画几个字节 —— 必须在自测里堵住
        for src in [
            "# 标题\n", "普通\n", "- **粗** 项\n", "> `code` 引用\n",
            "a [l](u) b ~~s~~ c\n", "![img](p.png)\n",
            "中文**加粗**中文*斜体*中文\n", "\n", "   \n",
            "**\n", "*\n", "~~\n", "`\n", "$$\n",
        ] {
            let doc = antheia_markdown::parse(src);
            let lay = layout_document(src, &doc, &params(), None, false);
            for l in &lay.lines {
                let covered: usize = l.runs.iter().map(|r| r.len).sum();
                assert_eq!(covered, l.text.len(), "src={:?} runs={:?}", src, l.runs);
            }
        }
    }

    #[test]
    fn no_empty_runs_are_emitted() {
        // 空 run 会让 gpui 的 shape 走一遍无意义的循环
        let src = "- **a** b\n";
        let doc = antheia_markdown::parse(src);
        let lay = layout_document(src, &doc, &params(), None, false);
        for l in &lay.lines {
            for r in &l.runs {
                assert!(r.len > 0, "empty run in {:?}", l.runs);
            }
        }
    }

    // ══════════════════════════════════════ 坐标映射 ══════════════════════════════

    /// 坐标映射的往返不变量：`text_index(src_index(i)) == i`。
    /// 这条不成立，光标就会在某些字符上「跳」或「卡住」。
    fn check_roundtrip(l: &LinePlan) {
        for i in 0..=l.text.len() {
            if !l.text.is_char_boundary(i) {
                continue;
            }
            let s = l.src_index(i);
            assert_eq!(l.text_index(s), i, "src={:?} i={} plan={:?}", l.src, i, l);
        }
    }

    /// 逐字符（而不是逐字节）检查映射单调且落在边界上。
    fn check_char_positions(l: &LinePlan, src: &str) {
        let mut prev = None;
        for (ci, _) in l.text.char_indices() {
            let s = l.src_index(ci);
            assert!(src.is_char_boundary(s), "text char {} -> src {} splits a char", ci, s);
            if let Some(p) = prev {
                assert!(s > p, "not increasing at text char {}", ci);
            }
            prev = Some(s);
        }
    }

    #[test]
    fn index_roundtrip_holds_for_many_documents() {
        let docs = [
            "# 标题\n",
            "普通段落\n",
            "- **粗** 项\n",
            "> 引用 `code`\n",
            "a [l](u) b ~~s~~ c\n",
            "中文**加粗**继续\n",
            "1. one\n2. two\n",
            "- [ ] todo\n- [x] done\n",
            "![img](p.png)\n",
            "行尾两空格  \n",
            "no markers at all\n",
        ];
        for src in docs {
            let doc = antheia_markdown::parse(src);
            let lay = layout_document(src, &doc, &params(), None, false);
            for l in &lay.lines {
                check_roundtrip(l);
            }
        }
    }

    #[test]
    fn line_start_maps_to_text_index_zero() {
        for src in ["# 标题\n", "- 项\n", "> 引用\n", "普通\n"] {
            let l = plan(src);
            assert_eq!(l.text_index(l.src.start), 0, "src={:?}", src);
        }
    }

    #[test]
    fn text_index_inside_a_marker_snaps_to_the_content_boundary() {
        // `# 标题`：gap 是 0..2。落在 gap 里的偏移一律映射到 text 的 0。
        let l = plan("# 标题\n");
        assert!(l.is_marker(1), "offset 1 should be inside the marker");
        assert_eq!(l.text_index(0), 0);
        assert_eq!(l.text_index(1), 0, "gap 内部必须吸附到边界");
        assert_eq!(l.text_index(2), 0);
    }

    #[test]
    fn marker_interior_is_detected() {
        let l = plan("**粗**\n");
        assert!(l.is_marker(1));
        assert!(!l.is_marker(0), "gap 起点算内容边界");
        assert!(!l.is_marker(2), "gap 终点算内容边界");
    }

    #[test]
    fn adjacent_text_positions_map_to_distinct_source_positions() {
        // 若两个相邻的字符映射到同一个源码偏移，光标按右键会「卡住」。
        let l = plan("a **b** c\n");
        let mut prev = None;
        for i in 0..=l.text.len() {
            if !l.text.is_char_boundary(i) {
                continue;
            }
            let s = l.src_index(i);
            if let Some(p) = prev {
                assert!(s > p, "not strictly increasing at {}: {} then {}", i, p, s);
            }
            prev = Some(s);
        }
    }

    #[test]
    fn src_index_is_monotonically_increasing() {
        let l = plan("a **b** `c` [d](e)\n");
        let mut prev = 0usize;
        for i in 0..=l.text.len() {
            if !l.text.is_char_boundary(i) {
                continue;
            }
            let s = l.src_index(i);
            assert!(s >= prev, "went backwards at {}: {} then {}", i, prev, s);
            prev = s;
        }
    }

    #[test]
    fn editing_at_a_snapped_position_never_lands_inside_a_marker() {
        // 在每个可停靠的文本位置反查源码偏移，都必须落在内容里而不是标记里。
        for src in ["# 标题\n", "a **b** c\n", "- `x`\n", "> **y**\n", "![i](p)\n"] {
            let l = plan(src);
            for i in 0..=l.text.len() {
                if !l.text.is_char_boundary(i) {
                    continue;
                }
                let s = l.src_index(i);
                assert!(!l.is_marker(s), "src={:?} text_idx={} -> src={} inside marker", src, i, s);
            }
        }
    }

    #[test]
    fn snap_out_of_gaps_pulls_any_position_inside_a_marker_back_to_its_start() {
        // 含两端：`text_index` 把 gap 的两端映射到同一个文本位置，
        // 所以吸附到起点在文本坐标上等价，但只有一种实现才不会出歧义。
        let l = plan("# 标题\n");
        assert_eq!(l.snap_out_of_gaps(0), 0);
        assert_eq!(l.snap_out_of_gaps(1), 0);
        assert_eq!(l.snap_out_of_gaps(2), 0);
        assert_eq!(l.snap_out_of_gaps(3), 3, "内容区不受影响");
    }

    #[test]
    fn cjk_offsets_are_bytes_but_never_split_a_character() {
        // 汉字 3 字节。整套坐标系是**字节**，但任何可停靠的位置
        // 都必须落在字符边界上 —— 否则光标会插进汉字中间，
        // 屏幕上表现为「半个字」。
        //
        // 注意不是每个字节偏移都是字符边界（汉字中间的字节不是），
        // 所以这里遍历的是「字符边界」而不是「所有字节」。
        let src = "中文**加粗**结束\n";
        let l = plan(src);
        assert_eq!(l.text, "中文加粗结束");
        let mut checked = 0;
        for i in 0..=l.text.len() {
            if !l.text.is_char_boundary(i) {
                continue;
            }
            let s = l.src_index(i);
            assert!(src.is_char_boundary(s), "text {} -> src {} splits a character", i, s);
            checked += 1;
        }
        check_char_positions(&l, src);
        // 6 个汉字 = 6 个起点 + 1 个末尾位置
        assert_eq!(checked, 7, "should have visited every char boundary");
        check_roundtrip(&l);
    }

    #[test]
    fn gaps_are_sorted_and_disjoint() {
        for src in ["a **b** `c` ~~d~~ [e](f)\n", "**a** and **b** and `c`\n"] {
            let l = plan(src);
            let mut prev_end = 0;
            for g in &l.gaps {
                assert!(g.src.start >= prev_end, "gap overlap in {:?}", l.gaps);
                assert!(g.src.start < g.src.end, "empty gap {:?}", g);
                prev_end = g.src.end;
            }
        }
    }

    #[test]
    fn gap_at_is_exactly_the_text_index_of_the_gap_start() {
        // gap.at 必须是 gap 起点在 text 里的位置。这里错一位，
        // 整张映射表就系统性偏移，光标会「整体偏一个字符」。
        for src in [
            "a **b** c\n", "# t\n", "- **x**\n", "> `y` z\n",
            "a `b` `c` d\n", "**a** and **b**\n", "![i](p) x\n",
        ] {
            let l = plan(src);
            for g in &l.gaps {
                assert_eq!(
                    l.text_index(g.src.start), g.at,
                    "src={:?} gap={:?} at={}", src, g.src, g.at
                );
            }
        }
    }

    // ══════════════════════════════════════ 块定位 ══════════════════════════════

    #[test]
    fn line_at_finds_the_right_logical_line() {
        // 「第一行」= 3 个汉字 = 9 字节
        let src = "第一行\n第二行\n第三行\n";
        let doc = antheia_markdown::parse(src);
        let lay = layout_document(src, &doc, &params(), None, false);
        // 4 = 三行 + 末尾空行
        assert_eq!(lay.lines.len(), 4, "got {}", lay.lines.len());
        assert_eq!(lay.line_at(0), Some(0));
        assert_eq!(lay.line_at(5), Some(0), "5 仍在第一行内");
        assert_eq!(lay.line_at(12), Some(1), "第二行内");
        assert_eq!(lay.line_at(21), Some(2), "第三行内");
    }

    #[test]
    fn layout_lines_are_ordered_and_never_overlap() {
        // 行区间不含行尾 `\n`，所以相邻两行之间允许 1 字节的换行间隙，
        // 但不能重叠、不能乱序。
        let src = "# 标题\n\n段落\n\n- a\n- b\n\n> 引\n\n```rs\nx\n```\n\n尾\n";
        let doc = antheia_markdown::parse(src);
        let lay = layout_document(src, &doc, &params(), None, false);
        let mut prev_end = 0usize;
        for l in &lay.lines {
            assert!(l.src.start >= prev_end, "overlap: {:?} after {}", l.src, prev_end);
            assert!(src.get(l.src.clone()).is_some(), "invalid range {:?}", l.src);
            prev_end = l.src.end;
        }
        // 每行的 text 必须等于它 src 切片去掉标记后的结果 —— 用反向验证：
        // 没有任何文本字节被凭空制造或丢弃。
        for l in &lay.lines {
            let src_bytes = &src[l.src.start..l.src.end];
            let removed: usize = l.gaps.iter().map(|g| g.src.len()).sum();
            let kept: usize = src_bytes.len() - removed;
            assert_eq!(kept, l.text.len(), "kept bytes mismatch for {:?}", l.src);
        }
    }

    #[test]
    fn degenerate_input_never_panics() {
        for src in [
            "", "\n", "\n\n", "#", "# ", "#" .repeat(80).as_str(), "- ", ">", "> > > x",
            "**", "*", "~~", "`", "$", "[]()", "![](", "a **b", "|a|b|", "```", "~~~\n",
            "\t\t", "   \n  \n", "- [ ]", "1.", "[a](", "$x",
        ] {
            let doc = antheia_markdown::parse(src);
            let lay = layout_document(src, &doc, &params(), None, false);
            for l in &lay.lines {
                let covered: usize = l.runs.iter().map(|r| r.len).sum();
                assert_eq!(covered, l.text.len(), "src={:?}", src);
                check_roundtrip(l);
            }
        }
    }

    #[test]
    fn is_blank_detects_whitespace_only() {
        assert!(is_blank(""));
        assert!(is_blank("   "));
        assert!(is_blank("\t\n"));
        assert!(!is_blank("x"));
    }
}

/// 代码围栏在 WYSIWYG 里必须隐藏（否则屏幕上冒出 ```rust）。
///
/// 曾经怀疑过围栏没隐藏、其实不是：那一行是空的，块底色还在，
/// 于是顶部多出一条空白色带，看着像没藏住。真正的判据是
/// 「隐藏的行整行都是 gap」。
#[test]
fn code_fences_are_hidden_and_marked_as_hidden() {
    let text = "para\n\n```rust\nfn main() {}\n```\n\ntail\n";
    let p = LayoutParams::default();
    let blocks = antheia_markdown::parse(text);
    let lay = layout_document(text, &blocks, &p, None, false);

    let fences: Vec<&LinePlan> = lay
        .lines
        .iter()
        .filter(|l| {
            l.gaps.iter().any(|g| g.src.start == l.src.start && g.src.end == l.src.end)
        })
        .collect();
    assert_eq!(fences.len(), 2, "两行围栏都应被整行 gap 掉");
    for f in &fences {
        assert!(f.text.is_empty(), "围栏行不应有可见文字: {:?}", f.text);
        assert!(
            f.gaps.iter().any(|g| g.src.start == f.src.start && g.src.end == f.src.end),
            "整行都应是 gap，绘制层才能判定它被隐藏"
        );
    }
    // 代码内容行不受影响
    let body = lay.lines.iter().find(|l| l.text == "fn main() {}").expect("代码行");
    assert!(body.gaps.is_empty(), "代码内容行不该有 gap");
    assert!(matches!(body.decorations[0], Decoration::BlockBackground { .. }));
}

#[cfg(test)]
mod table_tests {
    use super::*;

    fn p() -> LayoutParams {
        LayoutParams::default()
    }

    const T: &str = "| 名称 | 数量 | 单价 |\n| --- | ---: | :---: |\n| 苹果 | 3 | 2.50 |\n";

    /// 表格行必须产出单元格，且文字是各单元格拼接（不含 `|` 与空格）
    #[test]
    fn table_rows_produce_cells() {
        let lay = layout_document(T, &antheia_markdown::parse(T), &p(), None, false);
        let header = lay.lines.iter().find(|l| l.table.as_ref().is_some_and(|t| t.header))
            .expect("应有表头行");
        let spec = header.table.as_ref().unwrap();
        assert_eq!(header.cells.len(), 3, "表头应有 3 个单元格");
        let texts: Vec<&str> = header.cells.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, vec!["名称", "数量", "单价"]);
        assert_eq!(header.text, "名称数量单价", "行文字就是单元格拼接");
        assert!(!spec.delimiter);
    }

    /// 分隔行在 WYSIWYG 里不显示，但仍要占一行给光标
    #[test]
    fn delimiter_row_is_hidden_but_still_present() {
        let lay = layout_document(T, &antheia_markdown::parse(T), &p(), None, false);
        let delim = lay.lines.iter().find(|l| l.table.as_ref().is_some_and(|t| t.delimiter))
            .expect("分隔行不能消失，光标要能停在上面");
        assert!(delim.text.is_empty(), "分隔行不显示任何文字");
        // 表头行占 29 字节（汉字各 3 字节），分隔行从这里开始
        assert_eq!(delim.src.start, 29, "分隔行的源码区间要正确");
    }

    /// 单元格两侧的空格与 `|` 必须落在 gaps 里，
    /// 否则光标会停到 `|` 中间，或者打字插到竖线后面
    #[test]
    fn pipes_and_padding_are_gaps() {
        let lay = layout_document(T, &antheia_markdown::parse(T), &p(), None, false);
        let header = lay.lines.iter().find(|l| l.table.as_ref().is_some_and(|t| t.header)).unwrap();
        // "| 名称 | 数量 | 单价 |"
        //  0123456789...
        // "|"=0, " "=1, 名称=2..5, " "=5, "|"=6 ...
        let first = &header.cells[0];
        // 「名称」是 2 个汉字 = 6 字节，所以是 2..8
        assert_eq!(first.src, 2..8, "单元格内容区间应剥掉两侧空格");
        // 不变量：吸附之后光标**绝不能停在不显示的内容里**
        // （否则会打到一个看不见的 `|` 或空格上，光标看着像错位）
        for off in 0..=header.src.end {
            let snapped = header.snap_out_of_gaps(off);
            assert!(
                !header.is_marker(snapped),
                "偏移 {off} 吸附到 {snapped} 后仍落在隐藏内容里"
            );
        }
        // `|` 与空格确实被记成了 gap
        assert!(header.gaps.iter().any(|g| g.src.contains(&0)), "行首的 | 应是 gap");
        assert!(header.gaps.iter().any(|g| g.src.contains(&1)), "竖线后的空格应是 gap");
    }

    /// 字节映射：文本下标 ↔ 源码偏移，在表格行上也必须对得上
    #[test]
    fn text_index_and_src_index_agree_on_table_rows() {
        let lay = layout_document(T, &antheia_markdown::parse(T), &p(), None, false);
        let header = lay.lines.iter().find(|l| l.table.as_ref().is_some_and(|t| t.header)).unwrap();
        for cell in &header.cells {
            for (i, _) in cell.text.char_indices() {
                let text_idx = cell.text_at + i;
                let src_off = header.src_index(text_idx);
                assert_eq!(
                    header.text_index(src_off), text_idx,
                    "表格行里 text_index/src_index 必须往返一致"
                );
            }
        }
    }

    /// 对齐信息要从分隔行传到每一行
    #[test]
    fn alignment_propagates_to_every_row() {
        let lay = layout_document(T, &antheia_markdown::parse(T), &p(), None, false);
        for l in lay.lines.iter().filter(|l| l.table.is_some()) {
            let a = &l.table.as_ref().unwrap().align;
            assert_eq!(a.len(), 3, "每行都要带 3 列对齐信息");
            assert_eq!(a[1], Align::Right, "第二列是右对齐");
            assert_eq!(a[2], Align::Center, "第三列是居中");
        }
    }

    /// 表格之外的行不能被误判成表格
    #[test]
    fn normal_lines_have_no_cells() {
        let text = "para\n\n# h\n\n- item\n";
        let lay = layout_document(text, &antheia_markdown::parse(text), &p(), None, false);
        for l in &lay.lines {
            assert!(l.cells.is_empty(), "普通行不该有单元格: {:?}", l.src);
            assert!(l.table.is_none(), "普通行不该有表格信息: {:?}", l.src);
        }
    }
}

/// 为每条物理行挑出最合适的叶子。
///
/// 返回的下标指向 `leaves`，`None` 表示这条行没有块认领。
///
/// 「最合适」= 引号/列表层级最深，同层级取源码区间更小的（更具体）。
/// 这个判据和原来逐行扫描时完全一致，只是把「对每行扫全部叶子」
/// 换成「对每个叶子只看它覆盖的行」，复杂度从 O(行×叶) 降到 O(Σ叶跨度)。
fn assign_leaves_to_lines<'a>(
    leaves: &'a [Leaf<'a>],
    phys: &[(Range<usize>, &str)],
    src: &str,
) -> Vec<Option<&'a Leaf<'a>>> {
    let n = phys.len();
    let mut best: Vec<Option<&Leaf>> = vec![None; n];
    if n == 0 {
        return best;
    }
    // 物理行的起点和终点都是升序的（按 `\n` 切分），可以二分
    let starts: Vec<usize> = phys.iter().map(|(r, _)| r.start).collect();
    let ends: Vec<usize> = phys.iter().map(|(r, _)| r.end).collect();

    for leaf in leaves {
        let b = &leaf.block.src;
        let (lo, hi) = if b.start == b.end {
            // 空块只可能认领包含 b.start 的那一条
            match phys.iter().position(|(r, _)| leaf.covers(r, src)) {
                Some(i) => (i, i + 1),
                None => continue,
            }
        } else {
            // covers() 的判据是「两端都伸进对方内部」：
            //   b.start < line.end  且  line.start < b.end
            // 两个数组都升序，于是各自二分出界。
            let lo = ends.partition_point(|e| *e <= b.start);
            let hi = starts.partition_point(|s| *s < b.end);
            if lo >= hi {
                continue;
            }
            (lo, hi)
        };
        let key = leaf_key(leaf);
        for i in lo..hi {
            // 仍然用 covers() 兜一层：二分给出的是**超集**，
            // 真正的判据以 covers 为准，行为和原来逐行扫描完全一致。
            if !leaf.covers(&phys[i].0, src) {
                continue;
            }
            // 注意是 `>=` 而不是 `>`：原来的 `max_by_key` 在并列时
            // 取**最后一个**最大值，这里要保持同样的行为。
            // 写成 `>` 的话，嵌套列表会挑中外层项 ——
            // 因为内层项先被扫到（层级更深、key 更大），
            // 外层后扫到却不满足「更大」，内层就被丢掉了。
            if best[i].is_none_or(|cur| key >= leaf_key(cur)) {
                best[i] = Some(leaf);
            }
        }
    }
    best
}

/// 叶子块的「具体程度」：层级越深越具体，同层级区间越小越具体。
fn leaf_key(lf: &Leaf) -> (usize, usize) {
    (
        lf.ctx.quote_depth as usize + lf.ctx.list_depth as usize,
        // 同深度时取区间更小的（更具体）
        usize::MAX - (lf.block.src.end.saturating_sub(lf.block.src.start)),
    )
}

#[cfg(test)]
mod thematic_break_tests {
    use super::*;

    /// `---` 与 `***` 都是分隔线，都要有横线装饰。
    /// 以前 `line_is_hidden` 把装饰一起跳掉了，分隔线根本不显示。
    #[test]
    fn both_thematic_break_forms_get_the_rule() {
        for src in ["a\n\n---\n\nb\n", "a\n\n***\n\nb\n", "a\n\n___\n\nb\n"] {
            let lay = layout_document(src, &antheia_markdown::parse(src), &LayoutParams::default(), None, false);
            let rules = lay
                .lines
                .iter()
                .filter(|l| l.decorations.contains(&Decoration::HorizontalRule))
                .count();
            assert_eq!(rules, 1, "{src:?} 应有 1 条横线，实际 {rules}");
            // 分隔线本身不显示文字
            let br = lay
                .lines
                .iter()
                .find(|l| l.decorations.contains(&Decoration::HorizontalRule))
                .unwrap();
            assert!(br.text.is_empty(), "{src:?} 分隔线不应有可见文字，实际 {:?}", br.text);
        }
    }

    /// 激活块里的分隔线也要有横线（marker 可见时同样如此）
    #[test]
    fn rule_present_even_when_the_block_is_active() {
        let src = "---\n";
        let lay = layout_document(src, &antheia_markdown::parse(src), &LayoutParams::default(), Some(0), false);
        assert!(
            lay.lines[0].decorations.contains(&Decoration::HorizontalRule),
            "激活块里的分隔线也要画"
        );
    }
}
