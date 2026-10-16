//! 源标记可见性的 **UI 层**冒烟测试。
//!
//! 为什么单独放一个文件：`antheia-doc` 的测试只能证明「排版算出来的
//! text 里有 `#`」，证明不了「屏幕上真的画出来了」。而这一轮修的问题
//! 恰恰出在 app 层 —— 光标在 `#` 左边时标记不显示。
//!
//! 这里把真实 `Editor` 装进 gpui 的假窗口，走真实的选区分支路径，
//! 每一步之后完整渲染一帧。

use antheia_doc::{Document, Selection};
use gpui::{TestAppContext, VisualTestContext};

use crate::editor::Editor;

fn editor_with(cx: &mut TestAppContext, src: &str) -> (VisualTestContext, gpui::WindowHandle<Editor>) {
    let handle = cx.add_window(|_window, cx| Editor::new(cx));
    handle
        .update(cx, |e, window, cx| {
            e.doc = Document::new(src, e.doc.params());
            e.external_stamp = None;
            e.pending_focus = false;
            e.focus.focus(window);
            cx.notify();
        })
        .unwrap();
    let mut vis = VisualTestContext::from_window(handle.into(), cx);
    draw(&mut vis);
    (vis, handle)
}

fn draw(vis: &mut VisualTestContext) {
    vis.update(|window, cx| {
        window.draw(cx).clear();
    });
}

/// 取当前排版里每一行的显示文字。
fn line_texts(e: &Editor) -> Vec<String> {
    e.doc.layout().lines.iter().map(|l| l.text.clone()).collect()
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
