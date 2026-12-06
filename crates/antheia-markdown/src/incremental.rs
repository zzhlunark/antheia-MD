//! 增量解析：`Edit` / `DirtyBlock`、块区间平移与只重解析脏块的 `parse_incremental`。

use super::*;

/// 一次替换：旧文本的 `[start, old_end)` 换成了新文本的 `[start, new_end)`。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Edit {
    pub start: usize,
    pub old_end: usize,
    pub new_end: usize,
}

impl Edit {
    /// 这次编辑让编辑点之后的字节整体平移了多少。
    pub fn delta(&self) -> i64 {
        self.new_end as i64 - self.old_end as i64
    }
}

/// 增量重解析给出的「脏块」提示：**只有第 `index` 个顶层块的内容变了**。
///
/// 这不仅仅是个下标。带着 `start..new_end`（这次编辑在新文本里的区间），
/// 排版层才能**校验**「这个下标确实就是被改的那一块」，而不是盲信一个数字
/// —— 传错了不是变慢，是**静默沿用旧内容**，那是最难查的一类故障。
///
/// 它同时说明了另外两件事，两件都由 `parse_incremental` 的判据保证：
/// 下标小于 `index` 的块逐字节未变，大于的只是整体平移、内容未变。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DirtyBlock {
    pub index: usize,
    /// 编辑区间在新文本里的起点
    pub start: usize,
    /// 编辑区间在新文本里的终点
    pub new_end: usize,
    /// 这次编辑**没有增删换行**，所以全文的物理行数与上一份完全相同。
    /// 由 [`parse_incremental`] 的判据 1 保证（`old` 与 `new` 都不含 `\n`）。
    ///
    /// 排版层原本要为此**数一遍全文的 `\n`**（741KB 文档每次按键一次，
    /// 见 `try_patch_dirty_block`），现在可以直接跳过那一笔 O(全文)。
    ///
    /// 字段私有 + 只有 [`parse_incremental`] 能构造它 —— 「凭证」这个词
    /// 才是真的：没有任何一条外部路径能塞一个未经验证的 `true` 进来。
    no_newline_delta: bool,
}

impl DirtyBlock {
    /// 这次编辑是否**证明了**全文行数不变（判据 1）。
    ///
    /// 为真时排版层可以跳过「数一遍全文 `\n`」的校验。
    pub fn no_newline_delta(&self) -> bool {
        self.no_newline_delta
    }

    /// **只给测试用**：伪造一个提示，用来验证排版层的绊线确实拦得住
    /// 「指错块」的提示。生产路径只有 [`parse_incremental`] 能构造本类型。
    #[doc(hidden)]
    pub fn forge(index: usize, start: usize, new_end: usize, no_newline_delta: bool) -> Self {
        Self {
            index,
            start,
            new_end,
            no_newline_delta,
        }
    }
}

/// 把 `r` 整体平移 `delta`。
pub(crate) fn shift_range(r: &mut Range<usize>, delta: i64) {
    if delta == 0 {
        return;
    }
    r.start = (r.start as i64 + delta).max(0) as usize;
    r.end = (r.end as i64 + delta).max(0) as usize;
}

/// 把一个块（含全部嵌套区间）整体平移 `delta`。
pub(crate) fn shift_block(b: &mut Block, delta: i64) {
    if delta == 0 {
        return;
    }
    shift_range(&mut b.src, delta);
    for s in &mut b.inlines {
        shift_range(&mut s.src, delta);
    }
    for c in &mut b.children {
        shift_block(c, delta);
    }
    for row in &mut b.rows {
        for r in &mut row.cell_src {
            shift_range(r, delta);
        }
        for cell in &mut row.cells {
            for s in cell {
                shift_range(&mut s.src, delta);
            }
        }
    }
}

