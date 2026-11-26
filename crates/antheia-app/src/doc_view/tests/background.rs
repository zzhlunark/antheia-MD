//! 块底色的合并与断开规则。

use super::*;

fn rows(source: &str) -> Vec<PaintedRow> {
    let mut doc = antheia_doc::Document::new(source, antheia_layout::LayoutParams::default());
    doc.set_read_only(true);
    row_boxes(&doc, (0.0, 0.0), 30.0, 0.0, 2000.0, 0.0, 0)
        .into_iter()
        .map(|b| PaintedRow::new(b, &doc.layout().lines[b.line], Rc::default()))
        .collect()
}

#[test]
fn backgrounds_merge_across_blanks_and_child_indents() {
    let rows = rows("> first\n> - child\n\n> second\n");
    let groups = background_runs(&rows);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].2, BlockBackground::Quote);
    let rows = self::rows("```rs\na\n```\n\n```rs\nb\n```\n");
    assert_eq!(background_runs(&rows).len(), 1);
}

#[test]
fn different_kinds_plain_text_and_media_break_backgrounds() {
    let rows = rows("> [!NOTE]\n> one\n\n> [!WARNING]\n> two\n\nplain\n\n> three\n");
    let groups = background_runs(&rows);
    assert_eq!(groups.len(), 3);
    assert_ne!(groups[0].2, groups[1].2);
    let mut rows = self::rows("> first\n\n> second\n");
    rows[1].media = true;
    assert_eq!(background_runs(&rows).len(), 2);
}
