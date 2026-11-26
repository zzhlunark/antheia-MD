//! 光标与输入法几何的无头回归（光标 / IME 审计）。
//!
//! 用户报过三类光标错位：表格里、中文输入法、切换文件之后。这里钉住
//! 审计时修掉的几处根因：
//! - 绘制与 IME 候选框读**同一份**光标几何（`doc_view::caret_geom`）：
//!   引用带空行借缩进、表格横向滚动裁剪都在那里算一次；
//! - 候选框每帧按本帧几何重推（`Editor::ime_rect`），滚动 / 缩放 / 打字
//!   后不落后一帧；光标不在本帧可见行里时钳到视口边；
//! - 组字：光标在组字串内部、上屏一次撤销、各种位置都能组字；
//! - ↑/↓ 记住目标列，穿过短行与高矮不一的表格格；
//! - 切标签后光标直接落位、明灭常亮。

use antheia_doc::{Document, Selection};
use gpui::{EntityInputHandler as _, TestAppContext, VisualTestContext, point, px};

use crate::doc_view::caret_geom;
use crate::editor::Editor;

fn editor_with(cx: &mut TestAppContext, src: &str) -> (VisualTestContext, gpui::WindowHandle<Editor>) {
    let handle = cx.add_window(|_window, cx| Editor::new(cx));
    handle
        .update(cx, |e, window, cx| {
            e.doc = Document::new(src, e.doc.params());
            e.external_stamp = None;
            e.pending_focus = false;
            e.sidebar = false;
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
        let _ = window.draw(cx);
    });
}

fn caret_to(vis: &mut VisualTestContext, handle: &gpui::WindowHandle<Editor>, at: usize) {
    handle
        .update(vis, |e, _w, _cx| e.doc.set_selection_raw(Selection::caret(at)))
        .unwrap();
    draw(vis);
}

fn find(vis: &mut VisualTestContext, handle: &gpui::WindowHandle<Editor>, needle: &str) -> usize {
    handle
        .read_with(vis, |e, _| e.doc.source().find(needle).unwrap())
        .unwrap()
}

fn head(vis: &mut VisualTestContext, handle: &gpui::WindowHandle<Editor>) -> usize {
    handle.read_with(vis, |e, _| e.doc.selection().head).unwrap()
}

fn key(vis: &mut VisualTestContext, k: &str) {
    vis.simulate_keystrokes(k);
    draw(vis);
}

/// 引用带内的空行：绘制借上下引用行的缩进，候选框必须同一个 x
/// （早先 IME 读的是空行自己的段落边距，候选窗落在引用框左边框外）。
#[gpui::test]
fn ime_rect_borrows_the_quote_band_indent_like_the_painted_caret(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "> 第一段引用\n\n> 第二段引用\n");
    let blank = find(&mut vis, &handle, "\n\n") + 1;
    caret_to(&mut vis, &handle, blank);
    handle
        .read_with(&vis, |e, _| {
            let quote = e.rows.iter().find(|r| !r.plan.text.is_empty()).unwrap();
            let own = e.rows.iter().rev().find(|r| blank >= r.box_.src_start && blank <= r.box_.src_end).unwrap();
            assert!(
                (own.box_.text_left - quote.box_.text_left).abs() > 1.0,
                "前置：空行自己的边距应与引用缩进不同"
            );
            let rect = e.caret_rect_at(blank).unwrap();
            assert_eq!(f32::from(rect.origin.x), quote.box_.text_left, "候选框应借引用缩进");
            assert_eq!(rect, caret_geom(&e.rows, blank).unwrap().rect, "与绘制同一份几何");
        })
        .unwrap();
}