/// 增量重解析：只重解析被改动的那**一个**顶层块，其余块整体平移。
///
/// 返回 `None` 表示「这次改动可能有全局影响，请走全量 [`parse`]」。
///
/// ## 凭什么可以只重解析一个块
///
/// 顶层块在多数情况下是**自足**的：把它的源码单独喂给 pulldown-cmark，
/// 结果与放在整篇文档里一致。会破坏自足性的只有这几种**跨块**机制：
///
/// | 机制 | 为什么危险 |
/// |---|---|
/// | 链接引用定义 `[a]: url` | 文档别处有没有它，决定 `[a]` 是链接还是文字 |
/// | 未闭合的围栏 | 会把后面所有行都吞进去 |
/// | HTML 块 | 同样可以跨行吞并 |
/// | 列表 / 引用的松紧与懒续行 | 容器块的边界由**相邻行**共同决定 |
///
/// 所以这里不猜，而是**先证明自足再重解析**：
///
/// 1. 这次编辑不增删换行（`old` 与 `new` 都不含 `\n`）；
/// 2. 文档里没有引用定义（扫 `]:`，它同时覆盖脚注定义 `[^1]:`）；
/// 3. 没有任何未闭合围栏 / HTML 块；
/// 4. 被改的块是**段落 / 标题 / 空行** —— 这三类不含子容器，
///    也不会被上面任何一条影响；
/// 5. 这次编辑**严格落在块的内部**（不贴边）。贴着块的末尾改，可能把
///    后面那个块吞掉 —— 实测反例：`"]\n> "` 里在位置 2 插一个 `` ` ``，
///    反引号会跨过换行把后面的引用块并进同一个段落；
/// 6. **自检**：把新文本里的这一段重新解析，必须还是「一个块、同一个类型」。
///    类型变了（敲个 `#` 变成标题、在空行上敲字把两段并成一段……）
///    就说明块的边界真的动了，此时返回 `None` 退化成全量。
///
/// 任何一条不满足就返回 `None`。**宁可多排一次，不能排错。**
///
/// `prev` 按值传入：未改动的块是**移动**过去的，不克隆。
/// 克隆一份 `Block` 要连它的 `inlines` / `children` / `rows` 一起深拷贝，
/// 两万个块就是几毫秒 —— 那样省下来的解析时间会被组装吃光。
///
/// ## 返回值里的那个下标
///
/// 成功时一并返回一个 [`DirtyBlock`]：**被重新解析的那个顶层块下标**
/// 以及这次编辑的区间。这不是顺手捎带的调试信息，而是排版层最需要的
/// 一条线索：它意味着
///
/// - 下标小于它的块**逐字节未变**；
/// - 下标大于它的块只是整体平移，**内容未变**。
///
/// 于是排版层不必再自己哈希全文去猜「哪些单元变了」—— 每次按键里
/// 那笔最大的开销（哈希 700KB 的单元文本 + 结构指纹）可以直接省掉。
/// 这份信息**只在这里**能可靠拿到：别处要重新证明它就得再解析一遍。
/// 旧文档里增量重解析真正需要的**两条**信息（PERF-03）：
///
/// 1. 被编辑区间的**旧字节**（`edit.start..edit.old_end` 的原文）；
/// 2. 旧文档是否包含引用定义（`]:`，同时覆盖脚注 `[^1]:`）。
///
/// 早先这个位置传的是**整份旧文本** —— 只为读这两条，大文档每次
/// 按键都要在内存里同时挂两份近似全文。超过快照上限的文档拿不出
/// 旧全文，干脆整键退回全量解析（8MiB 文档每键 5–8ms）。拆成轻量
/// 凭证后，生产路径只需保存这一小段旧字节 + 一个布尔。
pub struct IncrementalPrev<'a> {
    /// 被替换区间的旧内容。必须与 `edit` 对应；越界（拿不到）时
    /// `parse_incremental` 返回 `None` 退回全量 —— 与旧契约一致。
    pub old_edit_text: &'a str,
    /// 旧文档是否包含引用定义。
    pub prev_had_refdef: bool,
}

impl Edit {
    /// 从「旧全文」提取增量上下文 —— 测试与示例的便捷路径。
    /// 生产路径（`Document::replace`）用轻量凭证，不为增量复制全文。
    pub fn prev_from<'a>(&self, prev_src: &'a str) -> IncrementalPrev<'a> {
        IncrementalPrev {
            old_edit_text: prev_src.get(self.start..self.old_end).unwrap_or(""),
            prev_had_refdef: prev_src.contains("]:"),
        }
    }
}

