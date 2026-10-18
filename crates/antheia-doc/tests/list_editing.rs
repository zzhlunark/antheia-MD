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
}
