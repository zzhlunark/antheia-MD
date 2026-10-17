use std::time::Instant;

/// 标点按键代价 —— **交错重复**版。
///
/// 旧版 `punct_bench.rs` 有一个致命缺陷：它按固定顺序一个字符测完
/// 再测下一个，而测出来的耗时**单调下降**（308→382→286→264→246→
/// 202→193→179…）。那是进程预热（分配器热页、大 Vec 的 page fault
/// 分摊、CPU 提频），不是字符效应。据此得出的「`，` `。` 比别的标点
/// 慢」是**假象**。
///
/// 这里改成：所有字符**交错**测多轮，任何残留的顺序效应都会摊平，
/// 剩下的才是字符本身的差异。
use antheia_doc::{Document, Selection};
use antheia_layout::LayoutParams;

fn body(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        s.push_str(&format!("第 {i} 段正文若干，普通的一段话。\n\n"));
    }
    s
}

fn main() {
    let src = body(6000);
    let at = src.len() / 2;
    let chars = [
        ("汉字", "字"),
        ("逗号", "，"),
        ("句号", "。"),
        ("叹号", "！"),
        ("分号", "；"),
        ("冒号", "："),
        ("引号", "“"),
        ("括号", "（"),
        ("破折号", "—"),
        ("省略号", "…"),
    ];
    println!("文档 {} 行", src.lines().count());

    // 每个字符独立一份文档；每轮把所有字符插一遍、删一遍。
    let rounds = 60;
    let mut docs: Vec<(Document, u128, usize)> = chars
        .iter()
        .map(|_| {
            let mut d = Document::new(&src, LayoutParams::default());
            d.set_selection_raw(Selection::caret(at));
            (d, 0u128, 0usize)
        })
        .collect();

    // 先空跑几轮把预热单独消化掉，不计入结果
    for _ in 0..10 {
        for (i, (d, _, _)) in docs.iter_mut().enumerate() {
            d.set_selection_raw(Selection::caret(at));
            d.insert(chars[i].1);
            d.delete_backward();
        }
    }

    for _ in 0..rounds {
        for (i, (d, total, ok)) in docs.iter_mut().enumerate() {
            d.set_selection_raw(Selection::caret(at));
            let t = Instant::now();
            d.insert(chars[i].1);
            *total += t.elapsed().as_micros();
            d.delete_backward();
            *ok += 1;
        }
    }

    println!();
    for (i, (_, total, ok)) in docs.iter().enumerate() {
        println!("{:<8} {}µs", chars[i].0, total / *ok as u128);
    }
}
