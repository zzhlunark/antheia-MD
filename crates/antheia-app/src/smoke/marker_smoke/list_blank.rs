//! 列表短横的显隐、块后空行的光标落点与回车。

use super::*;

/// **用户报的 bug**：光标在 `- ` 最前面时，`-` 不显示，只看到一个圆点。
///
/// 用户的复现步骤：`- 列表项一` → 光标点到 `-` 前面。
///
/// 根因：`lead_marker` 已经把 `- ` 当文字推进了 `text`，而
/// `indents.push(Bullet)` 又另外画了一个 `•` —— **两者同时存在**。
/// 文字比 `text_left` 更靠左被裁掉，屏幕上只剩圆点，看起来就是
/// 「`-` 消失了、变成一个点」。
///
/// 这条走真实 `handle_click`（点 `-` 左边），不是程序化设 caret ——
/// 用户是点出来的，命中测试那条路必须一起验。
#[gpui::test]
fn clicking_left_of_a_list_dash_shows_the_dash(cx: &mut TestAppContext) {
    let src = "- 列表项一\n";
    let (mut vis, handle) = editor_with(cx, src);

    let (left_x, y) = handle
        .update(&mut vis, |e, _w, _cx| {
            let row = e.rows.iter().find(|r| r.line == 0).expect("找不到列表行");
            (row.box_.text_left, row.box_.y_top + row.box_.line_height * 0.5)
        })
        .unwrap();

    // 点在 `-` 的左边（含负偏移，和用户「点最前面」一致）
    for dx in [0.0f32, -8.0, -24.0] {
        let x = left_x + dx;
        handle
            .update(&mut vis, |e, _w, cx| {
                e.handle_click(gpui::point(gpui::px(x), gpui::px(y)), false, 1, cx);
            })
            .unwrap();
        draw(&mut vis);
        handle
            .update(&mut vis, |e, _w, _cx| {
                let l = &e.doc.layout().lines[0];
                assert_eq!(
                    l.text, "- 列表项一",
                    "点击 x={x}（左移 {dx}）后应显示源码 `- `，实际 {:?}",
                    l.text
                );
                assert!(
                    l.indents.is_empty(),
                    "露了源码就不该再画圆点（会重叠盖住 `-`），实际 {:?}",
                    l.indents
                );
            })
            .unwrap();
    }
}

/// 光标在行首打一个字符后，行**正常渲染**，不残留装饰。
///
/// 用户描述了后续现象：打一个 `1` 得到 `1- 列表项一`，然后「不渲染了」。
/// 那个结果本身符合 Markdown 规范（确实不再是列表了）—— 这条钉住的是
/// 「渲染要正确跟随源码」，既不能留旧的圆点，也不能什么都画不出来。
#[gpui::test]
fn typing_before_the_dash_renders_as_plain_text(cx: &mut TestAppContext) {
    let src = "- 列表项一\n";
    let (mut vis, handle) = editor_with(cx, src);

    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(Selection::caret(0));
        })
        .unwrap();
    draw(&mut vis);

    handle
        .update(&mut vis, |e, _w, cx| {
            e.insert_text("1", cx);
        })
        .unwrap();
    draw(&mut vis);

    handle
        .update(&mut vis, |e, _w, _cx| {
            assert_eq!(e.doc.source(), "1- 列表项一\n", "插入位置应在行首");
            let l = &e.doc.layout().lines[0];
            // 不再是合法列表标记 → 按普通文字渲染，且**不该**留圆点
            assert_eq!(l.text, "1- 列表项一", "整行该按普通文字渲染");
            assert!(
                l.indents.is_empty(),
                "不再是列表了就不该画圆点，实际 {:?}",
                l.indents
            );
        })
        .unwrap();
}

