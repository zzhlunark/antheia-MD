//! 分栏视图（BACKLOG S4）的双栏联动测试。
//!
//! 契约：**两栏视口顶部对齐同一条物理行**。每条测试都构造「一边动了」
//! 的场景，断言另一边跟到了正确的行 —— 早先左栏是死的：右边滚到
//! 第 500 行它还停在第 1 行，点它还会把右栏光标挪到不相干的位置。

use antheia_doc::{Document, Selection};
use gpui::{px, size, TestAppContext, VisualTestContext};

use crate::editor::{Editor, ViewMode};

/// 进入分栏模式并渲染一帧，返回 (vis, handle)。
fn split_with(cx: &mut TestAppContext, src: &str) -> (VisualTestContext, gpui::WindowHandle<Editor>) {
    let handle = cx.add_window(|_window, cx| Editor::new(cx));
    handle
        .update(cx, |e, window, cx| {
            e.doc = Document::new(src, e.doc.params());
            e.external_stamp = None;
            e.pending_focus = false;
            e.focus.focus(window);
            e.set_view(ViewMode::Split, cx);
            cx.notify();
        })
        .unwrap();
    let mut vis = VisualTestContext::from_window(handle.into(), cx);
    vis.update(|window, cx| {
        window.draw(cx);
    });
    (vis, handle)
}

fn draw(vis: &mut VisualTestContext) {
    vis.update(|window, cx| {
        window.draw(cx);
    });
}

/// 左栏（源码窗）当前的顶行 = 右栏的顶行。
#[test]
fn scrolling_the_right_pane_moves_the_source_pane() {
    let cx = &mut TestAppContext::single();
    let text: String = (0..200).map(|i| format!("第 {i} 行\n")).collect();
    let (mut vis, handle) = split_with(cx, &text);

    // 右栏滚到中部
    handle
        .update(&mut vis, |e, _, cx| {
            e.jump_scroll_to(-2000.0, cx);
        })
        .unwrap();
    vis.run_until_parked();
    // 两帧：`sync_split_scroll` 第一次跑记录基线（`split_sync` 是 None），
    // 第二帧才真正把左栏带过去。这是它本来就有的两段式。
    draw(&mut vis);
    draw(&mut vis);

    let right_top = handle
        .read_with(&vis, |e, _| {
            let scrolled = (-f32::from(e.scroll.offset().y) - crate::doc_view::PAD_TOP).max(0.0);
            e.doc.visible_range(scrolled, e.viewport_height, 0).start
        })
        .unwrap();
    // 左栏顶行用**滚动偏移 ÷ 行高**算，与 `Editor::left_top_line` 同一公式。
    //
    // 不能用 `logical_scroll_top_index()`：它返回的是「上一帧画出的子项
    // 列表」里的下标，而 uniform_list 每帧只画可见的那几行，下标与行号
    // 对不上（见 `left_top_line` 的注释）。
    let left_top = handle
        .read_with(&vis, |e, _| {
            let off = f32::from(e.source_scroll.0.borrow().base_handle.offset().y);
            ((-off) / crate::editor::SOURCE_ROW_H).floor().max(0.0) as usize
        })
        .unwrap();
    assert!(
        (right_top as i64 - left_top as i64).abs() <= 1,
        "右栏顶行 {right_top} 与左栏顶行 {left_top} 应当对齐"
    );
}

/// 用户滚左栏 → 右栏跟过去（且下一帧不弹回 —— 防环守卫的意义）。
#[test]
fn scrolling_the_source_pane_moves_the_render_pane() {
    let cx = &mut TestAppContext::single();
    let text: String = (0..200).map(|i| format!("第 {i} 行\n")).collect();
    let (mut vis, handle) = split_with(cx, &text);

    // 直接驱动左栏滚动到第 60 行（等价于用户在左栏滚轮 + 松手后的状态）
    handle
        .update(&mut vis, |e, _, _| {
            e.source_scroll
                .scroll_to_item_strict(60, gpui::ScrollStrategy::Top);
        })
        .unwrap();
    vis.run_until_parked();
    // 第一帧：列表 layout 应用延迟滚动；第二帧：同步看到左栏变了，
    // 右栏跟过去 —— 跟随天生有一帧延迟（16ms），这是契约的一部分。
    draw(&mut vis);
    draw(&mut vis);

    let right_top = handle
        .read_with(&vis, |e, _| {
            let scrolled = (-f32::from(e.scroll.offset().y) - crate::doc_view::PAD_TOP).max(0.0);
            e.doc.visible_range(scrolled, e.viewport_height, 0).start
        })
        .unwrap();
    assert!(
        (right_top as i64 - 60).abs() <= 1,
        "左栏滚到第 60 行，右栏顶行应当跟过去，实际 {right_top}"
    );

    // 关键：再来一帧，左栏不许被「右→左同步」拉回去（死循环守卫）
    let left_before = handle
        .read_with(&vis, |e, _| e.source_scroll.logical_scroll_top_index())
        .unwrap();
    draw(&mut vis);
    let left_after = handle
        .read_with(&vis, |e, _| e.source_scroll.logical_scroll_top_index())
        .unwrap();
    assert_eq!(
        left_before, left_after,
        "静止后左栏不许自己漂移 —— 这是同步死循环的特征"
    );
}

