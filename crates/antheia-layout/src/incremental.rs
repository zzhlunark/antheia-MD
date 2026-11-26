//! 增量重排：脏块就地修补、原位更新与按单元复用。

use super::*;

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
pub(crate) fn try_patch_dirty_block(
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
            .position(|li| c.is_line(&prev.lines[li].src))
            .map(|k| (k, inline_segment_index(src, &block.inlines, c.caret)))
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
pub(crate) fn try_update_in_place(plan: &UnitPlan, prev: &mut Layout) -> bool {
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
pub(crate) fn rebuild_with_reuse(plan: &UnitPlan, src: &str, prev: Layout) -> Layout {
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
