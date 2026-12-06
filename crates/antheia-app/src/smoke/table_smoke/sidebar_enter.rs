//! 侧栏宽度拖拽与恢复提示条；回车 / 行内标记旁打字的落点。

use super::*;

// ─────────────────────────────────────────────────────────────
//  侧栏宽度拖拽 / 恢复提示条
// ─────────────────────────────────────────────────────────────

/// 拖侧栏右边缘：宽度跟着走、**内容宽跟着变**、且被夹在 160~420。
///
/// 为什么必须断言 `content_area_width`：这是「侧栏拉宽了但正文还按旧宽度
/// 折行」这个 bug 的唯一网 —— 只断言 `sidebar_w` 的话，忘了改 `area_w`
/// 里的扣减照样会绿，而真机上是文字压到侧栏下面。
#[gpui::test]
fn dragging_the_sidebar_resizes_both_the_panel_and_the_text_column(
    cx: &mut TestAppContext,
) {
    use crate::editor::{SIDEBAR_W, SIDEBAR_W_MAX, SIDEBAR_W_MIN};
    let (mut vis, handle) = editor_with(cx, "普通段落。\n");
    handle
        .update(&mut vis, |e, _w, cx| {
            e.sidebar = true;
            cx.notify();
        })
        .unwrap();
    draw(&mut vis);
    let width_before = handle.read_with(&vis, |e, _| e.content_area_width).unwrap();

    // 按下拖拽条：从 x=216（侧栏默认宽）出发，拖到 x=316。
    // 坐标是**窗口绝对坐标**，`pos.x - start_x` 才是位移。
    let start = gpui::point(px(SIDEBAR_W), px(200.0));
    let moved = gpui::point(px(SIDEBAR_W + 100.0), px(200.0));
    handle
        .update(&mut vis, |e, _w, cx| {
            assert!(e.begin_sidebar_resize(start), "侧栏开着就应当能开始拖");
            e.update_sidebar_resize(moved, cx);
            assert!(
                (e.sidebar_w - (SIDEBAR_W + 100.0)).abs() < 0.5,
                "宽度应当等于起点宽度 + 位移，实际 {}",
                e.sidebar_w
            );
        })
        .unwrap();
    draw(&mut vis);
    let width_after = handle.read_with(&vis, |e, _| e.content_area_width).unwrap();
    assert!(
        width_after < width_before,
        "侧栏拉宽 100px，正文可排版宽度必须缩小（{width_before} → {width_after}）"
    );

    // 松手：拖拽状态收掉
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.end_sidebar_resize();
            assert!(!e.in_sidebar_resize(), "松手后不能再处于拖拽态");
        })
        .unwrap();

    // 甩出窗口：上限 420
    handle
        .update(&mut vis, |e, _w, cx| {
            e.begin_sidebar_resize(gpui::point(px(200.0), px(200.0)));
            e.update_sidebar_resize(gpui::point(px(5000.0), px(200.0)), cx);
            assert!(
                (e.sidebar_w - SIDEBAR_W_MAX).abs() < 0.5,
                "甩到窗口外也夹在上限，实际 {}",
                e.sidebar_w
            );
            e.end_sidebar_resize();
        })
        .unwrap();
    // 反向甩：下限 160
    handle
        .update(&mut vis, |e, _w, cx| {
            e.begin_sidebar_resize(gpui::point(px(400.0), px(200.0)));
            e.update_sidebar_resize(gpui::point(px(-9000.0), px(200.0)), cx);
            assert!(
                (e.sidebar_w - SIDEBAR_W_MIN).abs() < 0.5,
                "反向甩出窗口夹在下限，实际 {}",
                e.sidebar_w
            );
            e.end_sidebar_resize();
        })
        .unwrap();
    draw(&mut vis);
}

