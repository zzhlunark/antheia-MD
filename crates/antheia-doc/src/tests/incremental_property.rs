//! 性质测试：随机编辑后增量排版与全量重建一致。
//!
//! `Document::rebuild` / `rebuild_markers` 走的是增量路径。增量复用判据
//! 写错**不会崩**，只会让光标与命中测试静悄悄地错位 —— 长文档里才出现，
//! 极难复现。所以这里用随机编辑把「走增量」和「清缓存全量」逐字段对拍。

use super::*;

/// 全量参考实现：绕过一切缓存，从当前文本重新排一遍。
fn reference(d: &Document) -> Layout {
    let text = d.text();
    let doc = antheia_markdown::parse(&text);
    // **必须传 `caret_line`**：生产路径（含增量）都按光标行算 marker
    // 可见性，参考实现漏了它就会在「增量 = X / 全量 = Y」上炸 ——
    // 那不是实现的 bug，是这份参考没跟上。这类测试的价值全在于
    // 两边严格等价，所以这里要与生产逐字对齐。
    antheia_layout::layout_document_with_caret(
        &text,
        &doc,
        &d.params,
        d.active_block(),
        d.show_all_markers,
        d.caret_line(),
    )
}

/// 确定性伪随机（xorshift64）—— 不引 `rand`，失败可复现。
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

/// 覆盖全部排版分支，外加几个**跨块依赖**的样本（链接引用定义）。
const SNIPPETS: &[&str] = &[
    "## 小节标题\n",
    "\n",
    "正文一段，含中文与 English mixed text。\n",
    "- 列表项\n",
    "  - 嵌套项\n",
    "> 引用\n",
    "| a | b |\n| --- | ---: |\n| 1 | 2 |\n",
    "```rust\nlet x = 1;\n```\n",
    "~~~\ncode\n~~~\n",
    "$$\nx^2\n$$\n",
    "---\n",
    "**粗体** 与 *斜体* 与 `code`\n",
    "[链接](http://x)\n",
    "[a]: http://example.com\n",
    "见 [a] 与 ![img](p.png)\n",
    "- [ ] 待办\n- [x] 完成\n",
    "1. 有序\n2. 列表\n",
    "纯文本",
];

/// 逐字段比对。断言消息只打印**第一处差异** —— 整份快照没法读。
fn assert_same(step: usize, what: &str, got: &Layout, want: &Layout) {
    assert_eq!(got.src_len, want.src_len, "step {step} {what}: src_len");
    assert_eq!(
        got.lines.len(),
        want.lines.len(),
        "step {step} {what}: 行数"
    );
    if got.units != want.units {
        let i = got
            .units
            .iter()
            .zip(want.units.iter())
            .position(|(a, b)| a != b);
        let detail = i
            .map(|i| {
                format!(
                    "第 {i} 个单元\n  增量 = {:?}\n  全量 = {:?}",
                    got.units.get(i),
                    want.units.get(i)
                )
            })
            .unwrap_or_else(|| format!("单元个数 {} vs {}", got.units.len(), want.units.len()));
        panic!("step {step} {what}: 单元表不一致\n{detail}");
    }
    for (i, (a, b)) in got.lines.iter().zip(want.lines.iter()).enumerate() {
        assert_eq!(
            a, b,
            "step {step} {what}: 第 {i} 行不一致\n  增量 = {a:?}\n  全量 = {b:?}"
        );
    }
}

/// 120 步随机编辑 + 随机移动光标，每一步都与全量对拍。
#[test]
fn incremental_matches_full_after_random_edits() {
    let mut d = Document::new("", LayoutParams::default());
    let mut rng = Rng(0x1234_5678_9abc_def0);

    for step in 0..120 {
        // ── 随机插入 ──
        let ins = SNIPPETS[rng.below(SNIPPETS.len())];
        let chars = d.rope().len_chars();
        let at = d.rope().char_to_byte(rng.below(chars + 1));
        d.replace(at, at, ins);
        let got = d.layout().clone();
        assert_same(step, "插入后", &got, &reference(&d));

        // ── 随机删除 ──
        let chars = d.rope().len_chars();
        if chars > 1 {
            let c0 = rng.below(chars);
            let len = 1 + rng.below((chars - c0).min(16));
            let s = d.rope().char_to_byte(c0);
            let e = d.rope().char_to_byte(c0 + len);
            d.replace(s, e, "");
            let got = d.layout().clone();
            assert_same(step, "删除后", &got, &reference(&d));
        }

        // ── 随机移动光标（走 relayout_markers）──
        let chars = d.rope().len_chars();
        let at = d.rope().char_to_byte(rng.below(chars + 1));
        d.set_selection(Selection::caret(at));
        let got = d.layout().clone();
        assert_same(step, "移动光标后", &got, &reference(&d));
    }
}

/// 编辑发生在**文档开头**：尾部整体平移，仍然必须与全量相同。
#[test]
fn edits_at_the_very_start_shift_the_tail_correctly() {
    let mut text = String::new();
    for i in 0..30 {
        text.push_str(&format!("## H{i}\n\n第 {i} 段。\n\n"));
    }
    let mut d = Document::new(&text, LayoutParams::default());
    for (i, ins) in ["x", "## 新标题\n", "\n\n", "- 项\n", "`c`"]
        .iter()
        .enumerate()
    {
        d.replace(0, 0, ins);
        let got = d.layout().clone();
        assert_same(i, "文首插入", &got, &reference(&d));
    }
}

/// 末尾编辑 + 删除到空文档，边界情况。
#[test]
fn edits_at_the_end_and_down_to_empty() {
    let mut d = Document::new("a\n\nb\n", LayoutParams::default());
    let end = d.len();
    d.replace(end, end, "尾\n");
    assert_same(0, "文末插入", &d.layout().clone(), &reference(&d));

    for step in 1..8 {
        let len = d.len();
        if len == 0 {
            break;
        }
        d.replace(0, len, "");
        assert_same(step, "清空", &d.layout().clone(), &reference(&d));
    }
}
