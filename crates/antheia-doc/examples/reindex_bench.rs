/// 打字路径上 `reindex_from` 的代价：折行数变化时它是 O(从该行到文末)。
///
/// ## 结论：**不该优化**（2026-10-17 实测）
///
/// 这个 bench 存在的目的就是把「它是 O(n)」这句话的**实际代价**量出来，
/// 免得只看渐进复杂度就动手：
///
/// | 文档 | 后尾要重算 | 实测 |
/// |---|---:|---:|
/// | 2k 行 | 1051 行 | 2µs |
/// | 6k 行 | 3001 行 | 6µs |
/// | 12k 行 | 6001 行 | 13µs |
/// | 20k 行 | 10051 行 | **21µs** |
///
/// 约 **2ns/行** —— 一次 f32 加法加一次比较，无分配、顺序访存。
/// 21µs 对 16ms 帧预算是 **0.13%**，而同一轮修掉的 `is_inert`
/// 字符白名单省下的是 **5.5ms**（260 倍）。
///
/// 换成 Fenwick 树还会连带把 `visible_range` 的 O(log n) 二分搞坏 ——
/// 它 binary_search 的是**物化**的 `line_y`。净效果是负的。
use std::time::Instant;

use antheia_doc::Document;
use antheia_layout::LayoutParams;

fn body(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        s.push_str(&format!("第 {i} 段正文若干，普通的一段话，长度差不多。\n\n"));
    }
    s
}

fn main() {
    // PERF-07：把曲线拉到 100k 行，验证「随文档长度线性增长」这句话在
    // 10 倍规模上是否仍然成立，以及 100k 行下的绝对代价是否值得换
    // Fenwick / 分块前缀和。
    for (label, lines) in [
        ("2k 行", 700usize),
        ("6k 行", 2000),
        ("12k 行", 4000),
        ("20k 行", 6700),
        ("40k 行", 13_400),
        ("100k 行", 33_400),
    ] {
        let src = body(lines);
        let mut d = Document::new(&src, LayoutParams::default());
        let n = d.line_count();
        // 半年文档：回报位置选在**前 1/4** 处 —— 那是 O(n) 尾巴最长的一档
        let target = n / 4;

        let rounds = 300;
        let mut total = 0u128;
        for i in 0..rounds {
            // 2 ↔ 3 行来回切，每次都真的变化（否则提前 return）
            let vis = if i % 2 == 0 { 2 } else { 3 };
            let t = Instant::now();
            let changed = d.set_visual_lines_batch(&[(target, vis)]);
            total += t.elapsed().as_micros();
            assert!(changed, "必须真的变了，否则这次测量是空转");
        }
        println!(
            "{label:<8} 文档 {n} 行，回报第 {target} 行：{}µs/次（最坏情况：后面还有 {} 行要重算）",
            total / rounds as u128,
            n - target
        );
    }
}
