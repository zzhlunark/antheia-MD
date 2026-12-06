//! 按 Windows 输入法的真实消息顺序回放。
use super::*;
use crate::{Ime, Typing};

const T: Typing = Typing { auto_pair: true, smart_punct: false };

fn typed(e: &mut Engine, ime: &mut Ime, pinyin: &[&str]) {
    for p in pinyin {
        ime.set_marked(e, None, p, Some(p.len()..p.len()));
    }
}

#[test]
fn result_string_replaces_pinyin() {
    let mut e = open("前", 3);
    let mut ime = Ime::default();
    typed(&mut e, &mut ime, &["z", "zi", "zi'm", "zi'mu"]);
    assert_eq!(e.buffer().text(), "前zi'mu");
    ime.commit(&mut e, None, "字母", T);
    ime.unmark(&e);
    assert_eq!(e.buffer().text(), "前字母");
    assert_eq!(e.buffer().selection().head, "前字母".len());
}

#[test]
fn per_char_wm_char_replaces_pinyin() {
    // 组字串置空的消息被丢弃，上屏文字逐字经 WM_CHAR 到达，最后才结束组字。
    let mut e = open("", 0);
    let mut ime = Ime::default();
    typed(&mut e, &mut ime, &["zi'mu"]);
    ime.commit(&mut e, None, "字", T);
    ime.commit(&mut e, None, "母", T);
    ime.unmark(&e);
    assert_eq!(e.buffer().text(), "字母");
}

#[test]
fn end_composition_before_result() {
    let mut e = open("", 0);
    let mut ime = Ime::default();
    typed(&mut e, &mut ime, &["shang'ping"]);
    ime.unmark(&e);
    ime.commit(&mut e, None, "上屏", T);
    assert_eq!(e.buffer().text(), "上屏");
}

#[test]
fn empty_composition_then_result() {
    let mut e = open("", 0);
    let mut ime = Ime::default();
    typed(&mut e, &mut ime, &["ni'hao"]);
    ime.set_marked(&mut e, None, "", None);
    ime.commit(&mut e, None, "你好", T);
    ime.unmark(&e);
    assert_eq!(e.buffer().text(), "你好");
}

#[test]
fn enter_commits_letters_as_is() {
    // 回车上屏字母：输入法不发上屏文字，或发同样的字母。之后继续打字不能吃掉它。
    let mut e = open("", 0);
    let mut ime = Ime::default();
    typed(&mut e, &mut ime, &["world"]);
    ime.unmark(&e);
    ime.forget(); // 下一次按键
    ime.commit(&mut e, None, " ", T);
    assert_eq!(e.buffer().text(), "world ");

    let mut e = open("", 0);
    let mut ime = Ime::default();
    typed(&mut e, &mut ime, &["world"]);
    ime.commit(&mut e, None, "world", T);
    ime.unmark(&e);
    assert_eq!(e.buffer().text(), "world");
}

#[test]
fn new_composition_after_letters_keeps_them() {
    let mut e = open("", 0);
    let mut ime = Ime::default();
    typed(&mut e, &mut ime, &["world"]);
    ime.unmark(&e);
    typed(&mut e, &mut ime, &["h"]);
    ime.commit(&mut e, None, "好", T);
    assert_eq!(e.buffer().text(), "world好");
}

#[test]
fn escape_cancels_composition() {
    let mut e = open("a", 1);
    let mut ime = Ime::default();
    typed(&mut e, &mut ime, &["xyz"]);
    ime.set_marked(&mut e, None, "", None);
    ime.unmark(&e);
    assert_eq!(e.buffer().text(), "a");
}

#[test]
fn composing_on_phantom_paragraph_makes_it_real() {
    let t = "1. 你好\n2. \n3. 你好";
    let mut e = open(t, t.find("2. ").unwrap() + 3);
    e.enter(false);
    assert!(e.phantom().is_some());
    let mut ime = crate::Ime::default();
    ime.set_marked(&mut e, None, "ni", None);
    ime.set_marked(&mut e, None, "nih", None);
    ime.commit(&mut e, None, "你好", crate::Typing::default());
    assert_eq!(e.buffer().text(), "1. 你好\n\n你好\n\n3. 你好");
}
