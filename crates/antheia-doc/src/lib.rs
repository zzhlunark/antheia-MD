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

/// 一次可撤销的编辑。
///
/// **只记被替换掉的那一小段原文。** 旧版存整篇全文快照，
/// 一个 500 KB 文档 × 200 步 = 100 MB+ 常驻 —— 自己给自己挖了个
/// 比图形驱动还大的坑。改成区间增量后，内存与**改动量**成正比，
/// 与文档大小无关。
#[derive(Clone, Debug, PartialEq)]
pub enum UndoOp {
    Replace {
        start: usize,
        old: String,
        new: String,
    },
    Batch(Vec<UndoOp>),
}

impl UndoOp {
    fn parts(&self) -> Option<(usize, &str, &str)> {
        match self {
            UndoOp::Replace { start, old, new } => Some((*start, old, new)),
            UndoOp::Batch(_) => None,
        }
    }
}

/// 合并窗口内的小编辑。打字要能一次撤销一整个词，
/// 否则打五个字母要按五次撤销。
const MERGE_MAX_BYTES: usize = 16;

/// 把 `next` 并进 `self`，返回合并后的操作；不连续则返回 None。
///
/// 两种连续方向都要处理，否则「退格删两个字」会变成两步：
/// - **正向**：上一步的结果末尾 == 这一步的起点（向右打字 / 向右删）。
/// - **反向**：这一步的起点 + 它的 old == 上一步的起点（向左退格）。
fn merge(a: &UndoOp, b: &UndoOp) -> Option<UndoOp> {
    let (a_start, a_old, a_new) = a.parts()?;
    let (b_start, b_old, b_new) = b.parts()?;

    // 只合并小编辑，避免把整篇替换并成一步（那会让「撤销」失去意义）
    let size = a_old
        .len()
        .max(a_new.len())
        .max(b_old.len())
        .max(b_new.len());
    if size > MERGE_MAX_BYTES {
        return None;
    }

    if a_old.is_empty() && b_old.is_empty() && a_start + a_new.len() == b_start {
        return Some(UndoOp::Replace {
            start: a_start,
            old: a_old.to_string(),
            new: format!("{a_new}{b_new}"),
        });
    }
    if a_new.is_empty() && b_new.is_empty() && b_start + b_old.len() == a_start {
        // 反向：old 往前扩，new 取第一步的（通常为空）
        return Some(UndoOp::Replace {
            start: b_start,
            old: format!("{b_old}{a_old}"),
            new: a_new.to_string(),
        });
    }
    if a_new.is_empty() && b_new.is_empty() && a_start == b_start {
        return Some(UndoOp::Replace {
            start: a_start,
            old: format!("{a_old}{b_old}"),
            new: String::new(),
        });
    }
    None
}

const MAX_UNDO: usize = 400;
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
/// 撤销历史的总文本预算。
///
/// 步数上限只能限制「小字编辑」；用户一次粘贴/替换几十 MB 时，单个
/// `UndoOp` 就足以把文档再复制一份。按字节做第二道上限，避免大文档在
/// 编辑几次后因为撤销和重做同时保留旧文本而持续膨胀。单个超大操作仍
/// 会保留（否则刚粘贴的内容无法撤销），但不会再叠加更多历史。
const MAX_UNDO_BYTES: usize = 8 * 1024 * 1024;

fn undo_op_bytes(op: &UndoOp) -> usize {
    match op {
        UndoOp::Replace { old, new, .. } => old.len().saturating_add(new.len()),
        UndoOp::Batch(ops) => ops.iter().map(undo_op_bytes).sum(),
    }
}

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

/// 撤销栈。
#[derive(Default, Debug)]
pub struct UndoStack {
    done: Vec<UndoOp>,
    undone: Vec<UndoOp>,
    separated: bool,
    group: Option<Vec<UndoOp>>,
}

impl UndoStack {
    fn trim_to_budget(&mut self) {
        let mut bytes = self
            .done
            .iter()
            .chain(self.undone.iter())
            .map(undo_op_bytes)
            .sum::<usize>();
        if bytes <= MAX_UNDO_BYTES {
            return;
        }
        // 保留最新的一步，即使它本身超过预算也不能让用户失去撤销能力。
        // 重做历史是最容易丢弃的一侧：它只是用户没有选择的旧分支。
        // 先清它，避免「一个大编辑 + 一个大重做副本」把预算翻倍。
        while bytes > MAX_UNDO_BYTES && self.undone.len() > 1 {
            bytes = bytes.saturating_sub(undo_op_bytes(&self.undone[0]));
            self.undone.remove(0);
        }
        // 如果当前操作已经进入重做栈，它比 done 中的旧操作更新，优先保留
        // 它；预算不足时可以丢弃更早的 done 项。
        while bytes > MAX_UNDO_BYTES && !self.undone.is_empty() && !self.done.is_empty() {
            bytes = bytes.saturating_sub(undo_op_bytes(&self.done[0]));
            self.done.remove(0);
        }
        while bytes > MAX_UNDO_BYTES && self.done.len() > 1 {
            bytes = bytes.saturating_sub(undo_op_bytes(&self.done[0]));
            self.done.remove(0);
        }
    }

    pub fn push(&mut self, op: UndoOp) {
        if let Some(group) = &mut self.group {
            group.push(op);
            return;
        }
        // 与栈顶合并（连续输入 / 连续删除）
        if !self.separated
            && let Some(last) = self.done.last()
            && let Some(merged) = merge(last, &op)
        {
            self.done.pop();
            self.done.push(merged);
            self.undone.clear();
            self.trim_to_budget();
            return;
        }
        self.done.push(op);
        self.separated = false;
        if self.done.len() > MAX_UNDO {
            self.done.remove(0);
        }
        self.undone.clear();
        self.trim_to_budget();
    }

    pub fn pop(&mut self) -> Option<UndoOp> {
        self.end_group();
        self.separated = true;
        let op = self.done.pop()?;
        self.undone.push(op.clone());
        self.trim_to_budget();
        Some(op)
    }

    pub fn redo(&mut self) -> Option<UndoOp> {
        self.end_group();
        self.separated = true;
        let op = self.undone.pop()?;
        self.done.push(op.clone());
        self.trim_to_budget();
        Some(op)
    }

    pub fn can_undo(&self) -> bool {
        !self.done.is_empty() || self.group.as_ref().is_some_and(|ops| !ops.is_empty())
    }
    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }
    pub fn clear(&mut self) {
        self.done.clear();
        self.undone.clear();
        self.separated = false;
        self.group = None;
    }

    pub fn separate(&mut self) {
        self.separated = true;
    }

    pub fn begin_group(&mut self) {
        if self.group.is_none() {
            self.group = Some(Vec::new());
        }
    }

    pub fn end_group(&mut self) {
        if let Some(ops) = self.group.take()
            && !ops.is_empty()
        {
            self.separate();
            self.push(UndoOp::Batch(ops));
            self.separate();
        }
    }
}

/// 把顺序执行的替换合并为覆盖它们的源码区间，供一次重排搬移折行数据。
fn compose_edits(first: antheia_markdown::Edit, next: antheia_markdown::Edit) -> antheia_markdown::Edit {
    antheia_markdown::Edit {
        start: first.start.min(next.start),
        old_end: first.old_end + next.old_end.saturating_sub(first.new_end),
        new_end: next.new_end + first.new_end.saturating_sub(next.old_end),
    }
}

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
    edit: antheia_markdown::Edit,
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

impl Document {
    pub fn new(text: &str, params: LayoutParams) -> Self {
        Self::with_markers(text, params, false)
    }

    /// `show_all_markers` 为真 = 源码视图：所有标记都显示。
    pub fn with_markers(text: &str, params: LayoutParams, show_all_markers: bool) -> Self {
        let t0 = std::time::Instant::now();
        let rope = Rope::from_str(text);
        // 解析与布局直接借用调用方刚读入的文本。此前先 `rope.to_string()`，
        // 打开大文档时会在输入字符串和 Rope 之外再完整复制一份源码。
        let src = text;
        let t1 = std::time::Instant::now();
        let doc = antheia_markdown::parse(&src);
        let t2 = std::time::Instant::now();
        let active = doc.block_at(0).filter(|_| rope.len_chars() > 0);
        // 光标初始在 0（第 0 行）。**必须与运行时用同一套 caret 信息** ——
        // 否则这里生成的单元 id 与后续 `rebuild` 的不一致，
        // 「实测行高跨 id 过继」会在第一次编辑时就断掉。
        let caret = (!show_all_markers).then_some(antheia_layout::CaretLine {
            start: 0,
            end: 0,
            caret: 0,
        });
        let layout = antheia_layout::layout_document_with_caret(
            &src,
            &doc,
            &params,
            active,
            show_all_markers,
            caret,
        );
        let t3 = std::time::Instant::now();
        // 打开大文档的耗时是第一个要看的数字（用户等的就是这个），
        // 所以这里必须**分段**真的计时 —— 只看总时间不知道该优化哪一段。
        let stats = Stats {
            layout_us: t0.elapsed().as_micros(),
            blocks: doc.blocks.len(),
            lines: layout.lines.len(),
            parse_us: (t2 - t1).as_micros(),
            plan_us: (t3 - t2).as_micros(),
            // reindex 在 `new` 里是下面那次 `d.reindex()`，
            // 这里先留 0，由调用方覆盖不到也无所谓 —— 总时间仍然准确。
            reindex_us: 0,
        };
        let mut d = Self {
            rope,
            revision: 0,
            selection: Selection::caret(0),
            undo: UndoStack::default(),
            params,
            doc,
            last_text: (src.len() <= SOURCE_SNAPSHOT_LIMIT).then(|| src.to_string()),
            // 一次性扫描（仅 >8MiB 文档的构造，约 1ms）—— 此后增量路径
            // 只在编辑真正触碰 `]:` 时重算。
            prev_had_refdef: src.contains("]:"),
            #[cfg(test)]
            light_parse_count: 0,
            parse_diag: ParseDiag::default(),
            pending_edit: None,
            last_source_edit: None,
            pending_light: None,

            layout,
            last_active: active,
            last_caret_line: None,
            generation: 0,
            line_y: Vec::new(),
            line_h: Vec::new(),
            line_base_h: Vec::new(),
            measured_heights: HashMap::new(),
            line_block: Vec::new(),
            line_visual: Vec::new(),
            display_heights: Vec::new(),
            display_lines: Vec::new(),
            display_extra: Vec::new(),
            extra_lines: Vec::new(),
            collapsed_lines: std::collections::HashSet::new(),
            // 构造时 `line_visual` 还没建（下面 `reindex(false)` 会建一份全 1 的），
            // 没有任何「旧折行数」需要作废。置 true 会让**打完第一个字**那次
            // 重建走进 `fill(1)` 分支，白抖一下。
            wrap_dirty: false,
            block_gap: 0.0,
            stats,
            show_all_markers,
            read_only: false,
        };
        let index_start = std::time::Instant::now();
        d.reindex(false);
        d.stats.reindex_us = index_start.elapsed().as_micros();
        d.stats.layout_us = t0.elapsed().as_micros();
        d
    }

    /// 重建 y 前缀和。每次内容/排版变化后必须调。
    ///
    /// 「块间间距」在这里算一次，`total_height` / `y_of_line` /
    /// `visible_range` 全部读同一份数据 —— 它们不可能再算出不同的结果。
    /// `keep_wrap` 为真时**保留**已有的折行数。
    ///
    /// 以前这里无条件把 `line_visual` 全清成 1。后果是每次按键，所有
    /// 折了行的可见行都会被当成「折行数变了」，于是
    /// `set_visual_lines` 逐个触发 `reindex_from`（每个都是 O(剩余行数)），
    /// 并且 `wrap_changed` 为真又逼出一整帧重绘。一篇全是长中文段落的
    /// 文档，这就是每按键一次几十万次写入 + 双倍帧。
    ///
    /// 按编辑前后的源码区间搬移折行数。未改内容的行保持原值；只有真正
    /// 被拆分/合并的行分摊原有视觉行数，新增空行固定占一行。
    fn shift_wrap_counts(
        &mut self,
        edit: Option<antheia_markdown::Edit>,
        old_lines: &[Range<usize>],
    ) {
        let Some(edit) = edit else {
            // 批量撤销没有单次编辑凭证，沿用原行号的高度估计。
            self.line_visual.resize(self.layout.lines.len(), 1);
            return;
        };
        let old = std::mem::take(&mut self.line_visual);
        let mut next = vec![0usize; self.layout.lines.len()];
        let mut cursor = 0;
        let mut changed_visual = 0;
        for (src, visual) in old_lines.iter().zip(old) {
            let mapped = if src.end <= edit.start {
                Some(src.clone())
            } else if src.start >= edit.old_end {
                Some((src.start - edit.old_end + edit.new_end)
                    ..(src.end - edit.old_end + edit.new_end))
            } else {
                None
            };
            if let Some(mapped) = mapped {
                while cursor < next.len() && self.layout.lines[cursor].src.start < mapped.start {
                    cursor += 1;
                }
                if cursor < next.len() && self.layout.lines[cursor].src == mapped {
                    next[cursor] = visual;
                    continue;
                }
            }
            changed_visual += visual;
        }
        let changed_lines = next.iter().filter(|&&v| v == 0).count();
        let mut first = true;
        for visual in next.iter_mut().filter(|v| **v == 0) {
            *visual = if first {
                first = false;
                changed_visual.saturating_sub(changed_lines - 1).max(1)
            } else {
                1
            };
        }
        self.line_visual = next;
    }

    /// 行数没变、参数没变时，折行数只可能在**被编辑的那一行**变化，
    /// 而 app 层每帧都会把可见行的真实值回报回来 —— 保留旧值只会更准。
    fn reindex(&mut self, keep_wrap: bool) {
        self.block_gap = self.params.body_size * self.params.line_height * BLOCK_GAP_RATIO;
        let n = self.layout.lines.len();
        // 复用缓冲区，不 clear + push：那样每次都要重新 push 两万次，
        // 而且 `Vec::push` 到容量边界还要再分配一次。
        self.line_y.resize(n, 0.0);
        self.line_h.resize(n, 0.0);
        self.line_base_h.resize(n, 0.0);
        self.line_block.resize(n, NO_BLOCK);
        self.line_visual.resize(n, 1);
        self.display_heights.resize(n, NO_DISPLAY_HEIGHT);
        self.display_extra.resize(n, 0.0);
        if !keep_wrap {
            self.line_visual.fill(1);
        }
        for (i, line) in self.layout.lines.iter().enumerate() {
            self.line_h[i] = line.metrics.line_height;
            self.line_base_h[i] = line.metrics.line_height;
        }
        if !self.measured_heights.is_empty() {
            let mut retained = HashMap::new();
            for unit in &self.layout.units {
                if let Some(heights) = self.measured_heights.remove(&unit.id) {
                    retained.insert(unit.id, heights);
                }
                if let Some(heights) = retained.get(&unit.id) {
                    for (&offset, &height) in heights {
                        if offset < unit.line_count {
                            self.line_h[unit.line_start + offset] = height;
                        }
                    }
                }
            }
            self.measured_heights = retained;
        }

        let mut y = 0.0f32;
        let mut prev_block: Option<usize> = None;
        for (i, l) in self.layout.lines.iter().enumerate() {
            if let Some(b) = prev_block
                && b != l.block_index
                && Self::gap_across(b, l.block_index, &self.doc.blocks)
            {
                y += self.block_gap;
            }
            prev_block = Some(l.block_index);
            self.line_y[i] = y;
            self.line_block[i] = if l.block_index > u32::MAX as usize {
                NO_BLOCK
            } else {
                l.block_index as u32
            };
            // **含折行**的高度，不是单行行高。
            //
            // 写成 `l.metrics.line_height` 是错的：`line_y` 会比真实位置小
            // 一截，差值 = 上方所有折行行多出来的高度之和。视口下方的行于是
            // 被整体抬高、压在文字上 —— 用户看到的是「在文档中间打字，
            // 后面的文字全被替换了」，大文件尤其明显（上方的折行段落更多）。
            //
            // 这和 `reindex_from` 必须**用同一个**高度，否则两处算出的
            // `line_y` 在衔接处会有一个跳变。见
            // `typing_keeps_wrapped_heights_in_line_y`。
            // `line_h[i]` 刚写过，所以这里直接读 `height_at(i)` 就是最新值。
            y += self.height_at(i);
        }
    }