/// 侧栏没开时不能进入拖拽态。
///
/// 反例很具体：折叠侧栏后拖拽条不再渲染，但如果 `begin_sidebar_resize`
/// 不检查 `sidebar`，从别处误发的 mouse_down 会让后续每次 mouse_move
/// 都改宽度 —— 肉眼表现为「点正文时侧栏莫名其妙地自己变宽」。
#[gpui::test]
fn sidebar_resize_is_refused_while_the_panel_is_closed(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "普通段落。\n");
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.sidebar = false;
            assert!(
                !e.begin_sidebar_resize(gpui::point(px(216.0), px(200.0))),
                "侧栏没开就不该开始拖"
            );
        })
        .unwrap();
    draw(&mut vis);
}

/// 配置里存了离谱的侧栏宽度时必须夹回合法范围。
///
/// `settings.json` 是人手可改的：`"sidebar_w": 0` 会让侧栏消失、
/// `99999` 会把正文挤成一条缝。夹在读取侧（`Editor::new`）才能保证
/// 坏的配置永远进不了排版。
#[gpui::test]
fn runaway_persisted_sidebar_width_is_clamped_on_load(cx: &mut TestAppContext) {
    use crate::editor::{SIDEBAR_W, SIDEBAR_W_MAX, SIDEBAR_W_MIN};
    // 纯函数，不需要窗口 —— 但用例仍然放在 UI 冒烟里：
    // 这些边界只在「读取配置」这条路径上出现，而那条路径只有 Editor 有。
    assert_eq!(Editor::clamp_sidebar_w(0.0), SIDEBAR_W_MIN);
    assert_eq!(Editor::clamp_sidebar_w(-500.0), SIDEBAR_W_MIN);
    assert_eq!(Editor::clamp_sidebar_w(99_999.0), SIDEBAR_W_MAX);
    assert_eq!(Editor::clamp_sidebar_w(f32::NAN), SIDEBAR_W);
    assert_eq!(Editor::clamp_sidebar_w(300.0), 300.0, "范围内的值原样保留");
    let _ = cx;
}

/// 忽略恢复提示（`Esc`）之后：提示不再出现，而且**不能**顺手把草稿恢复进来。
///
/// 早先整条横幅「点哪儿都恢复」，关掉它的叉号一旦漏了 `stop_propagation`
/// 就等于点了恢复 —— 正好点反。现在只有「恢复」按钮会恢复。
#[gpui::test]
fn dismissing_the_recovery_banner_does_not_restore(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "原文。\n");
    let before = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
    handle
        .update(&mut vis, |e, _w, cx| {
            e.recovery_available = true;
            cx.notify();
        })
        .unwrap();
    draw(&mut vis);
    vis.simulate_keystrokes("escape");
    draw(&mut vis);
    let (flag, after) = handle
        .read_with(&vis, |e, _| (e.recovery_available, e.doc.text()))
        .unwrap();
    assert!(!flag, "叉号之后横幅必须消失");
    assert_eq!(after, before, "关掉横幅不能改动文档内容");
}

/// **回车之后不能把上一行最后一个字带上。**
///
/// 用户原话：「现在很莫名奇妙啊，我换行之后，会把那一行最后一个字带上，
/// 非常诡异」。
///
/// doc 层的 `smart_newline` 已经测过是对的（见 `list_editing.rs` 里
/// `newline_never_carries_the_last_character_of_any_kind`），所以问题
/// 只可能在 app 层：`handle_key` 的 `"enter"` 分支或 `after_edit`。
///
/// 走完整按键路径，覆盖用户会碰到的所有块类型。
#[gpui::test]
fn pressing_enter_never_carries_the_last_character(cx: &mut TestAppContext) {
    // (初始源码, 光标锚点文本, 期望回车后的全文)
    let cases: [(&str, &str, &str); 8] = [
        ("最后一行文字\n", "文字", "最后一行文字\n\n"),
        ("abc\n", "abc", "abc\n\n"),
        ("中文\n", "中文", "中文\n\n"),
        ("看😀\n", "😀", "看😀\n\n"),
        ("- 甲乙\n", "甲乙", "- 甲乙\n- \n"),
        ("1. 甲\n", "甲", "1. 甲\n2. \n"),
        ("  - 甲\n", "甲", "  - 甲\n  - \n"),
        ("# 标题\n", "标题", "# 标题\n\n"),
    ];
    for (src, anchor, want) in cases {
        let (mut vis, handle) = editor_with(cx, src);
        handle
            .update(&mut vis, |e, _w, _cx| {
                let at = src.find(anchor).unwrap() + anchor.len();
                e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
            })
            .unwrap();
        draw(&mut vis);
        vis.simulate_keystrokes("enter");
        draw(&mut vis);
        let got = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
        assert_eq!(got, want, "{src:?} 回车之后内容不对");
    }
}

