//! 孤儿恢复草稿还原为新标签、启动计数与欢迎页。

use super::*;
use crate::session::{read_recovery, write_recovery, Recovery};

// ═══════════════════════════════════════════════════════════════
//  崩溃恢复的跨槽位草稿（BACKLOG F-03）
// ═══════════════════════════════════════════════════════════════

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
    let (vis, handle) = editor_with(cx, "占位。\n");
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

/// 欢迎页只在「一份文档都没开」时出现：新建直接进入编辑（光标在第一行、
/// 占位提示「写点什么…」），关掉最后一个标签又回到欢迎页。占位只是绘制，
/// 不进文档；输入法组字（哪怕组字串为空）也要把它藏起来。
#[test]
fn welcome_only_when_nothing_is_open_and_new_goes_straight_to_editing() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "");
    handle
        .update(&mut vis, |e, _, cx| {
            assert!(e.welcome_visible(), "启动时什么都没开：欢迎页");
            assert!(!e.placeholder_visible());
            e.new_tab(cx);
            assert_eq!(e.tabs.len(), 1, "新建就用这张白纸，不在后面再开一个标签");
            assert!(!e.welcome_visible(), "新建后直接编辑");
            assert!(e.placeholder_visible(), "空文档给占位提示");
            assert_eq!(e.doc.selection().head, 0, "光标在第一行");
            assert_eq!(e.doc.text(), "", "占位不进文档");
            e.marked = Some(0..0);
            assert!(!e.placeholder_visible(), "组字中不显示占位");
            e.marked = None;
            e.new_tab(cx);
            assert_eq!(e.tabs.len(), 2);
            assert!(!e.welcome_visible(), "又一个新建的空标签也不是欢迎页");
            e.close_tab(1, cx);
            e.close_tab(0, cx);
            assert!(e.welcome_visible(), "关掉最后一个标签：回到欢迎页");
        })
        .unwrap();
    vis.simulate_keystrokes("a");
    handle
        .update(&mut vis, |e, _, _| {
            assert!(!e.welcome_visible() && !e.placeholder_visible(), "在白纸上输入即开始编辑");
            assert_eq!(e.doc.text(), "a");
        })
        .unwrap();
}
