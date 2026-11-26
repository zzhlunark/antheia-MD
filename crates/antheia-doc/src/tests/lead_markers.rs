//! 行首标记（列表符 / 标题号）在光标行露源码、其余行渲染装饰。

use super::*;

// ── 行首标记：光标在行的最前面时，要露出**源码**，不能再画装饰 ──
//
// 用户报的原话：「如果说 `- 列表项一` 这样的话，我的光标在 `-` 前面，
// 这个时候会变成一个点 + 列表项一这几个字，然后 `-` 就消失了」，
// 以及「如果行的内容是 `- 列表项二`，光标如果在 `-` 前面，`-` 根本
// 不会显示」。
//
// 修的是两处，缺一不可：
//
// 1. **装饰与源码文字重叠**：`lead_marker` 已把 `- ` 推进 `text`，
//    `indents.push(Bullet)` 又另外画一个 `•`。已改成露源码就不画装饰。
// 2. **光标行被按块判据压成 `Hidden`**：`Doc::block_at` 有意把落在
//    块边界上的光标归给**前一个**块（敲完 Enter 要「还属于刚写完的
//    那块」，见 markdown crate 的 `block_at_boundary_prefers_the_
//    block_just_left`）。渲染层的 `active_block` 已改成按光标物理行
//    起点严格归属（`block_covering`），不再复用编辑边界判据。
//
// 第 2 条是「单行文档测不出来、多行文档才现形」的那类：下面
// `every_lead_marker...` 用单行源，路径二是专门补的。

/// 多行文档里光标**移到**列表项行首时：编辑边界仍归前一块，
/// 但渲染用的 `active_block` 必须归列表项自己。
///
/// 这两件事此前共用一个判据，于是光标停在列表项行首时
/// `active_block` 是前面的空行块，`- ` 这一行算成 `Hidden`。
#[test]
fn caret_on_a_list_line_start_renders_the_list_block() {
    let src = "- 列表项一\n\n正文若干。\n\n- 列表项二\n";
    let at = src.rfind("- ").unwrap();
    let mut d = doc(src);
    d.set_selection_raw(Selection::caret(at));
    d.rebuild_markers();

    // `at` 正好等于前面那个空行块的 end
    assert_eq!(at, 33);
    let blank = d.doc.blocks.iter().position(|b| b.is_blank()).unwrap();
    assert_eq!(
        d.doc.block_at(at),
        Some(blank),
        "block_at 在边界上归前一块（刻意的编辑取舍）"
    );
    let list = d
        .doc
        .blocks
        .iter()
        .position(|b| b.src.start == at)
        .expect("列表项应从 at 开始");
    assert_eq!(
        d.active_block(),
        Some(list),
        "渲染激活块按光标所在物理行归属，不看块尾边界"
    );
    // 列表项自己是另一个块
    assert_ne!(blank, list, "空行块与列表项必须是两个块");
}

/// 光标行露源码标记时，**两行的 `text_left` 必须相同**。
///
/// 这条钉的是一个我曾凭推理报错的隐患：「光标行露 `- ` 会不会把
/// 内容向右挤」。实测 `text_left = ox + content_left + indent_px`
/// —— 与标记无关，两行都是 122.00，圆点画在 `text_left - 11`。
/// 所以标记出现时内容不跳动。
///
/// 记在这里是因为「几何类」问题此前完全没被测试覆盖过（本轮四个
/// bug 全是可见性判据），下次改 `row_boxes` / `indent_px` 时它会兜住。
#[test]
fn caret_line_does_not_shift_content_horizontally() {
    let src = "- 列表项一\n\n正文若干。\n\n- 列表项二\n";
    let mut d = doc(src);
    d.set_selection_raw(Selection::caret(src.rfind("- ").unwrap()));
    d.rebuild_markers();
    let boxes = row_boxes(&d, (0.0, 0.0), 100.0, 0.0, 800.0, 0.0, 0);
    let a = boxes.iter().find(|b| b.line == 0).unwrap();
    let b = boxes.iter().find(|b| b.line == 4).unwrap();
    assert_eq!(
        a.text_left, b.text_left,
        "光标行与非光标行的 text_left 必须一致，否则内容会横向跳动"
    );
    assert_eq!(a.indent_px, b.indent_px);
}

