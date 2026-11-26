use antheia_doc::Document;
use gpui::{MouseButton, Modifiers, TestAppContext, VisualTestContext, point, px};

use crate::editor::{Editor, ViewMode};

#[gpui::test]
fn split_panes_scroll_independently_and_only_source_accepts_input(cx: &mut TestAppContext) {
    let table = "| 甲 | 乙 |\n| --- | --- |\n| 一 | 二 |\n\n";
    let source = format!("{table}{}", "段落。\n\n".repeat(200));
    let handle = cx.add_window(|_, cx| Editor::new(cx));
    handle.update(cx, |editor, window, cx| {
        editor.doc = Document::new(&source, editor.doc.params());
        editor.set_view(ViewMode::Edit, cx);
        editor.set_view(ViewMode::Split, cx);
        editor.pending_focus = false;
        editor.focus.focus(window);
    }).unwrap();
    let mut vis = VisualTestContext::from_window(handle.into(), cx);
    vis.update(|window, cx| window.draw(cx).clear());

    handle.update(&mut vis, |editor, _, cx| {
        editor.jump_scroll_to(-1500.0, cx);
    }).unwrap();
    vis.update(|window, cx| window.draw(cx).clear());
    let preview = handle.read_with(&vis, |editor, _| {
        assert_eq!(editor.source_scroll.0.borrow().base_handle.offset().y, px(0.0));
        editor.scroll.offset().y
    }).unwrap();
    assert!(preview < px(-100.0));

    vis.simulate_keystrokes("pagedown");
    vis.update(|window, cx| window.draw(cx).clear());
    let click = handle.read_with(&vis, |editor, _| {
        assert!(editor.source_scroll.0.borrow().base_handle.offset().y < px(0.0));
        assert_eq!(editor.scroll.offset().y, preview);
        let row = editor.rows.iter().find(|row| row.box_.y_top > editor.content_top_y() + 10.0).unwrap();
        point(px(row.box_.text_left + 10.0), px(row.box_.y_top + 2.0))
    }).unwrap();
    vis.simulate_mouse_down(click, MouseButton::Left, Modifiers::default());
    vis.update(|window, cx| window.draw(cx).clear());
    vis.simulate_input("不可编辑");
    handle.read_with(&vis, |editor, _| assert_eq!(editor.doc.source(), source)).unwrap();

    handle.update(&mut vis, |editor, window, _| editor.focus.focus(window)).unwrap();
    vis.update(|window, cx| window.draw(cx).clear());
    vis.simulate_keystrokes("ctrl-home delete");
    vis.simulate_input("新");
    handle.read_with(&vis, |editor, _| {
        assert_eq!(editor.doc.source(), format!("新{}", &source[1..]));
    }).unwrap();
}
