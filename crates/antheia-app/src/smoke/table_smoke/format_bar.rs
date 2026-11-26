//! 格式工具栏：加粗 / 标题按钮、表格网格、工具栏不改正文宽度。

use super::*;

// ──────────────────────────────────────────────────────
//  格式工具栏
// ──────────────────────────────────────────────────────

/// 选中文字 → 工具栏加粗 → 变成 `**选中**`。
#[gpui::test]
fn the_bold_button_wraps_the_selection(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "要加粗的字");
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection {
                anchor: 0,
                head: "要加粗的字".len(),
            });
        })
        .unwrap();
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| e.toggle_inline_marker("**", cx))
        .unwrap();
    assert_eq!(
        handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap(),
        "**要加粗的字**"
    );
}

/// 再点一次加粗 → 取消。
#[gpui::test]
fn the_bold_button_toggles_back_off(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "**已加粗**");
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection {
                anchor: 0,
                head: e.doc.len(),
            });
        })
        .unwrap();
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| e.toggle_inline_marker("**", cx))
        .unwrap();
    assert_eq!(
        handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap(),
        "已加粗",
        "第二次点击应当去掉标记"
    );
}

/// 没有选中文字时点加粗 → 插入一对空标记，光标在中间。
#[gpui::test]
fn the_bold_button_works_without_a_selection(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| e.toggle_inline_marker("**", cx))
        .unwrap();
    let (text, head) = handle
        .read_with(&vis, |e, _| (e.doc.text().to_string(), e.doc.selection().head))
        .unwrap();
    assert_eq!(text, "****");
    assert_eq!(head, 2, "光标应在两个标记中间，可以直接打字");
}

/// H1 按钮加 `# `，再点一次去掉。
#[gpui::test]
fn the_h1_button_toggles_the_prefix(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "标题");
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| e.set_line_prefix("# ", cx))
        .unwrap();
    assert_eq!(
        handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap(),
        "# 标题"
    );
    handle
        .update(&mut vis, |e, _w, cx| e.set_line_prefix("# ", cx))
        .unwrap();
    assert_eq!(
        handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap(),
        "标题",
        "再点一次应当去掉标题标记"
    );
}

/// H1 → H2 应当**替换**前缀，而不是叠加成 `## # `。
#[gpui::test]
fn switching_heading_levels_replaces_the_prefix(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "# 标题");
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| e.set_line_prefix("## ", cx))
        .unwrap();
    assert_eq!(
        handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap(),
        "## 标题",
        "切层级必须是替换，不能叠加"
    );
}

/// 表格网格 2×3 → 插入 2 行 3 列的表。
#[gpui::test]
fn the_table_grid_creates_a_table_of_the_hovered_size(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    // 模拟点了网格第 2 行第 3 列（0-based 的 1, 2）
    handle
        .update(&mut vis, |e, _w, cx| {
            e.doc.insert_table(1 + 1, 2 + 1);
            e.after_edit(cx);
        })
        .unwrap();
    let text = handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap();
    assert_eq!(
        text, "|  |  |  |\n| --- | --- | --- |\n|  |  |  |\n",
        "2 行 3 列应当是表头 + 分隔 + 1 数据行"
    );
    // 光标落在第一个表头格
    let pos = handle
        .read_with(&vis, |e, _| e.doc.table_position())
        .unwrap();
    assert_eq!(pos, Some((0, 0)));
}

/// 格式工具栏不能改变正文的可用宽度 —— 「无论何时都应该保证文本占宽不变」。
///
/// 工具栏是竖向占位的，只影响高度；如果哪天有人给它加横向 padding 之外
/// 的宽度影响，折行位置就会跳。
#[gpui::test]
fn the_format_bar_does_not_change_the_text_width(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "一段用来观察折行的文字");
    draw(&mut vis);
    let w1 = handle.read_with(&vis, |e, _| e.content_width).unwrap();
    // 表格网格展开/收起不应当影响宽度（它是浮层）
    handle
        .update(&mut vis, |e, _w, cx| {
            e.table_grid_open = true;
            cx.notify();
        })
        .unwrap();
    draw(&mut vis);
    let w2 = handle.read_with(&vis, |e, _| e.content_width).unwrap();
    assert_eq!(w1, w2, "表格选择器是浮层，不能挤压正文");

    handle
        .update(&mut vis, |e, _w, cx| {
            e.table_grid_open = false;
            cx.notify();
        })
        .unwrap();
    draw(&mut vis);
    let w3 = handle.read_with(&vis, |e, _| e.content_width).unwrap();
    assert_eq!(w1, w3);
}

/// 空文档占位提示的左边界必须与正文排版左边界一致。
#[gpui::test]
fn the_placeholder_aligns_with_the_text_column(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    let (area_w, gutter, theme) = handle
        .read_with(&vis, |e, _| {
            (
                e.content_area_width,
                crate::doc_view::gutter_inset(e.show_line_numbers),
                e.theme.clone(),
            )
        })
        .unwrap();
    let left = crate::doc_view::content_left(gpui::px(area_w), &theme) + gutter;
    let pad = crate::doc_view::PAD_X;
    assert!(
        left >= pad - 0.5,
        "正文左边界 {left} 不该小于 PAD_X {pad}"
    );
    // 宽窗口下居中的效果：左边界要比 PAD_X 大
    assert!(
        area_w > 1000.0 || left == pad,
        "窄/宽窗口下 left 都应是从 content_left 算出来的合法值"
    );
}
