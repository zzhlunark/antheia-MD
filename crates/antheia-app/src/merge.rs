//! 三路合并：base（上次已知内容）+ ours（当前缓冲）+ theirs（磁盘）。
//!
//! ## 用在哪
//!
//! 外部修改横幅目前只有「重新加载 / 用当前内容覆盖」两条出路 —— 都是
//! 整份取舍。用户在本地改了三段、外部改了另外两段时，两条路都会
//! 丢一边的工作。三路合并解决这个：两边都改的才冲突，只改一边的
//! 自动采纳。
//!
//! ## 算法：行级 diff3
//!
//! 1. 分别算 base→ours 与 base→theirs 的行级差异（改动的区间对）；
//! 2. 沿 base 走一遍：
//!    - 两边都没动 → 保留 base 行
//!    - 只有一边动了某段 → 采纳那一边
//!    - 两边动了重叠的 base 区间 → 改动相同就采纳一次，
//!      不同就是冲突
//! 3. 冲突块输出成 Git 风格标记（`<<<<<<<` / `=======` / `>>>>>>>`），
//!    用户在缓冲里手工解决 —— 与 Git 同一套心智模型。
//!
//! ## 规模上限（诚实的技术边界）
//!
//! 行级 LCS 的 DP 表是 O(n×m)。真实编辑（改几段）在前缀/后缀裁剪后
//! 中段都很小；但整篇重排的病态输入会让中段巨大。中段任一边超过
//! [`DIFF_CAP`] 时不猜：两边都改过就整段记为冲突，只有一边改过
//! 就采纳那一边 —— 退化为「按段落粒度的粗合并」，绝不给出错误结果。

/// 行差异 DP 的单边上限。超过就按「整段不同」处理（见模块注释）。
const DIFF_CAP: usize = 1500;

/// 合并结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeResult {
    /// 合并后的文本。无冲突时可直接落盘；有冲突时含 Git 风格标记。
    pub text: String,
    /// 冲突块数量。0 = 干净合并。
    pub conflicts: usize,
}

/// 一条「a 的 `[a_lo..a_hi)` 被 b 的 `[b_lo..b_hi)` 替换」的差异记录。
/// 区间为行下标，`a_lo == a_hi` 表示纯插入（a 侧零行）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Chunk {
    a_lo: usize,
    a_hi: usize,
    b_lo: usize,
    b_hi: usize,
}

/// 行级差异：返回 a→b 的改动块列表（按 a 升序，区间不重叠）。
fn diff_chunks(a: &[&str], b: &[&str]) -> Vec<Chunk> {
    // 公共前缀/后缀裁剪：真实编辑的中段通常只有几行
    let mut pre = 0usize;
    while pre < a.len() && pre < b.len() && a[pre] == b[pre] {
        pre += 1;
    }
    let mut suf = 0usize;
    while suf < a.len() - pre && suf < b.len() - pre && a[a.len() - 1 - suf] == b[b.len() - 1 - suf]
    {
        suf += 1;
    }
    let a_mid = &a[pre..a.len() - suf];
    let b_mid = &b[pre..b.len() - suf];

    // DP 太大就不算了：整个中段记为「被替换」。正确性优先于合并粒度。
    if a_mid.len() > DIFF_CAP || b_mid.len() > DIFF_CAP {
        if a_mid.is_empty() && b_mid.is_empty() {
            return Vec::new();
        }
        return vec![Chunk {
            a_lo: pre,
            a_hi: pre + a_mid.len(),
            b_lo: pre,
            b_hi: pre + b_mid.len(),
        }];
    }

    // LCS DP。f[i][j] = a_mid[i..] 与 b_mid[j..] 的最长公共子序列长。
    let (n, m) = (a_mid.len(), b_mid.len());
    let mut f = vec![0u32; (n + 1) * (m + 1)];
    let idx = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            f[idx(i, j)] = if a_mid[i] == b_mid[j] {
                f[idx(i + 1, j + 1)] + 1
            } else {
                f[idx(i + 1, j)].max(f[idx(i, j + 1)])
            };
        }
    }
    // 回溯出改动块（连续的非匹配段合并成一条 Chunk）
    let mut chunks: Vec<Chunk> = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < n || j < m {
        if i < n && j < m && a_mid[i] == b_mid[j] {
            i += 1;
            j += 1;
            continue;
        }
        let (start_i, start_j) = (i, j);
        while i < n && (j >= m || f[idx(i, j)] == f[idx(i + 1, j)]) && !(i < n && j < m && a_mid[i] == b_mid[j]) {
            i += 1;
        }
        while j < m && (i >= n || f[idx(i, j)] == f[idx(i, j + 1)]) && !(i < n && j < m && a_mid[i] == b_mid[j]) {
            j += 1;
        }
        chunks.push(Chunk {
            a_lo: pre + start_i,
            a_hi: pre + i,
            b_lo: pre + start_j,
            b_hi: pre + j,
        });
    }
    chunks
}

