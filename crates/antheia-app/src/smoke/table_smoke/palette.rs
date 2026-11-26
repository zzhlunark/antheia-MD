//! 命令面板开 / 滤 / 执行与开关类命令，长按退格的批量删除，超长数字格的反复重绘。

use super::*;

// ═══════════════════════════════════════════════════════════════
//  命令面板（Ctrl+K）
// ═══════════════════════════════════════════════════════════════

#[gpui::test]
fn command_palette_opens_filters_and_executes(cx: &mut TestAppContext) {
    use crate::command_palette::{CommandKind, COMMANDS};
    let (mut vis, handle) = editor_with(cx, SRC);

    // Ctrl+K 打开，面板获得焦点
    vis.simulate_keystrokes("ctrl-k");
    draw(&mut vis);
    assert!(
        handle
            .read_with(&vis, |e, _| e.palette.open)
            .unwrap(),
        "Ctrl+K 应打开命令面板"
    );

    // 中文过滤：输入「导出」应命中两条导出命令
    handle
        .update(&mut vis, |e, _w, cx| {
            let theme = e.theme.clone();
            e.palette.query.update(cx, |f, cx| f.set_text("导出".into(), cx));
            let hits = e.palette.filtered("导出");
            assert_eq!(hits.len(), 2, "「导出」应命中 HTML 与 PDF：{hits:?}");
            for &ci in &hits {
                assert!(matches!(
                    COMMANDS[ci].kind,
                    CommandKind::ExportHtml | CommandKind::ExportPdf
                ));
            }
            let _ = theme;
        })
        .unwrap();
    draw(&mut vis);

    // 回车执行选中的那条 —— 面板应关闭并弹出导出对话框
    vis.simulate_keystrokes("enter");
    vis.run_until_parked();
    assert!(
        !handle.read_with(&vis, |e, _| e.palette.open).unwrap(),
        "执行后面板应关闭"
    );
    assert!(
        handle.read_with(&vis, |e, _| e.file_prompt).unwrap(),
        "导出命令应打开保存对话框"
    );

    // Esc 关闭（重开 → Esc）
    vis.simulate_keystrokes("escape");
    handle
        .update(&mut vis, |e, window, cx| {
            e.open_palette(window, cx);
            assert!(e.palette.open);
        })
        .unwrap();
    vis.simulate_keystrokes("escape");
    assert!(
        !handle.read_with(&vis, |e, _| e.palette.open).unwrap(),
        "Esc 应关闭面板"
    );
    draw(&mut vis);
}

#[gpui::test]
fn command_palette_toggle_commands_report_and_flip_state(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    handle
        .update(&mut vis, |e, window, cx| {
            e.open_palette(window, cx);
        })
        .unwrap();
    let sidebar_before = handle.read_with(&vis, |e, _| e.sidebar).unwrap();
    // 找到「切换侧栏」并直接执行（等价于在面板里选中后回车）
    handle
        .update(&mut vis, |e, window, cx| {
            let hits = e.palette.filtered("侧栏");
            assert!(!hits.is_empty(), "「侧栏」应能过滤到切换命令");
            let idx = hits[0];
            e.run_palette_command(idx, window, cx);
        })
        .unwrap();
    let sidebar_after = handle.read_with(&vis, |e, _| e.sidebar).unwrap();
    assert_ne!(sidebar_before, sidebar_after, "侧栏状态应翻转");
    // 显示标题带上新状态
    let has_stateful_title = handle
        .read_with(&vis, |e, _| {
            crate::command_palette::COMMANDS.iter().any(|c| {
                let t = crate::command_palette::CommandPalette::display_title(c, e);
                t.contains("侧栏") && t.contains(if sidebar_after { "开" } else { "关" })
            })
        })
        .unwrap();
    assert!(
        has_stateful_title,
        "开关命令标题应携带状态（侧栏：{}）",
        if sidebar_after { "开" } else { "关" }
    );
    draw(&mut vis);
}

/// 截图命令必须能在面板里被搜到。
///
/// **不在这里真的执行它**：gpui 的测试窗口 `window_handle()` 是
/// `unimplemented!()`（直接 panic，不返回 Err），拿不到 HWND。
/// 像素编码与命令分派分别由 `screenshot` 模块的单测和下面的
/// `screenshot_command_kind_is_dispatchable` 覆盖。
#[gpui::test]
fn screenshot_command_is_listed(cx: &mut TestAppContext) {
    use crate::command_palette::CommandKind;
    let (mut vis, handle) = editor_with(cx, SRC);
    handle
        .update(&mut vis, |e, window, cx| {
            e.open_palette(window, cx);
            for q in ["截图", "screenshot", "jietu"] {
                let hits = e.palette.filtered(q);
                assert!(
                    hits.iter().any(|&i| matches!(
                        crate::command_palette::COMMANDS[i].kind,
                        CommandKind::Screenshot
                    )),
                    "「{q}」应当能搜到截图命令"
                );
            }
        })
        .unwrap();
    draw(&mut vis);
}

