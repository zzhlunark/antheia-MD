//! 增量排版的端到端基准。
//!
//! 与 `scripts/bench.sh` 不同，这个 example **不依赖 X11 / Xvfb / 软件渲染**，
//! 在 Windows 上直接 `cargo run` 就能跑 —— 量的纯粹是排版与解析的 CPU 开销。
//! 绝对值与 `docs/PERF.md` 的基线不可直接比较（环境不同），
//! 有意义的是同一台机器上改动前后的**相对变化**。
//!
//! ```text
//! cargo run -p antheia-doc --example incremental_bench
//! ```
use std::time::Instant;

use antheia_doc::{Document, Selection};

/// 造一篇「什么都有」的长文档：标题 / 正文 / 表格 / 代码块 / 列表 / 引用。
/// 与 `scripts/bench.sh` 的生成器同构，覆盖全部排版分支。
fn gen_doc(lines: usize) -> String {
    let mut buf = String::new();
    let mut i = 1;
    while buf.lines().count() < lines {
        buf.push_str(&format!("## 小节 {i}\n"));
        buf.push_str(&format!(
            "这是第 {i} 节的正文，包含中文与 English mixed text，用来覆盖折行、行高与中英混排的度量。\n"
        ));
        if i % 5 == 0 {
            buf.push_str("| 名称 | 数量 | 单价 |\n| --- | ---: | :---: |\n");
            buf.push_str(&format!("| 项目{i} | {i} | {i}.50 |\n"));
            buf.push_str(&format!("| 其他{i} | {} | {}.25 |\n", i * 2, i * 2));
        }
        if i % 7 == 0 {
            buf.push_str("```rust\nfn main() { println!(\"hi\"); }\n```\n");
        }
        if i % 9 == 0 {
            buf.push_str("- 列表项甲\n  - 嵌套项乙\n- 列表项丙\n");
        }
        if i % 11 == 0 {
            buf.push_str("> 引用的一行文字\n> 引用的第二行\n");
        }
        buf.push('\n');
        i += 1;
    }
    buf
}