#[test]
fn enter_at_the_end_of_the_first_block_does_not_keep_it_active() {
    for (src, first_line_end, presses) in [
        ("$$\nx\n$$\n", None, 1),
        ("> 引用\n", Some(8), 2),
        ("$x$\n", Some(3), 1),
        ("$x$\n\n正文\n", Some(3), 1),
    ] {
        let mut d = doc(src);
        let at = first_line_end.unwrap_or_else(|| src.trim_end_matches('\n').len());
        d.set_selection_raw(Selection::caret(at));
        for _ in 0..presses {
            assert!(d.smart_newline(), "{src:?}");
        }
        let first = d.doc.block_at(0);
        assert_ne!(
            d.active_block(),
            first,
            "回车后的空行不应继续激活首块：src={src:?} blocks={:?}",
            d.doc.blocks
        );
        let caret_line = d.caret_line().unwrap();
        let row = d
            .layout()
            .lines
            .iter()
            .find(|line| line.src.start == caret_line.start)
            .unwrap();
        assert!(row.text.is_empty(), "{src:?}: {row:?}");
    }
}

#[test]
fn blank_lines_after_blocks_do_not_reveal_the_previous_block() {
    for (src, marker) in [
        ("$$\nx\n$$\n\n正文\n", "$$"),
        ("$$\nx\n$$\n", "$$"),
        ("| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n\n正文\n", "|"),
        ("| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n", "|"),
        ("> 引用\n\n正文\n", ">"),
        ("> 引用\n", ">"),
    ] {
        let blank = src.find("\n\n正文").map_or(src.len(), |i| i + 1);
        let mut d = doc(src);
        d.set_selection_raw(Selection::caret(blank));
        let lines = &d.layout().lines;
        let blank_line = lines.iter().find(|line| line.src.start == blank).unwrap();
        assert!(blank_line.text.is_empty(), "{src:?}: {blank_line:?}");
        assert!(
            lines[..lines
                .iter()
                .position(|line| line.src.start == blank)
                .unwrap()]
                .iter()
                .all(|line| !line.text.contains(marker)),
            "{src:?}: {:?}",
            lines.iter().map(|line| &line.text).collect::<Vec<_>>()
        );
        let full = antheia_layout::layout_document_with_caret(
            src,
            d.block_doc(),
            &d.params(),
            d.active_block(),
            false,
            d.caret_line(),
        );
        assert_eq!(full.lines, *lines, "光标移动与全量布局不一致：{src:?}");
    }
}

#[test]
fn enter_after_a_block_hides_it_on_the_incremental_path() {
    for (src, marker) in [
        ("$$\nx\n$$", "$$"),
        ("| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |", "|"),
        ("> 引用", ">"),
    ] {
        let mut d = doc(src);
        d.set_selection_raw(Selection::caret(d.len()));
        assert!(d.insert("\n"));
        let blank = d.len();
        let lines = &d.layout().lines;
        let split = lines.iter().position(|line| line.src.start == blank).unwrap();
        assert!(lines[split].text.is_empty(), "{src:?}: {:?}", lines[split]);
        assert!(
            lines[..split].iter().all(|line| !line.text.contains(marker)),
            "{src:?}: {:?}",
            lines.iter().map(|line| &line.text).collect::<Vec<_>>()
        );
        let full = antheia_layout::layout_document_with_caret(
            &d.text(),
            d.block_doc(),
            &d.params(),
            d.active_block(),
            false,
            d.caret_line(),
        );
        assert_eq!(full.lines, *lines, "编辑增量与全量布局不一致：{src:?}");
    }
}

