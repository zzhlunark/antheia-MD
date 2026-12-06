//! 瞬态提示（toast）：切视图提示、自动消失、错误常驻、替换不叠加；新表格行内打字。

use super::*;

// ─────────────────────────────────────────────────────────────
// 瞬态提示（toast）
//
// toast 是这一批新加的「轻提示」：一次性的、会自己消失、可手动关。
// 它的三条行为契约都在这里钉死：
//   1. Info / Success 会自动消失
//   2. Error **不**自动消失（没看见就没了等于没提示）
//   3. 连点只显示最后一条，不叠罗汉
// ─────────────────────────────────────────────────────────────

/// 切视图必须弹一条提示。
///
/// 视图标题栏原来是**文字标签**（"编辑"/"源码"…），换成图标之后
/// 用户就看不见自己在哪个模式了 —— 这个 toast 就是补上那个反馈。
#[gpui::test]
fn switching_view_pops_a_toast(cx: &mut TestAppContext) {
    use crate::editor::{ToastKind, ViewMode};
    let (mut vis, handle) = editor_with(cx, SRC);
    handle
        .update(&mut vis, |e, _w, cx| {
            e.set_view(ViewMode::Source, cx);
            let t = e.toast().expect("切视图应弹 toast");
            assert_eq!(t.kind, ToastKind::Info);
            assert!(
                t.text.contains("源码"),
                "提示要说明切到了哪个模式，实际是 {:?}",
                t.text
            );
        })
        .unwrap();
    draw(&mut vis);
}

#[gpui::test]
fn view_number_shortcuts_follow_the_toolbar_order(cx: &mut TestAppContext) {
    use crate::editor::ViewMode;
    let (mut vis, handle) = editor_with(cx, SRC);
    vis.simulate_keystrokes("ctrl-3");
    assert_eq!(
        handle.read_with(&vis, |e, _| e.view_mode).unwrap(),
        ViewMode::Split
    );
    vis.simulate_keystrokes("ctrl-4");
    assert_eq!(
        handle.read_with(&vis, |e, _| e.view_mode).unwrap(),
        ViewMode::Read
    );
}

/// **「源码视图：标记全部显示」这类说明不该常驻屏幕。**
///
/// 历史上右上角挂过一块 `render_mode_badge()`：只要不在编辑模式，
/// 就画「源码视图：标记全部显示。Ctrl+E 切换」，还带底色和圆角，
/// 而且没有生命周期 —— 关不掉。用户点名要删。
///
/// 删掉之后信息没丢：搬进了视图按钮的 tooltip（悬停才出、1.2 秒消失）。
/// 这条测试钉两件事：
///   1. 切视图有反馈（toast）
///   2. 那个反馈**会自己消失**
///
/// 第 2 点是关键。如果哪天有人把 toast 改成不超时，它就退化成用户
/// 最讨厌的那种常驻提示了 —— 而这正是这次要修的东西。
#[gpui::test]
fn view_mode_hint_never_becomes_a_permanent_badge(cx: &mut TestAppContext) {
    use crate::editor::ViewMode;
    let (mut vis, handle) = editor_with(cx, SRC);
    for mode in [ViewMode::Source, ViewMode::Split, ViewMode::Read] {
        handle
            .update(&mut vis, |e, _w, cx| {
                e.set_view(mode, cx);
                assert!(
                    e.toast().is_some(),
                    "{mode:?} 视图切换必须给一条反馈，否则用户不知道切没切"
                );
            })
            .unwrap();
        cx.executor().advance_clock(std::time::Duration::from_secs(3));
        vis.run_until_parked();
        let gone = handle.read_with(&vis, |e, _| e.toast().is_none()).unwrap();
        assert!(
            gone,
            "{mode:?} 视图的提示必须自动消失 —— 常驻提示正是用户要删掉的东西"
        );
    }
}

/// Info 提示到点自己走。
///
/// 用 `advance_clock` 推进时间 —— 测试里不允许真的睡 2 秒。
#[gpui::test]
fn info_toast_disappears_on_its_own(cx: &mut TestAppContext) {
    use crate::editor::ToastKind;
    let (mut vis, handle) = editor_with(cx, "普通段落。\n");
    handle
        .update(&mut vis, |e, _w, cx| {
            e.show_toast("测试提示", ToastKind::Info, cx);
            assert!(e.toast().is_some(), "刚弹出应当可见");
        })
        .unwrap();
    // 1.5 秒：还在寿命内（Info 是 2 秒）
    cx.executor().advance_clock(std::time::Duration::from_millis(1500));
    vis.run_until_parked();
    let alive = handle.read_with(&vis, |e, _| e.toast().is_some()).unwrap();
    assert!(alive, "1.5 秒时 Info toast 还该在（寿命 2 秒）");
    // 再推 1 秒：越过寿命
    cx.executor().advance_clock(std::time::Duration::from_millis(1000));
    vis.run_until_parked();
    let gone = handle.read_with(&vis, |e, _| e.toast().is_none()).unwrap();
    assert!(gone, "2.5 秒后 Info toast 必须自己消失");
}