/// 宽表横向滚动后，滚出左边的格子里的光标：候选框钳到表格可见边，
/// 不跑到页边距 / 侧栏上。
#[gpui::test]
fn ime_rect_is_clamped_into_a_horizontally_scrolled_table(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "| 甲 | 乙 | 丙 |\n| --- | --- | --- |\n| 子 | 丑 | 寅 |\n");
    handle
        .update(&mut vis, |e, _w, _cx| {
            let k = e.rows.iter().find_map(|r| r.table_key).unwrap();
            e.table_cols.insert(k, vec![900.0, 900.0, 900.0]);
            e.table_scroll_x.insert(k.id, 1200.0);
        })
        .unwrap();
    draw(&mut vis);
    let at = find(&mut vis, &handle, "子");
    caret_to(&mut vis, &handle, at);
    handle
        .read_with(&vis, |e, _| {
            let geom = caret_geom(&e.rows, at).unwrap();
            let clip = geom.clip.expect("表格行应带裁剪框");
            assert!(
                e.rows.iter().any(|row| row.table_scroll() > 0.0),
                "前置：表格应已横向滚动"
            );
            assert!(geom.rect.origin.x < clip.left(), "前置：光标应已滚出左边");
            let rect = e.caret_rect_at(at).unwrap();
            assert!(
                rect.origin.x >= clip.left() && rect.origin.x + rect.size.width <= clip.right(),
                "候选框应钳在表格可见范围内：{rect:?} clip={clip:?}"
            );
        })
        .unwrap();
}

/// 光标行滚出视口（不在本帧画的行里）：候选框贴视口上沿，而不是 `None`
/// （候选窗会跑到窗口左上角）；本帧推给输入法的就是这个矩形。
#[gpui::test]
fn ime_rect_sticks_to_the_viewport_edge_when_the_caret_is_offscreen(cx: &mut TestAppContext) {
    let src: String = (0..400).map(|i| format!("第 {i} 段。\n\n")).collect();
    let (mut vis, handle) = editor_with(cx, &src);
    caret_to(&mut vis, &handle, 0);
    handle
        .update(&mut vis, |e, _w, _cx| e.scroll.set_offset(point(px(0.0), px(-12000.0))))
        .unwrap();
    draw(&mut vis);
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            assert!(caret_geom(&e.rows, 0).is_none(), "前置：光标行应不在本帧");
            let rect = e.caret_rect_at(0).expect("光标在屏外也应给出矩形");
            assert_eq!(f32::from(rect.origin.y), e.content_top_y(), "应贴视口上沿");
            assert_eq!(e.ime_rect, Some(rect), "本帧推给输入法的应是钳过的矩形");
        })
        .unwrap();
}

/// 打字、缩放之后，同一帧里：画出的光标、动画目标、推给输入法的矩形
/// 三者一致（候选窗不落后一帧）。
#[gpui::test]
fn caret_and_ime_rect_realign_on_the_same_frame_after_typing_and_zoom(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "正文一行。\n\n第二段。\n");
    let at = find(&mut vis, &handle, "。");
    caret_to(&mut vis, &handle, at);
    let check = |vis: &mut VisualTestContext, what: &str| {
        handle
            .read_with(vis, |e, _| {
                let at = e.ime_anchor();
                let geom = caret_geom(&e.rows, at).unwrap();
                assert_eq!(e.ime_rect, Some(geom.rect), "{what}：候选框应是本帧几何");
                assert_eq!(e.caret_anim.tx, f32::from(geom.rect.origin.x), "{what}：光标 x");
                assert_eq!(e.caret_anim.ty, f32::from(geom.rect.origin.y), "{what}：光标 y");
            })
            .unwrap();
    };
    handle
        .update(&mut vis, |e, window, cx| e.replace_text_in_range(None, "加字", window, cx))
        .unwrap();
    draw(&mut vis);
    check(&mut vis, "打字后");
    handle.update(&mut vis, |e, _w, cx| e.zoom(4.0, cx)).unwrap();
    draw(&mut vis);
    check(&mut vis, "放大后");
    handle.update(&mut vis, |e, _w, cx| e.zoom_reset(cx)).unwrap();
    draw(&mut vis);
    check(&mut vis, "复位后");
}

