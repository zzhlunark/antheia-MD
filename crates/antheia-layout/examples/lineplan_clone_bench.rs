//! PaintedRow 深拷贝的实际代价（BACKLOG 最后一项性能尾巴的「先量再动」）。
//!
//! ## 背景
//!
//! `PaintedRow` 持有 `plan: LinePlan`（深拷贝）。审计结论是「每可见行
//! 2–3 次分配，全帧 150–250 次」，建议改成「存行号、按需读 layout」。
//! 但那个重构要触及 30+ 调用点 —— 改之前先把实际代价量出来。
//!
//! ## 口径
//!
//! 一屏 100 行（普通文档的可见行数），每帧把每个 `LinePlan` 克隆一次。
//! 量两样：纯克隆耗时、分配次数（用分配计数近似：String/Vec 各一次）。
fn main() {
    use antheia_layout::{layout_document, LayoutParams};
    use std::time::Instant;

    // 一屏 100 行的真实文档（有标题/粗体/列表，runs 不止一段）
    let mut src = String::new();
    for i in 0..120 {
        src.push_str(&format!(
            "## 第 {i} 节\n\n这是**加粗**的正文内容，带*斜体*和 `代码`，长度中等。\n\n- 列表项甲\n- 列表项乙\n\n"
        ));
    }
    let doc = antheia_markdown::parse(&src);
    let layout = layout_document(&src, &doc, &LayoutParams::default(), None, false);
    let lines = &layout.lines[..100.min(layout.lines.len())];

    let rounds = 2000;
    let mut total = 0u128;
    for _ in 0..rounds {
        let t0 = Instant::now();
        let cloned: Vec<antheia_layout::LinePlan> = lines.to_vec();
        total += t0.elapsed().as_nanos();
        std::hint::black_box(&cloned);
    }
    let per_frame_us = (total / rounds as u128) as f64 / 1000.0;

    // 内存占用估计：Vec<LinePlan> 的堆部分
    let heap: usize = lines
        .iter()
        .map(|l| {
            l.text.capacity()
                + l.runs.capacity() * std::mem::size_of::<antheia_layout::RunSpec>()
                + l.gaps.capacity() * std::mem::size_of::<antheia_layout::Gap>()
                + l.indents.capacity() * std::mem::size_of::<antheia_layout::IndentMark>()
                + l.decorations.capacity()
                    * std::mem::size_of::<antheia_layout::Decoration>()
                + l.cells.capacity() * std::mem::size_of::<antheia_layout::CellPlan>()
        })
        .sum();

    println!("一屏 {} 行，LinePlan 深拷贝：{per_frame_us:.1}µs/帧", lines.len());
    println!("堆上内容约 {}KB/帧（克隆即分配这么多）", heap / 1024);
    println!(
        "对照：一帧预算 16000µs；shaping 一帧约 1–3ms。占比 {:.2}%",
        per_frame_us / 16000.0 * 100.0
    );
}
