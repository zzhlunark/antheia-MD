//! 键入与快捷键：自动配对认得已有的收尾符号，Home/End，Ctrl+B 作用于整词，格式边缘的空格。

use super::*;

const PAIR: Typing = Typing { auto_pair: true, smart_punct: false };

fn typed(doc: &str, keys: &str) -> String {
    let mut e = at(doc);
    for c in keys.chars() {
        e.type_text(&c.to_string(), PAIR);
        relayout(&mut e);
    }
    shown(&e)
}

#[test]
fn auto_pair_skips_existing_closer() {
    assert_eq!(typed("x ‸", "**ab**"), "x **ab**‸");
    assert_eq!(typed("x ‸", "*ab*"), "x *ab*‸");
    assert_eq!(typed("x ‸", "~~ab~~"), "x ~~ab~~‸");
    assert_eq!(typed("x ‸", "`ab`"), "x `ab`‸");
    assert_eq!(typed("x ‸", "**"), "x **‸**", "空的一对里再敲一个照旧加一层");
}

#[test]
fn auto_pair_leaves_rules_and_fences_alone() {
    assert_eq!(typed("‸", "***"), "***‸");
    assert_eq!(typed("‸", "```"), "```‸");
}

#[test]
fn home_goes_to_content_start() {
    for (doc, want) in [
        ("1. a\n2. b\n3. c‸", "1. a\n2. b\n3. ‸c"),
        ("- a\n- b‸", "- a\n- ‸b"),
        ("> a\n> b‸", "> a\n> ‸b"),
        ("# he‸ad", "# ‸head"),
    ] {
        let mut e = at(doc);
        e.move_horizontal(false, Step::Line, false);
        assert_eq!(shown(&e), want);
        e.move_horizontal(false, Step::Line, false);
        assert_eq!(shown(&e), want, "再按一次仍在本行");
    }
    let mut e = at("# he‸ad");
    e.move_horizontal(true, Step::Line, false);
    assert_eq!(shown(&e), "# head‸");
}

#[test]
fn ctrl_b_expands_to_word() {
    let bold = |doc: &str| {
        let mut e = at(doc);
        e.toggle_mark(Mark::Strong);
        shown(&e)
    };
    assert_eq!(bold("a w‸or d"), "a **w‸or** d");
    assert_eq!(bold("a **w‸or** d"), "a w‸or d", "已经加粗的词再按取消");
    assert_eq!(bold("这是中‸文，好"), "**这是中‸文**，好", "连续汉字算一个词，标点不算");
    assert_eq!(bold("a ‸wor d"), "a **‸**wor d", "词边上不擅自加粗相邻的词");
    assert_eq!(bold("a «wor» d").replace('‸', ""), "a **wor** d");
}

#[test]
fn bold_trailing_space_outside() {
    assert_eq!(typed("**粗体‸**", " "), "**粗体** ‸");
    assert_eq!(typed("*斜体‸*", " "), "*斜体* ‸");
    assert_eq!(typed("~~删除‸~~", " "), "~~删除~~ ‸");
    assert_eq!(typed("**粗体‸**中文", " "), "**粗体** ‸中文", "后面紧跟汉字也一样");
    assert_eq!(typed("***两层‸***", " "), "***两层*** ‸");
}

#[test]
fn bold_leading_space_outside() {
    assert_eq!(typed("**‸粗体**", " "), " ‸**粗体**");
}

#[test]
fn space_inside_bold_stays_bold() {
    assert_eq!(typed("**粗‸体**", " "), "**粗 ‸体**");
    assert_eq!(typed("x‸**粗体**", " "), "x ‸**粗体**");
}
