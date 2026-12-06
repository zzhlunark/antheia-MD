//! 多标签页的 UI 层测试（BACKLOG S5）。
//!
//! 这一组测试的形状是固定的：**每个断言都在证明「切走再切回来，
//! 东西还在」**。多标签最容易出的问题不是「开不出来」，而是切回来
//! 内容串了、光标丢了、脏标记错了 —— 而这些只有真的走一遍
//! 「写 → 切 → 读」才暴露得出来。

use antheia_doc::Document;
use gpui::{TestAppContext, VisualTestContext};

use crate::editor::Editor;

fn editor_with(cx: &mut TestAppContext, src: &str) -> (VisualTestContext, gpui::WindowHandle<Editor>) {
    let handle = cx.add_window(|_window, cx| Editor::new(cx));
    handle
        .update(cx, |e, window, cx| {
            e.doc = Document::new(src, e.doc.params());
            e.external_stamp = None;
            e.pending_focus = false;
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

mod switching;
mod closing;
mod cycling;
mod recovery;
