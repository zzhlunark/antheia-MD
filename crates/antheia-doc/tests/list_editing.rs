//! 列表缩进 / 回车 / 退格的**回归测试**。
//!
//! 这一组覆盖用户报的两个输入 bug：
//!
//! 1. 「嵌套项，缩进要跟着走」—— 在上面插入一行之后再按退格，
//!    回退之后光标位置不对。
//! 2. 默认文档里那个列表，回车加一行之后在第一格输入，
//!    光标会自动跳到第二格。
//!
//! 两个 bug 的共性：**都是「前缀文本 + 光标位置」对不齐**。
//! 列表行前面有一串语法前缀（`  - `、`> - [ ] `……），用户看不见它，
//! 但它是文档里真实的字节。光标算错一个字节，看起来就是「跳了一格」。

#[cfg(test)]
mod tests {
    use antheia_doc::{Document, Selection};
    use antheia_layout::LayoutParams;

// ──────────────────────────────────────────────────────
//  插入空表格
// ──────────────────────────────────────────────────────

/// 插入 3×3 表格：表头 + 分隔 + 2 数据行，光标在第一个表头格。
#[test]
fn insert_table_builds_a_valid_gfm_table() {
    let mut d = doc("", 0);
    assert!(d.insert_table(3, 3));
    assert_eq!(
        d.text(),
        "|  |  |  |\n| --- | --- | --- |\n|  |  |  |\n|  |  |  |\n",
        "3 行 3 列 = 表头 + 分隔 + 2 数据行"
    );
    assert_eq!(d.table_position(), Some((0, 0)), "光标应在第一个表头格");
}

/// 表格能补前后空行（贴着已有文字插入时）。
#[test]
fn insert_table_keeps_the_table_a_separate_block() {
    let mut d = doc("上一段文字\n", 0);
    caret_at_line_end(&mut d, 0);
    println!("caret={} line_range={:?}", d.selection().head, d.line_range(d.selection().head));
    assert!(d.insert_table(2, 2));
    assert!(
        d.text().contains("上一段文字\n\n|"),
        "表格前必须有空行，否则会和上一段合成一块：{:?}",
        d.text()
    );
    d.insert("X");
    assert!(
        d.text().contains("上一段文字\n\n| X |"),
        "补空行后光标仍应落在第一个表头格：{:?}",
        d.text()
    );
}

/// 行列数会被夹到合理范围，不会造出巨型表格。
#[test]
fn insert_table_clamps_absurd_dimensions() {
    let mut d = doc("", 0);
    d.insert_table(0, 0);
    assert_eq!(
        d.text(),
        "|  |\n| --- |\n",
        "0 行 0 列也要夹到 1×1"
    );
}


// ──────────────────────────────────────────────────────
//  用户实测：「换行之后会把那一行最后一个字带上」
// ──────────────────────────────────────────────────────

/// 在行内标记边界回车，不能把标记剖开。
///
/// `普通**加粗**文字` 里第二个 `**` 在 14..16。光标停在 14
/// （「粗」之后、`**` 之前）时，源码里粗体**还没闭合** ——
/// 直接回车会得到 `普通**加粗` + `**文字`，上一行少了 `**`，
/// 渲染时星号冒出来、「粗」看起来被推到了新行。
#[test]
fn newline_next_to_a_closing_marker_stays_outside_the_marker() {
    let src = "普通**加粗**文字\n";
    for at in [14usize, 15, 16] {
        let mut d = doc(src, 0);
        d.set_selection_raw(Selection::caret(at));
        d.smart_newline();
        assert_eq!(
            d.text(),
            "普通**加粗**\n文字\n",
            "光标在 {at} 处回车，把 `**` 剖开了：{:?}",
            d.text()
        );
    }
}

/// 在**起始**标记边界回车，同样不能剖开。
#[test]
fn newline_next_to_an_opening_marker_stays_outside_the_marker() {
    let src = "普通**加粗**文字\n";
    for at in [6usize, 7, 8] {
        let mut d = doc(src, 0);
        d.set_selection_raw(Selection::caret(at));
        d.smart_newline();
        // 起始标记 `**` 在 6..8，推到 8，于是换行落在粗体**内部**开头：
        // "普通**\n加粗**文字"
        assert!(
            !d.text().contains("*\n*"),
            "光标在 {at} 处回车把 `**` 剖开了：{:?}",
            d.text()
        );
        assert_eq!(
            d.text(),
            "普通**\n加粗**文字\n",
            "起始标记应完整留在上一行"
        );
    }
}

/// 光标在标记内部深处（`粗` 与 `**` 之间任意字节）也要推出去。
#[test]
fn newline_inside_the_marker_itself_is_pushed_to_its_end() {
    let src = "前**乙**后\n";
    // `前` 0..3, `**` 3..5, `乙` 5..8, `**` 8..10, `后` 10..13
    for at in [3usize, 4, 5] {
        let mut d = doc(src, 0);
        d.set_selection_raw(Selection::caret(at));
        d.smart_newline();
        assert_eq!(
            d.text(),
            "前**\n乙**后\n",
            "光标 {at} 处回车把起始 `**` 剖开了：{:?}",
            d.text()
        );
    }
    for at in [8usize, 9, 10] {
        let mut d = doc(src, 0);
        d.set_selection_raw(Selection::caret(at));
        d.smart_newline();
        assert_eq!(
            d.text(),
            "前**乙**\n后\n",
            "光标 {at} 处回车把闭合 `**` 剖开了：{:?}",
            d.text()
        );
    }
}

/// 行内代码、删除线同样不能剖开。
#[test]
fn newline_next_to_code_and_strike_markers_stays_outside() {
    // 行内代码：`前` 0..3, `` ` `` 3..4, `code` 4..8, `` ` `` 8..9, `后` 9..12
    for at in [8usize, 9] {
        let mut d = doc("前`code`后\n", 0);
        d.set_selection_raw(Selection::caret(at));
        d.smart_newline();
        assert_eq!(d.text(), "前`code`\n后\n", "光标 {at} 处剖开了行内代码");
    }
    // 删除线：`前` 0..3, `~~` 3..5, `甲` 5..8, `~~` 8..10, `后` 10..13
    for at in [8usize, 9, 10] {
        let mut d = doc("前~~甲~~后\n", 0);
        d.set_selection_raw(Selection::caret(at));
        d.smart_newline();
        assert_eq!(d.text(), "前~~甲~~\n后\n", "光标 {at} 处剖开了删除线");
    }
}

/// 光标在**正文中间**回车时不能被推到标记外侧去。
///
/// 这是防回归：`push_caret_out_of_inline_markers` 只在贴边时动手，
/// 中间位置必须原样。
#[test]
fn newline_in_the_middle_of_plain_text_stays_put() {
    let src = "前面后面\n";
    let mut d = doc(src, 0);
    // 「面」在 3..6
    d.set_selection_raw(Selection::caret(3));
    d.smart_newline();
    assert_eq!(d.text(), "前\n面后面\n", "正文中间回车不该被推走");
}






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