/// 按用户的路径走：多行文档，光标**移到** `- 列表项二` 那一行。
///
/// 单行文档测不到这个 bug：那里第一行默认就激活，只能覆盖路径一。
/// 这条把三个位置的**整篇**排版都钉住 —— 既防止该露的不露，也防止
/// 不该露的乱露（两者是同一处的两个方向）。
#[test]
fn moving_the_caret_onto_a_list_line() {
    let src = "- 列表项一\n\n正文若干。\n\n- 列表项二\n";
    let body = src.find("正文").unwrap();
    let second_list = src.rfind("- ").unwrap();
    for (at, expect) in [
        // 光标在第一个列表项：两处列表项只有光标那行露
        (
            0usize,
            ["- 列表项一", "", "正文若干。", "", "列表项二", ""].to_vec(),
        ),
        // 光标在正文：两个列表项都是渲染态
        (
            body,
            ["列表项一", "", "正文若干。", "", "列表项二", ""].to_vec(),
        ),
        // 光标在第二个列表项：只有它露
        (
            second_list,
            ["列表项一", "", "正文若干。", "", "- 列表项二", ""].to_vec(),
        ),
    ] {
        let mut d = doc(src);
        d.set_selection_raw(Selection::caret(at));
        d.rebuild_markers();
        let got: Vec<String> = d.layout().lines.iter().map(|l| l.text.clone()).collect();
        assert_eq!(got, expect, "at={at}");
    }
}

/// 光标在行首时，各种行首标记都要露源码且**不画装饰**。
#[test]
fn every_lead_marker_shows_as_source_at_the_line_start() {
    for (name, src) in [
        ("无序 -", "- 列表项一\n"),
        ("无序 *", "* 列表项一\n"),
        ("有序 1.", "1. 列表项一\n"),
        ("引用 >", "> 引用一\n"),
        ("标题 #", "# 标题一\n"),
        ("任务", "- [ ] 任务一\n"),
        ("嵌套", "> - 引用列表\n"),
    ] {
        let d = doc(src);
        let l = &d.layout().lines[0];
        assert_eq!(
            l.text,
            src.trim_end(),
            "{name}: 光标行应显示完整源码，实际 {:?}",
            l.text
        );
        assert!(
            l.indents.is_empty(),
            "{name}: 露了源码就不该再画装饰（会重叠），实际 {:?}",
            l.indents
        );
    }
}

/// **用户第二次报的那条**：多行文档里，光标**移到**第二段的列表项
/// 行首，`-` 必须露出来。
///
/// 单行文档测不出这个 bug —— 它只在「光标从别的行移过来」、且光标
/// 落在块边界上时才现形（`Doc::block_at` 归给前一块）。
///
/// 三条路径逐一覆盖：全量构建、光标移动、打字。三条都各自算一遍
/// 可见性，任何一条漏改都会让标记「有时不跟着变」。
#[test]
fn caret_on_another_list_item_shows_its_dash() {
    let src = "- 列表项一\n\n正文若干。\n\n- 列表项二\n";
    let at = src.rfind("- ").unwrap();
    assert_eq!(at, 33);

    // ── 路径一：全量构建 ────────────────────────
    let mut d = doc(src);
    d.set_selection_raw(Selection::caret(at));
    d.rebuild();
    assert_eq!(
        d.layout().lines[4].text, "- 列表项二",
        "全量构建：行首应露 `-`"
    );

    // ── 路径二：光标移动（`rebuild_markers`）──────
    let mut d = doc(src);
    d.set_selection_raw(Selection::caret(d.len()));
    d.rebuild_markers();
    d.set_selection_raw(Selection::caret(src.find("正文").unwrap()));
    d.rebuild_markers();
    d.set_selection_raw(Selection::caret(at));
    d.rebuild_markers();
    assert_eq!(
        d.layout().lines[4].text, "- 列表项二",
        "光标移动：行首应露 `-`"
    );

    // ── 路径三：打字（`try_patch_dirty_block`）────
    // 用户最初的报法：光标在 `-` 前面，打一个字。
    let mut d = doc(src);
    d.set_selection_raw(Selection::caret(at));
    d.rebuild_markers();
    d.insert("x");
    assert_eq!(
        d.source(),
        "- 列表项一\n\n正文若干。\n\nx- 列表项二\n",
        "插入点应在第二个 `- ` 之前"
    );
    let last = d.layout().lines[4].text.clone();
    assert_eq!(
        last, "x- 列表项二",
        "打字后 `-` 应还在，实际 {last:?}"
    );
}

