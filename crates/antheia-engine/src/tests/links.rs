use super::*;

const DOC: &str = "intro\n\n[CommonMark](https://spec.commonmark.org/current/ \"CommonMark Specification\")\n[GFM](https://github.github.com/gfm/ \"GitHub Flavored Markdown\")\n[简写引用式链接](https://example.com/reference)\n\ntail\n";

#[test]
fn selecting_a_link_paragraph_draws_one_box_per_line() {
    let e = open(DOC, 0);
    let laid = e.laid().unwrap();
    let r = laid.ranges[1].clone();
    let rects = laid.selection_rects(r.start, r.end);
    assert_eq!(rects.len(), 3, "三行链接各一块：{rects:?}");
    // 前两行在行尾多出换行符的一小段
    assert!(rects[0].2 > 0.0);
}

#[test]
fn selection_across_blocks_keeps_rendered_view() {
    let mut e = open(DOC, 0);
    let r = e.laid().unwrap().ranges[1].clone();
    e.set_selection(text::Selection::new(0, r.start + 3));
    relayout(&mut e);
    assert!(e.laid().unwrap().live.is_none(), "跨块选区不露原文");
    let rects = e.laid().unwrap().selection_rects(0, r.start + 3);
    assert!(rects.len() >= 2);
}

#[test]
fn selection_inside_one_block_keeps_source_view() {
    let mut e = open(DOC, 0);
    let r = e.laid().unwrap().ranges[1].clone();
    e.set_selection(text::Selection::new(r.start + 1, r.start + 5));
    relayout(&mut e);
    assert!(e.laid().unwrap().live.is_none(), "有选区（非拖选中）时显示渲染结果");
    e.dragging = true;
    relayout(&mut e);
    assert!(e.laid().unwrap().live.is_some(), "拖选中保持原文");
}

/// `ANTHEIA_STRESS=文件` 时：整篇排版、每个位置点回、逐段选区、随机编辑，都不应 panic。
#[test]
fn stress_file_if_given() {
    let Ok(path) = std::env::var("ANTHEIA_STRESS") else { return };
    let text = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let t = std::time::Instant::now();
    let mut e = open(&text, 0);
    eprintln!("首次排版 {:?}，{} 块", t.elapsed(), e.laid().unwrap().blocks.len());
    let n = e.laid().unwrap().blocks.len();
    for i in 0..n {
        let r = e.laid().unwrap().ranges[i].clone();
        let _ = e.laid().unwrap().selection_rects(r.start, r.end);
        let mid = text.floor_char_boundary((r.start + r.end) / 2);
        e.set_selection(text::Selection::caret(mid));
        relayout(&mut e);
    }
    // 每块中间：上下移动、回车、退格、撤销，都不应 panic，也不应卡住。
    let mut stuck = 0;
    for i in 0..e.laid().unwrap().blocks.len() {
        let r = e.laid().unwrap().ranges[i].clone();
        let mid = e.buffer().floor_boundary((r.start + r.end) / 2);
        e.set_selection(text::Selection::caret(mid));
        relayout(&mut e);
        let before = e.buffer().selection().head;
        e.move_vertical(true, false, None);
        relayout(&mut e);
        if e.buffer().selection().head == before && i + 1 < e.laid().unwrap().blocks.len() {
            stuck += 1;
            eprintln!("卡住 {i}: {:?}", &e.buffer().text()[r.clone()].chars().take(60).collect::<String>());
        }
        e.move_vertical(false, false, None);
        relayout(&mut e);
        e.enter(false);
        relayout(&mut e);
        e.backspace();
        relayout(&mut e);
        e.undo();
        e.undo();
        relayout(&mut e);
    }
    eprintln!("下移卡住的块：{stuck}");
    let t = std::time::Instant::now();
    for k in 0..200 {
        let at = e.buffer().floor_boundary((k * 7919) % e.buffer().len());
        e.set_selection(text::Selection::caret(at));
        e.insert_text("字");
        relayout(&mut e);
    }
    eprintln!("200 次打字+排版 {:?}", t.elapsed());
}