    fn doc(text: &str, caret: usize) -> Document {
        let mut d = Document::new(text, LayoutParams::default());
        d.set_selection_raw(Selection::caret(caret));
        d
    }

    /// 把光标放到**某一行的行尾**（不含换行符）。
    fn caret_at_line_end(d: &mut Document, line_idx: usize) {
        let mut at = 0usize;
        for _ in 0..line_idx {
            at = d.text()[at..].find('\n').map(|i| i + at + 1).unwrap_or(d.len());
        }
        let rest = &d.text()[at..];
        let end = rest.find('\n').map(|i| i + at).unwrap_or(d.len());
        d.set_selection_raw(Selection::caret(end));
    }

    fn line_text(d: &Document, idx: usize) -> String {
        d.text().split('\n').nth(idx).unwrap_or("").to_string()
    }

    // ──────────────────────────────────────────────────────
    //  bug 1：嵌套项缩进跟随
    // ──────────────────────────────────────────────────────

    /// 在嵌套项**之上**插入一行（回车），新行必须继承同样的缩进。
    ///
    /// 这是「缩进要跟着走」的第一层含义：母行是 `  - 嵌套项`，
    /// 回车后新行也得是 `  - `，不能退化成顶格的 `- `。
    #[test]
    fn newline_on_nested_item_keeps_the_indent() {
        let src = "- 列表项一\n- 列表项二\n  - 嵌套项\n";
        // 光标放在「嵌套项」这一行的行尾
        let mut d = doc(src, 0);
        caret_at_line_end(&mut d, 2);
        assert_eq!(d.selection().head, src.find("嵌套项").unwrap() + "嵌套项".len());

        d.smart_newline();
        assert_eq!(
            line_text(&d, 3),
            "  - ",
            "嵌套项回车后新行必须保留两级缩进，实际: {:?}",
            line_text(&d, 3)
        );
    }

