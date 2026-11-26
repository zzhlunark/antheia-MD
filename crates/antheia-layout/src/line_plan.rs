//! `LinePlan` 的字节 ↔ 文本坐标映射、gap 吸附与整体平移。

use super::*;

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