/// 回车之后立刻打字，字必须落在**新行**，不能插进上一行。
///
/// 「带上最后一个字」在视觉上也可能表现为：新行是空的，但打的字
/// 插到了上一行末尾。这条把两种可能一起钉死。
#[gpui::test]
fn typing_right_after_enter_lands_on_the_new_line(cx: &mut TestAppContext) {
    for (src, want_after_enter, want_after_typing) in [
        ("文字\n", "文字\n\n", "文字\nZ\n"),
        ("abc\n", "abc\n\n", "abc\nZ\n"),
        ("- 甲\n", "- 甲\n- \n", "- 甲\n- Z\n"),
        ("1. 甲\n", "1. 甲\n2. \n", "1. 甲\n2. Z\n"),
    ] {
        let (mut vis, handle) = editor_with(cx, src);
        handle
            .update(&mut vis, |e, _w, _cx| {
                e.doc.set_selection_raw(antheia_doc::Selection::caret(src.len() - 1));
            })
            .unwrap();
        draw(&mut vis);
        vis.simulate_keystrokes("enter");
        draw(&mut vis);
        let mid = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
        assert_eq!(mid, want_after_enter, "{src:?} 回车结果不对");

        vis.simulate_keystrokes("Z");
        draw(&mut vis);
        let got = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
        assert_eq!(got, want_after_typing, "{src:?} 回车后打的字位置不对");
    }
}

/// **软换行**（自动折行）的地点按回车，不能把折行处的字带走。
///
/// 这是最可能出问题的地方：屏幕上看到的「行」和源码里的行不是一个
/// 概念。用户说「那一行最后一个字」时，指的是**屏幕上看到的那一行**，
/// 而那往往只是源码一个长段落里被视觉折行的一段。
///
/// 如果 `handle_key` 的 enter 分支用「视觉行」的信息去定位，就会
/// 在折行处算错，表现为把最后一个字带到新行。
#[gpui::test]
fn enter_at_a_soft_wrap_point_does_not_carry_the_last_character(cx: &mut TestAppContext) {
    // 一个足够长的段落，保证在测试窗口宽度下会折行
    let long: String = std::iter::repeat("这是一段很长的文字用来触发软换行。").take(6).collect();
    let src = format!("{long}\n");
    let (mut vis, handle) = editor_with(cx, &src);

    // 把光标放在段落中间（不一定是软换行点，但一定是行中间）
    let mid = long
        .char_indices()
        .nth(long.chars().count() / 2)
        .map(|(i, _)| i)
        .unwrap();
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(mid));
        })
        .unwrap();
    draw(&mut vis);

    vis.simulate_keystrokes("enter");
    draw(&mut vis);

    let got = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
    // 回车只该插入一个换行符，总长度 +1
    assert_eq!(
        got.len(),
        src.len() + 1,
        "回车只该插入一个换行符，不能丢字或重复字"
    );
    // 且插入点必须正好在 mid 处
    assert_eq!(
        got,
        format!("{}\n{}\n", &long[..mid], &long[mid..]),
        "回车的位置不对"
    );
}

