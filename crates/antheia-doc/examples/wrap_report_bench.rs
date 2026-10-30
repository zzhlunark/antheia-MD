/// 折行上报的**稳态帧成本**（PERF-08）。
///
/// ## 为什么要量这个
///
/// 每一帧绘制后，app 层都会把「可见的每一行折成了几个视觉行、多高」
/// 回报给文档层（`set_line_metrics_batch`）。稳态（滚动、纯光标移动、
/// 甚至只是光标闪烁触发的重绘）下这些数字**一个都不变** —— 但早先的
/// 实现会把每条都完整走一遍：二分找所属单元、查/删 `measured_heights`、
/// 然后才在最后一步发现「其实没变」而 continue。
///
/// 一屏 100 行 × 60fps = 每秒 6000 次二分 + 哈希查找，纯粹为空转。
///
/// ## 口径
///
/// 报 100 行 / 200 行两档，**全部未变**（稳态）。这是滚动与光标闪烁
/// 时的真实情形。变化帧另有其成本（`reindex_from`），那是必要的。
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
    let src = body(6700);
    let mut d = Document::new(&src, LayoutParams::default());
    let n = d.line_count();
    let base = d.layout().lines[0].metrics.line_height;

    for visible in [100usize, 200] {
        // 先真的上报一遍，让状态进入稳态
        let first: Vec<(usize, usize, f32)> = (0..visible).map(|i| (i, 1, base)).collect();
        d.set_line_metrics_batch(&first);

        let rounds = 2000;
        let mut total = 0u128;
        for _ in 0..rounds {
            let t = Instant::now();
            let changed = d.set_line_metrics_batch(&first);
            total += t.elapsed().as_nanos();
            assert!(!changed, "稳态帧不该报「几何变了」，否则测量对象不对");
        }
        println!(
            "文档 {n} 行，一屏 {visible} 行全部未变：{}ns/帧（{:.1}µs）",
            total / rounds as u128,
            (total / rounds as u128) as f64 / 1000.0
        );
    }
}
