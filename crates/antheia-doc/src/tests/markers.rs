//! marker 吸附、活动块定位、标记只跟光标行与行内片段显示。

use super::*;

// ── marker 吸附 ─────────────────────────────────────

#[test]
fn snap_offset_pulls_out_of_an_opening_marker() {
    let mut d = doc("**bold**");
    d.set_selection_raw(Selection::caret(2));
    let s = d.snap_offset(2);
    // 2 是 `**` 内部；吸附后要落在内容边界上
    assert_eq!(d.slice(s..s + 1), "b", "got {}", d.slice(s..s + 1));
}

#[test]
fn typing_at_the_start_of_bold_goes_inside_the_marker() {
    // 目标结果 `**a bold**`，而不是 `*a*bold**`
    let mut d = doc("**bold**");
    d.set_selection_raw(Selection::caret(2));
    let snapped = d.snap_offset(d.selection().head);
    d.set_selection_raw(Selection::caret(snapped));
    d.insert("a ");
    assert_eq!(d.text(), "**a bold**", "got {:?}", d.text());
}

#[test]
fn snap_offset_leaves_real_content_untouched() {
    let mut d = doc("hello world");
    d.set_selection_raw(Selection::caret(6));
    assert_eq!(d.snap_offset(6), 6);
}

// ── 块 / 行定位 ─────────────────────────────────────

#[test]
fn active_block_follows_the_caret() {
    let mut d = doc("# a\n\npara\n");
    d.set_selection_raw(Selection::caret(2));
    assert_eq!(d.active_block(), Some(0));
    d.set_selection_raw(Selection::caret(8));
    assert_eq!(d.active_block(), Some(2), "8 在第二段里");
}

#[test]
fn empty_document_has_no_active_block() {
    let d = doc("");
    assert_eq!(d.active_block(), None);
    assert!(d.is_empty());
}

#[test]
fn marker_visibility_follows_the_active_block() {
    let src = "# 一\n\n# 二\n";
    let mut d = doc(src);
    d.set_selection_raw(Selection::caret(1));
    let a = d
        .layout()
        .lines
        .iter()
        .find(|l| l.text.contains('一'))
        .unwrap();
    assert_eq!(a.text, "# 一", "激活的块要显示标记");
    let b = d
        .layout()
        .lines
        .iter()
        .find(|l| l.text.contains('二'))
        .unwrap();
    assert_eq!(b.text, "二", "别的块必须仍然隐藏标记");
}

// ── 标记可见性只跟光标**行**走，不跟整个块走 ──────────
//
// 本轮（2026-10-16）补的一组。此前判据只有 `active_block`，
// 一个多行块（引用 / 代码块 / 表格 / 软换行段落）会**整块一起亮**；
// 更糟的是在同一块内上下移动光标时快路径直接 return，标记停在原处
// 不动。两者合起来就是「逻辑上不丝滑」的根源。

/// **光标行**决定哪些标记可见，而不是整个块。
#[test]
fn only_the_caret_line_shows_markers_inside_a_multiline_block() {
    let src = "> 甲\n> 乙\n> 丙\n";
    let mut d = doc(src);
    d.set_selection_raw(Selection::caret(2)); // 「甲」那一行
    d.rebuild_markers();
    let t: Vec<String> = d.layout().lines.iter().map(|l| l.text.clone()).collect();
    assert_eq!(t[0], "> 甲", "光标所在行必须露标记");
    assert_eq!(t[1], "乙", "非光标行必须藏标记");
    assert_eq!(t[2], "丙", "非光标行必须藏标记");
}

/// **有选区时标记停在锚点行**：head 扫过的行不许当场变源码。
///
/// 拖选经过标题/列表时，head 一路扫过去，标记要是跟着 head 走，
/// 扫过的每一行都会当场变源码、重新折行 —— 内容跳来跳去（用户报
/// 「要 Typora 那种舒服的选中」）。选区期间源码停在按下那一刻的行。
#[test]
fn a_selection_keeps_the_markers_at_the_anchor_line() {
    let src = "> 甲\n> 乙\n> 丙\n";
    let mut d = doc(src);
    let bing = src.find("丙").unwrap();
    d.set_selection_raw(Selection { anchor: 2, head: bing }); // 锚点「甲」，head 拖到「丙」
    d.rebuild_markers();
    let t: Vec<String> = d.layout().lines.iter().map(|l| l.text.clone()).collect();
    assert_eq!(t[0], "> 甲", "锚点行照常露标记");
    assert_eq!(t[2], "丙", "head 扫过的行必须保持渲染态，不许跳成源码");
}

/// 在同一块内移动光标，标记要**跟着走**。
///
/// 这条测的是 `rebuild_markers` 那条轻路径 —— 文本没变、只有光标动。
/// 旧实现只比较 `active_block`，块没变就直接 return，于是标记停在
/// 原处不动。症状就是「按上下键，`>` 不跟着走」。
#[test]
fn moving_the_caret_inside_a_block_moves_the_markers() {
    let src = "> 甲\n> 乙\n> 丙\n";
    let mut d = doc(src);
    d.set_selection_raw(Selection::caret(2));
    d.rebuild_markers();
    let before: Vec<String> = d.layout().lines.iter().map(|l| l.text.clone()).collect();
    assert!(before[0].starts_with("> "), "起始状态：标记在第 1 行");

    // 只移动光标、不编辑 —— 走的就是 `rebuild_markers`
    d.set_selection_raw(Selection::caret(src.find('丙').unwrap() + 1));
    d.rebuild_markers();
    let after: Vec<String> = d.layout().lines.iter().map(|l| l.text.clone()).collect();

    assert_eq!(after[0], "甲", "离开的那一行必须把标记收回去");
    assert_eq!(after[1], "乙");
    assert_eq!(after[2], "> 丙", "光标新所在的行必须露标记");
}

