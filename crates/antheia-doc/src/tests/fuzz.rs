//! 编辑引擎的确定性随机回归：中英文 / emoji / 换行 / 表格行混打，
//! 随机落点（含非字符边界的字节偏移）插入、删除、退格、撤销、重做。
//!
//! 不变量：
//! - rope 与对外文本同一份（`text()` / `source()` / `rope()`）；
//! - 选区两端永远在字符边界上、不越过文末；
//! - 每一步编辑后，增量重建的行划分与从头构建的文档一致（增量等价）；
//! - 撤销逐步回到**逐字节**相同的旧文本，重做逐步重放。
//!
//! 种子固定，失败可复现；不引新依赖，xorshift 足够。

use antheia_layout::LayoutParams;

use crate::{Document, Selection};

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
        (self.next() % n as u64) as usize
    }
}

const PIECES: &[&str] = &[
    "a", "Hello ", "中文", "，", "。", "😀", "👨‍👩‍👧", "é", "\n", "\n\n",
    "# ", "- ", "> ", "**粗**", "`码`", "$x$", "[链](u)",
    "| 甲 | 乙 |\n| --- | --- |\n| 丙 | 😀 |\n", "| 子 | 丑 |\n", "```\n代码\n```\n",
];

fn check(doc: &Document, step: usize, what: &str) {
    let text = doc.text();
    assert_eq!(doc.rope().to_string(), text, "#{step} {what}：rope 与 text 不一致");
    assert_eq!(doc.source(), text, "#{step} {what}：source 与 text 不一致");
    let sel = doc.selection();
    for (name, off) in [("anchor", sel.anchor), ("head", sel.head)] {
        assert!(off <= text.len(), "#{step} {what}：{name}={off} 越过文末 {}", text.len());
        assert!(text.is_char_boundary(off), "#{step} {what}：{name}={off} 不在字符边界 {text:?}");
    }
    let mut fresh = Document::new(&text, LayoutParams::default());
    fresh.set_selection_raw(sel);
    let lines = |d: &Document| -> Vec<_> {
        d.layout().lines.iter().map(|l| (l.src.clone(), l.text.clone())).collect()
    };
    assert_eq!(lines(doc), lines(&fresh), "#{step} {what}：增量重建与从头构建不一致 {text:?} sel={sel:?}");
}

#[test]
fn random_edits_keep_rope_selection_and_undo_history_consistent() {
    // 3000 步：种子 23 / 34 / 46 / 54 / 58 的分歧都在第 1000 步之后
    //（紧贴表格的段落改成表格行、段落末行与下一块合成表格）。
    for seed in (1..=60u64).map(|i| i.wrapping_mul(0x9E37_79B9_7F4A_7C15)) {
        let mut rng = Rng(seed);
        let mut doc = Document::new("开头 start\n\n| 列 | 行 |\n| --- | --- |\n| 一 | 二 |\n", LayoutParams::default());
        // 每个可撤销步骤之前的文本；撤销后应逐字节回到栈顶。
        let mut history: Vec<String> = Vec::new();
        let mut future: Vec<String> = Vec::new();
        for step in 0..3000 {
            let before = doc.text();
            // 随机字节落点：故意不对齐字符边界，由文档自己吸附。
            let len = doc.len();
            let a = rng.below(len + 1);
            let b = rng.below(len + 1);
            // 每次编辑单独成一步撤销（真机上由光标移动 / 停顿断开合并）。
            doc.break_undo_group();
            let what = match rng.below(9) {
                0..=2 => {
                    doc.set_selection_raw(Selection::caret(a));
                    doc.insert(PIECES[rng.below(PIECES.len())]);
                    "insert"
                }
                3 => {
                    doc.set_selection_raw(Selection { anchor: a, head: b });
                    doc.insert(PIECES[rng.below(PIECES.len())]);
                    "replace"
                }
                4 => {
                    doc.set_selection_raw(Selection::caret(a));
                    doc.delete_backward();
                    "backspace"
                }
                5 => {
                    doc.set_selection_raw(Selection::caret(a));
                    doc.delete_forward();
                    "delete"
                }
                6 => {
                    let (s, e) = (doc.floor_boundary(a.min(b)), doc.floor_boundary(a.max(b)));
                    doc.delete_text(s..e);
                    "delete_text"
                }
                7 => {
                    if let Some(prev) = history.pop() {
                        assert!(doc.undo(), "#{step}：有历史却撤销失败");
                        assert_eq!(doc.text(), prev, "#{step}：撤销没有逐字节回到旧文本");
                        future.push(before.clone());
                    }
                    "undo"
                }
                _ => {
                    if let Some(next) = future.pop() {
                        assert!(doc.redo(), "#{step}：有重做历史却重做失败");
                        assert_eq!(doc.text(), next, "#{step}：重做没有重放到撤销前");
                        history.push(before.clone());
                    }
                    "redo"
                }
            };
            if !matches!(what, "undo" | "redo") && doc.text() != before {
                history.push(before);
                future.clear();
            }
            check(&doc, step, what);
        }
        // 撤销栈只留最近 MAX_UNDO 步，更早的历史本来就撤不回去；没到上限时
        // 栈深必须与这里记的步数一一对应。
        if history.len() < super::MAX_UNDO {
            assert_eq!(doc.undo_depth(), history.len(), "撤销栈深与编辑步数不符");
        }
        let keep = history.len().saturating_sub(doc.undo_depth());
        history.drain(..keep);
        while let Some(prev) = history.pop() {
            assert!(doc.undo());
            assert_eq!(doc.text(), prev, "收尾撤销没有逐字节回到旧文本");
        }
    }
}
