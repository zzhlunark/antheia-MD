//! 滚动手感、8×8 表格网格、滚动条命中与拖拽守卫、大纲同步。

use super::*;

// ──────────────────────────────────────────────────────
//  滚动手感 / 中键拖拽 / 表格网格 8×8
// ──────────────────────────────────────────────────────

/// 8×8 网格能建出 8 行 8 列的表。
#[gpui::test]
fn the_grid_can_build_an_eight_by_eight_table(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| {
            e.doc.insert_table(crate::format_bar::TABLE_GRID, crate::format_bar::TABLE_GRID);
            e.after_edit(cx);
        })
        .unwrap();
    let text = handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap();
    // 表头 + 分隔 + 7 个数据行
    assert_eq!(text.lines().count(), 9, "8 行表格应当有 9 条源文本行");
    assert!(text.starts_with("|  |  |  |  |  |  |  |  |"), "应当是 8 列：{text:?}");
    assert!(text.contains("| --- | --- | --- | --- | --- | --- | --- | --- |"));
}

/// **滚动是直接落位的，没有平滑动画**（2026-10-30）。
///
/// 用户要求「去掉所有的行平滑移动，只保留光标的平滑」。滚动在视觉上
/// 就是整屏的行一起滑，属于同一类观感 —— 所以它也从「指数逼近动画」
/// 改成了立刻到位。
///
/// 这条测试钉住的是**新行为**：设了目标，偏移当帧就是目标值。
/// 早先这里断言的是「第一帧不该跳到目标」，正好相反。
#[gpui::test]
fn scrolling_lands_immediately_without_gliding(cx: &mut TestAppContext) {
    // 必须有足够长的内容 —— 空文档滚不动（gpui 会把偏移夹回 0）
    let long: String = (0..200).map(|i| format!("第 {i} 行
")).collect();
    let (mut vis, handle) = editor_with(cx, &long);
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| e.jump_scroll_to(-400.0, cx))
        .unwrap();
    let after = handle
        .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
        .unwrap();
    assert_eq!(after, -400.0, "滚动必须当帧落位，不许有过渡动画");
}

/// 连续设目标时，每次都是立刻落位 —— 不存在「追赶」这回事了。
#[gpui::test]
fn repeated_scroll_targets_all_land_immediately(cx: &mut TestAppContext) {
    let long: String = (0..200).map(|i| format!("第 {i} 行
")).collect();
    let (mut vis, handle) = editor_with(cx, &long);
    draw(&mut vis);
    for i in 1..=5 {
        let want = -80.0 * i as f32;
        handle
            .update(&mut vis, |e, _w, cx| e.jump_scroll_to(want, cx))
            .unwrap();
        let got = handle
            .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
            .unwrap();
        assert_eq!(got, want, "第 {i} 次设目标应当立刻到位");
    }
}

/// 光标在表格里时，表格操作按钮并入格式栏，不再多占一整行。
///
/// 用户要求「表格这种工具可以合并到工具条，就不要过多的行数了」。
#[gpui::test]
fn table_tools_do_not_add_an_extra_row(cx: &mut TestAppContext) {
    // 先放一段正文再插表：锚点稳定性断言需要一个**表格外**的偏移
    let (mut vis, handle) = editor_with(cx, "段落\n\n");
    draw(&mut vis);
    let h_empty = handle.read_with(&vis, |e, _| e.viewport_height).unwrap();

    handle
        .update(&mut vis, |e, _w, cx| {
            e.doc.insert_table(2, 2);
            let head = e.doc.selection().head; // 格内（insert_table 落位）
            // 表落在文档开头（caret 在 0）；表后补一行正文，
            // 锚点稳定性断言才有一个**表格外**的偏移可用。
            e.doc.replace(e.doc.len(), e.doc.len(), "尾巴\n");
            // replace 会把光标带去追加的末尾，设回格内
            e.doc.set_selection_raw(antheia_doc::Selection::caret(head));
            e.after_edit(cx);
        })
        .unwrap();
    draw(&mut vis);
    let h_table = handle.read_with(&vis, |e, _| e.viewport_height).unwrap();
    // 表格工具**并入中组**（用户定的结构）：进表格只在按钮换行时才
    // 多占一行 —— 钉住这个量，防止工具栏高度被悄悄顶高一大截。
    // 36 = FORMAT_BAR_H(34) + 行间距 2（见 format_bar_height 的多行公式）
    let delta = h_empty - h_table;
    assert!(
        delta == 0.0 || delta == crate::editor::FORMAT_BAR_H + 2.0,
        "进表格最多多占一行工具栏（并入中组，按钮换行时才多一行）：{delta}"
    );
    assert!(
        handle.read_with(&vis, |e, _| e.doc.table_position().is_some()).unwrap(),
        "前置条件：光标在表格里"
    );
    // 拖选中工具可见性按**锚点**冻结：锚点在表格外、哪怕 head 拖进了
    // 表格，按钮组也不许中途出现（栏高跳、内容位移、拖选路径全乱）。
    handle
        .update(&mut vis, |e, _w, _cx| {
            let head = e.doc.selection().head;
            // 表在文档开头，锚点用「尾巴」行的行首（表格外）
            let tail = e.doc.len() - 7; // 尾巴 = 6 字节 + \n
            e.set_drag_state_for_test(true, tail);
            assert!(!e.table_tools_visible(), "锚点在表格外，拖选中不该显示表格按钮");
            e.set_drag_state_for_test(true, head); // 锚点在格内（按下时的 head）
            assert!(e.table_tools_visible(), "锚点在表格内，拖选中应保持显示");
            e.set_drag_state_for_test(false, 0);
        })
        .unwrap();
}

// ──────────────────────────────────────────────────────
//  滚动条 / 大纲同步
// ──────────────────────────────────────────────────────

/// 滚动条命中区：贴着内容区右沿的那一窄条。
#[gpui::test]
fn the_scrollbar_strip_is_detected(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "内容\n");
    draw(&mut vis);
    let w = handle.read_with(&vis, |e, _| e.content_area_width).unwrap();
    // 正文中间 → 不在滚动条上
    assert!(
        !handle
            .read_with(&vis, |e, _| e.is_on_scrollbar(gpui::point(
                gpui::px(w * 0.5),
                gpui::px(100.0)
            )))
            .unwrap(),
        "正中间的点击不该被判成滚动条"
    );
    // 右沿内侧 4px → 在滚动条上
    assert!(
        handle
            .read_with(&vis, |e, _| e.is_on_scrollbar(gpui::point(
                gpui::px(w - 4.0),
                gpui::px(100.0)
            )))
            .unwrap(),
        "贴着右沿的点击必须交给滚动条，否则拖不动"
    );
}

// ──────────────────────────────────────────────────────
//  滚动条拖拽的按键守卫（用户报「没按住也能拖」）
// ──────────────────────────────────────────────────────

/// 造一个有滚动条的场景，返回（滑块中心的窗口坐标）。
///
/// 轨道贴内容区右沿（`right(1px)`、宽 10px），滑块比轨道左右各缩
/// 1.5px —— x 取轨道中点即可落在滑块上。
fn thumb_center(
    vis: &VisualTestContext,
    handle: &gpui::WindowHandle<Editor>,
) -> gpui::Point<gpui::Pixels> {
    handle
        .read_with(vis, |e, _| {
            let m = crate::scrollbar::scrollbar_metrics(
                e.viewport_height,
                e.doc.total_height(),
                -f32::from(e.scroll.offset().y),
                e.viewport_height,
            )
            .expect("测试内容必须溢出视口，否则没有滚动条");
            gpui::point(
                gpui::px(e.content_area_width - 6.0),
                gpui::px(e.scrollbar_origin_y() + m.thumb_top + m.thumb_h * 0.5),
            )
        })
        .unwrap()
}

/// **没按住鼠标，滑块不许跟手跑。**
///
/// 用户报「滚动条在没有按住的时候也可以拖拽」。根因是两件事叠加：
/// `scrollbar_drag` 在滑块外松手时收不到 up（残留成 Some），而
/// `on_mouse_move` 又不判 `pressed_button` —— 之后光标划过滑块就
/// 无按键拖动。这里模拟「残留状态 + 无按键移动」：偏移必须不动。
#[gpui::test]
fn the_thumb_does_not_drag_without_a_button_held(cx: &mut TestAppContext) {
    let text: String = "一行内容。\n".repeat(200);
    let (mut vis, handle) = editor_with(cx, &text);
    draw(&mut vis);

    // 模拟一次「在滑块外松手」留下的残留状态
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.scrollbar_drag = Some(6.0);
        })
        .unwrap();
    draw(&mut vis);
    let before = handle
        .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
        .unwrap();

    let at = thumb_center(&vis, &handle);
    // 无按键移动（gpui 传 pressed_button = None）
    vis.simulate_mouse_move(at, None, gpui::Modifiers::default());
    draw(&mut vis);

    let after = handle
        .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
        .unwrap();
    assert_eq!(before, after, "没按住鼠标，滑块不许拖动偏移");
}

