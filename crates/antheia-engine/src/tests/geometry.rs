use super::*;

#[test]
fn caret_point_exists_everywhere_in_a_paragraph() {
    let text = "Hello 世界, this is **bold** and `code` text.";
    for at in (0..=text.len()).filter(|&i| text.is_char_boundary(i)) {
        let e = open(text, at);
        assert!(e.caret_point().is_some(), "偏移 {at} 没有光标位置");
    }
}

#[test]
fn hit_roundtrips_caret_points_in_live_block() {
    let text = "# Title\n\nSome *words* here 中文 mixed.\n";
    for at in (0..=text.len()).filter(|&i| text.is_char_boundary(i)) {
        let e = open(text, at);
        let Some((x, y, h)) = e.caret_point() else { continue };
        let hit = e.laid().unwrap().hit(x + 0.01, y + h / 2.0).unwrap();
        assert_eq!(hit.source, Some(at), "偏移 {at} 的光标位置点回来不是它自己");
    }
}

#[test]
fn markers_reveal_only_when_caret_touches() {
    let text = "plain **bold** tail";
    let away = open(text, 0);
    let near = open(text, 8);
    let shown = |e: &Engine| e.laid().unwrap().blocks[0].1.text.to_string();
    assert!(shown(&near).contains("**"), "光标在粗体里时应露出 **：{:?}", shown(&near));
    assert!(!shown(&away).contains("**bold**") || shown(&away).starts_with("plain"), "{:?}", shown(&away));
}

#[test]
fn selection_rects_cover_the_range() {
    let e = open("abc def ghi", 0);
    let rects = e.laid().unwrap().selection_rects(4, 7);
    assert_eq!(rects.len(), 1);
    assert!(rects[0].2 > 0.0);
}

#[test]
fn heading_reveal_keeps_height_stable() {
    let text = "intro\n\n## Heading\n\nbody\n";
    let away = open(text, 0);
    let near = open(text, 10);
    let h = |e: &Engine| e.laid().unwrap().height;
    assert!((h(&away) - h(&near)).abs() < 0.5, "露出 ## 不应改变内容高度：{} vs {}", h(&away), h(&near));
}

#[test]
fn source_mode_every_position_round_trips() {
    let doc = "# 标题\n\n- a **b**\n- [x] c\n\n| a | b |\n|---|---|\n\n```rust\nfn x() {}\n```\n";
    let mut e = Engine::new(doc, None);
    let key = Key { source: true, ..Key::default() };
    e.layout(key, &Theme::light(), &mut Fake);
    let laid = e.laid().unwrap();
    assert!(laid.live.is_none());
    for (at, _) in doc.char_indices() {
        let (x, y, h) = laid.point_of(at).unwrap_or_else(|| panic!("{at} 无位置"));
        let back = laid.hit(x + 0.01, y + h / 2.0).and_then(|h| h.source);
        assert_eq!(back, Some(at), "位置 {at}");
    }
}

#[test]
fn source_layout_reuses_unchanged_text_and_updates_composition() {
    let doc = "# 标题\n\n正文 😀 with **formatting**\n\n结尾\n";
    let mut e = Engine::new(doc, None);
    e.source = true;
    let key = Key { source: true, ..Key::default() };
    let theme = Theme::light();
    let tops = e.layout(key, &theme, &mut Fake).tops.as_ptr();
    for (at, _) in doc.char_indices() {
        e.set_selection(text::Selection::caret(at));
        assert_eq!(e.layout(key, &theme, &mut Fake).tops.as_ptr(), tops);
    }
    e.set_selection(text::Selection::caret(doc.len()));
    let mut ime = Ime::default();
    ime.set_marked(&mut e, None, "ni", None);
    e.layout(key, &theme, &mut Fake);
    assert_eq!(e.buffer().text(), format!("{doc}ni"));
    assert!(e.caret_point().is_some());
    ime.commit(&mut e, None, "你", Typing::default());
    e.layout(key, &theme, &mut Fake);
    assert_eq!(e.buffer().text(), format!("{doc}你"));
    assert!(e.caret_point().is_some());
}

#[test]
fn rendering_preserves_markdown_spelling_and_local_edits() {
    let doc = "title\n=====\n\n* first  \n* second\n\n~~~rs\nlet value = 1;\n~~~\n\n[a]: https://example.com \"label\"\n\n[reference][a]\n";
    let mut e = Engine::new(doc, None);
    let theme = Theme::light();
    for source in [false, true, false] {
        let key = Key { source, ..Key::default() };
        e.layout(key, &theme, &mut Fake);
        assert_eq!(e.buffer().text(), doc);
        assert_eq!(e.buffer().generation(), 0);
    }
    let at = doc.find("second").unwrap();
    e.set_selection(text::Selection::new(at, at + "second".len()));
    e.insert_text("changed");
    e.layout(Key::default(), &theme, &mut Fake);
    assert_eq!(e.buffer().text(), doc.replacen("second", "changed", 1));
}

#[test]
fn blank_after_trailing_block_keeps_it_rendered() {
    for doc in ["```\ncode\n```\n", "a\n\n```rust\nfn x() {}\n```\n", "a\n\n---\n"] {
        let e = open(doc, doc.len());
        let text: String = e.laid().unwrap().blocks.iter().map(|b| b.1.text.to_string()).collect();
        assert!(!text.contains("```") && !text.contains("---"), "{doc:?} 末尾空行上露出了围栏：{text:?}");
        let (_, y, _) = e.caret_point().expect("末尾空行上要有光标");
        let below = open(doc, 0).caret_point().unwrap().1;
        assert!(y > below, "{doc:?} 光标应落在块下面的空行上");
    }
}
