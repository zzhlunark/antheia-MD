//! 行过渡动画（`line_shift` + 身份配对）的开销基准。
//!
//! 这个动画挂在**每次编辑**上（`Editor::after_edit`），所以它的成本
//! 直接加在按键延迟里。基准要回答两个问题：
//!
//! 1. **纯打字**（最常见的情况）要花多少 —— 走的是「位置与身份全等」
//!    的快路径，应当只有一次 O(样本行数) 的整数比较，没有任何分配；
//! 2. **回车插行**（真要动画的情况）要花多少 —— 这里会走完整判定，
//!    会建几张 HashMap，但只在结构变化时发生。
//!
//! 跑法：`cargo run -p antheia-doc --example line_shift_bench --offline --release`

use antheia_doc::{Document, Selection};
use antheia_layout::LayoutParams;
use std::time::Instant;

/// 造一份 `lines` 行的文档（每 5 行一个空行，模拟真实 Markdown）。
fn gen_doc(lines: usize) -> String {
    let mut s = String::with_capacity(lines * 40);
    for i in 0..lines {
        if i % 5 == 4 {
            s.push('\n');
        } else {
            s.push_str(&format!("第 {i} 行的正文内容，用来撑出行数与折行。\n"));
        }
    }
    s
}

/// 视口附近要采样的行数（与 `SAMPLED_OVERSCAN` 一致的量级）。
const SAMPLE_LINES: usize = 120;

fn main() {
    let text = gen_doc(20000);
    let mut d = Document::new(&text, LayoutParams::default());
    println!(
        "文档：{} 行 / {} 字节",
        d.line_count(),
        text.len()
    );

    // ── 1. 纯打字：采样 + 快路径比较 ──────────────────────
    // 模拟 `sample_line_tops`：取视口附近 120 行的 (行号, y, 身份)
    let sample = |d: &Document, first: usize| -> Vec<(usize, f32, (u64, u64, usize, bool))> {
        let layout = d.layout();
        (first..(first + SAMPLE_LINES).min(d.line_count()))
            .map(|l| {
                let idx = layout
                    .units
                    .partition_point(|u| u.line_start <= l)
                    .saturating_sub(1);
                let u = layout.units.get(idx).unwrap();
                let blank = layout
                    .lines
                    .get(l)
                    .map(|p| p.text.trim().is_empty())
                    .unwrap_or(false);
                (l, d.line_top_of(l), (u.id.0, u.id.1, l - u.line_start, blank))
            })
            .collect()
    };

    let before = sample(&d, 100);
    // 纯打字：位置与身份都**没变**（打字只改本行内容，本行位置不动）
    let after_same = sample(&d, 100);
    const N: usize = 2000;
    let t = Instant::now();
    let mut hits = 0usize;
    for _ in 0..N {
        // 这就是快路径：长度相等 + 逐项比较行号/位置/身份全等
        let fast = before.len() == after_same.len()
            && before
                .iter()
                .zip(&after_same)
                .all(|(b, a)| b.0 == a.0 && b.2 == a.2 && b.1 == a.1);
        if fast {
            hits += 1;
        }
    }
    let per = t.elapsed().as_nanos() as f64 / N as f64;
    println!();
    println!("── 纯打字的位移判定（快路径）──");
    println!("每次：{per:.0} ns（走快路径 {hits}/{N} 次）");

    // ── 2. 采样本身的成本 ────────────────────────────────
    let t = Instant::now();
    for _ in 0..N {
        std::hint::black_box(sample(&d, 100));
    }
    let per = t.elapsed().as_nanos() as f64 / N as f64;
    println!();
    println!("── 采样 {SAMPLE_LINES} 行的成本 ──");
    println!("每次：{per:.0} ns");

    // ── 3. 回车插行：真的走完整判定 ──────────────────────
    let at = d.source().find("第 30 行").unwrap();
    let mut rounds = 0usize;
    let t = Instant::now();
    for i in 0..200 {
        let pos = at + i;
        if pos >= d.source().len() {
            break;
        }
        d.set_selection_raw(Selection::caret(pos));
        d.smart_newline();
        // 每次都重新采样（模拟 after_edit 里的调用）
        std::hint::black_box(sample(&d, 100));
        rounds += 1;
    }
    let per = t.elapsed().as_micros() as f64 / rounds.max(1) as f64;
    println!();
    println!("── 回车（含排版 + 采样）──");
    println!("每次：{per:.1}µs（{rounds} 次）");

    // ── 4. 动画推进一帧的成本 ────────────────────────────
    let mut shift = Vec::new();
    for i in 0..SAMPLE_LINES {
        shift.push((i, -28.0f32));
    }
    let t = Instant::now();
    const FRAMES: usize = 10000;
    for _ in 0..FRAMES {
        let k = 1.0 - (-16.0f64 / 32.0).exp();
        let mut alive = 0;
        for (_, r) in shift.iter_mut() {
            *r *= 1.0 - k as f32;
            if r.abs() >= 0.35 {
                alive += 1;
            }
        }
        std::hint::black_box(alive);
    }
    let per = t.elapsed().as_nanos() as f64 / FRAMES as f64;
    println!();
    println!("── 推进一帧（{SAMPLE_LINES} 行在动）──");
    println!("每帧：{per:.0} ns");
    println!();
    println!("结论：纯打字只增加一次 {SAMPLE_LINES} 项整数比较（无分配）；");
    println!("      动画每帧只跑仍在动的行，追平后自动停止排帧。");
}