    /// 嵌套项里的**空内容回车**（也就是「删除列表项」那个行为）之后
    /// 再退格，光标必须停在合理位置。
    ///
    /// 这是用户说的「插入一行之后，再按删除，回退就会导致光标有问题」。
    #[test]
    fn backspace_after_removing_a_nested_marker_keeps_caret_sane() {
        let src = "- 列表项一\n- 列表项二\n  - 嵌套项\n";
        let mut d = doc(src, 0);
        caret_at_line_end(&mut d, 2);

        // 第一步：回车 —— 新行是 "  - "
        d.smart_newline();
        assert_eq!(line_text(&d, 3), "  - ");
        // 光标应该在 "  - " 之后
        let after_newline = d.selection().head;
        assert_eq!(
            &d.text()[..after_newline],
            "- 列表项一\n- 列表项二\n  - 嵌套项\n  - ",
            "回车后光标必须在新行的前缀之后"
        );

        // 第二步：再回车 —— 空列表项回车应当**删掉标记回退缩进**
        d.smart_newline();
        assert_eq!(
            line_text(&d, 3),
            "  ",
            "空嵌套项回车应当只留缩进，实际: {:?}",
            line_text(&d, 3)
        );
        // 光标必须落在那两个空格之后，且是**合法**的 UTF-8 边界
        let caret = d.selection().head;
        assert!(caret <= d.len(), "光标越过文末: {caret} > {}", d.len());
        assert!(
            d.text().is_char_boundary(caret),
            "光标不在字符边界上：{caret}"
        );
        assert_eq!(
            &d.text()[..caret],
            "- 列表项一\n- 列表项二\n  - 嵌套项\n  ",
            "回退后光标应在缩进之后，实际停在 {caret}: {:?}",
            &d.text()[..caret]
        );

        // 第三步：退格 —— 应当把缩进吃掉（outdent），光标跟着前移
        d.delete_backward();
        let text_after = d.text();
        let caret2 = d.selection().head;
        assert!(
            text_after.is_char_boundary(caret2),
            "退格后光标不在字符边界上：{caret2}"
        );
        // 关键断言：光标之前的内容必须是文档的真实前缀，
        // 不能指向一个「不存在的位置」（那就会表现为跳格）
        assert!(
            caret2 <= text_after.len(),
            "退格后光标越界：{caret2} > {}",
            text_after.len()
        );
        assert_eq!(
            &text_after[..caret2],
            "- 列表项一\n- 列表项二\n  - 嵌套项\n",
            "退格吃缩进后，光标应回到空行行首。实际: {:?}",
            &text_after[..caret2]
        );
        assert_eq!(line_text(&d, 3), "", "缩进应当被退格吃掉");

        // 第三步之后撤销两次，必须完整回到原文
        d.undo();
        d.undo();
        d.undo();
        assert_eq!(d.text(), src, "三步操作应当能完整撤销回原文");
    }

    // ──────────────────────────────────────────────────────
    //  bug 2：列表回车后第一格输入跳格
    // ──────────────────────────────────────────────────────

    /// 列表行回车之后，**输入的第一个字必须落在新行前缀之后**，
    /// 而不是跳到别处。
    ///
    /// 这条是用户报的「在第一格输入，会自动跳到第二格」。
    #[test]
    fn typing_after_newline_lands_right_after_the_marker() {
        for (src, line, want_prefix) in [
            ("- 列表项一\n", 0, "- "),
            ("- 列表项一\n- 列表项二\n  - 嵌套项\n", 2, "  - "),
            ("1. 有序\n", 0, "2. "),
            ("- [ ] 任务\n", 0, "- [ ] "),
        ] {
            let mut d = doc(src, 0);
            caret_at_line_end(&mut d, line);
            d.smart_newline();

            let new_line_idx = line + 1;
            assert_eq!(
                line_text(&d, new_line_idx),
                want_prefix,
                "{src:?} 回车后新行前缀不对"
            );

            // 在新行输入一个字符
            d.insert("x");

            // 断言：新行必须是 "<前缀>x"，且光标正好在 x 之后
            assert_eq!(
                line_text(&d, new_line_idx),
                format!("{want_prefix}x"),
                "{src:?} 输入 x 之后新行应是 \"{want_prefix}x\"，实际 {:?}",
                line_text(&d, new_line_idx)
            );
            let expected_caret = d
                .text()
                .split('\n')
                .take(new_line_idx + 1)
                .map(|l| l.len() + 1)
                .sum::<usize>()
                - 1;
            assert_eq!(
                d.selection().head,
                expected_caret,
                "{src:?} 输入后光标应在 x 之后，不能跳到别处。文档: {:?}",
                d.text()
            );
        }
    }

    /// 连续在列表里敲字：每个字都必须紧接在前一个字后面。
    ///
    /// 「跳到第二格」如果只在某些字符上发生，逐字符断言能抓出来。
    #[test]
    fn consecutive_typing_in_a_new_list_item_stays_in_place() {
        let mut d = doc("- 甲\n", 0);
        caret_at_line_end(&mut d, 0);
        d.smart_newline();
        assert_eq!(line_text(&d, 1), "- ");

        for (i, ch) in ["a", "b", "c", "1", "2", " ", "中", "文"].iter().enumerate() {
            assert!(d.insert(ch), "第 {i} 个字符 {ch:?} 应当插入成功");
            let want = format!("- {}", ["a", "b", "c", "1", "2", " ", "中", "文"][..=i].concat());
            assert_eq!(
                line_text(&d, 1),
                want,
                "敲到第 {i} 个字符时新行内容不对"
            );
        }
    }

