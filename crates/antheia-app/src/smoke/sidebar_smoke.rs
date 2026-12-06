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
        .update(cx, |e, window, _cx| {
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

// ── 文件管理：重命名 / 删除 / 慢双击 / 选区字数 ────────────────

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "antheia-sidebar-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 重命名当前文件：磁盘改名、活动标签与「最近」跟着换身份，扩展名保留。
#[test]
fn renaming_the_open_file_remaps_tab_and_recent() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "正文\n");
    let dir = temp_dir("rename");
    let old = dir.join("甲.md");
    std::fs::write(&old, "正文\n").unwrap();
    let new = dir.join("乙.md");
    handle
        .update(&mut vis, |e, window, cx| {
            e.settings.show_file_extensions = true;
            e.path = Some(old.clone());
            e.sync_active_tab_meta();
            e.settings.recent.insert(
                0,
                crate::session::RecentFile { path: old.to_string_lossy().into(), opened_at: 0, cursor: 0, scroll: 0.0 },
            );
            e.start_rename(old.clone(), window, cx);
            let field = e.rename_field().expect("应进入原位重命名");
            // 显示扩展名时给完整文件名、只预选主文件名
            field.update(cx, |f, _| {
                assert_eq!(f.text, "甲.md");
                assert_eq!(&f.text[f.selection()], "甲");
            });
            field.update(cx, |f, cx| f.set_text("乙.md".into(), cx));
            e.commit_rename(true, window, cx);
            assert!(e.rename_field().is_none(), "确认后输入框收起");
            assert_eq!(e.path.as_deref(), Some(new.as_path()));
            assert_eq!(e.tabs[e.active_tab].path.as_deref(), Some(new.as_path()));
            assert_eq!(e.settings.recent[0].path, new.to_string_lossy());
        })
        .unwrap();
    assert!(new.exists() && !old.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// 失焦确认、重名不覆盖：目标已存在时原文件纹丝不动，输入框也收起。
#[test]
fn blur_commit_never_overwrites_an_existing_file() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "");
    let dir = temp_dir("clash");
    let a = dir.join("a.md");
    let b = dir.join("b.md");
    std::fs::write(&a, "A").unwrap();
    std::fs::write(&b, "B").unwrap();
    handle
        .update(&mut vis, |e, window, cx| {
            e.settings.show_file_extensions = false;
            e.start_rename(a.clone(), window, cx);
            let field = e.rename_field().unwrap();
            field.update(cx, |f, _| assert_eq!(f.text, "a"));
            field.update(cx, |f, cx| f.set_text("b".into(), cx));
            e.commit_rename(false, window, cx);
            assert!(e.rename_field().is_none());
        })
        .unwrap();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "A");
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "B");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 删除当前文件后「撤销」：字节原样写回，文档重新挂回原路径。
#[test]
fn deleting_the_open_file_can_be_undone() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "内容\n");
    let dir = temp_dir("delete");
    let path = dir.join("删.md");
    std::fs::write(&path, "内容\r\n").unwrap();
    handle
        .update(&mut vis, |e, _, cx| {
            e.path = Some(path.clone());
            e.delete_file_now(path.clone(), cx);
            assert!(!path.exists());
            assert!(e.path.is_none(), "删掉的是当前文件：变成未命名，内容留在内存");
            let toast = e.toast().expect("应有提示条");
            assert_eq!(
                toast.action.map(|a| a.kind),
                Some(crate::editor::ToastActionKind::RestoreDeleted)
            );
            e.restore_deleted(cx);
            assert_eq!(e.path.as_deref(), Some(path.as_path()));
        })
        .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"\xe5\x86\x85\xe5\xae\xb9\r\n");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 慢双击：已选中的行隔 0.5~2 秒再点一下进重命名；快双击、隔太久都不进。