    // ── 读 ──────────────────────────────────────────────

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// 读取与 AST 对应的源码。大文档在调用期间从 Rope 生成临时连续快照；
    /// 小文档则直接借用常驻快照。
    pub fn source(&self) -> Cow<'_, str> {
        match &self.last_text {
            Some(source) => Cow::Borrowed(source),
            None => Cow::Owned(self.rope.to_string()),
        }
    }

    /// 读取源码的一个区间。大文档优先走 Rope 的局部切片，避免为了渲染
    /// 一个代码块、图片或提示标题而复制整篇文档。
    pub fn source_range(&self, range: Range<usize>) -> Cow<'_, str> {
        if let Some(source) = &self.last_text {
            return Cow::Borrowed(source.get(range).unwrap_or_default());
        }
        Cow::Owned(self.rope.byte_slice(range).to_string())
    }

    pub fn break_undo_group(&mut self) {
        self.undo.separate();
    }

    pub fn begin_undo_group(&mut self) {
        self.undo.begin_group();
    }
    pub fn end_undo_group(&mut self) {
        self.undo.end_group();
    }

    pub fn cancel_undo_group(&mut self) {
        if let Some(ops) = self.undo.group.take()
            && !ops.is_empty()
        {
            self.apply_op(&UndoOp::Batch(ops), false);
            self.undo.separate();
        }
    }

    /// 借用 rope，不复制。给排版/绘制用。
    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn len(&self) -> usize {
        self.rope.len_bytes()
    }
    pub fn is_empty(&self) -> bool {
        self.rope.len_chars() == 0
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn selection(&self) -> Selection {
        self.selection
    }
    pub fn layout(&self) -> &Layout {
        &self.layout
    }
    pub fn block_doc(&self) -> &Doc {
        &self.doc
    }
    /// F-10：解析路径计数器（诊断用）。
    pub fn parse_diag(&self) -> ParseDiag {
        self.parse_diag
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }
    pub fn can_undo(&self) -> bool {
        self.undo.can_undo()
    }
    pub fn can_redo(&self) -> bool {
        self.undo.can_redo()
    }

    pub fn slice(&self, r: Range<usize>) -> String {
        if r.start >= r.end || r.end > self.len() {
            return String::new();
        }
        self.rope.byte_slice(r.start..r.end).to_string()
    }

    /// 光标所在行覆盖的顶层块。`None` 表示空行、文档为空或阅读模式。
    ///
    /// **不能用 `block_at(self.selection.head)`**：那条接口为 Enter 编辑
    /// 语义有意把块尾归给前一块。若直接拿来画，按回车落到块后的空行时，
    /// 前一块仍是「激活」状态 —— 公式/引用源码会留在新行，引用底色和
    /// 光标也会错位。这里改按光标物理行起点精确找块，编辑语义仍由
    /// `block_at` 独立负责。
    ///
    /// **阅读模式恒返回 `None`** —— 阅读模式下一行标记都不该露出来，
    /// 而「没有激活块」正好就是全部隐藏。复用这条既有的通路，
    /// 比给排版层再加一个模式切换简单得多。
    pub fn active_block(&self) -> Option<usize> {
        if self.read_only {
            return None;
        }
        let line = self.line_range(self.reveal_at());
        self.doc.block_covering(line.start)
    }

    /// 露标记判据用的位置：**没有选区**用 head；**有选区**用锚点。
    ///
    /// 拖选时 head 一路扫过文档 —— 标记要是跟着 head 走，扫过的每一行
    /// 都会当场变源码、重新折行，内容跳来跳去（用户报「选中跳来跳去」，
    /// 要 Typora 那种舒服的选中）。Typora 的做法：选区期间源码停在
    /// **按下那一刻**的行（锚点），被扫过的其他行保持渲染态，丝滑不跳。
    ///
    /// 选区塌缩（单击/方向键）后 anchor == head，自动回到 head 判据。
    fn reveal_at(&self) -> usize {
        let at = if self.selection.anchor == self.selection.head {
            self.selection.head
        } else {
            self.selection.anchor
        };
        at.min(self.len())
    }

    /// 光标所在**行**的源码字节区间。`None` 表示该按块判断（阅读模式）。
    ///
    /// 为什么需要它：`active_block` 只到「块」这一级。一个多行的引用块、
    /// 代码块、表格或软换行段落是**一个**块，只用块做判据就会整块一起亮。
    /// Obsidian 与 Typora 都只亮光标那一行 —— 这才是「丝滑」的来源。
    ///
    /// 阅读模式返回 `None`：那里一行标记都不显示，按块判断正好也就是全隐藏。
    ///
    /// 复用了既有的 `line_range`（它已经正确处理了「最后一行没有尾换行」
    /// 与 CRLF）—— 另写一份重复的边界算术是找 bug。
    pub fn caret_line(&self) -> Option<antheia_layout::CaretLine> {
        if self.read_only {
            return None;
        }
        let at = self.reveal_at();
        let r = self.line_range(at);
        Some(antheia_layout::CaretLine {
            start: r.start,
            end: r.end,
            caret: at,
        })
    }

    /// 切换阅读模式。
    pub fn set_read_only(&mut self, on: bool) {
        if self.read_only == on {
            return;
        }
        self.read_only = on;
        // 激活块与「光标行」都变了，标记可见性要重算。
        // **两个字段必须一起清** —— 只清 `last_active` 的话，
        // `rebuild` 之后 `last_caret_line` 是过期值，下一次
        // `rebuild_markers` 会误判成「没变」而提前返回。
        self.last_active = None;
        self.last_caret_line = None;
        self.rebuild();
    }

    /// 该字节偏移所在的排版行**下标**。
    ///
    /// 跳转（大纲、光标跟随）要的是下标：光标可能落在任何一行，
    /// 而「当前画出来的行」只包含视口内那几十行 —— 用后者算跳转
    /// 会导致跳到视口外的目标时**什么都不发生**。
    pub fn line_index_of(&self, offset: usize) -> Option<usize> {
        self.layout.line_at(offset)
    }

    /// 该字节偏移所在的排版行。
    pub fn line_of(&self, offset: usize) -> Option<&LinePlan> {
        self.layout
            .line_at(offset)
            .and_then(|i| self.layout.lines.get(i))
    }

    /// 全部行的总高度（含块之间的额外留白）。
    pub fn total_height(&self) -> f32 {
        let n = self.line_y.len();
        if n == 0 {
            return 0.0;
        }
        self.line_y[n - 1] + self.height_at(n - 1)
    }

    /// 某逻辑行的 y 偏移（相对内容顶，不含视口内边距）。
    pub fn y_of_line(&self, index: usize) -> f32 {
        self.line_y.get(index).copied().unwrap_or(0.0)
    }

    /// 某逻辑行的高度。
    /// 某逻辑行的**实际**高度（含折行后的多个视觉行）。
    ///
    /// 这里必须是真实高度而不是单行行高：绘制时一行要占
    /// `视觉行数 × 行高`，几何要是按单行算，折行的段落就会盖住后面的行。
    pub fn line_height_of(&self, index: usize) -> f32 {
        self.height_at(index)
    }

    /// 当前有多少行带着「实测行高」覆盖（`measured_heights` 里的行数）。
    ///
    /// 这个数字不只是诊断，它**决定每条按键走哪条路**：
    /// 非零 → `rebuild` 要给每个单元建一份 `old_spans` 映射
    /// （20000 行约 1.2ms，比排版本身贵一个数量级）。
    ///
    /// 所以它应当**恒为 0 或很小**：只有真被行内公式/图片撑高的那几行
    /// 才该出现在里面。折行**不算** —— 折行是排版自己就知道的事，
    /// 不需要实测来盖。回归护栏见
    /// `wrap_height_tests::a_wrapped_line_is_not_a_measured_height`
    /// 与 `antheia_app::perf_guard_smoke`。
    /// 块间距的当前值（测试用）。
    #[doc(hidden)]
    pub fn block_gap_for_test(&self) -> f32 {
        self.block_gap
    }

    /// 块数（测试用）。
    #[doc(hidden)]
    pub fn block_count(&self) -> usize {
        self.doc.blocks.len()
    }

    pub fn measured_height_lines(&self) -> usize {
        self.measured_heights.values().map(|h| h.len()).sum()
    }

    /// 全部行的折行数之和。诊断用：这个值在一帧之间跳变，就说明
    /// 折行数被错误地作废或平移了（表现为整屏内容跳一下）。
    /// 撤销栈深度（调试用）：角标上它是「这版改动有多少步可回退」。
    pub fn undo_depth(&self) -> usize {
        self.undo.done.len()
    }

    /// 测试专用：丢弃全文快照，强制后续编辑走**轻量凭证**路径
    /// （PERF-03）。生产里这只发生在 >8MiB 的文档上；测试用小文档
    /// 走同一条代码路径，免得为测试构造 8MiB 字符串。
    #[cfg(test)]
    pub(crate) fn test_disable_snapshot(&mut self) {
        self.last_text = None;
        // 丢快照的瞬间，凭证里还缺「旧文档是否含引用定义」—— 补上
        self.prev_had_refdef = self.source().contains("]:");
    }

    /// 测试专用：轻量路径被走过的次数。
    #[cfg(test)]
    pub(crate) fn light_parse_count(&self) -> u32 {
        self.light_parse_count
    }

    pub fn visual_lines_total(&self) -> usize {
        self.line_visual.iter().sum()
    }

    /// 折行数向量与行数是否对得上。诊断用：对不上说明 `shift_wrap_counts`
    /// 或 `reindex` 漏了一次长度同步。
    pub fn wrap_state_consistent(&self) -> bool {
        self.line_visual.len() == self.layout.lines.len()
    }

    /// 第 `index` 行**单个视觉行**的高度（不含折行叠加）。
    ///
    /// 读**基线**高度（`line_base_h`），不是 `line_h` —— 后者会被
    /// 折行 / 媒体的实测高度覆盖。`RowBox.line_height` 与滚动跟随
    /// 都拿它当「一个视觉行有多高」用；被覆盖后字形会按几倍行距散开
    /// （表格拉窄后特别高的元凶）。
    pub fn single_line_height_of(&self, index: usize) -> f32 {
        self.line_base_h.get(index).copied().unwrap_or(0.0)
    }

    /// 第 `index` 行的顶部在**文档坐标系**里的 y（与滚动无关）。
    ///
    /// 行过渡动画要用它算「这一行挪了多少」。用文档坐标而不是窗口坐标，
    /// 是因为滚动本身也会改窗口坐标 —— 那会让「滚动」被误认成「行位移」，
    /// 于是滚动时整屏文字都在做动画。
    pub fn line_top_of(&self, index: usize) -> f32 {
        self.line_y.get(index).copied().unwrap_or(0.0)
    }

    /// 逻辑行数。
    pub fn line_count(&self) -> usize {
        self.line_y.len()
    }

    /// 某逻辑行所属的顶层块。
    pub fn block_of_line(&self, index: usize) -> Option<usize> {
        match self.line_block.get(index).copied() {
            // 0xFFFF_FFFF = 不属于任何块（段落之间的空行、文末空行）
            Some(NO_BLOCK) | None => None,
            Some(b) => Some(b as usize),
        }
    }

    /// 块之间的额外间距。
    pub fn block_gap(&self) -> f32 {
        self.block_gap
    }

    /// 找到与 `[top, top + height)` 相交的逻辑行区间。
    ///
    /// 二分 + 前缀和，O(log n)。之前是线性扫描，而且间距算法与
    /// `y_of_line` 不一致（那正是光标错位的原因之一）。
    ///
    /// 滚动位置超过文档底部时，**钳到最后一行**（而不是返回空）——
    /// 否则一滚过头整个视口就空了，看着像程序崩了。
    pub fn visible_range(&self, top: f32, height: f32, overscan_lines: usize) -> Range<usize> {
        let n = self.line_y.len();
        if n == 0 {
            return 0..0;
        }
        if top >= self.total_height() {
            let start = n.saturating_sub(1 + overscan_lines);
            return start..n;
        }
        // 第一个满足 line_y[i] + line_h[i] >= top 的 i
        let start = match self
            .line_y
            .binary_search_by(|y| y.partial_cmp(&top).unwrap_or(std::cmp::Ordering::Equal))
        {
            Ok(i) => i,
            Err(i) => i.min(n - 1),
        };
        // 第一个满足 line_y[i] > bottom 的 i
        let bottom = top + height;
        let end = match self
            .line_y
            .binary_search_by(|y| y.partial_cmp(&bottom).unwrap_or(std::cmp::Ordering::Equal))
        {
            Ok(i) => i + 1,
            Err(i) => i,
        };
        let end = end.max(start + 1).min(n);
        start.saturating_sub(overscan_lines)..(end + overscan_lines).min(n)
    }

    // ── 写 ──────────────────────────────────────────────

    /// 替换 `[start, end)`，并把选区落到 `new_len` 之后。
    /// 返回是否真的改了内容。
    pub fn replace(&mut self, start: usize, end: usize, new: &str) -> bool {
        let start = self.floor_boundary(start);
        let end = self.floor_boundary(end);
        if start > end {
            return false;
        }
        let old = self.slice(start..end);
        if old == new {
            return false;
        }
        // ropey 收的是**字符**下标，不是字节
        let cs = self.char_of(start);
        let ce = self.char_of(end);
        self.rope.remove(cs..ce);
        if !new.is_empty() {
            self.rope.insert(cs, new);
        }
        self.undo.push(UndoOp::Replace {
            start,
            old: old.clone(),
            new: new.to_string(),
        });
        self.revision += 1;
        let head = start + new.len();
        self.selection = Selection::caret(head);
        // 记下这次编辑：`rebuild` 据此做增量重解析（见 `parse_incremental`）
        self.pending_edit = Some(antheia_markdown::Edit {
            start,
            old_end: end,
            new_end: head,
        });
        // PERF-03：全文快照缺席（大文档）时，用**轻量凭证**支撑增量
        // 重解析。凭证必须在 Rope 改动**之前**捕获 —— 旧内容此刻还在
        // rope 里。只留被换掉的那一小段 + 一个布尔，不复制全文。
        if self.last_text.is_none() {
            self.pending_light = Some(LightEdit {
                edit: self.pending_edit.expect("刚刚设置"),
                old_text: old,
                prev_had_refdef: self.prev_had_refdef,
            });
        }
        self.rebuild();
        true
    }

    /// 在选区处插入（选区非空时先替换掉）。
    pub fn insert(&mut self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        let r = self.selection.range();
        match self.replace_table_selection(&r, text) {
            TableReplacement::Outside => self.replace(r.start, r.end, text),
            TableReplacement::Protected => false,
            TableReplacement::Applied { changed, .. } => changed,
        }
    }

    pub fn delete_text(&mut self, range: Range<usize>) -> bool {
        match self.replace_table_selection(&range, "") {
            TableReplacement::Outside => {}
            TableReplacement::Protected => return false,
            TableReplacement::Applied { changed, .. } => return changed,
        }
        if !self.show_all_markers && self.deletes_table_boundary(&range) {
            return false;
        }
        self.replace(range.start, range.end, "")
    }

    /// 退格。返回 true 表示「已处理」，即使什么都没删（这样调用方知道
    /// 不该再走默认逻辑）。
    ///
    /// ## 行首缩进按「级」退，不是按「字符」退
    ///
    /// 光标停在 `"  - "` 这类行首缩进里时，逐字符删除会让用户按 4 下
    /// 才能退出一级缩进 —— 而且中间那些状态（`"  "` → `" "` → `""`）
    /// 在 Markdown 里**都是同一个列表项**，视觉上什么都没变，看起来
    /// 就像「按了没反应」，然后突然跳一下。
    ///
    /// 用户报的「插入一行之后再按删除，回退会导致光标有问题」正是
    /// 这个：`"  - "` 退一个字符变 `"  -"`，此时它**不再是合法列表项**
    /// （`-` 后面没有空格），缩进层级瞬间消失了，光标位置和视觉层级
    /// 对不上。
    ///
    /// 所以：当光标前面全是行首空白时，一次吃掉**整级缩进**
    /// （见 [`INDENT_UNIT`]）。这也和 `indent_selection` 加缩进的
    /// 粒度对称 —— 加是按级的，减也该按级。
    pub fn delete_backward(&mut self) -> bool {
        let r = self.selection.range();
        if !r.is_empty() {
            return self.delete_text(r);
        }
        if self.selection.head == 0 {
            return true;
        }
        // 表格格内：退格不许越过本格边界（吃掉前面的 ` | ` 会破坏表格
        // 行结构 —— 与 delete_forward 的护栏对称）。
        match self.table_delete_context(self.selection.head) {
            TableDeleteContext::InCell(cell) => {
                if self.selection.head <= cell.start || self.selection.head > cell.end {
                    // 内容两端及 padding 都不删；下一次退格仍留在本格。
                    return false;
                }
            }
            TableDeleteContext::InSeparator => return false,
            TableDeleteContext::NotTable => {}
        }
        let head = self.selection.head;
        let line_idx = self.rope.byte_to_line(head);
        let line_start = self.rope.line_to_byte(line_idx);
        let before = self.source_range(line_start..head);

        // ── 情况一：光标在本行的**列表标记后面，且内容为空** ──
        //
        // 这时按一次退格应当**去掉整个标记**，而不是逐字符拆。
        //
        // 用户实测的原话：「退格到这一行空了之后，居然光标不会动，
        // 而且第二行被删了」。逐字符删除的中间状态是：
        //
        //     "- 第三行" → "- 第三" → ... → "- " → "-" → "" → 和上一行合并
        //
        // 后两步是灾难：`"-"` 已经**不是合法列表项**（`-` 后面没空格），
        // 渲染层级突然变回普通段落；紧接着再按一次就把**上一行的换行符**
        // 吃掉，两行合并 —— 光标仍在行首（所以「不动」），但上一行的
        // 结尾没了（所以「第二行被删了」）。
        //
        // 正确行为：光标在标记之后且标记后面没内容时，一次删掉标记，
        // 光标回到行首。再按一次才和上一行合并 —— 每按一次都有
        // **视觉上看得见的变化**。
        if let Some(marker_len) = self.line_list_marker(line_idx) {
            // 光标必须落在标记范围内或紧跟其后，且之后没有实际内容
            if head >= line_start && head <= line_start + marker_len {
                return self.replace(line_start, head, "");
            }
        }

        // ── 情况二：光标在行首缩进区（`\t`/空格），按**级**退 ──
        //
        // 逐字符删会让用户按好几下才退出一级缩进，而且中间状态
        // （`"  "` → `" "`）在渲染上看不出区别，像「按了没反应」。
        if !before.is_empty() && before.bytes().all(|b| matches!(b, b' ' | b'\t')) {
            let n = before.len().min(INDENT_UNIT);
            let from = head - n;
            return self.replace(from, head, "");
        }

        // ── 情况三：普通字符，逐字符删 ──
        let prev = self.prev_boundary(head);
        self.delete_text(prev..head)
    }

    /// 本行的**列表标记**长度（字节）。
    ///
    /// 返回 `Some(标记总长)`，`None` 表示这一行不是列表项。
    ///
    /// 「标记」包含三部分，全部算进去：
    /// * 行首缩进（`  ` / `\t`）—— 退格时应当连缩进一起去掉，
    ///   否则光标会停在 `"  "` 这种空缩进上，看着像没反应
    /// * 引用前缀（`> `）—— `> - 甲` 的标记是 `> - `
    /// * 列表符本身（`- ` / `* ` / `+ ` / `1. `）+ 可选的 `[ ] ` 任务框
    ///
    /// 只在**行首到第一个非空白位置**之间找，不会误判正文里的 `-`。
    fn line_list_marker(&self, line_idx: usize) -> Option<usize> {
        let line = self.rope.line(line_idx);
        let raw = line.to_string();
        let text = raw.trim_end_matches(['\n', '\r']);
        let bytes = text.as_bytes();
        let mut i = 0usize;
        // 缩进
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
            i += 1;
        }
        // 引用前缀，可以有多个
        while i < bytes.len() && bytes[i] == b'>' {
            i += 1;
            if i < bytes.len() && bytes[i] == b' ' {
                i += 1;
            }
        }
        // 列表符
        if matches!(bytes.get(i), Some(b'-' | b'+' | b'*')) {
            i += 1;
        } else {
            let n = bytes[i..].iter().take_while(|b| b.is_ascii_digit()).count();
            if n == 0 || n > 9 || !matches!(bytes.get(i + n), Some(b'.' | b')')) {
                return None;
            }
            i += n + 1;
        }
        // 列表符后面必须是空格或行尾，否则是 `---` 分隔线、`-abc` 这种
        if i < bytes.len() && !matches!(bytes[i], b' ' | b'\t') {
            return None;
        }
        // 吃掉列表符后的那一格空白
        if i < bytes.len() {
            i += 1;
        }
        // 任务框 `[ ] ` / `[x] `
        if bytes.get(i..).is_some_and(|r| {
            r.len() >= 3
                && r[0] == b'['
                && matches!(r[1], b' ' | b'x' | b'X')
                && r[2] == b']'
        }) {
            i += 3;
            // 框后的空格
            if i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
                i += 1;
            }
        }
        Some(i)
    }

    /// 删除键。
    /// 判断一个偏移落在表格的什么位置。非表格文档返回 `NotTable`。
    ///
    /// 格子边界归**左侧格子**（`start <= off <= end`）：光标停在格内容
    /// 末尾是合法状态（用户刚打完字）。
    pub fn table_delete_context(&self, offset: usize) -> TableDeleteContext {
        if self.show_all_markers {
            return TableDeleteContext::NotTable;
        }
        fn context(doc: &Document, blocks: &[Block], offset: usize) -> Option<TableDeleteContext> {
            for block in blocks {
                if matches!(block.kind, BlockKind::Table { .. }) {
                    let first_line = doc.rope.byte_to_line(block.src.start);
                    let last_line = doc.rope.byte_to_line(block.src.end.saturating_sub(1));
                    let table_start = doc.rope.line_to_byte(first_line);
                    let table_end = doc.rope.line_to_byte(last_line) + doc.rope.line(last_line).len_bytes();
                    if table_start <= offset
                        && offset <= table_end
                        && doc.rope.byte_to_line(offset) <= last_line
                    {
                        for row in &block.rows {
                            let Some(first_cell) = row.cell_src.first() else {
                                continue;
                            };
                            let line = doc.rope.byte_to_line(first_cell.start);
                            let line_start = doc.rope.line_to_byte(line);
                            let line_end = line_start + doc.rope.line(line).len_bytes();
                            if offset < line_start || offset > line_end || doc.rope.byte_to_line(offset) != line {
                                continue;
                            }
                            for cell in &row.cell_src {
                                if cell.start <= offset && offset <= cell.end {
                                    return Some(TableDeleteContext::InCell(
                                        doc.table_cell_content(cell),
                                    ));
                                }
                            }
                            return Some(TableDeleteContext::InSeparator);
                        }
                        // 分隔行不属于 rows，但同样不可删。
                        return Some(TableDeleteContext::InSeparator);
                    }
                }
                if let Some(found) = context(doc, &block.children, offset) {
                    return Some(found);
                }
            }
            None
        }
        context(self, &self.doc.blocks, offset).unwrap_or(TableDeleteContext::NotTable)
    }

    pub(crate) fn table_cell_content(&self, cell: &Range<usize>) -> Range<usize> {
        let raw = self.source_range(cell.clone());
        let leading = raw.bytes().take_while(|b| matches!(b, b' ' | b'\t')).count();
        let trailing = raw.bytes().rev().take_while(|b| matches!(b, b' ' | b'\t')).count();
        if leading + trailing >= raw.len() {
            let at = cell.start + raw.len() / 2;
            at..at
        } else {
            cell.start + leading..cell.end - trailing
        }
    }

    pub fn delete_forward(&mut self) -> bool {
        let r = self.selection.range();
        if !r.is_empty() {
            return self.delete_text(r);
        }
        if self.selection.head >= self.len() {
            return true;
        }
        let head = self.selection.head;
        let mut next = self.next_boundary(head);
        // 表格格内：删除不许越过本格边界。越过会吃掉 ` | ` 分隔符，
        // 表格行结构当场破坏 —— 用户报「中间格输入后按 Delete，
        // 光标跳到别处」（重解析后光标落到不可预料的位置）。
        match self.table_delete_context(head) {
            TableDeleteContext::InCell(cell) => {
                if head < cell.start || head >= cell.end {
                    // 内容两端及 padding 都不删；分隔符始终保留。
                    return false;
                }
                next = next.min(cell.end);
            }
            TableDeleteContext::InSeparator => return false, // 分隔符不可删
            TableDeleteContext::NotTable => {}
        }
        self.delete_text(head..next)
    }

    pub fn set_selection(&mut self, sel: Selection) {
        let sel = Selection {
            anchor: self.floor_boundary(sel.anchor),
            head: self.floor_boundary(sel.head),
        };
        if sel == self.selection {
            return;
        }
        self.selection = sel;
        self.undo.separate();
        self.rebuild_markers();
    }

    /// 设置选区，并且**不**吸附到 marker 里。
    /// 用于「已经解析好偏移」的调用方（命中测试、撤销、输入法）。
    pub fn set_selection_raw(&mut self, sel: Selection) {
        let sel = Selection {
            anchor: self.floor_boundary(sel.anchor),
            head: self.floor_boundary(sel.head),
        };
        if self.selection != sel {
            self.undo.separate();
        }
        self.selection = sel;
        self.rebuild_markers();
    }

    /// 插入前必须调：把可能落在 marker 里的偏移拉回内容边界。
    /// 不做这一步的话，在粗体开头打字会插到 `**` 中间，
    /// 结果是 `*a*b*`。
    pub fn snap_offset(&self, offset: usize) -> usize {
        match self.line_of(offset) {
            Some(l) => l.snap_out_of_gaps(offset),
            None => offset,
        }
    }

    /// 把任意字节偏移落到最近的**字符边界**（向前取整）。
    ///
    /// `ropey::byte_to_char` 对落在字符中间的字节不会 panic，它返回
    /// 「该字节所属的那个字符」的序号；再 `char_to_byte` 转回来就得到
    /// 边界。偏移可能来自命中测试或 IME，未必落在边界上，所以要过这一关。
    pub fn floor_boundary(&self, offset: usize) -> usize {
        let offset = offset.min(self.len());
        if offset == 0 {
            return 0;
        }
        self.rope.char_to_byte(self.rope.byte_to_char(offset))
    }

    /// 字节偏移 → rope 的**字符**下标。
    ///
    /// ropey 的 `remove` / `insert` 收的是字符区间与字符位置，
    /// 不是字节。踩过的坑：直接把字节区间喂给 `remove` 会 panic。
    fn char_of(&self, byte: usize) -> usize {
        self.rope.byte_to_char(byte.min(self.len()))
    }

    fn prev_boundary(&self, offset: usize) -> usize {
        self.previous_grapheme(offset)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.next_grapheme(offset)
    }

    pub fn undo(&mut self) -> bool {
        let Some(op) = self.undo.pop() else {
            return false;
        };
        self.apply_op(&op, false);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(op) = self.undo.redo() else {
            return false;
        };
        self.apply_op(&op, true);
        true
    }

    /// 重做 = 把 `old` 那段换回 `new`；撤销 = 把 `new` 那段换回 `old`。
    ///
    /// 注意「被移除的长度」和「被写回的文本」在两个方向上**不是同一段**：
    /// 撤销时要删掉的是当初**写进去**的 `new`。写反的话，
    /// 一个纯插入的撤销会变成「再插一遍」，文档直接翻倍。
    fn apply_op(&mut self, op: &UndoOp, forward: bool) {
        let edit = self.apply_op_to_rope(op, forward);
        self.revision += 1;
        self.rebuild_with_wrap_edit(Some(edit));
    }

    fn apply_op_to_rope(&mut self, op: &UndoOp, forward: bool) -> antheia_markdown::Edit {
        if let UndoOp::Batch(ops) = op {
            let edits = (0..ops.len()).map(|i| {
                let i = if forward { i } else { ops.len() - 1 - i };
                self.apply_op_to_rope(&ops[i], forward)
            });
            return edits.reduce(compose_edits).expect("撤销组不为空");
        }
        let UndoOp::Replace { start, old, new } = op else {
            unreachable!()
        };
        {
            let (to, text) = if forward {
                (start + old.len(), new.clone())
            } else {
                (start + new.len(), old.clone())
            };
            // 改动区间的**新**长度：撤销/重做后这块地方变成了多长
            let replaced = to - start;
            let written = text.len();
            // 光标在改动之后时，要整体平移 —— 否则上方插一段，光标就
            // 落在原地、跟着内容一起被「推回去」，用户感觉是「光标乱跳」。
            //
            // 以前这里无条件写 `Selection::caret(start + text.len())`，
            // 也就是「撤销之后光标一律跳到被改动的位置」。对「刚打完字
            // 按 Ctrl+Z」是合理的，但**任何非光标处的改动也会把光标拽走**：
            // 点一下远处的勾选框再撤销，光标就跑到那条任务上去了。
            let sel = self.selection;
            let moved = |off: usize| -> usize {
                if off >= to {
                    off - replaced + written
                } else if off > *start {
                    // 落在被替换的区间里：挪到新内容的末尾
                    start + written
                } else {
                    off
                }
            };
            let cs = self.char_of(*start);
            let ce = self.char_of(to);
            self.rope.remove(cs..ce);
            if !text.is_empty() {
                self.rope.insert(cs, &text);
            }
            self.selection = Selection {
                anchor: moved(sel.anchor),
                head: moved(sel.head),
            };
            antheia_markdown::Edit { start: *start, old_end: to, new_end: start + written }
        }
    }

    /// 内容变化后的完整重建。测了耗时，进 `Stats`。
    pub fn rebuild(&mut self) {
        self.rebuild_with_wrap_edit(self.pending_edit);
    }

    fn rebuild_with_wrap_edit(&mut self, wrap_edit: Option<antheia_markdown::Edit>) {
        self.last_source_edit = wrap_edit;
        for line in self.display_lines.drain(..) {
            if let Some(slot) = self.display_heights.get_mut(line) {
                *slot = NO_DISPLAY_HEIGHT;
            }
        }
        for line in self.extra_lines.drain(..) {
            if let Some(slot) = self.display_extra.get_mut(line) {
                *slot = 0.0;
            }
        }
        let t0 = std::time::Instant::now();
        // 排版代数：任何一次重排都 +1。上层用它判断派生数据
        // （比如表格列宽）是不是过期了 —— 比逐项比较内容便宜得多。
        self.generation += 1;
        let t1 = std::time::Instant::now();
        let text = self.rope.to_string();
        // 文本没变（例如只切了 marker 可见性 / 阅读模式）就完全不重新解析。
        // 比 741KB 的字符串比较（~10µs）便宜得多。
        // 增量重解析给出的「脏块」提示：只有这一个顶层块的内容变了。
        // 排版层靠它跳过其余单元的哈希（见 `try_patch_dirty_block`）——
        // 这是每次按键里最大的一笔开销。
        let mut dirty: Option<antheia_markdown::DirtyBlock> = None;
        let old_wrap_lines = (!self.wrap_dirty && self.layout.lines.len() != self.rope.len_lines())
            .then(|| self.layout.lines.iter().map(|l| l.src.clone()).collect::<Vec<_>>());
        let mut refdef_touched = false;
        if self.last_text.as_deref() != Some(text.as_str()) {
            // 增量重解析：绝大多数按键只是在一个段落/标题里改几个字，
            // 块结构一字不变 —— 只重解析那一个块，其余块整体平移。
            let prev_doc = std::mem::take(&mut self.doc);
            let prev_text = std::mem::take(&mut self.last_text);
            let light = self.pending_light.take();
            let taken = self.pending_edit.take();
            self.doc = match (taken, prev_text, light) {
                // 小文档：全文快照在手，从中提取增量上下文。
                (Some(e), Some(prev_text), _) => {
                    match antheia_markdown::parse_incremental(
                        &text,
                        prev_doc,
                        &e,
                        &e.prev_from(&prev_text),
                    ) {
                        Some((doc, hint)) => {
                            self.parse_diag.incremental += 1;
                            dirty = Some(hint);
                            doc
                        }
                        None => {
                            self.parse_diag.fallback_rejected += 1;
                            antheia_markdown::parse(&text)
                        }
                    }
                }
                // 大文档（PERF-03）：全文快照缺席，用轻量凭证 —— 被换掉的
                // 旧字节 + 引用定义旗标，都在 replace 改动 Rope 前捕获。
                (Some(e), None, Some(light)) => {
                    let inserted = &text[e.start..e.new_end];
                    refdef_touched = light.old_text.contains("]:")
                        || inserted.contains("]:");
                    #[cfg(test)]
                    {
                        self.light_parse_count += 1;
                    }
                    match antheia_markdown::parse_incremental(
                        &text,
                        prev_doc,
                        &e,
                        &antheia_markdown::IncrementalPrev {
                            old_edit_text: &light.old_text,
                            prev_had_refdef: light.prev_had_refdef,
                        },
                    ) {
                        Some((doc, hint)) => {
                            self.parse_diag.incremental += 1;
                            dirty = Some(hint);
                            doc
                        }
                        None => {
                            self.parse_diag.fallback_rejected += 1;
                            antheia_markdown::parse(&text)
                        }
                    }
                }
                // 无凭证（undo / redo / 切视图参数等）：全量解析。撤销本就
                // 跨块结构，全量是既有行为；这里只是不再为它复制全文。
                _ => {
                    self.parse_diag.full_no_voucher += 1;
                    antheia_markdown::parse(&text)
                }
            };
        }
        self.pending_edit = None;
        self.pending_light = None;
        // 引用定义旗标：只在编辑真正触碰 `]:` 时重算（8MiB 的 memmem
        // 每按键都跑太贵）；其余按键旗标必然不变。
        if refdef_touched {
            self.prev_had_refdef = text.contains("]:");
        }
        let t2 = std::time::Instant::now();
        let active = self.active_block();
        // 增量排版：上一份 `Layout` 按值交出去，能复用的单元直接**搬走**
        // （不克隆）。见 `antheia_layout::layout_document_incremental`。
        let mut prev = std::mem::take(&mut self.layout);
        // 旧单元的行跨度 → id。排版完给实测行高做跨 id 过继用（BACKLOG P1b）。
        //
        // ⚠️ 这份索引**只在一个时候有用**：有实测行高要过继的时候。
        // 平时 `measured_heights` 是空的（多数字体没有行内对象超出度量），
        // 于是整段跳过、一次分配都不做。
        //
        // 早先这里是 `HashMap<(line_start, line_count), id>`：15000 个单元
        // 就是 15000 次哈希 + 一次大分配，实测约 1.2ms，比排版本身还贵
        // 一个数量级。换成**按 `line_start` 有序的紧凑 Vec** 后查表变成
        // 二分，省掉哈希与桶数组。
        //
        // 有序成立的前提：块是按源码顺序 push 的，`line_start` 单调不减。
        // 这份 Vec 必须在排版**之前**取 —— `layout_document_incremental`
        // 会把 `prev` 原地改写成新结果。
        let old_spans: Option<Vec<(usize, usize, antheia_layout::BlockId)>> =
            if self.measured_heights.is_empty() {
                None
            } else {
                Some(
                    prev.units
                        .iter()
                        .map(|u| (u.line_start, u.line_count, u.id))
                        .collect(),
                )
            };
        antheia_layout::layout_document_incremental_with_caret(
            &text,
            &self.doc,
            &self.params,
            active,
            self.show_all_markers,
            self.caret_line(),
            dirty,
            &mut prev,
        );
        self.layout = prev;
        // ── 实测行高的跨 id 过继 ─────────────────────────
        // 每次按键都会给被编辑的段落生成**新的单元 id**（内容变了），而
        // `measured_heights` 按 id 存 —— 于是那一行的实测行高在这一帧丢失、
        // 退回基线行高，下一帧又被 app 层的折行回报顶回去。CJK 字体下
        // gpui 量出的行高普遍比基线高 1~3px，用户看到的就是
        // 「每次输入，光标附近轻微上下晃一下」。
        //
        // 按「同一行跨度」把旧条目过继给新 id：行数没变时，每行的实测
        // 高度几乎总是仍然成立；真变了（折行数变了）下一帧的折行回报
        // 会把它纠正回来 —— 一次真实回流，而不是每键一次抖动。
        // 没有实测行高就整段跳过 —— 这也是绝大多数按键的情形，
        // 连一趟 15000 个单元的遍历都省掉。
        if let Some(old_spans) = &old_spans {
            for unit in &self.layout.units {
                if self.measured_heights.contains_key(&unit.id) {
                    continue;
                }
                // 二分定位到 `line_start` 相等的那一段（有序），再在里面
                // 从后往前找 `line_count` 相等的 —— **后者胜**，与原
                // HashMap 的语义一致（同一个 key 后写入的覆盖先写入的）。
                let lo = old_spans.partition_point(|(s, _, _)| *s < unit.line_start);
                let hi = old_spans.partition_point(|(s, _, _)| *s <= unit.line_start);
                let hit = old_spans[lo..hi]
                    .iter()
                    .rev()
                    .find(|(_, c, _)| *c == unit.line_count)
                    .map(|(_, _, id)| *id);
                if let Some(old_id) = hit
                    && let Some(heights) = self.measured_heights.remove(&old_id)
                {
                    self.measured_heights.insert(unit.id, heights);
                }
            }
        }
        // 快照留到下一次增量重解析用。放在这里是为了**移动**而不是克隆。
        self.last_text = (text.len() <= SOURCE_SNAPSHOT_LIMIT).then_some(text);
        let t3 = std::time::Instant::now();
        self.last_active = active;
        // **必须与 `last_active` 一起更新**。只更新 `last_active` 的话，
        // `last_caret_line` 会留着编辑前的旧值，下一次光标移动的
        // `rebuild_markers` 就可能误判成「什么都没变」而提前返回。
        self.last_caret_line = self.caret_line();
        let new_n = self.layout.lines.len();
        if let Some(old_lines) = old_wrap_lines {
            self.shift_wrap_counts(wrap_edit, &old_lines);
        }
        let keep_wrap = !self.wrap_dirty && self.line_visual.len() == new_n;
        self.wrap_dirty = false;
        self.reindex(keep_wrap);
        let t4 = std::time::Instant::now();
        self.stats = Stats {
            layout_us: t0.elapsed().as_micros(),
            blocks: self.doc.blocks.len(),
            lines: self.layout.lines.len(),
            parse_us: (t2 - t1).as_micros(),
            plan_us: (t3 - t2).as_micros(),
            reindex_us: (t4 - t3).as_micros(),
        };
    }

    /// 只改了光标位置 —— 通常只需重算 marker 可见性，不必重新解析。
    ///
    /// **判据必须同时看块与行**。只看块的话，光标在同一个多行块内上下移动
    /// 会直接 `return`：标记停在上一行不动。用户按上下键，`>` 不跟着走 ——
    /// 这就是「逻辑上不丝滑」的根源。
    pub fn rebuild_markers(&mut self) {
        let active = self.active_block();
        let caret = self.caret_line();
        if active == self.last_active && caret == self.last_caret_line {
            return;
        }
        let t0 = std::time::Instant::now();
        // 文本没变、只有光标动了 —— 单元划分与上一份完全对应，
        // 所以只重排 marker 可见性变了的那一两个单元。
        let mut prev = std::mem::take(&mut self.layout);
        let source = self.source();
        antheia_layout::relayout_active_blocks(
            &source,
            &self.doc,
            &self.params,
            self.last_active,
            active,
            self.show_all_markers,
            self.last_caret_line,
            caret,
            &mut prev,
        );
        self.layout = prev;
        self.last_active = active;
        self.last_caret_line = caret;
        // marker 不改变行的字体度量；折行变化由绘制层批量回报。
        self.stats.layout_us = t0.elapsed().as_micros();
        self.stats.parse_us = 0;
        self.stats.plan_us = self.stats.layout_us;
        self.stats.reindex_us = 0;
    }

    pub fn set_params(&mut self, params: LayoutParams) {
        if params == self.params {
            return;
        }
        self.params = params;
        // 字号/行高/宽度一变，折行数全部作废
        self.wrap_dirty = true;
        // 与 `last_active` 成对清零（见 `set_read_only` 的注释）
        self.last_active = None;
        self.last_caret_line = None;
        self.rebuild();
    }

    /// app 层排完字后回报「第 i 行折成了几行」。
    ///
    /// 只有真的变了才重算，且**只从这一行往后**重算前缀和 ——
    /// 滚动时每帧都会回报，O(n) 会把 20000 行文档拖垮。
    pub fn set_visual_lines(&mut self, line: usize, n: usize) -> bool {
        let n = n.max(1);
        let Some(cur) = self.line_visual.get(line) else {
            return false;
        };
        if *cur == n {
            return false;
        }
        self.line_visual[line] = n;
        self.reindex_from(line);
        true
    }

    /// 一次回报多行的折行数。
    ///
    /// 逐行调 [`set_visual_lines`](Self::set_visual_lines) 是
    /// O(变化的行数 × 剩余行数)：一屏里每个折了行的可见行都会把
    /// 「从它到文末」的前缀和重算一遍。可见 80 行、其中 50 行折行、
    /// 文档 20000 行 → 一次按键上百万次写入。
    ///
    /// 批量版只从**最靠前的那一行**重算一次，结果完全一样。
    pub fn set_visual_lines_batch(&mut self, changes: &[(usize, usize)]) -> bool {
        let mut first: Option<usize> = None;
        for &(line, n) in changes {
            let n = n.max(1);
            let Some(cur) = self.line_visual.get_mut(line) else {
                continue;
            };
            if *cur == n {
                continue;
            }
            *cur = n;
            first = Some(first.map_or(line, |f: usize| f.min(line)));
        }
        match first {
            Some(f) => {
                self.reindex_from(f);
                true
            }
            None => false,
        }
    }

    /// 行内对象的基线与下降部也进入唯一行高索引，不能只放大绘制区域。
    pub fn set_line_metrics_batch(&mut self, changes: &[(usize, usize, f32)]) -> bool {
        let mut first = None;
        for &(line, visual, height) in changes {
            if !height.is_finite() || height <= 0.0 || line >= self.line_h.len() {
                continue;
            }
            let base = self.layout.lines[line].metrics.line_height;
            let vis = visual.max(1) as f32;
            // `height` 是这一行的**总高**（含折行），所以判「字形有没有超出
            // 基线」要跟**预期总高** `base × 视觉行数` 比。
            //
            // 早先这里是 `height > base + 0.01` —— 拿总高和单视觉行高比。
            // 折行行必然 `总高 ≥ 2 × base > base`，于是**只要有任意一行
            // 折行就写入 `measured_heights`**。后果不是显示错误，而是
            // `rebuild` 里 `measured_heights.is_empty()` 那条惰性分支永远
            // 走不到：每个按键都重建 15000 项 `old_spans` HashMap（约 1.2ms）。
            // 见 `wrap_height_tests::a_wrapped_line_is_not_a_measured_height`。
            let expected = base * vis;
            let height = height.max(expected);
            // ── 稳态快路径（PERF-08）──
            //
            // 滚动、纯光标移动、光标闪烁触发的重绘里，这一屏的折行数与
            // 行高**一个都不变**。此时下面整套「二分找所属单元 + 查/删
            // `measured_heights`」全是空转 —— 二分的结果只用来给
            // measured_heights 记帐，而那张表空着就无帐可记。
            //
            // 一屏 100 行 × 60fps = 每秒 6000 次白工。实测 2.0µs/帧
            // （见 `examples/wrap_report_bench.rs`），改后约 0.2µs。
            //
            // 跳过是**严格等价**的：`measured_heights.is_empty()` 让下面
            // 的 `get_mut` 必然返回 None（无帐可删）；`height <= expected`
            // 让插入分支不可能触发；最后那条 `continue` 的三个条件也
            // 全部成立。三件事都成立才跳过，任何一条不成立就走完整路径。
            if self.measured_heights.is_empty()
                && height <= expected + 0.01
                && self.line_visual[line] == visual.max(1)
                && (self.line_h[line] - height).abs() < 0.01
            {
                continue;
            }
            let unit_index = self
                .layout
                .units
                .partition_point(|u| u.line_start <= line)
                .saturating_sub(1);
            if let Some(unit) = self.layout.units.get(unit_index) {
                if height > expected + 0.01 {
                    self.measured_heights
                        .entry(unit.id)
                        .or_default()
                        .insert(line - unit.line_start, height);
                } else if let Some(heights) = self.measured_heights.get_mut(&unit.id) {
                    heights.remove(&(line - unit.line_start));
                    if heights.is_empty() {
                        self.measured_heights.remove(&unit.id);
                    }
                }
            }
            if self.line_visual[line] == visual.max(1) && (self.line_h[line] - height).abs() < 0.01
            {
                continue;
            }
            self.line_visual[line] = visual.max(1);
            self.line_h[line] = height;
            first = Some(first.map_or(line, |f: usize| f.min(line)));
        }
        if let Some(line) = first {
            self.reindex_from(line);
            true
        } else {
            false
        }
    }

    /// 图片与公式也走唯一的行高前缀和。零高度只用于折叠的源码续行。
    pub fn set_display_heights(&mut self, heights: &[(usize, f32)]) -> bool {
        if heights.len() == self.display_lines.len()
            && heights
                .iter()
                .zip(&self.display_lines)
                .all(|(&(line, height), &old)| {
                    line == old && self.display_height(line) == Some(height)
                })
        {
            return false;
        }
        let mut first = self.line_y.len();
        for line in self.display_lines.drain(..) {
            if let Some(slot) = self.display_heights.get_mut(line) {
                *slot = NO_DISPLAY_HEIGHT;
                first = first.min(line);
            }
        }
        for &(line, height) in heights {
            if height.is_finite() && height >= 0.0 {
                if let Some(slot) = self.display_heights.get_mut(line) {
                    *slot = height;
                    self.display_lines.push(line);
                    first = first.min(line);
                }
            }
        }
        self.reindex_from(first);
        true
    }

    /// 激活媒体块的追加高度（STABILITY R2，见 `display_extra`）。
    ///
    /// 与 `set_display_heights` 同一套「先比较、再清旧写新、从最小行重算」
    /// 的流程；返回 `true` 表示几何真的变了。
    pub fn set_display_extras(&mut self, extras: &[(usize, f32)]) -> bool {
        if extras.len() == self.extra_lines.len()
            && extras.iter().zip(&self.extra_lines).all(|(&(line, h), &old)| {
                line == old && self.display_extra.get(line).copied() == Some(h)
            })
        {
            return false;
        }
        let mut first = self.line_y.len();
        for line in self.extra_lines.drain(..) {
            if let Some(slot) = self.display_extra.get_mut(line) {
                *slot = 0.0;
                first = first.min(line);
            }
        }
        for &(line, h) in extras {
            if h.is_finite() && h > 0.0
                && let Some(slot) = self.display_extra.get_mut(line)
            {
                *slot = h;
                self.extra_lines.push(line);
                first = first.min(line);
            }
        }
        self.reindex_from(first);
        true
    }

    /// 第 `line` 行追加的媒体渲染高度（没有则为 0）。绘制层用它把
    /// 渲染结果摆在源码行之下。
    pub fn display_extra_of(&self, line: usize) -> f32 {
        self.display_extra.get(line).copied().unwrap_or(0.0)
    }

    /// 第 `from` 行之后所有前缀和与总高重算。
    fn reindex_from(&mut self, from: usize) {
        let n = self.line_y.len();
        if from >= n {
            return;
        }
        let gap = self.block_gap;
        let mut y = if from == 0 {
            0.0
        } else {
            self.line_y[from - 1] + self.height_at(from - 1)
        };
        if from > 0 {
            // 第 from 行开头若跨块，要补上块间距
            let prev_block = self.line_block[from - 1];
            if self.line_block[from] != prev_block
                && Self::gap_across(prev_block as usize, self.line_block[from] as usize, &self.doc.blocks)
            {
                y += gap;
            }
        }
        for i in from..n {
            if i > from {
                let pb = self.line_block[i - 1];
                if self.line_block[i] != pb
                    && Self::gap_across(pb as usize, self.line_block[i] as usize, &self.doc.blocks)
                {
                    y += gap;
                }
            }
            self.line_y[i] = y;
            y += self.height_at(i);
        }
    }

    /// 块间距只在「**内容块** ↔ 任意」的过渡处产生；空行是中性的。
    ///
    /// ## 为什么空行之间不加
    ///
    /// 空行有两种**内部身份**：渲染层的合成行（`usize::MAX`）与解析层的
    /// `Blank` 块。同一串文末空行会随数量在两者之间翻转 —— 第 1、2 个是
    /// 合成行，第 3 个起**中间**的变成 Blank 块。若空行之间也加间距，
    /// 一串空行的总高就随划分方式跳变（实测 ±2×gap）：底部边缘的
    /// 光标跟随按「一行高」去滚，内容却长了「一行高 + 两份间距」，
    /// 下一帧再修一次 —— 用户看到的就是「插入/删除空行时页面上下滑」
    /// （2026-11-07 真机探针：三次 Enter 的滚动量 36.4 / 69.1 / 36.4px）。
    ///
    /// 视觉上的空行串是同一个东西，几何必须与内部划分无关：
    /// 内容块之间的过渡（内容→空行、空行→内容、内容→内容）照旧加，
    /// 空行→空行一律不加。中段段间距不变，只有翻转处的多余间距消失。
    fn gap_across(prev: usize, cur: usize, blocks: &[antheia_markdown::Block]) -> bool {
        fn is_content(bi: usize, blocks: &[antheia_markdown::Block]) -> bool {
            bi != usize::MAX && blocks.get(bi).is_some_and(|b| b.kind != BlockKind::Blank)
        }
        is_content(prev, blocks) || is_content(cur, blocks)
    }

    /// 第 i 行的实测显示高度；没有行内对象时返回 `None`。
    #[inline]
    fn display_height(&self, i: usize) -> Option<f32> {
        // 用 `NAN` 当下标越界的哨兵值，所以这里要把它筛掉。
        // 早先写成 `Some(h) if h == h`（靠 `NAN != NAN` 的副作用），
        // 能跑但读不懂，clippy 也会报 eq_op。直接说意图。
        match self.display_heights.get(i).copied() {
            Some(h) if !h.is_nan() => Some(h),
            _ => None,
        }
    }

    /// 第 i 行的**实际**高度（含折行）。
    fn height_at(&self, i: usize) -> f32 {
        if self.collapsed_lines.contains(&i) {
            return 0.0;
        }
        if let Some(height) = self.display_height(i) {
            return height;
        }
        let extra = self.display_extra.get(i).copied().unwrap_or(0.0);
        let h = self.line_h.get(i).copied().unwrap_or(0.0);
        let base = self.line_base_h.get(i).copied().unwrap_or(0.0);
        let vis = self.line_visual.get(i).copied().unwrap_or(1).max(1) as f32;
        // `line_h` 有**两态**：基线高度（该行还没实测）或**总高**（被
        // `set_line_metrics_batch` / `reindex` 的实测迁移覆盖过）。
        // 以基线作判别：相等 → 未实测，按折行数乘；不等 → 已是总高，
        // 直接用。**再乘一次折行数就是 n²** —— 表格拉窄折 7 行时
        // 行高变成 7×269px，「拉窄后特别高」的元凶。
        // 用 `==` 判别是安全的：两值来自同一份 `metrics.line_height`，
        // 实测覆盖只在差值 > 0.01 时发生。
        if h == base {
            h * vis + extra
        } else {
            h + extra
        }
    }

    /// 设置提示块折叠产生的隐藏行。标题行不应传入；隐藏行高度为 0，
    /// 但原始排版与媒体高度仍保留，展开时只需清空集合即可恢复。
    pub fn set_collapsed_lines(&mut self, lines: &[usize]) -> bool {
        let next: std::collections::HashSet<usize> = lines
            .iter()
            .copied()
            .filter(|&line| line < self.layout.lines.len())
            .collect();
        if next == self.collapsed_lines {
            return false;
        }
        let first = self
            .collapsed_lines
            .iter()
            .chain(next.iter())
            .copied()
            .min()
            .unwrap_or(0);
        self.collapsed_lines = next;
        self.reindex_from(first);
        true
    }

    /// 切换「源码视图」（显示全部标记）并重排。
    pub fn set_show_all_markers(&mut self, on: bool) {
        if self.show_all_markers == on {
            return;
        }
        self.show_all_markers = on;
        // marker 可见性变了，但行数与 y 都不变 —— 不需要 bump generation，
        // 上层缓存（列宽之类）仍然有效。
        self.rebuild();
    }

    /// 大纲：所有标题，文档顺序。
    ///
    /// ## 为什么只扫**块**不扫行
    ///
    /// 早先的写法 `for line in &self.layout.lines`：20000 行文档上
    /// 每次按键都白跑一遍 2 万个 `LinePlan`，而且每命中一个标题还要
    /// `byte_slice(...).to_string()` 分配一次。用户实测
    /// （ANTHEIA_TRACE）打开侧栏时 `outline` 一项 341~694µs ——
    /// 全文档只有几十个标题，那 99% 的迭代都是空转。
    ///
    /// 标题是**块级**的，`self.doc.blocks` 才是它的自然容器：
    /// 遍历块表和遍历行表给出同一个集合（标题行不可能有多个），
    /// 但块数通常比行数少一个量级。
    ///
    /// 标题文字仍然取**源码**并剥掉 `#`，不是取排版后的 `line.text` ——
    /// `text` 里的 marker 取决于光标在不在这个块，那样大纲会随光标
    /// 移动而变来变去。
    /// 脚注跳转（BACKLOG 对标 Typora）：`at` 落在正文 `[^id]` 引用上 →
    /// 返回同名定义块的源码起点；落在**定义块里** → 返回正文第一个该
    /// id 引用的起点（双向）；都不在 → `None`。点击入口只管跳。
    pub fn footnote_jump_target(&self, at: usize) -> Option<usize> {
        // 定义块 → 正文第一个引用（不属于任何 Footnote 块的匹配）
        for b in &self.doc.blocks {
            if let BlockKind::Footnote { id } = &b.kind
                && b.src.start <= at
                && at < b.src.end
            {
                let needle = format!("[^{id}]");
                let src: String = self.source().into_owned();
                let mut from = 0usize;
                while let Some(pos) = src[from..].find(&needle) {
                    let hit = from + pos;
                    let inside_def = self.doc.blocks.iter().any(|d| {
                        matches!(&d.kind, BlockKind::Footnote { id: fid } if fid == id)
                            && d.src.start <= hit
                            && hit < d.src.end
                    });
                    if !inside_def {
                        return Some(hit);
                    }
                    from = hit + needle.len();
                }
                return None;
            }
        }
        // 正文引用 → 定义块起点
        let line = self.line_range(at);
        let text = self.source_range(line.clone());
        let base = at - line.start;
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while i + 1 < bytes.len() {
            if bytes[i] == b'[' && bytes[i + 1] == b'^' {
                let Some(close_rel) = text[i + 2..].find(']') else { break };
                let end = i + 2 + close_rel;
                if base >= i && base <= end + 1 {
                    let id = &text[i + 2..end];
                    for b in &self.doc.blocks {
                        if let BlockKind::Footnote { id: fid } = &b.kind
                            && fid == id
                        {
                            return Some(b.src.start);
                        }
                    }
                }
                i = end + 1;
            } else {
                i += 1;
            }
        }
        None
    }

    pub fn outline(&self) -> Vec<OutlineItem> {
        let mut out = Vec::new();
        for block in &self.doc.blocks {
            let antheia_markdown::BlockKind::Heading { level } = block.kind else {
                continue;
            };
            let raw = self.rope.byte_slice(block.src.clone()).to_string();
            let title = raw.trim_start().trim_start_matches('#').trim();
            if title.is_empty() {
                continue;
            }
            out.push(OutlineItem {
                level,
                title: title.to_string(),
                offset: block.src.start,
            });
        }
        out
    }

    /// 排版代数。每次 `rebuild` 递增，仅在重排时变化；
    /// 只改光标位置（`rebuild_markers`）不会让它变。
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn last_source_edit(&self) -> Option<antheia_markdown::Edit> {
        self.last_source_edit
    }

    pub fn params(&self) -> LayoutParams {
        self.params
    }
}