/// **用户第二次报的**：多行文档里，光标**移到**第二段的 `- 列表项二` 行首，
/// `-` 必须显示出来。
///
/// 单行文档测不出这个问题：那里第一行默认就激活。它只在「光标从别的行
/// 移过来」、且光标落在块边界上时才现形。
///
/// 根因有两个，缺一不可：
/// 1. 装饰与源码文字重叠（`•` 又把 `- ` 挤掉）—— 已改成二选一
/// 2. 光标行被**按块**判据压成 `Hidden`：`Doc::block_at` 有意把落在块
///    边界上的光标归给前一块（敲完 Enter 要「还属于刚写完的那块」），
///    于是 `active_block` 是前面的空行块 —— 已改成光标行无条件露标记
///
/// 这条走真实的「连续移动光标」（`rebuild_markers`），不是设一次光标。
#[gpui::test]
fn moving_the_caret_onto_a_later_list_item_shows_its_dash(cx: &mut TestAppContext) {
    let src = "- 列表项一\n\n正文若干。\n\n- 列表项二\n";
    let (mut vis, handle) = editor_with(cx, src);
    let list_at = src.rfind("- ").unwrap();

    // 用户是「从别处过来」：先在末尾、再正文、再落到第二段列表项
    for at in [src.len() - 1, src.find("正文").unwrap(), list_at] {
        handle
            .update(&mut vis, |e, _w, cx| {
                e.doc.set_selection_raw(Selection::caret(at));
                e.doc.rebuild_markers();
                cx.notify();
            })
            .unwrap();
        draw(&mut vis);

        handle
            .update(&mut vis, |e, _w, _cx| {
                let list_line = e
                    .doc
                    .layout()
                    .lines
                    .iter()
                    .find(|l| l.text.contains("列表项二"))
                    .expect("找不到列表项二")
                    .text
                    .clone();
                if at >= list_at {
                    assert_eq!(
                        list_line, "- 列表项二",
                        "at={at} 光标在列表项二行首，应露 `-`，实际 {list_line:?}"
                    );
                } else {
                    assert_eq!(
                        list_line, "列表项二",
                        "at={at} 光标不在这行，该是渲染态"
                    );
                }
            })
            .unwrap();
    }
}

#[gpui::test]
fn clicking_blank_lines_after_blocks_places_the_caret_on_the_blank(cx: &mut TestAppContext) {
    for (src, marker) in [
        ("$$\nx\n$$\n\n正文\n", "$$"),
        ("$$\nx\n$$\n", "$$"),
        ("| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n\n正文\n", "|"),
        ("| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n", "|"),
        ("> 引用\n\n正文\n", ">"),
        ("> 引用\n", ">"),
    ] {
        let blank = src.find("\n\n正文").map_or(src.len(), |i| i + 1);
        let (mut vis, handle) = editor_with(cx, src);
        let (x, y) = handle
            .read_with(&vis, |e, _| {
                let row = e.rows.iter().find(|row| row.box_.src_start == blank).unwrap();
                (row.box_.text_left + 1.0, row.box_.y_top + row.box_.height / 2.0)
            })
            .unwrap();
        handle
            .update(&mut vis, |e, _w, cx| {
                e.handle_click(gpui::point(gpui::px(x), gpui::px(y)), false, 1, cx);
            })
            .unwrap();
        draw(&mut vis);
        handle
            .read_with(&vis, |e, _| {
                assert_eq!(e.doc.selection().head, blank, "{src:?}");
                let lines = &e.doc.layout().lines;
                let split = lines.iter().position(|line| line.src.start == blank).unwrap();
                assert!(lines[split].text.is_empty());
                assert!(lines[..split].iter().all(|line| !line.text.contains(marker)));
                assert!(
                    e.rows
                        .iter()
                        .filter(|row| row.box_.src_start < blank)
                        .all(|row| !row.plan.text.contains(marker)),
                    "绘制行仍残留源码：{src:?}"
                );
                let row = e.rows.iter().find(|row| row.box_.src_start == blank).unwrap();
                let expected = row.caret_pos(blank, gpui::px(row.box_.line_height)).unwrap();
                assert!((e.caret_anim.tx - f32::from(expected.x)).abs() < 0.01);
                assert!((e.caret_anim.ty - f32::from(expected.y)).abs() < 0.01);
            })
            .unwrap();
    }
}

