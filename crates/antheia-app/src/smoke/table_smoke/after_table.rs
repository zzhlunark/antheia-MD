//! 表格后一行的回车 / 打字 / 粘贴护栏、脚注跳转、编辑延迟计量。

use super::*;

/// **表格后一行按 Enter 不许跳进格子**（用户报的 bug）。
///
/// 根因：`table_at` 的区间是闭的，而表格区间含收尾换行 —— 表后那行
/// 的行首恰好等于 `table.src.end`，光标停在那儿被判定成「在表格里」，
/// Enter 走「下一行同列」把光标跳进最后一行的格子。
#[gpui::test]
fn enter_after_a_table_inserts_a_newline_not_a_cell_jump(cx: &mut TestAppContext) {
    let src = "| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n\n表格后的正文行。\n";
    let (mut vis, handle) = editor_with(cx, src);
    draw(&mut vis);

    // 光标放在「表格后的正文行」行首（== 表格区间终点）
    let after = handle
        .read_with(&vis, |e, _| e.doc.source().find("表格后的正文行").unwrap())
        .unwrap();
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(after));
        })
        .unwrap();
    draw(&mut vis);
    assert!(
        handle.read_with(&vis, |e, _| e.doc.table_position().is_none()).unwrap(),
        "前置：光标在表后行首，不应当被判成在表格里"
    );

    vis.simulate_keystrokes("enter");
    vis.run_until_parked();
    draw(&mut vis);
    let (text, caret) = handle
        .read_with(&vis, |e, _| (e.doc.text().to_string(), e.doc.selection().head))
        .unwrap();
    assert!(
        text.contains("\n\n表格后的正文行"),
        "正文行前应有正常插入的换行：{text:?}"
    );
    // 光标应停在新空行（原行首 + 1），而不是任何格子里
    assert_eq!(caret, after + 1, "光标应在新插入的空行上");
    assert!(
        handle.read_with(&vis, |e, _| e.doc.table_position().is_none()).unwrap(),
        "回车后也不该落在表格里"
    );
}

/// 表格**内部**的 Enter 行为不受影响（最后一行 = 新开一行表格行）。
#[gpui::test]
fn enter_inside_the_last_row_still_appends_a_table_row(cx: &mut TestAppContext) {
    let src = "| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n\n后文。\n";
    let (mut vis, handle) = editor_with(cx, src);
    draw(&mut vis);
    let cell = handle
        .read_with(&vis, |e, _| e.doc.source().find("| 1").unwrap() + 3)
        .unwrap();
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(cell));
        })
        .unwrap();
    draw(&mut vis);
    vis.simulate_keystrokes("enter");
    vis.run_until_parked();
    draw(&mut vis);
    let text = handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap();
    assert!(
        text.matches("|  |").count() >= 1 || text.matches("|  |  |").count() >= 1,
        "表格内 Enter 应新开一行空表格行：{text:?}"
    );
}

/// **表格后的空行上打字，不许被吸进表格**（用户报的 bug）。
///
/// GFM 规定紧跟表格行的非空行属于表格：光标在表格后的空行上打字，
/// 那个字会贴上表格最后一行、整行被渲染成表格行。修法是插入前先
/// 垫一个空行 —— 表格与新文字各自成块（Typora 同款）。
#[gpui::test]
fn typing_on_the_blank_line_after_a_table_stays_out(cx: &mut TestAppContext) {
    let src = "| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n\n正文段落。\n";
    let (mut vis, handle) = editor_with(cx, src);
    draw(&mut vis);

    // 光标放在表格后的空行（其起点 == 表格区间终点）
    let blank = handle
        .read_with(&vis, |e, _| e.doc.source().find("\n\n正文").unwrap() + 1)
        .unwrap();
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(blank));
        })
        .unwrap();
    draw(&mut vis);

    vis.simulate_input("新");
    vis.run_until_parked();
    draw(&mut vis);

    let (text, caret, in_table) = handle
        .read_with(&vis, |e, _| {
            (
                e.doc.text().to_string(),
                e.doc.selection().head,
                e.doc.table_position().is_some(),
            )
        })
        .unwrap();
    assert!(
        text.contains("| 2 |\n\n新\n正文段落。"),
        "新文字应自成一行、与表格保留空行：{text:?}"
    );
    assert!(!in_table, "打完字光标不应当在表格里");
    assert_eq!(caret, blank + 1 + "新".len(), "光标应跟在新字后面");

    // 继续打第二个字：不再触发保护（已不是空行），正常接续
    vis.simulate_input("的");
    vis.run_until_parked();
    let text2 = handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap();
    assert!(text2.contains("\n新的\n正文段落"), "{text2:?}");
}