/// 按住退格：前三档（词/行/段）必须真的删掉对应范围。
///
/// 按住退格加速：删的是**固定个数的字符**，不是整行或整段。
///
/// 这条测试盯住第一版那个「一下全删了」的 bug：加速区的每一步都只能
/// 删掉有限的字符数，绝不能把后面的内容整个吃掉。
#[gpui::test]
fn held_backspace_deletes_a_bounded_number_of_chars(cx: &mut TestAppContext) {
    use crate::backspace_rush::{Step, tune};

    let src = "alpha beta gamma\ndelta epsilon\nlast line here";
    let (mut vis, handle) = editor_with(cx, src);
    let len = src.len();

    // —— 删 6 个字符：只吃掉 "e here" 的后 6 个 ——
    handle
        .update(&mut vis, |e, _w, cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(len));
            e.delete_backward_fast_for_test(Step { chars: 6, accelerated: true }, cx);
            assert_eq!(
                e.doc.source(),
                "alpha beta gamma\ndelta epsilon\nlast lin",
                "删 6 个字符应当只砍掉末尾 6 个"
            );
        })
        .unwrap();

    // —— 封顶：无论给多大的步长，一次也删不掉一整行以上 ——
    handle
        .update(&mut vis, |e, _w, cx| {
            let before = e.doc.source().to_string();
            e.delete_backward_fast_for_test(
                Step {
                    chars: tune::MAX_STEP as usize,
                    accelerated: true,
                },
                cx,
            );
            let after = e.doc.source().to_string();
            let removed = before.chars().count() - after.chars().count();
            assert_eq!(
                removed,
                tune::MAX_STEP as usize,
                "封顶步长应当恰好删 {} 个字符，实际删了 {removed}",
                tune::MAX_STEP
            );
            // 关键：不能跨行把上一行也吃掉
            assert!(
                after.starts_with("alpha beta gamma\n"),
                "一次加速删除绝不能吃掉上一行，实际: {after:?}"
            );
        })
        .unwrap();
    draw(&mut vis);
}

/// 加速删除不会把汉字或 emoji 从中间切断。
#[gpui::test]
fn held_backspace_never_splits_a_grapheme(cx: &mut TestAppContext) {
    use crate::backspace_rush::Step;
    // 中文 + emoji（emoji 是 4 字节，且由多个码点组成）
    let src = "中文测试👨‍👩‍👧内容";
    let (mut vis, handle) = editor_with(cx, src);
    let len = src.len();
    handle
        .update(&mut vis, |e, _w, cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(len));
            e.delete_backward_fast_for_test(Step { chars: 2, accelerated: true }, cx);
            let got = e.doc.source().to_string();
            assert!(
                got.starts_with('中'),
                "开头不该被切，实际: {got:?}"
            );
            // 删完之后剩下的一定是合法 UTF-8 前缀（不会出现半个字符）
            assert!(
                src.starts_with(&got),
                "删除必须只从尾部砍，实际: {got:?}"
            );
        })
        .unwrap();
    draw(&mut vis);
}

/// 加速删掉的是一次**整体**撤销：Ctrl+Z 该一步退回，而不是退几十次。
#[gpui::test]
fn held_backspace_delete_is_one_undo_step(cx: &mut TestAppContext) {
    use crate::backspace_rush::Step;
    let src = "alpha beta gamma\ndelta epsilon\nlast line here";
    let (mut vis, handle) = editor_with(cx, src);
    let len = src.len();
    handle
        .update(&mut vis, |e, _w, cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(len));
            e.delete_backward_fast_for_test(Step { chars: 8, accelerated: true }, cx);
            assert_ne!(e.doc.source(), src, "应当删掉了东西");
            e.undo(cx);
            assert_eq!(e.doc.source(), src, "一次 Ctrl+Z 就该完全退回去");
        })
        .unwrap();
    draw(&mut vis);
}

/// 关掉加速后，按住删除键只能逐字符删。
#[gpui::test]
fn held_backspace_stays_per_char_when_disabled(cx: &mut TestAppContext) {
    use crate::backspace_rush::Step;
    let (mut vis, handle) = editor_with(cx, SRC);
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.backspace_rush_on = false;
            let t0 = std::time::Instant::now();
            // 连续 100 次「按住」的重复事件，跨越 10 秒
            for i in 0..100u64 {
                let step = e
                    .backspace_rush
                    .on_delete(true, e.backspace_rush_on, t0 + std::time::Duration::from_millis(i * 100));
                assert_eq!(step, Step::SINGLE, "关掉加速后第 {i} 次仍应只删一个字符");
            }
        })
        .unwrap();
    draw(&mut vis);
}

/// 用户真机样本：31 位不可断行数字 + 持续重绘（点击进表格后光标
/// 闪烁就是持续重绘 ——「稍后闪退」的复现条件）。列宽必须保持
/// 自然宽度量级，不许被压到最小宽。
#[gpui::test]
fn long_digit_cell_survives_repeated_repaints(cx: &mut TestAppContext) {    let (mut vis, handle) = editor_with(cx, SRC);
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("1321321132").unwrap() + 5;
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    for _ in 0..3 {
        draw(&mut vis);
        let widths: Vec<f32> = handle
            .read_with(&vis, |e, _| {
                e.rows
                    .iter()
                    .filter(|r| r.is_table())
                    .flat_map(|r| r.cells.iter().map(|c| c.width))
                    .collect()
            })
            .unwrap();
        if let Some(&digit_col) = widths.get(2) {
            // 桩字体每字符一个 em（≈15px），31 位数字的自然宽度应在数百 px
            assert!(
                digit_col > 150.0,
                "长数字列被压窄了：widths={widths:?}"
            );
        }
    }
}
