//! 标签循环、切换 / 关闭不抢窗口焦点、派生状态重置。

use super::*;

/// Ctrl+Tab 在两个标签之间循环。
#[test]
fn cycling_wraps_between_tabs() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "a\n");
    handle
        .update(&mut vis, |e, _, cx| {
            e.new_tab(cx);
            assert_eq!(e.active_tab, 1);
            // 从最后一个往后 = 回到第一个
            let n = e.tabs.len();
            let next = (e.active_tab + 1) % n;
            e.switch_tab(next, cx);
            assert_eq!(e.active_tab, 0);
        })
        .unwrap();
}

/// 切标签**不能**重设 `pending_focus`（回归测试）。
///
/// 那个标志的语义是「窗口刚打开、还没抢过焦点」。render 里它会把流程带到
/// `window.activate_window()` + `focus.focus()`。切标签时设它，
/// 等于每切一次都去抢一次窗口激活 —— 真机上表现为 **Ctrl+N 直接未响应**：
/// 切换激活引起焦点变化，焦点变化又要求再激活，两边互相抽。
///
/// 这条测试的写法刻意很朴素（只断言一个 bool），因为要防的正是
/// 「看起来无害的一行赋值」。它抓不到未来所有焦点相关的问题，
/// 但能抓住这个具体回归。
#[test]
fn switching_tabs_does_not_re_steal_window_focus() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "# one\n");
    handle
        .update(&mut vis, |e, _, cx| {
            // 模拟「窗口已经完成过首次抢焦点」
            e.pending_focus = false;
            e.new_tab(cx);
            assert!(!e.pending_focus, "新建标签后不应重设 pending_focus");
            e.switch_tab(0, cx);
            assert!(!e.pending_focus, "切回旧标签后不应重设 pending_focus");
        })
        .unwrap();
}

/// 同上：关标签也不该重设焦点标志。
#[test]
fn closing_a_tab_does_not_re_steal_window_focus() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "# one\n");
    handle
        .update(&mut vis, |e, _, cx| {
            e.pending_focus = false;
            e.new_tab(cx);
            e.pending_focus = false;
            e.close_tab(1, cx);
            assert!(!e.pending_focus, "关标签后不应重设 pending_focus");
        })
        .unwrap();
}

/// **切标签必须重置派生状态**（整体检查抓到的泄漏）：
/// 查找面板开着时切标签，查找框与高亮跟着新文档走；媒体/行内数学
/// 缓存、组字状态、分栏同步守卫同理。早先 `load_tab_state` 只清了
/// 几何与表格类，这一组漏了 —— 症状是「A 标签开着查找，切到 B
/// 还按 A 的内容过滤」。
#[test]
fn switching_tabs_resets_derived_state() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "AAA\n");
    handle
        .update(&mut vis, |e, _, cx| {
            e.search.open = true;
            e.new_tab(cx);
            assert!(e.doc.text().is_empty(), "已在新标签");
        })
        .unwrap();
    handle
        .read_with(&vis, |e, _| {
            // 查找面板**保留**（面板属于视图层，不是文档），但必须
            // 强制按新文档重搜：revision 被置 MAX、旧命中已清空。
            assert!(e.search.open, "查找面板跨标签保留（VS Code 式）");
            assert!(
                e.search.matches.is_empty(),
                "旧文档的命中坐标一条不能留（refresh_search 已按新文档重置）"
            );
            assert_eq!(
                e.search.revision,
                e.doc.revision(),
                "revision 应与新文档同步（空 query 时 refresh_search 直接落值）"
            );
            // 组字/浮层属于旧文档的文本状态，必须清
            assert!(e.marked_is_none_for_test());
            assert!(e.link_popup.is_none());
        })
        .unwrap();
}
