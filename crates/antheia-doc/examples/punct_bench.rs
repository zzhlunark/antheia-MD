use std::time::Instant;

/// 分别测「惰性字符」与「非惰性标点」的按键代价。
///
/// 动机：用户报「打标点符号光标会停顿一会」。`is_inert` 只放行
/// 字母/数字/空格和 `.` `,` `、` `。` `，` —— 其余字符一律
/// 退化成全量重解析。中文输入里 `！？；：` 这类是常用标点，
/// 于是每次打标点都要走全量。
///
/// 这个 bench 把两种情况分开测，看差距到底有多大。
use antheia_doc::{Document, Selection};
use antheia_layout::LayoutParams;

fn body(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        s.push_str(&format!("第 {i} 段正文若干，普通的一段话。\n\n"));
    }
    s
}

fn time_insert(label: &str, base: &str, at: usize, ch: &str) {
    // 每次都在同一份干净的文档上测，避免前一次的编辑影响后一次
    let mut d = Document::new(base, LayoutParams::default());
    d.set_selection_raw(Selection::caret(at));
    let rounds = 200;
    let mut total = 0u128;
    for _ in 0..rounds {
        let t = Instant::now();
        d.set_selection_raw(Selection::caret(at));
        d.insert(ch);
        total += t.elapsed().as_micros();
        d.delete_backward();
    }
    println!("{label:<20} {}µs", total / rounds as u128);
}

fn main() {
    let src = body(6000); // 约 20000 行
    // 中间某一行正文里的位置
    let at = src.len() / 2;
    println!("文档 {} 行", src.lines().count());
    println!();
    time_insert("惰性 汉字", &src, at, "字");
    time_insert("惰性 逗号", &src, at, "，");
    time_insert("惰性 句号", &src, at, "。");
    println!();
    time_insert("非惰性 叹号", &src, at, "！");
    time_insert("非惰性 问号", &src, at, "？");
    time_insert("非惰性 分号", &src, at, "；");
    time_insert("非惰性 冒号", &src, at, "：");
    time_insert("非惰性 引号", &src, at, "“");
    time_insert("非惰性 括号", &src, at, "（");
    time_insert("非惰性 破折号", &src, at, "—");
    time_insert("非惰性 省略号", &src, at, "…");
}
