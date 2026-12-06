//! 增量排版的护栏：单元无缝覆盖物理行，增量与全量逐字段相同。
//!
//! 守两条不变量：
//! 1. 单元**无缝覆盖**全部物理行 —— 块边界与行边界不一致时（代码块、
//!    紧随其后的 `Blank`）也不能多算或漏算；
//! 2. 「走增量」与「清缓存全量」**逐字段相同**。
//!
//! 第 2 条是这套方案唯一的安全网。复用判据写错不会崩，只会静悄悄地
//! 错位 —— 长文档里才出现，极难复现。所以必须由属性测试钉住。

use super::*;
use antheia_markdown::parse;

fn full(src: &str, active: Option<usize>, all: bool) -> Layout {
    layout_document(src, &parse(src), &LayoutParams::default(), active, all)
}

/// 单元必须无缝、无重叠地覆盖每一条物理行。
#[test]
fn units_cover_every_physical_line_exactly_once() {
    let cases = [
        "",
        "\n",
        "a",
        "body\n\n# H1\n",
        "- a\n  - b\n- c\n",
        "> - x\n> - y\n",
        "| a | b |\n| - | - |\n| 1 | 2 |\n",
        "```rust\nlet x = 1;\n```\n\nafter\n",
        "```\na\n```\n",
        "- [ ] t\n- [x] d\n",
        "$$\nx^2\n$$\n\ntail\n",
        "---\n\n> q\n\n| h |\n| - |\n| c |\n",
        "1. one\n2. two\n",
        "~~~mermaid\ngraph TD;\n~~~\n",
    ];
    for src in cases {
        let lay = full(src, None, false);
        assert_eq!(lay.src_len, src.len(), "{src:?}");
        assert_eq!(
            lay.lines.len(),
            src.split('\n').count(),
            "{src:?}: 逻辑行数必须等于物理行数"
        );
        let mut next = 0usize;
        for (i, u) in lay.units.iter().enumerate() {
            assert_eq!(u.line_start, next, "{src:?}: 第 {i} 个单元没接上");
            assert!(u.line_count > 0, "{src:?}: 出现了空单元");
            next += u.line_count;
        }
        assert_eq!(next, lay.lines.len(), "{src:?}: 单元没盖满");
    }
}

/// 单元的字节区间必须与它覆盖的那些行自洽。
#[test]
fn unit_spans_agree_with_their_lines() {
    for src in [
        "body\n\n# H1\n",
        "```a\nb\n```\n\nx\n",
        "- a\n  - b\n- c\n",
        "a\n",
    ] {
        let lay = full(src, None, false);
        for u in &lay.units {
            let first = u.line_start;
            let last = u.line_start + u.line_count - 1;
            assert_eq!(lay.lines[first].src.start, u.src_start, "{src:?}");
            assert_eq!(
                u.byte_len,
                lay.lines[last].src.end - lay.lines[first].src.start,
                "{src:?}: 单元字节区间与行区间不一致"
            );
        }
    }
}

/// 内容不同的两个单元绝不能共用同一个 id —— 否则会复用错误的排版。
#[test]
fn different_content_gets_different_ids() {
    let a = full("hello\n", None, false);
    let b = full("hellp\n", None, false);
    assert_ne!(a.units[0].id, b.units[0].id, "文本不同，id 必须不同");

    let c = full("hello\n", Some(0), false);
    assert_ne!(a.units[0].id, c.units[0].id, "marker 模式不同，id 必须不同");

    let p2 = LayoutParams {
        body_size: 18.0,
        ..LayoutParams::default()
    };
    let d = layout_document("hello\n", &parse("hello\n"), &p2, None, false);
    assert_ne!(a.units[0].id, d.units[0].id, "排版参数不同，id 必须不同");
}