#[test]
fn slow_second_click_on_the_selected_row_starts_rename() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "");
    let dir = temp_dir("slow");
    let path = dir.join("x.md");
    std::fs::write(&path, "").unwrap();
    let ago = |ms| std::time::Instant::now().checked_sub(std::time::Duration::from_millis(ms)).unwrap();
    handle
        .update(&mut vis, |e, window, cx| {
            e.sidebar_cursor = Some(0);
            for (ms, renames) in [(100, false), (5000, false), (800, true)] {
                e.sidebar_cursor = Some(0);
                e.sidebar_last_click = Some((path.clone(), ago(ms)));
                e.sidebar_file_clicked(0, path.clone(), 1, window, cx);
                assert_eq!(e.rename_field().is_some(), renames, "间隔 {ms}ms");
            }
        })
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// 有选区时状态区报「已选 N 字」，没有选区报全文。
#[test]
fn the_stats_label_reports_the_selection() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "你好 world\n");
    handle
        .update(&mut vis, |e, _, _| {
            e.word_stats = Some(crate::word_stats::count_document(e.doc.rope()));
            e.doc.set_selection_raw(antheia_doc::Selection { anchor: 0, head: "你好 wo".len() });
            e.refresh_selection_chars();
            assert_eq!(e.stats_label().as_deref(), Some("已选 4 字"));
            e.doc.set_selection_raw(antheia_doc::Selection::caret(0));
            e.refresh_selection_chars();
            assert_eq!(e.stats_label().as_deref(), Some("7 字"));
        })
        .unwrap();
}

/// 侧栏开合：动画期间布局不动（内容区宽度不变、不重排），正文只做绘制平移；
/// 播完一次性提交宽度，提交后正文栏正好落在平移终点（宽度变化的一半）——
/// 文字不跳。收起同理，反方向。
#[test]
fn the_sidebar_slide_commits_its_width_once_without_moving_the_text() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, DOC);
    let draw = |vis: &mut VisualTestContext| vis.update(|window, cx| window.draw(cx).clear());
    let probe = |vis: &mut VisualTestContext| {
        handle
            .read_with(vis, |e, _| {
                (e.content_area_width, e.rows[0].box_.text_left, e.doc_shift_x, e.sidebar_layout_open)
            })
            .unwrap()
    };
    handle
        .update(&mut vis, |e, _, cx| {
            e.sidebar = false;
            e.sidebar_w = crate::editor::SIDEBAR_W;
            cx.notify();
        })
        .unwrap();
    draw(&mut vis);
    let (w0, x0, _, open0) = probe(&mut vis);
    assert!(!open0);
    let slot = crate::editor::SIDEBAR_W + crate::editor::SIDEBAR_DRAG_W;
    let (mut w_start, mut x_start) = (w0, x0);
    for expanding in [true, false] {
        handle.update(&mut vis, |e, window, cx| e.toggle_sidebar(window, cx)).unwrap();
        std::thread::sleep(crate::motion::FAST / 2);
        draw(&mut vis);
        let (w_mid, x_mid, shift, open) = probe(&mut vis);
        assert_eq!(open, !expanding, "动画期间布局保持起播前");
        assert_eq!(w_mid, w_start, "动画期间内容区宽度不变（不重排）");
        assert!(shift.abs() > 1.0 && shift.abs() < slot / 2.0, "正文在做绘制平移：{shift}");
        assert!((x_mid - (x_start + shift)).abs() < 0.01, "平移就是正文的全部位移");

        std::thread::sleep(crate::motion::BASE);
        draw(&mut vis);
        let (w_end, x_end, shift_end, open_end) = probe(&mut vis);
        assert_eq!(open_end, expanding, "播完提交布局");
        assert_eq!(shift_end, 0.0, "静止时不平移");
        let delta = if expanding { -slot } else { slot };
        assert_eq!(w_end, w_start + delta);
        let landing = x_start + if expanding { slot / 2.0 } else { -slot / 2.0 };
        assert!((x_end - landing).abs() < 0.5, "提交后正文落在平移终点：{x_end} vs {landing}");
        (w_start, x_start) = (w_end, x_end);
    }
}
