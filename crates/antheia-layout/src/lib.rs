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

use antheia_markdown::{Align, Block, BlockKind, CalloutKind, Doc, InlineSpan, InlineStyle};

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
    pub fn new(
        font_size: f32,
        line_height_ratio: f32,
        ascent_ratio: f32,
        descent_ratio: f32,
    ) -> Self {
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
    /// 脚注定义行首的 `[^id]: `。渲染层画一个上标数字。
    FootnoteMark,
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
    /// 脚注：正文里的 `[^1]` 引用，以及文末脚注区的定义。
    ///
    /// 单独一种，是为了让渲染层能把它画成「上标小字 + 强调色」——
    /// 用 `Plain` 的话它就和正文一样大，看不出可以点击跳转。
    Footnote,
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
    BlockBackground {
        radius: f32,
    },
    MathBackground,
    /// 隐藏的起始围栏占用原行高度，用于显示语言名。
    CodeLanguage(String),
    QuoteBackground,
    CalloutBackground(CalloutKind),
    CalloutTitle(CalloutKind),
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
    /// 本行是不是任务列表项，以及它勾没勾。
    ///
    /// `None` = 不是任务行。
    ///
    /// ## 为什么不能从 `indents` 里读
    ///
    /// `indents` 只在**标记隐藏**时才生成（见下面「标记露出来的时候，
    /// 装饰就不画」那段）—— 光标所在行是源码态，`indents` 永远是空的。
    /// 而「已勾选的任务整行文字压暗」这件事跟标记露不露没关系：光标
    /// 停在一条已完成的 todo 上时，它照样该是灰的。
    ///
    /// 早先 `build_runs` 就是从 `indents` 判断的，于是出现「用鼠标点
    /// 勾选框，点完光标还在那一行，文字不变灰」—— 因为点完光标就落在
    /// 那一行，`indents` 空了，灰也跟着没了。
    ///
    /// 这个字段与显示模式无关，任何一行都填得出来。
    pub task_checked: Option<bool>,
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
        src_off
            .saturating_sub(self.src.start)
            .saturating_sub(removed)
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
        self.gaps
            .iter()
            .any(|g| src_off > g.src.start && src_off < g.src.end)
    }

    /// 把可能落在标记里的偏移拉到最近的**内容**边界。
    /// 插入文字前必须先过这一关，否则会插到 `**` 中间去。
    ///
    /// ## 为什么吸附到 gap **之后**，不是之前
    ///
    /// 用户报的「换行之后会把那一行最后一个字带上」根因就在这里。
    ///
    /// 设源码是 `普通**加粗**文字`，`**` 的 gap 是 `14..16`。
    /// 光标落在 14（`**` 起点、也是 `粗` 之后）时，位置**看着**
    /// 合法 —— 它就在「粗」后面 —— 但源码里这里粗体还没闭合。
    /// 在 14 处插入换行得到（上一行缺一个 `**`）：
    ///
    /// ```text
    /// 普通**加粗
    /// **文字
    /// ```
    ///
    /// 上一行的 `**` 没闭合，渲染时两个星号**凭空出现**，而本该在
    /// 上一行结尾的「粗」看起来像是被推到了新行 —— 用户描述成
    /// 「把最后一个字带上」。
    ///
    /// 吸附到 `g.src.end`（16）则得到 `普通**加粗**` + 换行 + `文字`，
    /// 格式完整、视觉上没有任何东西移动。
    ///
    /// 对**开头**标记同理：`**加粗**` 的起点 gap 是 `0..2`，光标在
    /// 0 或 1 时吸附到 2，落进粗体内容里，而不是停在标记之前。
    ///
    /// 两端都吸附到**右端**，规则单一：光标永远停在「刚过完一个标记」
    /// 的位置，也就是内容真正开始／结束的地方。
    pub fn snap_out_of_gaps(&self, src_off: usize) -> usize {
        for g in &self.gaps {
            if src_off >= g.src.start && src_off <= g.src.end {
                // 表格分隔线的间隙两侧都是**内容**（相邻两个格子）：
                // 一律吸到右端会把光标跨进下一格 —— 用户在中间格末尾
                // 按 Delete，删掉的是隔壁格的字（用户报的 bug）。
                // 吸到**更近**的一侧：靠左端就留在本格，靠右端才进邻格。
                if self.table.is_some() {
                    let left_dist = src_off - g.src.start;
                    let right_dist = g.src.end - src_off;
                    return if left_dist <= right_dist { g.src.start } else { g.src.end };
                }
                return g.src.end;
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
#[derive(Clone, Copy, Debug, PartialEq)]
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
                (
                    self.body_size * self.heading_scale[i],
                    (self.line_height * 0.82).max(1.15),
                )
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

// ═══════════════════════════════════════════════════════════════
//  增量排版 —— 复用单位与身份
//
//  全量排版的瓶颈是 `plan_lines`（20000 行约 7ms），代价几乎全在
//  「把每一行重新算一遍」。省时间的唯一办法是**少排版行**，不是少分配
//  —— 所以复用单位必须能整体**搬走**，而不是克隆一份。
//
//  复用单位叫「排版单元」（[`UnitSpan`]）：文档里连续的一段物理行，
//  归属同一个顶层块。判断「能不能原样搬走」靠内容寻址的 [`BlockId`]：
//  内容没变 → 同一个 id → 排版结果一字不差。
// ═══════════════════════════════════════════════════════════════

/// 排版单元的稳定身份 —— **内容寻址**。
///
/// 键 = (块类型, 单元文本, marker 模式, 排版参数, **解析结果的结构指纹**)。
///
/// 前四项决定「源码是什么」，指纹决定「解析成了什么」，两者都要：
/// Markdown 的块结构是**上下文相关**的 —— 同一个 `[a]`，文档别处有没有
/// `[a]: url` 会决定它是链接还是字面文字。文本没变、解析变了，只哈希文本
/// 就会错误复用一份旧排版。指纹取自解析后的节点与行内片段，解析一变就变。
///
/// 双 64 位 + 两个不同种子：128 位下碰撞概率可忽略；真撞了也只是按 miss
/// 处理（多排一次），不会排错。
/// （`Hash` 是给调用方当 `HashMap` 键用的 —— 本 crate 内部只用 `==`。）
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct BlockId(pub u64, pub u64);

/// 一个**排版单元**：文档里连续的一段物理行，归属同一个顶层块
/// （或不属于任何块 —— 例如段落之间、文末的那条空行）。
///
/// 边界由**全局物理行划分**决定，而不是 `Block::src`。后者不保证与行对齐：
/// 代码块的 `src` 不含尾换行，紧跟其后的 `Blank` 块起点会落在行中间
/// （`"```\n\n"` 里 `Blank` 是 `22..24`，而 `22` 正是上一行的换行符位置）。
/// 按块文本重新切行会凭空多算出行，几何层立刻对不上。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnitSpan {
    pub id: BlockId,
    /// **只看内容**的身份：与 `id` 同一套指纹，但不含标记可见性（`mode`）
    /// 与光标分量。
    ///
    /// `id` 必须带这两样（否则增量复用会复用到错误的可见性，见 `unit_id`），
    /// 但上层「按内容记住的东西」不能跟着光标变：表格列宽早先按 `id` 存，
    /// 光标一进表格 id 就变 → 列宽缓存 miss → 按露出标记后的文字重新量宽
    /// → 整张表横向跳；用户拖好的列宽也只存在「光标在表里」那个 id 下，
    /// 光标一离开就丢（STABILITY R4）。这类缓存一律用 `content_id`。
    pub content_id: BlockId,
    /// 单元第一行的绝对字节起点
    pub src_start: usize,
    /// 单元覆盖的字节数（含行间 `\n`，不含末行之后的 `\n`）
    pub byte_len: usize,
    /// 在 `Layout::lines` 里的起始下标
    pub line_start: usize,
    pub line_count: usize,
    /// 归属的顶层块下标；不属于任何块时为 `usize::MAX`
    pub owner: usize,
    /// 该单元的 marker 可见性
    pub mode: MarkerMode,
}

/// 整篇文档的排版结果。
#[derive(Clone, Debug, Default)]
pub struct Layout {
    /// 逻辑行（= 源码行）的排版计划
    pub lines: Vec<LinePlan>,
    /// 与 `lines` 对齐的单元表 —— 增量排版的复用索引。
    /// `Layout::default()` 时为空，增量路径会因此退化成全量，仍然正确。
    pub units: Vec<UnitSpan>,
    /// 生成这份 `Layout` 时的源码字节数。增量路径用它算「尾部平移了多少」。
    pub src_len: usize,
    /// 生成这份 `Layout` 时文档的**顶层块数**。
    ///
    /// 增量快路径（[`try_patch_dirty_block`]）的安全网：块数变了就说明
    /// 块结构真的动过，「只有第 i 个块变了」这个前提不成立，必须退出。
    pub block_count: usize,
    /// 生成这份 `Layout` 时的排版参数指纹（[`params_id`]）。
    /// 参数一变所有 `BlockId` 都失效，快路径必须据此退出。
    pub params_id: (u64, u64),
}

/// 快速 64 位哈希（FxHash 风格）：**每 8 字节一次乘法**，不是逐字节。
///
/// 这里踩过一个坑：最初用逐字节的 FNV-1a，在 20000 行的文档上光哈希就
/// 吃掉 **4ms** —— 每次按键要哈希全部单元的文本与结构指纹（约 700KB），
/// 而 FNV 每字节一次乘法、乘法延迟 3 周期，字节一多就比排版本身还贵。
/// 换成每 8 字节一次乘法后这一段降到 0.3ms 量级。
///
/// **刻意不用 `std::collections::hash_map::DefaultHasher`**：它的输出不保证
/// 跨 Rust 版本/平台稳定，而 `BlockId` 是「内容的函数」，用固定算法才好推理，
/// 将来想落盘复用也不会因为换编译器而全量失效。
#[derive(Clone, Copy)]
struct Fx(u64);

impl Fx {
    const K: u64 = 0x517c_c1b7_2722_0a95;

    fn add(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(Self::K);
    }

    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for c in &mut chunks {
            self.add(u64::from_le_bytes([
                c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7],
            ]));
        }
        let rem = chunks.remainder();
        if !rem.is_empty() {
            let mut buf = [0u8; 8];
            buf[..rem.len()].copy_from_slice(rem);
            self.add(u64::from_le_bytes(buf));
        }
    }
}

/// 同时喂两个不同种子的哈希器，产出 128 位身份。
struct IdBuilder {
    a: Fx,
    b: Fx,
}

impl IdBuilder {
    fn new() -> Self {
        Self {
            a: Fx(0x9e37_79b9_7f4a_7c15),
            b: Fx(0xcbf2_9ce4_8422_2325),
        }
    }

    fn bytes(&mut self, s: &[u8]) {
        self.a.write(s);
        self.b.write(s);
    }
    fn u8(&mut self, v: u8) {
        self.a.add(v as u64);
        self.b.add(v as u64);
    }
    /// 16 位版。`InlineStyle::key()` 从 u8 涨到 u16 时要有对应入口，
    /// 否则调用方只能强转 —— 强转会丢掉高位，两种样式撞同一个指纹。
    fn u16(&mut self, v: u16) {
        self.a.add(v as u64);
        self.b.add(v as u64);
    }
    fn bool(&mut self, v: bool) {
        self.u8(v as u8);
    }
    fn usize(&mut self, v: usize) {
        self.a.add(v as u64);
        self.b.add(v as u64);
    }
    /// 带长度的字符串：避免 `"ab"+"c"` 与 `"a"+"bc"` 撞在一起。
    fn str(&mut self, s: &str) {
        self.usize(s.len());
        self.bytes(s.as_bytes());
    }
    /// f32 按**位**哈希：绕开 NaN / -0.0 的比较陷阱，且可复现。
    fn f32(&mut self, v: f32) {
        self.a.add(v.to_bits() as u64);
        self.b.add(v.to_bits() as u64);
    }
    fn finish(self) -> BlockId {
        BlockId(self.a.0, self.b.0)
    }
}

fn hash_kind(h: &mut IdBuilder, k: &BlockKind) {
    match k {
        BlockKind::Heading { level } => {
            h.u8(1);
            h.u8(*level);
        }
        BlockKind::Paragraph => h.u8(2),
        BlockKind::ListItem {
            depth,
            ordered,
            marker,
            checked,
        } => {
            h.u8(3);
            h.u8(*depth);
            h.bool(*ordered);
            h.str(marker);
            match checked {
                None => h.u8(0),
                Some(v) => {
                    h.u8(1);
                    h.bool(*v);
                }
            }
        }
        BlockKind::Footnote { id } => {
            h.u8(9);
            // id 要进哈希：换一个脚注 id 就得换一行，否则编辑
            // `[^1]` → `[^2]` 时命中旧缓存，画出来的还是旧内容
            h.str(id);
        }
        BlockKind::Quote => h.u8(4),
        // 目录块的**内容**由本文所有标题决定，而标题一变哈希就得变 ——
        // 否则改一个标题名，目录条目还是旧的（`h.epoch` 兜住了这件事，
        // 这里只负责把类型本身区分开）。
        BlockKind::Toc => h.u8(13),
        BlockKind::CodeBlock {
            lang,
            fence,
            fence_len,
            closed,
            // chash 不进结构指纹：它由源码决定，源码已在指纹里
            ..
        } => {
            h.u8(5);
            match lang {
                None => h.u8(0),
                Some(l) => {
                    h.u8(1);
                    h.str(l);
                }
            }
            h.u8(*fence as u8);
            h.usize(*fence_len);
            h.bool(*closed);
        }
        BlockKind::Table { align, has_header } => {
            h.u8(6);
            h.bool(*has_header);
            h.usize(align.len());
            for a in align {
                h.u8(match a {
                    Align::None => 0,
                    Align::Left => 1,
                    Align::Center => 2,
                    Align::Right => 3,
                });
            }
        }
        BlockKind::MathBlock => h.u8(7),
        BlockKind::Mermaid => h.u8(8),
        BlockKind::ThematicBreak => h.u8(9),
        BlockKind::Html => h.u8(10),
        BlockKind::FrontMatter => h.u8(12),
        BlockKind::Blank => h.u8(11),
    }
}

