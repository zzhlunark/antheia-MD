//! 列表编辑回归测试：共用构造器与按主题分的子模块。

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

mod empty_items;
mod insert_table;
mod nested_lists;
mod newline_carry;
mod newline_markers;
