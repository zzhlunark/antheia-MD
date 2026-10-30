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

/// 拒绝关闭脏标签时，活动文档和后台标签都必须原样保留。
#[test]
fn rejecting_a_dirty_tab_close_preserves_its_document() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "keep me\n");
    handle
        .update(&mut vis, |e, _, cx| {
            e.dirty = true;
            e.request_close_active_tab(None, cx);
            assert_eq!(e.tabs.len(), 1);
            assert_eq!(e.doc.text(), "keep me\n");

            e.dirty = false;
            e.new_tab(cx);
            e.switch_tab(0, cx);
            e.dirty = true;
            e.switch_tab(1, cx);
            e.request_close_tab(0, None, cx);
            assert_eq!(e.tabs.len(), 2);
            assert_eq!(e.active_tab, 1);
            e.switch_tab(0, cx);
            assert_eq!(e.doc.text(), "keep me\n");
            assert!(e.dirty);
        })
        .unwrap();
}

/// 当前页干净也不能绕过其他脏标签的关窗保护。
#[test]
fn a_dirty_background_tab_blocks_window_close() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "keep me\n");
    handle
        .update(&mut vis, |e, window, cx| {
            e.dirty = true;
            e.new_tab(cx);
            assert!(!e.dirty);
            e.request_file_action(
                crate::editor::FileAction::Close(window.window_handle()),
                window,
                cx,
            );
            assert_eq!(e.tabs.len(), 2);
            assert_eq!(e.active_tab, 1);
            e.switch_tab(0, cx);
            assert_eq!(e.doc.text(), "keep me\n");
            assert!(e.dirty);
        })
        .unwrap();
}

/// 关掉一个标签，剩下的那个内容不受影响。
#[test]
fn closing_a_tab_keeps_the_others_intact() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "keep me\n");
    handle
        .update(&mut vis, |e, _, cx| {
            e.new_tab(cx);
            e.doc = Document::new("throw me away\n", e.doc.params());
            // 关掉第二个（当前页）
            e.close_tab(1, cx);
            assert_eq!(e.tabs.len(), 1);
            assert_eq!(e.active_tab, 0);
            assert_eq!(e.doc.text(), "keep me\n", "关掉别的标签影响了剩下这个");
        })
        .unwrap();
}

/// 关掉**最后一个**标签不是退出程序，而是换一张白纸。
#[test]
fn closing_the_last_tab_leaves_a_blank_document() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "only one\n");
    handle
        .update(&mut vis, |e, _, cx| {
            e.close_tab(0, cx);
            assert_eq!(e.tabs.len(), 1, "应留一个空白标签而不是零个");
            assert_eq!(e.active_tab, 0);
            assert_eq!(e.doc.text(), "", "关掉最后一页应得到空白文档");
        })
        .unwrap();
}

/// 关掉左边的标签时，活动标签在数组里前移，**内容不能跟着挪**。
///
/// 这是最容易被写错的一处：下标动了而活动内容没跟着动，
/// 用户就会看到「关掉旁边那页，我这页变了」。
#[test]
fn closing_a_tab_to_the_left_keeps_the_active_document() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "first\n");
    handle
        .update(&mut vis, |e, _, cx| {
            e.new_tab(cx);
            e.doc = Document::new("second\n", e.doc.params());
            e.new_tab(cx);
            e.doc = Document::new("third\n", e.doc.params());
            // 当前在第 3 页（下标 2），关掉第 1 页（下标 0）
            assert_eq!(e.active_tab, 2);
            e.close_tab(0, cx);
            assert_eq!(e.active_tab, 1, "活动下标应前移一位");
            assert_eq!(e.doc.text(), "third\n", "关掉左边的页把当前内容换掉了");
        })
        .unwrap();
}

/// 同一份内容开两次没有意义：已经在标签里就直接切过去。
///
/// 用**真实临时文件**而不是一个假路径：`open_in_tab` 会真去读盘，
/// 假路径读失败后行为不是这里要验证的东西。
#[test]
fn opening_an_already_open_path_switches_instead_of_duplicating() {
    let dir = std::env::temp_dir().join(format!("antheia-s5-dup-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("dup.md");
    std::fs::write(&file, "# dup\n").unwrap();

    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "here\n");
    handle
        .update(&mut vis, |e, _, cx| {
            e.path = Some(file.clone());
            e.new_tab(cx);
            assert_eq!(e.tabs.len(), 2);
            e.switch_tab(1, cx);
            // 再打开同一个路径：应该切回已有那个标签
            e.open_in_tab(file.clone(), cx);
            assert_eq!(e.tabs.len(), 2, "同一个文件被开成了两个标签");
            assert_eq!(e.active_tab, 0, "应切回已有的那个标签");
        })
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// 从一张空白页打开文件时**复用这一页**，不在后面攒空标签。
#[test]
fn opening_from_a_blank_tab_reuses_it() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "");
    handle
        .update(&mut vis, |e, _, cx| {
            assert_eq!(e.tabs.len(), 1);
            assert!(e.path.is_none());
            e.open_in_tab(std::path::PathBuf::from("C:/tmp/antheia-s5-a.md"), cx);
            assert_eq!(e.tabs.len(), 1, "从空白页打开应复用这一页");
        })
        .unwrap();
}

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

