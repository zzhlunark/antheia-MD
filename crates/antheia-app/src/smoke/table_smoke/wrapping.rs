//! 折行：点击第二视觉行、工具栏前缀切换、折行选区整段涂色。

use super::*;

// ──────────────────────────────────────────────────────
//  折行的两处 bug（同一根因：`row.lines` 只有一条 WrappedLine）
// ──────────────────────────────────────────────────────

/// **折行段落的中间视觉行必须能被鼠标点到。**
///
/// 用户原话：「如果是单行文本多行显示，那么我无法通过鼠标选中中间段的
/// 文字」。
///
/// 根因：`offset_for_point` 按 `row.lines.iter().enumerate()` 找视觉行，
/// 但 gpui 把折行藏在**单个** `WrappedLine` 的 `wrap_boundaries` 里，
/// `row.lines` 只有一条 —— 循环只跑第一个视觉行，点第 2 行及以后一律
/// 返回 `row.box_.src_end`（段落末尾）。
#[gpui::test]
fn wrapped_lines_can_be_clicked_past_the_first_visual_row(cx: &mut TestAppContext) {
    // 一段长得必须折行的文字（窄窗口下必然折成多行），带唯一标记
    let long: String = "这是很长的一段文字。".repeat(24);
    let src = format!("{long}\n\n另一段。\n");
    let (mut vis, handle) = editor_with(cx, &src);
    draw(&mut vis);

    let (row_top, row_h, text_left) = handle
        .read_with(&vis, |e, _| {
            let row = e.rows.iter().find(|r| r.line == 0).expect("第 0 行应当在 rows 里");
            (row.box_.y_top, row.box_.height, row.box_.text_left)
        })
        .unwrap();

    assert!(
        row_h > 0.0,
        "前置条件：第 0 行应当有高度（不然这条测试什么也没验到）"
    );

    // 取行的**垂直中点**：折行够多时它一定落在第 2 个视觉行之后。
    let mid_y = row_top + row_h * 0.5;
    let off = handle
        .read_with(&vis, |e, _| {
            e.offset_for_point(gpui::point(gpui::px(text_left + 4.0), gpui::px(mid_y)))
        })
        .unwrap();
    let row_end = handle.read_with(&vis, |e, _| e.rows[0].box_.src_end).unwrap();
    assert!(
        off < row_end,
        "点在折行段落的中间，光标不该跳到段落末尾（off={off}，段落末尾={row_end}）"
    );
    assert!(off > 0, "点在中间，不该还是段首（off={off}）");
}

/// 格式栏的按钮都要真的能改到文本。
#[gpui::test]
fn the_format_bar_prefixes_switch_families(cx: &mut TestAppContext) {
    // 已经是 `## ` 的行按 H3，应当变成 `### ` 而不是 `### ## `
    let (mut vis, handle) = editor_with(cx, "## 标题\n");
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| {
            e.doc.set_selection_raw(antheia_doc::Selection {
                anchor: 3,
                head: 3,
            });
            e.set_line_prefix("### ", cx);
        })
        .unwrap();
    draw(&mut vis);
    let text = handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap();
    assert_eq!(text, "### 标题\n", "标题族应当互斥替换，不能叠加");

    // 有序列表按无序列表：`1. ` 应当被换成 `- `
    let (mut vis2, handle2) = editor_with(cx, "1. 项目\n");
    draw(&mut vis2);
    handle2
        .update(&mut vis2, |e, _w, cx| {
            e.doc.set_selection_raw(antheia_doc::Selection {
                anchor: 3,
                head: 3,
            });
            e.set_line_prefix("- ", cx);
        })
        .unwrap();
    draw(&mut vis2);
    let text = handle2.read_with(&vis2, |e, _| e.doc.text().to_string()).unwrap();
    assert_eq!(text, "- 项目\n", "有序列表切到无序列表应当替换而不是叠加");
}

// ──────────────────────────────────────────────────────
//  折行选区必须**整段**涂，中间的视觉行不能白着
// ──────────────────────────────────────────────────────

