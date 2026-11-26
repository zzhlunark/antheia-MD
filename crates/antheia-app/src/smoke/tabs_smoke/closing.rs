//! 关闭标签（脏文档确认、末个标签、左侧标签）与按路径打开去重 / 复用空白标签。

use super::*;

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
