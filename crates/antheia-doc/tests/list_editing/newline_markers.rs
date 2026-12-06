//! 在行内标记边界回车不得剖开标记。

use super::*;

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