/// 组字：光标在组字串内部、组字串不画成选区、上屏后字节偏移正确且
/// 一次撤销回到原文。覆盖行首、标题、空文档、表格格。
#[gpui::test]
fn composition_everywhere_commits_as_one_undo_step(cx: &mut TestAppContext) {
    let cases: [(&str, &str); 4] = [
        ("段落文字\n", ""),
        ("# 标题\n", "标题"),
        ("", ""),
        ("| 甲 | 乙 |\n| --- | --- |\n| 丙 | 丁 |\n", "丁"),
    ];
    for (src, needle) in cases {
        let (mut vis, handle) = editor_with(cx, src);
        let at = if needle.is_empty() { 0 } else { find(&mut vis, &handle, needle) };
        caret_to(&mut vis, &handle, at);
        handle
            .update(&mut vis, |e, window, cx| {
                e.replace_and_mark_text_in_range(None, "ni", Some(1..1), window, cx);
                let m = e.preedit_range().expect("组字中");
                assert_eq!(e.caret_offset(), m.start + 1, "{src:?}：光标应在组字串内部");
                e.replace_and_mark_text_in_range(None, "nihao", Some(5..5), window, cx);
            })
            .unwrap();
        draw(&mut vis);
        handle
            .update(&mut vis, |e, window, cx| {
                let m = e.preedit_range().expect("组字中");
                assert_eq!(e.caret_offset(), m.end, "{src:?}：光标应在组字串末尾");
                let unit = e.selected_text_range(false, window, cx).unwrap().range;
                assert!(e.bounds_for_range(unit, Default::default(), window, cx).is_some());
                e.replace_text_in_range(None, "你好😀", window, cx);
                assert!(e.preedit_range().is_none(), "上屏后不再组字");
            })
            .unwrap();
        draw(&mut vis);
        handle
            .update(&mut vis, |e, _w, cx| {
                let text = e.doc.text();
                let h = e.doc.selection().head;
                assert!(text.is_char_boundary(h), "{src:?}：光标不在字符边界");
                assert!(text[..h].ends_with("你好😀"), "{src:?}：光标应在上屏文字之后：{text:?} @ {h}");
                assert_eq!(text.matches("你好😀").count(), 1, "{src:?}：只上屏一次");
                assert!(!text.contains("ni"), "{src:?}：拼音不应残留");
                e.undo(cx);
                assert_eq!(e.doc.text(), src, "{src:?}：一次撤销应回到原文");
            })
            .unwrap();
    }
}

/// ↓ 穿过短行与空行，回到长行时仍在最初那一列（Typora 同款）。
#[gpui::test]
fn vertical_moves_keep_the_goal_column_across_short_lines(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "一二三四五六七八\n\n短\n\n一二三四五六七八\n");
    let start = find(&mut vis, &handle, "五");
    caret_to(&mut vis, &handle, start);
    for _ in 0..4 {
        key(&mut vis, "down");
    }
    let last = handle
        .read_with(&vis, |e, _| e.doc.source().rfind("一").unwrap())
        .unwrap();
    assert_eq!(head(&mut vis, &handle), last + (start - 0), "↓×4 应回到同一列");
    for _ in 0..4 {
        key(&mut vis, "up");
    }
    assert_eq!(head(&mut vis, &handle), start, "↑×4 应回到起点");
}

/// 目标列在最左时 ↓ 恰好落在折行点上（该偏移既是上一视觉行行尾、也是
/// 下一视觉行行首）。连按 ↓ 必须逐行往下走到下一段，不能在折行点上
/// 原地打转（记住目标列之后出现过的回归）。
#[gpui::test]
fn down_from_column_zero_walks_every_wrapped_line(cx: &mut TestAppContext) {
    let long = "段内文字。".repeat(120);
    let (mut vis, handle) = editor_with(cx, &format!("{long}\n\n尾段。\n"));
    caret_to(&mut vis, &handle, 0);
    let visuals = handle
        .read_with(&vis, |e, _| e.rows.iter().find(|r| r.box_.src_start == 0).unwrap().visual_lines())
        .unwrap();
    assert!(visuals >= 3, "前置：段落应折成多行，实际 {visuals} 行");
    let mut last = 0;
    for i in 1..visuals {
        key(&mut vis, "down");
        let h = head(&mut vis, &handle);
        assert!(h > last && h < long.len(), "第 {i} 次 ↓ 应走到下一视觉行：{last} → {h}");
        last = h;
    }
    key(&mut vis, "down");
    key(&mut vis, "down");
    let tail = find(&mut vis, &handle, "尾段");
    assert_eq!(head(&mut vis, &handle), tail, "走完折行段，经过段间空行，再按 ↓ 到下一段行首");
}

