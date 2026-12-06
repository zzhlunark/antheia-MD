//! 行高回报：折行数、实测行高、行内对象高度、折叠行与前缀和增量重算。

use super::*;

impl Document {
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
    pub(crate) fn gap_across(prev: usize, cur: usize, blocks: &[antheia_markdown::Block]) -> bool {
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
    pub(crate) fn height_at(&self, i: usize) -> f32 {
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