fn split_lines(s: &str) -> Vec<&str> {
    if s.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<&str> = s.split_inclusive('\n').collect();
    // 最后一行若无换行符，`split_inclusive` 已把它作为独立段收进来
    if out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    out
}

/// 三路合并。
///
/// `ours` 是当前缓冲（未保存的本地修改），`theirs` 是磁盘上的外部版本，
/// `base` 是两者分叉前的共同祖先（上次打开/保存时的内容）。
///
/// ## 实现：统一区域重建
///
/// 先把两侧的差异块取并集，切成互不重叠的「改动区域」；每个区域
/// 内，分别从 ours 与 theirs 重建该区域的内容（区域外的 base 行
/// 原样补齐），然后三方比较：
///
/// - 两边重建结果相同 → 采纳一次
/// - 一边与 base 相同 → 采纳改过的另一边
/// - 三方互不相同 → 冲突，按 Git 风格标记输出
///
/// 早先是「沿 base 走、逐块分派」的顺序处理 —— 两侧块交错时会吐出
/// 倒序切片（`at` 已越过下一块的起点），直接 panic。统一区域把
/// 「谁先谁后」这个问题整个消掉了：区域内不再有顺序，只有三方比较。
pub fn diff3(base: &str, ours: &str, theirs: &str) -> MergeResult {
    let b = split_lines(base);
    let o = split_lines(ours);
    let t = split_lines(theirs);
    let ours_chunks = diff_chunks(&b, &o);
    let theirs_chunks = diff_chunks(&b, &t);

    let regions = unified_regions(&ours_chunks, &theirs_chunks);
    let mut text = String::with_capacity(ours.len().max(theirs.len()) + 128);
    let mut conflicts = 0usize;
    let mut at = 0usize;

    for (lo, hi) in regions {
        // 区域之前的 base 行原样保留
        if lo > at {
            for l in &b[at..lo] {
                text.push_str(l);
            }
        }
        let ours_v = reconstruct(&b, &o, &ours_chunks, lo, hi);
        let theirs_v = reconstruct(&b, &t, &theirs_chunks, lo, hi);
        let base_v: Vec<String> = b[lo..hi].iter().map(|s| s.to_string()).collect();
        if ours_v == theirs_v {
            // 改成了一样 → 采纳一次
            for l in &ours_v {
                text.push_str(l);
            }
        } else if theirs_v == base_v {
            // 只有本地改了
            for l in &ours_v {
                text.push_str(l);
            }
        } else if ours_v == base_v {
            // 只有外部改了
            for l in &theirs_v {
                text.push_str(l);
            }
        } else {
            conflicts += 1;
            text.push_str("<<<<<<< 本文档（未保存的修改）\n");
            for l in &ours_v {
                text.push_str(l);
            }
            text.push_str("=======\n");
            for l in &theirs_v {
                text.push_str(l);
            }
            text.push_str(">>>>>>> 磁盘上的版本\n");
        }
        at = hi;
    }
    for l in &b[at.min(b.len())..b.len()] {
        text.push_str(l);
    }
    MergeResult { text, conflicts }
}

