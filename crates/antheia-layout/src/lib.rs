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
//! 标题用粗体，字宽就变了）。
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

mod block_id;
mod caret;
mod document;
mod incremental;
mod leaves;
mod line_plan;
mod params;
mod physical_line;
mod relayout;
mod runs;
mod table;
use block_id::*;
pub use caret::*;
pub use document::*;
pub use incremental::*;
use leaves::*;
pub use params::*;
use physical_line::*;
pub use relayout::*;
use runs::*;
use table::*;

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

#[cfg(test)]
mod tests;