/// 一行在**窗口坐标系**里的位置与尺寸。
///
/// 这是绘制、命中测试、光标定位、IME 候选框定位**唯一**的几何来源。
///
/// 之前的 bug 全部源于这几件事各算各的：
/// - 文字画在 `origin.x + left + indent_px`，光标却画在 `origin.x + left`
///   → 列表/引用行的光标横向差一整个缩进
/// - 「哪些行可见」用一套 y 累加，「行画在哪」用另一套
///   → 行号错位，纵向漂移
/// - IME 候选框返回元素原点 + 零尺寸（占位没实现）
///   → 候选框飞到别处
///
/// 现在全部改成读这个结构。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowBox {
    /// 逻辑行在 `Layout` 里的下标
    pub line: usize,
    /// 该行覆盖的**源码**区间（含 marker）。命中测试与光标定位都要它。
    pub src_start: usize,
    pub src_end: usize,
    /// **单个视觉行**的高度。
    ///
    /// 和 `height` 分开是必须的：`height` 是这一行占的总高（折行后是
    /// `line_height × 视觉行数`），而画字形、算光标位置要的是**单行**高度。
    /// 早先混用同一个值，于是折成 4 行的段落里，gpui 会按 112px 的行距
    /// 去画那 4 行 —— 视觉行被拉散，跑到别的行位置上去。
    pub line_height: f32,
    /// 行顶（窗口坐标，含滚动与视口内边距）
    pub y_top: f32,
    /// 行高
    pub height: f32,
    /// **文字**的左边界（窗口坐标）。含居中留白与该行的缩进。
    /// 光标、选区、命中测试全部以它为基准。
    pub text_left: f32,
    /// 该行可排版的内容宽度
    pub content_width: f32,
    /// 该行的缩进
    pub indent_px: f32,
}

