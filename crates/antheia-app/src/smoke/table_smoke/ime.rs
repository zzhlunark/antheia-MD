//! 中文输入路径：全角标点移动光标、过期组字区回退、窄列折行、主题切换。

use super::*;

// ═══════════════════════════════════════════════════════════════
//  中文输入路径
// ═══════════════════════════════════════════════════════════════

/// 中文模式下的全角标点（？）与普通汉字一样必须能上屏、光标必须跟走。
/// 三条路径分开验：直接上屏（GCS_RESULTSTR）、组字后上屏、按键字符。
#[gpui::test]
fn ime_fullwidth_punctuation_moves_caret(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler as _;
    let src = "正文开头。\n";
    let (mut vis, handle) = editor_with(cx, src);

    // ① 直接上屏：光标放在「开头」后面，敲一个全角问号
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("开头").unwrap() + "开头".len();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    handle
        .update(&mut vis, |e, window, cx| {
            e.replace_text_in_range(None, "？", window, cx);
            assert!(e.doc.text().contains("？"), "全角问号应上屏");
            let want = e.doc.source().find("？").unwrap() + "？".len();
            assert_eq!(
                e.doc.selection().head,
                want,
                "直接上屏后光标应落在问号之后"
            );
        })
        .unwrap();

    // ② 组字后上屏：先 mark 再 commit（微软拼音对全角标点的时序）
    handle
        .update(&mut vis, |e, window, cx| {
            e.replace_and_mark_text_in_range(None, "？", None, window, cx);
            assert!(e.marked_text_range(window, cx).is_some(), "组字中");
            e.replace_text_in_range(None, "！", window, cx);
            assert!(e.doc.text().contains("！"), "组字提交应上屏");
            let want = e.doc.source().find("！").unwrap() + "！".len();
            assert_eq!(e.doc.selection().head, want, "提交后光标应落在标点之后");
        })
        .unwrap();

    // ③ 按键字符路径（半角 ? 直接敲）：dispatch_keystroke → input handler
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.len();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    vis.simulate_keystrokes("?");
    vis.run_until_parked();
    handle
        .update(&mut vis, |e, _w, _cx| {
            assert!(
                e.doc.text().ends_with('?'),
                "按键 ? 应通过 input handler 上屏，实际：{:?}",
                e.doc.text()
            );
            assert_eq!(e.doc.selection().head, e.doc.len(), "光标应跟到文末");
        })
        .unwrap();
}