/// 表格里 ↑/↓：换行落在同一 x，不是一律格首；从上方进入表格同样保留
/// 列位置；穿过一格很短的格子再回来，列位置不丢。
#[gpui::test]
fn table_vertical_moves_keep_the_goal_column(cx: &mut TestAppContext) {
    let src = "一二三四五六七八九十\n\n| 甲甲甲甲甲甲甲甲 | 乙 |\n| --- | --- |\n| 丙 | 丁 |\n| 戊戊戊戊戊戊戊戊 | 己 |\n";
    let (mut vis, handle) = editor_with(cx, src);
    let start = find(&mut vis, &handle, "五");
    caret_to(&mut vis, &handle, start);
    key(&mut vis, "down");
    key(&mut vis, "down");
    let jia = find(&mut vis, &handle, "甲");
    let entered = head(&mut vis, &handle);
    assert!(
        entered > jia && entered < jia + "甲".len() * 8,
        "从上方进入表格应保留列位置（不落格首）：{entered} 甲格起点 {jia}"
    );
    key(&mut vis, "down");
    let bing = find(&mut vis, &handle, "丙");
    assert_eq!(head(&mut vis, &handle), bing + "丙".len(), "短格里落在格尾");
    key(&mut vis, "down");
    let wu = find(&mut vis, &handle, "戊");
    assert_eq!(head(&mut vis, &handle) - wu, entered - jia, "穿过短格后回到同一列");
    key(&mut vis, "up");
    key(&mut vis, "up");
    assert_eq!(head(&mut vis, &handle), entered, "↑ 回到表头同一列");
    // 光标画在格内：横向不出表格裁剪框
    handle
        .read_with(&vis, |e, _| {
            let g = caret_geom(&e.rows, entered).unwrap();
            let clip = g.clip.unwrap();
            assert!(g.rect.origin.x >= clip.left() && g.rect.origin.x <= clip.right());
        })
        .unwrap();
}

/// 切标签：明灭回到常亮、光标画在本文档的真实位置。
#[gpui::test]
fn switching_tabs_places_the_caret_solid_and_in_place(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "第一份文档。\n\n第二段。\n");
    let at = find(&mut vis, &handle, "第二段");
    caret_to(&mut vis, &handle, at);
    handle.update(&mut vis, |e, _w, cx| e.new_tab(cx)).unwrap();
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| {
            e.caret_anim.alpha = 0.1;
            e.caret_anim.idle_ms = 9000.0;
            e.switch_tab(0, cx);
            assert_eq!(e.caret_anim.alpha, 1.0, "切标签后光标应常亮");
            assert_eq!(e.caret_anim.idle_ms, 0.0);
        })
        .unwrap();
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            assert_eq!(e.doc.selection().head, at, "光标回到这个标签原来的位置");
            let g = caret_geom(&e.rows, at).expect("光标行应在本帧");
            assert_eq!(e.caret_anim.tx, f32::from(g.rect.origin.x));

        })
        .unwrap();
}

/// 撤销一次大改动之后，光标回到看得见的地方（滚动跟随读本帧几何）。
#[gpui::test]
fn undo_of_a_large_change_scrolls_the_caret_into_view(cx: &mut TestAppContext) {
    let src: String = (0..300).map(|i| format!("第 {i} 段。\n\n")).collect();
    let (mut vis, handle) = editor_with(cx, &src);
    let end = src.len();
    caret_to(&mut vis, &handle, end);
    handle
        .update(&mut vis, |e, window, cx| {
            e.doc.set_selection_raw(Selection { anchor: 0, head: end });
            e.replace_text_in_range(None, "x", window, cx);
        })
        .unwrap();
    draw(&mut vis);
    handle.update(&mut vis, |e, _w, cx| e.undo(cx)).unwrap();
    for _ in 0..3 {
        draw(&mut vis);
    }
    handle
        .read_with(&vis, |e, _| {
            assert_eq!(e.doc.text(), src);
            let h = e.doc.selection().head;
            let g = caret_geom(&e.rows, h).expect("撤销后光标行应在本帧");
            let top = e.content_top_y();
            let y = f32::from(g.rect.origin.y);
            assert!(
                y >= top - 0.5 && y + f32::from(g.rect.size.height) <= top + e.viewport_height + 0.5,
                "撤销后光标应在视口内：y={y} top={top} vh={}",
                e.viewport_height
            );
        })
        .unwrap();
}