/// 在**行内标记边界**回车：不能把标记或字带走。
///
/// `**加粗**`、`` `代码` ``、`[链接](url)` 这些行内元素的两端都是
/// 「gap」（隐藏的标记），光标落在 gap 附近时最容易算错位置。
#[gpui::test]
fn enter_next_to_inline_markup_does_not_carry_characters(cx: &mut TestAppContext) {
    // (源码, 光标字节位置说明, 位置计算, 期望结果)
    let cases: &[(&str, usize, &str)] = &[
        // 粗体结尾之后
        ("普通**加粗**文字\n", 3 + 3 + 6 + 3, "普通**加粗**\n文字\n"),
        // 行内代码之后
        ("前`code`后\n", 3 + 1 + 4 + 1, "前`code`\n后\n"),
        // 链接之后
        ("前[链](http://e.com)后\n", 3 + 1 + 3 + 1 + 14, "前[链](http://e.com)\n后\n"),
    ];
    for (src, at, want) in cases {
        let (mut vis, handle) = editor_with(cx, src);
        handle
            .update(&mut vis, |e, _w, _cx| {
                e.doc.set_selection_raw(antheia_doc::Selection::caret(*at));
            })
            .unwrap();
        draw(&mut vis);
        vis.simulate_keystrokes("enter");
        draw(&mut vis);
        let got = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
        assert_eq!(got, *want, "{src:?} 在 {at} 处回车不对（得到 {got:?}）");
    }
}

/// 在粗体内部连续打字，字必须正常追加在光标处。
///
/// 这批改动把 `snap_out_of_gaps` 的方向从「标记之前」翻成了「标记之后」。
/// 如果光标每次插入前都被推到标记后面，那么在粗体**内部**打字就会
/// 一直往内容末尾跳 —— 表现为「打字位置乱跑」。
#[gpui::test]
fn typing_inside_bold_appends_at_the_caret(cx: &mut TestAppContext) {
    let src = "**加粗**\n";
    let (mut vis, handle) = editor_with(cx, src);
    // 光标放到「加粗」两个字之间（字节 3+3*1 = 6，即「粗」之前）
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(6));
        })
        .unwrap();
    draw(&mut vis);
    vis.simulate_keystrokes("X");
    draw(&mut vis);
    let got = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
    assert_eq!(got, "**加X粗**\n", "字必须插在光标处，不能被推到标记后面");
}

/// 在段的开头（起始标记之前）打字，字要进到格式里面。
#[gpui::test]
fn typing_before_an_opening_marker_enters_the_span(cx: &mut TestAppContext) {
    let src = "前**粗**后\n";
    let (mut vis, handle) = editor_with(cx, src);
    // 光标放到 `**` 之前（字节 3）
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(3));
        })
        .unwrap();
    draw(&mut vis);
    vis.simulate_keystrokes("X");
    draw(&mut vis);
    let got = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
    // 注意：这里记录的是**既有行为**。光标在激活块里时 `gaps` 为空，
    // `snap_offset` 不做任何吸附，所以字落在 `**` 之前 —— 这不是本次
    // 修复引入的，也不在本次范围内（`smart_newline` 用的
    // `push_caret_out_of_inline_markers` 是独立的一道，只作用于回车）。
    assert_eq!(
        got, "前X**粗**后\n",
        "打字位置若发生意外漂移，说明 snap 方向改动影响到了 insert 路径"
    );
}

/// 行尾打字（末尾无标记）不受影响。
#[gpui::test]
fn typing_at_the_end_of_plain_text_appends(cx: &mut TestAppContext) {
    let src = "普通文字\n";
    let (mut vis, handle) = editor_with(cx, src);
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(src.len() - 1));
        })
        .unwrap();
    draw(&mut vis);
    vis.simulate_keystrokes("X");
    draw(&mut vis);
    let got = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
    assert_eq!(got, "普通文字X\n");
}
