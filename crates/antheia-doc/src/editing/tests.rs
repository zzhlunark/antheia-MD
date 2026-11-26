//! 编辑命令单元测试：字素删除、列表续行、批量替换原子性、组合输入撤销、行高参数失效。

use super::*;
use antheia_layout::LayoutParams;

fn doc(text: &str) -> Document {
    let mut d = Document::new(text, LayoutParams::default());
    d.set_selection_raw(Selection::caret(d.len()));
    d
}

#[test]
fn graphemes_delete_as_a_unit() {
    for s in [
        "a\u{301}",
        "\u{1f469}\u{200d}\u{1f4bb}",
        "\u{1f1e8}\u{1f1f3}",
    ] {
        let mut d = doc(s);
        d.delete_backward();
        assert_eq!(d.text(), "");
        d.undo();
        assert_eq!(d.text(), s);
    }
}

#[test]
fn newline_continues_lists_and_resets_tasks() {
    for (src, want) in [
        ("- item", "- item\n- "),
        ("9. item", "9. item\n10. "),
        ("> - [x] done", "> - [x] done\n> - [ ] "),
        ("- ", ""),
        ("  - [ ] ", "  "),
        (">>- ", ">>"),
        ("- a\r\n- b", "- a\r\n- b\r\n- "),
        ("```\n- text", "```\n- text\n"),
    ] {
        let mut d = doc(src);
        d.smart_newline();
        assert_eq!(d.text(), want);
        d.undo();
        assert_eq!(d.text(), src);
    }
}

#[test]
fn empty_quote_lines_stay_visible_while_typing_and_continuing() {
    for prefix in ["", "paragraph\n\n", "> text\n", "> > text\n"] {
        let mut d = doc(prefix);
        for text in [">", " ", "x"] {
            assert!(d.insert(text));
            let line = d.layout().lines.last().unwrap();
            assert!(line.text.ends_with(text), "{}: {:?}", d.text(), line);
            assert_eq!(d.snap_offset(d.selection().head), d.selection().head);
        }
    }
    for source in ["> text", "> > text"] {
        let mut d = doc(source);
        d.smart_newline();
        let line = d.layout().lines.last().unwrap();
        assert_eq!(
            line.text,
            if source.starts_with("> >") {
                "> > "
            } else {
                "> "
            }
        );
        assert_eq!(d.snap_offset(d.selection().head), d.selection().head);
        d.insert("next");
        assert!(d.text().ends_with("next"));
        d.smart_newline();
        d.smart_newline();
        assert!(d.text().ends_with('\n'));
    }
}

#[test]
fn batch_is_atomic_and_undoable() {
    let mut d = doc("one two one");
    assert!(d.replace_many(&[(0..3, "1".into()), (8..11, "1111".into())]));
    assert_eq!(d.text(), "1 two 1111");
    d.undo();
    assert_eq!(d.text(), "one two one");
    d.redo();
    assert_eq!(d.text(), "1 two 1111");
    assert!(!d.replace_many(&[(0..3, "x".into()), (2..4, "y".into())]));
    assert_eq!(d.text(), "1 two 1111");
}

#[test]
fn indent_excludes_line_at_selection_end_and_preserves_direction() {
    let mut d = doc("aa\nbb\ncc");
    d.set_selection_raw(Selection { anchor: 6, head: 0 });
    d.indent_selection(false);
    assert_eq!(d.text(), "  aa\n  bb\ncc");
    assert!(d.selection.anchor > d.selection.head);
    d.indent_selection(true);
    assert_eq!(d.text(), "aa\nbb\ncc");
}

#[test]
fn formatting_roundtrips_and_keeps_content_selected() {
    let mut d = doc("hello");
    d.set_selection_raw(Selection { anchor: 0, head: 5 });
    d.toggle_inline("**");
    assert_eq!(d.text(), "**hello**");
    assert_eq!(d.slice(d.selection.range()), "hello");
    d.toggle_inline("**");
    assert_eq!(d.text(), "hello");
}

