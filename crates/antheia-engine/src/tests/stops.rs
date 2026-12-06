//! 落点：光标不进列表序号、引用标记、列表里的空行；幽灵段落来回不留痕迹。随机按键检查不变量。

use super::*;

#[test]
fn caret_never_enters_list_markers() {
    let t = "14. a\n15. b\n16. c\n17. d";
    let at = t.find("15. b").unwrap() + 5;
    let mut e = open(t, at);
    e.enter(false);
    e.enter(false);
    let p = e.phantom().unwrap();
    e.move_horizontal(true, Step::Char, false);
    assert_eq!(e.buffer().selection().head, p + 4, "从断口往右直接到下一项的字前");
    // 往左回到行首外框时落到上一行末尾。
    e.move_horizontal(false, Step::Char, false);
    assert_eq!(e.buffer().selection().head, p - 1);
    let mut e = open("> 引用\n> 第二行", 0);
    assert_eq!(e.buffer().selection().head, 2, "打开时光标也不在 `>` 上");
    e.set_selection(text::Selection::caret("> 引用\n".len()));
    assert_eq!(e.buffer().selection().head, "> 引用\n> ".len());
}

#[test]
fn blank_lines_after_a_list_are_stops() {
    let t = "- [ ] 甲\n- [ ] 乙\n\n\n\n## 标题";
    let gap = t.find("\n\n").unwrap() + 1;
    let mut e = open(t, gap);
    assert_eq!(e.buffer().selection().head, gap, "列表后面的空行能停");
    e.move_horizontal(true, Step::Char, false);
    assert_eq!(e.buffer().selection().head, gap + 1);
    // 列表中间的空行（松散列表）仍然跳过。
    let t = "- 甲\n\n- 乙";
    let e = open(t, t.find("\n\n").unwrap() + 1);
    assert_ne!(e.buffer().selection().head, t.find("\n\n").unwrap() + 1);
}

#[test]
fn emptying_the_paragraph_between_lists_goes_back_to_phantom() {
    let t = "14. a\n15. b\n16. c\n17. d";
    let at = t.find("15. b").unwrap() + 5;
    let mut e = open(t, at);
    e.enter(false);
    e.enter(false);
    e.insert_text("中");
    assert!(e.buffer().text().contains("\n\n中\n\n16. c"), "{:?}", e.buffer().text());
    e.backspace();
    relayout(&mut e);
    assert_eq!(e.buffer().text(), t, "删空之后原文回到原样，不留空行");
    assert!(e.phantom().is_some(), "仍停在断口上");
    e.backspace();
    assert_eq!(e.phantom(), None);
    // Delete 也一样。
    let mut e = open(t, at);
    e.enter(false);
    e.enter(false);
    e.delete_forward();
    assert_eq!(e.phantom(), None);
    assert_eq!(e.buffer().text(), t);
    assert_eq!(e.buffer().selection().head, t.find("16. c").unwrap() + 4);
}

/// 排出来的正文里有没有露出列表序号的原文（`16. 文字`）。画出来的编号本身是单独的 `16.`；
/// 按 Markdown 本来就是段落文字的（`乙\n3. 丙` 里的续行）不算。
fn shows_list_number(e: &Engine) -> bool {
    let plain = format!("{:?}", e.parsed().blocks);
    e.laid().unwrap().blocks.iter().any(|(_, b)| {
        b.items.iter().any(|it| match it {
            typeset::Item::Text { text, .. } => {
                let t = text.trim();
                let d = t.bytes().take_while(u8::is_ascii_digit).count();
                d > 0 && matches!(t.as_bytes().get(d), Some(b'.' | b')')) && t.as_bytes().get(d + 1) == Some(&b' ') && t.get(..d + 2).is_some_and(|p| !plain.contains(p))
            }
            _ => false,
        })
    })
}

