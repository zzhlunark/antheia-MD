//! IME 组字与输入范围换算（UTF-16 ↔ 字节、组字区）的单元测试。

use super::*;
use antheia_layout::LayoutParams;

fn doc(text: &str) -> Document {
    Document::new(text, LayoutParams::default())
}

/// ASCII：BMP 内，每个字符 1 个 UTF-16 code unit
#[test]
fn utf16_ascii_is_one_unit_per_byte() {
    let d = doc("hello");
    for (byte, _) in "hello".char_indices() {
        assert_eq!(
            byte_to_utf16(&d, byte),
            byte,
            "ASCII 下字节数就是 UTF-16 长度"
        );
    }
    assert_eq!(byte_to_utf16(&d, 5), 5);
    // 越界要钳住，不能 panic（IME 会传奇怪的值）
    assert_eq!(byte_to_utf16(&d, 99), 5);
}

/// 简体中文汉字：BMP 内，**1 字节 = 3 code unit**
#[test]
fn utf16_cjk_is_one_unit_per_char() {
    let d = doc("你好");
    assert_eq!(byte_to_utf16(&d, 0), 0);
    assert_eq!(byte_to_utf16(&d, 3), 1);
    assert_eq!(byte_to_utf16(&d, 6), 2);
    assert_eq!(utf16_to_byte(&d, 1), 3);
    assert_eq!(utf16_to_byte(&d, 2), 6);
}

/// emoji：不在 BMP，占**一对代理项** = 2 个 UTF-16 code unit，但 4 字节
#[test]
fn utf16_emoji_is_a_surrogate_pair() {
    let d = doc("a😀b");
    assert_eq!(byte_to_utf16(&d, 0), 0); // a
    assert_eq!(byte_to_utf16(&d, 1), 1); // 代理项高位
    assert_eq!(byte_to_utf16(&d, 5), 3); // 😀 占 2 个 unit → b 之前是 3
    assert_eq!(byte_to_utf16(&d, 6), 4);
    // 反向：unit 落在代理项**中间**时，钳到该字符的起点
    // （不劈开 emoji —— 半个代理项不是合法文本）
    assert_eq!(utf16_to_byte(&d, 1), 1);
    assert_eq!(utf16_to_byte(&d, 2), 1);
    assert_eq!(utf16_to_byte(&d, 3), 5, "代理项对之后就是 b");
}

