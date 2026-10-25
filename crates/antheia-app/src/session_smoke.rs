//! 会话持久化的 UI 层测试（BACKLOG P3 状态一族）。
//!
//! 持久化 bug 的共同特征：**当时一切正常，重启后才现形** —— 内存字段
//! 都是对的，只有 settings.json 少了东西。所以每条测试都验「做完操作
//! 之后，磁盘上的 settings.json 真的多了什么」，而不是盯内存字段。

use antheia_doc::Document;
use gpui::{TestAppContext, VisualTestContext};

use crate::editor::Editor;
use crate::session;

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

/// Ctrl+Shift+T 切主题要落盘 —— 早先只有标题栏/设置面板那条路写，
/// 快捷键切完重启就回退。
///
/// 两次切换之间把动画**走完**（生产上是 ticker 逐帧排，14 帧 ≈220ms）：
/// 动画进行中再按，渲染层的混合值会把外观拨回起始侧，方向判定按
/// `target` 算 —— 快速连按是「重新朝目标去」而不是「立刻反向」。
#[test]
fn theme_toggle_from_the_keyboard_is_persisted() {
    let cx = &mut TestAppContext::single();
    let (mut vis, _handle) = editor_with(cx, "x\n");
    let before = session::load().dark_theme;
    vis.simulate_keystrokes("ctrl-shift-t");
    for _ in 0..crate::editor::THEME_ANIM_FRAMES + 2 {
        vis.update(|window, cx| {
            window.draw(cx);
        });
    }
    let after = session::load().dark_theme;
    assert_ne!(before, after, "快捷键切主题必须写进 settings.json");
    // 动画走完后再切一次，回到原样（排除「单向写死」）
    vis.simulate_keystrokes("ctrl-shift-t");
    for _ in 0..crate::editor::THEME_ANIM_FRAMES + 2 {
        vis.update(|window, cx| {
            window.draw(cx);
        });
    }
    assert_eq!(session::load().dark_theme, before);
}

/// Ctrl+\ 切侧栏要落盘。
#[test]
fn sidebar_toggle_from_the_keyboard_is_persisted() {
    let cx = &mut TestAppContext::single();
    let (mut vis, _handle) = editor_with(cx, "x\n");
    assert!(!session::load().sidebar, "前置：默认收起");
    vis.simulate_keystrokes("ctrl-\\");
    assert!(session::load().sidebar, "快捷键开侧栏必须写进 settings.json");
}

/// Ctrl+0 字号复位要落盘 —— 它和 Ctrl+= / Ctrl+- 共用持久化，
/// 之前复位那条路径不写，重启字号回退。
#[test]
fn zoom_reset_from_the_keyboard_is_persisted() {
    let cx = &mut TestAppContext::single();
    let (mut vis, _handle) = editor_with(cx, "x\n");
    vis.simulate_keystrokes("ctrl-=");
    assert_eq!(
        session::load().font_size,
        17.0,
        "前置：放大一步且已落盘（17.0）"
    );
    vis.simulate_keystrokes("ctrl-0");
    assert_eq!(session::load().font_size, 16.0, "复位必须写回默认字号");
}

/// **关掉一个只读的标签，阅读位置也要留下来。**
///
/// 早先位置只在保存成功时写 —— 看文档不需要保存，于是「看了一半、
/// 关掉、明天再开」回到顶部。
#[test]
fn closing_a_read_only_tab_remembers_the_reading_position() {
    let cx = &mut TestAppContext::single();
    let dir = std::env::temp_dir().join(format!("antheia-pos-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("read.md");
    std::fs::write(&file, "第一行\n第二行\n第三行\n").unwrap();

    let (mut vis, handle) = editor_with(cx, "占位\n");
    handle
        .update(&mut vis, |e, _, cx| {
            e.open_path(file.clone(), cx);
        })
        .unwrap();
    vis.run_until_parked();

    let at = handle
        .read_with(&vis, |e, _| e.doc.source().find("第二行").unwrap())
        .unwrap();
    handle
        .update(&mut vis, |e, _, cx| {
            e.doc
                .set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();

    // 不脏 → 直接关（内部先 save_tab_state，位置在那里落盘）
    handle
        .update(&mut vis, |e, _, cx| {
            e.request_close_active_tab(cx);
        })
        .unwrap();

    let key = file.to_string_lossy().to_string();
    let rec = session::load()
        .recent
        .into_iter()
        .find(|r| r.path == key)
        .expect("打开过的文件应在最近列表里");
    assert_eq!(rec.cursor, at, "只读关闭也要把光标位置写进最近文件");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 关窗路径把窗口几何写进 settings（启动时还原用）。
///
/// 测试窗口由 harness 以 `Windowed` 态创建（边界是「最大化尺寸」），
/// 所以这里验证的是 **Windowed 分支**：位置/大小按当前窗口落盘。
/// Maximized 分支（保留上次窗口化边界、只翻转标记）是真机才有的
/// 状态，无头环境造不出来。
#[test]
fn closing_the_window_saves_its_geometry() {
    let cx = &mut TestAppContext::single();
    let (mut vis, handle) = editor_with(cx, "x\n");
    handle
        .update(&mut vis, |e, window, _| {
            e.save_window_geometry(window);
        })
        .unwrap();
    let geom = session::load().window.expect("几何应已落盘");
    assert!(!geom.maximized);
    assert!(geom.w > 100.0 && geom.h > 100.0, "窗口尺寸应被记录：{geom:?}");
}