#[gpui::test]
fn moving_to_another_line_hides_the_previous_marker(cx: &mut TestAppContext) {
    let src = "# 标题\n\n正文。\n";
    let (mut vis, handle) = editor_with(cx, src);
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(Selection::caret(0));
        })
        .unwrap();
    draw(&mut vis);

    // 光标移到正文行。
    // ⚠️ 偏移要**真的**落在正文行上：`"# 标题\n"` 占 0..7，
    // 第 8 个字节是空行。写死一个「看起来差不多」的数字会让这条
    // 测试假绿（第一版就写成了 8，实际还在标题行上）。
    let body = src.find("正文").unwrap() + 1;
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(Selection::caret(body));
        })
        .unwrap();
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, _cx| {
            let t = line_texts(e);
            assert_eq!(t[0], "标题", "光标离开后应收回 `# `，实际 {:?}", t[0]);
            assert!(t[2].contains("正文"), "正文行内容：{:?}", t[2]);
        })
        .unwrap();
}

/// **用户报的**：第一行是公式块 / 行内公式 / 引用时，回车到下一行，
/// 首块会重新露出源码；光标还可能跑到背景框外面。
///
/// 根因是渲染激活块沿用了 `block_at` 的「块尾归前一块」语义：新空行
/// 的起点正好是首块的 end，于是首块继续被当成激活块。这里走真实
/// 按键路径（`simulate_keystrokes`），因为症状都在绘制层。
#[gpui::test]
fn enter_after_the_first_block_keeps_the_caret_on_the_blank(cx: &mut TestAppContext) {
    // (源, 首块末尾偏移, 回车次数, 不应再出现的源码标记)
    for (src, start, presses, marker) in [
        ("$$\nx\n$$\n", 8, 1, "$"),
        ("$x$\n", 3, 1, "$"),
        ("> 引用\n", 8, 2, ">"),
    ] {
        let (mut vis, handle) = editor_with(cx, src);
        handle
            .update(&mut vis, |e, _w, _cx| {
                e.doc.set_selection_raw(Selection::caret(start));
            })
            .unwrap();
        draw(&mut vis);
        for _ in 0..presses {
            vis.simulate_keystrokes("enter");
        }
        draw(&mut vis);

        handle
            .read_with(&vis, |e, _| {
                let blank = e.doc.caret_line().expect("光标应可编辑").start;
                let lines = &e.doc.layout().lines;
                let split = lines
                    .iter()
                    .position(|line| line.src.start == blank)
                    .unwrap_or_else(|| panic!("{src:?} 找不到回车后的空行"));
                assert!(
                    lines[split].text.is_empty(),
                    "{src:?} 回车后光标行应为空：{:?}",
                    lines[split]
                );
                assert!(
                    lines[..split].iter().all(|line| !line.text.contains(marker)),
                    "{src:?} 回车后首块仍在露源码：{:?}",
                    lines.iter().map(|line| &line.text).collect::<Vec<_>>()
                );
                let row = e
                    .rows
                    .iter()
                    .find(|row| row.box_.src_start == blank)
                    .unwrap_or_else(|| panic!("{src:?} 找不到空行绘制行"));
                assert!(
                    row.plan.decorations.is_empty(),
                    "{src:?} 空行不该继承背景装饰：{:?}",
                    row.plan.decorations
                );
                // 「光标超出背景框」的回归：光标必须落在空行自己的格子里
                let expected = row.caret_pos(blank, gpui::px(row.box_.line_height)).unwrap();
                assert!(
                    (e.caret_anim.tx - f32::from(expected.x)).abs() < 0.01
                        && (e.caret_anim.ty - f32::from(expected.y)).abs() < 0.01,
                    "{src:?} 光标几何错位：caret=({}, {}) expected=({}, {})",
                    e.caret_anim.tx,
                    e.caret_anim.ty,
                    f32::from(expected.x),
                    f32::from(expected.y)
                );
            })
            .unwrap();
    }
}