/// 「只有第一行和最后一行是蓝色的，中间是白的」这个 bug 的回归测试。
///
/// 用户原话：「长文本选中还是存在类似问题，只有全选中一整段才会全蓝，
/// 否则只会第一行和最后一行是蓝色的」。
///
/// 根因：`span_for_visual_line` 用「两端在不在这个视觉行上」判有没有选区。
/// **部分跨行**的选区（从视觉行 1 中间 → 视觉行 4 中间）会漏掉中间几行 ——
/// 它们两端都不在自己身上，被判成空。
///
/// 现在拿两端的**视觉行号**判：中间行一律涂满。
///
/// `WrappedLine` 没有公开构造 API，所以从**编辑器真实渲染出的 rows** 里
/// 拿 —— 顺便也保证了测的是真实排版，不是我自己捏的一组数据。
#[gpui::test]
fn a_partial_selection_across_wrapped_rows_fills_the_middle(cx: &mut TestAppContext) {
    // 一段足够长的文字，窄视口下必然折成多个视觉行
    let para: String = "折行选区测试用的长句子内容。".repeat(14);
    let (mut vis, handle) = editor_with(cx, &format!("{para}\n\n收尾。\n"));
    draw(&mut vis);

    // 从编辑器拿真的 WrappedLine 与它的折行数
    let line_info = handle
        .read_with(&vis, |e, _| {
            let row = e.rows.iter().find(|r| r.line == 0)?;
            let line = row.lines.first()?;
            Some((
                line.clone(),
                row.visual_lines(),
                row.box_.text_left,
                row.box_.text_right(),
                row.box_.line_height,
            ))
        })
        .unwrap();
    let (line, visual, text_left, text_right, lh) = match line_info {
        Some(v) => v,
        None => panic!("前置条件失败：第 0 行没有渲染出行"),
    };
    assert!(
        visual >= 3,
        "前置条件：这段文字必须折成至少 3 个视觉行（实际 {visual}），否则这条测试什么都没验"
    );

    // ⚠️ **字节偏移，不是字符数。** `position_for_index` 与
    // `plan.text_index` 全都收字节下标；汉字每字 3 字节，按字符算会让
    // 两端都挤在第一个视觉行里，于是这条测试什么都验不到
    // （早先正是这么写错的）。
    let n = para.len();
    let from_t = n / 8;
    let to_t = n - n / 8;

    // 逐个视觉行问「这个视觉行有没有被涂」
    let mut painted: Vec<Option<(f32, f32)>> = Vec::new();
    for vi in 0..visual {
        let span = crate::doc_view::span_for_visual_line_pub(
            &line,
            from_t,
            to_t,
            px(lh),
            vi,
            text_left,
            text_right,
        );
        painted.push(span.map(|(a, b)| (f32::from(a), f32::from(b))));
    }

    // 起点行与终点行：必须有内容
    assert!(
        painted[0].is_some(),
        "起点视觉行应当被涂（之前是对的，别弄坏了）"
    );
    assert!(
        painted[visual - 1].is_some(),
        "终点视觉行应当被涂（之前是对的，别弄坏了）"
    );

    // 中间的视觉行：**全部**要涂满整行。这正是用户报的那块白。
    let left = text_left;
    let right = text_right;
    for (vi, span) in painted.iter().enumerate().skip(1).take(visual - 2) {
        let Some((a, b)) = span else {
            panic!("第 {vi} 个视觉行是白的 —— 用户报的 bug 复现了");
        };
        assert!(
            (a - left).abs() < 0.5 && (b - right).abs() < 0.5,
            "第 {vi} 个视觉行应当整行涂满，实际 {a}..{b}"
        );
    }
}

/// 选区**完全落在同一个视觉行内**时，只画两端之间 —— 不能顺手出格。
///
/// 这是防止「中间行涂满」的修法反过来把单视觉行选区也涂成整行。
#[gpui::test]
fn a_selection_inside_one_visual_row_stays_inline(cx: &mut TestAppContext) {
    let para: String = "不折行的短句，第一章。".to_string();
    let (mut vis, handle) = editor_with(cx, &format!("{para}\n"));
    draw(&mut vis);

    let (line, visual, text_left, text_right, lh) = handle
        .read_with(&vis, |e, _| {
            let row = e.rows.iter().find(|r| r.line == 0).unwrap();
            let line = row.lines.first().unwrap();
            (
                line.clone(),
                row.visual_lines(),
                row.box_.text_left,
                row.box_.text_right(),
                row.box_.line_height,
            )
        })
        .unwrap();
    assert_eq!(visual, 1, "前置条件：这段不折行");

    let n = para.chars().count();
    // 第二行原话里的第二行 —— 实际是第三条：折行 1+8=9。含第2自然行。
    let from_t = 1;
    let to_t = n - 1;
    let span = crate::doc_view::span_for_visual_line_pub(
        &line, from_t, to_t, px(lh), 0, text_left, text_right,
    )
    .expect("单一视觉行内选区应当有区间");
    assert!(
        f32::from(span.0) > text_left,
        "起点应当在行首之后，实际 {}",
        f32::from(span.0)
    );
    assert!(
        f32::from(span.1) > f32::from(span.0),
        "终点应当在起点右边，实际 {}..{}",
        f32::from(span.0),
        f32::from(span.1)
    );
    assert!(
        f32::from(span.1) < text_right,
        "不应当涂到行尾（否则等于整行选中），实际 {}",
        f32::from(span.1)
    );
}