/// 把**解析结果**（不是源码文本）喂进哈希器。
///
/// 这是「上下文相关解析」的安全网：源码一字未改但解析变了（例如别处新增
/// 一条链接引用定义），指纹就变，于是这个单元按 miss 处理、老老实实重排。
fn fingerprint(block: &Block, h: &mut IdBuilder) {
    hash_kind(h, &block.kind);
    h.u8(block.callout.map_or(0, |kind| kind as u8 + 1));
    h.usize(block.src.end.saturating_sub(block.src.start));
    h.usize(block.inlines.len());
    for sp in &block.inlines {
        h.usize(sp.src.end.saturating_sub(sp.src.start));
        h.u16(sp.style.key());
    }
    h.usize(block.rows.len());
    for row in &block.rows {
        h.bool(row.header);
        h.usize(row.cells.len());
        for cell in &row.cells {
            h.usize(cell.len());
            for sp in cell {
                h.usize(sp.src.end.saturating_sub(sp.src.start));
                h.u16(sp.style.key());
            }
        }
    }
    h.usize(block.children.len());
    for ch in &block.children {
        fingerprint(ch, h);
    }
}

/// 排版参数的指纹。**只算一次**，所有单元共用。
///
/// 15 个 `f32` 字段逐个哈希是 30 次混合运算；放到每个单元里算，
/// 20000 行的文档要白做四十多万次 —— 提到循环外是白捡的。
fn params_id(params: &LayoutParams) -> (u64, u64) {
    let mut h = IdBuilder::new();
    h.f32(params.content_width);
    h.f32(params.body_size);
    h.f32(params.line_height);
    h.f32(params.ascent_ratio);
    h.f32(params.descent_ratio);
    for s in params.heading_scale {
        h.f32(s);
    }
    h.f32(params.code_scale);
    h.f32(params.inline_code_scale);
    h.f32(params.list_indent);
    h.f32(params.quote_indent);
    h.f32(params.radius);
    (h.a.0, h.b.0)
}

/// 单元的**内容身份**（见 [`UnitSpan::content_id`]）：与 `unit_id` 同一套
/// 指纹，可见性固定按 `Hidden`、不带光标分量。全量与增量路径必须都走这里，
/// 否则同一内容会算出两个 content_id。
fn unit_content_id(block: Option<&Block>, text: &str, params_id: (u64, u64)) -> BlockId {
    unit_id(block, text, MarkerMode::Hidden, params_id, None)
}

/// 一个单元的完整身份。
fn unit_id(
    block: Option<&Block>,
    text: &str,
    mode: MarkerMode,
    params_id: (u64, u64),
    caret_in_unit: Option<u32>,
) -> BlockId {
    let mut h = IdBuilder::new();
    h.u8(match mode {
        MarkerMode::Hidden => 0,
        MarkerMode::Visible => 1,
        MarkerMode::All => 2,
    });
    // **光标落在本单元的第几行**（不在本单元则 None）。
    //
    // 必须进 id，否则 `try_update_in_place` 会按 id 相等直接复用旧行 ——
    // 而“单元级 mode 没变、每行可见性变了”这种情况（多行块内移动光标）
    // 正好 id 相等，于是复用了光标移动前的行，标记停在原处。
    // 不进 id 的话这条路径永远修不好：`plan_slice` 根本不会被调用。
    //
    // ⚠️ 这里存的是**光标落在哪个行内片段上**（片段序号），不是行号、
    // 也不是原始字节偏移。两个极端都不能用：
    //
    // - 只记「第几行」：同一行内左右移动光标算不出 id 变化，`**` 的
    //   可见性不更新，星号不跟着走。
    // - 记「原始字节偏移」：每打一个字 id 都变，于是 app 层按 id 存的
    //   **实测行高**每次按键都被丢掉、退回基线再顶回来 —— 用户看到
    //   「打字时光标附近轻微上下晃」。这是 `wrap_height_tests` 抓到的。
    //
    // 片段序号正好：它只在这两个时刻改变 —— 光标跨行、或跨行内片段。
    // 前者本来就要重排，后者本来就要改可见性；其余情况（在一段里
    // 顺次打字 / 左右移动）id 稳定，实测行高得以过继。
    match caret_in_unit {
        Some(seg) => {
            h.u8(1);
            h.usize(seg as usize);
        }
        None => h.u8(0),
    }
    match block {
        Some(b) => {
            h.u8(1);
            fingerprint(b, &mut h);
        }
        // 不属于任何块的合成空行单元
        None => h.u8(0),
    }
    h.str(text);
    h.usize(params_id.0 as usize);
    h.usize(params_id.1 as usize);
    h.finish()
}

/// 光标所在**行**在源码里的字节区间。
///
/// 为什么需要它：`active_block` 只到「块」这一级，而一个顶层块可以横跨
/// 很多行（多行引用、代码块、整张表格、软换行的段落）。只用块做判据的
/// 后果是**整块一起亮** —— 光标在引用的第一行，`>` 在每一行上都冒出来。
///
/// Obsidian 与 Typora 都是**只亮光标那一行**：光标移到别处，上一行的标记
/// 立刻收回去。这是「丝滑」观感的主要来源之一。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaretLine {
    /// 行首字节偏移
    pub start: usize,
    /// 行尾字节偏移（不含换行符）
    pub end: usize,
    /// 光标的**确切**字节偏移（在 `start..=end` 之内）。
    ///
    /// 与 `start` 分开：块首标记只关心「哪一行」（`start` 就够），
    /// 而行内标记（`**粗**` 的星号、反引号）关心「在这行的哪个位置」——
    /// 一行里常有多个行内片段，只有光标真正进入的那一个才该露标记。
    pub caret: usize,
}

impl CaretLine {
    /// 某条物理行是否就是光标所在的那一行。
    ///
    /// `line` 是这条物理行的字节区间。判据是**这一行的起点等于光标行的
    /// 起点** —— 比「区间是否相交」稳：`line_range` 算出来的 `end`
    /// 可能把行尾换行符包含进来（`> 甲\n` 的 trimmed 长度是 5，恰好等于
    /// 换行符的下标），用相交判断会让下一行也被算成光标行。
    ///
    /// 行起点是唯一的，所以这个判据不会误判，也不依赖 `end` 的精度。
    #[inline]
    fn is_line(&self, line: &Range<usize>) -> bool {
        line.start == self.start
    }
}

/// 光标压在这一行的第几个「行内片段」上。
///
/// 用来做 [`unit_id`] 的光标分量（见那里的说明）。**必须是纯函数**：
/// 全量与增量两条路都调它，算得不一样就会产生 id 分歧 —— 症状是
/// 复用出来的 id 与真实 id 不符，marker 可见性静默不更新。
///
/// 切法：拿这一行的**行内片段**（来自块，与 [`Builder::push_span`] 同源），
/// 只看其中有标记可露的那些，按起点排序后给序号；光标不在任何一段
/// 里就算 `0`。
fn inline_segment_index(inlines: &[antheia_markdown::InlineSpan], caret: usize) -> u32 {
    let mut spans: Vec<(usize, usize)> = inlines
        .iter()
        .filter(|sp| spans_have_markers(sp.style))
        .map(|sp| (sp.src.start, sp.src.end))
        .collect();
    if spans.is_empty() {
        return 0;
    }
    spans.sort_unstable();
    for (i, (a, b)) in spans.iter().enumerate() {
        // 判据含两侧标记，与 `shows_inline_markers` 对齐：光标压在
        // `**` 上时既算「在这一段里」（于是露标记），也就要算这一段。
        // 两侧各留 2 字节足以覆盖 `**` / `~~` / `` ` `` 这些定界符。
        let lo = a.saturating_sub(2);
        if lo <= caret && caret <= *b {
            return (i + 1) as u32;
        }
    }
    0
}

/// 这个行内样式有没有「可露的标记」。
#[inline]
fn spans_have_markers(s: antheia_markdown::InlineStyle) -> bool {
    s.bold || s.italic || s.strike || s.code || s.math
}

/// 一个单元的 marker 可见性。
///
/// `owner` 是单元归属的顶层块下标；不属于任何块时传 `usize::MAX`。
///
/// **抽成函数是因为它有两处调用**：全量的 [`UnitPlan::build`] 与增量的
/// [`try_patch_dirty_block`]。两处算得不一样，快路径就会产生与全量不同的
/// `mode` —— 而 `mode` 进了 `BlockId`，于是**复用出来的 id 与真实 id 不符**，
/// 症状是 marker 可见性莫名其妙地不更新（而不是崩，最难查的那一类）。
fn unit_mode(owner: usize, active_block: Option<usize>, show_all_markers: bool) -> MarkerMode {
    if show_all_markers {
        MarkerMode::All
    } else if owner != usize::MAX && Some(owner) == active_block {
        MarkerMode::Visible
    } else {
        MarkerMode::Hidden
    }
}

/// 光标行的块首标记可见性：**无条件 `Visible`**。
///
/// 为什么不用 `unit_mode`（= 「这个单元归的块是不是 active_block」）判：
///
/// `Doc::block_at` **有意**把落在块边界上的光标归给**前一个**块 ——
/// 用户刚敲完 Enter 的那一刻，光标就在两块交界处，归给「刚写完的那块」
/// 才符合直觉（见 markdown crate 的 `block_at` 注释与
/// `block_at_paragraph_start_snaps_to_the_blank_line_before_it` 测试）。
///
/// 副作用是：光标停在 `- 列表项二` 的**行首**时，`active_block` 是它前面
/// 那个空行块，列表项自己的单元算出 `Hidden`。若真按它来，行首那一行的
/// `-` 就永远露不出来。用户报的正是这个现象：
///
/// > 光标在 `-` 前面，`-` 根本不会显示。
///
/// 所以：**只要这一行是光标行，就露标记**。按行判据压过按块判据，
/// 这与源标记「按**行**显示」的总约定一致（见 `CONVENTIONS.md` §2.7）。
///
/// ⚠️ 三条路径必须用这**同一个**函数，否则全量构建与增量重排会给出
/// 不同的可见性——症状是「光标移过去标记怎么不跟着变」，极难查：
/// - [`UnitPlan::line_mode`]（全量构建）
/// - `plan_into` / `plan_slice` 走上面那个
/// - [`relayout_active_blocks`] 的光标移动路径
fn caret_line_mode() -> MarkerMode {
    MarkerMode::Visible
}

