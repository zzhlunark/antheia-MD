//! 回车焦点闪跳的复现与验收（用户报：长文档两段之间按回车，
//! 视口整体跳到下半部分；继续按换行，段落先飘再移）。
//!
//! 手段：真实编辑器 + 真实长文档，记录按回车前后**每一帧**的滚动
//! 偏移。验收判据：光标可见性不变的前提下，单次回车引起的滚动
//! 变化不得超过一行行高的两倍 —— 跳到下半部分是几十行的跳变，
//! 一测便知。

use antheia_doc::Document;
use gpui::{TestAppContext, VisualTestContext};

use crate::editor::Editor;

fn wrapped_long_doc(paragraphs: usize) -> String {
    // 每段 200 字：NoopTextSystem 每字符 600 单位步进、字号 16 →
    // 单段约 1900px 宽，在 1024 默认视口里必然折 2-3 行 ——
    // 无头环境也能真实触发「折行上报 → 几何修正」这条链路。
    let body: String = "这一段写得足够长，长到一定会在窗口里折行，".repeat(8);
    (0..paragraphs)
        .map(|i| format!("第 {i} 段：{body}

"))
        .collect()
}

fn editor_with(cx: &mut TestAppContext, src: &str) -> (VisualTestContext, gpui::WindowHandle<Editor>) {
    let handle = cx.add_window(|_window, cx| Editor::new(cx));
    handle
        .update(cx, |e, window, cx| {
            e.doc = Document::new(src, e.doc.params());
            e.pending_focus = false;
            e.focus.focus(window);
            cx.notify();
        })
        .unwrap();
    let mut vis = VisualTestContext::from_window(handle.into(), cx);
    for _ in 0..3 {
        vis.update(|window, cx| {
            let _ = window.draw(cx);
        });
    }
    (vis, handle)
}

#[gpui::test]
fn enter_between_paragraphs_does_not_jump_the_view(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, &wrapped_long_doc(120));
    let vh = handle.read_with(&vis, |e, _| e.viewport_height).unwrap();

    // 光标放到第 60 段的开头（文档中部）
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.text().find("第 60 段").unwrap();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    // 把光标行滚进视口并稳定几帧
    handle
        .update(&mut vis, |e, _w, cx| {
            e.scroll_caret_into_view(cx);
        })
        .unwrap();
    for _ in 0..5 {
        vis.update(|window, cx| {
            let _ = window.draw(cx);
        });
    }

    // 此时光标应在视口内
    let (offset0, caret_y0) = handle
        .read_with(&vis, |e, _| {
            let head = e.doc.selection().head;
            let idx = e.doc.line_index_of(head).unwrap();
            (
                -f32::from(e.scroll.offset().y),
                e.doc.y_of_line(idx),
            )
        })
        .unwrap();
    let scrolled = caret_y0 - offset0;
    assert!(
        scrolled >= 0.0 && scrolled <= vh,
        "前置条件：光标应在视口内（{scrolled:.0}/{vh:.0}）"
    );

    // 在两段之间按回车，逐帧记录滚动偏移
    vis.simulate_keystrokes("enter");
    let mut offsets = vec![offset0];
    for _ in 0..8 {
        vis.run_until_parked();
        vis.update(|window, cx| {
            let _ = window.draw(cx);
        });
        let off = handle
            .read_with(&vis, |e, _| -f32::from(e.scroll.offset().y))
            .unwrap();
        offsets.push(off);
    }

    // 验收：光标必须始终可见（相对位置不变），且滚动不得大幅跳动。
    // 「跳到下半部分」是几十行的跳变；一行行高 ≈ 28px，两倍余量。
    let max_line = handle
        .read_with(&vis, |e, _| e.doc.line_height_of(e.doc.line_index_of(e.doc.selection().head).unwrap()))
        .unwrap();
    for w in offsets.windows(2) {
        let jump = (w[1] - w[0]).abs();
        assert!(
            jump <= max_line * 2.0 + 2.0,
            "回车后滚动跳变 {jump:.0}px（阈值 {}px）：各帧 {offsets:?}",
            max_line * 2.0
        );
    }
    // 光标最终仍可见
    let (_, caret_y1) = handle
        .read_with(&vis, |e, _| {
            let head = e.doc.selection().head;
            let idx = e.doc.line_index_of(head).unwrap();
            (-f32::from(e.scroll.offset().y), e.doc.y_of_line(idx))
        })
        .unwrap();
    let rel = caret_y1 - *offsets.last().unwrap();
    assert!(
        rel >= 0.0 && rel <= vh,
        "回车后光标应仍在视口内（{rel:.0}/{vh:.0}）"
    );
}


/// 打字机模式下的回车：居中跟随不应来回跳。
#[gpui::test]
fn enter_with_typewriter_does_not_bounce(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, &wrapped_long_doc(120));
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.typewriter = true;
            let at = e.doc.text().find("第 60 段").unwrap();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    for _ in 0..5 {
        vis.update(|window, cx| {
            let _ = window.draw(cx);
        });
    }
    vis.simulate_keystrokes("enter");
    let mut offsets = vec![];
    for _ in 0..8 {
        vis.run_until_parked();
        vis.update(|window, cx| {
            let _ = window.draw(cx);
        });
        let off = handle
            .read_with(&vis, |e, _| -f32::from(e.scroll.offset().y))
            .unwrap();
        offsets.push(off);
    }
    let max_line = handle
        .read_with(&vis, |e, _| {
            e.doc.line_height_of(e.doc.line_index_of(e.doc.selection().head).unwrap())
        })
        .unwrap();
    for w in offsets.windows(2) {
        let jump = (w[1] - w[0]).abs();
        assert!(
            jump <= max_line * 2.0 + 2.0,
            "打字机模式回车滚动跳变 {jump:.0}px：各帧 {offsets:?}"
        );
    }
}
