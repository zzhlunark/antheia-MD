use antheia_doc::{Document, Selection};
use antheia_layout::LayoutParams;

/// 每键 ~400µs 的分段账（20000 行文档，约 454KB）。
///
/// ## 结论（这是这个 bench 存在的理由）
///
/// | 段 | 耗时 | 占比 |
/// |---|---:|---:|
/// | `rope.to_string()` | ~100µs | 24% |
/// | `parse_incremental` | ~84µs | 21% |
/// | `plan` | ~60µs | 15% |
/// | `reindex` | ~62µs | 15% |
/// | 其余 | ~90µs | 22% |
///
/// 最大的一笔是**把整份 rope 物化成一个 String**。三个消费者都要
/// 它：文本比较、`parse_incremental` 的 `src`、排版器的 `src`。
///
/// ropey 是树，拿不出连续 `&str`；排版器（`antheia-layout`）的接口
/// 又按 `&str` 收。所以**这一笔在现结构下消不掉**，要改就得改
/// 排版层的入参类型（`&str` → 能按区间取文本的东西），那是接口级
/// 重构，不在这条 bench 的射程内。
///
/// ⚠️ 想省它之前先想清楚：`try_patch_dirty_block` 那条快路径只碰脏块，
/// 看起来可以只传脏块的切片；但入口 `layout_document_incremental_with_caret`
/// 是按整篇 `&str` 签名的，「取切片」意味着改签名 + 改所有调用方，
/// 还要重新论证每一条原本假设「能拿到全文」的分支。
///
/// ## 踩过的坑（这才是主要内容）
///
/// 为了定位那 262µs「未解释」的部分，我先后提了 5 个假设，
/// **5 个全是错的**：
///
/// 1. 「全文字符串比较 28µs 是主因」→ 不是，占比太小
/// 2. 「rope 只要 11µs」→ **我测错了**：那个 bench 测的是
///    `Document::source()`，它返回**缓存的 `Cow::Borrowed`**，
///    根本没物化。直接测 `Rope::to_string()` 是 ~100µs。
///     *教训：测 A 的方法最后测到的是 A 的上游缓存。*
/// 3. 「平移 13400 个块是主因」→ 22µs，不是
/// 4. 「`reindex_from` 的 O(n) 要修」→ 21µs，占 16ms 帧预算 0.13%，
///    换成 Fenwick 还会搞坏 `visible_range` 的二分。不该修。
/// 5. 「增量路径没走通」→ 走通了，是我的 bench 里 `prev_src`
///    没跟着 `prev` 一起更新，两千轮里只有一轮真的走了增量
///    （`走通 1/2000`）。*教训：差分/bench 也要证明自己有在跑。*
///
/// 另外，逐字符 bench 的顺序效应（见 `punct_bench.rs`）制造了一个
/// 更贵重的错误归因：把 `，` `。` 判成「比别的标点慢」，实际上
/// 交错测下来它们和所有标点一起落在同一个噪声带里。
///
/// **教训：一串逐个测出来的耗时如果是单调下降的，它测的是机器，
/// 不是代码。**
fn body(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        s.push_str(&format!("第 {i} 段正文若干，普通的一段话，长度差不多。\n\n"));
    }
    s
}

fn main() {
    for (label, lines) in [("6k 行", 2000usize), ("12k 行", 4000), ("20k 行", 6700)] {
        let src = body(lines);
        let mut d = Document::new(&src, LayoutParams::default());
        let at = src.len() / 2;
        d.set_selection_raw(Selection::caret(at));
        d.insert("x");

        let rounds = 200;
        let (mut par, mut pla, mut rei, mut tot) = (0u128, 0, 0, 0);
        for _ in 0..rounds {
            d.set_selection_raw(Selection::caret(at));
            let t = std::time::Instant::now();
            d.insert("y");
            tot += t.elapsed().as_micros();
            d.delete_backward();
            let s = d.stats();
            par += s.parse_us;
            pla += s.plan_us;
            rei += s.reindex_us;
        }
        let r = rounds as u128;
        println!("{label:<8} 每键 {}µs", tot / r);
        println!("  parse（含 rope 物化）{}µs", par / r);
        println!("  plan                  {}µs", pla / r);
        println!("  reindex               {}µs", rei / r);
        let known = (par + pla + rei) / r;
        let known = if known > tot / r { tot / r } else { known };
        println!(
            "  --- 分段合计 {known}µs；不在 stats 里的 {}µs",
            tot / r - known
        );
        println!();
    }
}