impl Layout {
    /// 定位源码偏移所在的逻辑行。
    pub fn line_at(&self, src_off: usize) -> Option<usize> {
        let i = self.lines.partition_point(|line| line.src.end < src_off);
        if self
            .lines
            .get(i)
            .is_some_and(|line| line.src.start <= src_off)
        {
            Some(i)
        } else {
            i.checked_sub(1)
        }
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
    callout: Option<(CalloutKind, usize)>,
    /// 祖先链上有脚注定义块。
    ///
    /// 脚注定义的正文是被它**收在 children 里**的子 Paragraph，子块自己
    /// 的 `kind` 是 `Paragraph`。行首那个 `[^1]: ` 属于父，所以子块必须
    /// 从上下文里知道「我爸是脚注」—— 否则它会以为那是正文的花括号，
    /// 原样显示出来。
    footnote: bool,
}

impl Ctx {
    fn enter(&self, block: &Block) -> Ctx {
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
fn unclaimed_plan(params: &LayoutParams, src: Range<usize>, raw: Option<&str>) -> LinePlan {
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
fn source_metrics(p: &LayoutParams) -> LineMetrics {
    // 0.82 × 正文字号 + 1.5 倍行高：默认 16px 正文 ≈ 13px / 19.5px，
    // 与分栏左栏的 13px / 20px 同一档。
    LineMetrics::new(p.body_size * 0.82, 1.5, p.ascent_ratio, p.descent_ratio)
}

fn plain_runs(text: &str) -> Vec<RunSpec> {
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
fn source_plan(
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

impl LinePlan {
    /// 把本行所有源码区间整体平移 `delta`。
    ///
    /// 只在增量复用「把旧位置搬到新位置」时用。单元内部各偏移的相对关系
    /// 没变，所以整段平移是**精确**的，不是近似。
    pub fn shift_by(&mut self, delta: i64) {
        if delta == 0 {
            return;
        }
        let shift = |r: &mut Range<usize>| {
            let s = (r.start as i64 + delta).max(0) as usize;
            let e = (r.end as i64 + delta).max(0) as usize;
            *r = s..e;
        };
        shift(&mut self.src);
        for g in &mut self.gaps {
            shift(&mut g.src);
        }
        for c in &mut self.cells {
            shift(&mut c.src);
            for g in &mut c.gaps {
                shift(&mut g.src);
            }
        }
    }
}

/// 一个待排版的单元（还没算出 `lines`）。
struct UnitDraft {
    id: BlockId,
    content_id: BlockId,
    src_start: usize,
    byte_len: usize,
    owner: usize,
    mode: MarkerMode,
    /// 全局物理行下标区间 `line_lo..line_hi`
    line_lo: usize,
    line_hi: usize,
}

impl UnitDraft {
    fn line_count(&self) -> usize {
        self.line_hi - self.line_lo
    }
}

/// 一次排版的中间产物：物理行表 + 叶子 + 每行的归属 + 单元划分。
///
/// 全量与增量两条路都先算出这个，再各自组装 —— 保证「哪些行可见」
/// 「哪一行归哪个叶子」这类判断**只有一份实现**，两条路不可能算出不同的结果。
struct UnitPlan<'a> {
    src: &'a str,
    params: &'a LayoutParams,
    /// 这次排版的参数指纹与顶层块数。两条增量快路径的安全网要用。
    pid: (u64, u64),
    block_count: usize,
    phys: Vec<(Range<usize>, &'a str)>,
    leaves: Vec<Leaf<'a>>,
    /// 每条物理行归属的叶子下标；`None` = 没有任何块认领它。
    best: Vec<Option<usize>>,
    drafts: Vec<UnitDraft>,
    /// 光标所在行。`None` = 不知道（测试 / 阅读模式），此时 marker
    /// 可见性退回**按块**判断，与旧行为逐字节一致。
    caret_line: Option<CaretLine>,
}

impl<'a> UnitPlan<'a> {
    /// 建一份排版中间产物。
    ///
    /// `caret_line` 是**光标所在行**；`None` 表示不知道（阅读模式、
    /// 不知道光标位置的调用方），此时 marker 可见性退回**按块**判断。
    fn build_with_caret(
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
                        .map(|_| inline_segment_index(inl, cl.caret))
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
    fn plan_into(&self, d: &UnitDraft, out: &mut Vec<LinePlan>) {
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
    fn plan_slice(&self, d: &UnitDraft, out: &mut [LinePlan]) {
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

/// 全量排版的**增量版本**：尽量复用 `prev` 里已经排好的单元。
///
/// 复用判据是**可证明的**，不是启发式：单元排版结果是
/// (块类型, 单元文本, mode, 参数, 解析结构) 的纯函数，而这些全部进了
/// [`BlockId`]。所以
///
/// - 同 id 且起点相同 → 绝对坐标下的计划**一字不差**，直接搬走；
/// - 同 id 且起点正好平移 `delta` → 整体平移 `delta` 后一字不差；
/// - 其余一律重排（不会排错，只会变慢）。
///
/// 编辑发生在文档中间时前缀与后缀都能命中，只有被编辑的那一个单元需要
/// 重排 —— 这就是全部收益的来源。
///
/// 搬走用 `mem::replace` 换出，**不克隆**：克隆一份 `LinePlan` 是 7 次堆分配，
/// 20000 行实测 3.9ms，与重排同量级，那样省下来的时间会被组装吃回去。
///
/// `dirty` 是 `antheia_markdown::parse_incremental` 给出的「脏块」提示：
/// 它表示**只有那一个顶层块的内容变了**。有它就先用
/// [`try_patch_dirty_block`] 走 O(改动块) 的快路径；没有（全量重解析、
/// 换参数、切视图）就走下面的常规增量路径。
pub fn layout_document_incremental(
    src: &str,
    doc: &Doc,
    params: &LayoutParams,
    active_block: Option<usize>,
    show_all_markers: bool,
    dirty: Option<antheia_markdown::DirtyBlock>,
    prev: &mut Layout,
) {
    layout_document_incremental_with_caret(
        src,
        doc,
        params,
        active_block,
        show_all_markers,
        None,
        dirty,
        prev,
    )
}

/// 与 [`layout_document_incremental`] 相同，但额外知道**光标所在行**。
///
/// 编辑会移动光标，所以生产路径用这个入口 —— 否则刚敲完的那一行
/// 不会露出标记（旧入口按块判断，多行块里「哪一行亮」是错的）。
#[allow(clippy::too_many_arguments)]
pub fn layout_document_incremental_with_caret(
    src: &str,
    doc: &Doc,
    params: &LayoutParams,
    active_block: Option<usize>,
    show_all_markers: bool,
    caret_line: Option<CaretLine>,
    dirty: Option<antheia_markdown::DirtyBlock>,
    prev: &mut Layout,
) {
    // 快路径 `try_patch_dirty_block` 只重排被编辑的那一个块、且按块算
    // marker 模式，**不认识光标行**。有光标信息时跳过它，走下面的
    // 常规增量路径 —— 后者仍然按 id 复用未变的单元，代价接近。
    if let Some(d) = dirty
        && try_patch_dirty_block(
            src,
            doc,
            params,
            active_block,
            show_all_markers,
            caret_line,
            d,
            prev,
        )
    {
        return;
    }
    let plan = UnitPlan::build_with_caret(
        src,
        doc,
        params,
        active_block,
        show_all_markers,
        caret_line,
    );
    if try_update_in_place(&plan, prev) {
        return;
    }
    let old = std::mem::take(prev);
    *prev = rebuild_with_reuse(&plan, src, old);
}

/// 最快的一条路：**已知只有第 `dirty` 个顶层块的内容变了**。
///
/// 这是增量排版收益最大的一处，也是 `parse_incremental` 那份「脏块」信息
/// 真正的用处。它省掉的不是「重排」，而是**判断哪些单元需要重排**：
/// 常规路径要先切出全文的物理行、算出「哪一行归哪个叶子」、再哈希
/// 每个单元的文本与结构指纹 —— 20000 行文档上这三笔加起来约 1.8ms，
/// 而真正的重排只有几十微秒。
///
/// ## 凭什么可以整份沿用
///
/// `parse_incremental` 已经证明了下标小于 `dirty` 的块逐字节未变、
/// 大于的只是整体平移。再叠上这里校验的几条：
///
/// 1. 块数与排版参数都没变（否则 `BlockId` 全部失效）；
/// 2. **行数没变** —— 编辑不增删换行，块 `dirty` 覆盖的行数也就不变；
/// 3. 块 `dirty` 是段落/标题/空行，自己就是一个叶子，独占自己那些行。
///
/// 于是「连续且同属一个顶层块」这个切分规则**逐行给出同样的结果**：
/// 单元个数、每个单元的行区间、归属、marker 可见性全都与上一份一致，
/// 只有归属块 `dirty` 的那**一个**单元的内容变了。其余单元的行计划
/// 原样留着（起点在改动点之后的整体平移 `delta`）。
///
/// 任何一条不成立就返回 `false`，调用方退回 [`UnitPlan`] 那条路。
/// **宁可多排一次，不能排错。**
fn try_patch_dirty_block(
    src: &str,
    doc: &Doc,
    params: &LayoutParams,
    active_block: Option<usize>,
    show_all_markers: bool,
    caret_line: Option<CaretLine>,
    hint: antheia_markdown::DirtyBlock,
    prev: &mut Layout,
) -> bool {
    let pid = params_id(params);
    if prev.units.is_empty() || doc.blocks.len() != prev.block_count || pid != prev.params_id {
        return false;
    }
    // 行数必须一字不差 —— 单元的行区间直接沿用上一份，对不上就全错。
    //
    // 原本这里要**数一遍全文的 `\n`**（`src.matches('\n').count()`）来确认
    // 行数没变，741KB 文档每次按键都要扫一遍。而这件事
    // `parse_incremental` 的判据 1 已经证明过了（`old` / `new` 都不含 `\n`），
    // 通过 `DirtyBlock::no_newline_delta` 带下来。
    //
    // 所以这里改成：**凭证为真就直接跳过扫描**；凭证为假（将来判据放宽）
    // 才退回真正数一遍。既保住了「行数没变」这条不变量，又不在热路径上
    // 花这笔 O(全文)。注意不是「相信调用方」——没有任何一条路径能让一个
    // 未经验证的 `no_newline_delta: true` 传进来，字段是私有的构造路径产生的。
    if !hint.no_newline_delta() && src.matches('\n').count() + 1 != prev.lines.len() {
        return false;
    }
    let dirty = hint.index;
    let Some(block) = doc.blocks.get(dirty) else {
        return false;
    };
    // 块 `dirty` 必须「自己就是一个叶子」：段落/标题/空行没有子块，
    // 也就独占自己覆盖的那些物理行。这三类正是 `parse_incremental`
    // 放行的类型 —— 两边的判据必须一致。
    if !block.children.is_empty()
        || !matches!(
            block.kind,
            BlockKind::Paragraph | BlockKind::Heading { .. } | BlockKind::Blank
        )
    {
        return false;
    }
    // 提示必须**真的**指向被改的那一块：编辑区间要严格落在块内部。
    // 这是防「下标传错」的绊线 —— 传错了会静默沿用旧内容，比变慢可怕得多。
    if hint.start <= block.src.start || hint.new_end >= block.src.end {
        return false;
    }

    let delta = src.len() as i64 - prev.src_len as i64;

    // ── 先扫一遍：确认「要重排的只有块 dirty 的那一个单元」 ────────
    // 别的单元的 marker 可见性也变了（光标跨块移动 + 同时编辑）就得重排它，
    // 而重排一个可能是容器（引用/列表）的单元需要完整的叶子表 ——
    // 那还不如走常规路径。判据短、退出早。
    //
    // 这一遍**不能**和下面的应用循环合并：应用循环会改写 `prev.units`，
    // 而这里必须在**任何写入之前**就断言「只有 dirty 那一个单元的 mode 变了」——
    // 否则扫到一半才发现要退出时，`prev` 已经被改掉一半，调用方退回常规路径
    // 就会拿半新半旧的 `prev` 去复用（id 没变 → 只平移不重排 → **静默排错**）。
    // 15000 个单元的整数比较是几微秒，换「可证明的不变量」，值。
    let mut dirty_units = 0usize;
    let mut dirty_k = usize::MAX;
    let mut dirty_mode = MarkerMode::Hidden;
    for (k, ou) in prev.units.iter().enumerate() {
        let mode = unit_mode(ou.owner, active_block, show_all_markers);
        if ou.owner == dirty {
            dirty_units += 1;
            dirty_k = k;
            dirty_mode = mode;
        } else if mode != ou.mode {
            return false;
        }
    }
    // 恰好一个：块 `dirty` 覆盖的物理行是**连续**的一段，只可能切出一个单元。
    if dirty_units != 1 {
        return false;
    }

    // ── 阶段 1：先把脏块那个单元排进**临时缓冲**，成功之前不动 `prev` ──
    //
    // 这一步可能失败（`leaf.covers` 对不上 = 前提被破坏）。失败时 `prev`
    // 必须一个字节都没改 —— 否则调用方退回常规路径，而常规路径会拿
    // 半新半旧的 `prev` 去复用：单元 id 没变，于是它只平移、**不重排**，
    // 屏幕上就停在错的文字上。**静默排错，比慢可怕得多。**
    let leaf = Leaf {
        block,
        top_index: dirty,
        ctx: Ctx::default().enter(block),
    };
    let d = &prev.units[dirty_k];
    let (d_line_start, d_line_count) = (d.line_start, d.line_count);
    // 第一条行的起点从**上一行的终点**推出来。
    //
    // 不能直接用块的起点：空行块（`Blank`）的区间含开头那个换行，
    // 而那个空行并不归它（见 `Leaf::covers`），于是它的单元其实
    // 从块的第二个字节才开始。上一行的终点则永远是对的。
    let line_hint = if d_line_start == 0 {
        0
    } else {
        prev.lines[d_line_start - 1].src.end + 1
    };
    let d_mode = dirty_mode;
    let mut fresh: Vec<LinePlan> = Vec::with_capacity(d_line_count);
    {
        let mut base = line_hint;
        for _ in 0..d_line_count {
            // 与 `all_source_lines` 完全一致的切法：每个 `\n` 之后断一行；
            // 末尾没有 `\n` 时最后一段自成一行。
            let Some(rest) = src.get(base..) else {
                return false;
            };
            let (len, next) = match rest.find('\n') {
                Some(p) => (p, base + p + 1),
                None => (rest.len(), src.len() + 1),
            };
            let line = base..base + len;
            if !leaf.covers(&line) {
                return false;
            }
            // 逐行决定可见性：只有光标那一行用块级 mode。
            // 不做这一步的话，编辑发生时脏块里**别的行**也会露标记 ——
            // 这正是「按块」与「按行」的差别（见 `CaretLine`）。
            // 逐行决定可见性：源码视图全露；光标行露；**激活的媒体块**
            // （数学 / mermaid）整块露（同 `UnitPlan::line_mode` 的特判，
            // 三条路径必须同源）。
            let line_mode = match caret_line {
                Some(c) if !show_all_markers => {
                    if c.is_line(&line) {
                        // 光标行无条件露标记，理由见 [`caret_line_mode`]。
                        // 不能直接用 `d_mode`：`Doc::block_at` 把边界上的
                        // 光标归给前一块，会让这一行算出 `Hidden` —— 用户
                        // 在列表项行首打字时 `-` 会消失，就是这个原因。
                        caret_line_mode()
                    } else if matches!(leaf.block.kind, BlockKind::MathBlock | BlockKind::Mermaid)
                        && d_mode == MarkerMode::Visible
                    {
                        MarkerMode::Visible
                    } else {
                        MarkerMode::Hidden
                    }
                }
                _ => d_mode,
            };
            fresh.push(plan_physical_line(
                src,
                &leaf,
                line,
                &rest[..len],
                params,
                line_mode,
                caret_line.map(|c| c.caret),
            ));
            base = next;
        }
    }
    let d_start = line_hint;
    let d_end = fresh.last().map(|l| l.src.end).unwrap_or(d_start);
    // 光标落在本单元的第几行 —— 必须进 id，否则 `try_update_in_place`
    // 会按 id 相等复用旧行，而「单元级 mode 没变、每行可见性变了」
    // 正好 id 相等，标记就停在原处。
    let caret_in_unit = caret_line.and_then(|c| {
        (d_line_start..d_line_start + d_line_count)
            .any(|li| c.is_line(&prev.lines[li].src))
            .then(|| inline_segment_index(&block.inlines, c.caret))
    });
    let d_id = unit_id(
        Some(block),
        src.get(d_start..d_end).unwrap_or(""),
        d_mode,
        pid,
        caret_in_unit,
    );
    let d_content_id = unit_content_id(Some(block), src.get(d_start..d_end).unwrap_or(""), pid);

    // ── 阶段 2：应用。到这里已经不可能失败了 ────────────────────
    for (slot, lp) in prev.lines[d_line_start..d_line_start + d_line_count]
        .iter_mut()
        .zip(fresh)
    {
        *slot = lp;
    }
    for k in 0..prev.units.len() {
        // 只取标量字段，不 `clone` 整个 `UnitSpan` —— 15000 个单元的克隆
        // 是白白多出来的几十微秒，而这里要的只是几个整数。
        let u = &prev.units[k];
        let (id, content_id, src_start, byte_len, line_start, line_count, owner) = (
            u.id,
            u.content_id,
            u.src_start,
            u.byte_len,
            u.line_start,
            u.line_count,
            u.owner,
        );
        let range = line_start..line_start + line_count;
        if owner == dirty {
            prev.units[k] = UnitSpan {
                id: d_id,
                content_id: d_content_id,
                src_start: d_start,
                byte_len: d_end - d_start,
                line_start,
                line_count,
                owner: dirty,
                mode: d_mode,
            };
        } else {
            // 改动严格落在块 `dirty` 的内部，所以「起点在块起点之后」
            // 就等于「起点在改动点之后」，整体平移 `delta` 即可。
            let shift = if src_start > block.src.start {
                delta
            } else {
                0
            };
            if shift != 0 {
                for l in &mut prev.lines[range] {
                    l.shift_by(shift);
                }
            }
            // `mode` **刻意沿用旧值**：上面那一遍已经证明过，
            // 除 `dirty` 之外的每个单元 `unit_mode(owner) == ou.mode`。
            // 再调一次 `unit_mode` 只是把同一个答案算第二遍。
            prev.units[k] = UnitSpan {
                id,
                content_id,
                src_start: (src_start as i64 + shift) as usize,
                byte_len,
                line_start,
                line_count,
                owner,
                mode: u.mode,
            };
        }
    }
    prev.src_len = src.len();
    prev.block_count = doc.blocks.len();
    prev.params_id = pid;
    true
}

/// 最快的一条路：单元边界与 `prev` 完全对齐（单元数、每单元行数都没变）。
///
/// **原地改，不重建 `Vec`。** 重建 20000 个 `LinePlan` 要搬 5MB 内存，
/// 实测 1.8ms —— 比排版本身还贵，那样省下来的时间全被组装吃回去。
fn try_update_in_place(plan: &UnitPlan, prev: &mut Layout) -> bool {
    if plan.drafts.len() != prev.units.len() {
        return false;
    }
    // 先校验结构：单元边界与行数必须逐一对上
    let mut expected = 0usize;
    for (k, d) in plan.drafts.iter().enumerate() {
        let ou = &prev.units[k];
        if ou.line_count != d.line_count() || ou.line_start != expected {
            return false;
        }
        expected += ou.line_count;
    }
    if expected != prev.lines.len() {
        return false;
    }

    for (k, d) in plan.drafts.iter().enumerate() {
        let ou = prev.units[k].clone();
        let range = ou.line_start..ou.line_start + ou.line_count;
        if ou.id == d.id {
            // 内容一字未改：只按位移量整体平移
            let shift = d.src_start as i64 - ou.src_start as i64;
            for l in &mut prev.lines[range] {
                if shift != 0 {
                    l.shift_by(shift);
                }
                l.block_index = d.owner;
            }
        } else {
            plan.plan_slice(d, &mut prev.lines[range]);
        }
        prev.units[k] = UnitSpan {
            id: d.id,
            content_id: d.content_id,
            src_start: d.src_start,
            byte_len: d.byte_len,
            line_start: ou.line_start,
            line_count: ou.line_count,
            owner: d.owner,
            mode: d.mode,
        };
    }
    prev.src_len = plan.src.len();
    prev.block_count = plan.block_count;
    prev.params_id = plan.pid;
    true
}

/// 次快的一条路：单元结构变了（回车拆块、删掉一整行），但大部分单元仍能
/// 整段复用 —— 前缀与后缀都命中，只有中间那几个要重排。
///
/// 行数变了就必须重建 `Vec`，所以比原地更新贵；但它把「回车」这类常见
/// 操作从全量重排里救了出来。
fn rebuild_with_reuse(plan: &UnitPlan, src: &str, prev: Layout) -> Layout {
    let params = plan.params;
    let delta = src.len() as i64 - prev.src_len as i64;

    let n = plan.drafts.len();
    let m = prev.units.len();

    // ── 前缀：id 与起点都没变 ────────────────────────────────
    let mut prefix = 0usize;
    while prefix < n
        && prefix < m
        && prev.units[prefix].id == plan.drafts[prefix].id
        && prev.units[prefix].src_start == plan.drafts[prefix].src_start
        && prev.units[prefix].line_count == plan.drafts[prefix].line_count()
    {
        prefix += 1;
    }

    // ── 后缀：id 相同，且整体正好平移了 delta ────────────────
    let mut suffix = 0usize;
    while suffix < n - prefix && suffix < m - prefix {
        let o = &prev.units[m - 1 - suffix];
        let d = &plan.drafts[n - 1 - suffix];
        if o.id == d.id
            && d.src_start as i64 - o.src_start as i64 == delta
            && o.line_count == d.line_count()
        {
            suffix += 1;
        } else {
            break;
        }
    }

    let mut old_lines = prev.lines;
    let mut lines: Vec<LinePlan> = Vec::with_capacity(plan.phys.len());
    let mut units: Vec<UnitSpan> = Vec::with_capacity(n);

    for (k, d) in plan.drafts.iter().enumerate() {
        let line_start = lines.len();
        // 复用哪一段旧行？（旧单元下标, 需要平移多少）
        let reuse: Option<(usize, i64)> = if k < prefix {
            Some((k, 0))
        } else if k >= n - suffix {
            Some((m - (n - k), delta))
        } else {
            None
        };
        match reuse {
            Some((old_index, shift)) => {
                let ou = &prev.units[old_index];
                for j in ou.line_start..ou.line_start + ou.line_count {
                    let mut lp =
                        std::mem::replace(&mut old_lines[j], unclaimed_plan(params, 0..0, None));
                    if shift != 0 {
                        lp.shift_by(shift);
                    }
                    // 顶层块下标可能在这次编辑里变了 —— 组装时统一改写
                    lp.block_index = d.owner;
                    lines.push(lp);
                }
            }
            None => plan.plan_into(d, &mut lines),
        }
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

/// 只改了光标位置时的重排：**按位置对齐**，只重排 marker 可见性变了的单元。
///
/// 与 [`layout_document_incremental`] 的区别在匹配方式。这里文本没变，
/// 单元划分与 `prev` 一一对应，所以直接按下标配对。用前缀/后缀去匹配反而
/// 不对 —— 光标从文档头跳到尾时，两个 id 变了的单元之间夹着上万条
/// id 没变却「位置对不上」的单元，会被整段重排。
///
/// 前提不成立时（文本变了 / 单元数变了 / 位置对不上）一律退化成全量：
/// 正确性优先，慢一点可接受。
pub fn relayout_markers(
    src: &str,
    doc: &Doc,
    params: &LayoutParams,
    active_block: Option<usize>,
    show_all_markers: bool,
    caret: Option<CaretLine>,
    prev: &mut Layout,
) {
    if prev.src_len == src.len() {
        let plan =
            UnitPlan::build_with_caret(src, doc, params, active_block, show_all_markers, caret);
        if try_update_in_place(&plan, prev) {
            return;
        }
    }
    *prev = layout_document_with_caret(src, doc, params, active_block, show_all_markers, caret);
}

/// 仅供持有同一源码与 AST 的调用方使用：只重排前后两个活跃块。
/// 文本或参数改变后必须先走内容重建，不能用字节长度相等来证明文本未变。
///
/// `previous_caret` / `caret` 是光标所在**行**。它们参与判据是因为：
/// 只看块的话，光标在同一个多行块内上下移动会被判成「什么都没变」，
/// 标记于是停在原处 —— 这正是「按上下键，`>` 不跟着走」的原因。
#[allow(clippy::too_many_arguments)]
pub fn relayout_active_blocks(
    src: &str,
    doc: &Doc,
    params: &LayoutParams,
    previous_active: Option<usize>,
    active_block: Option<usize>,
    show_all_markers: bool,
    previous_caret: Option<CaretLine>,
    caret: Option<CaretLine>,
    prev: &mut Layout,
) {
    if prev.src_len != src.len()
        || prev.block_count != doc.blocks.len()
        || prev.params_id != params_id(params)
        || prev.units.is_empty()
    {
        relayout_markers(
            src,
            doc,
            params,
            active_block,
            show_all_markers,
            caret,
            prev,
        );
        return;
    }

    // 光标行变了：**要重排的是「光标离开的那个块」与「进入的那个块」**，
    // 而且这一次要按行算可见性。只用 `active_block` 找是不够的 ——
    // 光标可能还停在同一个多行块里（那时块没变、但行变了）。
    //
    // ⚠️ 注意这里**不能**图省事退化成 `relayout_markers`：那条路会重建
    // 整份 `UnitPlan`（20000 行文档实测 2.0ms），而光标移动本该是 4µs
    // 量级。这个坑实测把「每次光标移动」从 4µs 顶到 2093µs（500×），
    // 是整轮里最严重的一次性能回归。
    let prev_caret_block = previous_caret.and_then(|c| doc.block_at(c.start));
    let caret_block = caret.and_then(|c| doc.block_at(c.start));
    let mut owners: Vec<usize> = [previous_active, active_block, prev_caret_block, caret_block]
        .into_iter()
        .flatten()
        .collect();
    // `block_at` 在块边界上归给**前一个**块（这是刻意的，见 markdown crate
    // 的测试）。所以光标行也可能落在「下一个块」的第一条行上 —— 那个块的
    // 单元同样会因 caret 分量而换 id。把两个邻居一起带上，宁多重排一两个
    // 单元，也不要漏。
    for b in [prev_caret_block, caret_block].into_iter().flatten() {
        owners.push(b.saturating_sub(1));
        owners.push(b + 1);
    }
    owners.sort_unstable();
    owners.dedup();
    owners.retain(|o| *o < doc.blocks.len());

    let mut updates = Vec::new();
    for owner in owners {
        let Some(block) = doc.blocks.get(owner) else {
            continue;
        };
        let lo = prev
            .units
            .partition_point(|u| u.src_start + u.byte_len < block.src.start);
        let mut leaves = Vec::new();
        collect_leaves(block, owner, &Ctx::default(), &mut leaves);
        for (k, unit) in prev.units.iter().enumerate().skip(lo) {
            if unit.src_start > block.src.end {
                break;
            }
            if unit.owner != owner {
                continue;
            }
            // 这个单元要按行重算：块级 mode（旧行为）+ 逐行覆盖caret
            let mode = unit_mode(unit.owner, active_block, show_all_markers);
            let range = unit.line_start..unit.line_start + unit.line_count;
            let phys: Vec<_> = prev.lines[range.clone()]
                .iter()
                .map(|line| (line.src.clone(), &src[line.src.clone()]))
                .collect();
            let best = assign_leaves_to_lines(&leaves, &phys);
            let fresh: Vec<_> = phys
                .iter()
                .zip(best)
                .map(|((r, raw), leaf)| {
                    // 逐行决定可见性：源码视图全露；激活的**媒体块**
                    // （数学 / mermaid）整块露 —— 激活时媒体层不画图，
                    // 源码行是块的唯一内容，非光标行 Hidden 就是用户报的
                    // 「点进去没有任何代码」；普通激活块仍只有光标行露。
                    let line_mode = if show_all_markers
                        || caret.is_some_and(|c| c.is_line(r))
                    {
                        // 光标行无条件露标记，理由见 [`caret_line_mode`]。
                        // 不能直接用 `mode`：`Doc::block_at` 把边界上的
                        // 光标归给前一块，会让这一行算出 `Hidden`。
                        //
                        // `show_all_markers` 时必须走这条：`unit_mode` 可能
                        // 还是 `Hidden`（这个单元压根不在 active 块里），
                        // 若退回 `MarkerMode::Hidden`，源码视图就会漏标记。
                        if mode == MarkerMode::All {
                            MarkerMode::All
                        } else {
                            caret_line_mode()
                        }
                    } else if Some(unit.owner) == active_block
                        && matches!(
                            block.kind,
                            BlockKind::MathBlock | BlockKind::Mermaid
                        )
                    {
                        MarkerMode::Visible
                    } else {
                        MarkerMode::Hidden
                    };
                    match leaf {
                        Some(i) => plan_physical_line(
                            src,
                            &leaves[i],
                            r.clone(),
                            raw,
                            params,
                            line_mode,
                            caret.map(|c| c.caret),
                        ),
                        None => unclaimed_plan(
                            params,
                            r.clone(),
                            show_all_markers.then_some(*raw),
                        ),
                    }
                })
                .collect();
            let caret_in_unit = caret.and_then(|c| {
                phys.iter()
                    .any(|(r, _)| c.is_line(r))
                    .then(|| inline_segment_index(&block.inlines, c.caret))
            });
            let id = unit_id(
                Some(block),
                &src[unit.src_start..unit.src_start + unit.byte_len],
                mode,
                prev.params_id,
                caret_in_unit,
            );
            updates.push((k, range, mode, id, fresh));
        }
    }
    // 同一个单元可能被多个 owner 命中（嵌套块），去重只保留最后一个
    let mut seen = std::collections::HashSet::new();
    updates.retain(|(k, ..)| seen.insert(*k));
    for (k, range, mode, id, fresh) in updates {
        for (slot, line) in prev.lines[range].iter_mut().zip(fresh) {
            *slot = line;
        }
        prev.units[k].mode = mode;
        prev.units[k].id = id;
    }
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
    fn covers(&self, line: &Range<usize>) -> bool {
        let b = &self.block.src;
        if b.start == b.end {
            // 空区间：认领恰好落在它起点的物理行
            return line.start == b.start || (line.start <= b.start && b.start < line.end);
        }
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
    // 引用容器兜底认领仅含 `>` 的行；正文子块仍按具体程度优先。
    if matches!(block.kind, BlockKind::Quote)
        || !block.inlines.is_empty()
        || block.children.is_empty()
    {
        out.push(Leaf {
            block,
            top_index,
            ctx,
        });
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
        BlockKind::CodeBlock { .. } | BlockKind::Mermaid | BlockKind::MathBlock => {
            SpanKind::Literal
        }
        BlockKind::Html => SpanKind::Html,
        // front matter 里是 YAML，不是 Markdown：`title: **x**` 不该变粗体。
        BlockKind::FrontMatter => SpanKind::Literal,
        BlockKind::Footnote { .. } => SpanKind::Footnote,
        // `[toc]` 不是行内语法，`[` `]` 不该被当成链接去解释
        BlockKind::Toc => SpanKind::Literal,
        _ => SpanKind::Plain,
    }
}

fn is_literal(kind: &BlockKind) -> bool {
    matches!(
        kind,
        BlockKind::CodeBlock { .. }
            | BlockKind::Mermaid
            | BlockKind::MathBlock
            | BlockKind::Html
            | BlockKind::FrontMatter
            | BlockKind::Toc
    )
}

/// 排一条**物理行**。`raw` 是完整的物理行（含 `> `、`- `、`# ` 这些标记）。
///
/// `mode` 决定**块首**标记（`#`、`>`、` ``` `）露不露，已经由
/// [`UnitPlan::line_mode`] 按行算过；`caret` 决定**行内**标记
/// （`**`、反引号）露不露 —— 只有光标真正进入那个片段时才露。
#[allow(clippy::too_many_arguments)]
fn plan_physical_line(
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

/// 表格的一行 → 带单元格的排版计划。
///
/// 返回 `None` 表示这个块虽然是 Table，但这一行对不上任何一条
/// `TableRow`（编辑过程中的半截行），此时退回普通文字排版。
#[allow(clippy::too_many_arguments)]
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
fn parse_lead_marker(s: &str, in_footnote: bool, block: &Block) -> Option<(usize, IndentMark)> {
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

fn overlaps(a: Range<usize>, b: Range<usize>) -> bool {
    a.start < b.end.max(b.start + 1) && b.start <= a.end
}

/// 合并相邻的 gap。连续的标记之间不该留碎片，
/// 否则方向键会在零宽区间里反复横跳。
fn merge_adjacent(gaps: Vec<Gap>) -> Vec<Gap> {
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

/// 逐段构建 text 与 runs，并记录所有被剔除的 gap。
struct Builder {
    mode: MarkerMode,
    out: String,
    runs: Vec<RunSpec>,
    gaps: Vec<Gap>,
    /// 已处理到的源码位置
    cursor: usize,
    /// 光标所在的源码偏移（`None` = 不知道，或光标不在这一行）。
    ///
    /// 用来决定**行内**标记（`**粗**` 的星号、`` `码` `` 的反引号）要不要露：
    /// 只有在光标真正进入那一段时才露。整行都露是不对的 —— 一行里常有
    /// 好几个行内片段，全露出来等于把这一行变回源码，而用户只想编辑
    /// 当前那一个。
    ///
    /// **只在光标行上才是 `Some`**：非光标行连块首标记都不露，行内标记
    /// 更不该露。调用方负责这个判断（见 [`Self::caret_on_this_line`]）。
    caret: Option<usize>,
    /// 这条物理行是不是光标所在的行。
    ///
    /// 与 `mode` 分开：`mode` 说的是「块首标记露不露」，而光标行上
    /// 块首标记会露（`mode = Visible`），但**行内**标记仍要按片段细分。
    caret_on_this_line: bool,
}

impl Builder {
    /// 这个行内片段的标记该不该露？
    ///
    /// 三条规则，按顺序：
    /// 1. 源码视图（`All`）：全露。
    /// 2. 不是光标所在行：全藏。非光标行连 `#` 都不露。
    /// 3. 光标行：光标落在这段（含两侧标记）里才露。
    ///    不知道光标位置时退化成全露（保持旧行为，免得「什么都不露」）。
    #[inline]
    fn shows_inline_markers(&self, start: usize, end: usize) -> bool {
        if self.mode == MarkerMode::All {
            return true; // 源码视图
        }
        if !self.caret_on_this_line {
            return false;
        }
        match self.caret {
            Some(c) => start <= c && c <= end,
            None => true,
        }
    }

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
            && !style.math
        {
            last.len += s.len();
        } else {
            self.runs.push(RunSpec {
                len: s.len(),
                kind,
                style,
            });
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
        // 光标在这段里**才**露标记：一行里常有多个行内片段，全露等于把
        // 这一行变回源码，而用户只想编辑当前那一个（Obsidian 的观感）。
        // 判据含两侧的标记本身 —— 光标停在 `**` 与文字之间时也该露，
        // 否则用户没法知道自己在什么的边界上。
        let left_n = left_marker_len(src, start, sp.style).unwrap_or(0);
        let right_n = right_marker_len(src, end, sp.style).unwrap_or(0);
        // 判据是 `show`，**不是** `mode`：光标行上 `mode` 是 `Visible`
        // （因为块首标记要露），但行内标记仍要按「光标在不在这一段」细分。
        // 第一版这里写的是 `self.mode == Hidden`，于是光标行上恒为
        // 可见 —— 整行还是一起亮，白改。
        let show = self.shows_inline_markers(start - left_n, end + right_n);
        let left = if show { 0 } else { left_n };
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
            let kind = if sp.style.code {
                SpanKind::InlineCode
            } else {
                base
            };
            self.push(t, kind, sp.style);
        }
        self.cursor = end;

        // 右侧标记
        if !show && right_n > 0 {
            self.gap(end..end + right_n);
            self.cursor = end + right_n;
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
            self.runs.push(RunSpec {
                len: text_len - covered,
                kind: SpanKind::Plain,
                style: InlineStyle::NONE,
            });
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
    } else if style.highlight {
        // `==文字==` 的左标记是 `==`。
        //
        // 漏了这一支的后果不是「高亮不明显」，而是**标记原样显示**：
        // 用户点工具栏的高亮按钮，屏幕上看到的是 `==文字==`，完全
        // 看不出加了个样式 —— 与按钮的承诺不符。
        if last != '=' {
            return None;
        }
        &['=']
    } else if style.sup {
        // `x^2^` 的左标记是 `^`（GFM 上标，需开启 ENABLE_SUPERSCRIPT）
        if last != '^' {
            return None;
        }
        &['^']
    } else if style.sub {
        // `H~2~O` 的左标记是 `~`（GFM 下标）。
        // 与删除线的 `~~` 不冲突：pulldown 已经判定好是哪个样式了。
        if last != '~' {
            return None;
        }
        &['~']
    } else if style.link {
        if before.ends_with("![") {
            return Some(2); // 图片：多一个 `!`
        }
        if last == '[' {
            return Some(1);
        }
        return None;
    } else if style.footnote {
        // `[^1]`：左标记是 `[^`（2 字节）。
        //
        // 藏掉之后正文里只看到上标的 `1`，和 GitHub / Typora 一致。
        // `^` 不能少 —— 只藏 `[` 会露出一个孤零零的 `^`。
        if before.ends_with("[^") {
            return Some(2);
        }
        return None;
    } else {
        return None;
    };
    let run = before
        .chars()
        .rev()
        .take_while(|c| delim.contains(c))
        .count();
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
    // `[^1]` 的右标记是 `]`。只有脚注样式才认，否则正文里独立的
    // `]` 也会被吞掉 —— 那会让列表 `[x]` 之类的内容缺字。
    if style.footnote {
        return after.starts_with(']').then_some(1);
    }
    let delim: &[char] = if style.bold || style.italic {
        &['*', '_']
    } else if style.strike {
        &['~']
    } else if style.code {
        &['`']
    } else if style.math {
        &['$']
    } else if style.highlight {
        // 右标记同样是 `==`（见 `left_marker_len` 的说明）。
        &['=']
    } else if style.sup {
        &['^']
    } else if style.sub {
        &['~']
    } else {
        return None;
    };
    let run = after.chars().take_while(|c| delim.contains(c)).count();
    (run > 0).then_some(run)
}

#[cfg(test)]
mod active_block_source_tests {
    use super::*;

    /// **激活的数学 / mermaid 块必须显示源码**（用户报「点进去之后
    /// 没有任何代码」）：media 块激活时图不画（media.rs 的
    /// `is_displayed`），源码文字就是唯一的可见内容 —— layout 必须把
    /// 源码行生成出来，而不是整块 gap 成空块。
    #[test]
    fn active_math_and_mermaid_blocks_show_their_source() {
        let params = LayoutParams::default();
        let source = "$$
x^2 + y^2 = z^2
$$

```mermaid
flowchart LR
  A --> B
```
";
        let doc = antheia_markdown::parse(source);
        let kinds: Vec<_> = doc.blocks.iter().map(|b| format!("{:?}", b.kind)).collect();

        let math = layout_document(source, &doc, &params, Some(0), false);
        for (i, l) in math.lines.iter().enumerate() {
            println!(
                "[probe] line {i}: text={:?} runs={:?} gaps={:?} src={:?}",
                l.text,
                l.runs.iter().map(|r| (r.len, r.style.math)).collect::<Vec<_>>(),
                l.gaps,
                l.src
            );
        }
        let math_ok = math.lines.iter().any(|l| l.text.contains("x^2"));
        assert!(
            math_ok,
            "激活的数学块应显示 LaTeX 源码；块类型 {kinds:?}；各行 text：{:?}",
            math.lines.iter().map(|l| &l.text).collect::<Vec<_>>()
        );

        // mermaid 块的下标 = 第一个非数学块
        let mermaid_idx = doc
            .blocks
            .iter()
            .position(|b| !matches!(b.kind, BlockKind::MathBlock))
            .expect("文档里应有 mermaid 块");
        let mm = layout_document(source, &doc, &params, Some(mermaid_idx), false);
        let mm_ok = mm.lines.iter().any(|l| l.text.contains("flowchart"));
        assert!(
            mm_ok,
            "激活的 mermaid 块应显示源码；各行 text：{:?}",
            mm.lines.iter().map(|l| &l.text).collect::<Vec<_>>()
        );
    }
}

#[cfg(test)]
mod coverage_tests {
    use super::*;

    #[test]
    fn callout_header_hides_only_when_inactive() {
        let source = "> [!WARNING]\n> **watch out**\n";
        let doc = antheia_markdown::parse(source);
        let params = LayoutParams::default();
        let hidden = layout_document(source, &doc, &params, None, false);
        assert!(hidden.lines[0].text.is_empty());
        assert!(
            hidden.lines[0]
                .decorations
                .contains(&Decoration::CalloutTitle(CalloutKind::Warning))
        );
        assert!(hidden.lines[1].text.contains("watch out"));
        for (active, all) in [(Some(0), false), (None, true)] {
            let shown = layout_document(source, &doc, &params, active, all);
            assert!(shown.lines[0].text.contains("[!WARNING]"));
            assert!(
                !shown.lines[0]
                    .decorations
                    .iter()
                    .any(|d| matches!(d, Decoration::CalloutTitle(_)))
            );
        }
    }

    #[test]
    fn table_identity_survives_prose_edits_and_source_shifts() {
        let params = LayoutParams::default();
        let table = "| a | b |\n| --- | --- |\n| c | d |\n";
        let identity = |source: &str| {
            let doc = antheia_markdown::parse(source);
            let layout = layout_document(source, &doc, &params, None, false);
            layout
                .units
                .iter()
                .find(|u| {
                    doc.blocks
                        .get(u.owner)
                        .is_some_and(|b| matches!(b.kind, BlockKind::Table { .. }))
                })
                .unwrap()
                .id
        };
        let original = identity(&format!("before\n\n{table}"));
        assert_eq!(identity(&format!("edited before\n\n{table}")), original);
        assert_eq!(identity(&format!("new\n\nbefore\n\n{table}")), original);
        assert_ne!(
            identity(&format!("before\n\n{}", table.replace("c |", "longer |"))),
            original
        );
    }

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
        let blank = leaves
            .iter()
            .find(|l| matches!(l.block.kind, BlockKind::Blank) && l.block.src.start == 5);
        let blank = blank.expect("应有一个 5..6 的空行块");
        // 空行块恰好结束在下一行的开头 —— 绝不能认领那一行
        assert!(
            !blank.covers(&(6..8)),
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
        assert!(
            (size_of("H1") - body * 1.90).abs() < 0.01,
            "H1 应为 1.90 倍"
        );
        assert!(
            (size_of("H2") - body * 1.50).abs() < 0.01,
            "H2 应为 1.50 倍"
        );
        assert!(
            (size_of("H3") - body * 1.25).abs() < 0.01,
            "H3 应为 1.25 倍"
        );
        assert!(
            (size_of("plain") - body).abs() < 0.01,
            "普通段落应是正文大小"
        );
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
                lay.lines
                    .iter()
                    .find(|l| l.text == *needle)
                    .unwrap_or_else(|| panic!("找不到 {needle}"))
                    .metrics
                    .font_size
            })
            .collect();
        for w in sizes.windows(2) {
            assert!(w[0] >= w[1], "字号应随层级递减: {sizes:?}");
        }
        assert!(sizes[0] > p.body_size, "H1 必须比正文大，实际 {sizes:?}");
        assert!(
            (sizes[1] - p.body_size * 1.5).abs() < 0.01,
            "H2 应为 1.5 倍，实际 {sizes:?}"
        );
    }

    /// 代码块、列表、引用也不该被相邻的空行块抢走
    #[test]
    fn non_heading_blocks_keep_their_own_metrics() {
        let text = "para\n\n> quote\n\n- item\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\ntail\n";
        let p = params();
        let lay = layout_document(text, &antheia_markdown::parse(text), &p, None, false);
        let quote = lay
            .lines
            .iter()
            .find(|l| l.text == "quote")
            .expect("引用行");
        let item = lay.lines.iter().find(|l| l.text == "item").expect("列表项");
        let table = lay
            .lines
            .iter()
            .find(|l| l.text.contains("a"))
            .expect("表格行");
        let para = lay.lines.iter().find(|l| l.text == "para").expect("段落");
        assert!(
            quote.indent_px > 0.0,
            "引用要有缩进，实际 {}",
            quote.indent_px
        );
        assert!(
            item.indent_px > 0.0,
            "列表项要有缩进，实际 {}",
            item.indent_px
        );
        assert!(table.content_width > 0.0);
        assert!(para.indent_px == 0.0, "普通段落不应有缩进");
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    fn params() -> LayoutParams {
        LayoutParams {
            content_width: 600.0,
            ..Default::default()
        }
    }

    /// 排一条源码（单行），返回第一行的计划。
    fn plan(src: &str) -> LinePlan {
        let doc = antheia_markdown::parse(src);
        layout_document(src, &doc, &params(), None, false)
            .lines
            .remove(0)
    }

    fn plan_active(src: &str) -> LinePlan {
        let doc = antheia_markdown::parse(src);
        layout_document(src, &doc, &params(), Some(0), false)
            .lines
            .remove(0)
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
            l.indents
                .iter()
                .any(|i| matches!(i, IndentMark::Ordered { text } if text.starts_with('1'))),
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
        assert_eq!(
            lay.lines[1].indent_px,
            p.list_indent * 2.0,
            "内层应缩进两级"
        );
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
        assert!(
            l.indents.contains(&IndentMark::QuoteBar),
            "got {:?}",
            l.indents
        );
        assert!(
            l.indents.contains(&IndentMark::Bullet),
            "got {:?}",
            l.indents
        );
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
        assert!(
            lay.lines[1].text.contains("fn main"),
            "got {:?}",
            lay.lines[1].text
        );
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
            assert_eq!(
                &src[l.src.start..l.src.end],
                l.text,
                "mismatch at {:?}",
                l.src
            );
        }
    }

    // ══════════════════════════════════════ runs 不变量 ══════════════════════════════

    #[test]
    fn runs_always_cover_the_whole_text() {
        // gpui 那边少一段不会报错，只会安静地少画几个字节 —— 必须在自测里堵住
        for src in [
            "# 标题\n",
            "普通\n",
            "- **粗** 项\n",
            "> `code` 引用\n",
            "a [l](u) b ~~s~~ c\n",
            "![img](p.png)\n",
            "中文**加粗**中文*斜体*中文\n",
            "\n",
            "   \n",
            "**\n",
            "*\n",
            "~~\n",
            "`\n",
            "$$\n",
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
            assert!(
                src.is_char_boundary(s),
                "text char {} -> src {} splits a char",
                ci,
                s
            );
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
        for src in [
            "# 标题\n",
            "a **b** c\n",
            "- `x`\n",
            "> **y**\n",
            "![i](p)\n",
        ] {
            let l = plan(src);
            for i in 0..=l.text.len() {
                if !l.text.is_char_boundary(i) {
                    continue;
                }
                let s = l.src_index(i);
                assert!(
                    !l.is_marker(s),
                    "src={:?} text_idx={} -> src={} inside marker",
                    src,
                    i,
                    s
                );
            }
        }
    }

    #[test]
    fn snap_out_of_gaps_moves_the_caret_onto_the_content_side() {
        // 吸附到 gap 的**右端**（内容侧），不是左端（标记前）。
        //
        // 原来吸附到左端，于是光标停在 `#` 之前；在那里按回车得到
        // `\n# 标题`，标题语法被拆散。落到右端（2）则正好在「标」前面，
        // 是标题内容的起点。
        let l = plan("# 标题\n");
        assert_eq!(l.snap_out_of_gaps(0), 2, "`#` 前的位置应落到内容起点");
        assert_eq!(l.snap_out_of_gaps(1), 2, "gap 内部落到内容起点");
        assert_eq!(l.snap_out_of_gaps(2), 2, "内容起点本身不动");
        assert_eq!(l.snap_out_of_gaps(3), 3, "内容区不受影响");
    }

    /// **落在行内标记边界时，回车不能把标记剖开。**
    ///
    /// 用户原话：「换行之后会把那一行最后一个字带上」。
    ///
    /// `普通**加粗**文字` 里第二个 `**` 是 gap `14..16`。光标停在 14
    /// （`粗` 之后、`**` 之前）看着合法，但源码里粗体还没闭合 ——
    /// 在那里插换行会得到 `普通**加粗` + `**文字`，上一行缺个 `**`，
    /// 渲染时星号凭空出现，「粗」看起来像被推到了新行。
    ///
    /// 吸附到右端（16）则得到完整的两行，视觉上什么都没移动。
    #[test]
    fn snapping_never_leaves_an_inline_marker_unclosed() {
        let src = "普通**加粗**文字\n";
        let l = plan(src);
        // 第二个 `**` 的位置：11..14 是「粗」，14..16 是 `**`
        assert_eq!(l.snap_out_of_gaps(14), 16, "应吸附到 `**` 之后");
        assert_eq!(l.snap_out_of_gaps(15), 16, "`**` 内部同样吸附到之后");
        // 第一个 `**`（6..8）：吸附到 8，落进粗体内容起点
        assert_eq!(l.snap_out_of_gaps(6), 8);
        assert_eq!(l.snap_out_of_gaps(7), 8);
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
            assert!(
                src.is_char_boundary(s),
                "text {} -> src {} splits a character",
                i,
                s
            );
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
            "a **b** c\n",
            "# t\n",
            "- **x**\n",
            "> `y` z\n",
            "a `b` `c` d\n",
            "**a** and **b**\n",
            "![i](p) x\n",
        ] {
            let l = plan(src);
            for g in &l.gaps {
                assert_eq!(
                    l.text_index(g.src.start),
                    g.at,
                    "src={:?} gap={:?} at={}",
                    src,
                    g.src,
                    g.at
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
    fn binary_line_lookup_preserves_linear_boundary_semantics() {
        for src in [
            "",
            "a\r\nb\r\n",
            "# 标题\n\n段落\n\n- a\n- b\n\n```rs\nx\n```\n",
        ] {
            let layout =
                layout_document(src, &antheia_markdown::parse(src), &params(), None, false);
            for offset in 0..=src.len() + 1 {
                let mut expected = None;
                for (i, line) in layout.lines.iter().enumerate() {
                    if offset < line.src.start {
                        break;
                    }
                    expected = Some(i);
                    if offset <= line.src.end {
                        break;
                    }
                }
                assert_eq!(
                    layout.line_at(offset),
                    expected,
                    "source={src:?}, offset={offset}"
                );
            }
        }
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
            assert!(
                l.src.start >= prev_end,
                "overlap: {:?} after {}",
                l.src,
                prev_end
            );
            assert!(
                src.get(l.src.clone()).is_some(),
                "invalid range {:?}",
                l.src
            );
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
            "",
            "\n",
            "\n\n",
            "#",
            "# ",
            "#".repeat(80).as_str(),
            "- ",
            ">",
            "> > > x",
            "**",
            "*",
            "~~",
            "`",
            "$",
            "[]()",
            "![](",
            "a **b",
            "|a|b|",
            "```",
            "~~~\n",
            "\t\t",
            "   \n  \n",
            "- [ ]",
            "1.",
            "[a](",
            "$x",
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
            l.gaps
                .iter()
                .any(|g| g.src.start == l.src.start && g.src.end == l.src.end)
        })
        .collect();
    assert_eq!(fences.len(), 2, "两行围栏都应被整行 gap 掉");
    for f in &fences {
        assert!(f.text.is_empty(), "围栏行不应有可见文字: {:?}", f.text);
        assert!(
            f.gaps
                .iter()
                .any(|g| g.src.start == f.src.start && g.src.end == f.src.end),
            "整行都应是 gap，绘制层才能判定它被隐藏"
        );
    }
    assert!(
        fences[0]
            .decorations
            .contains(&Decoration::CodeLanguage("rust".into()))
    );
    assert!(
        !fences[1]
            .decorations
            .iter()
            .any(|d| matches!(d, Decoration::CodeLanguage(_)))
    );
    let source_mode = layout_document(text, &blocks, &p, None, true);
    assert!(source_mode.lines.iter().all(|l| {
        !l.decorations
            .iter()
            .any(|d| matches!(d, Decoration::CodeLanguage(_)))
    }));
    // 代码内容行不受影响
    let body = lay
        .lines
        .iter()
        .find(|l| l.text == "fn main() {}")
        .expect("代码行");
    assert!(body.gaps.is_empty(), "代码内容行不该有 gap");
    assert!(matches!(
        body.decorations[0],
        Decoration::BlockBackground { .. }
    ));
}

#[test]
fn mermaid_tilde_fences_are_hidden() {
    let text = "~~~mermaid\ngraph TD;\n~~~\n";
    let doc = antheia_markdown::parse(text);
    let lay = layout_document(text, &doc, &LayoutParams::default(), None, false);
    for line in [&lay.lines[0], &lay.lines[2]] {
        assert!(line.text.is_empty(), "波浪围栏不应显示: {:?}", line.text);
        assert!(line.gaps.iter().any(|gap| gap.src == line.src));
    }
}

#[test]
fn trailing_empty_quotes_keep_their_owner_and_indent() {
    for source in ["> text\n>", "> text\n> ", "> > text\n> > "] {
        let doc = antheia_markdown::parse(source);
        let layout = layout_document(source, &doc, &LayoutParams::default(), None, false);
        let line = layout.lines.last().unwrap();
        assert_eq!(line.block_index, 0, "{source}: {line:?}");
        assert!(line.indent_px > 0.0);
        assert!(line.indents.contains(&IndentMark::QuoteBar));
        assert!(line.text.is_empty());
    }
}

#[cfg(test)]
mod table_tests {
    use super::*;

    fn p() -> LayoutParams {
        LayoutParams::default()
    }

    const T: &str = "| 名称 | 数量 | 单价 |\n| --- | ---: | :---: |\n| 苹果 | 3 | 2.50 |\n";

    /// **源码视图里表格按纯文本显示。**
    ///
    /// 表格是唯一完全绕过 `plan.text` 的块：内容装在 `cells` 里，由渲染
    /// 层按列宽重排。所以「让标记显示」对它无效 —— 早先源码视图里它照样
    /// 渲染成表格，用户看到的就是「源码视图还显示渲染结果」。
    #[test]
    fn a_table_is_plain_text_in_the_source_view() {
        let lay = layout_document(T, &antheia_markdown::parse(T), &p(), None, true);
        let header = &lay.lines[0];
        assert!(
            header.cells.is_empty() && header.table.is_none(),
            "源码视图不该产出单元格：cells={:?} table={:?}",
            header.cells,
            header.table
        );
        assert_eq!(header.text, "| 名称 | 数量 | 单价 |", "应当原样显示竖线");
    }

    /// 表格行必须产出单元格，且文字是各单元格拼接（不含 `|` 与空格）
    #[test]
    fn table_rows_produce_cells() {
        let lay = layout_document(T, &antheia_markdown::parse(T), &p(), None, false);
        let header = lay
            .lines
            .iter()
            .find(|l| l.table.as_ref().is_some_and(|t| t.header))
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
        let delim = lay
            .lines
            .iter()
            .find(|l| l.table.as_ref().is_some_and(|t| t.delimiter))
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
        let header = lay
            .lines
            .iter()
            .find(|l| l.table.as_ref().is_some_and(|t| t.header))
            .unwrap();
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
        assert!(
            header.gaps.iter().any(|g| g.src.contains(&0)),
            "行首的 | 应是 gap"
        );
        assert!(
            header.gaps.iter().any(|g| g.src.contains(&1)),
            "竖线后的空格应是 gap"
        );
    }

    /// 字节映射：文本下标 ↔ 源码偏移，在表格行上也必须对得上
    #[test]
    fn text_index_and_src_index_agree_on_table_rows() {
        let lay = layout_document(T, &antheia_markdown::parse(T), &p(), None, false);
        let header = lay
            .lines
            .iter()
            .find(|l| l.table.as_ref().is_some_and(|t| t.header))
            .unwrap();
        for cell in &header.cells {
            for (i, _) in cell.text.char_indices() {
                let text_idx = cell.text_at + i;
                let src_off = header.src_index(text_idx);
                assert_eq!(
                    header.text_index(src_off),
                    text_idx,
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
/// 每条物理行归属的叶子**下标**（`None` = 没有任何块认领）。
///
/// 返回下标而不是 `&Leaf`：调用方（`UnitPlan`）要拿着它去索引自己的
/// `leaves`，返回引用会和 `leaves` 的所有权打架。
fn assign_leaves_to_lines(leaves: &[Leaf], phys: &[(Range<usize>, &str)]) -> Vec<Option<usize>> {
    let n = phys.len();
    let mut best: Vec<Option<usize>> = vec![None; n];
    if n == 0 {
        return best;
    }
    // 物理行的起点和终点都是升序的（按 `\n` 切分），可以二分
    let starts: Vec<usize> = phys.iter().map(|(r, _)| r.start).collect();
    let ends: Vec<usize> = phys.iter().map(|(r, _)| r.end).collect();

    for (idx, leaf) in leaves.iter().enumerate() {
        let b = &leaf.block.src;
        let (lo, hi) = if b.start == b.end {
            // 空块只可能认领包含 b.start 的那一条
            match phys.iter().position(|(r, _)| leaf.covers(r)) {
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
            if !leaf.covers(&phys[i].0) {
                continue;
            }
            // 注意是 `>=` 而不是 `>`：原来的 `max_by_key` 在并列时
            // 取**最后一个**最大值，这里要保持同样的行为。
            // 写成 `>` 的话，嵌套列表会挑中外层项 ——
            // 因为内层项先被扫到（层级更深、key 更大），
            // 外层后扫到却不满足「更大」，内层就被丢掉了。
            if best[i].is_none_or(|cur| key >= leaf_key(&leaves[cur])) {
                best[i] = Some(idx);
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
mod inline_segment_tests {
    use super::*;

    /// 片段序号：段外 `0`，第 n 段 `n`。
    #[test]
    fn segment_index_is_stable_inside_one_span() {
        let src = "前 **粗** 后\n";
        let doc = antheia_markdown::parse(src);
        let inl = &doc.blocks[0].inlines;
        // 段外
        assert_eq!(inline_segment_index(inl, 0), 0);
        assert_eq!(inline_segment_index(inl, 12), 0);
        // 段内（含紧贴星号两侧）—— 必须**同一个值**，否则段内打字会让 id
        // 一直变，实测行高就过继不过去
        let a = inline_segment_index(inl, 4);
        assert_ne!(a, 0, "光标在 `**` 上应算作在段内");
        for at in 4..=9 {
            assert_eq!(inline_segment_index(inl, at), a, "段内移动不该改变序号（at={at}）");
        }
    }
}

#[cfg(test)]
mod lead_marker_decoration_tests {
    use super::*;

    fn p() -> LayoutParams {
        LayoutParams::default()
    }

    /// 嵌套标记（`> - x`）在光标行上：两个标记都露源码，且都不画装饰。
    ///
    /// 这是最容易出错的一格 —— 循环里每一个标记各自决定露不露，
    /// 若只处理了第一个，屏幕上就是「`>` 露着 + 圆点还在」的重叠。
    #[test]
    fn nested_markers_all_become_source_on_the_caret_line() {
        let src = "> - 引用列表\n";
        let lay = layout_document(src, &antheia_markdown::parse(src), &p(), Some(0), false);
        let l = &lay.lines[0];
        assert_eq!(l.text, "> - 引用列表", "两个标记都该露源码");
        assert!(l.indents.is_empty(), "都露源码了就不该再画装饰：{:?}", l.indents);
    }

    /// 非光标行上：标记都收起来，装饰都在。
    #[test]
    fn nested_markers_all_become_decorations_off_the_caret_line() {
        let src = "> - 甲\n> - 乙\n";
        let lay = layout_document(src, &antheia_markdown::parse(src), &p(), None, false);
        let l = &lay.lines[0];
        assert_eq!(l.text, "甲", "非光标行只有内容");
        assert!(l.indents.contains(&IndentMark::QuoteBar), "引用竖线要在");
        assert!(l.indents.contains(&IndentMark::Bullet), "圆点要在：{:?}", l.indents);
    }

    /// 有序列表的序号装饰只在非光标行，光标行露 `1.` 源码。
    #[test]
    fn ordered_list_shows_number_source_on_the_caret_line() {
        let src = "1. 甲\n2. 乙\n";
        let doc = antheia_markdown::parse(src);
        let on = layout_document(src, &doc, &p(), Some(0), false);
        assert_eq!(on.lines[0].text, "1. 甲");
        assert!(on.lines[0].indents.is_empty(), "不该再画 `1.` 装饰");

        let off = layout_document(src, &doc, &p(), None, false);
        assert_eq!(off.lines[0].text, "甲");
        assert!(
            matches!(off.lines[0].indents.first(), Some(IndentMark::Ordered { .. })),
            "非光标行要有序号装饰：{:?}",
            off.lines[0].indents
        );
    }

    /// **标题正文里以序号开头的文字不能被当成列表标记。**
    ///
    /// `## 7. 类似这种结构` 是极常见的写法（手写章节编号）。早先行首
    /// 标记是一个 `loop`，剥掉 `## ` 之后还会接着剥 `7. `，于是：
    ///
    /// ```text
    /// 源码 `## 7. abc`（9 字节）→ 显示 `## 7. 7. abc`（12 字节）
    /// ```
    ///
    /// 多出来的 3 个字节是 `IndentMark::Ordered` **插入**的编号，源码里
    /// 没有对应位置。`LinePlan::text_index` 只能删、不能插，行尾那 3 个
    /// 字符就永远映射不出来 —— 用户报的「`## 7.` 这种结构最后一个字选
    /// 不中」正是这个。
    ///
    /// 判据：`text.len()` 必须和 `task` 无关地等于 `src.len()` 减去被
    /// 隐藏的字节数。这里直接钉住「显示出来的文字里只有一个编号」。
    #[test]
    fn a_heading_starting_with_a_number_is_not_a_list() {
        let src = "## 7. abc\n";
        let doc = antheia_markdown::parse(src);

        // 标记藏起来时，显示的就该是标题正文，只藏掉 `## `
        let off = layout_document_with_caret(src, &doc, &p(), None, false, None);
        assert_eq!(off.lines[0].text, "7. abc", "只该藏掉 `## `");
        assert!(
            !off.lines[0]
                .indents
                .iter()
                .any(|m| matches!(m, IndentMark::Ordered { .. })),
            "标题正文里的 `7.` 不是列表项，不该画编号：{:?}",
            off.lines[0].indents
        );

        // 标记露源码时也一样，`7.` 只出现一次
        let on = layout_document(src, &doc, &p(), Some(0), false);
        assert_eq!(on.lines[0].text, "## 7. abc", "不该重复出第二个 `7.`");
    }

    /// 标题显示出来的文字长度必须与源码区间对得上 —— 这是选区/光标
    /// 能映射到位的前提。
    #[test]
    fn heading_text_never_exceeds_its_source_range() {
        for src in [
            "## 7. abc\n",
            "## 7. 类似这种结构的话\n",
            "### 12. 第三节\n",
            "# 1. 一级\n",
        ] {
            let doc = antheia_markdown::parse(src);
            for caret in [Some(0), Some(3), None] {
                let lay = layout_document(src, &doc, &p(), caret, false);
                let l = &lay.lines[0];
                let visible: usize = l.src.len() - l.gaps.iter().map(|g| g.src.len()).sum::<usize>();
                assert_eq!(
                    l.text.len(),
                    visible,
                    "光标 {caret:?} 时文字长度对不上：src={:?} text={:?} gaps={:?}",
                    l.src,
                    l.text,
                    l.gaps
                );
            }
        }
    }
}

#[cfg(test)]
mod thematic_break_tests {
    use super::*;

    /// `---` 与 `***` 都是分隔线，都要有横线装饰。
    /// 以前 `line_is_hidden` 把装饰一起跳掉了，分隔线根本不显示。
    #[test]
    fn both_thematic_break_forms_get_the_rule() {
        for src in ["a\n\n---\n\nb\n", "a\n\n***\n\nb\n", "a\n\n___\n\nb\n"] {
            let lay = layout_document(
                src,
                &antheia_markdown::parse(src),
                &LayoutParams::default(),
                None,
                false,
            );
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
            assert!(
                br.text.is_empty(),
                "{src:?} 分隔线不应有可见文字，实际 {:?}",
                br.text
            );
        }
    }

    /// 激活块里的分隔线也要有横线（marker 可见时同样如此）
    #[test]
    fn rule_present_even_when_the_block_is_active() {
        let src = "---\n";
        let lay = layout_document(
            src,
            &antheia_markdown::parse(src),
            &LayoutParams::default(),
            Some(0),
            false,
        );
        assert!(
            lay.lines[0]
                .decorations
                .contains(&Decoration::HorizontalRule),
            "激活块里的分隔线也要画"
        );
    }
}

/// ── 增量排版的护栏 ──────────────────────────────────────────────
///
/// 守两条不变量：
/// 1. 单元**无缝覆盖**全部物理行 —— 块边界与行边界不一致时（代码块、
///    紧随其后的 `Blank`）也不能多算或漏算；
/// 2. 「走增量」与「清缓存全量」**逐字段相同**。
///
/// 第 2 条是这套方案唯一的安全网。复用判据写错不会崩，只会静悄悄地
/// 错位 —— 长文档里才出现，极难复现。所以必须由属性测试钉住。
#[cfg(test)]
mod incremental_tests {
    use super::*;
    use antheia_markdown::parse;

    fn full(src: &str, active: Option<usize>, all: bool) -> Layout {
        layout_document(src, &parse(src), &LayoutParams::default(), active, all)
    }

    /// 单元必须无缝、无重叠地覆盖每一条物理行。
    #[test]
    fn units_cover_every_physical_line_exactly_once() {
        let cases = [
            "",
            "\n",
            "a",
            "body\n\n# H1\n",
            "- a\n  - b\n- c\n",
            "> - x\n> - y\n",
            "| a | b |\n| - | - |\n| 1 | 2 |\n",
            "```rust\nlet x = 1;\n```\n\nafter\n",
            "```\na\n```\n",
            "- [ ] t\n- [x] d\n",
            "$$\nx^2\n$$\n\ntail\n",
            "---\n\n> q\n\n| h |\n| - |\n| c |\n",
            "1. one\n2. two\n",
            "~~~mermaid\ngraph TD;\n~~~\n",
        ];
        for src in cases {
            let lay = full(src, None, false);
            assert_eq!(lay.src_len, src.len(), "{src:?}");
            assert_eq!(
                lay.lines.len(),
                src.split('\n').count(),
                "{src:?}: 逻辑行数必须等于物理行数"
            );
            let mut next = 0usize;
            for (i, u) in lay.units.iter().enumerate() {
                assert_eq!(u.line_start, next, "{src:?}: 第 {i} 个单元没接上");
                assert!(u.line_count > 0, "{src:?}: 出现了空单元");
                next += u.line_count;
            }
            assert_eq!(next, lay.lines.len(), "{src:?}: 单元没盖满");
        }
    }

    /// 单元的字节区间必须与它覆盖的那些行自洽。
    #[test]
    fn unit_spans_agree_with_their_lines() {
        for src in [
            "body\n\n# H1\n",
            "```a\nb\n```\n\nx\n",
            "- a\n  - b\n- c\n",
            "a\n",
        ] {
            let lay = full(src, None, false);
            for u in &lay.units {
                let first = u.line_start;
                let last = u.line_start + u.line_count - 1;
                assert_eq!(lay.lines[first].src.start, u.src_start, "{src:?}");
                assert_eq!(
                    u.byte_len,
                    lay.lines[last].src.end - lay.lines[first].src.start,
                    "{src:?}: 单元字节区间与行区间不一致"
                );
            }
        }
    }

    /// 内容不同的两个单元绝不能共用同一个 id —— 否则会复用错误的排版。
    #[test]
    fn different_content_gets_different_ids() {
        let a = full("hello\n", None, false);
        let b = full("hellp\n", None, false);
        assert_ne!(a.units[0].id, b.units[0].id, "文本不同，id 必须不同");

        let c = full("hello\n", Some(0), false);
        assert_ne!(a.units[0].id, c.units[0].id, "marker 模式不同，id 必须不同");

        let p2 = LayoutParams {
            body_size: 18.0,
            ..LayoutParams::default()
        };
        let d = layout_document("hello\n", &parse("hello\n"), &p2, None, false);
        assert_ne!(a.units[0].id, d.units[0].id, "排版参数不同，id 必须不同");
    }

    /// 文档中间的一处编辑必须**只作废一个单元**，其余原样复用。
    /// 复用率掉下去就说明增量路径退化成了全量。
    #[test]
    fn a_middle_edit_keeps_untouched_units() {
        let mut text = String::new();
        for i in 0..40 {
            text.push_str(&format!("## 小节 {i}\n"));
            text.push_str(&format!("这是第 {i} 段的正文，用来制造足够多的块。\n\n"));
        }
        let params = LayoutParams::default();
        let before = layout_document(&text, &parse(&text), &params, None, false);

        let at = text.find("第 20 段").unwrap() + 3;
        let mut after_text = text.clone();
        after_text.insert(at, 'X');
        let after_doc = parse(&after_text);
        let mut after = before.clone();
        layout_document_incremental(
            &after_text,
            &after_doc,
            &params,
            None,
            false,
            None,
            &mut after,
        );

        // 必须与全量逐字段相同
        let want = layout_document(&after_text, &after_doc, &params, None, false);
        assert_eq!(after.lines.len(), want.lines.len());
        for (i, (x, y)) in after.lines.iter().zip(want.lines.iter()).enumerate() {
            assert_eq!(x, y, "第 {i} 行：增量与全量不一致");
        }
        assert_eq!(after.units, want.units);
        assert_eq!(after.src_len, want.src_len);

        // 且确实复用了：除被编辑的那一个单元外，id 全部保持
        let before_ids: Vec<BlockId> = before.units.iter().map(|u| u.id).collect();
        let reused = after
            .units
            .iter()
            .filter(|u| before_ids.contains(&u.id))
            .count();
        assert!(
            reused + 1 >= after.units.len(),
            "复用率太低：{reused}/{} —— 增量退化成全量了",
            after.units.len()
        );
    }

    /// **脏块快路径**：把 `parse_incremental` 的提示传下去，结果必须与全量
    /// 逐字段相同。这条路跳过了全部哈希与单元划分，错了就是**静默排错**。
    #[test]
    fn dirty_hint_path_matches_full() {
        let mut text = String::new();
        for i in 0..40 {
            text.push_str(&format!("## 小节 {i}\n"));
            text.push_str(&format!("这是第 {i} 段的正文，用来制造足够多的块。\n\n"));
        }
        let params = LayoutParams::default();
        let doc = parse(&text);
        let before = layout_document(&text, &doc, &params, None, false);

        let at = text.find("第 20 段").unwrap() + 3;
        let mut after_text = text.clone();
        after_text.insert(at, 'X');
        let edit = antheia_markdown::Edit {
            start: at,
            old_end: at,
            new_end: at + 1,
        };
        let (after_doc, hint) = antheia_markdown::parse_incremental(
            &after_text,
            doc,
            &edit,
            &edit.prev_from(&text),
        )
        .expect("普通打字应当被增量重解析接受");

        let mut after = before;
        layout_document_incremental(
            &after_text,
            &after_doc,
            &params,
            None,
            false,
            Some(hint),
            &mut after,
        );
        let want = layout_document(&after_text, &after_doc, &params, None, false);
        assert_eq!(after.units, want.units, "脏块快路径的单元表与全量不一致");
        assert_eq!(after.src_len, want.src_len);
        assert_eq!(after.block_count, want.block_count);
        assert_eq!(after.params_id, want.params_id);
        for (i, (x, y)) in after.lines.iter().zip(want.lines.iter()).enumerate() {
            assert_eq!(x, y, "第 {i} 行：脏块快路径与全量不一致");
        }
    }

    /// 提示**指错块**时必须被绊线拦下，退回常规路径。
    ///
    /// 快路径把未变单元整份沿用，指错了就是「静默沿用旧内容」——
    /// 宁可多排一次，不能排错。这条用例里真编辑在最后一块，提示却指向
    /// 中间那块；绊线不生效的话，最后一块会停在旧文字上，断言就会红。
    #[test]
    fn a_mismatched_dirty_hint_is_rejected() {
        let src = "## A\n\n第一段\n\n## B\n\n第二段\n";
        let params = LayoutParams::default();
        let doc = parse(src);
        let before = layout_document(src, &doc, &params, None, false);

        let at = src.find("第二段").unwrap() + 3;
        let mut after_text = src.to_string();
        after_text.insert(at, 'X');
        let after_doc = parse(&after_text);

        // 提示说「第 2 块（`第一段`）变了」，可编辑区间根本不在它里面
        let mut after = before;
        layout_document_incremental(
            &after_text,
            &after_doc,
            &params,
            None,
            false,
            Some(antheia_markdown::DirtyBlock::forge(2, at, at + 1, true)),
            &mut after,
        );
        let want = layout_document(&after_text, &after_doc, &params, None, false);
        assert_eq!(after.units, want.units, "指错块的提示必须退回常规路径");
        assert_eq!(after.lines, want.lines, "指错块的提示必须退回常规路径");
    }

    /// **上下文相关解析**的安全网：源码文本没变，但别处新增的链接引用定义
    /// 让 `[a]` 从字面文字变成链接 —— 这时绝不能复用旧排版。
    #[test]
    fn link_reference_definition_invalidates_reuse() {
        let params = LayoutParams::default();
        let src = "before\n\nsee [a] here\n\nlast\n";
        let before = layout_document(src, &parse(src), &params, None, false);

        let src2 = "[a]: http://example.com\n\nbefore\n\nsee [a] here\n\nlast\n";
        let doc2 = parse(src2);
        let mut after = before;
        layout_document_incremental(src2, &doc2, &params, None, false, None, &mut after);
        let want = layout_document(src2, &doc2, &params, None, false);
        for (i, (x, y)) in after.lines.iter().zip(want.lines.iter()).enumerate() {
            assert_eq!(x, y, "第 {i} 行：别处的定义改变了本行的解析结果，必须重排");
        }
        assert_eq!(after.units, want.units);
    }

    /// 光标移动：只改 mode，任何字节位置都不动。
    #[test]
    fn relayout_markers_matches_full() {
        let src = "## A\n\npara\n\n## B\n\npara2\n";
        let doc = parse(src);
        let params = LayoutParams::default();
        let before = layout_document(src, &doc, &params, None, false);
        let mut after = before;
        relayout_markers(src, &doc, &params, Some(2), false, None, &mut after);
        let want = layout_document(src, &doc, &params, Some(2), false);
        assert_eq!(after.lines.len(), want.lines.len());
        for (i, (x, y)) in after.lines.iter().zip(want.lines.iter()).enumerate() {
            assert_eq!(x, y, "第 {i} 行");
        }
        assert_eq!(after.units, want.units);
    }

    /// 缓存不可用（空 `prev`）时必须退化成全量，且结果仍然正确。
    #[test]
    fn empty_prev_degrades_to_full_but_stays_correct() {
        let src = "## A\n\npara\n";
        let doc = parse(src);
        let params = LayoutParams::default();
        let mut got = Layout::default();
        layout_document_incremental(src, &doc, &params, Some(0), false, None, &mut got);
        let want = layout_document(src, &doc, &params, Some(0), false);
        assert_eq!(got.lines, want.lines);
        assert_eq!(got.units, want.units);
        assert_eq!(got.src_len, want.src_len);
    }

    /// `shift_by` 必须把**所有**嵌套区间一起平移。
    #[test]
    fn shift_by_moves_every_nested_range() {
        let src = "**粗** 与 `码`\n";
        let mut lay = full(src, None, false);
        let before = lay.lines[0].clone();
        lay.lines[0].shift_by(100);
        assert_eq!(lay.lines[0].src.start, before.src.start + 100);
        for (a, b) in lay.lines[0].gaps.iter().zip(before.gaps.iter()) {
            assert_eq!(a.src.start, b.src.start + 100);
            assert_eq!(a.at, b.at, "文本内位置不该动");
        }
        assert_eq!(lay.lines[0].text, before.text, "文字本身不该动");
        assert_eq!(lay.lines[0].runs, before.runs);
    }
}

#[cfg(test)]
mod footnote_render_tests {
    use super::*;

    /// 正文里的 `[^1]`：光标不在该行时，`[^` 与 `]` 必须藏起来，
    /// 只留 `1`。这是脚注在屏幕上的最终形态。
    #[test]
    fn the_reference_shows_only_the_number() {
        // ⚠️ 必须带 `[^1]: ...` 定义块：pulldown 只在文档里能配对上时
        // 才把 `[^1]` 认成脚注引用，否则它只是一串普通 Text ——
        // 第一条探测忘了这一点，白查了半个钟头。
        let source = "正文有一个脚注[^1]在这里。\n\n[^1]: 这是脚注内容。\n";
        let doc = antheia_markdown::parse(source);
        let layout = layout_document(source, &doc, &LayoutParams::default(), None, false);
        let joined: String = layout.lines.iter().map(|l| l.text.as_str()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
        assert_eq!(joined, "正文有一个脚注1在这里。\n这是脚注内容。", "实际「{joined}」");
        // 藏起来的区间要记在 gaps 里（光标定位靠它）
        assert!(
            layout
                .lines
                .iter()
                .flat_map(|l| l.gaps.iter())
                .count()
                >= 2,
            "两侧标记要各记一条 gap"
        );
    }

    /// 光标就在脚注那一行时，标记要露出来（否则没法编辑）。
    /// 这是本项目「光标在才露」的一致行为。
    #[test]
    fn the_caret_reveals_the_markers() {
        let source = "脚注[^1]处。\n\n[^1]: 内容。\n";
        let doc = antheia_markdown::parse(source);
        // ⚠️ `layout_document` 的第四个参数是 **active_block**（块下标），
        // 不是光标偏移。「光标在才露」在本项目里表达为「这个块是不是
        // 正在编辑的块」——光标所在的块就是 active_block。
        let active = doc.blocks.iter().position(|b| !b.inlines.is_empty());
        let layout = layout_document(source, &doc, &LayoutParams::default(), active, false);
        let joined: String = layout.lines.iter().map(|l| l.text.as_str()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
        assert_eq!(joined, "脚注[^1]处。\n内容。", "实际「{joined}」");
    }

    /// `]` 只能被脚注样式吃掉。独立的一个 `]` 不能少字。
    #[test]
    fn a_lone_bracket_is_not_swallowed() {
        let source = "数组元素 a[0] 和 b[^1]。\n\n[^1]: 内容。\n";
        let doc = antheia_markdown::parse(source);
        let layout = layout_document(source, &doc, &LayoutParams::default(), None, false);
        let joined: String = layout.lines.iter().map(|l| l.text.as_str()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
        assert_eq!(joined, "数组元素 a[0] 和 b1。\n内容。", "实际「{joined}」");
    }
}

#[cfg(test)]
mod math_block_layout_tests {
    use super::*;
    use antheia_markdown::{parse, BlockKind};

    fn math_block_lines(src: &str) -> Vec<LinePlan> {
        let doc = parse(src);
        let math_blocks: Vec<usize> = doc
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| matches!(b.kind, BlockKind::MathBlock))
            .map(|(i, _)| i)
            .collect();
        assert!(!math_blocks.is_empty(), "样例里应有 MathBlock");
        let params = LayoutParams::default();
        let layout = layout_document(src, &doc, &params, None, false);
        layout
            .lines
            .iter()
            .filter(|l| math_blocks.contains(&l.block_index))
            .cloned()
            .collect()
    }

    /// **多行公式整块只渲染一次**，且内容行不带任何文字。
    ///
    /// 用户报的原话：「这种多行公式，现在不显示了」。根因是 MathBlock 走
    /// `is_literal` 分支，内容行只被推成普通等宽文字 —— app 层找公式的
    /// 判据是「run 带 `style.math`」，于是一块公式从来没被渲染过。
    ///
    /// 为什么不能「每行都标 math」：物理行一条条排，每行各标一次会让
    /// 一块三行公式被渲染成三个独立图片（`\frac` 的分子分母被切开、
    /// `\sum` 的上下限丢掉）。公式必须整块交给 ratex。
    #[test]
    fn a_multiline_math_block_is_laid_out_as_one_formula() {
        let src = r"前

$$
f_{2}(x) = \sum_{i=1}^{n} \frac{x^i}{i!}
$$

后
";
        let lines = math_block_lines(src);
        assert!(lines.len() >= 3, "公式块至少 3 个物理行（含两个 $$），实际 {}", lines.len());

        // 第一个内容行：整块公式都在这一个 run 里
        let first_content = lines
            .iter()
            .find(|l| !l.text.is_empty())
            .expect("必须有一个内容行承载公式");
        let math_runs: Vec<_> = first_content
            .runs
            .iter()
            .filter(|r| r.style.math)
            .collect();
        assert_eq!(math_runs.len(), 1, "整块公式应恰好是一个 math run");
        assert!(
            first_content.text.contains(r"\sum") && first_content.text.contains(r"\frac"),
            r"公式内容必须完整（含 \sum 和 \frac），实际 {:?}",
            first_content.text
        );
        assert!(
            first_content.text.contains('!'),
            "结尾的 i! 不能被截掉，实际 {:?}",
            first_content.text
        );

        // 其余内容行必须是空的（不能各自再渲染一次）
        let with_math: Vec<_> = lines
            .iter()
            .filter(|l| l.runs.iter().any(|r| r.style.math))
            .collect();
        assert_eq!(
            with_math.len(),
            1,
            "只有一行能带 math 样式，否则一块公式会被渲染成多张图"
        );
    }

    /// 单行写法 `$$ ... $$` 同样要出公式。
    #[test]
    fn a_single_line_math_block_also_carries_the_formula() {
        let src = "$$\nE = mc^2\n$$\n";
        let lines = math_block_lines(src);
        let with_math: Vec<_> = lines
            .iter()
            .filter(|l| l.runs.iter().any(|r| r.style.math))
            .collect();
        assert_eq!(with_math.len(), 1, "应恰好一行带公式");
        assert!(with_math[0].text.contains("mc^2"));
    }
}

#[cfg(test)]
mod highlight_layout_tests {
    use super::*;
    use antheia_markdown::parse;

    /// **`==文字==` 的样式必须活着走到排版层。**
    ///
    /// 用户报：工具栏有个高亮按钮，插进去的是 `==文字==`，但屏幕上
    /// 看不出高亮。解析层有 `style.highlight`（见
    /// `highlight_tests::marks_highlighted_text`），渲染层
    /// `decorations_for` 也读它 —— 那断点只可能在中间的排版层。
    #[test]
    fn highlight_style_survives_into_run_specs() {
        let src = "前 ==重点== 后\n";
        let doc = parse(src);
        let params = LayoutParams::default();
        let layout = layout_document(src, &doc, &params, None, false);
        let hl_runs: Vec<_> = layout
            .lines
            .iter()
            .flat_map(|l| l.runs.iter())
            .filter(|r| r.style.highlight)
            .collect();
        assert_eq!(
            hl_runs.len(),
            1,
            "排版层必须有一条 run 带 highlight，实际 {:?}",
            layout
                .lines
                .iter()
                .flat_map(|l| l.runs.iter())
                .map(|r| (r.len, r.style.highlight))
                .collect::<Vec<_>>()
        );
    }

    /// 标记本身（`==`）不该留在可见文字里。
    #[test]
    fn highlight_markers_are_not_visible_text() {
        let src = "前 ==重点== 后\n";
        let doc = parse(src);
        let params = LayoutParams::default();
        let layout = layout_document(src, &doc, &params, None, false);
        let text: String = layout.lines.iter().map(|l| l.text.as_str()).collect();
        assert!(text.contains("重点"), "内容要在，实际 {text:?}");
        assert!(!text.contains("=="), "== 标记不该出现在可见文字里，实际 {text:?}");
    }
}

#[cfg(test)]
mod table_gap_snap_tests {
    use super::*;

    /// 表格分隔线的间隙两侧都是内容：吸附取**更近**的一侧。
    ///
    /// 用户报的场景：在中间格末尾按 Delete，删掉的是隔壁格的字、
    /// 光标跳到别处 —— 根因是间隙一律吸到右端（进邻格）。
    #[test]
    fn table_gaps_snap_to_the_nearest_side() {
        let src = "| a | b |\n| - | - |\n| 1 | 2 |";
        let doc = antheia_markdown::parse(src);
        let params = LayoutParams::default();
        let layout = layout_document(src, &doc, &params, None, false);
        // 找表格行（含 gap 的那一行）
        let line = layout
            .lines
            .iter()
            .find(|l| l.table.is_some() && !l.gaps.is_empty())
            .expect("表格行应有隐藏分隔线的 gap");
        let gap = &line.gaps[0];
        // 靠近 gap 左端 → 吸到左端（留在左格）
        assert_eq!(
            line.snap_out_of_gaps(gap.src.start),
            gap.src.start,
            "贴近左端应吸到左端"
        );
        // 靠近 gap 右端 → 吸到右端（进入右格）
        assert_eq!(
            line.snap_out_of_gaps(gap.src.end),
            gap.src.end,
            "贴近右端应吸到右端"
        );
    }

    /// 非表格的间隙（列表标记、粗体标记）保持原语义：一律吸到右端
    /// （内容侧）。回归钉子。
    #[test]
    fn non_table_gaps_keep_snapping_right() {
        let src = "- 列表项\n";
        let doc = antheia_markdown::parse(src);
        let params = LayoutParams::default();
        let layout = layout_document(src, &doc, &params, None, false);
        let line = layout
            .lines
            .iter()
            .find(|l| !l.gaps.is_empty())
            .expect("列表行应有标记 gap");
        let gap = &line.gaps[0];
        assert_eq!(
            line.snap_out_of_gaps(gap.src.start),
            gap.src.end,
            "非表格 gap 保持吸到右端（内容侧）"
        );
    }
}