/// **新旧实现对拍**：新实现走 ropey 的树查找，旧的走线性扫描。
/// 两个在所有字符边界上必须给出同一个答案 —— 错一个，IME 的光标
/// 就会偏，而那种偏移在界面上很难和「输入法自己错了」区分开。
///
/// 这条测试是 `byte_to_utf16` 改成 O(log n) 的**唯一**安全依据：
/// 它把「看着对」变成「逐点相等」。
#[test]
fn utf16_conversion_matches_the_linear_scan_reference() {
    // 覆盖：ASCII / CJK / emoji（代理对）/ 组合重音 / 高平面
    let text = "a你😀e\u{0301}🙂z";
    let d = doc(text);
    let rope = d.rope();

    // 参考实现 = 优化前那份，逐字符数
    fn ref_byte_to_utf16(rope: &ropey::Rope, byte: usize) -> usize {
        rope.byte_slice(..byte.min(rope.len_bytes()))
            .chars()
            .map(char::len_utf16)
            .sum()
    }
    fn ref_utf16_to_byte(rope: &ropey::Rope, unit: usize) -> usize {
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

    // 每个字符边界
    let mut boundaries: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    boundaries.push(text.len());
    for b in &boundaries {
        assert_eq!(
            byte_to_utf16(&d, *b),
            ref_byte_to_utf16(rope, *b),
            "byte={b} 处两个实现不一致"
        );
    }

    // 每个 UTF-16 code unit（含代理对中间位）
    for u in 0..=text.chars().map(char::len_utf16).sum::<usize>() {
        assert_eq!(
            utf16_to_byte(&d, u),
            ref_utf16_to_byte(rope, u),
            "utf16 unit={u} 处两个实现不一致"
        );
    }

    // 越界值也必须一致（IME 真会传越界的区间）
    for b in [text.len() + 1, text.len() * 2, usize::MAX] {
        assert_eq!(
            byte_to_utf16(&d, b),
            ref_byte_to_utf16(rope, b),
            "越界 byte={b} 不一致"
        );
    }
    for u in [text.chars().count() + 1, 999, usize::MAX] {
        assert_eq!(
            utf16_to_byte(&d, u),
            ref_utf16_to_byte(rope, u),
            "越界 unit={u} 不一致"
        );
    }
}

/// 往返一致：中英混排 + emoji + 组合字符
#[test]
fn utf16_roundtrip_on_mixed_text() {
    let text = "输入 nihao 👋 end";
    let d = doc(text);
    for (byte, _) in text.char_indices() {
        let unit = byte_to_utf16(&d, byte);
        assert_eq!(
            utf16_to_byte(&d, unit),
            byte,
            "byte={byte} 的往返必须回到原处"
        );
    }
    // 每个字符边界都能往返
    for (byte, ch) in text.char_indices() {
        let unit = byte_to_utf16(&d, byte);
        assert_eq!(
            utf16_to_byte(&d, unit + ch.len_utf16()),
            byte + ch.len_utf8()
        );
    }
}

/// 组合字符（e + 组合重音）不能被拆开
#[test]
fn utf16_keeps_combining_marks_with_base_char() {
    let text = "e\u{0301}x";
    let d = doc(text);
    // 'e' 1 字节 + 组合重音 2 字节 = 3 字节处，正好是两个 code point
    assert_eq!(
        byte_to_utf16(&d, 3),
        2,
        "两个 code point = 两个 UTF-16 unit"
    );
    assert_eq!(utf16_to_byte(&d, 2), 3, "反向也要能走回组合重音之后");
    // 不能把组合重音和后面的 'x' 合成一个 unit
    assert_eq!(byte_to_utf16(&d, 4), 3);
}

/// slice 用的是字节区间，中文要能切准
#[test]
fn slice_is_byte_exact_for_cjk() {
    let d = doc("你好世界");
    assert_eq!(d.slice(3..6), "好");
    assert_eq!(d.slice(0..6), "你好");
}

/// IME 的核心不变量：**提交前后组字串被整段替换**，不留下前缀残留。
#[test]
fn ime_composition_does_not_leave_prefix_behind() {
    let mut d = doc("");
    // 模拟：选中 [0,0)，组字 "ni"，再组字 "nihao"，最后提交 "你好"
    let sel = d.selection().range();
    assert_eq!(sel.start, 0);

    d.replace(sel.start, sel.end, "ni");
    let marked = sel.start..sel.start + 2;
    // 组字期间选区必须**覆盖组字串**
    d.set_selection_raw(Selection {
        anchor: marked.start,
        head: marked.end,
    });
    assert_eq!(d.selection().range(), marked, "组字期间选区要覆盖组字串");

    d.replace(marked.start, marked.end, "nihao");
    let marked = marked.start..marked.start + 5;
    d.set_selection_raw(Selection {
        anchor: marked.start,
        head: marked.end,
    });

    // 提交：整段替换
    d.replace(marked.start, marked.end, "你好");
    assert_eq!(d.slice(0..d.len()), "你好", "不能出现 nihao你好 这种残留");
    assert_eq!(d.len(), 6);
}

/// **回归（严重）**：组字**内部**的光标绝不能跑出组字串。
///
/// 踩过的坑：`replace_and_mark_text_in_range` 把「组字串在文档里的
/// **字节**起点」与「组字串内部的 **UTF-16** 下标」相加，再当成文档的
/// UTF-16 下标去换算。文档越长这个值越离谱：在 74 万字节的文档中间，
/// `start + 1` 早就越过了 UTF-16 总长，被钳到文末 ——
/// 于是选区变成「组字串起点 → 文末」，下一个拼音字母把后面全部替换掉，
/// 用户看到的就是「打一个字母会选中，然后后面的文字全部被替换」。
///
/// 短文档里这个错误恰好落在「像样的」偏移上，所以一直没被发现。
#[test]
fn ime_cursor_stays_inside_the_composition() {
    let new_text = "nihao";
    // 关键：起点取一个**远大于组字串长度**的值（长文档中间）
    for start in [0usize, 37, 1_000, 300_000] {
        let (span, cursor) = marked_span(start, new_text, Some(3..3));
        assert_eq!(
            span,
            start..start + new_text.len(),
            "组字区间只能是组字串本身"
        );
        let cursor = cursor.expect("给了内部光标就该有值");
        assert!(
            cursor >= span.start && cursor <= span.end,
            "start={start}：组字内部的光标 {cursor} 跑到组字区间 {span:?} 外面了"
        );
        assert_eq!(
            cursor,
            start + 3,
            "「nihao」的第 3 个 UTF-16 下标 = 第 3 个字节"
        );
    }
    // 越界的下标只能钳到组字串末尾，不能跑到文档别处
    let (span, cursor) = marked_span(300_000, new_text, Some(99..99));
    assert_eq!(cursor, Some(span.end));
    // 中文组字串：UTF-16 下标与字节偏移**不等价**，必须按 UTF-16 算
    let (span, cursor) = marked_span(500, "你好", Some(1..1));
    assert_eq!(span, 500..506);
    assert_eq!(cursor, Some(503), "「你」占 3 字节 = 1 个 UTF-16 unit");
}

/// **回归**：组字/上屏时替换哪一段，只看**组字区间**，不看选区。
///
/// Windows 的 gpui 后端在组字与上屏时一律传 `None`。早先我们退回读
/// 「当前选区」—— 而选区会被点击、方向键、Ctrl+A 改动。一旦它变成了
/// 一大段（比如 Ctrl+A 之后），组字就会把那一整段替换掉。
#[test]
fn ime_replace_range_comes_from_the_composition_not_the_selection() {
    let mut d = doc("aaa bbb ccc");
    let comp = 4..7; // "bbb"
    d.set_selection_raw(Selection {
        anchor: comp.start,
        head: comp.end,
    });

    // 组字区间在 → 用它（哪怕选区已经被改成别的）
    d.set_selection_raw(Selection {
        anchor: 0,
        head: d.len(),
    });
    assert_eq!(input_range(&d, None, Some(comp.clone())), comp);

    // 没有组字 → 才退回选区
    assert_eq!(input_range(&d, None, None), 0..d.len());

    // 显式区间（macOS / Linux 会传）优先级最高
    let utf16 = byte_to_utf16(&d, 8)..byte_to_utf16(&d, 11);
    assert_eq!(input_range(&d, Some(utf16), Some(comp)), 8..11);

    // 组字区间已经越界（文档被别的路径改短了）→ 不许用它
    assert_eq!(input_range(&d, None, Some(100..200)), d.selection().range());
}
