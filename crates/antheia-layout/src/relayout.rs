//! 只改 marker 可见性的重排：光标移动、活动块切换时不重新解析。

use super::*;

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
    // 光标行真正的归属以排版单元为准：行首有缩进时，缩进被补成一个
    // `Blank` 块夹在中间，`block_at(行首)` 落到前一块，±1 够不着认领
    // 这一行的块（随机编辑回归：`- a\n #` 光标进标题行，`#` 不露）。
    for c in [previous_caret, caret].into_iter().flatten() {
        owners.extend(prev.owner_of_line(c.start));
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
                    .position(|(r, _)| c.is_line(r))
                    .map(|k| (k, inline_segment_index(src, &block.inlines, c.caret)))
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
