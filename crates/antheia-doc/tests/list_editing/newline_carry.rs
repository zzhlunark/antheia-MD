//! 回车不带走行尾字符；列表 / 引用标记退格整段删除。

use super::*;

// ──────────────────────────────────────────────────────
//  用户实测：「换行之后，会把那一行最后一个字带上」
// ──────────────────────────────────────────────────────

/// 在普通段落行尾回车，新行必须是空的 —— 不能把最后一个字带过去。
#[test]
fn newline_at_paragraph_end_does_not_carry_the_last_character() {
    let src = "最后一行文字\n";
    let mut d = doc(src, 0);
    caret_at_line_end(&mut d, 0);
    d.smart_newline();
    assert_eq!(
        d.text(),
        "最后一行文字\n\n",
        "行尾回车不该带走任何字"
    );
    // 光标应在**新行行首**（倒数第二个字节处，也就是第二个 `\n` 的位置），
    // 不是文档末尾。`d.len()` 是 20，光标 19 才对。
    assert_eq!(d.selection().head, 19, "光标应在新行行首");
}

/// 各种行尾字符都要试：ASCII、汉字、emoji、组合字符。
///
/// 用户说「最后一个字」被带上 —— 如果只有某些字符出问题，
/// 那多半是字节/字符边界算错。
#[test]
fn newline_never_carries_the_last_character_of_any_kind() {
    for (src, want) in [
        ("abc\n", "abc\n\n"),
        ("中文\n", "中文\n\n"),
        ("a中\n", "a中\n\n"),
        ("emoji😀\n", "emoji😀\n\n"),
        ("看😀\n", "看😀\n\n"),
        ("e\u{301}\n", "e\u{301}\n\n"),
    ] {
        let mut d = doc(src, 0);
        caret_at_line_end(&mut d, 0);
        d.smart_newline();
        assert_eq!(d.text(), want, "{src:?} 行尾回车带走了字符");
    }
}

/// 在**行中间**回车：前半留原行，后半去新行，一个字都不能丢或重复。
#[test]
fn newline_in_the_middle_splits_without_losing_or_duplicating() {
    let src = "前半后半\n";
    let mut d = doc(src, 0);
    // "前半" 是 6 字节
    d.set_selection_raw(Selection::caret(6));
    d.smart_newline();
    assert_eq!(d.text(), "前半\n后半\n", "行内回车应当正常切分");
}

/// 连续回车：每一步都只多一个空行，不带字。
#[test]
fn repeated_newlines_never_accumulate_characters() {
    let mut d = doc("文字\n", 0);
    caret_at_line_end(&mut d, 0);
    for i in 1..=4 {
        d.smart_newline();
        let want = format!("文字{}\n", "\n".repeat(i));
        assert_eq!(d.text(), want, "第 {i} 次回车之后不对");
    }
}

/// 列表项回车：新行只有标记，不能带上一行最后一个字。
#[test]
fn newline_in_list_does_not_carry_the_last_character() {
    for (src, want) in [
        ("- 甲乙\n", "- 甲乙\n- \n"),
        ("- 甲\n", "- 甲\n- \n"),
        ("1. 甲\n", "1. 甲\n2. \n"),
        ("- [ ] 甲\n", "- [ ] 甲\n- [ ] \n"),
        ("  - 甲\n", "  - 甲\n  - \n"),
    ] {
        let mut d = doc(src, 0);
        caret_at_line_end(&mut d, 0);
        d.smart_newline();
        assert_eq!(d.text(), want, "{src:?} 列表回车带走了字符");
    }
}

/// 引用块回车。
#[test]
fn newline_in_quote_does_not_carry_the_last_character() {
    let src = "> 引用\n";
    let mut d = doc(src, 0);
    caret_at_line_end(&mut d, 0);
    d.smart_newline();
    assert_eq!(d.text(), "> 引用\n> \n", "引用回车不该带走字符");
}

