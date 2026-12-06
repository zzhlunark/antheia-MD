//! 叶子块收集与物理行归属。

use super::*;

/// 一个「承载行内内容的叶子块」+ 它在顶层块里的位置。
pub(crate) struct Leaf<'a> {
    pub(crate) block: &'a Block,
    pub(crate) top_index: usize,
    pub(crate) ctx: Ctx,
}

impl Leaf<'_> {
    /// 这个叶子块是否认领某条物理行。
    ///
    /// 用「物理行中点是否落在块区间内」判定。空块（如只含一个 `\n` 的
    /// Blank）区间可能为空，此时退化成起点相等判断。
    pub(crate) fn covers(&self, line: &Range<usize>) -> bool {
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
pub(crate) fn collect_leaves<'a>(block: &'a Block, top_index: usize, ctx: &Ctx, out: &mut Vec<Leaf<'a>>) {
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
pub(crate) fn all_source_lines(src: &str) -> Vec<(Range<usize>, &str)> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for line in src.split('\n') {
        let end = start + line.len();
        out.push((start..end, line));
        start = end + 1;
    }
    out
}

pub(crate) fn span_kind_of(kind: &BlockKind) -> SpanKind {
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

pub(crate) fn is_literal(kind: &BlockKind) -> bool {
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
pub(crate) fn assign_leaves_to_lines(leaves: &[Leaf], phys: &[(Range<usize>, &str)]) -> Vec<Option<usize>> {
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
///
/// `Blank` 永远垫底：它只该认领**没有别的块**认领的行。段落 / 标题前
/// 1~3 个空格的缩进会被补成一个起点在行首、终点在行中间的 `Blank`
/// （`fill_gaps`），按「区间更小」它会抢走整条正文行 —— 行内样式丢失、
/// 标记照原文露出，增量排版的脏块快路径也会漏掉这一行（随机编辑回归
/// 测出来的：编辑后屏幕停在旧文字上）。
pub(crate) fn leaf_key(lf: &Leaf) -> (bool, usize, usize) {
    (
        !lf.block.is_blank(),
        lf.ctx.quote_depth as usize + lf.ctx.list_depth as usize,
        // 同深度时取区间更小的（更具体）
        usize::MAX - (lf.block.src.end.saturating_sub(lf.block.src.start)),
    )
}