fn main() {
    let text = gen_doc(20000);
    let params = antheia_layout::LayoutParams::default();
    println!("文档：{} 行 / {} 字节", text.lines().count(), text.len());

    // ── 打开（全量排版）──
    let t = Instant::now();
    let mut d = Document::new(&text, params);
    let open_us = t.elapsed().as_micros();
    let s = d.stats();
    println!(
        "打开：总计 {open_us}µs（parse {}µs, plan {}µs, reindex {}µs）",
        s.parse_us, s.plan_us, s.reindex_us
    );

    // ── 对照：全量排版一次 / 深拷贝一份 ──
    let doc = antheia_markdown::parse(&text);
    let t = Instant::now();
    let full = antheia_layout::layout_document(&text, &doc, &params, None, false);
    println!("对照：全量排版一次 = {}µs", t.elapsed().as_micros());
    let t = Instant::now();
    let copy = full.clone();
    println!(
        "对照：深拷贝一份   = {}µs  ← 增量路径刻意不克隆，就为了省掉这一段",
        t.elapsed().as_micros()
    );
    std::hint::black_box(&copy);
    drop(full);

    // ── 连续打字（文档中间，每次一个字）──
    let mut at = text.len() / 2;
    while at < text.len() && !text.is_char_boundary(at) {
        at += 1;
    }
    let n = 200usize;
    let (mut wall, mut parse, mut plan) = (0u128, 0u128, 0u128);
    for _ in 0..n {
        let t = Instant::now();
        d.replace(at, at, "字");
        wall += t.elapsed().as_micros();
        parse += d.stats().parse_us as u128;
        plan += d.stats().plan_us as u128;
    }
    println!(
        "每次按键：总计 {}µs（parse {}µs, plan {}µs）",
        wall / n as u128,
        parse / n as u128,
        plan / n as u128
    );

    // ── 光标移动（跨块，走 relayout_markers）──
    let chars = d.rope().len_chars();
    let m = 200usize;
    let mut mv = 0u128;
    for i in 0..m {
        let c = (chars * (i + 1) / (m + 1)).min(chars);
        let byte = d.rope().char_to_byte(c);
        let t = Instant::now();
        d.set_selection(Selection::caret(byte));
        mv += t.elapsed().as_micros();
    }
    println!("每次光标移动：{}µs", mv / m as u128);

    // ── 增量复用证明：不靠嘴说，靠数字 ──────────────────────────
    //
    // 前面的耗时只能说明「快了」，不能说明「复用真的发生了」——
    // 一个什么都没做的空函数也能让数字变好看。所以这里直接调排版层：
    // 同一份文本分别走增量与全量，**逐字段对拍**，再数出到底有多少个
    // 单元是被整段搬走的（没重排）。
    println!();
    println!("── 增量复用证明 ──");
    let doc0 = antheia_markdown::parse(&text);
    let full = antheia_layout::layout_document(&text, &doc0, &params, None, false);
    println!("文档：{} 条行计划，{} 个排版单元", full.lines.len(), full.units.len());

    // (1) 文档中间插一个字：只有它所在的那一个单元该变
    let mut edited = String::with_capacity(text.len() + 3);
    edited.push_str(&text[..at]);
    edited.push('字');
    edited.push_str(&text[at..]);
    let doc1 = antheia_markdown::parse(&edited);
    let mut inc = full.clone(); // 冒充「上一份 Layout」
    // 不带提示：排版层得自己哈希全文去判断哪些单元变了
    let t = Instant::now();
    antheia_layout::layout_document_incremental(&edited, &doc1, &params, None, false, None, &mut inc);
    let no_hint_us = t.elapsed().as_micros();
    let expect = antheia_layout::layout_document(&edited, &doc1, &params, None, false);
    // 带上「脏块」提示：这才是编辑器真正走的那条路（`Document::rebuild`）
    let edit = antheia_markdown::Edit { start: at, old_end: at, new_end: at + 3 };
    let (doc1b, dirty) = antheia_markdown::parse_incremental(
        &edited,
        doc0.clone(),
        &edit,
        &edit.prev_from(&text),
    )
    .expect("文档中间插一个字应当被增量重解析接受");
    assert_eq!(doc1b, doc1, "增量重解析的结果必须与全量一致");
    let mut inc_hint = full.clone();
    let t = Instant::now();
    antheia_layout::layout_document_incremental(
        &edited, &doc1, &params, None, false, Some(dirty), &mut inc_hint,
    );
    let hint_us = t.elapsed().as_micros();
    assert_eq!(inc_hint.lines, expect.lines, "脏块快路径的行计划与全量不一致");
    assert_eq!(inc_hint.units, expect.units, "脏块快路径的单元表与全量不一致");
    assert_eq!(inc_hint.src_len, expect.src_len);
    println!("中间插一个字：plan 无提示 {no_hint_us}µs → 带脏块提示 {hint_us}µs");
    let reused = full
        .units
        .iter()
        .zip(&inc.units)
        .filter(|(a, b)| a.id == b.id)
        .count();
    println!(
        "中间插一个字：复用 {reused}/{} 单元（{:.1}%），实际重排 {} 个",
        full.units.len(),
        100.0 * reused as f64 / full.units.len() as f64,
        inc.units.len() - reused
    );
    assert_eq!(inc.lines, expect.lines, "增量与全量的行计划不一致");
    assert_eq!(inc.units, expect.units, "增量与全量的单元表不一致");
    assert_eq!(inc.src_len, expect.src_len, "增量与全量的 src_len 不一致");
    println!(
        "自检：增量结果 == 全量排版（逐字段）✓  lines {} / units {} / src_len {}",
        inc.lines.len(),
        inc.units.len(),
        inc.src_len
    );

    // (2) 文首插一个代码围栏：后面全被吞进代码块。结构大变，
    //     这时**不**该复用 —— 证明复用判据不是「什么都命中」。
    let hostile = format!("```\n{text}");
    let doc2 = antheia_markdown::parse(&hostile);
    let mut inc2 = full.clone();
    antheia_layout::layout_document_incremental(
        &hostile, &doc2, &params, None, false, None, &mut inc2,
    );
    let expect2 = antheia_layout::layout_document(&hostile, &doc2, &params, None, false);
    let reused2 = full
        .units
        .iter()
        .zip(&inc2.units)
        .filter(|(a, b)| a.id == b.id)
        .count();
    println!(
        "文首插 ``` ：复用 {reused2}/{} 单元（{:.1}%）← 结构大变，正确地几乎不复用",
        full.units.len(),
        100.0 * reused2 as f64 / full.units.len() as f64
    );
    assert_eq!(inc2.lines, expect2.lines, "退化路径也不许排错");
    assert_eq!(inc2.units, expect2.units, "退化路径也不许排错");
    println!("自检：退化路径结果 == 全量排版（逐字段）✓");

    // ── 规模扫描：真增量的话，plan 不该随文档变长而线性增长 ────
    println!();
    println!("── 规模扫描（文档中间插一个字，只看 plan 阶段）──");
    println!("{:>7}  {:>11}  {:>11}  {:>7}", "行数", "plan 增量", "plan 全量", "倍数");
    for &n in &[2000usize, 5000, 10000, 20000] {
        let t = gen_doc(n);
        let mut d = Document::new(&t, params);
        // 落在**中间那一段正文**里，保证走的是增量快路径 ——
        // 表格 / 代码块 / 列表里的编辑会被增量重解析直接拒绝，
        // 那样量到的是全量路径，列在这里没有意义。
        let hits: Vec<usize> = t.match_indices("这是第").map(|(i, _)| i).collect();
        let mid = hits[hits.len() / 2] + 3;
        // 取 5 次里的最小值：单次测量受调度 / 缓存影响太大，
        // 而这里要比较的是「随文档变长的趋势」，不是绝对值。
        let mut inc_plan = u128::MAX;
        for _ in 0..5 {
            d.replace(mid, mid, "字");
            inc_plan = inc_plan.min(d.stats().plan_us);
            d.replace(mid, mid + 3, "");
        }
        let d2 = antheia_markdown::parse(&t);
        let t0 = Instant::now();
        let l = antheia_layout::layout_document(&t, &d2, &params, None, false);
        let full_plan = t0.elapsed().as_micros();
        std::hint::black_box(&l);
        println!(
            "{:>7}  {:>9}µs  {:>9}µs  {:>6.1}×",
            t.lines().count(),
            inc_plan,
            full_plan,
            full_plan as f64 / inc_plan.max(1) as f64
        );
    }
}