/// 代码块的围栏 `` ``` `` 同样只该在光标行上露出。
#[test]
fn code_fences_are_only_shown_on_the_caret_line() {
    let src = "```rust\nlet a = 1;\nlet b = 2;\n```\n";
    let mut d = doc(src);
    d.set_selection_raw(Selection::caret(src.find("let a").unwrap() + 1));
    d.rebuild_markers();
    let t: Vec<String> = d.layout().lines.iter().map(|l| l.text.clone()).collect();
    assert!(!t[0].contains("```"), "围栏不该在非光标行露出：{t:?}");
    assert!(t[1].contains("let a"), "光标行要有内容：{t:?}");
}

// ── 行内标记（`**粗**`）只在该片段内露 ──────────────
//
// 用户原话：「光标在对应那一行，那一行的源代码就应该渲染出来，
// 并且应该是实时的渲染预览」。
//
// 块首标记（`#`）按行露就够；**行内**标记还得再细分一层 ——
// 一行里常有多个 `**粗**` / `` `码` ``，全露等于把这一行变回源码。
// Obsidian 的做法是：光标进到哪一段，才露哪一段的标记。

/// 光标不在 `**粗**` 里时，星号要藏起来；进去才露。
#[test]
fn inline_markers_only_show_where_the_caret_is() {
    let src = "前 **粗** 后\n";
    let show_at = |at: usize| -> String {
        let mut d = doc(src);
        d.set_selection_raw(Selection::caret(at));
        d.rebuild_markers();
        d.layout().lines[0].text.clone()
    };

    // 光标在段外（行首 / 行尾）—— 星号藏起来
    assert_eq!(show_at(0), "前 粗 后", "光标在行首：星号必须藏");
    assert_eq!(show_at(12), "前 粗 后", "光标在行尾：星号必须藏");
    // 光标进到这一段里（含紧贴星号的两侧）—— 星号露出来
    assert_eq!(show_at(4), "前 **粗** 后", "光标在左星号上：必须露");
    assert_eq!(show_at(6), "前 **粗** 后", "光标在「粗」上：必须露");
    assert_eq!(show_at(9), "前 **粗** 后", "光标在右星号上：必须露");
}

/// 一行里有两个行内片段时，只有光标所在的那一个露标记。
///
/// 这条是「不能整行一起露」的直接证据。
#[test]
fn only_the_inline_span_under_the_caret_reveals_its_markers() {
    let src = "**甲** 和 **乙**\n";
    for (at_name, at) in [("甲", 2usize), ("乙", src.find("乙").unwrap())] {
        let mut d = doc(src);
        d.set_selection_raw(Selection::caret(at));
        d.rebuild_markers();
        let t = &d.layout().lines[0].text;
        let (mine, other) = if at_name == "甲" {
            (t.starts_with("**甲**"), "乙")
        } else {
            (t.ends_with("**"), "甲")
        };
        assert!(mine, "光标在「{at_name}」里，那一段该露标记，实际 {t:?}");
        if at_name == "甲" {
            assert!(
                !t.trim_end().ends_with("**"),
                "「{other}」不该露标记，实际 {t:?}"
            );
        } else {
            assert!(
                !t.starts_with("**"),
                "「{other}」不该露标记，实际 {t:?}"
            );
        }
    }
}

/// 行内代码的反引号同样按片段露。
#[test]
fn inline_code_backticks_follow_the_caret() {
    let src = "看 `代码` 处\n";
    let at_code = src.find("代").unwrap();
    let mut d = doc(src);
    d.set_selection_raw(Selection::caret(at_code));
    d.rebuild_markers();
    assert_eq!(d.layout().lines[0].text, "看 `代码` 处", "光标在代码里应露反引号");

    let mut d2 = doc(src);
    d2.set_selection_raw(Selection::caret(0));
    d2.rebuild_markers();
    assert_eq!(d2.layout().lines[0].text, "看 代码 处", "光标在外面应藏反引号");
}

/// 表格单元格里的 `**粗**`：光标在别的单元格时，星号该藏起来。
///
/// **这条是 `table_smoke::narrowed_column_wraps_without_height_explosion`
/// 抖动的根源。** 那条测试把光标放在「1321…」单元格里，而同一张表
/// 里还有一个 `**粗**汉字` 单元格；改完后者的星号按片段藏起来，
/// 单元格文字变窄、列宽与折行数跟着变 —— 于是它「窄列应产生多行
/// 折行，实际 2」的断言在 CPU 竞争下时对时错。
///
/// 记在这里是为了下次有人看到那条测试抖动能直接找到原因。
#[test]
fn table_cell_markers_follow_the_caret() {
    let src = "| 甲 | **乙** |\n| --- | --- |\n| 1 | 2 |\n";
    let mut d = doc(src);
    d.set_selection_raw(Selection::caret(3)); // 第 1 个单元格里
    d.rebuild_markers();
    let texts: Vec<String> = d.layout().lines.iter().map(|l| l.text.clone()).collect();
    // 光标不在 `**乙**` 那一段里，星号必须藏起来
    assert!(
        !texts[0].contains("**"),
        "单元格里的星号该按片段藏起来，实际 {texts:?}"
    );
}