/// 文档中间的一处编辑必须**只作废一个单元**，其余原样复用。
/// 复用率掉下去就说明增量路径退化成了全量。
#[test]
fn a_middle_edit_keeps_untouched_units() {
    let mut text = String::new();
    for i in 0..40 {
        text.push_str(&format!("## 小节 {i}\n"));
        text.push_str(&format!("这是第 {i} 段的正文，用来制造足够多的块。\n\n"));
    }
    let params = LayoutParams::default();
    let before = layout_document(&text, &parse(&text), &params, None, false);

    let at = text.find("第 20 段").unwrap() + 3;
    let mut after_text = text.clone();
    after_text.insert(at, 'X');
    let after_doc = parse(&after_text);
    let mut after = before.clone();
    layout_document_incremental(
        &after_text,
        &after_doc,
        &params,
        None,
        false,
        None,
        &mut after,
    );

    // 必须与全量逐字段相同
    let want = layout_document(&after_text, &after_doc, &params, None, false);
    assert_eq!(after.lines.len(), want.lines.len());
    for (i, (x, y)) in after.lines.iter().zip(want.lines.iter()).enumerate() {
        assert_eq!(x, y, "第 {i} 行：增量与全量不一致");
    }
    assert_eq!(after.units, want.units);
    assert_eq!(after.src_len, want.src_len);

    // 且确实复用了：除被编辑的那一个单元外，id 全部保持
    let before_ids: Vec<BlockId> = before.units.iter().map(|u| u.id).collect();
    let reused = after
        .units
        .iter()
        .filter(|u| before_ids.contains(&u.id))
        .count();
    assert!(
        reused + 1 >= after.units.len(),
        "复用率太低：{reused}/{} —— 增量退化成全量了",
        after.units.len()
    );
}

/// **脏块快路径**：把 `parse_incremental` 的提示传下去，结果必须与全量
/// 逐字段相同。这条路跳过了全部哈希与单元划分，错了就是**静默排错**。
#[test]
fn dirty_hint_path_matches_full() {
    let mut text = String::new();
    for i in 0..40 {
        text.push_str(&format!("## 小节 {i}\n"));
        text.push_str(&format!("这是第 {i} 段的正文，用来制造足够多的块。\n\n"));
    }
    let params = LayoutParams::default();
    let doc = parse(&text);
    let before = layout_document(&text, &doc, &params, None, false);

    let at = text.find("第 20 段").unwrap() + 3;
    let mut after_text = text.clone();
    after_text.insert(at, 'X');
    let edit = antheia_markdown::Edit {
        start: at,
        old_end: at,
        new_end: at + 1,
    };
    let (after_doc, hint) = antheia_markdown::parse_incremental(
        &after_text,
        doc,
        &edit,
        &edit.prev_from(&text),
    )
    .expect("普通打字应当被增量重解析接受");

    let mut after = before;
    layout_document_incremental(
        &after_text,
        &after_doc,
        &params,
        None,
        false,
        Some(hint),
        &mut after,
    );
    let want = layout_document(&after_text, &after_doc, &params, None, false);
    assert_eq!(after.units, want.units, "脏块快路径的单元表与全量不一致");
    assert_eq!(after.src_len, want.src_len);
    assert_eq!(after.block_count, want.block_count);
    assert_eq!(after.params_id, want.params_id);
    for (i, (x, y)) in after.lines.iter().zip(want.lines.iter()).enumerate() {
        assert_eq!(x, y, "第 {i} 行：脏块快路径与全量不一致");
    }
}

