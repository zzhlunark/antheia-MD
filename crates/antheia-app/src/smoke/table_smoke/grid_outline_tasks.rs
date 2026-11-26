//! 表格网格点击插入、格间悬停、大纲跳转高亮、任务框切换保视口。

use super::*;

/// **表格网格：正常节奏的点击必须真的插表**（回归：B1 的「点外面收起」
/// 挂在全屏层的 mouse_down 上，按下格子的瞬间浮层被卸载，格子的
/// on_click（挂在 mouse_up 上）永远轮不到 —— 只有帧间隔内的鬼速
/// 连击才碰巧成功。用户报「表格无法插入了」。）
///
/// 节奏是关键：down 之后**渲一帧再 up**（真实点击 down/up 间隔约
/// 100ms ≈ 6 帧），旧代码在这一帧就把浮层卸了。
#[gpui::test]
fn clicking_a_grid_cell_inserts_a_table_at_human_speed(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.table_grid_open = true;
        })
        .unwrap();
    draw(&mut vis);

    // 弹层坐标：top = 标题栏 34 + 格式栏 34（单标签无标签条）；
    // 格间距 3 归左/上格，wrapper 内边距 1.5 + 格子 16。
    let cell_x = |c: usize| 413.0 + 8.0 + c as f32 * 19.0 + 1.5 + 8.0;
    let cell_y = |r: usize| 68.0 + 8.0 + r as f32 * 19.0 + 1.5 + 8.0;

    vis.simulate_mouse_down(
        gpui::point(gpui::px(cell_x(2)), gpui::px(cell_y(2))),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    draw(&mut vis); // ← 旧 bug 在这里卸载浮层
    vis.simulate_mouse_up(
        gpui::point(gpui::px(cell_x(2)), gpui::px(cell_y(2))),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    vis.run_until_parked();
    draw(&mut vis);

    let in_table = handle
        .read_with(&vis, |e, _| e.doc.table_position().is_some())
        .unwrap();
    assert!(in_table, "点击 (3,3) 格应当插入一张 3×3 表");
    assert!(
        !handle.read_with(&vis, |e, _| e.table_grid_open).unwrap(),
        "插入后浮层应收起"
    );
}

/// 格子之间的**空隙**也算悬停（归左/上格）—— 小格子之间划过时高亮
/// 不闪烁；这是用户点名要的（「鼠标在空隙的话也应当是选中的」）。
#[gpui::test]
fn hovering_a_gap_between_cells_selects(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.table_grid_open = true;
        })
        .unwrap();
    draw(&mut vis);

    // 第 0/1 列之间、第 0/1 行之间的空隙中心
    let gap_x = 413.0 + 8.0 + 19.0 - 1.5;
    let gap_y = 68.0 + 8.0 + 19.0 - 1.5;
    vis.simulate_mouse_move(
        gpui::point(gpui::px(gap_x), gpui::px(gap_y)),
        None,
        gpui::Modifiers::default(),
    );
    draw(&mut vis);
    assert_eq!(
        handle.read_with(&vis, |e, _| e.table_grid_hover).unwrap(),
        Some((0, 0)),
        "空隙应选中它左/上那格 (0,0)"
    );
}