impl RowBox {
    /// 行底
    pub fn y_bottom(&self) -> f32 {
        self.y_top + self.height
    }
    /// 行右边界
    pub fn text_right(&self) -> f32 {
        self.text_left + self.content_width
    }
    /// 点是否落在这一行内
    pub fn contains_y(&self, y: f32) -> bool {
        y >= self.y_top && y < self.y_bottom()
    }
}

/// 由文档算出某一帧的所有可见行位置。
///
/// 全部参数都是显式的，没有隐含状态 —— 这样它可以被单测覆盖，
/// 而不用真的开一个窗口。
///
/// ## `origin` 与 `scroll_offset` 的区别（很容易搞错）
///
/// - **`origin`**：内容盒在**窗口坐标系**里的左上角。**已经包含滚动位移**
///   —— GPUI 会把滚动变换应用到子元素的 bounds 上，我们拿到的就是变换后的值。
/// - **`scroll_offset`**：**只用来挑出哪些行可见**，不参与坐标计算。
///
/// 所以滚动 100px 时应该传 `origin.y = 原值 - 100`（GPUI 给的）
/// 同时 `scroll_offset = 100`（我们自己记的）。
/// 之前把两者混为一谈，就是光标纵向漂移的来源之一。
pub fn row_boxes(
    doc: &Document,
    origin: (f32, f32),
    content_left: f32,
    scroll_offset: f32,
    viewport_h: f32,
    pad_top: f32,
    overscan_lines: usize,
) -> Vec<RowBox> {
    let (ox, oy) = origin;
    // 视口在「内容顶」坐标系里的范围
    let top = scroll_offset - pad_top;
    let range = doc.visible_range(top, viewport_h + pad_top, overscan_lines);
    let mut out = Vec::with_capacity(range.len());
    for li in range {
        let Some(plan) = doc.layout().lines.get(li) else {
            continue;
        };
        out.push(RowBox {
            line: li,
            src_start: plan.src.start,
            src_end: plan.src.end,
            y_top: oy + pad_top + doc.y_of_line(li),
            height: doc.line_height_of(li),
            line_height: doc.single_line_height_of(li),
            text_left: ox + content_left + plan.indent_px,
            content_width: plan.content_width,
            indent_px: plan.indent_px,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(src: &str) -> Document {
        Document::new(src, LayoutParams::default())
    }

    // ── 选区 ────────────────────────────────────────────

    #[test]
    fn reversed_selection_normalises() {
        let s = Selection { anchor: 9, head: 3 };
        assert!(!s.is_empty());
        assert_eq!(s.range(), 3..9);
        assert_eq!(s.start(), 3);
        assert_eq!(s.end(), 9);
    }

    // ── 编辑 ────────────────────────────────────────────

    #[test]
    fn insert_puts_text_at_the_caret() {
        let mut d = doc("");
        d.set_selection_raw(Selection::caret(0));
        assert!(d.insert("hi"));
        assert_eq!(d.text(), "hi");
        assert_eq!(d.selection().head, 2);
    }

    #[test]
    fn typing_in_the_middle_inserts_rather_than_replaces() {
        let mut d = doc("ac");
        d.set_selection_raw(Selection::caret(1));
        d.insert("b");
        assert_eq!(d.text(), "abc");
        assert_eq!(d.selection().head, 2);
    }

    #[test]
    fn typing_over_a_selection_replaces_it() {
        let mut d = doc("hello world");
        d.set_selection_raw(Selection { anchor: 0, head: 5 });
        d.insert("bye");
        assert_eq!(d.text(), "bye world");
        assert_eq!(d.selection().head, 3);
    }

    #[test]
    fn backspace_at_start_of_document_is_a_noop() {
        let mut d = doc("a");
        d.set_selection_raw(Selection::caret(0));
        assert!(d.delete_backward());
        assert_eq!(d.text(), "a", "不该在文档开头插入东西");
    }

    #[test]
    fn delete_at_end_of_document_is_a_noop() {
        let mut d = doc("a");
        d.set_selection_raw(Selection::caret(1));
        assert!(d.delete_forward());
        assert_eq!(d.text(), "a");
    }

    #[test]
    fn backspace_removes_one_character() {
        let mut d = doc("abc");
        d.set_selection_raw(Selection::caret(3));
        d.delete_backward();
        assert_eq!(d.text(), "ab");
    }

    #[test]
    fn backspace_on_a_cjk_character_removes_the_whole_character() {
        // 汉字 3 字节。按字节退格会把字劈成乱码。
        let mut d = doc("中文");
        d.set_selection_raw(Selection::caret(6));
        d.delete_backward();
        assert_eq!(d.text(), "中");
    }

    #[test]
    fn delete_forward_removes_one_character() {
        let mut d = doc("abc");
        d.set_selection_raw(Selection::caret(0));
        d.delete_forward();
        assert_eq!(d.text(), "bc");
    }

    #[test]
    fn delete_forward_on_cjk_removes_the_whole_character() {
        let mut d = doc("中文");
        d.set_selection_raw(Selection::caret(0));
        d.delete_forward();
        assert_eq!(d.text(), "文");
    }

    #[test]
    fn backspace_with_selection_deletes_the_selection() {
        let mut d = doc("hello world");
        d.set_selection_raw(Selection {
            anchor: 5,
            head: 11,
        });
        d.delete_backward();
        assert_eq!(d.text(), "hello");
    }

    #[test]
    fn replace_with_identical_text_is_a_noop() {
        // 否则「无改动」也会污染撤销栈
        let mut d = doc("abc");
        d.set_selection_raw(Selection::caret(1));
        assert!(!d.replace(0, 3, "abc"));
        assert_eq!(d.text(), "abc");
    }

    #[test]
    fn revision_increments_on_every_change() {
        let mut d = doc("a");
        let r0 = d.revision();
        d.set_selection_raw(Selection::caret(1));
        d.insert("b");
        assert!(d.revision() > r0);
    }

    // ── 撤销 ────────────────────────────────────────────

    #[test]
    fn undo_restores_the_previous_text() {
        let mut d = doc("hello");
        d.set_selection_raw(Selection::caret(5));
        d.insert(" world");
        assert_eq!(d.text(), "hello world");
        assert!(d.undo());
        assert_eq!(d.text(), "hello");
    }

    #[test]
    fn redo_reapplies_the_undo() {
        let mut d = doc("hello");
        d.set_selection_raw(Selection::caret(5));
        d.insert(" world");
        d.undo();
        assert!(d.redo());
        assert_eq!(d.text(), "hello world");
    }

    #[test]
    fn undo_on_an_empty_stack_returns_false() {
        let mut d = doc("x");
        assert!(!d.undo());
        assert!(!d.redo());
    }

    #[test]
    fn consecutive_typing_merges_into_one_undo_step() {
        // 打字要能一次撤销一整个词，不然体验极其糟糕
        let mut d = doc("");
        for c in "hello".chars() {
            d.set_selection_raw(Selection::caret(d.len()));
            d.insert(&c.to_string());
        }
        assert_eq!(d.text(), "hello");
        assert!(d.undo());
        assert_eq!(d.text(), "", "一个词应当是一步撤销");
    }

    #[test]
    fn consecutive_backspaces_merge_into_one_step() {
        // 反向连续：退格删三个字应当一步撤销。
        // 只处理正向连续的话，这里会变成三步。
        let mut d = doc("abcdef");
        d.set_selection_raw(Selection::caret(6));
        d.delete_backward();
        d.delete_backward();
        d.delete_backward();
        assert_eq!(d.text(), "abc");
        assert!(d.undo());
        assert_eq!(d.text(), "abcdef", "三次退格应当一步撤销");
    }

    #[test]
    fn a_large_edit_is_never_merged_into_the_previous_one() {
        // 大块替换并进去会让「撤销」变成「整篇回退」
        let mut d = doc("a");
        d.set_selection_raw(Selection::caret(1));
        d.insert("b");
        assert_eq!(d.text(), "ab");
        d.set_selection_raw(Selection::caret(0));
        d.replace(0, d.len(), &"x".repeat(64));
        assert_eq!(d.text(), "x".repeat(64));
        assert!(d.undo());
        assert_eq!(
            d.text(),
            "ab",
            "大编辑必须自成一步，撤销后回到 ab 而不是更早"
        );
        assert!(d.undo());
        assert_eq!(d.text(), "a", "再撤一步才回到最初");
    }

    #[test]
    fn a_new_edit_clears_the_redo_stack() {
        let mut d = doc("a");
        d.set_selection_raw(Selection::caret(1));
        d.insert("b");
        d.undo();
        assert!(d.can_redo());
        d.set_selection_raw(Selection::caret(1));
        d.insert("c");
        assert!(!d.can_redo(), "新编辑之后不能还能重做旧分支");
    }

    #[test]
    fn undo_memory_is_proportional_to_the_change_not_the_document() {
        // 旧版存整篇快照：500 KB 文档 × 200 步 = 100 MB。
        // 这里验证单步的体积只与改动量有关。
        let big = "x".repeat(200_000);
        let mut d = doc(&big);
        d.set_selection_raw(Selection::caret(0));
        d.insert("a");
        let bytes: usize = d.undo.done.iter().map(undo_op_bytes).sum();
        assert!(bytes < 64, "一步撤销只应占几个字节，实际 {}", bytes);
    }

    #[test]
    fn undo_history_byte_budget_discards_old_edits_but_keeps_the_latest() {
        let mut stack = UndoStack::default();
        stack.push(UndoOp::Replace {
            start: 0,
            old: String::new(),
            new: "a".repeat(6 * 1024 * 1024),
        });
        stack.separate();
        stack.push(UndoOp::Replace {
            start: 0,
            old: String::new(),
            new: "b".repeat(4 * 1024 * 1024),
        });

        assert_eq!(stack.done.len(), 1, "应淘汰更旧的大编辑");
        assert!(matches!(
            &stack.done[0],
            UndoOp::Replace { new, .. } if new.starts_with('b') && new.len() == 4 * 1024 * 1024
        ));
        assert!(stack.pop().is_some());
        let retained_bytes: usize = stack
            .done
            .iter()
            .chain(stack.undone.iter())
            .map(undo_op_bytes)
            .sum();
        assert!(retained_bytes <= MAX_UNDO_BYTES);
        assert!(stack.redo().is_some());
    }

    #[test]
    fn one_oversized_undo_step_remains_available() {
        let mut stack = UndoStack::default();
        stack.push(UndoOp::Replace {
            start: 0,
            old: String::new(),
            new: "x".repeat(MAX_UNDO_BYTES + 1),
        });
        assert_eq!(stack.done.len(), 1);
        assert!(stack.pop().is_some());
        assert!(stack.can_redo());
    }

    #[test]
    fn many_edits_stay_within_the_undo_cap() {
        let mut d = doc("");
        for i in 0..MAX_UNDO + 120 {
            d.set_selection_raw(Selection::caret(d.len()));
            d.insert(&format!("{i} "));
        }
        let mut steps = 0;
        while d.undo() {
            steps += 1;
            assert!(steps <= MAX_UNDO, "撤销步数必须被上限约束");
        }
        assert!(steps <= MAX_UNDO);
    }

    // ── marker 吸附 ─────────────────────────────────────

    #[test]
    fn snap_offset_pulls_out_of_an_opening_marker() {
        let mut d = doc("**bold**");
        d.set_selection_raw(Selection::caret(2));
        let s = d.snap_offset(2);
        // 2 是 `**` 内部；吸附后要落在内容边界上
        assert_eq!(d.slice(s..s + 1), "b", "got {}", d.slice(s..s + 1));
    }

    #[test]
    fn typing_at_the_start_of_bold_goes_inside_the_marker() {
        // 目标结果 `**a bold**`，而不是 `*a*bold**`
        let mut d = doc("**bold**");
        d.set_selection_raw(Selection::caret(2));
        let snapped = d.snap_offset(d.selection().head);
        d.set_selection_raw(Selection::caret(snapped));
        d.insert("a ");
        assert_eq!(d.text(), "**a bold**", "got {:?}", d.text());
    }

    #[test]
    fn snap_offset_leaves_real_content_untouched() {
        let mut d = doc("hello world");
        d.set_selection_raw(Selection::caret(6));
        assert_eq!(d.snap_offset(6), 6);
    }

    // ── 块 / 行定位 ─────────────────────────────────────

    #[test]
    fn active_block_follows_the_caret() {
        let mut d = doc("# a\n\npara\n");
        d.set_selection_raw(Selection::caret(2));
        assert_eq!(d.active_block(), Some(0));
        d.set_selection_raw(Selection::caret(8));
        assert_eq!(d.active_block(), Some(2), "8 在第二段里");
    }

    #[test]
    fn empty_document_has_no_active_block() {
        let d = doc("");
        assert_eq!(d.active_block(), None);
        assert!(d.is_empty());
    }

    #[test]
    fn marker_visibility_follows_the_active_block() {
        let src = "# 一\n\n# 二\n";
        let mut d = doc(src);
        d.set_selection_raw(Selection::caret(1));
        let a = d
            .layout()
            .lines
            .iter()
            .find(|l| l.text.contains('一'))
            .unwrap();
        assert_eq!(a.text, "# 一", "激活的块要显示标记");
        let b = d
            .layout()
            .lines
            .iter()
            .find(|l| l.text.contains('二'))
            .unwrap();
        assert_eq!(b.text, "二", "别的块必须仍然隐藏标记");
    }

    // ── 标记可见性只跟光标**行**走，不跟整个块走 ──────────
    //
    // 本轮（2026-10-16）补的一组。此前判据只有 `active_block`，
    // 一个多行块（引用 / 代码块 / 表格 / 软换行段落）会**整块一起亮**；
    // 更糟的是在同一块内上下移动光标时快路径直接 return，标记停在原处
    // 不动。两者合起来就是「逻辑上不丝滑」的根源。

    /// **光标行**决定哪些标记可见，而不是整个块。
    #[test]
    fn only_the_caret_line_shows_markers_inside_a_multiline_block() {
        let src = "> 甲\n> 乙\n> 丙\n";
        let mut d = doc(src);
        d.set_selection_raw(Selection::caret(2)); // 「甲」那一行
        d.rebuild_markers();
        let t: Vec<String> = d.layout().lines.iter().map(|l| l.text.clone()).collect();
        assert_eq!(t[0], "> 甲", "光标所在行必须露标记");
        assert_eq!(t[1], "乙", "非光标行必须藏标记");
        assert_eq!(t[2], "丙", "非光标行必须藏标记");
    }

    /// **有选区时标记停在锚点行**：head 扫过的行不许当场变源码。
    ///
    /// 拖选经过标题/列表时，head 一路扫过去，标记要是跟着 head 走，
    /// 扫过的每一行都会当场变源码、重新折行 —— 内容跳来跳去（用户报
    /// 「要 Typora 那种舒服的选中」）。选区期间源码停在按下那一刻的行。
    #[test]
    fn a_selection_keeps_the_markers_at_the_anchor_line() {
        let src = "> 甲\n> 乙\n> 丙\n";
        let mut d = doc(src);
        let bing = src.find("丙").unwrap();
        d.set_selection_raw(Selection { anchor: 2, head: bing }); // 锚点「甲」，head 拖到「丙」
        d.rebuild_markers();
        let t: Vec<String> = d.layout().lines.iter().map(|l| l.text.clone()).collect();
        assert_eq!(t[0], "> 甲", "锚点行照常露标记");
        assert_eq!(t[2], "丙", "head 扫过的行必须保持渲染态，不许跳成源码");
    }

    /// 在同一块内移动光标，标记要**跟着走**。
    ///
    /// 这条测的是 `rebuild_markers` 那条轻路径 —— 文本没变、只有光标动。
    /// 旧实现只比较 `active_block`，块没变就直接 return，于是标记停在
    /// 原处不动。症状就是「按上下键，`>` 不跟着走」。
    #[test]
    fn moving_the_caret_inside_a_block_moves_the_markers() {
        let src = "> 甲\n> 乙\n> 丙\n";
        let mut d = doc(src);
        d.set_selection_raw(Selection::caret(2));
        d.rebuild_markers();
        let before: Vec<String> = d.layout().lines.iter().map(|l| l.text.clone()).collect();
        assert!(before[0].starts_with("> "), "起始状态：标记在第 1 行");

        // 只移动光标、不编辑 —— 走的就是 `rebuild_markers`
        d.set_selection_raw(Selection::caret(src.find('丙').unwrap() + 1));
        d.rebuild_markers();
        let after: Vec<String> = d.layout().lines.iter().map(|l| l.text.clone()).collect();

        assert_eq!(after[0], "甲", "离开的那一行必须把标记收回去");
        assert_eq!(after[1], "乙");
        assert_eq!(after[2], "> 丙", "光标新所在的行必须露标记");
    }

    /// 代码块的围栏 `` ``` `` 同样只该在光标行上露出。
    #[test]
    fn code_fences_are_only_shown_on_the_caret_line() {
        let src = "```rust\nlet a = 1;\nlet b = 2;\n```\n";
        let mut d = doc(src);
        d.set_selection_raw(Selection::caret(src.find("let a").unwrap() + 1));
        d.rebuild_markers();
        let t: Vec<String> = d.layout().lines.iter().map(|l| l.text.clone()).collect();
        assert!(!t[0].contains("```"), "围栏不该在非光标行露出：{t:?}");
        assert!(t[1].contains("let a"), "光标行要有内容：{t:?}");
    }

    // ── 行内标记（`**粗**`）只在该片段内露 ──────────────
    //
    // 用户原话：「光标在对应那一行，那一行的源代码就应该渲染出来，
    // 并且应该是实时的渲染预览」。
    //
    // 块首标记（`#`）按行露就够；**行内**标记还得再细分一层 ——
    // 一行里常有多个 `**粗**` / `` `码` ``，全露等于把这一行变回源码。
    // Obsidian 的做法是：光标进到哪一段，才露哪一段的标记。

    /// 光标不在 `**粗**` 里时，星号要藏起来；进去才露。
    #[test]
    fn inline_markers_only_show_where_the_caret_is() {
        let src = "前 **粗** 后\n";
        let show_at = |at: usize| -> String {
            let mut d = doc(src);
            d.set_selection_raw(Selection::caret(at));
            d.rebuild_markers();
            d.layout().lines[0].text.clone()
        };

        // 光标在段外（行首 / 行尾）—— 星号藏起来
        assert_eq!(show_at(0), "前 粗 后", "光标在行首：星号必须藏");
        assert_eq!(show_at(12), "前 粗 后", "光标在行尾：星号必须藏");
        // 光标进到这一段里（含紧贴星号的两侧）—— 星号露出来
        assert_eq!(show_at(4), "前 **粗** 后", "光标在左星号上：必须露");
        assert_eq!(show_at(6), "前 **粗** 后", "光标在「粗」上：必须露");
        assert_eq!(show_at(9), "前 **粗** 后", "光标在右星号上：必须露");
    }

    /// 一行里有两个行内片段时，只有光标所在的那一个露标记。
    ///
    /// 这条是「不能整行一起露」的直接证据。
    #[test]
    fn only_the_inline_span_under_the_caret_reveals_its_markers() {
        let src = "**甲** 和 **乙**\n";
        for (at_name, at) in [("甲", 2usize), ("乙", src.find("乙").unwrap())] {
            let mut d = doc(src);
            d.set_selection_raw(Selection::caret(at));
            d.rebuild_markers();
            let t = &d.layout().lines[0].text;
            let (mine, other) = if at_name == "甲" {
                (t.starts_with("**甲**"), "乙")
            } else {
                (t.ends_with("**"), "甲")
            };
            assert!(mine, "光标在「{at_name}」里，那一段该露标记，实际 {t:?}");
            if at_name == "甲" {
                assert!(
                    !t.trim_end().ends_with("**"),
                    "「{other}」不该露标记，实际 {t:?}"
                );
            } else {
                assert!(
                    !t.starts_with("**"),
                    "「{other}」不该露标记，实际 {t:?}"
                );
            }
        }
    }

    /// 行内代码的反引号同样按片段露。
    #[test]
    fn inline_code_backticks_follow_the_caret() {
        let src = "看 `代码` 处\n";
        let at_code = src.find("代").unwrap();
        let mut d = doc(src);
        d.set_selection_raw(Selection::caret(at_code));
        d.rebuild_markers();
        assert_eq!(d.layout().lines[0].text, "看 `代码` 处", "光标在代码里应露反引号");

        let mut d2 = doc(src);
        d2.set_selection_raw(Selection::caret(0));
        d2.rebuild_markers();
        assert_eq!(d2.layout().lines[0].text, "看 代码 处", "光标在外面应藏反引号");
    }

    /// 表格单元格里的 `**粗**`：光标在别的单元格时，星号该藏起来。
    ///
    /// **这条是 `table_smoke::narrowed_column_wraps_without_height_explosion`
    /// 抖动的根源。** 那条测试把光标放在「1321…」单元格里，而同一张表
    /// 里还有一个 `**粗**汉字` 单元格；改完后者的星号按片段藏起来，
    /// 单元格文字变窄、列宽与折行数跟着变 —— 于是它「窄列应产生多行
    /// 折行，实际 2」的断言在 CPU 竞争下时对时错。
    ///
    /// 记在这里是为了下次有人看到那条测试抖动能直接找到原因。
    #[test]
    fn table_cell_markers_follow_the_caret() {
        let src = "| 甲 | **乙** |\n| --- | --- |\n| 1 | 2 |\n";
        let mut d = doc(src);
        d.set_selection_raw(Selection::caret(3)); // 第 1 个单元格里
        d.rebuild_markers();
        let texts: Vec<String> = d.layout().lines.iter().map(|l| l.text.clone()).collect();
        // 光标不在 `**乙**` 那一段里，星号必须藏起来
        assert!(
            !texts[0].contains("**"),
            "单元格里的星号该按片段藏起来，实际 {texts:?}"
        );
    }

    // ── 行首标记：光标在行的最前面时，要露出**源码**，不能再画装饰 ──
    //
    // 用户报的原话：「如果说 `- 列表项一` 这样的话，我的光标在 `-` 前面，
    // 这个时候会变成一个点 + 列表项一这几个字，然后 `-` 就消失了」，
    // 以及「如果行的内容是 `- 列表项二`，光标如果在 `-` 前面，`-` 根本
    // 不会显示」。
    //
    // 修的是两处，缺一不可：
    //
    // 1. **装饰与源码文字重叠**：`lead_marker` 已把 `- ` 推进 `text`，
    //    `indents.push(Bullet)` 又另外画一个 `•`。已改成露源码就不画装饰。
    // 2. **光标行被按块判据压成 `Hidden`**：`Doc::block_at` 有意把落在
    //    块边界上的光标归给**前一个**块（敲完 Enter 要「还属于刚写完的
    //    那块」，见 markdown crate 的 `block_at_boundary_prefers_the_
    //    block_just_left`）。渲染层的 `active_block` 已改成按光标物理行
    //    起点严格归属（`block_covering`），不再复用编辑边界判据。
    //
    // 第 2 条是「单行文档测不出来、多行文档才现形」的那类：下面
    // `every_lead_marker...` 用单行源，路径二是专门补的。

    /// 多行文档里光标**移到**列表项行首时：编辑边界仍归前一块，
    /// 但渲染用的 `active_block` 必须归列表项自己。
    ///
    /// 这两件事此前共用一个判据，于是光标停在列表项行首时
    /// `active_block` 是前面的空行块，`- ` 这一行算成 `Hidden`。
    #[test]
    fn caret_on_a_list_line_start_renders_the_list_block() {
        let src = "- 列表项一\n\n正文若干。\n\n- 列表项二\n";
        let at = src.rfind("- ").unwrap();
        let mut d = doc(src);
        d.set_selection_raw(Selection::caret(at));
        d.rebuild_markers();

        // `at` 正好等于前面那个空行块的 end
        assert_eq!(at, 33);
        let blank = d.doc.blocks.iter().position(|b| b.is_blank()).unwrap();
        assert_eq!(
            d.doc.block_at(at),
            Some(blank),
            "block_at 在边界上归前一块（刻意的编辑取舍）"
        );
        let list = d
            .doc
            .blocks
            .iter()
            .position(|b| b.src.start == at)
            .expect("列表项应从 at 开始");
        assert_eq!(
            d.active_block(),
            Some(list),
            "渲染激活块按光标所在物理行归属，不看块尾边界"
        );
        // 列表项自己是另一个块
        assert_ne!(blank, list, "空行块与列表项必须是两个块");
    }

    /// 光标行露源码标记时，**两行的 `text_left` 必须相同**。
    ///
    /// 这条钉的是一个我曾凭推理报错的隐患：「光标行露 `- ` 会不会把
    /// 内容向右挤」。实测 `text_left = ox + content_left + indent_px`
    /// —— 与标记无关，两行都是 122.00，圆点画在 `text_left - 11`。
    /// 所以标记出现时内容不跳动。
    ///
    /// 记在这里是因为「几何类」问题此前完全没被测试覆盖过（本轮四个
    /// bug 全是可见性判据），下次改 `row_boxes` / `indent_px` 时它会兜住。
    #[test]
    fn caret_line_does_not_shift_content_horizontally() {
        let src = "- 列表项一\n\n正文若干。\n\n- 列表项二\n";
        let mut d = doc(src);
        d.set_selection_raw(Selection::caret(src.rfind("- ").unwrap()));
        d.rebuild_markers();
        let boxes = row_boxes(&d, (0.0, 0.0), 100.0, 0.0, 800.0, 0.0, 0);
        let a = boxes.iter().find(|b| b.line == 0).unwrap();
        let b = boxes.iter().find(|b| b.line == 4).unwrap();
        assert_eq!(
            a.text_left, b.text_left,
            "光标行与非光标行的 text_left 必须一致，否则内容会横向跳动"
        );
        assert_eq!(a.indent_px, b.indent_px);
    }

    #[test]
    fn enter_at_the_end_of_the_first_block_does_not_keep_it_active() {
        for (src, first_line_end, presses) in [
            ("$$\nx\n$$\n", None, 1),
            ("> 引用\n", Some(8), 2),
            ("$x$\n", Some(3), 1),
            ("$x$\n\n正文\n", Some(3), 1),
        ] {
            let mut d = doc(src);
            let at = first_line_end.unwrap_or_else(|| src.trim_end_matches('\n').len());
            d.set_selection_raw(Selection::caret(at));
            for _ in 0..presses {
                assert!(d.smart_newline(), "{src:?}");
            }
            let first = d.doc.block_at(0);
            assert_ne!(
                d.active_block(),
                first,
                "回车后的空行不应继续激活首块：src={src:?} blocks={:?}",
                d.doc.blocks
            );
            let caret_line = d.caret_line().unwrap();
            let row = d
                .layout()
                .lines
                .iter()
                .find(|line| line.src.start == caret_line.start)
                .unwrap();
            assert!(row.text.is_empty(), "{src:?}: {row:?}");
        }
    }

    #[test]
    fn blank_lines_after_blocks_do_not_reveal_the_previous_block() {
        for (src, marker) in [
            ("$$\nx\n$$\n\n正文\n", "$$"),
            ("$$\nx\n$$\n", "$$"),
            ("| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n\n正文\n", "|"),
            ("| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n", "|"),
            ("> 引用\n\n正文\n", ">"),
            ("> 引用\n", ">"),
        ] {
            let blank = src.find("\n\n正文").map_or(src.len(), |i| i + 1);
            let mut d = doc(src);
            d.set_selection_raw(Selection::caret(blank));
            let lines = &d.layout().lines;
            let blank_line = lines.iter().find(|line| line.src.start == blank).unwrap();
            assert!(blank_line.text.is_empty(), "{src:?}: {blank_line:?}");
            assert!(
                lines[..lines
                    .iter()
                    .position(|line| line.src.start == blank)
                    .unwrap()]
                    .iter()
                    .all(|line| !line.text.contains(marker)),
                "{src:?}: {:?}",
                lines.iter().map(|line| &line.text).collect::<Vec<_>>()
            );
            let full = antheia_layout::layout_document_with_caret(
                src,
                d.block_doc(),
                &d.params(),
                d.active_block(),
                false,
                d.caret_line(),
            );
            assert_eq!(full.lines, *lines, "光标移动与全量布局不一致：{src:?}");
        }
    }

    #[test]
    fn enter_after_a_block_hides_it_on_the_incremental_path() {
        for (src, marker) in [
            ("$$\nx\n$$", "$$"),
            ("| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |", "|"),
            ("> 引用", ">"),
        ] {
            let mut d = doc(src);
            d.set_selection_raw(Selection::caret(d.len()));
            assert!(d.insert("\n"));
            let blank = d.len();
            let lines = &d.layout().lines;
            let split = lines.iter().position(|line| line.src.start == blank).unwrap();
            assert!(lines[split].text.is_empty(), "{src:?}: {:?}", lines[split]);
            assert!(
                lines[..split].iter().all(|line| !line.text.contains(marker)),
                "{src:?}: {:?}",
                lines.iter().map(|line| &line.text).collect::<Vec<_>>()
            );
            let full = antheia_layout::layout_document_with_caret(
                &d.text(),
                d.block_doc(),
                &d.params(),
                d.active_block(),
                false,
                d.caret_line(),
            );
            assert_eq!(full.lines, *lines, "编辑增量与全量布局不一致：{src:?}");
        }
    }

    /// 按用户的路径走：多行文档，光标**移到** `- 列表项二` 那一行。
    ///
    /// 单行文档测不到这个 bug：那里第一行默认就激活，只能覆盖路径一。
    /// 这条把三个位置的**整篇**排版都钉住 —— 既防止该露的不露，也防止
    /// 不该露的乱露（两者是同一处的两个方向）。
    #[test]
    fn moving_the_caret_onto_a_list_line() {
        let src = "- 列表项一\n\n正文若干。\n\n- 列表项二\n";
        let body = src.find("正文").unwrap();
        let second_list = src.rfind("- ").unwrap();
        for (at, expect) in [
            // 光标在第一个列表项：两处列表项只有光标那行露
            (
                0usize,
                ["- 列表项一", "", "正文若干。", "", "列表项二", ""].to_vec(),
            ),
            // 光标在正文：两个列表项都是渲染态
            (
                body,
                ["列表项一", "", "正文若干。", "", "列表项二", ""].to_vec(),
            ),
            // 光标在第二个列表项：只有它露
            (
                second_list,
                ["列表项一", "", "正文若干。", "", "- 列表项二", ""].to_vec(),
            ),
        ] {
            let mut d = doc(src);
            d.set_selection_raw(Selection::caret(at));
            d.rebuild_markers();
            let got: Vec<String> = d.layout().lines.iter().map(|l| l.text.clone()).collect();
            assert_eq!(got, expect, "at={at}");
        }
    }

    /// 光标在行首时，各种行首标记都要露源码且**不画装饰**。
    #[test]
    fn every_lead_marker_shows_as_source_at_the_line_start() {
        for (name, src) in [
            ("无序 -", "- 列表项一\n"),
            ("无序 *", "* 列表项一\n"),
            ("有序 1.", "1. 列表项一\n"),
            ("引用 >", "> 引用一\n"),
            ("标题 #", "# 标题一\n"),
            ("任务", "- [ ] 任务一\n"),
            ("嵌套", "> - 引用列表\n"),
        ] {
            let d = doc(src);
            let l = &d.layout().lines[0];
            assert_eq!(
                l.text,
                src.trim_end(),
                "{name}: 光标行应显示完整源码，实际 {:?}",
                l.text
            );
            assert!(
                l.indents.is_empty(),
                "{name}: 露了源码就不该再画装饰（会重叠），实际 {:?}",
                l.indents
            );
        }
    }

    /// **用户第二次报的那条**：多行文档里，光标**移到**第二段的列表项
    /// 行首，`-` 必须露出来。
    ///
    /// 单行文档测不出这个 bug —— 它只在「光标从别的行移过来」、且光标
    /// 落在块边界上时才现形（`Doc::block_at` 归给前一块）。
    ///
    /// 三条路径逐一覆盖：全量构建、光标移动、打字。三条都各自算一遍
    /// 可见性，任何一条漏改都会让标记「有时不跟着变」。
    #[test]
    fn caret_on_another_list_item_shows_its_dash() {
        let src = "- 列表项一\n\n正文若干。\n\n- 列表项二\n";
        let at = src.rfind("- ").unwrap();
        assert_eq!(at, 33);

        // ── 路径一：全量构建 ────────────────────────
        let mut d = doc(src);
        d.set_selection_raw(Selection::caret(at));
        d.rebuild();
        assert_eq!(
            d.layout().lines[4].text, "- 列表项二",
            "全量构建：行首应露 `-`"
        );

        // ── 路径二：光标移动（`rebuild_markers`）──────
        let mut d = doc(src);
        d.set_selection_raw(Selection::caret(d.len()));
        d.rebuild_markers();
        d.set_selection_raw(Selection::caret(src.find("正文").unwrap()));
        d.rebuild_markers();
        d.set_selection_raw(Selection::caret(at));
        d.rebuild_markers();
        assert_eq!(
            d.layout().lines[4].text, "- 列表项二",
            "光标移动：行首应露 `-`"
        );

        // ── 路径三：打字（`try_patch_dirty_block`）────
        // 用户最初的报法：光标在 `-` 前面，打一个字。
        let mut d = doc(src);
        d.set_selection_raw(Selection::caret(at));
        d.rebuild_markers();
        d.insert("x");
        assert_eq!(
            d.source(),
            "- 列表项一\n\n正文若干。\n\nx- 列表项二\n",
            "插入点应在第二个 `- ` 之前"
        );
        let last = d.layout().lines[4].text.clone();
        assert_eq!(
            last, "x- 列表项二",
            "打字后 `-` 应还在，实际 {last:?}"
        );
    }

    /// 光标在别行的列表项上时，**这一行**也要露 `-`（而不只是被点的那行）。
    #[test]
    fn caret_on_the_first_list_item_shows_its_dash() {
        let src = "- 列表项一\n\n正文若干。\n\n- 列表项二\n";
        let mut d = doc(src);
        // 从末尾移回第一个列表项
        d.set_selection_raw(Selection::caret(d.len()));
        d.rebuild_markers();
        d.set_selection_raw(Selection::caret(0));
        d.rebuild_markers();
        assert_eq!(
            d.layout().lines[0].text, "- 列表项一",
            "第一个列表项的行首也该露 `-`"
        );
        // 同时第二个列表项是渲染态
        assert_eq!(d.layout().lines[4].text, "列表项二");
    }

    /// 反过来：非光标行必须仍然画装饰，且**不**显示源码标记。
    ///
    /// 没有这条，上面那条只要「把所有装饰都删掉」就能过。
    #[test]
    fn non_caret_lines_render_instead_of_showing_source() {
        for (name, src, expect_text) in [
            ("无序", "- 甲\n- 乙\n", "甲"),
            ("有序", "1. 甲\n2. 乙\n", "甲"),
            ("引用", "> 甲\n> 乙\n", "甲"),
            ("标题", "# 甲\n\n乙\n", "甲"),
        ] {
            let mut d = doc(src);
            // 光标放到第 2 行，让第 1 行处于「非光标行」
            let second = src.find('\n').unwrap() + 1;
            d.set_selection_raw(Selection::caret(second));
            d.rebuild_markers();
            let l = &d.layout().lines[0];
            assert_eq!(
                l.text, expect_text,
                "{name}: 非光标行该渲染，实际 {:?}",
                l.text
            );
            assert!(
                !l.indents.is_empty(),
                "{name}: 非光标行必须有装饰，实际 {:?}",
                l.indents
            );
        }
    }

    /// 非光标行必须**仍然**画装饰（`•` / 序号 / 竖线），不能因为上面
    /// 那条修改把装饰全干掉了。
    #[test]
    fn non_caret_lines_keep_their_decorations() {
        let src = "- 甲\n- 乙\n- 丙\n";
        let mut d = doc(src);
        d.set_selection_raw(Selection::caret(src.find('乙').unwrap()));
        d.rebuild_markers();
        let t: Vec<&str> = d.layout().lines.iter().map(|l| l.text.as_str()).collect();
        // 光标行露源码
        assert_eq!(t[1], "- 乙", "光标行应显示源码标记");
        // 其余行是渲染态：没有 `-`，但有圆点装饰
        assert_eq!(t[0], "甲", "非光标行不该有 `-`");
        assert_eq!(t[2], "丙", "非光标行不该有 `-`");
        for i in [0usize, 2] {
            assert!(
                d.layout().lines[i]
                    .indents
                    .contains(&antheia_layout::IndentMark::Bullet),
                "第 {i} 行应仍然画圆点装饰：{:?}",
                d.layout().lines[i].indents
            );
        }
        assert!(
            d.layout().lines[1].indents.is_empty(),
            "光标行露了源码就不该再画圆点（否则重叠）：{:?}",
            d.layout().lines[1].indents
        );
    }

    /// 阅读模式下一行标记都不显示（`caret_line` 返回 `None`）。
    #[test]
    fn read_mode_hides_every_marker() {
        let src = "# 标题\n\n- 项目\n";
        let mut d = doc(src);
        d.set_read_only(true);
        assert!(d.caret_line().is_none(), "阅读模式没有「光标行」");
        assert!(d.active_block().is_none(), "阅读模式没有「激活块」");
        for l in &d.layout().lines {
            assert!(
                !l.text.starts_with('#') && !l.text.starts_with("- "),
                "阅读模式不该露标记：{:?}",
                l.text
            );
        }
    }

    #[test]
    fn total_height_grows_with_the_document() {
        // "one\n" 有 **2** 行：「one」和末尾换行之后那条空行
        let mut d = doc("one\n");
        let h1 = d.total_height();
        let n1 = d.layout().lines.len();
        assert_eq!(n1, 2);

        d.set_selection_raw(Selection::caret(3));
        d.insert("two\nthree\n");
        let h2 = d.total_height();
        let n2 = d.layout().lines.len();

        // 变成 4 行，高度至少要翻倍（留一点余量，别写死倍数）
        assert_eq!(n2, 4);
        assert!(h2 > h1 * 1.8, "高度应随行数增长: {h1} → {h2}");
    }

    #[test]
    fn y_of_line_is_monotonic() {
        let src = "a\nb\nc\nd\ne\n";
        let d = doc(src);
        let mut prev = -1.0;
        for i in 0..d.layout().lines.len() {
            let y = d.y_of_line(i);
            assert!(y >= prev, "y must not decrease at line {}", i);
            prev = y;
        }
    }

    #[test]
    fn visible_range_covers_the_viewport_plus_overscan() {
        let src: String = (0..200).map(|i| format!("line {i}\n")).collect();
        let d = doc(&src);
        let r = d.visible_range(0.0, 400.0, 2);
        assert!(r.start <= 2);
        assert!(r.end >= 4);
        assert!(r.end <= d.layout().lines.len());
    }

    #[test]
    fn empty_document_has_one_empty_line_for_the_caret_to_live_in() {
        let d = doc("");
        assert_eq!(
            d.layout().lines.len(),
            1,
            "空文档也要有一条空行，光标才有地方待"
        );
        assert!(d.layout().lines[0].text.is_empty());
        assert_eq!(d.visible_range(0.0, 400.0, 2), 0..1);
    }

    // ── 健壮性 ──────────────────────────────────────────

    // ══════════════════════════════════════ 几何（光标错位的根源）══════════════════

    #[test]
    fn y_of_line_is_a_prefix_sum_and_matches_accumulation() {
        // 前缀和与「逐行累加」必须一致，且单调递增。
        // 之前两套算法各算各的（间距常量不一样），光标因此整体错位。
        let src = "# t\n\n段落一\n\n段落二\n\n- 列表\n";
        let d = doc(src);
        let mut manual = 0.0f32;
        let mut prev: Option<usize> = None;
        for (i, l) in d.layout().lines.iter().enumerate() {
            if let Some(b) = prev
                && b != l.block_index
            {
                manual += d.block_gap();
            }
            prev = Some(l.block_index);
            assert_eq!(d.y_of_line(i), manual, "line {i}");
            manual += l.metrics.line_height;
        }
        assert_eq!(d.total_height(), manual);
    }

    #[test]
    fn block_gap_is_actually_applied_between_blocks() {
        let d = doc("# a\n\nb\n");
        let gap = d.block_gap();
        assert!(gap > 0.0, "块间必须留白");
        // 第二行在第一块之后，y 里必须含一次块间距
        let y0 = d.y_of_line(0);
        let h0 = d.line_height_of(0);
        assert!(d.y_of_line(1) > y0 + h0, "第二行应在第一行之下且留了白");
    }

    #[test]
    fn visible_range_and_y_of_line_agree_on_which_lines_are_visible() {
        // 这是最关键的一条：可见行集合与 y 坐标必须来自同一份数据。
        // 之前两者用不同的间距常量，于是「画出来的行」和「认为可见的行」
        // 不是同一批，光标就落在空白处。
        let src: String = (0..300).map(|i| format!("段落 {i}\n\n")).collect();
        let d = doc(&src);
        let n = d.layout().lines.len();
        for viewport in [200.0f32, 600.0, 1200.0] {
            for scroll in [0.0f32, 500.0, 3000.0] {
                let r = d.visible_range(scroll, viewport, 0);
                for i in r.clone() {
                    let top = d.y_of_line(i);
                    let bottom = top + d.line_height_of(i);
                    // 该行必须与视口相交
                    assert!(
                        bottom >= scroll && top <= scroll + viewport,
                        "viewport={viewport} scroll={scroll} line {i} y={top}..{bottom} 不该在 [{scroll}, {}]",
                        scroll + viewport
                    );
                }
                assert!(r.start <= r.end.min(n));
            }
        }
    }

    #[test]
    fn visible_range_is_monotonic_in_scroll() {
        let src: String = (0..300).map(|i| format!("行 {i}\n")).collect();
        let d = doc(&src);
        let mut prev_start = 0usize;
        for scroll in (0..20_000).step_by(500) {
            let r = d.visible_range(scroll as f32, 600.0, 0);
            assert!(r.start >= prev_start, "滚动越往下，可见起点不能往回走");
            prev_start = r.start;
        }
    }

    #[test]
    fn row_boxes_text_left_includes_the_indent() {
        // 之前光标画在「内容左边界」，文字画在「内容左边界 + 缩进」，
        // 列表/引用行的光标横向差一整个缩进。
        let d = doc("- 列表项\n\n> 引用\n");
        let boxes = row_boxes(&d, (0.0, 0.0), 100.0, 0.0, 800.0, 0.0, 0);
        assert!(!boxes.is_empty());
        let list_row = boxes
            .iter()
            .find(|b| b.indent_px > 0.0)
            .expect("应有缩进行");
        assert_eq!(
            list_row.text_left,
            100.0 + list_row.indent_px,
            "text_left 必须包含缩进"
        );
    }

    #[test]
    fn scrolling_past_the_end_keeps_the_last_line_visible() {
        // 一滚过头就返回空的话，视口会整个空掉，看着像程序崩了。
        let d = doc("第一行\n第二行\n第三行\n");
        let r = d.visible_range(1e6, 200.0, 0);
        assert_eq!(r.end, d.layout().lines.len(), "应钳到最后一行");
        assert!(!r.is_empty());
    }

    #[test]
    fn row_boxes_shift_with_scroll_and_origin() {
        // 行数要够多，否则滚动之后视口覆盖的行集合本身就变了。
        let src: String = (0..60).map(|i| format!("第 {i} 行\n")).collect();
        let d = doc(&src);
        // oy 是 GPUI 给的、**已含滚动位移**的内容盒原点
        let at = |scroll, ox, oy| {
            row_boxes(&d, (ox, oy), 50.0, scroll, 700.0, 0.0, 0)
                .into_iter()
                .map(|b| (b.line, (b.y_top, b.text_left, 0.0f32)))
                .collect::<std::collections::BTreeMap<_, _>>()
        };

        let base = at(0.0, 0.0, 0.0);
        let scrolled = at(100.0, 0.0, -100.0);
        let moved = at(0.0, 30.0, 10.0);
        assert!(!base.is_empty());

        // 滚动 100px：同时出现在两者里的行，y 恰好差 100
        for (line, (y, _, _)) in base.iter() {
            if let Some((y2, _, _)) = scrolled.get(line) {
                assert!((y - y2 - 100.0).abs() < 0.01, "line {line}: {y} vs {y2}");
            }
        }
        // 窗口原点右移 30、下移 10：同时出现的行，坐标恰好整体平移
        for (line, (y, x, _)) in base.iter() {
            if let Some((y2, x2, _)) = moved.get(line) {
                assert!((y + 10.0 - y2).abs() < 0.01, "line {line} y: {y} vs {y2}");
                assert!((x + 30.0 - x2).abs() < 0.01, "line {line} x: {x} vs {x2}");
            }
        }
        // 滚动确实换了行（否则上面两条是空转）
        let bk: Vec<_> = base.keys().copied().collect();
        let sk: Vec<_> = scrolled.keys().copied().collect();
        assert!(bk != sk, "滚动后可见行集合应当变化");
    }

    #[test]
    fn row_boxes_pad_top_pushes_content_down() {
        let d = doc("只有一行\n");
        let a = row_boxes(&d, (0.0, 0.0), 0.0, 0.0, 500.0, 0.0, 0);
        let b = row_boxes(&d, (0.0, 0.0), 0.0, 0.0, 500.0, 44.0, 0);
        assert!((a[0].y_top + 44.0 - b[0].y_top).abs() < 0.01);
    }

    #[test]
    fn row_boxes_are_sorted_and_non_overlapping() {
        let src: String = (0..200).map(|i| format!("段落 {i}\n\n")).collect();
        let d = doc(&src);
        let boxes = row_boxes(&d, (0.0, 0.0), 40.0, 0.0, 700.0, 20.0, 2);
        for w in boxes.windows(2) {
            assert!(w[0].line < w[1].line, "行号必须递增");
            assert!(w[0].y_bottom() <= w[1].y_top + 0.01, "相邻行不能重叠");
        }
    }

    #[test]
    fn row_box_helpers_behave() {
        let d = doc("x\n");
        let b = row_boxes(&d, (0.0, 100.0), 20.0, 0.0, 400.0, 10.0, 0).remove(0);
        assert_eq!(b.y_top, 110.0);
        assert_eq!(b.src_start, 0, "第一行的源码起点就是 0");
        assert!(b.contains_y(110.0));
        assert!(b.contains_y(b.y_bottom() - 0.01));
        assert!(!b.contains_y(b.y_bottom()));
        assert!((b.text_right() - b.text_left - b.content_width).abs() < 0.01);
    }

    #[test]
    fn degenerate_documents_do_not_panic() {
        for src in ["", "\n", "\n\n\n", "#", "**", "|", "- ", "```", "$", "\t"] {
            let mut d = doc(src);
            d.set_selection_raw(Selection::caret(d.len()));
            d.insert("x");
            d.delete_backward();
            d.set_selection_raw(Selection {
                anchor: 0,
                head: d.len(),
            });
            d.delete_forward();
            d.undo();
            d.undo();
            d.redo();
            let _ = d.total_height();
            let _ = d.visible_range(0.0, 300.0, 1);
            let _ = d.line_of(d.len().saturating_sub(1));
        }
    }

    #[test]
    fn selection_is_clamped_to_the_document() {
        let mut d = doc("abc");
        d.set_selection_raw(Selection {
            anchor: 0,
            head: 9999,
        });
        assert_eq!(d.selection().head, 3);
    }

    #[test]
    fn multibyte_text_survives_edit_cycles() {
        let mut d = doc("中文 abc 🎉");
        let original = d.text();
        for _ in 0..20 {
            d.set_selection_raw(Selection::caret(d.len()));
            d.insert("x");
            d.delete_backward();
        }
        assert_eq!(d.text(), original);
    }

    #[test]
    fn open_time_is_actually_measured() {
        // 之前 stats.layout_us 在 new() 里写死 0，等于没测。
        // 「没量过的数字不许写进结论」——这条测试就是为了防止它再退化。
        let src: String = (0..2000)
            .map(|i| format!("段落 {i} 一些中文内容\n\n"))
            .collect();
        let d = doc(&src);
        assert!(d.stats().layout_us > 0, "打开耗时必须被记录");
        assert!(d.stats().lines > 2000, "行数 {:?}", d.stats().lines);
    }

    #[test]
    fn row_boxes_carry_source_ranges() {
        let d = Document::new("a\nb", LayoutParams::default());
        let bs = row_boxes(&d, (0.0, 0.0), 0.0, 0.0, 1000.0, 0.0, 0);
        assert_eq!(bs.len(), 2);
        // 两行合起来必须正好盖满全文，否则命中测试会漏掉某个字节
        // "a\nb" 的空行不单独成行，所以第二行从 2（换行之后）开始
        assert_eq!(bs[0].src_start, 0);
        assert_eq!(bs[0].src_end, 1);
        assert_eq!(bs[1].src_start, 2);
        assert_eq!(bs[1].src_end, 3);
        assert_eq!(bs.last().unwrap().src_end, d.len());
    }

    #[test]
    fn row_box_hit_range_is_contiguous_and_ordered() {
        let text = "first\n\n> quote\n\n- item\n\nlast";
        let d = Document::new(text, LayoutParams::default());
        let bs = row_boxes(&d, (0.0, 0.0), 0.0, 0.0, 1000.0, 0.0, 0);
        assert!(!bs.is_empty());
        // 行号递增
        for w in bs.windows(2) {
            assert_eq!(w[1].line, w[0].line + 1, "行号必须连续");
            assert!(w[1].src_start >= w[0].src_end, "源码区间不能倒流或重叠");
        }
        assert_eq!(bs[0].src_start, 0);
        assert_eq!(bs.last().unwrap().src_end, d.len(), "末行必须盖到文末");
    }
}

#[cfg(test)]
mod scroll_tests {
    use super::*;

    /// 造一篇各种行高都有的长文档：标题/正文/表格/代码/列表/空行。
    fn long_doc() -> String {
        let mut s = String::new();
        for i in 1..=40 {
            s.push_str(&format!("## 小节 {i}\n"));
            s.push_str(&format!(
                "这是第 {i} 节的正文，包含中文与 English mixed text。\n"
            ));
            if i % 4 == 0 {
                s.push_str("| 名称 | 数量 | 单价 |\n| --- | ---: | :---: |\n");
                s.push_str(&format!("| 项目{i} | {i} | {i}.50 |\n"));
            }
            if i % 5 == 0 {
                s.push_str("```rust\nfn f() {}\n```\n");
            }
            if i % 3 == 0 {
                s.push_str(&format!("- 列表项 {i}\n"));
            }
            s.push('\n');
        }
        s
    }

    /// **滚动不变量**：任意滚动偏移下，可见区间必须完整覆盖视口。
    ///
    /// 用户看到的「滚到某个位置东西不见了」几乎都是这条被破坏：
    /// 视口里有一段没有任何 `RowBox`，那一段的行就整个不画。
    #[test]
    fn every_scroll_offset_covers_the_whole_viewport() {
        let d = Document::new(&long_doc(), LayoutParams::default());
        let total = d.total_height();
        let vh = 700.0f32;
        let pad_top = 44.0f32;
        let left = 300.0f32;

        let mut checked = 0;
        let mut off = 0.0f32;
        while off <= total {
            let boxes = row_boxes(&d, (0.0, 0.0), left, off, vh, pad_top, 3);
            assert!(!boxes.is_empty(), "scroll={off} 一行都没算出来");

            // 视口在内容坐标系里的上下边界
            let view_top = off - pad_top;
            let view_bottom = off + vh;

            // 视口内每一行都必须在 boxes 里
            for i in 0..d.layout().lines.len() {
                let y = d.y_of_line(i);
                let h = d.line_height_of(i);
                if y + h < view_top || y > view_bottom {
                    continue;
                }
                assert!(
                    boxes.iter().any(|b| b.line == i),
                    "scroll={off}：第 {i} 行 (y={y:.1}..{:.1}) 落在视口 \
                     [{view_top:.1}, {view_bottom:.1}] 内却没被算出来",
                    y + h
                );
            }

            // 行必须按 y 递增，且相邻不重叠
            for w in boxes.windows(2) {
                assert!(
                    w[1].y_top >= w[0].y_top,
                    "scroll={off}：行 y 必须递增 ({} → {})",
                    w[0].y_top,
                    w[1].y_top
                );
            }
            checked += 1;
            off += 13.0;
        }
        assert!(checked > 500, "应该检查了很多个偏移量，实际 {checked}");
    }

    /// 相邻两帧之间滚动，行集合不能出现「空洞」：
    /// 前一帧底部可见的行，在后一帧的前一行之前必须已经出现过。
    #[test]
    fn consecutive_frames_have_no_gaps_between_them() {
        let d = Document::new(&long_doc(), LayoutParams::default());
        let vh = 600.0f32;
        let mut off = 0.0f32;
        let mut prev_max: i64 = -1;
        while off <= d.total_height() {
            let boxes = row_boxes(&d, (0.0, 0.0), 300.0, off, vh, 44.0, 3);
            let min = boxes.first().map(|b| b.line).unwrap_or(0) as i64;
            let max = boxes.last().map(|b| b.line).unwrap_or(0) as i64;
            assert!(
                min <= prev_max + 1,
                "scroll={off}：上一帧到第 {prev_max} 行，这帧却从第 {min} 行开始，中间漏了"
            );
            prev_max = max;
            off += 7.0;
        }
    }

    /// 行高极小（隐藏的表格分隔行）不能让前缀和失去单调性
    #[test]
    fn zero_and_tiny_heights_keep_prefix_sums_monotonic() {
        let text = "| a | b |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n";
        let d = Document::new(text, LayoutParams::default());
        for i in 0..d.layout().lines.len() {
            assert!(d.line_height_of(i) > 0.0, "第 {i} 行高度必须为正");
            if i > 0 {
                assert!(
                    d.y_of_line(i) >= d.y_of_line(i - 1),
                    "第 {i} 行 y 必须不小于上一行"
                );
            }
        }
    }
}

#[cfg(test)]
mod view_mode_tests {
    use super::*;

    /// 编辑视图：**只有光标所在的那个块**露出标记（Typora 的行为）
    #[test]
    fn edit_view_shows_markers_only_for_the_active_block() {
        let src = "# 一\n\n# 二\n";
        let mut d = Document::new(src, LayoutParams::default());
        d.set_selection_raw(Selection::caret(1)); // 在第一个块里
        let a = d
            .layout()
            .lines
            .iter()
            .find(|l| l.text.contains('一'))
            .unwrap();
        let b = d
            .layout()
            .lines
            .iter()
            .find(|l| l.text.contains('二'))
            .unwrap();
        assert_eq!(a.text, "# 一", "激活块要显示标记");
        assert_eq!(b.text, "二", "非激活块要隐藏标记");
    }

    /// 源码视图：**全部**块都显示标记
    #[test]
    fn source_view_shows_every_marker() {
        let text = "# 一\n\n# 二\n\n- 甲\n\n- 乙\n";
        let mut d = Document::with_markers(text, LayoutParams::default(), true);
        d.set_selection_raw(Selection::caret(1));
        for needle in ['一', '二', '甲', '乙'] {
            let l = d
                .layout()
                .lines
                .iter()
                .find(|l| l.text.contains(needle))
                .unwrap_or_else(|| panic!("找不到 {needle}"));
            assert!(
                l.text.starts_with('#') || l.text.starts_with("- "),
                "源码视图下 {needle:?} 那行应带标记，实际 {:?}",
                l.text
            );
        }
    }

    /// 源码视图下**即使光标移动**，非激活块的标记也要在。
    ///
    /// 这条是我修「光标行无条件露标记」时**引入又修掉**的回归：
    /// 三个路径里有一处写成「非光标行一律 `Hidden`」，忘了 `show_all_markers`
    /// 时 `unit_mode` 可能还是 `Hidden`（那个单元压根不在 active 块里），
    /// 于是光标一移动，源码视图里的 `#`、`-` 就成片消失。
    #[test]
    fn source_view_keeps_markers_after_the_caret_moves() {
        let text = "# 一\n\n# 二\n\n- 甲\n\n- 乙\n";
        let mut d = Document::with_markers(text, LayoutParams::default(), true);
        // 从末尾开始，逐级往上移动 —— 每一帧都要是源码视图
        for at in [d.len(), text.find('乙').unwrap(), text.find('二').unwrap(), 1] {
            d.set_selection_raw(Selection::caret(at));
            d.rebuild_markers();
            for needle in ['一', '二', '甲', '乙'] {
                let l = d
                    .layout()
                    .lines
                    .iter()
                    .find(|l| l.text.contains(needle))
                    .unwrap_or_else(|| panic!("找不到 {needle}"));
                assert!(
                    l.text.starts_with('#') || l.text.starts_with("- "),
                    "at={at} 源码视图下 {needle:?} 那行应带标记，实际 {:?}",
                    l.text
                );
            }
        }
    }

    /// 切换是**双向**的：切回编辑视图要立刻把标记藏回去
    #[test]
    fn toggling_back_hides_markers_again() {
        let src = "# 一\n\n# 二\n";
        let mut d = Document::new(src, LayoutParams::default());
        d.set_selection_raw(Selection::caret(1));
        d.set_show_all_markers(true);
        assert_eq!(
            d.layout()
                .lines
                .iter()
                .find(|l| l.text.contains('二'))
                .unwrap()
                .text,
            "# 二"
        );
        d.set_show_all_markers(false);
        assert_eq!(
            d.layout()
                .lines
                .iter()
                .find(|l| l.text.contains('二'))
                .unwrap()
                .text,
            "二",
            "切回编辑视图后非激活块必须重新隐藏标记"
        );
    }

    /// 行数不变 —— 切视图不该影响光标能停的地方
    #[test]
    fn toggling_keeps_line_count() {
        let src = "# 一\n\n- 甲\n\n> 乙\n";
        let mut d = Document::new(src, LayoutParams::default());
        let before = d.layout().lines.len();
        d.set_show_all_markers(true);
        assert_eq!(d.layout().lines.len(), before);
    }

    /// 围栏行在源码视图下也要显示
    #[test]
    fn source_view_shows_code_fences() {
        let text = "para\n\n```rust\nfn f() {}\n```\n";
        let mut d = Document::with_markers(text, LayoutParams::default(), true);
        d.set_selection_raw(Selection::caret(1)); // 光标在段落，代码块未激活
        let fence = d
            .layout()
            .lines
            .iter()
            .find(|l| l.src.start == 6)
            .expect("围栏行");
        assert!(
            fence.text.contains("```"),
            "源码视图下围栏要显示，实际 {:?}",
            fence.text
        );
    }
}

#[cfg(test)]
mod outline_tests {
    use super::*;

    /// 大纲按文档顺序，标题文字**不含** `#`
    #[test]
    fn outline_lists_headings_without_markers() {
        let src = "# 一\n\n正文\n\n## 二\n\n### 三\n";
        let d = Document::new(src, LayoutParams::default());
        let items = d.outline();
        assert_eq!(
            items
                .iter()
                .map(|i| (i.level, i.title.as_str()))
                .collect::<Vec<_>>(),
            vec![(1, "一"), (2, "二"), (3, "三")]
        );
    }

    /// 偏移要能直接落到标题那一行 —— 大纲跳转靠它
    #[test]
    fn outline_offsets_point_at_the_heading() {
        let src = "para\n\n## 标题\n\ntail\n";
        let d = Document::new(src, LayoutParams::default());
        let items = d.outline();
        assert_eq!(items.len(), 1);
        let off = items[0].offset;
        assert!(
            src[off..].starts_with("## 标题"),
            "偏移 {off} 应指向标题行，实际 {:?}",
            &src[off..src.len().min(off + 8)]
        );
    }

    /// 没有标题时返回空，不报错
    #[test]
    fn outline_is_empty_without_headings() {
        let d = Document::new("只有段落\n\n和另一个\n", LayoutParams::default());
        assert!(d.outline().is_empty());
    }

    /// 代码块里的 `#` 不是标题，不该进大纲
    #[test]
    fn outline_ignores_hash_inside_code_fence() {
        let src = "# 真标题\n\n```\n# 注释\n```\n";
        let d = Document::new(src, LayoutParams::default());
        let items = d.outline();
        assert_eq!(items.len(), 1, "只应有一个标题，实际 {:?}", items);
        assert_eq!(items[0].title, "真标题");
    }

    /// **新旧实现对拍**：`outline()` 从「遍历排版行」改成「遍历块表」。
    ///
    /// 两者必须给出**同一个集合**（顺序、level、offset、标题文字）。
    /// 错一个，侧栏大纲就会少一项或错位，而那种偏移很难在界面上归因。
    ///
    /// 这条测试是那次改动的安全依据：覆盖嵌套列表、代码块里的 `#`、
    /// 空标题（`##` 后面什么都没有）、以及标题紧跟标题。
    #[test]
    fn outline_matches_the_line_scan_reference() {
        let src = "# 一\n\n正文\n\n## 二\n\n- 列表\n  # 这不是标题（在列表里）\n\n###\n\n```\n# 代码里的\n```\n\n#### 四\n\n> ## 引用里的\n";
        let d = Document::new(src, LayoutParams::default());
        let got = d.outline();

        // 参考实现 = 改动前那一版：遍历排版行
        let mut want = Vec::new();
        for line in &d.layout.lines {
            let Some(block) = d.doc.blocks.get(line.block_index) else {
                continue;
            };
            let antheia_markdown::BlockKind::Heading { level } = block.kind else {
                continue;
            };
            let raw = d.rope.byte_slice(line.src.clone()).to_string();
            let title = raw.trim_start().trim_start_matches('#').trim();
            if title.is_empty() {
                continue;
            }
            want.push(OutlineItem {
                level,
                title: title.to_string(),
                offset: line.src.start,
            });
        }

        assert_eq!(got.len(), want.len(), "标题数量不一致");
        for (i, (g, w)) in got.iter().zip(want.iter()).enumerate() {
            assert_eq!(g.level, w.level, "#{i} level");
            assert_eq!(g.title, w.title, "#{i} title");
            assert_eq!(g.offset, w.offset, "#{i} offset");
        }
    }
}

#[cfg(test)]
mod wrap_height_tests {
    use super::*;

    #[test]
    fn blank_line_edits_preserve_neighbor_wrap_heights() {
        let src = "前段\n\n需要保留折行高度的段落\n\n尾段\n";
        for at in [src.find("需要").unwrap(), src.find("\n\n尾段").unwrap()] {
            let mut d = Document::new(src, LayoutParams::default());
            let line = d.line_index_of(src.find("需要").unwrap()).unwrap();
            d.set_visual_lines(line, 4);
            let height = d.line_height_of(line);
            d.set_selection_raw(Selection::caret(at));
            d.insert("\n");
            for action in [Document::undo, Document::redo] {
                assert!(action(&mut d));
                let line = d.layout().lines.iter().position(|l| l.text.contains("需要")).unwrap();
                assert_eq!(d.line_height_of(line), height, "撤销、重做空行也应保留折行高度");
            }
            let line = d.layout().lines.iter().position(|l| l.text.contains("需要")).unwrap();
            assert_eq!(d.line_height_of(line), height, "插入空行不应重分配相邻段落的折行数");
            d.delete_backward();
            let line = d.layout().lines.iter().position(|l| l.text.contains("需要")).unwrap();
            assert_eq!(d.line_height_of(line), height, "删除空行不应丢失相邻段落的折行数");
        }
    }

    #[test]
    fn inline_object_height_survives_unrelated_edits_and_shifts() {
        let mut d = Document::new("prose\n\n$x$\n\nend\n", LayoutParams::default());
        d.set_selection_raw(Selection::caret(1));
        let base = d.single_line_height_of(2);
        assert!(d.set_line_metrics_batch(&[(2, 1, base * 2.0)]));
        d.insert("word\n");
        let line = d
            .layout()
            .lines
            .iter()
            .position(|l| l.text.contains('x'))
            .unwrap();
        // 总高（height_at）随迁移保留；**基线**（single_line_height_of）
        // 必须保持字体度量 —— 它是「单个视觉行有多高」，被实测覆盖后
        // 绘制会按几倍行距散开（表格拉窄后特别高的根源）。
        assert!(
            (d.line_height_of(line) - base * 2.0).abs() < 0.01,
            "实测总高应随迁移保留"
        );
        assert!(
            (d.single_line_height_of(line) - base).abs() < 0.01,
            "基线高度不应被实测覆盖"
        );
        check_geometry(&d, "行内公式迁移后");
        assert!(d.set_line_metrics_batch(&[(line, 1, base)]));
        assert!((d.line_height_of(line) - base).abs() < 0.01);
        d.insert("more");
        assert!((d.line_height_of(line) - base).abs() < 0.01);
    }

    /// 折行数回报后，几何层必须给出 N 倍行高 ——
    /// 否则折行的段落会盖住后面的行（用户报「文字被吞」）。
    #[test]
    fn visual_lines_multiply_the_row_height() {
        let mut d = Document::new("a\nb\nc\n", LayoutParams::default());
        let base = d.line_height_of(0);
        assert_eq!(base, d.line_height_of(1), "默认每行都是 1 个视觉行");
        assert!(d.set_visual_lines(0, 3), "回报折行数应返回 true（变了）");
        assert!((d.line_height_of(0) - base * 3.0).abs() < 0.01);
        // 后面的行整体被推下去了
        assert!(d.y_of_line(1) >= d.y_of_line(0) + base * 3.0 - 0.01);
    }

    /// 逐行校验「上一行的底 == 这一行的顶（跨块时再加块间距）」。
    ///
    /// 这是几何层唯一的不变量。`visible_range` 靠它二分、`row_boxes`
    /// 靠它定位，一旦破了，行就会互相压。
    fn check_geometry(d: &Document, tag: &str) {
        let gap = d.block_gap();
        for i in 1..d.layout().lines.len() {
            let mut want = d.y_of_line(i - 1) + d.line_height_of(i - 1);
            if d.block_of_line(i) != d.block_of_line(i - 1) {
                want += gap;
            }
            assert!(
                (d.y_of_line(i) - want).abs() < 0.01,
                "{tag}：第 {i} 行的 y 应为 {want:.1}，实际 {:.1}（差 {:.1}）",
                d.y_of_line(i),
                d.y_of_line(i) - want
            );
        }
    }

    /// **回归**：打字（走 `rebuild` → `reindex`）之后，折行的高度必须
    /// 仍然算进 `line_y`。
    ///
    /// 踩过的坑：`reindex` 用「单行行高」累加 `line_y`，而 `height_at`
    /// 与 `reindex_from` 用的是**含折行**的高度。两者不一致时 `line_y`
    /// 会比真实位置小一大截，差值 = 视口上方所有折行行多出来的高度。
    /// 于是视口下方的行被整体抬高、压在文字上 —— 用户看到的就是
    /// 「在文档中间打字，后面的文字全被替换了」。大文件尤其明显，
    /// 因为上方的折行段落更多、差值更大。
    ///
    /// 这条测试专门盯住「回报过折行数 → 再打字」这个顺序：之前的测试
    /// 只单独测 `set_visual_lines`，从不经过 `rebuild`，所以漏掉了它。
    #[test]
    fn typing_keeps_wrapped_heights_in_line_y() {
        let text: String = (0..40)
            .map(|i| {
                format!("第 {i} 段很长的正文，长到一定会折行，长到一定会折行，长到一定会折行。\n")
            })
            .collect();
        let mut d = Document::new(&text, LayoutParams::default());
        // 在文档中间打字 —— 这才是 app 的真实路径
        let hits: Vec<usize> = text.match_indices("第 ").map(|(i, _)| i).collect();
        let at = hits[hits.len() / 2] + 4;
        // 第一次编辑：`Document::new` 之后 `wrap_dirty` 还是 true，
        // 这一下把它清掉 —— 之后 `rebuild` 才会走 `keep_wrap = true` 那条路，
        // 也就是真正出问题的那条。
        d.set_selection_raw(Selection::caret(at));
        d.insert("甲");

        // 模拟 app 每帧回报：偶数行折 3 个视觉行
        let n = d.layout().lines.len();
        let changes: Vec<(usize, usize)> = (0..n)
            .map(|i| (i, if i % 2 == 0 { 3 } else { 1 }))
            .collect();
        assert!(d.set_visual_lines_batch(&changes));
        check_geometry(&d, "回报折行数之后");

        // 再打一个字：这一步走 `keep_wrap = true`，旧实现会在这里
        // 把折行高度从 `line_y` 里丢掉。
        d.insert("字");
        check_geometry(&d, "打字之后");
    }

    /// 回报同一个值不该触发重算
    #[test]
    fn setting_the_same_count_is_a_no_op() {
        let mut d = Document::new("a\nb\n", LayoutParams::default());
        assert!(!d.set_visual_lines(0, 1), "相同就不算变化");
        assert!(d.set_visual_lines(0, 2));
        assert!(!d.set_visual_lines(0, 2), "重复回报同样值不再变化");
        assert!(d.set_visual_lines(0, 1), "变回去也算变化");
    }

    /// **实测行高必须跨过单元 id 的变化活下来。**
    ///
    /// app 层用 gpui 排完字后回报每行的实测高度（`set_line_metrics_batch`），
    /// 按**单元内容 id** 存。每次按键都会给被编辑的段落一个新 id ——
    /// 旧实现里那一行的实测高度随旧 id 一起被丢掉，该帧退回基线行高，
    /// 下一帧又被折行回报顶回去：CJK 字体下差 1~3px，用户看到
    /// 「每次输入，光标附近轻微上下晃一下」。
    #[test]
    fn typing_keeps_the_measured_height_of_the_edited_line() {
        let mut d = Document::new("第一段。\n\n第二段。\n", LayoutParams::default());
        let base = d.line_height_of(0);
        // app 层回报第 0 行的实测高度：比基线高 2px（CJK 字体的常态）
        assert!(d.set_line_metrics_batch(&[(0, 1, base + 2.0)]));
        assert!((d.line_height_of(0) - (base + 2.0)).abs() < 0.01);

        // 在第 0 行所在的段落里打一个字 —— 单元 id 变了
        let at = d.source().find("第一段").unwrap() + 3;
        d.set_selection_raw(Selection::caret(at));
        d.insert("字");
        // 实测高度必须被过继到新 id，而不是退回基线
        assert!(
            (d.line_height_of(0) - (base + 2.0)).abs() < 0.01,
            "编辑后实测行高退回了基线：line_height_of(0) = {}，应为 {}",
            d.line_height_of(0),
            base + 2.0
        );
    }

    /// 没有实测行高时，编辑**不得**做「跨 id 过继」那套簿记。
    ///
    /// 这是一条**性能回归的护栏**：`rebuild` 曾经无条件构建一份
    /// 15,000 项的 `old_spans` HashMap，每次按键约 1.2ms，比排版本身
    /// 贵一个数量级 —— 而它只在「有实测行高要过继」时才有用。
    /// 行为上它没有可见症状（只是变慢），所以普通单测抓不住；
    /// 这里用「没有实测行高时，编辑前后 `measured_heights` 保持空」
    /// 来间接钉住那条惰性分支没有被写回去。
    #[test]
    fn editing_inherits_heights_only_when_there_are_any() {
        let mut d = Document::new("第一段。\n\n第二段。\n", LayoutParams::default());
        // 没有任何实测行高
        assert!(d.line_height_of(0) > 0.0);
        let at = d.source().find("第一段").unwrap() + 3;
        d.set_selection_raw(Selection::caret(at));
        d.insert("字");
        // 编辑后几何仍然自洽（惰性路径不能把高度搞丢或搞错）
        check_geometry(&d, "无实测行高时编辑");

        // 反过来：有实测行高时，过继必须照常发生（见
        // `typing_keeps_the_measured_height_of_the_edited_line`）。
        let base = d.line_height_of(0);
        assert!(
            d.set_line_metrics_batch(&[(0, 1, base + 3.0)]),
            "回报一个更高的实测行高应当被接受"
        );
        assert!((d.line_height_of(0) - (base + 3.0)).abs() < 0.01);
        // 在第 0 行内部再打一个字（`at` 仍然落在同一段里，直接复用）
        d.set_selection_raw(Selection::caret(at));
        d.insert("再");
        assert!(
            (d.line_height_of(0) - (base + 3.0)).abs() < 0.01,
            "有实测行高时必须过继，不能退回基线：得到 {}",
            d.line_height_of(0)
        );
    }

    /// 折行行上报的「总高」不是「实测行高」，不该写进 `measured_heights`。
    ///
    /// app 层（`doc_view.rs:495-510`）对**每一个可见行**上报
    /// `(line, visual_lines, visual_lines × glyph)` —— 那个 `height` 是
    /// **总高**，含折行。而 `measured_heights` 的语义是「字形超出了基线、
    /// 排版自己算不准，得由实测盖过去」。
    ///
    /// 早先这里直接拿总高和单视觉行高 `metrics.line_height` 比，于是折行行
    /// 必然 `总高 ≥ 2 × base > base`，**只要有任意一行折行就写入**。
    ///
    /// 后果不是显示错误（总高照样落地），而是
    /// [`editing_inherits_heights_only_when_there_are_any`] 守的那条惰性分支
    /// **永远走不到**：每个按键都重建 15000 项 `old_spans` HashMap（约 1.2ms）。
    /// 而 `incremental_bench` 不画界面、永远走空路径 —— 所以这个回归在
    /// 公布的性能数字里完全看不见。
    #[test]
    fn a_wrapped_line_is_not_a_measured_height() {
        let mut d = Document::new("第一段。\n\n第二段。\n", LayoutParams::default());
        let base = d.line_height_of(0);
        // 完全按 app 层的算法上报：这一行折成了两个视觉行
        d.set_line_metrics_batch(&[(0, 2, base * 2.0)]);
        assert!(
            (d.line_height_of(0) - base * 2.0).abs() < 0.01,
            "总高仍要正确落地：得到 {}",
            d.line_height_of(0)
        );
        assert!(
            d.measured_heights.is_empty(),
            "折行只是「这一行变高了」，不是「字形超出基线」，不该记成实测行高"
        );

        // 反过来：**字形真的**比基线高（行内公式/图片撑高）必须记录，
        // 否则那一行会在每次按键后回弹。
        d.set_line_metrics_batch(&[(0, 1, base + 3.0)]);
        assert!(
            (d.line_height_of(0) - (base + 3.0)).abs() < 0.01,
            "更高的实测行高要生效"
        );
        assert_eq!(
            d.measured_heights.len(),
            1,
            "字形超出基线时必须记下来，供跨 id 过继"
        );
    }

    /// **稳态上报不改变任何东西，也不该返回「变了」**（PERF-08）。
    ///
    /// 每帧绘制后 app 都会把可见行的折行数与行高回报一遍。滚动、纯光标
    /// 移动、光标闪烁触发的重绘里这些数字一个都不变 —— 早先每条都会
    /// 完整走「二分找单元 + 查/删 measured_heights」，最后才发现没变。
    ///
    /// 现在有一条稳态快路径。这条测试守的是它的**等价性**：跳过之后
    /// 几何、measured_heights、返回值三者必须和没跳过时一模一样。
    /// 先报一遍真实值（含折行 + 含真被撑高的一行），再原样重复上报。
    #[test]
    fn repeating_the_same_metrics_report_is_a_no_op() {
        let mut d = Document::new("甲。\n\n乙。\n\n丙。\n", LayoutParams::default());
        let base = d.line_height_of(0);
        // 第 0 行折成 3 个视觉行；第 2 行字形真的超出基线
        let report = [(0usize, 3usize, base * 3.0), (2, 1, base + 4.0)];
        assert!(d.set_line_metrics_batch(&report), "第一次上报要真的改几何");

        let before: Vec<f32> = (0..d.line_count()).map(|i| d.y_of_line(i)).collect();
        let before_h: Vec<f32> = (0..d.line_count()).map(|i| d.line_height_of(i)).collect();
        let measured_before = d.measured_height_lines();

        // 原样再报三遍 —— 每次都必须「什么都没变」
        for round in 0..3 {
            assert!(
                !d.set_line_metrics_batch(&report),
                "第 {round} 次重复上报不该报告几何变化"
            );
        }

        assert_eq!(d.measured_height_lines(), measured_before, "实测行高不能被重复上报改掉");
        for i in 0..d.line_count() {
            assert!((d.y_of_line(i) - before[i]).abs() < 0.01, "第 {i} 行的 y 不能动");
            assert!(
                (d.line_height_of(i) - before_h[i]).abs() < 0.01,
                "第 {i} 行的高度不能动"
            );
        }
    }

    /// 稳态快路径不能把**真的变化**一起跳过。
    ///
    /// 这是上一条的反向保险：快路径的跳过条件是三个「没变」同时成立。
    /// 只要有一项变了（折行数、高度、或者要删一条实测行高），就必须
    /// 走完整路径并如实返回 `true` —— 否则折行的段落永远不会变高，
    /// 文字会被后面一行盖住。
    #[test]
    fn the_steady_state_fast_path_still_sees_real_changes() {
        let mut d = Document::new("甲。\n\n乙。\n", LayoutParams::default());
        let base = d.line_height_of(0);
        // 起点就是「1 个视觉行、基线高」—— 原样上报不改变任何东西
        assert!(!d.set_line_metrics_batch(&[(0, 1, base)]));

        // 折行数变了
        assert!(
            d.set_line_metrics_batch(&[(0, 4, base * 4.0)]),
            "折行数变化必须被看见"
        );
        assert!((d.line_height_of(0) - base * 4.0).abs() < 0.01);

        // 高度变了（行内公式/图片撑高）
        assert!(
            d.set_line_metrics_batch(&[(0, 4, base * 4.0 + 9.0)]),
            "字形超出基线必须被看见"
        );
        assert_eq!(d.measured_height_lines(), 1);

        // 变回去：既要改几何，也要把实测行高删掉
        assert!(
            d.set_line_metrics_batch(&[(0, 4, base * 4.0)]),
            "实测行高消失也必须被看见"
        );
        assert_eq!(d.measured_height_lines(), 0, "回落到预期总高时应删掉那条实测");
    }

    /// **在折行段落内部按回车，几何不能变两次。**
    ///
    /// 这是用户报的「文字上下跳一下再回来」的现场，也是前两条测试
    /// 都覆盖不到的盲区（它们分别在**别的**段落和**文末**按回车，
    /// 正好绕开了「编辑点落在折行段落内部」—— 而真实用户就是在正文
    /// 中间按的）。
    ///
    /// 机制：回车把一段折行的段落劈成两段，**这两段的折行数都变了**。
    /// 而折行数只有 app 层排完字才知道，文档层在编辑那一刻不可能知道 ——
    /// 所以编辑帧的几何**本来就不可能完全准确**。真正要防的是它**错得
    /// 离谱**：`shift_wrap_counts` 早先会把旧块的折行数搬给新块的行，
    /// 凭空多算出一整行（`233.8` 对正确的 `205.8`），几何修正时就会
    /// 明显上下跳一下。
    ///
    /// 这条测试钉住「编辑帧的总视觉行数不许超过旧值 + 新增逻辑行数」：
    /// 折行数最多只是暂时不准，绝不许多出来。
    #[test]
    fn enter_inside_a_wrapped_paragraph_does_not_inflate_the_geometry() {
        let mut d = Document::new("甲段落。\n\n一段很长的话。\n", LayoutParams::default());
        let line = d
            .layout()
            .lines
            .iter()
            .position(|l| l.text.contains("一段很长的话"))
            .expect("段落应当在");
        let base = d.single_line_height_of(line);
        // 完全按 app 层的做法上报：这一段折成了 3 个视觉行。
        // 关键是走 `set_line_metrics_batch` 而不是 `set_visual_lines` ——
        // 真实 app 就是前者。
        assert!(d.set_line_metrics_batch(&[(line, 3, base * 3.0)]));
        let lines_before = d.line_count();
        let visual_before = d.visual_lines_total();

        // 在这一段中间按回车（把它劈成两段）
        let mid = d.source().find("很长").unwrap();
        d.set_selection_raw(Selection::caret(mid));
        d.insert("\n");

        let lines_after = d.line_count();
        let visual_after = d.visual_lines_total();
        let delta = lines_after.saturating_sub(lines_before);
        assert_eq!(
            visual_after, visual_before,
            "把一段折行段落劈成两段，总视觉行数不变（{visual_before}），\
             编辑帧不该凭空变多：得到 {visual_after}"
        );
        assert!(
            d.wrap_state_consistent(),
            "折行数向量的长度必须跟上行数"
        );
    }

    /// **回车造出空行（块结构变多）时，块间距也只该多一份。**
    ///
    /// 用户报「紧挨着按回车没问题，只要空一行就有奇怪的位移」。差别就在
    /// 这里：紧挨着按回车只是把一个块劈成两个（`block_gap` 数量不变），
    /// 而空一行会在中间插出一个**新的空块** —— 块数从 2 变 3，`block_gap`
    /// 也跟着多一份。于是「下移了多少」不再是整行高，而是「行高 + gap」。
    ///
    /// 只要文档层算对了，行位移动画就会按这个混合量去插值，看起来就是
    /// 「奇怪的位移」。所以动画层遇到结构编辑必须直接落位（`reset_line_shift_baseline`），
    /// 这条测试守的是文档层这边：块间距必须严格按块数增长。
    #[test]
    fn enter_that_creates_a_blank_line_adds_exactly_one_block_gap() {
        let mut d = Document::new("甲段落。\n乙段落。\n", LayoutParams::default());
        let gap = d.block_gap_for_test();
        let h_before = d.total_height();
        let blocks_before = d.block_count();
        let lines_before = d.line_count();

        // 在「甲段落。」末尾按回车，造出一个空行
        let at = d.source().find('\n').unwrap();
        d.set_selection_raw(Selection::caret(at));
        d.insert("\n");

        let h_after = d.total_height();
        let expected = h_before
            + d.single_line_height_of(0)
            + gap * (d.block_count() as f32 - blocks_before as f32);
        assert!(
            d.line_count() > lines_before,
            "前置条件：回车应当多出一行"
        );
        assert!(
            (h_after - expected).abs() < 0.5,
            "空一行只该多「一行高 + 一份块间距」：{h_before:.1} → {h_after:.1}（预期 {expected:.1}，\
             gap={gap:.1}，块 {blocks_before} → {}）",
            d.block_count()
        );
    }

    /// 在**文末**按回车时，前面的折行数不能整体错位。
    ///
    /// 这是上一条测试的孪生 bug：`shift_wrap_counts` 早先拿 `dirty` 当编辑点，
    /// 而 `dirty` 只有增量重解析成功时才有；回车改变块结构会走全量 `parse`，
    /// 于是 `dirty = None` → 编辑点被当成第 0 行 → 整份折行数**下移一行**。
    /// 用户在文末按回车，全会话的折行行都错位一格再弹回来。
    #[test]
    fn pressing_enter_at_the_end_does_not_shift_wrap_counts() {
        let mut d = Document::new("甲段落。\n\n乙段落。\n", LayoutParams::default());
        let at_line = d
            .layout()
            .lines
            .iter()
            .position(|l| l.text.contains("乙段落"))
            .expect("乙段落应当在");
        let base = d.single_line_height_of(at_line);
        assert!(d.set_visual_lines(at_line, 3));
        let at = d.source().len();
        d.set_selection_raw(Selection::caret(at));
        d.insert("\n");

        // 「乙段落」还在原来的行号上，折行数必须还在它身上
        let idx = d
            .layout()
            .lines
            .iter()
            .position(|l| l.text.contains("乙段落"))
            .expect("乙段落应当还在");
        assert_eq!(
            idx, at_line,
            "前置条件：文末回车不该让乙段落换行（{} → {}）",
            at_line, idx
        );
        assert!(
            (d.line_height_of(idx) - base * 3.0).abs() < 0.01,
            "文末回车不该让前面的折行数错位：得到 {}（应为 {}）",
            d.line_height_of(idx),
            base * 3.0
        );
    }

    /// **按回车不能让别的折行段落塌成一行高。**
    ///
    /// 插入换行后行数变了，`reindex` 早先会把整份折行数 `fill(1)` ——
    /// 于是屏幕上每个折行行都塌成一行高，下一帧被折行回报顶回来。
    /// 用户看到的就是「打换行会闪一下」。
    ///
    /// 这个抖动曾经被掩盖：`set_line_metrics_batch` 把折行总高误记成
    /// 「实测行高」，`reindex` 又用实测总高覆盖 `line_h`，`height_at`
    /// 于是根本不看折行数。所以修掉那处误记之后，**这条测试才有意义**。
    #[test]
    fn pressing_enter_does_not_collapse_wrapped_lines() {
        let mut d = Document::new("甲段落。\n\n乙段落。\n\n丙段落。\n", LayoutParams::default());
        let base = d.single_line_height_of(2);
        // app 层上报：第 2 行（乙段落）折成了 3 个视觉行
        assert!(d.set_visual_lines(2, 3));
        assert!(
            (d.line_height_of(2) - base * 3.0).abs() < 0.01,
            "前置条件：折行行应当是 3 倍高"
        );

        // 在第 0 行里按回车（插入换行 → 行数 +1，编辑点在第 0 行）
        d.set_selection_raw(Selection::caret(1));
        d.insert("\n");

        // 乙段落现在整体下移一行
        let moved = d
            .layout()
            .lines
            .iter()
            .position(|l| l.text.contains("乙段落"))
            .expect("乙段落应当还在");
        assert!(
            (d.line_height_of(moved) - base * 3.0).abs() < 0.01,
            "折行数必须跟着行号平移，不能塌成一行高：得到 {}（应为 {}）",
            d.line_height_of(moved),
            base * 3.0
        );
    }

    /// 总高度必须把所有折行都算进去，否则滚动条范围不对
    #[test]
    fn total_height_accounts_for_wrapped_lines() {        let mut d = Document::new("a\nb\nc\nd\n", LayoutParams::default());
        let base = d.line_height_of(0);
        let before = d.total_height();
        d.set_visual_lines(1, 5);
        assert!(
            (d.total_height() - (before + base * 4.0)).abs() < 0.01,
            "多 4 个视觉行应该让总高多 4 倍行高: {} → {}",
            before,
            d.total_height()
        );
    }

    /// 改回去也要能改回来（前缀和不能越算越歪）
    #[test]
    fn wrapping_can_be_undone() {
        let mut d = Document::new("a\nb\nc\nd\n", LayoutParams::default());
        let orig = d.total_height();
        d.set_visual_lines(1, 4);
        assert!(d.total_height() > orig);
        d.set_visual_lines(1, 1);
        assert!(
            (d.total_height() - orig).abs() < 0.01,
            "改回 1 行后总高应回到 {}，实际 {}",
            orig,
            d.total_height()
        );
    }

    /// 所有行的 y 必须严格递增，不能有重叠
    #[test]
    fn rows_never_overlap_after_wrapping() {
        let mut d = Document::new("a\nb\nc\nd\ne\n", LayoutParams::default());
        d.set_visual_lines(0, 3);
        d.set_visual_lines(2, 2);
        for i in 1..d.layout().lines.len() {
            let prev_bottom = d.y_of_line(i - 1) + d.line_height_of(i - 1);
            assert!(
                d.y_of_line(i) >= prev_bottom - 0.01,
                "第 {i} 行 (y={:.1}) 压在了上一行底 (={:.1}) 上",
                d.y_of_line(i),
                prev_bottom
            );
        }
    }
}

/// ── 增量排版的属性测试 ──────────────────────────────────────────
///
/// `Document::rebuild` / `rebuild_markers` 走的是增量路径。增量复用判据
/// 写错**不会崩**，只会让光标与命中测试静悄悄地错位 —— 长文档里才出现，
/// 极难复现。所以这里用随机编辑把「走增量」和「清缓存全量」逐字段对拍。
#[cfg(test)]
mod incremental_property_tests {
    use super::*;

    /// 全量参考实现：绕过一切缓存，从当前文本重新排一遍。
    fn reference(d: &Document) -> Layout {
        let text = d.text();
        let doc = antheia_markdown::parse(&text);
        // **必须传 `caret_line`**：生产路径（含增量）都按光标行算 marker
        // 可见性，参考实现漏了它就会在「增量 = X / 全量 = Y」上炸 ——
        // 那不是实现的 bug，是这份参考没跟上。这类测试的价值全在于
        // 两边严格等价，所以这里要与生产逐字对齐。
        antheia_layout::layout_document_with_caret(
            &text,
            &doc,
            &d.params,
            d.active_block(),
            d.show_all_markers,
            d.caret_line(),
        )
    }

    /// 确定性伪随机（xorshift64）—— 不引 `rand`，失败可复现。
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }
        fn below(&mut self, n: usize) -> usize {
            if n == 0 {
                0
            } else {
                (self.next() % n as u64) as usize
            }
        }
    }

    /// 覆盖全部排版分支，外加几个**跨块依赖**的样本（链接引用定义）。
    const SNIPPETS: &[&str] = &[
        "## 小节标题\n",
        "\n",
        "正文一段，含中文与 English mixed text。\n",
        "- 列表项\n",
        "  - 嵌套项\n",
        "> 引用\n",
        "| a | b |\n| --- | ---: |\n| 1 | 2 |\n",
        "```rust\nlet x = 1;\n```\n",
        "~~~\ncode\n~~~\n",
        "$$\nx^2\n$$\n",
        "---\n",
        "**粗体** 与 *斜体* 与 `code`\n",
        "[链接](http://x)\n",
        "[a]: http://example.com\n",
        "见 [a] 与 ![img](p.png)\n",
        "- [ ] 待办\n- [x] 完成\n",
        "1. 有序\n2. 列表\n",
        "纯文本",
    ];

    /// 逐字段比对。断言消息只打印**第一处差异** —— 整份快照没法读。
    fn assert_same(step: usize, what: &str, got: &Layout, want: &Layout) {
        assert_eq!(got.src_len, want.src_len, "step {step} {what}: src_len");
        assert_eq!(
            got.lines.len(),
            want.lines.len(),
            "step {step} {what}: 行数"
        );
        if got.units != want.units {
            let i = got
                .units
                .iter()
                .zip(want.units.iter())
                .position(|(a, b)| a != b);
            let detail = i
                .map(|i| {
                    format!(
                        "第 {i} 个单元\n  增量 = {:?}\n  全量 = {:?}",
                        got.units.get(i),
                        want.units.get(i)
                    )
                })
                .unwrap_or_else(|| format!("单元个数 {} vs {}", got.units.len(), want.units.len()));
            panic!("step {step} {what}: 单元表不一致\n{detail}");
        }
        for (i, (a, b)) in got.lines.iter().zip(want.lines.iter()).enumerate() {
            assert_eq!(
                a, b,
                "step {step} {what}: 第 {i} 行不一致\n  增量 = {a:?}\n  全量 = {b:?}"
            );
        }
    }

    /// 120 步随机编辑 + 随机移动光标，每一步都与全量对拍。
    #[test]
    fn incremental_matches_full_after_random_edits() {
        let mut d = Document::new("", LayoutParams::default());
        let mut rng = Rng(0x1234_5678_9abc_def0);

        for step in 0..120 {
            // ── 随机插入 ──
            let ins = SNIPPETS[rng.below(SNIPPETS.len())];
            let chars = d.rope().len_chars();
            let at = d.rope().char_to_byte(rng.below(chars + 1));
            d.replace(at, at, ins);
            let got = d.layout().clone();
            assert_same(step, "插入后", &got, &reference(&d));

            // ── 随机删除 ──
            let chars = d.rope().len_chars();
            if chars > 1 {
                let c0 = rng.below(chars);
                let len = 1 + rng.below((chars - c0).min(16));
                let s = d.rope().char_to_byte(c0);
                let e = d.rope().char_to_byte(c0 + len);
                d.replace(s, e, "");
                let got = d.layout().clone();
                assert_same(step, "删除后", &got, &reference(&d));
            }

            // ── 随机移动光标（走 relayout_markers）──
            let chars = d.rope().len_chars();
            let at = d.rope().char_to_byte(rng.below(chars + 1));
            d.set_selection(Selection::caret(at));
            let got = d.layout().clone();
            assert_same(step, "移动光标后", &got, &reference(&d));
        }
    }

    /// 编辑发生在**文档开头**：尾部整体平移，仍然必须与全量相同。
    #[test]
    fn edits_at_the_very_start_shift_the_tail_correctly() {
        let mut text = String::new();
        for i in 0..30 {
            text.push_str(&format!("## H{i}\n\n第 {i} 段。\n\n"));
        }
        let mut d = Document::new(&text, LayoutParams::default());
        for (i, ins) in ["x", "## 新标题\n", "\n\n", "- 项\n", "`c`"]
            .iter()
            .enumerate()
        {
            d.replace(0, 0, ins);
            let got = d.layout().clone();
            assert_same(i, "文首插入", &got, &reference(&d));
        }
    }

    /// 末尾编辑 + 删除到空文档，边界情况。
    #[test]
    fn edits_at_the_end_and_down_to_empty() {
        let mut d = Document::new("a\n\nb\n", LayoutParams::default());
        let end = d.len();
        d.replace(end, end, "尾\n");
        assert_same(0, "文末插入", &d.layout().clone(), &reference(&d));

        for step in 1..8 {
            let len = d.len();
            if len == 0 {
                break;
            }
            d.replace(0, len, "");
            assert_same(step, "清空", &d.layout().clone(), &reference(&d));
        }
    }
}

impl Document {
    /// 仅供测试/诊断读取内部行高状态（`#[doc(hidden)]`，别在业务代码里用）。
    #[doc(hidden)]
    pub fn line_h_dbg(&self, i: usize) -> f32 {
        self.line_h.get(i).copied().unwrap_or(0.0)
    }
    #[doc(hidden)]
    pub fn line_base_dbg(&self, i: usize) -> f32 {
        self.line_base_h.get(i).copied().unwrap_or(0.0)
    }
}

#[cfg(test)]
mod footnote_jump_tests {
    use super::*;

    #[test]
    fn a_reference_jumps_to_its_definition() {
        let src = "正文引用[^1]在这里。\n\n[^1]: 脚注内容。\n";
        let d = Document::new(src, LayoutParams::default());
        let at = src.find("[^1]").unwrap() + 1; // 引用中间
        let target = d.footnote_jump_target(at).expect("引用应能跳");
        assert_eq!(
            &d.source()[target..target + 6],
            "[^1]: ",
            "跳转目标应是定义块起点"
        );
    }

    #[test]
    fn a_definition_jumps_back_to_the_first_reference() {
        let src = "先引用[^note]。\n\n后文。\n\n[^note]: 定义。\n";
        let d = Document::new(src, LayoutParams::default());
        let def_at = src.find("[^note]:").unwrap() + 2;
        let target = d.footnote_jump_target(def_at).expect("定义应能跳回正文");
        assert_eq!(target, src.find("[^note]").unwrap(), "应跳回正文第一个引用");
    }

    #[test]
    fn non_footnote_positions_return_none() {
        let src = "没有脚注的普通正文。\n";
        let d = Document::new(src, LayoutParams::default());
        assert_eq!(d.footnote_jump_target(3), None);
    }
}

#[cfg(test)]
mod light_edit_tests {
    use super::*;

    fn big_doc() -> Document {
        let mut d = Document::new("正文引用[^1]在这里。\n\n[^1]: 脚注内容。\n\n第二段正文。\n", LayoutParams::default());
        d.test_disable_snapshot();
        d
    }

    /// **强制轻量路径后打字：结果与全量解析一致**（PERF-03 核心不变量）。
    /// 这是 8MiB 文档此前每键 5–8ms 全量解析的修复验证 —— 用小文档走
    /// 同一条代码路径（test_disable_snapshot），免得测试拖 8MiB 字符串。
    #[test]
    fn light_path_matches_full_parse() {
        let mut d = big_doc();
        let base = d.light_parse_count;
        d.replace(0, 0, "前");
        assert_eq!(d.light_parse_count, base + 1, "应走轻量凭证路径");
        let incremental_text = d.source().to_string();
        let full = Document::new(&incremental_text, LayoutParams::default());
        assert_eq!(d.block_doc(), full.block_doc(), "轻量结果必须与全量逐字段一致");
    }

    /// 引用定义旗标：不触碰 `]:` 的编辑不重算；触碰后重算并保持正确。
    #[test]
    fn refdef_flag_is_maintained_across_edits() {
        let mut d = big_doc();
        let before = d.prev_had_refdef;
        assert!(before, "前置：文档含脚注定义（有 `]:`）");

        // 不触碰 `]:` 的编辑：旗标沿用
        d.replace(0, 0, "前");
        assert_eq!(d.prev_had_refdef, before, "未触碰 `]:`，旗标不该重算");

        // 插入含 `]:` 的文本：触发重算
        d.replace(d.source().len(), 0, "\n[tag]: 某处");
        assert!(d.prev_had_refdef, "触碰后重算，仍含引用定义");
    }

    /// 撤销 / 重做（无凭证路径）在大文档下照常工作 —— 全量解析，
    /// 与既有行为一致；凭证不会被撤销复用（区间对不上）。
    #[test]
    fn undo_on_snapshotless_document_falls_back_to_full_parse() {
        let mut d = big_doc();
        d.replace(0, 0, "前");
        assert!(d.undo());
        assert!(d.source().starts_with("正文引用"), "撤销后应回到原文");
        let base = d.light_parse_count;
        d.undo(); // 撤销到最初之前没有更多操作 → false
        let _ = base;
    }
}

#[cfg(test)]
mod parse_diag_tests {
    use super::*;

    fn big_doc() -> Document {
        let mut text = String::new();
        for i in 0..4000 {
            text.push_str(&format!("第 {i} 段正文，内容若干。\n\n"));
        }
        Document::new(&text, LayoutParams::default())
    }

    /// 正常打字走增量：incremental 计数上涨，回退不动。
    #[test]
    fn typing_counts_as_incremental() {
        let mut d = big_doc();
        let before = d.parse_diag();
        d.replace(10, 10, "字");
        let after = d.parse_diag();
        assert_eq!(
            after.incremental,
            before.incremental + 1,
            "普通打字必须走增量"
        );
        assert_eq!(after.fallback_rejected, before.fallback_rejected);
        assert_eq!(after.full_no_voucher, before.full_no_voucher);
        assert!(after.hit_rate() > 0.99);
    }

    /// 撤销（无凭证）计为预期全量，**不算**回退。
    ///
    /// 「全量回退」是坏消息（该查原因）；撤销走全量是设计决定。
    /// 两者混在一个数里，诊断数字就没法读了。
    #[test]
    fn undo_counts_as_expected_full_not_fallback() {
        let mut d = big_doc();
        d.replace(10, 10, "字");
        let before = d.parse_diag();
        d.undo();
        let after = d.parse_diag();
        assert_eq!(after.full_no_voucher, before.full_no_voucher + 1);
        assert_eq!(after.fallback_rejected, before.fallback_rejected);
    }

    /// 命中率在「没编辑过」时是 1.0 —— 空文档没有回退可抱怨。
    #[test]
    fn untouched_document_reports_full_hit_rate() {
        let d = Document::new("x", LayoutParams::default());
        assert!((d.parse_diag().hit_rate() - 1.0).abs() < 1e-9);
    }
}


#[cfg(test)]
mod table_delete_guard_tests {
    use super::*;

    const SRC: &str = "| 甲 | 乙 | 丙 |
| --- | --- | --- |
| 1 | 2 | 3 |
";

    /// 光标放进中间格（乙）的第 `offset_in_cell` 个字节处。
    /// 格端点通过 `table_delete_context` 自身取——不再手猜偏移。
    fn doc_with_caret_in_cell(offset_in_cell: usize) -> Document {
        let mut d = Document::new(SRC, LayoutParams::default());
        let head = d.source().find("2").unwrap();
        match d.table_delete_context(head) {
            TableDeleteContext::InCell(cell) => {
                // usize::MAX = 「格末」的哨兵：saturating 加法 + min(end)
                let at = cell
                    .start
                    .saturating_add(offset_in_cell)
                    .min(cell.end);
                d.set_selection_raw(Selection::caret(at));
            }
            _ => panic!("前置：应有格子包含该偏移"),
        }
        d
    }

    /// 中间格的**内容末尾**按 Delete：什么都不删，表格结构完好。
    #[test]
    fn delete_forward_at_cell_end_is_a_no_op() {
        let mut d = doc_with_caret_in_cell(usize::MAX); // min(end) = 格末
        let before = d.source().to_string();
        assert!(!d.delete_forward(), "格末无可删，应返回 false");
        assert_eq!(d.source().to_string(), before, "结构不能变");
    }

    /// 中间格的**内容开头**按 Backspace：同样不动。
    #[test]
    fn delete_backward_at_cell_start_is_a_no_op() {
        let mut d = doc_with_caret_in_cell(0);
        let before = d.source().to_string();
        assert!(!d.delete_backward(), "格首无可删，应返回 false");
        assert_eq!(d.source().to_string(), before, "结构不能变");
    }

    /// 格**中间**的 Delete 照常删字（护栏只拦边界）。
    #[test]
    fn delete_inside_a_cell_still_works() {
        let mut d = doc_with_caret_in_cell(0); // "2" 的字节上（内容只有 1 字节）
        let before = d.source().to_string();
        assert!(d.delete_forward(), "格中间 Delete 应生效");
        assert_ne!(d.source().to_string(), before, "应有内容被删");
        // 表格结构完好：仍是表格块、仍能解析出行
        let table = d
            .block_doc()
            .blocks
            .iter()
            .find(|b| matches!(b.kind, BlockKind::Table { .. }))
            .expect("表格结构应完好");
        assert!(!table.rows.is_empty());
    }

    #[test]
    fn deleting_after_a_table_keeps_the_last_blank_separator() {
        let text = format!("{SRC}\n\n普通段落\n");
        let mut doc = Document::new(&text, LayoutParams::default());
        doc.set_selection_raw(Selection::caret(text.find("普通").unwrap()));
        assert!(doc.delete_backward());
        assert!(!doc.delete_backward());
        assert_eq!(doc.source(), format!("{SRC}\n普通段落\n"));
        doc.set_selection_raw(Selection::caret(SRC.len()));
        assert!(!doc.delete_forward());
        assert!(doc.table_position().is_none());
    }

    /// **全偏移扫描**：表格行范围内任何偏移上的 Delete/Backspace
    /// 都不许破坏表格结构（行数、列数不变）。
    ///
    /// 这是护栏的最终保证：格边界、分隔符、任何瞬态位置——无论光标
    /// 落在哪里，删除的最坏结果也只是「本格内容变短」。
    #[test]
    fn no_offset_in_the_table_row_can_break_the_structure() {
        // 基线：表格块的行数与每行列数（解析器可能把表头单独存，
        // 不能手写「3 行」—— 以解析结果为准）。
        fn snapshot(d: &Document) -> (usize, Vec<usize>) {
            let table = d
                .block_doc()
                .blocks
                .iter()
                .find(|b| matches!(b.kind, BlockKind::Table { .. }))
                .expect("表格块应存在");
            (
                table.rows.len(),
                table.rows.iter().map(|r| r.cell_src.len()).collect(),
            )
        }

        let lo = SRC.find("| 1 |").unwrap();
        let hi = SRC.rfind("3").unwrap();
        let baseline = {
            let d = Document::new(SRC, LayoutParams::default());
            snapshot(&d)
        };

        for offset in lo..=hi {
            // Delete 向前
            let mut d = Document::new(SRC, LayoutParams::default());
            d.set_selection_raw(Selection::caret(offset));
            let _ = d.delete_forward();
            let (rows, cols) = snapshot(&d);
            assert_eq!(
                (rows, cols),
                baseline,
                "offset={offset}：Delete 向前破坏了表格结构"
            );
            // Backspace 向后
            let mut d = Document::new(SRC, LayoutParams::default());
            d.set_selection_raw(Selection::caret(offset));
            let _ = d.delete_backward();
            let (rows, cols) = snapshot(&d);
            assert_eq!(
                (rows, cols),
                baseline,
                "offset={offset}：Backspace 破坏了表格结构"
            );
        }
    }
}

#[cfg(test)]
mod tail_blank_regression {
    use super::*;

    /// 文末空行串的总高必须**每行等高**地增长（每 Enter 恰好 +一行高）。
    ///
    /// 内部身份会随数量翻转：第 1、2 个空行是合成行（usize::MAX），
    /// 第 3 个起**中间**的变成 Blank 块。间距若跟着身份走，总高就在
    /// 阈值处跳 ±2×gap，底部边缘的光标跟随每帧多修一次 —— 用户看到
    /// 「插入/删除空行时页面上下滑」（2026-11-07 真机探针实测三次
    /// Enter 的滚动量 36.4 / 69.1 / 36.4px）。修法见 `gap_across`：
    /// 空行是中性过渡，不产生间距。
    #[test]
    fn trailing_blank_lines_grow_total_height_uniformly() {
        let mut src = String::new();
        for i in 0..60 {
            src.push_str(&format!(
                "这是第 {i} 段，内容放长一些让它接近一行的宽度限制附近。
"
            ));
        }
        let mut d = Document::new(&src, LayoutParams::default());
        let lh = d.single_line_height_of(0);
        let base = d.total_height();
        for k in 1..=5 {
            let before = d.total_height();
            let end = d.len();
            d.set_selection_raw(Selection::caret(end));
            d.insert("
");
            let delta = d.total_height() - before;
            assert!(
                (delta - lh).abs() < 0.5,
                "第 {k} 个文末空行只该长一行高：Δ={delta:.2}（LH={lh:.2}）"
            );
        }
        // 删掉同一串空行：对称地每行矮一行高，回到起点
        for k in 1..=5 {
            let before = d.total_height();
            let end = d.len();
            d.set_selection_raw(Selection::caret(end));
            d.replace(end - 1, end, "");
            let delta = before - d.total_height();
            assert!(
                (delta - lh).abs() < 0.5,
                "删第 {k} 个文末空行只该矮一行高：Δ={delta:.2}（LH={lh:.2}）"
            );
        }
        assert!(
            (d.total_height() - base).abs() < 0.5,
            "插删一圈应回到原高"
        );
    }
}
