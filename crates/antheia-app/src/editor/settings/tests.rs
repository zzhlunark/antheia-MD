//! 设置页的 UI 冒烟：全程只用键盘 —— Ctrl+, 打开、打字搜索、Enter 切换、
//! Esc 先清搜索再关闭；改动要立即生效并落盘。

use antheia_doc::Document;
use gpui::{TestAppContext, VisualTestContext};

use super::registry::{Category, all};
use super::visible_rows;
use crate::editor::Editor;

fn draw(vis: &mut VisualTestContext) {
    vis.update(|window, cx| {
        window.draw(cx).clear();
    });
}

#[gpui::test]
fn keyboard_search_and_toggle_applies_and_persists(cx: &mut TestAppContext) {
    let handle = cx.add_window(|_w, cx| Editor::new(cx));
    handle
        .update(cx, |e, window, cx| {
            e.doc = Document::new("x\n", e.doc.params());
            e.pending_focus = false;
            e.focus.focus(window);
            cx.notify();
        })
        .unwrap();
    let mut vis = VisualTestContext::from_window(handle.into(), cx);
    draw(&mut vis);

    vis.simulate_keystrokes("ctrl-,");
    draw(&mut vis);
    let search_focused = handle
        .update(&mut vis, |e, window, cx| {
            assert!(e.show_settings);
            e.settings_page.query.read(cx).focus.is_focused(window)
        })
        .unwrap();
    assert!(search_focused, "Ctrl+, 打开后焦点应在搜索框");

    // 打字过滤：跨分类命中「自动配对括号」，并且选中第一条
    vis.simulate_input("配对");
    draw(&mut vis);
    let (before, first) = handle
        .read_with(&vis, |e, cx| {
            let q = e.settings_page.query.read(cx).text.clone();
            let rows = visible_rows(&e.settings_page, &q);
            (e.auto_pair, rows.first().map(|&i| all()[i].id))
        })
        .unwrap();
    assert_eq!(first, Some("auto_pair"));

    // Enter 翻转：立即生效、写进 settings.json
    vis.simulate_keystrokes("enter");
    draw(&mut vis);
    assert_eq!(handle.read_with(&vis, |e, _| e.auto_pair).unwrap(), !before);
    assert_eq!(crate::session::load().auto_pair, !before);
    vis.simulate_keystrokes("enter");
    assert_eq!(crate::session::load().auto_pair, before);

    // Esc：第一次清空搜索（页面还开着，回到分类视图），第二次关闭并把焦点还给正文
    vis.simulate_keystrokes("escape");
    draw(&mut vis);
    let (open, query) = handle
        .read_with(&vis, |e, cx| {
            (e.show_settings, e.settings_page.query.read(cx).text.clone())
        })
        .unwrap();
    assert!(open && query.is_empty());

    // Tab 换分类，↓ 移动选中
    vis.simulate_keystrokes("tab down");
    let (cat, sel) = handle
        .read_with(&vis, |e, _| {
            (e.settings_page.category, e.settings_page.selected)
        })
        .unwrap();
    assert_eq!((cat, sel), (Category::Editor, 1));

    vis.simulate_keystrokes("escape");
    draw(&mut vis);
    let doc_focused = handle
        .update(&mut vis, |e, window, _| {
            !e.show_settings && e.focus.is_focused(window)
        })
        .unwrap();
    assert!(doc_focused, "关闭后焦点应回到正文");
}