/// 侧栏跳转三合一验收（用户报「光标位置有问题」「识别位置和跳转的
/// 位置不一致」）：点大纲第 N 节 → 动画收敛后，(a) 光标在该节标题
/// 行首；(b) 侧栏高亮**就是**第 N 节；(c) 视口顶行与 1/3 锚点换算
/// 的预期一致。三者对不上就是回归。
#[gpui::test]
fn outline_jump_lands_caret_and_highlight_together(cx: &mut TestAppContext) {
    let mut text = String::new();
    let body = "这一节正文足够长，会在真实窗口里折成好几行，".repeat(8);
    for i in 0..20 {
        text.push_str(&format!("# 第 {i} 节标题\n\n{body}\n\n第二段也有一点内容，避免行数太少。\n\n"));
    }
    let (mut vis, handle) = editor_with(cx, &text);
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.refresh_sidebar();
        })
        .unwrap();
    let target_off = handle
        .read_with(&vis, |e, _| e.outline[10].offset)
        .unwrap();
    let target_line = handle
        .read_with(&vis, |e, _| e.doc.line_index_of(target_off).unwrap())
        .unwrap();

    handle
        .update(&mut vis, |e, _w, cx| {
            e.scroll_to_outline(10, cx);
        })
        .unwrap();
    // 滚动动画按 16ms ticker 收敛（τ=46ms，300ms 足够）—— 测试时钟
    // 是虚拟的，advance_clock 驱动 ticker
    for _ in 0..24 {
        cx.executor().advance_clock(std::time::Duration::from_millis(16));
        vis.run_until_parked();
        draw(&mut vis);
    }

    let (caret, active) = handle
        .read_with(&vis, |e, _| (e.doc.selection().head, e.active_outline))
        .unwrap();
    // 光标吸出 `# ` 标记缺口：落在标题**文字**起点，而不是 `#` 前面
    //（在那里打字会把标记顶坏）
    let marker_len = "# 第 10 节标题".find('第').unwrap();
    assert_eq!(caret, target_off + marker_len, "光标应落在标题文字起点");
    assert_eq!(active, Some(10), "高亮应当就是被点的那一节，实际 {active:?}");
    // 几何断言：标题距**视口内容顶**（识别探针同一套换算：
    // -offset - PAD_TOP）应正好 ≈ vh/3 —— 与 update_active_outline
    // 的 probe 完全同源，对不上就是跳转与识别又漂了
    let (off_y, y10, vh) = handle
        .read_with(&vis, |e, _| {
            (
                f32::from(e.scroll.offset().y),
                e.doc.y_of_line(target_line),
                e.viewport_height,
            )
        })
        .unwrap();
    let scrolled = (-off_y - crate::doc_view::PAD_TOP).max(0.0);
    let want = vh * crate::editor::JUMP_ANCHOR_RATIO;
    assert!(
        (y10 - scrolled - want).abs() <= 3.0,
        "标题应落在 1/3 线上：距内容顶 {}px，期望 {want}px",
        y10 - scrolled
    );
}

/// **跳首节 / 末节时高亮必须就是被点的那一节**（用户报「左侧判定的
/// 章节和跳转的章节不一致」）。
///
/// 文档顶部/底部滚不到 1/3 线：首节的标题上方、末节的标题下方都没有
/// 足够内容把标题推到锚点线上。探针这时会落到邻节，所以跳转落点要
/// 钉住被点的那一节（`outline_pin`），直到用户自己滚走。
#[gpui::test]
fn outline_jump_to_the_edges_highlights_the_clicked_section(cx: &mut TestAppContext) {
    let mut text = String::new();
    for i in 0..20 {
        text.push_str(&format!(
            "# 第 {i} 节标题\n\n这一节有两段正文。\n\n第二段也有一点内容，避免行数太少。\n\n"
        ));
    }
    let (mut vis, handle) = editor_with(cx, &text);
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, _cx| e.refresh_sidebar())
        .unwrap();
    let n = handle.read_with(&vis, |e, _| e.outline.len()).unwrap();
    assert!(n >= 3, "前置条件：应当解析出多个标题，实际 {n}");

    // 先跳末节、再跳首节：两次都是从别的节跳过来，光标该吸到标题文字上。
    for target in [n - 1, 0] {
        handle
            .update(&mut vis, |e, _w, cx| e.scroll_to_outline(target, cx))
            .unwrap();
        for _ in 0..24 {
            cx.executor().advance_clock(std::time::Duration::from_millis(16));
            vis.run_until_parked();
            draw(&mut vis);
        }
        let (caret, active, expected_caret, off) = handle
            .read_with(&vis, |e, _| {
                let off = e.outline[target].offset;
                // 标题文字起点：跳过 `# ` 标记。不能用 `snap_offset` 反推 ——
                // 光标落到标题上之后该行变成激活块、标记显示方式会变。
                let src = e.doc.source();
                let text_at = off + src[off..].find('第').expect("标题应当以「第」开头");
                (e.doc.selection().head, e.active_outline, text_at, off)
            })
            .unwrap();
        assert_eq!(
            active,
            Some(target),
            "跳到第 {target} 节（共 {n} 节）后高亮必须是它"
        );
        assert_eq!(
            caret, expected_caret,
            "光标应落在第 {target} 节标题文字起点（大纲 offset={off}）"
        );

        // 用户自己滚动 → 钉住失效，高亮回到探针判据。
        // 首节往下滚、末节往上滚，两个方向都真的能改变偏移。
        handle
            .update(&mut vis, |e, _w, _cx| {
                let y = f32::from(e.scroll.offset().y);
                let dy = if target == 0 { -120.0 } else { 120.0 };
                e.scroll
                    .set_offset(gpui::point(e.scroll.offset().x, gpui::px(y + dy)));
            })
            .unwrap();
        draw(&mut vis);
        let pinned = handle
            .read_with(&vis, |e, _| e.outline_pin.is_some())
            .unwrap();
        assert!(!pinned, "滚动离开落点后钉住必须失效，实际仍在钉第 {target} 节");
    }
}

