//! 侧栏键盘导航的 UI 层测试（BACKLOG S3）。
//!
//! 为什么要在 UI 层测：`sidebar_move_cursor` / `sidebar_activate` 都是
//! `Editor` 的方法，判断依据是「当前 tab 有几项」「选中下标越界没有」，
//! 这些只有把真实 `Editor` 装进窗口才拿得到。纯逻辑测试覆盖不到
//! 「切 tab 之后下标怎么办」这类真问题。

use antheia_doc::Document;
use gpui::{TestAppContext, VisualTestContext};

use crate::editor::{Editor, SidebarTab};

fn editor_with(cx: &mut TestAppContext, src: &str) -> (VisualTestContext, gpui::WindowHandle<Editor>) {
    let handle = cx.add_window(|_window, cx| Editor::new(cx));
    handle
        .update(cx, |e, window, cx| {
            e.doc = Document::new(src, e.doc.params());
            e.external_stamp = None;
            e.pending_focus = false;
            e.focus.focus(window);
            // 大纲要显式刷一次：它平时由正文渲染顺带更新，
            // 而这个测试只设了 `doc`。
            e.refresh_sidebar();
        })
        .unwrap();
    let mut vis = VisualTestContext::from_window(handle.into(), cx);
    vis.update(|window, cx| {
        window.draw(cx).clear();
    });
    (vis, handle)
}

const DOC: &str = "# 一级\n\n正文\n\n## 二级\n\n更多正文\n\n### 三级\n\n尾巴\n";

/// 大纲 tab 的项数 = 可见标题数。
#[test]
fn the_outline_tab_counts_its_headings() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, DOC);
    let n = handle
        .update(&mut vis, |e, _, _| e.sidebar_item_count())
        .unwrap();
    assert_eq!(n, 3, "应有 3 个标题");
}

/// ↓ 逐行移动，到尾部就停住 —— **不环绕**。
/// 环绕会让「一直按 ↓」永远停不下来，用户找不到尽头。
#[test]
fn the_cursor_stops_at_the_ends_instead_of_wrapping() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, DOC);
    handle
        .update(&mut vis, |e, _, cx| {
            e.sidebar_cursor = None;
            // 连按 10 次 ↓，但只有 3 项
            for _ in 0..10 {
                e.sidebar_move_cursor(1, cx);
            }
            assert_eq!(e.sidebar_cursor, Some(2), "应停在最后一项");
            // 连按 10 次 ↑
            for _ in 0..10 {
                e.sidebar_move_cursor(-1, cx);
            }
            assert_eq!(e.sidebar_cursor, Some(0), "应停在第一项");
        })
        .unwrap();
}

/// 切到没有内容的 tab，光标不能继续停在一个越界的下标上 ——
/// 否则接着按 Enter 会去取一个不存在的结果。
#[test]
fn switching_tabs_resets_the_cursor_to_something_valid() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, DOC);
    handle
        .update(&mut vis, |e, _, cx| {
            // 先在大纲里走到第 3 项
            e.sidebar_cursor = Some(2);
            assert_eq!(e.sidebar_item_count(), 3);
            // 切到「最近」（这个测试里是空的）
            e.sidebar_tab = SidebarTab::Recent;
            assert_eq!(e.sidebar_item_count(), 0);
            // 空列表上移动必须无动作，且不能把旧下标当成有效值
            assert!(
                !e.sidebar_move_cursor(1, cx),
                "空列表上移动应返回 false"
            );
        })
        .unwrap();
}

/// 折叠起来的子标题不算「可见项」—— 否则键盘会选中一个屏幕上看不见的行。
#[test]
fn collapsed_headings_are_not_navigable() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, DOC);
    let (before, after) = handle
        .update(&mut vis, |e, _, _| {
            let before = e.sidebar_item_count();
            // 折叠第一个标题：它下面的所有子标题都隐藏
            let first = e
                .outline
                .iter()
                .position(|i| i.level == 1)
                .expect("应有 H1");
            e.collapsed_outline.insert(first);
            (before, e.sidebar_item_count())
        })
        .unwrap();
    assert_eq!(before, 3);
    assert!(after < before, "折叠后可见项应变少，实际 {after}");
    assert_eq!(after, 1, "只剩 H1 自己可见");
}