/// 按住左键时拖拽**仍然工作**（防上面的守卫把正常路径也掐了）。
#[gpui::test]
fn the_thumb_still_drags_with_the_button_held(cx: &mut TestAppContext) {
    let text: String = "一行内容。\n".repeat(200);
    let (mut vis, handle) = editor_with(cx, &text);
    draw(&mut vis);

    let at = thumb_center(&vis, &handle);
    vis.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::default());
    draw(&mut vis);
    assert!(
        handle
            .read_with(&vis, |e, _| e.scrollbar_drag.is_some())
            .unwrap(),
        "按下滑块应进入拖拽状态"
    );

    // 往下拖 60px：内容应该往上滚（offset 变得更负）
    vis.simulate_mouse_move(
        gpui::point(at.x, at.y + gpui::px(60.0)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    draw(&mut vis);
    let off = handle
        .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
        .unwrap();
    assert!(off < 0.0, "往下拖滑块应当向上滚动内容，实际 {off}");
}

/// **长文档快速拖动：鼠标滑出滑块也要继续跟手**（用户报
/// 「范围过大拖到一半停止然后卡住」）。
///
/// `on_mouse_move` 只派发给光标悬停着的元素。长文档里滑块被
/// `MIN_THUMB_H` 钳到 28px，鼠标一帧滑出它上一次渲染的位置后，
/// 挂在滑块上的 move 永远收不到 —— 跟随必须挂在覆盖全窗口的
/// body 层。这里用 2000 行（滑块 28px），一次移动 300px（远远
/// 出滑块），偏移必须照样跟手。
#[gpui::test]
fn fast_drag_leaving_the_thumb_still_follows(cx: &mut TestAppContext) {
    let text: String = "一行内容。\n".repeat(2000);
    let (mut vis, handle) = editor_with(cx, &text);
    draw(&mut vis);

    let thumb_h = handle
        .read_with(&vis, |e, _| {
            crate::scrollbar::scrollbar_metrics(
                e.viewport_height,
                e.doc.total_height(),
                0.0,
                e.viewport_height,
            )
            .map(|m| m.thumb_h)
        })
        .unwrap()
        .expect("长文档必须有滚动条");
    assert!(
        thumb_h <= crate::scrollbar::MIN_THUMB_H + 0.5,
        "前置：滑块必须已被下限钳住（{thumb_h}px），否则测不出滑出场景"
    );

    let at = thumb_center(&vis, &handle);
    vis.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::default());
    draw(&mut vis);

    // 一次移动 300px —— 远远滑出 28px 的滑块命中区
    vis.simulate_mouse_move(
        gpui::point(at.x, at.y + gpui::px(300.0)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    draw(&mut vis);
    let off = handle
        .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
        .unwrap();
    assert!(
        off < -100.0,
        "鼠标滑出滑块后拖动必须继续跟手，实际偏移 {off}"
    );

    // 反方向来一次同样要跟手（拖回去）
    vis.simulate_mouse_move(at, gpui::MouseButton::Left, gpui::Modifiers::default());
    draw(&mut vis);
    let back = handle
        .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
        .unwrap();
    assert!(
        back > off,
        "拖回起点偏移应当回升，实际 {back}（之前 {off}）"
    );
}

/// **在滑块外松手也必须收尾**（body 兜底 up 的存在意义）。
///
/// gpui 的 up 只派发给光标所在元素：拖到底时鼠标早已越过滑块下沿，
/// 滑块自己的 on_mouse_up 收不到。没有兜底，`scrollbar_drag` 残留
/// 成 Some，配合移动事件就成了「没按住也能拖」。
#[gpui::test]
fn releasing_outside_the_thumb_still_ends_the_drag(cx: &mut TestAppContext) {
    let text: String = "一行内容。\n".repeat(200);
    let (mut vis, handle) = editor_with(cx, &text);
    draw(&mut vis);

    handle
        .update(&mut vis, |e, _w, _cx| {
            e.scrollbar_drag = Some(6.0);
        })
        .unwrap();
    draw(&mut vis);

    // 在正文中间松手（不在滑块上）
    let w = handle.read_with(&vis, |e, _| e.content_area_width).unwrap();
    vis.simulate_mouse_up(
        gpui::point(gpui::px(w * 0.5), gpui::px(200.0)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    assert!(
        handle
            .read_with(&vis, |e, _| e.scrollbar_drag.is_none())
            .unwrap(),
        "滑块外松手必须清掉拖拽状态"
    );

    // 中键平移同理：别处松手也要收尾
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.pan_drag = Some((100.0, 0.0));
        })
        .unwrap();
    vis.simulate_mouse_up(
        gpui::point(gpui::px(w * 0.5), gpui::px(200.0)),
        gpui::MouseButton::Middle,
        gpui::Modifiers::default(),
    );
    assert!(
        handle
            .read_with(&vis, |e, _| e.pan_drag.is_none())
            .unwrap(),
        "中键在别处松手也必须清掉平移状态"
    );
}

/// 大纲同步：判据是「标题越过**视口上部 1/3 线**」（与跳转锚点
/// `JUMP_ANCHOR_RATIO` 同源），而不是「标题完整翻过顶部」。
///
/// 早先版本写的是 `min(锚点, 顶部+两行)` —— 两项都随滚动同速增长，
/// min 永远取到后者，锚点从未生效，行为退回「完整翻过」。这条测试
/// 因此加强为断言**精确节数**（高亮节标题在线上、下一节在线下），
/// 「高亮前进了」这种弱断言抓不住那个 bug。
#[gpui::test]
fn the_outline_follows_the_upper_third_of_the_viewport(cx: &mut TestAppContext) {
    let mut text = String::new();
    for i in 0..12 {
        text.push_str(&format!("# 第 {i} 节\n\n正文若干行。\n\n"));
    }
    let (mut vis, handle) = editor_with(cx, &text);
    draw(&mut vis);
    // `refresh_sidebar` 才会填 `outline`
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.refresh_sidebar();
            e.update_active_outline();
        })
        .unwrap();
    let n = handle.read_with(&vis, |e, _| e.outline.len()).unwrap();
    assert!(n > 3, "前置条件：应当解析出多个标题，实际 {n}");

    // 文首：高亮的是「1/3 线所在的那一节」—— 定义性质为
    // 「高亮节的标题在线上（或恰好在线上），下一节的标题在线下」。
    // 章节短时文首可能已经越过几节，这是锚点判据的固有结果。
    let (first, heading_ys, probe) = handle
        .read_with(&vis, |e, _| {
            let probe = (e.viewport_height * crate::editor::JUMP_ANCHOR_RATIO
                - crate::doc_view::PAD_TOP)
                .max(0.0)
                + 0.5;
            let ys: Vec<f32> = e
                .outline
                .iter()
                .map(|it| {
                    e.doc
                        .line_index_of(it.offset)
                        .map(|i| e.doc.y_of_line(i))
                        .unwrap_or(f32::MAX)
                })
                .collect();
            (e.active_outline, ys, probe)
        })
        .unwrap();
    let idx = first.expect("文首也应当有高亮");
    assert!(
        heading_ys[idx] <= probe,
        "高亮节的标题（{}）必须在 1/3 线（{probe}）之上",
        heading_ys[idx]
    );
    assert!(
        idx + 1 >= heading_ys.len() || heading_ys[idx + 1] > probe,
        "下一节的标题（{}）必须还在 1/3 线之下，否则该高亮下一节",
        heading_ys.get(idx + 1).copied().unwrap_or(f32::MAX)
    );

    // 探针落到第 7 节（下标 6）标题下方一点 → 高亮必须**恰好**是它。
    // +40 让探针落在节内中部，避开「恰好压线」的浮点边界。
    let far = handle
        .read_with(&vis, |e, _| {
            // 第 7 个标题的 y（内容坐标）
            e.doc
                .line_index_of(e.outline[6].offset)
                .map(|i| e.doc.y_of_line(i))
        })
        .unwrap();
    let Some(far) = far else {
        panic!("算不出第 7 个标题的 y");
    };
    handle
        .update(&mut vis, |e, _w, _cx| {
            let want = (far + 40.0 + crate::doc_view::PAD_TOP
                - e.viewport_height * crate::editor::JUMP_ANCHOR_RATIO)
                .max(0.0);
            e.scroll
                .set_offset(gpui::point(e.scroll.offset().x, gpui::px(-want)));
            e.update_active_outline();
        })
        .unwrap();
    let later = handle.read_with(&vis, |e, _| e.active_outline).unwrap();
    assert_eq!(later, Some(6), "探针在第 7 节内，高亮必须是第 7 节");
}