#[test]
fn adjacent_replacements_never_lose_original_text_on_undo() {
    let mut d = doc("abc");
    d.replace(0, 1, "x");
    d.replace(1, 2, "y");
    d.undo();
    d.undo();
    assert_eq!(d.text(), "abc");
    let mut d = doc("abc");
    d.set_selection_raw(Selection::caret(0));
    d.delete_forward();
    d.delete_forward();
    d.undo();
    assert_eq!(d.text(), "abc");
}

#[test]
fn composition_commit_is_one_undo_step() {
    let mut d = doc("before old after");
    d.begin_undo_group();
    d.replace(7, 10, "ni");
    d.replace(7, 9, "nihao");
    d.replace(7, 12, "你好");
    d.end_undo_group();
    assert_eq!(d.text(), "before 你好 after");
    assert!(d.undo());
    assert_eq!(d.text(), "before old after");
    assert!(!d.undo());
    assert!(d.redo());
    assert_eq!(d.text(), "before 你好 after");
}

#[test]
fn cancelled_composition_restores_selection_content_and_prior_history() {
    let mut d = doc("before old after");
    d.insert("!");
    d.begin_undo_group();
    d.replace(7, 10, "ni");
    d.replace(7, 9, "nihao");
    d.cancel_undo_group();
    assert_eq!(d.text(), "before old after!");
    d.undo();
    assert_eq!(d.text(), "before old after");
}

#[test]
fn cancelled_composition_preserves_redo_history() {
    let mut d = doc("base");
    d.insert("!");
    d.undo();
    d.begin_undo_group();
    d.insert("draft");
    assert!(d.can_undo());
    d.cancel_undo_group();
    assert_eq!(d.text(), "base");
    assert!(d.redo());
    assert_eq!(d.text(), "base!");
}

#[test]
fn display_heights_share_prefix_sum_and_restore_wrapping() {
    let mut d = doc("```\na\nb\n```\n\nafter\n");
    d.set_visual_lines(1, 3);
    let before = d.total_height();
    let y: Vec<_> = (0..d.layout().lines.len())
        .map(|i| d.y_of_line(i))
        .collect();
    assert!(d.set_display_heights(&[(0, 300.0), (1, 0.0), (2, 0.0), (3, 0.0)]));
    assert_eq!(d.line_height_of(0), 300.0);
    assert_eq!(d.line_height_of(1), 0.0);
    assert!(d.y_of_line(4) >= 300.0);
    assert!(!d.set_display_heights(&[(0, 300.0), (1, 0.0), (2, 0.0), (3, 0.0)]));
    assert!(d.set_display_heights(&[]));
    assert_eq!(d.total_height(), before);
    for (i, expected) in y.into_iter().enumerate() {
        assert_eq!(d.y_of_line(i), expected);
    }
}

#[test]
fn every_layout_parameter_invalidates_the_existing_plan() {
    let source = "# Heading\n\n> quote\n\n- item\n\n```rust\ncode\n```\n\nplain `inline`\n";
    let mutations: &[fn(&mut LayoutParams)] = &[
        |p| p.content_width += 10.0,
        |p| p.body_size += 1.0,
        |p| p.line_height += 0.1,
        |p| p.ascent_ratio += 0.1,
        |p| p.descent_ratio += 0.1,
        |p| p.heading_scale[0] += 0.2,
        |p| p.code_scale += 0.1,
        |p| p.inline_code_scale += 0.1,
        |p| p.list_indent += 3.0,
        |p| p.quote_indent += 3.0,
        |p| p.radius += 1.0,
    ];
    for mutate in mutations {
        let mut changed = doc(source);
        let mut params = changed.params();
        mutate(&mut params);
        changed.set_params(params);
        let mut fresh = Document::new(source, params);
        fresh.set_selection_raw(changed.selection());
        assert_eq!(changed.params(), params);
        assert_eq!(changed.layout().lines, fresh.layout().lines);
        assert_eq!(changed.total_height(), fresh.total_height());
    }
}