/// 光标落在标记**内部**时，退格应当只删一个字符，不能整块消失。
///
/// `delete_backward` 的列表分支条件是
/// `head >= line_start && head <= line_start + marker_len` ——
/// 它把「光标在标记内部」也算进去了。正常情况下光标会被
/// `snap_offset` 拉出标记，但命中测试 / 输入法 / 撤销恢复等路径
/// 都可能把光标放进标记里，那时按退格若整块消失会很突兀。
#[test]
fn backspace_inside_the_marker_deletes_one_character_only() {
    let mut d = doc("- 甲\n", 0);
    // 光标放在 "-" 和 " " 之间（标记内部）
    d.set_selection_raw(Selection::caret(1));
    d.delete_backward();
    assert_eq!(
        d.text(),
        " 甲\n",
        "标记内部退格只该删掉 `-` 这一个字符，不能把整个 `- ` 都删掉"
    );
}

/// 嵌套列表项：退格先去掉**整个标记（含缩进）**，一步到位。
///
/// 用户报的场景就在嵌套项上（默认文档里是 `  - 嵌套项`）。
/// 缩进 + 列表符 + 空格一起算「标记」，一次退掉才不会有
/// 「光标不动」的中间态。
#[test]
fn backspace_removes_a_whole_nested_marker_in_one_step() {
    let src = "- 甲\n  - 乙\n";
    let mut d = doc(src, 0);
    caret_at_line_end(&mut d, 1);

    // 删光「乙」
    d.delete_backward();
    assert_eq!(line_text(&d, 1), "  - ");

    // 再按一次：整个 "  - " 一起去掉，变空行
    d.delete_backward();
    assert_eq!(
        line_text(&d, 1),
        "",
        "嵌套标记应当一次去掉（含缩进），不能拆成 \"  -\" → \"  \" → \"\""
    );
    assert_eq!(line_text(&d, 0), "- 甲", "上一行不能被碰");

    // 再按一次：空行并入上一行
    d.delete_backward();
    assert_eq!(d.text(), "- 甲\n", "空行退格合并上一行");
}

/// 任务列表的 `[ ] ` 也要整体去掉。
#[test]
fn backspace_removes_a_whole_task_marker_in_one_step() {
    let src = "- [ ] 任务\n";
    let mut d = doc(src, 0);
    caret_at_line_end(&mut d, 0);
    // 删光「任务」
    for _ in 0..2 {
        d.delete_backward();
    }
    assert_eq!(line_text(&d, 0), "- [ ] ");
    // 一次去掉整个 "- [ ] "
    d.delete_backward();
    assert_eq!(line_text(&d, 0), "", "任务标记要整体去掉");
}

/// 有序列表的 `1. ` 也是整体。
#[test]
fn backspace_removes_a_whole_ordered_marker_in_one_step() {
    let mut d = doc("1. 甲\n", 0);
    caret_at_line_end(&mut d, 0);
    d.delete_backward();
    assert_eq!(line_text(&d, 0), "1. ");
    d.delete_backward();
    assert_eq!(line_text(&d, 0), "", "有序标记要整体去掉");
}

/// 引用里的列表：`> - ` 整体去掉，留下 `> `。
#[test]
fn backspace_removes_quoted_list_marker() {
    let mut d = doc("> - 甲\n", 0);
    caret_at_line_end(&mut d, 0);
    d.delete_backward();
    assert_eq!(line_text(&d, 0), "> - ");
    d.delete_backward();
    // 引用前缀 `> ` 保留（它是引用块的一部分，不是列表标记）
    assert_eq!(line_text(&d, 0), "", "引用里的列表标记整体去掉");
}

/// 光标在列表文本**中间**时，退格必须只删一个字符，不能跳到去标记。
///
/// 这是防止「一次退格删一大片」的回归保护。
#[test]
fn backspace_in_the_middle_of_list_text_deletes_one_character() {
    let mut d = doc("- 甲乙丙\n", 0);
    // "- " 占 2 字节，「甲」3 字节，「乙」3 字节 —— 光标在「乙」之后是 2+3+3=8
    d.set_selection_raw(Selection::caret(8));
    d.delete_backward();
    assert_eq!(d.text(), "- 甲丙\n", "只该删掉「乙」这一个字");
}

/// 普通段落（不是列表）的退格行为不能受影响。
#[test]
fn backspace_in_a_plain_paragraph_deletes_one_character() {
    let mut d = doc("普通文字\n", 0);
    caret_at_line_end(&mut d, 0);
    d.delete_backward();
    assert_eq!(d.text(), "普通文\n");
}
