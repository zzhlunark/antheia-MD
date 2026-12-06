//! 视口稳定性冒烟：**结构编辑（回车 / 退格 / 删行）不得让视口跳动**。
//!
//! 判据：编辑点**上方**一条锚点行的窗口坐标 y 在编辑前后不变 ——
//! 编辑点下方的内容增减是真实变化（多一行就多一行高），上方的
//! 不变才说明 `preserve_view_after_source_edit` 的滚动补偿精确。
//! 折行行（估算行高与真实行高差最大）与深滚动（滚动范围补偿
//! `scroll_extent_compensation` 启用）各钉一个用例。

use antheia_doc::Document;
use gpui::{px, TestAppContext, VisualTestContext};

use crate::editor::Editor;

fn editor_with(
    cx: &mut TestAppContext,
    src: &str,
) -> (VisualTestContext, gpui::WindowHandle<Editor>) {
    let handle = cx.add_window(|_window, cx| Editor::new(cx));
    handle
        .update(cx, |e, window, cx| {
            e.doc = Document::new(src, e.doc.params());
            e.external_stamp = None;
            e.pending_focus = false;
            e.sidebar = false;
            e.focus.focus(window);
            cx.notify();
        })
        .unwrap();
    let mut vis = VisualTestContext::from_window(handle.into(), cx);
    vis.update(|window, cx| {
        window.draw(cx).clear();
    });
    (vis, handle)
}

/// 锚点行（指定行）的窗口坐标 y。
fn anchor_window_y(handle: &gpui::WindowHandle<Editor>, vis: &VisualTestContext, line: usize) -> f32 {
    handle
        .read_with(vis, |e, _| {
            f32::from(e.content_origin.y) - f32::from(e.scroll.offset().y)
                + f32::from(gpui::px(crate::doc_view::PAD_TOP))
                + e.doc.y_of_line(line)
        })
        .unwrap_or(f32::NAN)
}

#[test]
fn enter_then_backspace_keeps_the_viewport_stable() {
    let cx = &mut TestAppContext::single();
    // 第 10 行是**超长折行行**（宽窗口下也折成多个视觉行），
    // 光标在它行尾回车 —— preserve_view_after_source_edit 的
    // `inserts_line_break` 分支要处理的场景。
    let body: String = (0..30)
        .map(|i| {
            if i == 10 {
                format!("第 {i} 行：{}\n", "超长折行行。".repeat(40))
            } else {
                format!("第 {i} 行的内容。\n")
            }
        })
        .collect();
    let (mut vis, handle) = editor_with(cx, &body);

    // 滚到中部，光标放在折行行的行尾
    let _ = handle.update(&mut vis, |e, _window, cx| {
        e.scroll
            .set_offset(gpui::point(px(0.0), px(-300.0)));
        let off = e.doc.line_range(e.doc.rope().line_to_byte(10)).end;
        e.doc.set_selection_raw(antheia_doc::Selection::caret(off));
        cx.notify();
    });
    vis.update(|window, cx| {
        window.draw(cx).clear();
    });


    // 锚点：编辑点**上方**（行号不变，内容不受插入影响）。
    // 它的窗口 y 不变 = 视口没跳。
    let before_enter = anchor_window_y(&handle, &vis, 5);
    let _scroll_before = handle
        .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
        .unwrap();

    vis.simulate_keystrokes("enter");
    vis.update(|window, cx| {
        window.draw(cx).clear();
    });
    let after_enter = anchor_window_y(&handle, &vis, 5);
    let _scroll_after_enter = handle
        .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
        .unwrap();

    vis.simulate_keystrokes("backspace");
    vis.update(|window, cx| {
        window.draw(cx).clear();
    });
    let after_backspace = anchor_window_y(&handle, &vis, 5);
    let _scroll_after_backspace = handle
        .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
        .unwrap();

    assert!(
        (before_enter - after_enter).abs() <= 2.0,
        "回车后锚点行窗口 y 漂移 {:.1}px（视口跳了）",
        after_enter - before_enter
    );
    assert!(
        (before_enter - after_backspace).abs() <= 2.0,
        "退格后锚点行窗口 y 漂移 {:.1}px（视口跳了）",
        after_backspace - before_enter
    );
}

/// 长文档滚到底，删行 —— `scroll_extent_compensation` 真正启用的场景：
/// 内容变短后视口悬空在内容底之外，补偿量必须撑住滚动范围，
/// 视口内锚点不得跳动。
#[test]
fn deleting_lines_at_the_bottom_keeps_view_stable() {
    let cx = &mut TestAppContext::single();
    let body: String = (0..200)
        .map(|i| format!("第 {i} 行的内容。
"))
        .collect();
    let (mut vis, handle) = editor_with(cx, &body);

    // 滚到底，光标在最后一行
    let _ = handle.update(&mut vis, |e, _window, cx| {
        let max_scroll = (e.doc.total_height() + crate::doc_view::PAD_TOP
            + crate::doc_view::PAD_BOTTOM)
            - e.viewport_height;
        e.scroll
            .set_offset(gpui::point(px(0.0), px(-max_scroll)));
        let off = e.doc.rope().line_to_byte(198);
        e.doc.set_selection_raw(antheia_doc::Selection::caret(off));
        cx.notify();
    });
    vis.update(|window, cx| {
        window.draw(cx).clear();
    });

    // 锚点：视口中部（编辑点上方）
    let before = anchor_window_y(&handle, &vis, 194);
    let _scroll_before = handle
        .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
        .unwrap();

    // 连删 3 行（退格在行首 = 合并到上一行）
    for _ in 0..3 {
        vis.simulate_keystrokes("backspace");
        vis.update(|window, cx| {
            window.draw(cx).clear();
        });
    }
    let after = anchor_window_y(&handle, &vis, 194);
    let _scroll_after = handle
        .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
        .unwrap();

    assert!(
        (before - after).abs() <= 2.0,
        "深滚动删行后锚点漂移 {:.1}px",
        after - before
    );
}