fn point_at(vis: &mut VisualTestContext, handle: &gpui::WindowHandle<Editor>, at: usize) -> gpui::Point<gpui::Pixels> {
    handle
        .read_with(vis, |e, _| {
            let r = caret_geom(&e.rows, at).unwrap().rect;
            point(r.origin.x + px(1.0), r.origin.y + r.size.height / 2.0)
        })
        .unwrap()
}

fn click(vis: &mut VisualTestContext, handle: &gpui::WindowHandle<Editor>, at: usize, shift: bool, clicks: usize) {
    let p = point_at(vis, handle, at);
    handle
        .update(vis, |e, _w, cx| e.handle_click(p, shift, clicks, cx))
        .unwrap();
    draw(vis);
}

fn selected(vis: &mut VisualTestContext, handle: &gpui::WindowHandle<Editor>) -> String {
    handle
        .read_with(vis, |e, _| e.doc.slice(e.doc.selection().range()))
        .unwrap()
}

/// 点击：单击落在字符之间；双击选词（英文按词，汉字连成一串到标点为止，
/// 而不是只选一个字）；三击选整段；Shift+点击从原锚点扩选。
/// 测试窗口不数多击，直接喂 `handle_click` 的次数（真机由系统数）。
#[gpui::test]
fn click_double_triple_and_shift_click_select_char_word_paragraph(cx: &mut TestAppContext) {
    let first = "Hello world，我们今天去公园散步。";
    let (mut vis, handle) = editor_with(cx, &format!("{first}\n\n第二段 second para。\n"));

    let at = find(&mut vis, &handle, "今天");
    click(&mut vis, &handle, at, false, 1);
    let sel = handle.read_with(&vis, |e, _| e.doc.selection()).unwrap();
    assert_eq!((sel.anchor, sel.head), (at, at), "单击应落在点到的字符之间");

    let at = find(&mut vis, &handle, "园");
    click(&mut vis, &handle, at, false, 2);
    assert_eq!(selected(&mut vis, &handle), "我们今天去公园散步", "双击汉字应选中到标点为止的一串");

    let at = find(&mut vis, &handle, "orld");
    click(&mut vis, &handle, at, false, 2);
    assert_eq!(selected(&mut vis, &handle), "world", "双击英文应选中一个词");

    click(&mut vis, &handle, at, false, 3);
    assert_eq!(selected(&mut vis, &handle), first, "三击应选中整段");

    let from = find(&mut vis, &handle, "我们");
    click(&mut vis, &handle, from, false, 1);
    let to = find(&mut vis, &handle, "second");
    click(&mut vis, &handle, to, true, 1);
    let sel = handle.read_with(&vis, |e, _| e.doc.selection()).unwrap();
    assert_eq!((sel.anchor, sel.head), (from, to), "Shift+点击应从原锚点扩到点击处");
    assert_eq!(selected(&mut vis, &handle), "我们今天去公园散步。\n\n第二段 ");
}

/// 智能标点往回看 3 字节：前面是汉字 / emoji 时那 3 字节会切进字符中间。
/// 早先直接拿这个偏移切源码，中文后面打 `---` / `...` 永远不变成
/// 破折号 / 省略号（大文档走 rope 切片则直接 panic）。
#[gpui::test]
fn smart_punct_after_cjk_and_emoji(cx: &mut TestAppContext) {
    for (src, typed, want) in [("中文--", "-", "中文—"), ("中文..", ".", "中文…"), ("😀--", "-", "😀—")] {
        let (mut vis, handle) = editor_with(cx, src);
        caret_to(&mut vis, &handle, src.len());
        handle
            .update(&mut vis, |e, window, cx| {
                e.settings.smart_punct = true;
                e.replace_text_in_range(None, typed, window, cx);
                assert_eq!(e.doc.text(), want, "{src:?} + {typed:?}");
            })
            .unwrap();
    }
}