/// 光标在别行的列表项上时，**这一行**也要露 `-`（而不只是被点的那行）。
#[test]
fn caret_on_the_first_list_item_shows_its_dash() {
    let src = "- 列表项一\n\n正文若干。\n\n- 列表项二\n";
    let mut d = doc(src);
    // 从末尾移回第一个列表项
    d.set_selection_raw(Selection::caret(d.len()));
    d.rebuild_markers();
    d.set_selection_raw(Selection::caret(0));
    d.rebuild_markers();
    assert_eq!(
        d.layout().lines[0].text, "- 列表项一",
        "第一个列表项的行首也该露 `-`"
    );
    // 同时第二个列表项是渲染态
    assert_eq!(d.layout().lines[4].text, "列表项二");
}

/// 反过来：非光标行必须仍然画装饰，且**不**显示源码标记。
///
/// 没有这条，上面那条只要「把所有装饰都删掉」就能过。
#[test]
fn non_caret_lines_render_instead_of_showing_source() {
    for (name, src, expect_text) in [
        ("无序", "- 甲\n- 乙\n", "甲"),
        ("有序", "1. 甲\n2. 乙\n", "甲"),
        ("引用", "> 甲\n> 乙\n", "甲"),
        ("标题", "# 甲\n\n乙\n", "甲"),
    ] {
        let mut d = doc(src);
        // 光标放到第 2 行，让第 1 行处于「非光标行」
        let second = src.find('\n').unwrap() + 1;
        d.set_selection_raw(Selection::caret(second));
        d.rebuild_markers();
        let l = &d.layout().lines[0];
        assert_eq!(
            l.text, expect_text,
            "{name}: 非光标行该渲染，实际 {:?}",
            l.text
        );
        assert!(
            !l.indents.is_empty(),
            "{name}: 非光标行必须有装饰，实际 {:?}",
            l.indents
        );
    }
}

/// 非光标行必须**仍然**画装饰（`•` / 序号 / 竖线），不能因为上面
/// 那条修改把装饰全干掉了。
#[test]
fn non_caret_lines_keep_their_decorations() {
    let src = "- 甲\n- 乙\n- 丙\n";
    let mut d = doc(src);
    d.set_selection_raw(Selection::caret(src.find('乙').unwrap()));
    d.rebuild_markers();
    let t: Vec<&str> = d.layout().lines.iter().map(|l| l.text.as_str()).collect();
    // 光标行露源码
    assert_eq!(t[1], "- 乙", "光标行应显示源码标记");
    // 其余行是渲染态：没有 `-`，但有圆点装饰
    assert_eq!(t[0], "甲", "非光标行不该有 `-`");
    assert_eq!(t[2], "丙", "非光标行不该有 `-`");
    for i in [0usize, 2] {
        assert!(
            d.layout().lines[i]
                .indents
                .contains(&antheia_layout::IndentMark::Bullet),
            "第 {i} 行应仍然画圆点装饰：{:?}",
            d.layout().lines[i].indents
        );
    }
    assert!(
        d.layout().lines[1].indents.is_empty(),
        "光标行露了源码就不该再画圆点（否则重叠）：{:?}",
        d.layout().lines[1].indents
    );
}

/// 阅读模式下一行标记都不显示（`caret_line` 返回 `None`）。
#[test]
fn read_mode_hides_every_marker() {
    let src = "# 标题\n\n- 项目\n";
    let mut d = doc(src);
    d.set_read_only(true);
    assert!(d.caret_line().is_none(), "阅读模式没有「光标行」");
    assert!(d.active_block().is_none(), "阅读模式没有「激活块」");
    for l in &d.layout().lines {
        assert!(
            !l.text.starts_with('#') && !l.text.starts_with("- "),
            "阅读模式不该露标记：{:?}",
            l.text
        );
    }
}