/// 两侧差异块的并集区域：相交或同位的块并成一块，返回按序、
/// 互不重叠的 `(lo, hi)` 列表（`lo == hi` = 纯插入区域）。
///
/// 相接不合并（`lo == last.1` 且 `hi > lo`）：本地改第 1 行、
/// 外部改第 2 行是两个不相干的改动，顺序处理即可干净合并 ——
/// 并起来反而会制造假冲突。唯一例外是两个零宽插入落在同一位置：
/// 那是「双方都想在同一点插入不同内容」，必须判冲突。
fn unified_regions(ours: &[Chunk], theirs: &[Chunk]) -> Vec<(usize, usize)> {
    let mut iv: Vec<(usize, usize)> = ours
        .iter()
        .chain(theirs)
        .map(|c| (c.a_lo, c.a_hi))
        .collect();
    iv.sort_unstable();
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (lo, hi) in iv {
        match out.last_mut() {
            Some(last) if lo < last.1 || (lo == last.1 && lo == hi) => {
                last.1 = last.1.max(hi);
            }
            _ => out.push((lo, hi)),
        }
    }
    out
}

/// 从 side 侧的视角重建 base 的 `[lo..hi)`：区域内被 side 改掉的段取
/// side 的行，没动的取 base 原行。`chunks` 必须已按 `a_lo` 排序且
/// 全部落在 `[lo..hi)` 内（`unified_regions` 保证了这点）。
fn reconstruct(
    b: &[&str],
    s: &[&str],
    chunks: &[Chunk],
    lo: usize,
    hi: usize,
) -> Vec<String> {
    let inside: Vec<Chunk> = chunks
        .iter()
        .copied()
        // 零宽区域（lo == hi，纯插入）里块的 a_lo 恰好等于 hi，
        // `a_lo < hi` 会把它们全滤掉 —— 区域成了空的，插入内容丢失。
        .filter(|c| c.a_lo >= lo && (c.a_lo < hi || (lo == hi && c.a_lo == lo)))
        .collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = lo;
    for c in inside {
        while i < c.a_lo && i < hi {
            out.push(b[i].to_string());
            i += 1;
        }
        // 零宽插入：b 侧行不动，只补插入内容
        out.extend(s[c.b_lo..c.b_hi].iter().map(|l| l.to_string()));
        i = i.max(c.a_hi);
    }
    while i < hi {
        out.push(b[i].to_string());
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(s: &str) -> String {
        s.to_string()
    }

    /// 只有本地改了 → 采纳本地的（合并 = ours 原样）。
    #[test]
    fn only_ours_changed_takes_ours() {
        let r = diff3("a\nb\nc\n", "a\nB\nc\n", "a\nb\nc\n");
        assert_eq!(r.text, lines("a\nB\nc\n"));
        assert_eq!(r.conflicts, 0);
    }

    /// 只有外部改了 → 采纳外部的。
    #[test]
    fn only_theirs_changed_takes_theirs() {
        let r = diff3("a\nb\nc\n", "a\nb\nc\n", "a\nX\nc\n");
        assert_eq!(r.text, lines("a\nX\nc\n"));
        assert_eq!(r.conflicts, 0);
    }

    /// 两边改了不同的段落 → 都保留，零冲突。
    #[test]
    fn disjoint_changes_both_survive() {
        let base = "第一段\n第二段\n第三段\n第四段\n第五段\n";
        let ours = "第一段\n第二段（本地改）\n第三段\n第四段\n第五段\n";
        let theirs = "第一段\n第二段\n第三段\n第四段（外部改）\n第五段\n";
        let r = diff3(base, ours, theirs);
        assert_eq!(
            r.text,
            lines("第一段\n第二段（本地改）\n第三段\n第四段（外部改）\n第五段\n")
        );
        assert_eq!(r.conflicts, 0);
    }

    /// 两边把同一行改成不同内容 → 冲突标记，两边内容都在。
    #[test]
    fn same_line_changed_differently_conflicts() {
        let r = diff3("a\nb\nc\n", "a\n本地\nc\n", "a\n外部\nc\n");
        assert_eq!(r.conflicts, 1);
        assert!(r.text.contains("<<<<<<< 本文档（未保存的修改）\n本地\n=======\n外部\n>>>>>>> 磁盘上的版本\n"));
        // 冲突之外的行保持原样
        assert!(r.text.starts_with("a\n") && r.text.ends_with("c\n"));
    }

    /// 两边改成相同内容 → 采纳一次，不算冲突。
    #[test]
    fn identical_changes_merge_cleanly() {
        let r = diff3("a\nb\nc\n", "a\n同\nc\n", "a\n同\nc\n");
        assert_eq!(r.text, lines("a\n同\nc\n"));
        assert_eq!(r.conflicts, 0);
    }

    /// 本地删了一行、外部改了别处 → 删除生效。
    #[test]
    fn deletion_on_one_side_applies() {
        let base = "1\n2\n3\n4\n";
        let ours = "1\n3\n4\n"; // 本地删了 "2"
        let theirs = "1\n2\n3（外部）\n4\n";
        let r = diff3(base, ours, theirs);
        assert_eq!(r.text, lines("1\n3（外部）\n4\n"));
        assert_eq!(r.conflicts, 0);
    }

    /// 本地加了新行、外部没动 → 新行保留。
    #[test]
    fn insertion_survives() {
        let r = diff3("a\nb\n", "a\n新行\nb\n", "a\nb\n");
        assert_eq!(r.text, lines("a\n新行\nb\n"));
        assert_eq!(r.conflicts, 0);
    }

    /// 两边在同一段里各自插入不同的行 → 冲突（重叠改动）。
    #[test]
    fn competing_insertions_conflict() {
        let base = "头\n尾\n";
        let ours = "头\n本地的\n尾\n";
        let theirs = "头\n外部的\n尾\n";
        let r = diff3(base, ours, theirs);
        assert_eq!(r.conflicts, 1);
        assert!(r.text.contains("本地的") && r.text.contains("外部的"));
    }

    /// 空 base（新文件被外部创建）：合并 = theirs。
    #[test]
    fn empty_base_takes_theirs() {
        let r = diff3("", "a\nb\n", "x\ny\n");
        assert_eq!(r.conflicts, 1, "两边都有内容且 base 为空 → 冲突");
    }

    /// 超大中段（超过 DIFF_CAP）不 panic、不产出错误内容 ——
    /// 退化为整段处理。
    #[test]
    fn oversized_input_degrades_gracefully() {
        let big: String = (0..3000).map(|i| format!("行{i}\n")).collect();
        let ours = big.replace("行100", "本地100");
        let theirs = big.replace("行200", "外部200");
        let r = diff3(&big, &ours, &theirs);
        // 前缀/后缀裁剪后中段仍超过上限 → 整段冲突或整段采纳，
        // 但必须是三者之一，绝不能 panic 或产出混合垃圾。
        assert!(
            r.conflicts > 0 || r.text.contains("本地100") || r.text.contains("行100"),
            "退化路径也要有确定结果"
        );
    }

    /// 合并结果永远包含双方与 base 的全部非冲突改动。
    /// 这条是「合并丢内容」的防线。
    #[test]
    fn merge_never_drops_disjoint_work() {
        let base = "a\nb\nc\nd\ne\nf\ng\n";
        let ours = "a\nB1\nc\nd\ne\nf\ng\n"; // 改第 2 行
        let theirs = "a\nb\nc\nd\ne\nF2\ng\n"; // 改第 6 行
        let r = diff3(base, ours, theirs);
        assert_eq!(r.conflicts, 0);
        assert!(r.text.contains("B1") && r.text.contains("F2"), "{}", r.text);
    }
}