/// 同位置**粘贴**纯文本同样受保护。
#[gpui::test]
fn pasting_on_the_blank_line_after_a_table_stays_out(_cx: &mut TestAppContext) {
    let cx = &mut TestAppContext::single();
    let handle = cx.add_window(|_w, cx| Editor::new(cx));
    // 直接走文档层 + 保护逻辑（无头剪贴板不可用）：构造同样的插入路径
    handle
        .update(cx, |e, _w, cx| {
            e.doc = antheia_doc::Document::new(
                "| a | b |\n| --- | --- |\n| 1 | 2 |\n\n正文\n",
                e.doc.params(),
            );
            let blank = e.doc.source().find("\n\n正文").unwrap() + 1;
            e.doc.set_selection_raw(antheia_doc::Selection::caret(blank));
            // 复刻 do_paste 的保护分支（纯文本路径）
            let a = e.doc.snap_offset(e.doc.selection().range().start);
            let text = if !"粘贴的".starts_with('\n') && e.doc.table_absorbs_at(a) {
                "\n粘贴的".to_string()
            } else {
                "粘贴的".to_string()
            };
            e.doc.replace(a, a, &text);
            e.after_edit(cx);
        })
        .unwrap();
    handle
        .read_with(cx, |e, _| {
            let text = e.doc.text().to_string();
            assert!(
                text.contains("| 2 |\n\n粘贴的\n正文"),
                "粘贴内容应与表格保留空行：{text:?}"
            );
            assert!(e.doc.table_position().is_none());
        })
        .unwrap();
}

/// 不误伤：表格**内部**打字（格子里）、以及普通段落间空行打字，
/// 都不应当凭空多出空行。
#[gpui::test]
fn the_guard_does_not_fire_elsewhere(cx: &mut TestAppContext) {
    let src = "| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n\n普通一。\n\n普通二。\n";
    let (mut vis, handle) = editor_with(cx, src);
    draw(&mut vis);

    // ① 格子里打字：直接进格子，不垫空行
    let cell = handle
        .read_with(&vis, |e, _| e.doc.source().find("2").unwrap())
        .unwrap();
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(cell + 1));
        })
        .unwrap();
    draw(&mut vis);
    assert!(
        !handle.read_with(&vis, |e, _| e.doc.table_absorbs_at(cell + 1)).unwrap(),
        "格子里不触发保护"
    );

    // ② 两个普通段落之间的空行打字：不垫空行（上下都不是表格）
    let blank = handle
        .read_with(&vis, |e, _| e.doc.source().find("\n\n普通二").unwrap() + 1)
        .unwrap();
    assert!(
        !handle.read_with(&vis, |e, _| e.doc.table_absorbs_at(blank)).unwrap(),
        "普通段落间的空行不触发保护"
    );
}

/// **点正文里的脚注引用 → 光标跳到定义**（S5，对标 Typora）。
/// 全链路：真鼠标点击，走 handle_click 的脚注分支。
#[gpui::test]
fn clicking_a_footnote_reference_jumps_to_its_definition(cx: &mut TestAppContext) {
    let src = "正文引用[^1]在这里。\n\n[^1]: 脚注内容。\n";
    let (mut vis, handle) = editor_with(cx, src);
    draw(&mut vis);

    // 把光标先放进 `[^1]` 引用里，渲染一帧后 `caret_anim` 的窗口坐标
    // 就是「引用里」最可靠的点击点 —— 与绘制同一套几何来源（纯估算
    // 被字体渲染差出几像素就会挪出引用区间，30px / 75px / text_index
    // 三种都试过不稳）。
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("[^1]").unwrap() + 1;
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    // 选区移动后渲一帧（paint 里 set_target 记下本帧光标位置）。
    draw(&mut vis);
    let (click_x, click_y) = handle
        .read_with(&vis, |e, _| (e.caret_anim.tx, e.caret_anim.ty))

        .unwrap();
    assert!(click_x > 0.0 && click_y > 0.0, "引用应在第一可见行");
    vis.simulate_mouse_down(
        gpui::point(gpui::px(click_x), gpui::px(click_y)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    vis.simulate_mouse_up(
        gpui::point(gpui::px(click_x), gpui::px(click_y)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    vis.run_until_parked();
    draw(&mut vis);

    let caret = handle.read_with(&vis, |e, _| e.doc.selection().head).unwrap();
    let def_at = handle
        .read_with(&vis, |e, _| e.doc.source().find("[^1]:").unwrap())
        .unwrap();
    assert!(
        caret >= def_at,
        "点击脚注引用应跳到定义（caret={caret}，定义在 {def_at}）"
    );
}

/// **「输入 → 呈现」延迟被测量并清零**（PERF-02）：编辑后渲染一帧，
/// `perf.input_paint_us` 必须带上非零延迟、`last_edit_instant` 清空；
/// 无编辑的帧归零。这是路线图 A1–A6 假设的验证前提。
#[gpui::test]
fn edit_latency_is_measured_and_cleared_by_paint(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "正文\n");
    draw(&mut vis);
    // 首帧无编辑
    assert_eq!(
        handle.read_with(&vis, |e, _| e.perf.input_paint_us).unwrap(),
        0,
        "无编辑帧延迟应为 0"
    );

    handle
        .update(&mut vis, |e, _w, cx| {
            e.doc.insert("字");
            e.after_edit(cx);
        })
        .unwrap();
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            // 同一次 draw 里可能跟一个「无编辑」的重置帧，一闪的延迟值
            // 无法事后读取 —— 用捕获计数器断言（不受帧竞态影响）。
            assert!(
                e.latency_capture_count >= 1,
                "编辑后的呈现帧必须带上非零延迟测量"
            );
            assert!(
                e.last_edit_instant.is_none(),
                "测量必须收口，否则下一帧会重复统计同一次编辑"
            );
        })
        .unwrap();

    // 后续无编辑帧：延迟归零（不会沿用上一次的值）
    draw(&mut vis);
    assert_eq!(
        handle.read_with(&vis, |e, _| e.perf.input_paint_us).unwrap(),
        0
    );
}
