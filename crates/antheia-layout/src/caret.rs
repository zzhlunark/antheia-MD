//! 光标行与 marker 显示模式：`MarkerMode`、`CaretLine`，以及按源码偏移找行。

use super::*;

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
    pub(crate) fn show(self) -> bool {
        !matches!(self, MarkerMode::Hidden)
    }
}

// ═══════════════════════════════════════════════════════════════
//  坐标映射 —— 本 crate 最关键、也最容易写错的部分
// ═══════════════════════════════════════════════════════════════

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
    pub(crate) fn is_line(&self, line: &Range<usize>) -> bool {
        line.start == self.start
    }
}

/// 光标压在这一行的第几个「行内片段」上。
///
/// 用来做 [`unit_id`] 的光标分量（见那里的说明）。**必须是纯函数**：
/// 全量与增量两条路都调它，算得不一样就会产生 id 分歧 —— 症状是
/// 复用出来的 id 与真实 id 不符，marker 可见性静默不更新。
///
/// 切法：与 [`Builder::push_span`] 的露标记判据**逐字节同源** —— 每个
/// 行内片段（含链接、脚注等）按它两侧真实的标记长度扩出判据区间，光标
/// 落在哪些片段的区间里，就把这些片段的序号揉成一个值；一个都不在就算 `0`。
///
/// 早先只看粗/斜/删/码/公式、左侧扩 2 字节、右侧不扩：光标贴在 `**粗**`
/// 右侧、或停在链接里时标记露了 id 却不变，增量排版按 id 复用了旧行，
/// 标记停在原处（随机编辑回归测出来的）。
pub(crate) fn inline_segment_index(src: &str, inlines: &[antheia_markdown::InlineSpan], caret: usize) -> u32 {
    let mut h = 0u32;
    for (i, sp) in inlines.iter().enumerate() {
        let l = left_marker_len(src, sp.src.start, sp.style).unwrap_or(0);
        let r = right_marker_len(src, sp.src.end, sp.style).unwrap_or(0);
        if l + r > 0 && sp.src.start - l <= caret && caret <= sp.src.end + r {
            h = h.wrapping_mul(31).wrapping_add(i as u32 + 1);
        }
    }
    h
}

/// 一个单元的 marker 可见性。
///
/// `owner` 是单元归属的顶层块下标；不属于任何块时传 `usize::MAX`。
///
/// **抽成函数是因为它有两处调用**：全量的 [`UnitPlan::build`] 与增量的
/// [`try_patch_dirty_block`]。两处算得不一样，快路径就会产生与全量不同的
/// `mode` —— 而 `mode` 进了 `BlockId`，于是**复用出来的 id 与真实 id 不符**，
/// 症状是 marker 可见性莫名其妙地不更新（而不是崩，最难查的那一类）。
pub(crate) fn unit_mode(owner: usize, active_block: Option<usize>, show_all_markers: bool) -> MarkerMode {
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
/// 所以：**只要这一行是光标行，就露标记**。按行判据压过按块判据。
///
/// ⚠️ 三条路径必须用这**同一个**函数，否则全量构建与增量重排会给出
/// 不同的可见性——症状是「光标移过去标记怎么不跟着变」，极难查：
/// - [`UnitPlan::line_mode`]（全量构建）
/// - `plan_into` / `plan_slice` 走上面那个
/// - [`relayout_active_blocks`] 的光标移动路径
pub(crate) fn caret_line_mode() -> MarkerMode {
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

    /// 起点为 `line_start` 的那条物理行归哪个顶层块（以排版单元为准）。
    ///
    /// 不能用 `Doc::block_at(行首)`：行首有缩进时缩进被补成一个 `Blank`
    /// 块，`block_at` 落到它或前一块上，真正认领这一行的块要靠单元表。
    pub fn owner_of_line(&self, line_start: usize) -> Option<usize> {
        let li = self.lines.partition_point(|l| l.src.start < line_start);
        let k = self.units.partition_point(|u| u.line_start + u.line_count <= li);
        self.units.get(k).map(|u| u.owner).filter(|o| *o != usize::MAX)
    }
}