/// 勾任务框**不许把视口拽回光标**（用户报「点任务项会跳」）。
///
/// `after_edit` 在不增删行时会把光标滚进视口；勾 todo 的光标留在
/// 远处、用户看的是勾选框这一屏，于是点一下整页跳回旧光标。
#[gpui::test]
fn toggling_a_task_box_keeps_the_viewport_and_caret(cx: &mut TestAppContext) {
    let mut text = String::new();
    for i in 0..40 {
        text.push_str(&format!("前置第 {i} 段。\n\n"));
    }
    text.push_str("- [ ] 勾我\n\n");
    for i in 0..40 {
        text.push_str(&format!("后文第 {i} 段。\n\n"));
    }
    let (mut vis, handle) = editor_with(cx, &text);
    draw(&mut vis);

    // 任务行放在视口上部，光标留在文末（视口外）。
    let before_caret = handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("勾我").unwrap();
            let line = e.doc.line_index_of(at).unwrap();
            let y = e.doc.y_of_line(line);
            let want = (y - 80.0 + crate::doc_view::PAD_TOP).max(0.0);
            e.scroll
                .set_offset(gpui::point(e.scroll.offset().x, gpui::px(-want)));
            e.doc
                .set_selection_raw(antheia_doc::Selection::caret(e.doc.len()));
            e.doc.selection().head
        })
        .unwrap();
    draw(&mut vis);
    // 上面这次 draw 可能按 gpui 的边界微调偏移，以它为准
    let before_off = handle
        .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
        .unwrap();
    assert!(before_off < -100.0, "前置：视口应当已经滚离文首（{before_off}）");

    let box_center = handle
        .read_with(&vis, |e, _| {
            let at = e.doc.source().find("- [ ] 勾我").unwrap();
            let row = e
                .rows
                .iter()
                .find(|r| at >= r.box_.src_start && at <= r.box_.src_end)
                .expect("任务行必须在视口里");
            assert!(
                row.plan
                    .indents
                    .iter()
                    .any(|m| matches!(m, antheia_layout::IndentMark::Checkbox { .. })),
                "前置：这一行应当有勾选框标记"
            );
            let b = crate::doc_view::task_bounds(row.box_, row.plan.metrics.font_size);
            gpui::point(b.origin.x + b.size.width / 2.0, b.origin.y + b.size.height / 2.0)
        })
        .unwrap();
    handle
        .update(&mut vis, |e, _w, cx| e.handle_click(box_center, false, 1, cx))
        .unwrap();
    // 滚动动画的 ticker 跑几帧：修复前这里会把偏移拉向文末光标
    for _ in 0..24 {
        cx.executor().advance_clock(std::time::Duration::from_millis(16));
        vis.run_until_parked();
        draw(&mut vis);
    }

    let (after_off, after_caret, toggled) = handle
        .read_with(&vis, |e, _| {
            (
                f32::from(e.scroll.offset().y),
                e.doc.selection().head,
                e.doc.source().contains("- [x] 勾我"),
            )
        })
        .unwrap();
    assert!(toggled, "前置：点击必须真的翻转勾选框");
    assert_eq!(after_caret, before_caret, "勾选不该移动光标");
    assert!(
        (after_off - before_off).abs() < 0.5,
        "勾选不该移动视口：{before_off} → {after_off}"
    );
}
