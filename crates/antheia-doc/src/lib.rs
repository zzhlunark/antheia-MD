//! 文档核心：唯一真相 + 撤销栈 + 光标/选区 + 命中测试。
//!
//! 铁律：本 crate 不依赖 gpui、不做文件 IO。它只保证「字节偏移」这一套
//! 坐标系在任何时候都自洽 —— 排版、绘制、命中、输入法全都问它要答案。
//!
//! ## 坐标系
//!
//! **全文只有一种坐标：UTF-8 字节偏移。** 不存行号、不存 display column、
//! 不存 UTF-16。只有在最后一层（喂给 IME）才转 UTF-16。
//! 理由：行号在编辑时会全部失效，UTF-16 对中日韩不直觉，而这几层里
//! 任何一处坐标系不一致都会表现为「光标系统性偏一点」，极难排查。

use std::{borrow::Cow, collections::HashMap, ops::Range};

use antheia_layout::{Layout, LayoutParams, LinePlan};
use antheia_markdown::{Block, BlockKind, Doc};
use ropey::Rope;

mod editing;
mod table;
pub use table::{TableEdit, TableReplacement, TableSelection};
pub mod search;
mod build;
mod edit;
mod heights;
mod query;
mod rebuild;
mod row_box;
mod undo;
pub use row_box::*;
pub use undo::*;

/// 选区。`anchor` 是锚点（可以大于 `head`，即「反向选择」），`head` 是活动端。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    pub fn caret(pos: usize) -> Self {
        Self {
            anchor: pos,
            head: pos,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
    /// 归一化后的区间，`start <= end`
    pub fn range(&self) -> Range<usize> {
        if self.anchor <= self.head {
            self.anchor..self.head
        } else {
            self.head..self.anchor
        }
    }
    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }
    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }
}

const SOURCE_SNAPSHOT_LIMIT: usize = 8 * 1024 * 1024;
/// `line_block` 里「这行不属于任何顶层块」的哨兵值。
///
/// 段落之间与文末的空行没有块认领它们，用 `u32::MAX` 表示
/// （真实块下标不可能到这个量级）。见 `block_of_line`。
const NO_BLOCK: u32 = u32::MAX;

/// `display_heights` 里「本行没有行内对象」的哨兵。
///
/// 用 `NAN` 而不是 `Option<f32>`：高度一定是有限非负数，`NAN` 不会与
/// 任何合法值相等（连它自己都不等），所以既能当哨兵又不需要额外的
/// 判别位 —— 数组因此从 8 字节/行 缩到 4 字节/行。见 `display_height`。
const NO_DISPLAY_HEIGHT: f32 = f32::NAN;

/// 块之间的额外间距，按正文字号与行高的倍数。
///
/// **这个常量必须只有一份。** 之前绘制层和文档层各写了一个
/// （0.28 vs 0.45），结果「找出哪些行可见」和「把这些行画在哪个 y」
/// 用的是两套算法 —— 光标因此整体错位，而且错得越多越离谱。
pub const BLOCK_GAP_RATIO: f32 = 0.45;

/// 一级缩进的宽度（字节数）。
///
/// **加缩进和减缩进必须用同一个值** —— 否则 Tab 加两级、退格减一级，
/// 用户会觉得「怎么也退不出去」。`indent_selection` 和
/// `delete_backward` 都读这里。
///
/// 2 是 Markdown 的常见选择：`  - 嵌套` 在 CommonMark 里会被解析成
/// 子列表（缩进 ≥ 2 即可），同时比 4 省横向空间。制表符按 1 个字符
/// 算（见 `delete_backward` 的处理）。
pub const INDENT_UNIT: usize = 2;

/// 大纲里的一项。
#[derive(Clone, Debug, PartialEq)]
pub struct OutlineItem {
    /// 1..=6
    pub level: u8,
    /// 标题文字，不含 `#`
    pub title: String,
    /// 标题所在行的**源码**起点
    pub offset: usize,
}

/// 排版诊断计数。旧项目的一条纪律：「没量过的数字不许写进结论」。
///
/// 全是整数，直接 `Copy` —— `stats()` 按值返回，调用方不用克隆。
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    /// 最近一次重建的总耗时（微秒）
    pub layout_us: u128,
    pub blocks: usize,
    pub lines: usize,
    /// 分段耗时。定位「重建慢」到底慢在哪一段用。
    ///
    /// 实测 20000 行文档重建要 380ms 且是**超线性**的，
    /// 光看总时间不知道该优化解析、排版还是索引。
    pub parse_us: u128,
    pub plan_us: u128,
    pub reindex_us: u128,
}

