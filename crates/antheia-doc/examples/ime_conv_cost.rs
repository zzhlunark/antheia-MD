use std::time::Instant;
use ropey::Rope;

/// IME 换算的两个实现对比：旧（线性扫 rope）vs 新（ropey 树查找）。
///
/// 为什么在 `antheia-doc` 而不是 `antheia-app`：真正的
/// `byte_to_utf16` / `utf16_to_byte` 定义在 `antheia-app` 的**私有**
/// `mod editor` 里，而 `antheia-app` 是 binary crate，example 访问不到
/// crate 根。早先我试过在 `main.rs` 重新导出，走不通。
///
/// 算法等价性由 `antheia-app` 的差分测试
/// `utf16_conversion_matches_the_linear_scan_reference` 逐点钉住，
/// 所以这里只比速度。
///
/// ⚠️ 测量方式上的教训（连错了三轮，都是**假快**）：
///
/// 1. 循环内 `black_box` 调用、循环外累加 → 编译器看出结果没人用，
///    整段删掉，报 0µs
/// 2. 把耗时本身 black_box → 累加器被化简，还是 0µs
/// 3. 输入是常量、函数是纯函数 → 结果被提到循环外，仍然 0µs
///
/// 现在改成：**每轮换一个不同的输入**（在 rope 上真实插入删除），
/// 并且把每轮的耗时存进一个真的会打印出来的 Vec。这样编译器没有任何
/// 可化简的空间。
fn body(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        s.push_str(&format!("第 {i} 段正文若干，普通的一段话，长度差不多。\n\n"));
    }
    s
}

fn old_byte_to_utf16(rope: &Rope, byte: usize) -> usize {
    rope.byte_slice(..byte.min(rope.len_bytes()))
        .chars()
        .map(char::len_utf16)
        .sum()
}
fn old_utf16_to_byte(rope: &Rope, unit: usize) -> usize {
    let mut remaining = unit;
    let mut byte = 0usize;
    for ch in rope.chars() {
        let n = ch.len_utf16();
        if remaining < n {
            break;
        }
        remaining -= n;
        byte += ch.len_utf8();
    }
    byte.min(rope.len_bytes())
}

fn main() {
    for (label, lines) in [("6k 行", 2000usize), ("12k 行", 4000), ("20k 行", 6700)] {
        let src = body(lines);
        let rounds = 400usize;

        // 每轮 rope 内容都不同（真的插入/删除），输入无法被常量折叠
        let mut rope = Rope::from(src.as_str());
        let base = src.char_indices().nth(src.chars().count() / 2).unwrap().0;
        let cats = rope.byte_to_char(base);

        let mut old_b = Vec::with_capacity(rounds);
        let mut old_u = Vec::with_capacity(rounds);
        let mut new_b = Vec::with_capacity(rounds);
        let mut new_u = Vec::with_capacity(rounds);
        for i in 0..rounds {
            // 插入一个随轮次变化的字符，rope 结构随之改变
            let ch = ['a', 'b', 'c', 'd'][i % 4];
            let ch: String = ch.into();
            rope.insert(cats, &ch);
            let at = rope.char_to_byte(cats);

            let s = Instant::now();
            let u = old_byte_to_utf16(&rope, at);
            old_b.push(s.elapsed().as_nanos());

            let s = Instant::now();
            let b = old_utf16_to_byte(&rope, u / 2);
            old_u.push(s.elapsed().as_nanos());

            let s = Instant::now();
            let cch = rope.byte_to_char(at);
            let nu = rope.char_to_utf16_cu(cch);
            new_b.push(s.elapsed().as_nanos());

            let s = Instant::now();
            let nch = rope.utf16_cu_to_char((nu / 2).min(rope.len_utf16_cu()));
            let nb = rope.char_to_byte(nch.min(rope.len_chars()));
            new_u.push(s.elapsed().as_nanos());

            // 新旧结果必须一致，否则测的是两个不同的东西
            assert_eq!(u, nu, "byte_to_utf16 不一致");
            assert_eq!(b, nb, "utf16_to_byte 不一致");

            rope.remove(cats..cats + 1);
        }

        let avg = |v: &[u128]| v.iter().sum::<u128>() / v.len() as u128;
        println!(
            "{label:<8} byte→utf16  旧 {:>6}µs → 新 {:>4}ns   |   utf16→byte  旧 {:>6}µs → 新 {:>4}ns",
            avg(&old_b) / 1000,
            avg(&new_b),
            avg(&old_u) / 1000,
            avg(&new_u)
        );
        println!(
            "          单次组字更新 旧 {:>6}µs → 新 {:>4}ns（快 {} 倍）",
            (avg(&old_b) + avg(&old_u)) / 1000,
            avg(&new_b) + avg(&new_u),
            (avg(&old_b) + avg(&old_u)) / (avg(&new_b) + avg(&new_u)).max(1)
        );
    }
}
