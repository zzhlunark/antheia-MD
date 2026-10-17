use std::time::Instant;

/// **IME 组字 / 上屏路径**的按键代价。
///
/// 用户报的是「光标会等我打完之后，停顿一会才继续往下走」——
/// 这个描述指向的**不是**插入本身慢，而是上屏那一下的
/// `doc.replace(r.start, r.end, text)`：`r` 是整个组字区间，
/// 替换掉的是**一整段拼音**，`old_end` 落在块内部偏后处。
///
/// 这与「在句中插一个汉字」有两个关键差别，都会让增量路径失效：
///
/// 1. **`old_end` 离块尾很近**。判据 6 要求编辑严格在块内部；
///    拼音越长，`old_end` 越贴近块尾 —— 一旦拼音就是整段，`old_end`
///    就等于 `b.src.end`，判据 5 或 6 直接失败，退回全量 2300µs。
/// 2. **`new` 远比 `old` 短**（`"nihao"` → `。`），delta 是负的，
///    平移方向和量都跟插字不同。
///
/// 所以这个 bench 测的不是「打标点多慢」，而是
/// **「一段拼音换成单个标点」多慢** —— 那才是上屏的真实形状。
use antheia_doc::{Document, Selection};
use antheia_layout::LayoutParams;

fn body(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        s.push_str(&format!("第 {i} 段正文若干，普通的一段话，长度差不多。\n\n"));
    }
    s
}

fn main() {
    for (label, lines) in [("12k 行", 4000usize), ("20k 行", 6700)] {
        let src = body(lines);

        for (tag, pinyin, out) in [
            ("短拼音 1 字母", "n", "。"),
            ("常见 3 字母", "nih", "。"),
            ("常见 5 字母", "nihao", "，"),
            ("长拼音 8 字母", "nihao ma", "！"),
        ] {
            // `src.len()/2` 可能落在字符中间，会让 byte_slice panic
            let at = src
                .char_indices()
                .nth(src.chars().count() / 2)
                .unwrap()
                .0;
            // 真实序列：先插整段拼音（组字），再把它换成标点（上屏）
            let mut d = Document::new(&src, LayoutParams::default());
            d.set_selection_raw(Selection::caret(at));
            d.insert(pinyin);
            let s1 = d.stats();

            d.set_selection_raw(Selection::caret(at + pinyin.len()));
            let t = Instant::now();
            d.replace(at, at + pinyin.len(), out);
            let us = t.elapsed().as_micros();
            let s2 = d.stats();

            println!(
                "{label:<8} {tag:<14} 组字插入 {:>4}µs → 上屏替换 {:>6}µs（parse {:>6} / plan {:>4} / reindex {:>4}）",
                s1.parse_us, us, s2.parse_us, s2.plan_us, s2.reindex_us
            );
        }
        println!();
    }
}