#[test]
fn random_keys_keep_invariants() {
    let docs = [
        "1. 甲\n2. 乙\n3. 丙\n4. 丁",
        "- a\n- b\n\n段落**粗体**和*斜*\n\n> 引用\n> 续行\n\n1. x\n   续\n2. y",
        "# 标题\n\n正文一行\n\n- [ ] 任务\n- [x] 完成\n\n```\ncode\n```\n\n尾段",
        "> 一\n> - 甲\n> - 乙\n>\n> 二\n\n- 外\n  - 内\n    - 更内\n- 外二",
        "10. 十\n11. 十一\n\n中间\n\n12. 十二",
    ];
    // 平时跑固定的种子；ANTHEIA_FUZZ_SEED 换种子、ANTHEIA_FUZZ_ROUNDS 加轮数，用来多找问题。
    let mut seed = std::env::var("ANTHEIA_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0x9E37_79B9_7F4A_7C15u64);
    let rounds = std::env::var("ANTHEIA_FUZZ_ROUNDS").ok().and_then(|s| s.parse().ok()).unwrap_or(300);
    let mut rand = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    for doc in docs {
        for round in 0..rounds {
            let start = rand(doc.len() as u64 + 1) as usize;
            let start = (0..=start).rev().find(|&i| doc.is_char_boundary(i)).unwrap();
            let mut e = open(doc, start);
            let mut log = Vec::new();
            for _ in 0..60 {
                let k = rand(18);
                log.push(k);
                step(&mut e, k);
                relayout(&mut e);
                let head = e.buffer().selection().head;
                assert!(e.is_stop(head), "光标不在落点上：{doc:?} 第 {round} 轮 {log:?} 文本 {:?} 光标 {head}", e.buffer().text());
                if shows_list_number(&e) {
                    dump(&e);
                    panic!("露出了列表序号：{doc:?} 起点 {start} {log:?} {:?}", e.buffer().text());
                }
                assert!(!e.buffer().text().contains("<strong>"), "{log:?}");
                if shows_quote_marker(&e) {
                    dump(&e);
                    panic!("露出了引用标记：{doc:?} 起点 {start} {log:?} {:?}", e.buffer().text());
                }
            }
            while e.undo().is_some() {}
            assert_eq!(e.buffer().text(), doc, "撤销到底回到原文：{log:?}");
        }
    }
}


/// 排出来的字里有没有以 `> ` 开头的（引用标记只画成竖条）。
fn shows_quote_marker(e: &Engine) -> bool {
    if format!("{:?}", e.parsed().blocks).contains("text: \">") {
        return false;
    }
    e.laid().unwrap().blocks.iter().any(|(_, b)| {
        b.items.iter().any(|it| matches!(it, typeset::Item::Text { text, .. } if text.starts_with("> ") || text.as_ref() == ">"))
    })
}

/// 出错时打出排好的每段字，方便看。
fn dump(e: &Engine) {
    let laid = e.laid().unwrap();
    eprintln!("{:?} 光标 {:?} 实时块 {:?}", e.buffer().text(), e.buffer().selection(), e.live_leaf().map(|l| l.leaf));
    for (i, (_, b)) in laid.blocks.iter().enumerate() {
        for it in &b.items {
            if let typeset::Item::Text { x, baseline, text, .. } = it {
                eprintln!("  y{} x{} {:?}", (laid.tops[i] + baseline) as i32, *x as i32, text);
            }
        }
    }
}

/// 随机测试里的一个按键。
fn step(e: &mut Engine, k: u64) {
    match k {
        0 => e.insert_text("中"),
        1 => e.insert_text("a"),
        2 | 3 => e.enter(false),
        4 | 5 => e.backspace(),
        6 => e.delete_forward(),
        7 => e.move_horizontal(true, Step::Char, false),
        8 => e.move_horizontal(false, Step::Char, false),
        9 | 16 => {
            relayout(e);
            e.move_vertical(k == 16, false, None);
        }
        10 => e.toggle_mark(crate::Mark::Strong),
        11 => e.insert_text("*"),
        12 => e.enter(true),
        13 | 17 => e.move_horizontal(k == 17, Step::Line, false),
        14 => e.insert_text(" "),
        _ => {
            e.undo();
        }
    }
}

/// 按随机测试报出来的起点和按键重放，打出每一步的原文。
#[allow(dead_code)]
fn replay(doc: &str, start: usize, keys: &[u64]) {
    let mut e = open(doc, start);
    for &k in keys {
        step(&mut e, k);
        relayout(&mut e);
        eprintln!("{k:>2} {:?} @{}", e.buffer().text(), e.buffer().selection().head);
    }
}

/// 只查不崩：表格、只有表格的文档、整篇全选这类容易出事的地方，加上选区操作随便按。
#[test]
fn random_keys_never_panic() {
    let docs = [
        "| a | b |\n|---|---|\n| 1 | 2 |",
        "| a | b |\n|---|---|\n| 1 | 2 |\n",
        "前\n\n| 甲 | 乙 |\n|:-|-:|\n| **1** | 2<br>3 |\n| 4 | 5 |\n\n后",
        "- a\n- b\n\n> 引用\n\n```\ncode\n```\n\n---\n\n尾",
        "",
    ];
    let mut seed = std::env::var("ANTHEIA_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0x2545_F491_4F6C_DD1Du64);
    let rounds = std::env::var("ANTHEIA_FUZZ_ROUNDS").ok().and_then(|s| s.parse().ok()).unwrap_or(200);
    let mut rand = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    for doc in docs {
        for _ in 0..rounds {
            let start = rand(doc.len() as u64 + 1) as usize;
            let start = (0..=start).rev().find(|&i| doc.is_char_boundary(i)).unwrap();
            let mut e = open(doc, start);
            for _ in 0..40 {
                match rand(24) {
                    18 => e.select_all(),
                    19 => e.move_horizontal(true, Step::Char, true),
                    20 => {
                        relayout(&mut e);
                        e.move_vertical(true, true, None);
                    }
                    21 => e.move_horizontal(false, Step::Word, true),
                    22 => e.insert_text("x|y"),
                    23 => e.toggle_mark(crate::Mark::Emphasis),
                    k => step(&mut e, k),
                }
                relayout(&mut e);
                let _ = e.doomed_rows();
            }
            let text = e.buffer().text();
            while e.undo().is_some() {}
            assert_eq!(e.buffer().text(), doc, "撤销到底回到原文，最后是 {text:?}");
        }
    }
}