/// **组字区间过期的防御**：`marked` 留着但选区已不覆盖它（组字被打断 /
/// 文档被改动）时，直接上屏（全角标点的 GCS_RESULTSTR 通路）必须回落到
/// **当前选区**，而不是把新标点写进旧组字位置 —— 观感就是「光标不动」。
#[gpui::test]
fn stale_marked_range_falls_back_to_caret(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler as _;
    let (mut vis, handle) = editor_with(cx, "第一段。\n\n第二段。\n");
    handle
        .update(&mut vis, |e, window, cx| {
            // 在「第一段」后组字，然后模拟组字被打断：光标挪到文末
            let at = e.doc.source().find("第一段").unwrap() + "第一段".len();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
            e.replace_and_mark_text_in_range(None, "旧组字", None, window, cx);
            let end = e.doc.len();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(end));

            // 直接上屏：不应命中旧组字区间
            e.replace_text_in_range(None, "？", window, cx);
            let text = e.doc.text();
            assert!(text.contains("旧组字"), "过期组字区间不应被覆盖：{text:?}");
            assert!(text.ends_with("？"), "？应落在当前光标（文末）：{text:?}");
            assert_eq!(e.doc.selection().head, e.doc.len(), "光标应跟在 ？ 之后");
        })
        .unwrap();
    draw(&mut vis);
}
/// **拉窄列后行高必须保持线性**：折 N 行的行高 = N × 单行高。
/// 曾经 `height_at` 把「实测总高」再乘一次折行数（n²），
/// 7 行折行把行高顶到 1886px ——「表格拉窄后特别高」。
#[gpui::test]
fn narrowed_column_wraps_without_height_explosion(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    // 光标放在**表格外**的最后一段里。
    //
    // 原来放在「1321…」单元格里（`find("1321321132") + 5`）。那样
    // 光标落在表格块内，同表内 `**粗**汉字` 那个单元格的星号会按片段
    // 藏起来（行内标记跟随光标，见 `marker_only_shows_on_the_caret_span`
    // 与 `table_cell_markers_follow_the_caret`），单元格文字随之变窄、
    // 列宽与折行数也跟着变 —— 这条测试的 `v >= 3` 于是在 CPU 竞争下
    // 时对时错（实测 6 次里错 2 次）。
    //
    // 这条测试要盯的是**行高线性**（n² 那个 bug），折行数只是它的前提。
    // 把光标移出表格，前提就变成确定的，断言才有意义。
    let at = SRC.rfind("尾段。").unwrap() + 2;
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| {
            // 最后一列没有拖宽手柄，用第 1 列的右边界、调第 1 列
            let (bx, by, cw) = {
                let row = e.rows.iter().find(|r| r.is_table()).unwrap();
                let cell = &row.cells[1];
                (cell.x + cell.width, row.box_.y_top + 2.0, cell.width)
            };
            let start = gpui::point(px(bx), px(by));
            assert!(e.begin_table_resize(start), "列边界应命中拖动手势");
            let dx = 60.0f32 - cw;
            e.update_table_resize(gpui::point(start.x + px(dx), start.y), cx);
            e.end_table_resize();
        })
        .unwrap();
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, _cx| {
            let row = e
                .rows
                .iter()
                .find(|r| r.is_table() && r.visual_lines() > 1)
                .expect("应有折行的表格行");
            let v = row.visual_lines();
            // 折行数是这条测试的**前提**，不是结论：它证明「列真的被拉窄了」。
            // 阈值取 2（≥2 行折行）而不是 3 —— 行内标记跟随光标之后，
            // `**粗**汉字` 那个单元格的星号在光标不在其中时会藏起来，
            // 单元格文字变窄、折行数相应减少。≥2 足以证明「拉窄生效」，
            // 而这条测试真正要盯的「行高 = N × 单行高」在下面。
            assert!(v >= 2, "窄列应产生多行折行，实际 {v}");
            let lh = row.plan.metrics.line_height;
            assert!(
                (row.box_.height - v as f32 * lh).abs() < 1.0,
                "行高应是 visual×单行高：h={} visual={v} lh={lh}",
                row.box_.height
            );
            // 单行高必须仍是基线度量（不被实测总高覆盖）
            assert!(
                (row.box_.line_height - lh).abs() < 0.01,
                "box.line_height 被实测总高污染：{} vs {lh}",
                row.box_.line_height
            );
            let h = e.doc.line_h_dbg(row.line);
            let base = e.doc.line_base_dbg(row.line);
            assert!(h >= base, "实测总高不应小于基线：{h} < {base}");
        })
        .unwrap();
    draw(&mut vis);
}

/// 主题切换的无头验证：Ctrl+Shift+T 后动画应当**真的把颜色走到目标**。
#[gpui::test]
fn theme_toggle_reaches_target(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    let before = handle.read_with(&vis, |e, _| e.theme.bg).unwrap();
    vis.simulate_keystrokes("ctrl-shift-t");
    // 动画按帧数走：逐帧渲染把 14 帧走完（生产上是 ticker 每 16ms 排一帧）
    for _ in 0..crate::editor::THEME_ANIM_FRAMES + 2 {
        draw(&mut vis);
    }
    // 动画结束后的颜色必须是目标主题的
    let after = handle.read_with(&vis, |e, _| e.theme.bg).unwrap();
    let appearance = handle.read_with(&vis, |e, _| e.theme.appearance).unwrap();
    assert_ne!(before, after, "切换后背景色必须变化：{before:?} → {after:?}");
    // 目标主题按**起始主题**推，不能硬编码浅色。
    //
    // 原来这里写死 ntheia_theme::LIGHT.bg，于是测试结果取决于
    // 开发机 settings.json 里存的是不是深色 —— 别人切过一次浅色，
    // 这条就红。起始主题是运行时状态，测试不该假设它。
    let expected = if before == antheia_theme::DARK.bg {
        antheia_theme::LIGHT.bg
    } else {
        antheia_theme::DARK.bg
    };
    assert_eq!(after, expected, "应当切到另一个主题的 bg");
    let expected_appearance = if expected == antheia_theme::LIGHT.bg {
        antheia_theme::Appearance::Light
    } else {
        antheia_theme::Appearance::Dark
    };
    assert_eq!(appearance, expected_appearance);
    // 再切回来：同一个 ticker 在第一轮收摊时清掉了句柄，
    // 第二轮必须能重新排帧 —— 这正是回归这里的原因。
    vis.simulate_keystrokes("ctrl-shift-t");
    for _ in 0..crate::editor::THEME_ANIM_FRAMES + 2 {
        draw(&mut vis);
    }
    let back = handle.read_with(&vis, |e, _| e.theme.bg).unwrap();
    assert_eq!(back, before, "切回应回到起始主题");
}
