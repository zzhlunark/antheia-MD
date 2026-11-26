//! 性能护栏冒烟测试 —— 只画一帧，断言那些「没有可见症状、只有变慢」的
//! 不变量没有被破坏。
//!
//! 这类回归的麻烦之处：功能完全正常，`incremental_bench` 也测不出来
//! （它不画界面，走的路径和真实应用不同）。所以只能靠**真的渲染一帧 +
//! 断言内部计数器**来钉住。

use antheia_doc::Document;
use gpui::{TestAppContext, VisualTestContext};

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
            e.focus.focus(window);
            cx.notify();
        })
        .unwrap();
    let mut vis = VisualTestContext::from_window(handle.into(), cx);
    vis.update(|window, cx| {
        let _ = window.draw(cx);
    });
    (vis, handle)
}

/// **画一帧折行文档之后，`measured_lines` 必须是 0。**
///
/// 守的是一个只在真机上才看得见的性能回归：
///
/// - `doc_view` 对**每一个可见行**上报 `(line, visual_lines, 总高)`；
/// - `Document::set_line_metrics_batch` 早先拿这个**总高**去和**单视觉行高**
///   `metrics.line_height` 比，折行行必然被判成「字形超出基线」→ 写进
///   `measured_heights`；
/// - 于是 `rebuild` 里 `measured_heights.is_empty()` 那条惰性分支永远走不到，
///   每个按键都要建一份 `units` 数量级的 `old_spans` HashMap
///   （20000 行约 1.2ms）。
///
/// `incremental_bench` 不画界面，永远走空路径 —— 所以公布的「每次按键
/// 455–668µs」里**根本不含这笔开销**。只有像这条测试一样真的画一帧才暴露。
///
/// 注意这里断言的是计数器而**不是**渲染结果：这个回归没有任何可见症状，
/// 只是变慢，普通单测抓不住。
#[gpui::test]
fn drawing_a_wrapped_document_records_no_measured_heights(cx: &mut TestAppContext) {
    // 足够长且没有换行 —— 必然折行
    let long = "这是一个很长的段落，".repeat(40);
    let (mut vis, handle) = editor_with(cx, &format!("{long}\n\n第二段。\n"));
    // 第一帧负责产生折行回报，第二帧负责让 `stats` 吃到它
    vis.update(|window, cx| {
        let _ = window.draw(cx);
    });

    let (lines, base, total, measured) = handle
        .read_with(&vis, |e, _| {
            let lines = e.doc.layout().lines.len();
            (
                lines,
                e.doc.single_line_height_of(0),
                e.doc.total_height(),
                e.doc.measured_height_lines(),
            )
        })
        .unwrap();
    assert!(lines > 0, "前置条件：文档得有行");
    assert!(
        total > lines as f32 * base + 0.5,
        "前置条件：这一帧必须真的折行过（总高 {total} vs {lines} 行 × {base}）"
    );
    assert_eq!(
        measured, 0,
        "折行不该被记成「实测行高」—— 那会让每个按键多花约 1ms 重建 HashMap"
    );
}
