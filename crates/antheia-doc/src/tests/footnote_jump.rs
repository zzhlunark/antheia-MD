//! 脚注引用与定义之间的双向跳转。

use super::*;

#[test]
fn a_reference_jumps_to_its_definition() {
    let src = "正文引用[^1]在这里。\n\n[^1]: 脚注内容。\n";
    let d = Document::new(src, LayoutParams::default());
    let at = src.find("[^1]").unwrap() + 1; // 引用中间
    let target = d.footnote_jump_target(at).expect("引用应能跳");
    assert_eq!(
        &d.source()[target..target + 6],
        "[^1]: ",
        "跳转目标应是定义块起点"
    );
}

#[test]
fn a_definition_jumps_back_to_the_first_reference() {
    let src = "先引用[^note]。\n\n后文。\n\n[^note]: 定义。\n";
    let d = Document::new(src, LayoutParams::default());
    let def_at = src.find("[^note]:").unwrap() + 2;
    let target = d.footnote_jump_target(def_at).expect("定义应能跳回正文");
    assert_eq!(target, src.find("[^note]").unwrap(), "应跳回正文第一个引用");
}

#[test]
fn non_footnote_positions_return_none() {
    let src = "没有脚注的普通正文。\n";
    let d = Document::new(src, LayoutParams::default());
    assert_eq!(d.footnote_jump_target(3), None);
}