/// F-10：解析路径计数器（诊断用）。
///
/// 「大文档为什么慢」的第一问是「它在走增量还是全量」。这三把计数器
/// 回答这个问题：增量成功多少次、增量被解析器拒绝回退全量多少次、
/// 无凭证（撤销/重做等预期全量）多少次。
///
/// 全是整数，`Copy`；只在 `rebuild` 分发处 +1，热路径上是一次加法。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParseDiag {
    /// 增量解析成功（全文快照路径 + 轻量凭证路径合计）
    pub incremental: u64,
    /// 增量被解析器拒绝 → 回退全量（回车改块结构等）
    pub fallback_rejected: u64,
    /// 无凭证直接全量（undo / redo / 切视图参数 —— 预期行为，不算回退）
    pub full_no_voucher: u64,
}

impl ParseDiag {
    /// 全量解析总次数（回退 + 预期）。
    pub fn full_total(&self) -> u64 {
        self.fallback_rejected + self.full_no_voucher
    }

    /// 增量命中率（0.0..=1.0）。没编辑过时返回 1.0（没有回退可抱怨）。
    pub fn hit_rate(&self) -> f64 {
        let total = self.incremental + self.full_total();
        if total == 0 {
            return 1.0;
        }
        self.incremental as f64 / total as f64
    }
}

/// 光标在表格里的**删除上下文**（见 `Document::delete_forward`）。
#[derive(Debug, PartialEq, Eq)]
pub enum TableDeleteContext {
    /// 在某个格子的内容里（含恰好落在内容端点的情形），区间不含单元格 padding
    InCell(std::ops::Range<usize>),
    /// 在表格行的分隔符上（不属于任何格子）
    InSeparator,
    /// 不在表格里
    NotTable,
}

/// 文档。
/// PERF-03：大文档的轻量编辑凭证（见 `pending_light` 字段注释）。
#[derive(Clone, Debug)]
struct LightEdit {
    /// 被替换区间的旧内容（通常几个字节）
    old_text: String,
    prev_had_refdef: bool,
}