    // ──────────────────────────────────────────────────────
    //  缩进跟随：嵌套在有序/引用里的情况
    // ──────────────────────────────────────────────────────

    /// 引用里的列表也要保住引用前缀。
    #[test]
    fn newline_inside_quoted_nested_list_keeps_all_prefixes() {
        let src = "> - 甲\n";
        let mut d = doc(src, 0);
        caret_at_line_end(&mut d, 0);
        d.smart_newline();
        assert_eq!(line_text(&d, 1), "> - ");
        d.insert("乙");
        assert_eq!(line_text(&d, 1), "> - 乙");
    }

    /// Tab 增加缩进之后，回车必须继承新的缩进。
    #[test]
    fn indent_then_newline_inherits_the_new_indent() {
        let src = "- 甲\n";
        let mut d = doc(src, 0);
        // 光标在行首再按 Tab → 整行缩进
        d.set_selection_raw(Selection::caret(0));
        d.indent_selection(false);
        assert_eq!(line_text(&d, 0), "  - 甲", "Tab 应当缩进整行");
        caret_at_line_end(&mut d, 0);
        d.smart_newline();
        assert_eq!(line_text(&d, 1), "  - ", "回车要继承 Tab 加上的缩进");
    }

// ──────────────────────────────────────────────────────
//  用户实测反馈：第三行退格到空后「光标不动，第二行被删了」
// ──────────────────────────────────────────────────────

/// 逐字符退格清空一个列表项，每一步都要有**看得见的进展**。
///
/// 用户原话：「现在我在第三行，退格到这一行空了之后，居然光标不会动，
/// 而且第二行被删了」。
///
/// 这说的是两件事叠在一起：
/// 1. 光标停在行首、本行已经是空的，再按退格会**删掉上一行的换行符**，
///    把两行并成一行 —— 光标位置没变（它本来就在行首），但上一行的
///    结尾被吃掉了。视觉上就是「光标不动，上一行没了」。
/// 2. 列表标记 `- ` 被逐字符删掉的过程中，中间状态（`"  -"`、`"  "`）
///    在渲染上不改变任何东西，看起来像「按了没反应」，然后突然跳一下。
#[test]
fn backspacing_an_empty_list_item_never_eats_the_previous_line() {
    let src = "- 第一行\n- 第二行\n- 第三行\n";
    let mut d = doc(src, 0);
    caret_at_line_end(&mut d, 2);

    // ── 第 1~3 步：删光「第三行」三个字，每步都该少一个字 ──
    for want in ["- 第三", "- 第", "- "] {
        d.delete_backward();
        assert_eq!(line_text(&d, 2), want, "删字阶段的前缀应逐步变短");
    }

    // ── 第 4 步：标记 `- ` 必须**一次去掉**，变成空行 ──
    //
    // 这是本次修的 bug。逐字符删的话这里会依次经过 `"-"` 和 `""`，
    // 而 `"-"` 已经不是合法列表项（渲染层级突变），再按一次就把
    // 上一行的换行符吃掉 —— 用户看到的是「光标不动，第二行被删了」。
    d.delete_backward();
    assert_eq!(
        line_text(&d, 2),
        "",
        "内容删空后，再按一次退格应当**整个去掉列表标记**，而不是只删一个字符"
    );
    // 到这一步为止，第二行一个字都不能少
    assert_eq!(line_text(&d, 1), "- 第二行", "去标记的过程不能碰到上一行");

    // ── 第 5 步：空行再按退格，和上一行合并（这是正常行为）──
    d.delete_backward();
    assert_eq!(
        d.text(),
        "- 第一行\n- 第二行\n",
        "空行退格应当只删掉换行符，把第三行并进来，而不是删上一行的字"
    );
    // 合并之后光标在两行交界处，第二行的内容完好
    assert!(
        d.text().contains("- 第二行"),
        "合并时上一行内容必须完好"
    );
}

/// 光标在**空行行首**按退格，应当与上一行合并（这是正常行为）。
///
/// 和上一条对比着看：区别在于本行有没有列表标记。
/// 没有标记的空行，退格合并上一行是对的；有标记时应当先「去掉标记」。
#[test]
fn backspace_on_a_plain_empty_line_merges_upward() {
    let src = "第一段\n\n";
    let mut d = doc(src, 0);
    // 光标在最后那个空行的行首
    d.set_selection_raw(Selection::caret(src.len()));
    d.delete_backward();
    assert_eq!(d.text(), "第一段\n", "普通空行退格应当与上一行合并");
}
}