pub fn parse_incremental(
    src: &str,
    prev: Doc,
    edit: &Edit,
    prev_edit: &IncrementalPrev,
) -> Option<(Doc, DirtyBlock)> {
    let old = prev_edit.old_edit_text;
    let new = src.get(edit.start..edit.new_end)?;

    // 1. 不增删换行 —— 增删换行可能拆块 / 并块
    if old.contains('\n') || new.contains('\n') {
        return None;
    }

    // 2. 引用定义（含脚注）会改变别处 `[a]` 的解析结果。
    //    它在块表里看不见（pulldown-cmark 不产出事件），只能扫文本。
    //    `str::contains` 是 SIMD 的，扫 700KB 约几十微秒。
    if prev_edit.prev_had_refdef || src.contains("]:") {
        return None;
    }

    // 3. 未闭合围栏 / HTML 块会吞掉后面的行
    for b in &prev.blocks {
        match b.kind {
            BlockKind::CodeBlock { closed: false, .. } | BlockKind::Html => return None,
            _ => {}
        }
    }

    // 4. 找到唯一一个包含这次编辑的顶层块
    let i = prev
        .blocks
        .iter()
        .position(|b| b.src.start <= edit.start && edit.old_end <= b.src.end)?;
    let b = &prev.blocks[i];
    if !matches!(
        b.kind,
        BlockKind::Paragraph | BlockKind::Heading { .. } | BlockKind::Blank
    ) {
        return None;
    }

    // 与相邻块之间没有空行时，表格能跨过块边界：
    // - 紧贴在表格后面的段落：pulldown-cmark 不把只有 `|` 的行当表格行，
    //   这一行就成了表格后面的段落；补上内容（`|**粗**`）后它并进上面的表格；
    // - 段落末行改到与下一块（如 `- | --- |` 列表项）列数相符，两行合成表格。
    // 单独重解析这一段仍是段落，自检看不出来。
    let glued_before = i > 0 && prev.blocks[i - 1].src.end == b.src.start;
    let glued_after = prev.blocks.get(i + 1).is_some_and(|n| n.src.start == b.src.end);
    if glued_before && matches!(prev.blocks[i - 1].kind, BlockKind::Table { .. }) {
        return None;
    }

    // 5. 重解析这一段（新坐标），并自检
    let delta = edit.delta();
    let new_start = b.src.start;
    let new_end = (b.src.end as i64 + delta) as usize;
    // 编辑必须**严格在块内部**：贴边就可能改变块的边界
    if edit.start <= b.src.start || edit.old_end >= b.src.end {
        return None;
    }
    // 6. 自检：把这一块的新源码**单独**喂给解析器，必须还是「一个块、
    //    同一个类型」。
    //
    // ── 为什么不再单独查「惰性字符」 ──────────────────────
    //
    // 早先这里还有一条判据：新旧文本只含「惰性字符」（字母/数字/空格
    // 加 `.` `,` `、` `。` `，`），反引号 `*` `_` `$` `[` `\` `<` 等
    // 一律不做增量。理由是「它们能开启跨行的行内构造」。
    //
    // **这个理由不成立。** `inert_diff` 差分实测
    //（`examples/inert_diff.rs`，10 种上下文 × 55 个字符，逐个与全量
    // 解析结果逐字段对拍）：`**` 在段中补全、`` ` `` 落在已有未闭合
    // 反引号之后、`$` 落进未闭合公式段 —— 这些情况下**这条判据全放行**，
    // 增量结果与全量完全一致。被它挡在门外的反而是 `！？；：、“”（）`
    // 这批在 CommonMark 里毫无行内语义的中文标点，后果是用户每敲一个
    // 冒号就走全量重解析（12000 行实测 **5.5ms** vs 增量 0.38ms）。
    //
    // 真正保证正确的是**下面这个自检**，与字符白名单无关：
    // 它把新块源码重新解析，并要求「还是一个块、类型没变」。
    // 行内构造跨行吞并（未闭合反引号吃掉后面的块）必然改变块的数量或
    // 类型，自检一抓一个准；而敲个 `：` 这种不改变任何结构的编辑，
    // 本来就没有理由被拒。
    //
    // 判据 5（严格在块内部）也在同一个方向上兜底：贴着块末尾改才可能
    // 改变块的边界，那种情况已经被它挡掉了。
    //
    // ⚠️ 这不是「黑名单放宽」，而是**删掉字符判据、只留结构自检**。
    // 想改回白名单，或想往任何方向调整这条边界，先跑
    // `cargo run -p antheia-markdown --example inert_diff`：
    // 它会把每个候选字符与全量解析逐字段对比，不一致的才该被拒。
    // 靠猜某个字符「看起来会跨行」是不行的 —— `` ` `` 全都通过了。
    let snippet = src.get(new_start..new_end)?;
    if (glued_before || glued_after) && (snippet.contains('|') || old.contains('|')) {
        return None;
    }
    let mut sub = parse(snippet);
    if sub.blocks.len() != 1 || sub.blocks[0].kind != b.kind {
        return None;
    }

    // 6. 组装：前面的块原样、这一块换成新解析的、后面的整体平移
    //
    // **原地改，不重建 `Vec`。** 原来的写法是新建一个 `Vec` 再把两万个块
    // 一个个 `push` 过去，20000 行文档上那是 2MB 的搬动（约 0.2ms）——
    // 而这里真正要动的只有第 i 块和它后面的偏移。
    let mut nb = sub.blocks.pop()?;
    // 子解析的区间是相对 `snippet` 的，平移回文档坐标
    shift_block(&mut nb, new_start as i64);
    let mut blocks = prev.blocks;
    for blk in &mut blocks[i + 1..] {
        shift_block(blk, delta);
    }
    blocks[i] = nb;
    Some((
        Doc { blocks },
        DirtyBlock {
            index: i,
            start: edit.start,
            new_end: edit.new_end,
            // 判据 1 已保证 `old` / `new` 都不含 `\n`
            no_newline_delta: true,
        },
    ))
}

/// 64 位内容哈希（SipHash 1-3）。只为缓存键服务：碰撞概率在
/// 「同一文档的几十个代码块」尺度上可忽略，下游判等还有内容兜底。
pub(crate) fn content_hash(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}
