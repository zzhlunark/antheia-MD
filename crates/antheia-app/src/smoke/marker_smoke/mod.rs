//! 源标记可见性的 **UI 层**冒烟测试。
//!
//! 为什么单独放一个文件：`antheia-doc` 的测试只能证明「排版算出来的
//! text 里有 `#`」，证明不了「屏幕上真的画出来了」。而这一轮修的问题
//! 恰恰出在 app 层 —— 光标在 `#` 左边时标记不显示。
//!
//! 这里把真实 `Editor` 装进 gpui 的假窗口，走真实的选区分支路径，
//! 每一步之后完整渲染一帧。

use antheia_doc::{Document, Selection};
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
    draw(&mut vis);
    (vis, handle)
}

fn draw(vis: &mut VisualTestContext) {
    vis.update(|window, cx| {
        window.draw(cx).clear();
    });
}

/// 取当前排版里每一行的显示文字。
fn line_texts(e: &Editor) -> Vec<String> {
    e.doc.layout().lines.iter().map(|l| l.text.clone()).collect()
}

mod heading_inline;
mod list_blank;