/// **点左栏的某一行：右栏光标跳到那一行行首，且不再穿透。**
///
/// 早先左栏没有自己的 mouse_down，事件冒泡到 body 的命中测试，
/// 右栏光标被挪到不相干的位置；左栏对点击毫无反应。
#[gpui::test]
fn clicking_a_source_line_moves_the_caret_there(cx: &mut TestAppContext) {
    let text: String = (0..100).map(|i| format!("第 {i} 行内容\n")).collect();
    let (mut vis, handle) = split_with(cx, &text);
    let text_left = handle.read_with(&vis, |e, _| e.source_text_left()).unwrap();

    // 源码窗行高固定 20px；点第 40 行行首。列表顶 = 窗口顶 + content_top_y()
    // （标题栏 + 常驻第二栏 —— 两栏重做后第二栏在所有视图都存在；
    // 单标签没有标签条）—— 与处理器同一套算法，不再手工拼高度。
    let top = handle.read_with(&vis, |e, _| e.content_top_y()).unwrap();
    let click_y = 40.0 * 20.0 + top + 10.0;
    vis.simulate_mouse_down(
        gpui::point(gpui::px(text_left + 1.0), gpui::px(click_y)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    draw(&mut vis);

    let caret = handle.read_with(&vis, |e, _| e.doc.selection().head).unwrap();
    let line40_start = handle
        .read_with(&vis, |e, _| {
            e.doc
                .layout()
                .lines
                .get(40)
                .map(|p| p.src.start)
                .unwrap_or(usize::MAX)
        })
        .unwrap();
    assert_eq!(
        caret, line40_start,
        "点左栏第 40 行行首，右栏光标应到该行行首"
    );
}

/// **分栏里点右栏（渲染侧）能定位光标。**
///
/// 回归：`is_on_scrollbar` 用折半后的 `content_area_width` 判右边缘，
/// 于是整个右栏都被当成滚动条，内容区的 mouse_down 直接 return ——
/// 分栏看着能打字，却点哪儿都不动，像是不给编辑。
#[gpui::test]
fn clicking_the_rendered_pane_in_split_moves_the_caret(cx: &mut TestAppContext) {
    let text: String = (0..80).map(|i| format!("第 {i} 行内容\n")).collect();
    let (mut vis, handle) = split_with(cx, &text);

    // 取第 10 行的屏幕矩形：右栏的文字坐标就是窗口坐标。
    let (x, y, line_start) = handle
        .read_with(&vis, |e, _| {
            let row = e.rows.iter().find(|r| r.line == 10).expect("第 10 行应可见");
            (
                row.box_.text_left + 2.0,
                (row.box_.y_top + row.box_.y_bottom()) / 2.0,
                row.box_.src_start,
            )
        })
        .unwrap();

    vis.simulate_mouse_down(
        gpui::point(gpui::px(x), gpui::px(y)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    draw(&mut vis);

    let caret = handle.read_with(&vis, |e, _| e.doc.selection().head).unwrap();
    let line10 = handle
        .read_with(&vis, |e, _| e.doc.layout().lines[10].src.clone())
        .unwrap();
    assert!(
        line10.contains(&caret),
        "点右栏第 10 行，光标应落在这一行内：caret={caret} 行={line10:?} 期望行首 {line_start}"
    );
}

#[gpui::test]
fn enter_in_split_does_not_move_either_pane(cx: &mut TestAppContext) {
    let body: String = "这一段足够长，会在分栏右栏里折成好几行，".repeat(10);
    let text: String = (0..120).map(|i| format!("第 {i} 段：{body}\n\n")).collect();
    let (mut vis, handle) = split_with(cx, &text);
    handle.update(&mut vis, |e, _, cx| {
        let at = e.doc.text().find("第 60 段").unwrap() + 40;
        e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        e.scroll_caret_into_view(cx);
    }).unwrap();
    for _ in 0..5 { draw(&mut vis); }
    let before = handle.read_with(&vis, |e, _| {
        (
            f32::from(e.scroll.offset().y),
            f32::from(e.source_scroll.0.borrow().base_handle.offset().y),
        )
    }).unwrap();
    for _ in 0..3 {
        vis.simulate_keystrokes("enter");
        for _ in 0..8 {
            vis.run_until_parked();
            draw(&mut vis);
            let now = handle.read_with(&vis, |e, _| {
                (
                    f32::from(e.scroll.offset().y),
                    f32::from(e.source_scroll.0.borrow().base_handle.offset().y),
                )
            }).unwrap();
            assert!((now.0 - before.0).abs() <= 2.0, "回车不应拉动右栏：{before:?} → {now:?}");
            assert!((now.1 - before.1).abs() <= 2.0, "回车不应拉动左栏：{before:?} → {now:?}");
        }
    }
}