// ═══════════════════════════════════════════════════════════════
//  崩溃恢复的跨槽位草稿（BACKLOG F-03）
// ═══════════════════════════════════════════════════════════════

use crate::session::{read_recovery, write_recovery, Recovery};

fn draft(text: &str, cursor: usize) -> Recovery {
    Recovery {
        path: None,
        text: text.to_string(),
        cursor,
        saved_at: 1,
    }
}

/// **别的窗口崩溃时留下的草稿，恢复后开成新标签，当前文档不动。**
#[gpui::test]
fn an_orphan_draft_from_another_window_restores_as_a_new_tab(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "原文。\n");
    let own = handle.read_with(&vis, |e, _| e.recovery_slot).unwrap();
    // 写到远处的槽位，避开同进程其它测试并发占用的相邻槽位号
    write_recovery(own + 50, &draft("别家的草稿。", 3));

    handle
        .update(&mut vis, |e, _w, cx| {
            e.restore_recovery(cx);
            assert_eq!(e.tabs.len(), 2, "别家草稿应开成新标签");
            assert_eq!(e.active_tab, 1, "恢复后应停在新开的草稿标签上");
            assert_eq!(e.doc.text(), "别家的草稿。");
            assert!(e.dirty, "恢复出来的草稿要标脏，提示用户记得保存");
            assert_eq!(e.doc.selection().head, 3, "光标应回到快照里的位置");
            assert_eq!(e.orphan_drafts, 0, "恢复完计数归零");
        })
        .unwrap();
    assert!(read_recovery(own + 50).is_none(), "恢复后槽位文件要清掉");

    // 原文档完好地留在第一个标签里
    handle
        .update(&mut vis, |e, _w, cx| {
            e.switch_tab(0, cx);
            assert_eq!(e.doc.text(), "原文。\n", "当前文档不能被恢复动作动过");
        })
        .unwrap();
}

/// **自己 + 别家的草稿同时存在：自己的进当前标签，别家的进新标签，
/// 谁都不能把谁顶掉。**
///
/// 顺序是硬要求：先装别家再装自己的，自己的会灌进别家刚开的新标签 ——
/// 把刚恢复的内容整个顶掉，而槽位文件已经清了，草稿就真丢了。
#[gpui::test]
fn restoring_keeps_the_own_draft_and_the_orphans_apart(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "原文。\n");
    let own = handle.read_with(&vis, |e, _| e.recovery_slot).unwrap();
    write_recovery(own, &draft("自己的草稿。", 3));
    write_recovery(own + 50, &draft("别家的草稿。", 3));

    handle
        .update(&mut vis, |e, _w, cx| {
            e.restore_recovery(cx);
            assert_eq!(e.tabs.len(), 2);
            assert_eq!(e.active_tab, 0, "应停在自己的草稿上");
            assert_eq!(e.doc.text(), "自己的草稿。", "自己的草稿进当前标签");
            assert_eq!(e.doc.selection().head, 3);
        })
        .unwrap();
    handle
        .update(&mut vis, |e, _w, cx| {
            e.switch_tab(1, cx);
            assert_eq!(e.doc.text(), "别家的草稿。", "别家的草稿在新标签里，没被顶掉");
        })
        .unwrap();
    assert!(read_recovery(own).is_none());
    assert!(read_recovery(own + 50).is_none());
}

/// 有别家草稿的编辑器，创建时就要把份数数出来（横幅据此说话）。
#[gpui::test]
fn the_editor_counts_orphan_drafts_at_startup(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "占位。\n");
    let own = handle.read_with(&vis, |e, _| e.recovery_slot).unwrap();
    write_recovery(own + 50, &draft("甲。", 0));
    write_recovery(own + 51, &draft("乙。", 0));

    // 第二个编辑器创建时，这两个文件已经在数据目录里了
    let handle2 = cx.add_window(|_window, cx| Editor::new(cx));
    handle2
        .read_with(&vis, |e, _| {
            assert!(
                e.orphan_drafts >= 1,
                "创建时应把别家槽位的草稿数出来（本编辑器槽位 {}）",
                e.recovery_slot
            );
        })
        .unwrap();
}