pub struct Document {
    rope: Rope,
    /// 每次内容变化自增，作为缓存键的一部分
    revision: u64,
    selection: Selection,
    undo: UndoStack,
    params: LayoutParams,
    doc: Doc,
    /// `doc` 对应的源码快照。小文档保留快照以支持增量重解析；大文档按需
    /// 从 Rope 生成，避免长期同时持有两份近似全文大小的文本存储。
    last_text: Option<String>,
    /// PERF-03：大文档（超过快照上限）不保留全文时的**轻量编辑凭证**。
    /// 增量重解析对旧文本的全部需求 = 被编辑区间的旧字节 + 旧文档是否
    /// 含引用定义；凭证在 `replace` 改动 Rope **之前**捕获，只占几个字节。
    pending_light: Option<LightEdit>,
    /// 当前文档是否包含引用定义（`]:`）。大文档路径用它替代对全文的
    /// `contains` 扫描 —— 只在编辑真正触碰 `]:` 时重算一次。
    prev_had_refdef: bool,
    /// 测试专用：轻量凭证路径被走过的次数。
    #[cfg(test)]
    light_parse_count: u32,
    /// F-10：解析路径计数器（诊断用，见 `ParseDiag`）。
    parse_diag: ParseDiag,
    /// 上一次 `replace` 的编辑区间，供 `rebuild` 做增量重解析。
    /// `rebuild` 消费掉它；没有它（换参数、切视图）就走全量。
    pending_edit: Option<antheia_markdown::Edit>,
    last_source_edit: Option<antheia_markdown::Edit>,
    layout: Layout,
    /// 上次重建时活跃的块，用于判断是否只需改 marker 可见性
    last_active: Option<usize>,
    /// 上次重建时光标所在的行。
    ///
    /// 与 `last_active` 成对：**只看块是不够的**。一个多行块（引用 /
    /// 代码块 / 表格 / 软换行段落）内上下移动光标时块没变，但
    /// 「哪一行露标记」变了 —— 漏掉这个信号，标记就停在原处不动。
    ///
    /// ⚠️ 这两个字段必须**同时**更新（`rebuild` 与 `rebuild_markers`
    /// 各有一处）。只写一个会让另一次判断用上过期值。
    last_caret_line: Option<antheia_layout::CaretLine>,
    /// 排版代数，每次 `rebuild` 递增。见 `generation()`。
    generation: u64,
    /// 每一行的 y 前缀和（相对内容顶）。
    ///
    /// 之前 `y_of_line(i)` 是 O(i) 线性累加，而绘制时对每个可见行都调一次
    /// —— 5000 行文档下就是每帧 O(n²)。更糟的是 `visible_range` 用的间距
    /// 跟 `y_of_line` 不一致（0.45 vs 0.28 倍行高），于是**找错的行、
    /// 画在错的 y 上**，光标就整体错位。改成前缀和后两个问题一起消失：
    /// 同一份数据、O(1)、不可能不一致。
    line_y: Vec<f32>,
    /// 行高数组（配合 line_y 恢复某行的高度）。**含实测覆盖**：
    /// 折行 / 媒体等实测高度会写进来，`height_at` 读它做前缀和。
    line_h: Vec<f32>,
    /// 行的**基线高度**（纯字体度量，`line.metrics.line_height`）。
    ///
    /// ⚠️ `line_h` 会被实测高度覆盖，不能再当「单个视觉行的高度」用 ——
    /// 表格拉窄产生折行后，`line_h` 是「折行数 × 行高」，拿它当行距
    /// 传给绘制，字形就会按几倍行距散开（「表格拉窄后特别高」）。
    /// `single_line_height_of` 读这一份。
    line_base_h: Vec<f32>,
    /// 仅保存超出字体度量的行内对象高度，按内容身份迁移，避免无关编辑导致跳动。
    measured_heights: HashMap<antheia_layout::BlockId, HashMap<usize, f32>>,
    /// 每行所属顶层块（配合前缀和判断块间是否要加间距）。
    ///
    /// 存 `u32` 而不是 `usize`：这是一个**每行都有、且永不缺席**的数组，
    /// 20000 行下 `usize` 是 160KB、`u32` 是 80KB。块下标不可能超过
    /// `u32::MAX`（那要 40 亿个顶层块），所以窄化是安全的。
    /// 对外仍以 `Option<usize>` 暴露（见 `block_of_line`），不下沉到调用方。
    line_block: Vec<u32>,
    /// 每行折行后占几个**视觉行**。默认 1。
    ///
    /// ## 为什么排版层要知道这个
    ///
    /// 一条源码行折行后会变成 N 个视觉行，画出来占 N 倍行高。
    /// 而 `antheia-layout` 只排版不测量宽度，算不出 N ——
    /// N 只有在 app 层用 gpui 排完字才知道。
    ///
    /// 以前这里假设每行都是 1 个视觉行，于是**任何折行的段落都会
    /// 盖住它后面的行**：用户看到的是「文字被吞了」。
    /// 我的测试文档每行都很短、从不折行，所以一直没暴露。
    line_visual: Vec<usize>,
    /// 图片 / 公式等行内对象的**实测显示高度**，按行下标存。
    ///
    /// 用 `f32::NAN` 当「本行没有行内对象」的哨兵，而不是
    /// `Option<f32>`：这是一个**每行一个**的数组，`Option<f32>` 因为对齐
    /// 是 8 字节，`f32` 是 4 字节 —— 20000 行下差 80KB，而其中绝大多数
    /// 都是「没有对象」。`NAN` 不可能是一个合法高度（高度一定是有限非负数），
    /// 所以拿它当哨兵不会与真实值混淆。
    display_heights: Vec<f32>,
    display_lines: Vec<usize>,
    /// 媒体块**激活**时追加在源码行之后的渲染高度（STABILITY R2）。
    ///
    /// 与 `display_heights` 不同，它是**加在自然高度上**的：激活的图片 /
    /// 公式块要同时显示源码（上）与渲染结果（下），源码行自身的高度仍由
    /// 折行实测决定，渲染结果的高度叠在它后面。若改用覆盖值，源码行一折行
    /// 覆盖值就过期，源码会压到图片上。生命周期与 `display_heights` 完全
    /// 一致：重建时清空、由 app 层每次同步重新写入。
    display_extra: Vec<f32>,
    extra_lines: Vec<usize>,
    /// 提示块折叠后被隐藏的排版行。与媒体高度分开保存，避免展开时
    /// 误清除图片等其他行内对象的实测高度。
    collapsed_lines: std::collections::HashSet<usize>,
    /// 折行信息是否已失效（字号/宽度/参数变了）。置位后下一次
    /// `reindex` 必须把 `line_visual` 全清成 1。
    wrap_dirty: bool,
    /// 块之间的额外间距（px）
    block_gap: f32,
    stats: Stats,
    /// 源码视图：显示所有 Markdown 标记
    pub show_all_markers: bool,
    /// 阅读模式：不显示任何标记、也不可编辑
    pub read_only: bool,
}

#[cfg(test)]
mod tests;
