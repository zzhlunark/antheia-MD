//! 结构块的边界：代码块、表格、分隔线。块内删不出边界，块外两步删整块，空块一步删。

use super::*;

const TABLE: &str = "| a | b |\n|---|---|\n| c | d |";

fn bs(e: &mut Engine) {
    e.backspace();
    relayout(e);
}

fn del(e: &mut Engine) {
    e.delete_forward();
    relayout(e);
}

#[test]
fn table_backspace_cannot_cross_boundary() {
    let mut e = at(&format!("上文\n\n{}", TABLE.replace("| c", "| ‸c")));
    bs(&mut e);
    assert_eq!(e.buffer().text(), format!("上文\n\n{TABLE}"));
}

#[test]
fn table_backspace_two_step() {
    let mut e = at(&format!("上文\n\n{TABLE}\n\n‸下文"));
    bs(&mut e);
    assert_eq!(shown(&e), format!("上文\n\n{}\n\n下文", TABLE.replace("d |", "d‸ |")), "第一下只停到表格末格");
    assert!(e.doomed_rows().is_some_and(|(_, rows)| rows == (0..2)), "整张表画上要删的外框");
    bs(&mut e);
    assert_eq!(shown(&e), "上文\n\n‸下文", "第二下删掉整张表，下文不并进别的块");
}

#[test]
fn table_delete_two_step() {
    let mut e = at(&format!("上文‸\n\n{TABLE}\n\n下文"));
    del(&mut e);
    assert_eq!(shown(&e), format!("上文\n\n{}\n\n下文", TABLE.replacen("| a", "| ‸a", 1)));
    del(&mut e);
    assert_eq!(shown(&e), "上文\n\n‸下文");
}

#[test]
fn armed_block_disarms_on_other_keys() {
    let mut e = at(&format!("上文\n\n{TABLE}\n\n‸下文"));
    bs(&mut e);
    e.insert_text("x");
    relayout(&mut e);
    assert!(e.buffer().text().contains("| c | dx |"), "上膛后打字就是在末格里打字");
    bs(&mut e);
    assert!(e.buffer().text().contains("| c | d |"), "再退格只删刚打的字");
}

#[test]
fn paragraph_never_merges_into_table() {
    let mut e = at(&format!("{TABLE}\n‸\n下文"));
    bs(&mut e);
    bs(&mut e);
    let t = e.buffer().text();
    assert!(t.ends_with("\n\n下文") || !t.contains('|'), "{t:?}");
}

#[test]
fn empty_table_delete_once() {
    let mut e = at("上文\n\n|  |  |\n|---|---|\n|  |  |\n\n‸下文");
    bs(&mut e);
    assert_eq!(shown(&e), "上文\n\n‸下文");
}

#[test]
fn caret_enters_table_in_a_cell() {
    let mut e = at(&format!("上文‸\n{TABLE}"));
    e.move_horizontal(true, Step::Char, false);
    e.insert_text("z");
    assert!(e.buffer().text().contains("| za | b |"), "{:?}", e.buffer().text());
}

#[test]
fn typed_pipe_in_cell_is_escaped() {
    let mut e = at(&TABLE.replace("d |", "d‸ |"));
    e.type_text("|", Typing::default());
    assert!(e.buffer().text().ends_with("| c | d\\| |"));
}

#[test]
fn code_block_backspace_cannot_cross_fence() {
    let mut e = at("```\n‸code\n```");
    bs(&mut e);
    assert_eq!(shown(&e), "```\n‸code\n```");
    let mut e = at("```\ncode‸\n```");
    del(&mut e);
    assert_eq!(shown(&e), "```\ncode‸\n```");
}

#[test]
fn code_block_two_step_from_outside() {
    let mut e = at("上文\n\n```\ncode\n```\n\n‸下文");
    bs(&mut e);
    assert_eq!(shown(&e), "上文\n\n```\ncode‸\n```\n\n下文");
    bs(&mut e);
    assert_eq!(shown(&e), "上文\n\n‸下文");
    let mut e = at("上文‸\n```\ncode\n```");
    del(&mut e);
    assert_eq!(shown(&e), "上文\n```\n‸code\n```");
    del(&mut e);
    assert_eq!(shown(&e), "上文‸");
}

#[test]
fn empty_code_block_delete_once() {
    let mut e = at("上文\n\n```\n‸\n```\n\n下文");
    bs(&mut e);
    assert_eq!(shown(&e), "上文\n\n‸下文");
}

#[test]
fn horizontal_rule_two_step_delete() {
    let mut e = at("上文\n\n---\n\n‸下文");
    bs(&mut e);
    assert_eq!(shown(&e), "上文\n\n---‸\n\n下文");
    bs(&mut e);
    assert_eq!(shown(&e), "上文\n\n‸下文");
    let mut e = at("上文‸\n\n---\n\n下文");
    del(&mut e);
    del(&mut e);
    assert_eq!(shown(&e), "上文\n\n‸下文");
}

#[test]
fn source_mode_has_no_walls() {
    let mut e = at("```\n‸code\n```");
    e.source = true;
    bs(&mut e);
    assert_eq!(e.buffer().text(), "```code\n```");
}

#[test]
fn typing_on_rule_shows_its_source() {
    let mut e = at("上文\n\n---‸\n\n下文");
    e.type_text("x", Typing::default());
    assert_eq!(shown(&e), "上文\n\n---x‸\n\n下文", "照常输入，分隔线变回普通文字");
}

#[test]
fn indented_code_is_a_wall() {
    let mut e = at("> 引用\n>\n>     代码‸\n> - 项");
    del(&mut e);
    assert_eq!(e.buffer().text(), "> 引用\n>\n>     代码\n> - 项", "下一行不会并进代码块");
}
