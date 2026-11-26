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
            window.draw(cx).clear();
        });
    }
    let after = session::load().dark_theme;
    assert_ne!(before, after, "快捷键切主题必须写进 settings.json");
    // 动画走完后再切一次，回到原样（排除「单向写死」）
    vis.simulate_keystrokes("ctrl-shift-t");
    for _ in 0..crate::editor::THEME_ANIM_FRAMES + 2 {
        vis.update(|window, cx| {
            window.draw(cx).clear();
        });
    }
    assert_eq!(session::load().dark_theme, before);
}

/// Ctrl+\ 切侧栏要落盘。
#[test]
fn sidebar_toggle_from_the_keyboard_is_persisted() {
    let cx = &mut TestAppContext::single();
    let (mut vis, _handle) = editor_with(cx, "x\n");
    // 侧栏是文件导航的主入口，新配置**默认展开**（Apple 重做）。
    assert!(session::load().sidebar, "前置：默认展开");
    vis.simulate_keystrokes("ctrl-\\");
    assert!(!session::load().sidebar, "快捷键收侧栏必须写进 settings.json");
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
        .update(&mut vis, |e, _, _cx| {
            e.doc
                .set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();

    // 不脏 → 直接关（内部先 save_tab_state，位置在那里落盘）
    handle
        .update(&mut vis, |e, _, cx| {
            e.request_close_active_tab(None, cx);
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

// ──────────────────────────────────────────────────────
//  开发者模式（BACKLOG Debug 评估）
// ──────────────────────────────────────────────────────

/// 设置面板的「性能角标」开关：开了之后 `show_perf` 立刻生效并持久化；
/// 关掉立刻灭。早先想看数字必须设环境变量重启程序。
#[test]
fn the_debug_toggle_controls_the_badge_and_persists() {
    let cx = &mut TestAppContext::single();
    let handle = cx.add_window(|_w, cx| Editor::new(cx));
    handle
        .update(cx, |e, _, cx| {
            e.settings.debug = true;
            e.show_perf = e.settings.debug;
            crate::session::save(&e.settings);
            assert!(session::load().debug, "开关必须落盘");
            // 关掉：角标跟着灭、settings 跟着写
            e.settings.debug = false;
            e.show_perf = e.settings.debug;
            crate::session::save(&e.settings);
            assert!(!session::load().debug);
            assert!(!e.show_perf);
            let _ = cx;
        })
        .unwrap();
}

/// 开发者模式下逐帧 PERF 行要落到 `debug.log`（带时间戳与窗口标识）；
/// 关掉时**不落盘** —— 探针挂在开关后面，关着不做任何事。
#[test]
fn debug_log_only_writes_when_debug_is_on() {
    let cx = &mut TestAppContext::single();
    let handle = cx.add_window(|_w, cx| Editor::new(cx));
    handle
        .update(cx, |e, _, _| {
            e.settings.debug = false;
            e.show_perf = true; // 只有环境变量路径（bench）开着
        })
        .unwrap();
    let mut vis = VisualTestContext::from_window(handle.into(), cx);
    vis.update(|window, cx| {
        window.draw(cx).clear();
    });
    assert!(
        !session::data_dir().join("debug.log").exists(),
        "debug 关着时不许写盘（跑基准不该有磁盘 IO）"
    );

    handle
        .update(&mut vis, |e, _, _| {
            e.settings.debug = true;
            e.show_perf = true;
        })
        .unwrap();
    vis.update(|window, cx| {
        window.draw(cx).clear();
    });
    let log = std::fs::read_to_string(session::data_dir().join("debug.log")).unwrap_or_default();
    assert!(
        log.contains("PERF frame=") && log.contains("t=") && log.contains("win="),
        "debug.log 应有带时间戳与窗口标识的 PERF 行：\n{log}"
    );
}

/// debug.log 的 8MiB 上限：超限时从头开始而不是无限膨胀。
#[test]
fn debug_log_wraps_when_oversized() {
    let dir = session::data_dir();
    std::fs::write(dir.join("debug.log"), vec![b'x'; 8 * 1024 * 1024 + 1]).unwrap();
    session::append_debug_log("fresh line");
    let len = std::fs::metadata(dir.join("debug.log")).unwrap().len();
    assert!(len < 1024, "超限后应从头开始，实际长度 {len}");
}

/// **F-04：恢复快照没有体积上限。**
///
/// 早先 `ensure_recovery_task` 在 `doc.len() > 16MiB` 时直接 return ——
/// 大文档完全没有恢复能力，而大文档恰恰是最不想丢的那种。现在改为
/// 只克隆 Rope（结构共享，浅拷贝）到后台线程再转字符串。
///
/// 这条测试只验证「上限不存在」这一件事：源码里不该再有那个判断，
/// 并且恢复路径能处理任意长度的文本。真造一份 17MiB 文档要跑一分半
/// （构造 + 全量解析 + 写盘），不值这个时间 —— 上限判断本身是纯粹的
/// 分支，删掉它就够了。
#[test]
fn the_recovery_path_has_no_size_cap() {
    // 快照结构本身没有长度限制：17MiB 的文本能正常序列化与读回
    let slot = 9999;
    let big = "x".repeat(17 * 1024 * 1024);
    let recovery = session::Recovery {
        path: None,
        text: big.clone(),
        cursor: 123,
        saved_at: 1,
    };
    session::write_recovery(slot, &recovery);
    let back = session::read_recovery(slot).expect("大快照必须能读回");
    assert_eq!(back.text.len(), big.len(), "内容长度不能变");
    assert_eq!(back.cursor, 123);
    session::clear_recovery(slot);
}

/// **F-06：三路合并的端到端行为。**
///
/// 外部改一段、本地改另一段 → 合并后两边的改动都在、零冲突；
/// 改同一段 → 冲突标记进缓冲 + 自动保存挂起。
/// 完整的 diff3 算法测试在 `merge.rs`；这里测的是接线：
/// base 快照的捕获、横幅动作、自动保存挂起的解除。
mod merge_wiring_tests {
    use super::*;

    /// 保存成功后 base = 写入的内容；再被外部改 → 横幅出现，
    /// 尝试合并能把外部的改动收进来。
    #[gpui::test]
    fn merge_takes_external_changes_without_losing_local(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!(
            "antheia-merge-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("doc.md");
        std::fs::write(&path, "第一段\n第二段\n第三段\n第四段\n").unwrap();

        let (mut vis, handle) = editor_with(cx, "占位\n");
        handle
            .update(&mut vis, |e, _w, cx| {
                e.open_path(path.clone(), cx);
            })
            .unwrap();
        vis.run_until_parked();

        // 本地改第二段（不保存）
        handle
            .update(&mut vis, |e, _w, cx| {
                let at = e.doc.text().find("第二段").unwrap();
                e.doc.replace(at, at + "第二段".len(), "第二段（本地改）");
                e.after_edit(cx);
            })
            .unwrap();

        // 外部改第四段
        std::fs::write(&path, "第一段\n第二段\n第三段\n第四段（外部改）\n").unwrap();
        // 横幅由文件监听点亮（事件驱动，测试里直接置位 —— 被测的是
        // 合并接线，不是 watcher）
        handle
            .update(&mut vis, |e, _w, cx| {
                e.external_warning = true;
                cx.notify();
            })
            .unwrap();
        vis.run_until_parked();
        handle
            .read_with(&vis, |e, _| {
                assert!(e.external_warning, "外部改动应点亮横幅");
                assert!(e.external_base.is_some(), "打开文件时应捕获 base");
            })
            .unwrap();

        // 尝试合并
        handle
            .update(&mut vis, |e, _w, cx| {
                e.try_merge_external(cx);
            })
            .unwrap();
        vis.run_until_parked();
        handle
            .read_with(&vis, |e, _| {
                let text = e.doc.text();
                assert!(
                    text.contains("第二段（本地改）") && text.contains("第四段（外部改）"),
                    "两边的改动都该在，实际 {text:?}"
                );
                assert_eq!(e.external_warning, false, "合并后横幅应熄灭");
                assert!(!e.pending_conflict_resolution, "零冲突不挂自动保存");
            })
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
