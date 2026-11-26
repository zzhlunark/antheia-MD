//! 新建标签与来回切换：内容、光标、滚动位置、脏状态各自保留。

use super::*;

/// 新标签独立存在，不抢走原来那份内容。
#[test]
fn a_new_tab_does_not_disturb_the_existing_one() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "# 第一份\n");
    handle
        .update(&mut vis, |e, _, cx| {
            assert_eq!(e.tabs.len(), 1, "启动时应有 1 个标签");
            e.new_tab(cx);
            assert_eq!(e.tabs.len(), 2);
            assert_eq!(e.active_tab, 1);
            assert_eq!(e.doc.text(), "", "新标签应是空文档");
            // 切回第一个，内容必须还在
            e.switch_tab(0, cx);
            assert_eq!(e.active_tab, 0);
            assert_eq!(e.doc.text(), "# 第一份\n");
        })
        .unwrap();
}

/// 这是多标签的**核心不变量**：两个标签各存各的内容，来回切不串。
#[test]
fn content_survives_switching_back_and_forth() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "AAA\n");
    handle
        .update(&mut vis, |e, _, cx| {
            e.new_tab(cx);
            // 在第二个标签里写点不一样的东西
            e.doc = Document::new("BBB\n", e.doc.params());
            // 切回第一个
            e.switch_tab(0, cx);
            assert_eq!(e.doc.text(), "AAA\n", "第一个标签的内容被串掉了");
            // 再切第二个
            e.switch_tab(1, cx);
            assert_eq!(e.doc.text(), "BBB\n", "第二个标签的内容被串掉了");
            // 再切一次第一个，确认不是「只对一次」
            e.switch_tab(0, cx);
            assert_eq!(e.doc.text(), "AAA\n");
        })
        .unwrap();
}

/// 光标位置跟着标签走 —— 切回来还在原地。
#[test]
fn caret_position_is_restored_on_switch() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "0123456789\n");
    handle
        .update(&mut vis, |e, _, cx| {
            // 第一个标签：光标放到 5
            e.doc.set_selection_raw(antheia_doc::Selection::caret(5));
            e.new_tab(cx);
            assert_eq!(e.doc.selection().head, 0, "新标签光标应在开头");
            // 新标签里写点东西、光标放到 3
            e.doc = Document::new("abcdefgh\n", e.doc.params());
            e.doc.set_selection_raw(antheia_doc::Selection::caret(3));
            // 切回第一个：光标应还在 5
            e.switch_tab(0, cx);
            assert_eq!(e.doc.selection().head, 5, "切回来光标位置丢了");
            // 再切到第二个：光标应还在 3
            e.switch_tab(1, cx);
            assert_eq!(e.doc.selection().head, 3, "切回来光标位置丢了");
        })
        .unwrap();
}

/// 滚动位置也跟标签走 —— 切走再切回来不能跳回顶部。
#[test]
fn scroll_position_is_restored_on_switch() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "AAA\n");
    handle
        .update(&mut vis, |e, _, cx| {
            e.scroll
                .set_offset(gpui::point(gpui::px(0.0), gpui::px(-500.0)));
            e.new_tab(cx);
            assert_eq!(
                f32::from(e.scroll.offset().y),
                0.0,
                "新标签应从顶部开始"
            );
            e.scroll
                .set_offset(gpui::point(gpui::px(0.0), gpui::px(-120.0)));
            e.switch_tab(0, cx);
            assert_eq!(
                f32::from(e.scroll.offset().y),
                -500.0,
                "切回来滚动位置丢了"
            );
            e.switch_tab(1, cx);
            assert_eq!(
                f32::from(e.scroll.offset().y),
                -120.0,
                "第二次切换也该恢复"
            );
        })
        .unwrap();
}

/// 脏标记是**每标签**的：一个改了不该让另一个也显示脏点。
#[test]
fn dirty_state_is_tracked_per_tab() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "clean\n");
    handle
        .update(&mut vis, |e, _, cx| {
            assert!(!e.dirty, "刚打开不该是脏的");
            // 第一个标签改脏
            e.dirty = true;
            e.new_tab(cx);
            assert!(!e.dirty, "新标签应是干净的");
            // 标签条上：第 0 页脏，第 1 页干净
            let labels = e.tab_labels();
            assert!(labels[0].1, "第 0 页应显示脏");
            assert!(!labels[1].1, "第 1 页不该显示脏");
            // 切回去，脏标记必须还在
            e.switch_tab(0, cx);
            assert!(e.dirty, "切回来脏标记丢了");
        })
        .unwrap();
}
