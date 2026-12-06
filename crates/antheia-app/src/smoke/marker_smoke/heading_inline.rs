//! 标题井号与行内标记（加粗）的显隐、分隔线不触发智能破折号。

use super::*;

/// 连续输入三个减号必须保留为分隔线，正文里的双减号仍转破折号。
#[gpui::test]
fn typing_a_rule_does_not_trigger_smart_dashes(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    handle
        .update(&mut vis, |e, _w, _cx| e.settings.smart_punct = true)
        .unwrap();
    for _ in 0..3 {
        vis.simulate_input("-");
        draw(&mut vis);
    }
    handle
        .read_with(&vis, |e, _| {
            assert_eq!(e.doc.source(), "---");
            assert!(matches!(
                e.doc.block_doc().blocks[0].kind,
                antheia_markdown::BlockKind::ThematicBreak
            ));
        })
        .unwrap();

    let (mut vis, handle) = editor_with(cx, "prose");
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.settings.smart_punct = true;
            e.doc.set_selection_raw(Selection::caret(e.doc.len()));
        })
        .unwrap();
    for _ in 0..3 {
        vis.simulate_input("-");
    }
    handle
        .read_with(&vis, |e, _| assert_eq!(e.doc.source(), "prose—"))
        .unwrap();
}

/// 光标在 `#` **左边**（行首）时，`#` 必须显示出来。
///
/// 这是用户报的原话：「如果光标在 # 这些命令左边的话，这些东西都不会显示」。
#[gpui::test]
fn caret_left_of_the_hash_still_shows_the_marker(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "# 标题\n\n正文。\n");
    for at in [0usize, 1, 2, 3] {
        handle
            .update(&mut vis, |e, _w, _cx| {
                e.doc.set_selection_raw(Selection::caret(at));
            })
            .unwrap();
        draw(&mut vis);
        handle
            .update(&mut vis, |e, _w, _cx| {
                let t = line_texts(e);
                assert!(
                    t[0].starts_with("# "),
                    "光标 offset={at} 时标题行应显示 `# `，实际 {:?}",
                    t[0]
                );
            })
            .unwrap();
    }
}

/// **点击在 `#` 左边的空白处**时，`#` 必须显示出来。
///
/// 这是用户报的原话的**真实操作路径**：不是程序化设 caret，而是鼠标点击。
/// 之前几条测试都是直接 `set_selection_raw`，绕过了命中测试 ——
/// 而命中测试恰恰是唯一会算出「行首之前」的偏移的地方。
#[gpui::test]
fn clicking_left_of_the_hash_shows_the_marker(cx: &mut TestAppContext) {
    let src = "# 标题\n\n正文。\n";
    let (mut vis, handle) = editor_with(cx, src);

    // 取标题行文字左边界（`#` 的起点），然后在它左边点
    let (left_x, y) = handle
        .update(&mut vis, |e, _w, _cx| {
            let row = e.rows.iter().find(|r| r.line == 0).expect("找不到标题行");
            (row.box_.text_left, row.box_.y_top + row.box_.line_height * 0.5)
        })
        .unwrap();

    for dx in [0.0f32, -8.0, -24.0, -60.0] {
        let x = left_x + dx;
        handle
            .update(&mut vis, |e, _w, cx| {
                e.handle_click(gpui::point(gpui::px(x), gpui::px(y)), false, 1, cx);
            })
            .unwrap();
        draw(&mut vis);
        handle
            .update(&mut vis, |e, _w, _cx| {
                let t = line_texts(e);
                let off = e.doc.selection().head;
                assert!(
                    t[0].starts_with("# "),
                    "点击 x={x}（左移 {dx}）后 offset={off}，标题行应显示 `# `，实际 {:?}",
                    t[0]
                );
            })
            .unwrap();
    }
}

/// 同一行内来回移动光标，标记要**一直**在（不能只在某些位置露）。
#[gpui::test]
fn the_marker_stays_visible_anywhere_on_its_line(cx: &mut TestAppContext) {
    let src = "### 三级标题\n\n正文。\n";
    let (mut vis, handle) = editor_with(cx, src);
    // 行内每一个字节位置都试一遍
    for at in 0..=src.find('\n').unwrap() {
        handle
            .update(&mut vis, |e, _w, _cx| {
                e.doc.set_selection_raw(Selection::caret(at));
            })
            .unwrap();
        draw(&mut vis);
        handle
            .update(&mut vis, |e, _w, _cx| {
                let t = line_texts(e);
                assert!(
                    t[0].starts_with("### "),
                    "光标 offset={at} 时三级标题应显示 `### `，实际 {:?}",
                    t[0]
                );
            })
            .unwrap();
    }
}

/// **在一段加粗文字里连续打字**：星号要一直露着，不能打着打着缩回去。
///
/// 这条盯的是 id 设计：若把「光标原始字节偏移」放进单元 id，每打一个字
/// id 都变，实测行高每次都被丢掉、退回基线再顶回来 —— 打字时光标附近
/// 会轻微上下晃。所以 id 里存的是「光标压在第几个行内片段上」。
#[gpui::test]
fn typing_inside_bold_keeps_the_markers_visible(cx: &mut TestAppContext) {
    let src = "前 **粗** 后\n";
    let (mut vis, handle) = editor_with(cx, src);
    let inside = src.find('粗').unwrap() + 1;

    for i in 0..4 {
        handle
            .update(&mut vis, |e, _w, _cx| {
                e.doc.set_selection_raw(Selection::caret(inside + i));
                e.doc.insert("字");
            })
            .unwrap();
        draw(&mut vis);
        handle
            .update(&mut vis, |e, _w, _cx| {
                let t = &e.doc.layout().lines[0].text;
                assert!(
                    t.starts_with("前 **"),
                    "第 {i} 次打字后星号应仍然露着，实际 {t:?}"
                );
            })
            .unwrap();
    }
}

/// 光标在 `**粗**` 之外时，星号必须收回去。
#[gpui::test]
fn markers_hide_when_the_caret_leaves_the_span(cx: &mut TestAppContext) {
    let src = "前 **粗** 后\n";
    let (mut vis, handle) = editor_with(cx, src);

    // 外面
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(Selection::caret(0));
        })
        .unwrap();
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, _cx| {
            assert_eq!(e.doc.layout().lines[0].text, "前 粗 后", "段外应藏星号");
        })
        .unwrap();

    // 进去
    let inside = src.find('粗').unwrap() + 1;
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(Selection::caret(inside));
        })
        .unwrap();
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, _cx| {
            assert_eq!(e.doc.layout().lines[0].text, "前 **粗** 后", "段内应露星号");
        })
        .unwrap();

    // 再出来
    let after = src.find('后').unwrap();
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(Selection::caret(after));
        })
        .unwrap();
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, _cx| {
            assert_eq!(e.doc.layout().lines[0].text, "前 粗 后", "离开后应再藏起来");
        })
        .unwrap();
}