/// **错误提示不自动消失。**
///
/// 用户明说"可以关掉的那种"，反过来说：不能关掉的（错误）就必须
/// 一直挂着等人处理。静默失败等于丢数据。
#[gpui::test]
fn error_toast_stays_until_dismissed(cx: &mut TestAppContext) {
    use crate::editor::ToastKind;
    let (mut vis, handle) = editor_with(cx, "普通段落。\n");
    handle
        .update(&mut vis, |e, _w, cx| {
            e.show_toast("保存失败：权限不足", ToastKind::Error, cx);
        })
        .unwrap();
    // 推 30 秒 —— 远超任何 Info/Success 的寿命
    cx.executor().advance_clock(std::time::Duration::from_secs(30));
    vis.run_until_parked();
    let still = handle.read_with(&vis, |e, _| e.toast().is_some()).unwrap();
    assert!(still, "错误提示必须一直挂着，没看见就没了等于没提示");
}

/// 关闭按钮真的能关掉，且**错误态也能关**。
#[gpui::test]
fn dismiss_toast_clears_even_an_error(cx: &mut TestAppContext) {
    use crate::editor::ToastKind;
    let (mut vis, handle) = editor_with(cx, "普通段落。\n");
    handle
        .update(&mut vis, |e, _w, cx| {
            e.show_toast("保存失败：权限不足", ToastKind::Error, cx);
            e.dismiss_toast(cx);
            assert!(e.toast().is_none(), "dismiss 必须清掉错误态");
        })
        .unwrap();
    draw(&mut vis);
}

/// 连点只显示最后一条，倒计时重新开始。
///
/// 用户连点四下模式按钮时，屏幕上应该只有一条、且是他**最后选**的
/// 那个模式。叠罗汉的话四条会互相盖住。
#[gpui::test]
fn repeated_toasts_replace_instead_of_stacking(cx: &mut TestAppContext) {
    use crate::editor::ToastKind;
    let (mut vis, handle) = editor_with(cx, "普通段落。\n");
    handle
        .update(&mut vis, |e, _w, cx| {
            e.show_toast("第一条", ToastKind::Info, cx);
        })
        .unwrap();
    // 1.5 秒后弹第二条 —— 第一条的倒计时本来快到了
    cx.executor().advance_clock(std::time::Duration::from_millis(1500));
    vis.run_until_parked();
    handle
        .update(&mut vis, |e, _w, cx| {
            e.show_toast("第二条", ToastKind::Info, cx);
        })
        .unwrap();
    // 从**第二条**起算再过 1.5 秒：两条都该在（第一条的旧定时器
    // 已被替换掉，不会在 2 秒时把第二条一起带走）
    cx.executor().advance_clock(std::time::Duration::from_millis(1500));
    vis.run_until_parked();
    let (alive, text) = handle
        .read_with(&vis, |e, _| {
            (e.toast().is_some(), e.toast().map(|t| t.text.to_string()))
        })
        .unwrap();
    assert!(alive, "第二条的倒计时重新算过，此刻该还在");
    assert_eq!(text.as_deref(), Some("第二条"), "显示的必须是最后一条");
}

/// **表格里回车新开一行，在第一格输入不能跑到第二格。**
///
/// 用户原话：「利用回车再加一行，那么这时候我在第一格输入，会自动
/// 跳到第二格」。
///
/// 走完整 app 路径（`simulate_keystrokes` 会走 `handle_key` 的表格分支），
/// 而不只是 doc 层：`handle_key` 里表格回车还有一层「能往下走就往下走」
/// 的导航，必须确认新行到底之后真正落到 `table_newline`。
#[gpui::test]
fn typing_in_a_brand_new_table_row_stays_in_column_zero(cx: &mut TestAppContext) {
    // 默认文档里的表格：表头 + 分隔 + 一行数据
    let src = "| 列 A | 列 B |\n| --- | --- |\n| 1 | 2 |\n";
    let (mut vis, handle) = editor_with(cx, src);
    // 光标放到最后一行第一格
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = src.find("| 1 |").unwrap() + 2;
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);
    assert_eq!(
        handle.read_with(&vis, |e, _| e.doc.table_position()).unwrap(),
        Some((1, 0)),
        "前置条件：光标在数据行第一格"
    );

    // 回车：已经在最后一行，应当新开一行
    vis.simulate_keystrokes("enter");
    draw(&mut vis);
    let text = handle.read_with(&vis, |e, _| e.doc.source().to_string()).unwrap();
    assert_eq!(
        text, "| 列 A | 列 B |\n| --- | --- |\n| 1 | 2 |\n|  |  |\n",
        "回车应当新开一行空行"
    );
    assert_eq!(
        handle.read_with(&vis, |e, _| e.doc.table_position()).unwrap(),
        Some((2, 0)),
        "新行的光标必须在第一格"
    );

    // 输入一个字
    vis.simulate_keystrokes("X");
    draw(&mut vis);
    let (text2, pos) = handle
        .read_with(&vis, |e, _| (e.doc.source().to_string(), e.doc.table_position()))
        .unwrap();
    assert_eq!(
        text2, "| 列 A | 列 B |\n| --- | --- |\n| 1 | 2 |\n| X |  |\n",
        "字必须进第一格，且表格格式完好（不能是 |X  |  |）"
    );
    assert_eq!(pos, Some((2, 0)), "打字后仍应在第一格，不能跳到第二格");
}
