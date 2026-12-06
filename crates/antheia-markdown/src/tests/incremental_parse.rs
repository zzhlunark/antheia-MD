//! 增量解析：随机编辑后与全量解析结构 + 行内一致。

use super::*;

/// 确定性的小 PRNG（xorshift64*）。不引第三方 crate ——
/// 测试必须在任何机器上复现同一串编辑，否则「偶发红」没法查。
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

/// 造一篇「什么都有」的文档。增量判据的每一条在这里都有反例：
/// 引用定义（`]:`）、围栏、HTML、列表、引用、表格。
fn fixture() -> String {
    let mut s = String::new();
    s.push_str("# 标题一\n\n");
    s.push_str("第一段正文，带**粗体**和 `代码` 还有 [链接](https://a.b)。\n\n");
    s.push_str("- 列表项甲\n- 列表项乙\n  - 嵌套项\n\n");
    s.push_str("> 引用第一行\n> 引用第二行\n\n");
    s.push_str("| 列 A | 列 B |\n| --- | ---: |\n| 1 | 2 |\n\n");
    s.push_str("```rust\nfn main() {}\n```\n\n");
    s.push_str("## 标题二\n\n");
    s.push_str("最后一段。\n");
    s
}

/// 把一次编辑作用到文本上，同时给出对应的 `Edit`。
fn apply(text: &str, start: usize, end: usize, new: &str) -> (String, Edit) {
    let mut s = String::with_capacity(text.len() + new.len());
    s.push_str(&text[..start]);
    s.push_str(new);
    s.push_str(&text[end..]);
    (
        s,
        Edit {
            start,
            old_end: end,
            new_end: start + new.len(),
        },
    )
}

/// **门禁测试**：随机编辑下，只要 `parse_incremental` 敢返回 `Some`，
/// 结果就必须与全量 `parse` 完全相同。
///
/// 这是增量重解析唯一的保护网。判据放宽一点点 —— 允许跨块、允许增删
/// 换行、忘了查引用定义、忘了自检块的类型 —— 这里立刻就会红。
///
/// 编辑里**故意**掺了 `\n` / `#` / `]` / `|` / `` ` `` / `>`，
/// 就是为了往判据的边界上撞。
#[test]
fn incremental_parse_never_disagrees_with_full_parse() {
    let mut rng = Rng(0x1234_5678_9abc_def0);
    let mut text = fixture();
    let mut doc = parse(&text);
    let (mut accepted, mut total) = (0usize, 0usize);

    for _ in 0..4000 {
        let n = text.len();
        let mut a = rng.below(n + 1);
        while !text.is_char_boundary(a) {
            a += 1;
        }
        let mut b = a + rng.below((n - a).min(6) + 1);
        while !text.is_char_boundary(b) {
            b += 1;
        }

        let new: String = match rng.below(8) {
            0 => "\n".into(),
            1 => "#".into(),
            2 => "]".into(),
            3 => "|".into(),
            4 => "`".into(),
            5 => ">".into(),
            6 => String::new(), // 纯删除
            _ => ["字", "a", " ", "1", "-", "*"][rng.below(6)].to_string(),
        };

        let (new_text, edit) = apply(&text, a, b, &new);
        let full = parse(&new_text);
        total += 1;
        if let Some((inc, _)) = parse_incremental(&new_text, doc.clone(), &edit, &edit.prev_from(&text)) {
            accepted += 1;
            assert_eq!(
                inc, full,
                "增量重解析与全量不一致！\ntext={new_text:?}\nedit={edit:?}"
            );
        }
        text = new_text;
        doc = full;
    }

    // 判据不能是「一律拒绝」—— 那样这条测试等于没测。
    assert!(
        accepted > 100,
        "接受率过低：{accepted}/{total}，增量判据可能过严到失效"
    );
}

/// 结构变了就必须**拒绝**，不能靠运气蒙对。
#[test]
fn structural_edits_are_rejected() {
    let text = "# h\n\npara\n\n- item\n";
    let doc = parse(text);

    // 在段落里敲一个字：应当接受
    let (t, e) = apply(text, 8, 8, "字");
    assert!(
        parse_incremental(&t, doc.clone(), &e, &&e.prev_from(text)).is_some(),
        "普通打字不该被拒"
    );

    // 敲换行：可能拆块，必须拒绝
    let (t, e) = apply(text, 8, 8, "\n");
    assert!(
        parse_incremental(&t, doc.clone(), &e, &&e.prev_from(text)).is_none(),
        "插入换行必须走全量"
    );

    // 在空行上敲字：会把两个块并起来，必须拒绝
    let (t, e) = apply(text, 4, 4, "x");
    assert!(
        parse_incremental(&t, doc.clone(), &e, &&e.prev_from(text)).is_none(),
        "并块必须走全量"
    );

    // 文档里有引用定义时，一律不做增量
    let with_ref = "para\n\n[a]: https://x\n";
    let d2 = parse(with_ref);
    let (t, e) = apply(with_ref, 2, 2, "字");
    assert!(
        parse_incremental(&t, d2, &e, &&e.prev_from(with_ref)).is_none(),
        "有引用定义必须走全量"
    );
}

/// 返回的「脏块下标」必须**真的**是那一个。
///
/// 排版层拿它跳过其余单元的哈希 —— 报错了不是变慢，是**静默排错**：
/// 没变的单元会被原样沿用，屏幕上就停在旧内容上。
#[test]
fn dirty_index_points_at_the_edited_block() {
    let text = "# h\n\npara\n\n## h2\n\nlast\n";
    let doc = parse(text);

    // 在 `## h2` 那一块里敲一个字
    let at = text.find("h2").unwrap() + 2;
    let (t, e) = apply(text, at, at, "字");
    let (inc, dirty) = parse_incremental(&t, doc.clone(), &e, &&e.prev_from(text)).expect("普通打字应当接受");
    assert_eq!(inc, parse(&t), "结果必须与全量一致");
    let got = &t[inc.blocks[dirty.index].src.clone()];
    assert!(got.starts_with("## h2"), "脏块应当是 `## h2`，实际 {got:?}");
    assert_eq!(dirty.start, at);
    assert_eq!(dirty.new_end, at + 3);

    // 换到第一块里敲，脏块下标也要跟着变
    let (t2, e2) = apply(text, 2, 2, "字");
    let (inc2, dirty2) =
        parse_incremental(&t2, doc.clone(), &e2, &&e2.prev_from(text)).expect("普通打字应当接受");
    assert_eq!(inc2, parse(&t2), "结果必须与全量一致");
    let got2 = &t2[inc2.blocks[dirty2.index].src.clone()];
    assert!(got2.starts_with('#'), "脏块应当是那个标题，实际 {got2:?}");
    assert_ne!(dirty.index, dirty2.index, "两处编辑的脏块下标不该相同");
}
