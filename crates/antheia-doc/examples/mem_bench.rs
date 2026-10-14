//! 内存与分组耗时探针（Windows 原生可直接跑）。
//!
//! 目的：在做优化之前先**量出**内存花在哪、plan 阶段的时间花在哪，
//! 而不是凭感觉挑一个地方下手（CONVENTIONS.md §5「不许猜」）。
//!
//! ```text
//! cargo run -p antheia-doc --example mem_bench --offline --release
//! ```
use std::time::Instant;

use antheia_doc::{Document, Selection};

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

// 进程当前 working set（只 Windows 有；其他平台返回 None）。
#[cfg(windows)]
#[link(name = "psapi")]
unsafe extern "system" {
    fn GetProcessMemoryInfo(
        process: isize,
        counters: *mut ProcessMemoryCounters,
        cb: u32,
    ) -> i32;
    fn GetCurrentProcess() -> isize;
}

#[cfg(windows)]
#[repr(C)]
struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
}

#[cfg(windows)]
fn working_set() -> Option<usize> {
    let mut c = ProcessMemoryCounters {
        cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
        page_fault_count: 0,
        peak_working_set_size: 0,
        working_set_size: 0,
        quota_peak_paged_pool_usage: 0,
        quota_paged_pool_usage: 0,
        quota_peak_non_paged_pool_usage: 0,
        quota_non_paged_pool_usage: 0,
        pagefile_usage: 0,
        peak_pagefile_usage: 0,
    };
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    (ok != 0).then_some(c.working_set_size)
}

#[cfg(not(windows))]
fn working_set() -> Option<usize> {
    None
}

fn mb(bytes: usize) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

fn main() {
    let text = gen_doc(20000);
    println!("文档：{} 行 / {} 字节", text.lines().count(), text.len());
    println!();

    let before = working_set();
    let t = Instant::now();
    let mut d = Document::new(&text, antheia_layout::LayoutParams::default());
    let open_us = t.elapsed().as_micros();
    let after = working_set();

    println!("── 打开 ──");
    println!("耗时：{open_us}µs");
    if let (Some(a), Some(b)) = (before, after) {
        println!("working set：{} → {} MiB（+{} MiB）", mb(a) as u64, mb(b) as u64, mb(b - a) as u64);
    }
    let s = d.stats();
    println!(
        "分段：parse {}µs / plan {}µs / reindex {}µs",
        s.parse_us, s.plan_us, s.reindex_us
    );

    // ── 结构性内存：各数组的元素数与理论占用 ──────────────
    println!();
    println!("── 文档模型结构 ──");
    let lines = d.layout().lines.len();
    let blocks = d.block_doc().blocks.len();
    println!("物理行 {lines} / 顶层块 {blocks}");
    // 每个 LinePlan 多大、全量多少 —— 这是文档模型里最大的一块
    let lp = std::mem::size_of::<antheia_layout::LinePlan>();
    let us = std::mem::size_of::<antheia_layout::UnitSpan>();
    println!(
        "LinePlan {} B × {lines} = {:.1} MiB",
        lp,
        mb(lp * lines)
    );
    println!(
        "UnitSpan {} B × {} = {:.2} MiB",
        us,
        d.layout().units.len(),
        mb(us * d.layout().units.len())
    );
    // 前缀和那几份 f32 数组
    println!(
        "line_y / line_h / line_base_h：3 × 4B × {lines} = {:.2} MiB",
        mb(3 * 4 * lines)
    );
    println!(
        "line_block(u32) + line_visual(usize)：4B+8B × {lines} = {:.2} MiB",
        mb(12 * lines)
    );
    println!(
        "display_heights(f32 哨兵)：4B × {lines} = {:.2} MiB",
        mb(4 * lines)
    );

    // ── 按键路径的时间去向 ────────────────────────────────
    println!();
    println!("── 按键路径（连续插一个字 ×200）──");
    let mut at = text.len() / 2;
    while at < text.len() && !text.is_char_boundary(at) {
        at += 1;
    }
    let n = 200usize;
    let (mut wall, mut parse, mut plan, mut reindex) = (0u128, 0u128, 0u128, 0u128);
    for _ in 0..n {
        let t = Instant::now();
        d.replace(at, at, "字");
        wall += t.elapsed().as_micros();
        let st = d.stats();
        parse += st.parse_us as u128;
        plan += st.plan_us as u128;
        reindex += st.reindex_us as u128;
    }
    println!(
        "总 {}µs  = parse {} + plan {} + reindex {}（三段和 {}）",
        wall / n as u128,
        parse / n as u128,
        plan / n as u128,
        reindex / n as u128,
        (parse + plan + reindex) / n as u128
    );

    // ── 光标路径 ─────────────────────────────────────────
    println!();
    println!("── 光标跨块移动 ──");
    let chars = d.rope().len_chars();
    let m = 200usize;
    let t = Instant::now();
    for i in 0..m {
        let c = (chars * (i + 1) / (m + 1)).min(chars);
        let byte = d.rope().char_to_byte(c);
        d.set_selection(Selection::caret(byte));
    }
    println!("每次 {}µs", t.elapsed().as_micros() / m as u128);

    // ── 大文档下 last_text 快照的影响 ─────────────────────
    println!();
    println!("── last_text 源码快照 ──");
    println!(
        "当前文档 {} 字节；快照上限 8MiB → 本档{}保留快照",
        text.len(),
        if text.len() <= 8 * 1024 * 1024 { "" } else { "不" }
    );
    println!("（快照与 Rope 各持一份近似全文 → 大文档下约 2× 源码内存）");
}