/// 提示**指错块**时必须被绊线拦下，退回常规路径。
///
/// 快路径把未变单元整份沿用，指错了就是「静默沿用旧内容」——
/// 宁可多排一次，不能排错。这条用例里真编辑在最后一块，提示却指向
/// 中间那块；绊线不生效的话，最后一块会停在旧文字上，断言就会红。
#[test]
fn a_mismatched_dirty_hint_is_rejected() {
    let src = "## A\n\n第一段\n\n## B\n\n第二段\n";
    let params = LayoutParams::default();
    let doc = parse(src);
    let before = layout_document(src, &doc, &params, None, false);

    let at = src.find("第二段").unwrap() + 3;
    let mut after_text = src.to_string();
    after_text.insert(at, 'X');
    let after_doc = parse(&after_text);

    // 提示说「第 2 块（`第一段`）变了」，可编辑区间根本不在它里面
    let mut after = before;
    layout_document_incremental(
        &after_text,
        &after_doc,
        &params,
        None,
        false,
        Some(antheia_markdown::DirtyBlock::forge(2, at, at + 1, true)),
        &mut after,
    );
    let want = layout_document(&after_text, &after_doc, &params, None, false);
    assert_eq!(after.units, want.units, "指错块的提示必须退回常规路径");
    assert_eq!(after.lines, want.lines, "指错块的提示必须退回常规路径");
}

/// **上下文相关解析**的安全网：源码文本没变，但别处新增的链接引用定义
/// 让 `[a]` 从字面文字变成链接 —— 这时绝不能复用旧排版。
#[test]
fn link_reference_definition_invalidates_reuse() {
    let params = LayoutParams::default();
    let src = "before\n\nsee [a] here\n\nlast\n";
    let before = layout_document(src, &parse(src), &params, None, false);

    let src2 = "[a]: http://example.com\n\nbefore\n\nsee [a] here\n\nlast\n";
    let doc2 = parse(src2);
    let mut after = before;
    layout_document_incremental(src2, &doc2, &params, None, false, None, &mut after);
    let want = layout_document(src2, &doc2, &params, None, false);
    for (i, (x, y)) in after.lines.iter().zip(want.lines.iter()).enumerate() {
        assert_eq!(x, y, "第 {i} 行：别处的定义改变了本行的解析结果，必须重排");
    }
    assert_eq!(after.units, want.units);
}

/// 光标移动：只改 mode，任何字节位置都不动。
#[test]
fn relayout_markers_matches_full() {
    let src = "## A\n\npara\n\n## B\n\npara2\n";
    let doc = parse(src);
    let params = LayoutParams::default();
    let before = layout_document(src, &doc, &params, None, false);
    let mut after = before;
    relayout_markers(src, &doc, &params, Some(2), false, None, &mut after);
    let want = layout_document(src, &doc, &params, Some(2), false);
    assert_eq!(after.lines.len(), want.lines.len());
    for (i, (x, y)) in after.lines.iter().zip(want.lines.iter()).enumerate() {
        assert_eq!(x, y, "第 {i} 行");
    }
    assert_eq!(after.units, want.units);
}

/// 缓存不可用（空 `prev`）时必须退化成全量，且结果仍然正确。
#[test]
fn empty_prev_degrades_to_full_but_stays_correct() {
    let src = "## A\n\npara\n";
    let doc = parse(src);
    let params = LayoutParams::default();
    let mut got = Layout::default();
    layout_document_incremental(src, &doc, &params, Some(0), false, None, &mut got);
    let want = layout_document(src, &doc, &params, Some(0), false);
    assert_eq!(got.lines, want.lines);
    assert_eq!(got.units, want.units);
    assert_eq!(got.src_len, want.src_len);
}

/// `shift_by` 必须把**所有**嵌套区间一起平移。
#[test]
fn shift_by_moves_every_nested_range() {
    let src = "**粗** 与 `码`\n";
    let mut lay = full(src, None, false);
    let before = lay.lines[0].clone();
    lay.lines[0].shift_by(100);
    assert_eq!(lay.lines[0].src.start, before.src.start + 100);
    for (a, b) in lay.lines[0].gaps.iter().zip(before.gaps.iter()) {
        assert_eq!(a.src.start, b.src.start + 100);
        assert_eq!(a.at, b.at, "文本内位置不该动");
    }
    assert_eq!(lay.lines[0].text, before.text, "文字本身不该动");
    assert_eq!(lay.lines[0].runs, before.runs);
}
