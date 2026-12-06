//! 选区在单行上落到哪一段可见文字。
//! 「嵌套的子项选中的时候只会有第一行和最后一行」。

use super::*;
use antheia_doc::Document;
use antheia_layout::LayoutParams;

/// 造一份文档，返回（layout, 每行的 src 区间）。
fn build(source: &str) -> (Document, Vec<(usize, usize)>) {
    let doc = Document::new(source, LayoutParams::default());
    let spans = doc
        .layout()
        .lines
        .iter()
        .map(|p| (p.src.start, p.src.end))
        .collect();
    (doc, spans)
}

/// 跨整份文档选中时，**每一行都要拿到非空区间**。
        /// 缩进，`row_end` 因此越过 `text.len()`，`to_t` 越界 → 整行被跳过。
#[test]
fn every_row_gets_a_span_when_the_whole_document_is_selected() {
    let source = "- [ ] parent\n  - [ ] child\n    - [ ] grand\n";
    let (doc, spans) = build(source);
    let layout = doc.layout();
    let sel = 0..source.len();
    for (i, (start, end)) in spans.iter().enumerate() {
        let plan = &layout.lines[i];
        // 最后那个空行本来就没内容，跳过
        if plan.text.is_empty() {
            continue;
        }
        let got = selection_text_span(plan, *start, *end, sel.clone());
        let Some((from, to)) = got else {
            panic!("第 {i} 行没有拿到区间（src={start}..{end} text={:?}）", plan.text);
        };
        assert!(to > from, "第 {i} 行区间为空：{from}..{to}");
        assert!(
            to <= plan.text.len(),
            "第 {i} 行区间越界：to={to} 而 text.len()={}",
            plan.text.len()
        );
    }
}

/// 中间行的区间必须覆盖到**整行末尾**，而不是被 `row_end` 撑爆后丢弃。
#[test]
fn a_middle_row_is_covered_to_its_full_text() {
    let source = "- [ ] parent\n  - [ ] child\n    - [ ] grand\n";
    let (doc, spans) = build(source);
    let layout = doc.layout();
    let sel = 0..source.len();
    // 中间那行（child）
    let i = 1;
    let (start, end) = spans[i];
    let plan = &layout.lines[i];
    let (from, to) = selection_text_span(plan, start, end, sel)
        .unwrap_or_else(|| panic!("第 {i} 行没有区间，text={:?}", plan.text));
    assert_eq!(from, 0, "中间行应从行首开始涂");
    assert_eq!(to, plan.text.len(), "中间行应涂到文字末尾");
}

/// 空区间不涂：光标停在折行段的第二视觉行时，第一视觉行不该整行发蓝。
#[test]
fn a_caret_only_selection_paints_nothing() {
    let source = "一段足够长的文字用来折行。";
    let (doc, spans) = build(source);
    let layout = doc.layout();
    let plan = &layout.lines[0];
    let (start, end) = spans[0];
    // 光标在行中间 → 空区间
    let caret = start + 3;
    assert_eq!(
        selection_text_span(plan, start, end, caret..caret),
        None,
        "空选区不该涂任何东西"
    );
}

/// 完全没有交叠的行不涂。
#[test]
fn a_row_outside_the_selection_is_skipped() {
    let source = "第一段。\n\n第二段。\n";
    let (doc, spans) = build(source);
    let layout = doc.layout();
    // 只选第一段
    let sel = 0..source.find("。").unwrap() + 3;
    let (start, end) = spans[2]; // 第二段那一行
    let plan = &layout.lines[2];
    assert_eq!(selection_text_span(plan, start, end, sel), None);
}

/// 从行中间开始选：起点要落在选区的真实起点，不是行首。
#[test]
fn the_first_row_starts_at_the_selection_not_the_row() {
    let source = "abcdef\nghijkl\n";
    let (doc, spans) = build(source);
    let layout = doc.layout();
    let plan = &layout.lines[0];
    let (start, end) = spans[0];
    // 从 `abc` 之后开始选
    let (from, to) = selection_text_span(plan, start, end, 3..source.len()).unwrap();
    assert_eq!(from, 3);
    assert_eq!(to, plan.text.len());
}
