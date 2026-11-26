//! 剪贴板复制 / 粘贴转换的单元测试。

use super::*;
use antheia_layout::LayoutParams;

/// 只需要一个 Document —— 不需要真的起 App
fn ed(text: &str, caret: usize) -> Document {
    let mut d = Document::new(text, LayoutParams::default());
    d.set_selection_raw(Selection::caret(caret.min(d.len())));
    d
}

fn clip(text: &str, caret: usize) -> String {
    clipboard_text(&ed(text, caret))
}

fn clip_sel(text: &str, anchor: usize, head: usize) -> String {
    let mut d = Document::new(text, LayoutParams::default());
    d.set_selection_raw(Selection { anchor, head });
    clipboard_text(&d)
}

/// 有选区 → 复制选区原文
#[test]
fn copy_takes_the_selection_verbatim() {
    assert_eq!(clip_sel("hello world", 0, 5), "hello");
}

/// **复制的是 Markdown 源码，不是渲染后的样子** —— Typora 就是这样，
/// 粘到别处还是能编辑的 Markdown。
#[test]
fn copy_gives_source_not_rendered_text() {
    assert_eq!(
        clip_sel("**bold**", 0, 8),
        "**bold**",
        "要复制源码，星号不能丢"
    );
}

/// 没有选区 → 复制光标所在的整行（终端式行为，Typora 同款）
#[test]
fn copy_without_selection_takes_the_whole_line() {
    let text = "first\nsecond line\nthird";
    // 光标在第二行中间
    assert_eq!(clip(text, 9), "second line\n");
    // 光标正好在行首
    assert_eq!(clip(text, 6), "second line\n");
    // 光标在行尾（换行符之前）
    assert_eq!(clip(text, 17), "second line\n");
}

/// 光标在表格里且没有选区 → 复制**整张表**的源码。只复一行粘到
/// 别处连分隔行都没有，拼不成表 —— 用户报的「复制不完整表格」。
#[test]
fn copy_in_a_table_without_selection_takes_the_whole_table() {
    let table = "| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n";
    let text = format!("前言。\n\n{table}\n末段。\n");
    // 光标落在数据行 "2" 里
    let caret = text.find("| 2 |").unwrap() + 4;
    assert_eq!(clip(&text, caret), table, "要含表头与分隔行");
    // 光标在表头也一样
    let caret = text.find("乙").unwrap();
    assert_eq!(clip(&text, caret), table);
    // 表格外的普通行不受影响
    let caret = text.find("前言").unwrap();
    assert_eq!(clip(&text, caret), "前言。\n");
}

/// 中文与 emoji 的选区按**字节**切，不能切坏 UTF-8
#[test]
fn copy_handles_multibyte() {
    // 「你」= 3 字节，切出前 6 字节应为「你好」
    assert_eq!(clip_sel("你好世界", 0, 6), "你好");
    // emoji = 4 字节 / 2 个 UTF-16 unit
    assert_eq!(clip_sel("a😀b", 1, 5), "😀");
}

/// 空文档复制不应 panic
#[test]
fn copy_on_empty_document() {
    assert_eq!(clip("", 0), "\n");
}
