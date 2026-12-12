//! 引擎的端到端测试：用确定的假字宽代替真实字体。

mod boundaries;
mod block_commands;
mod commands;
mod editing;
mod geometry;
mod ime;
mod keys;
mod links;
mod media;
mod preview;
mod props;
mod review;
mod stops;
mod structure;
mod table_caret;
mod typing;

use crate::*;
use antheia_typeset::{Faux, FontKind, Measure, Metrics};

/// 假字宽：拉丁字母半个字号宽，中日韩字一个字号宽。
pub(crate) struct Fake;

fn wide(c: char) -> bool {
    ('\u{2E80}'..='\u{9FFF}').contains(&c) || ('\u{FF00}'..='\u{FFEF}').contains(&c)
}

impl Measure for Fake {
    fn metrics(&self, _: FontKind, size: f32) -> Metrics {
        Metrics { ascent: size * 0.8, descent: size * 0.2, cell: size * 0.5, x_height: size * 0.5, cap_height: size * 0.7 }
    }
    fn measure_faux(&mut self, kind: FontKind, faux: Faux, size: f32, text: &str) -> f32 {
        text.chars().map(|c| self.advance_faux(kind, faux, size, c)).sum()
    }
    fn advance_faux(&mut self, _: FontKind, _: Faux, size: f32, c: char) -> f32 {
        if c == '\n' { 0.0 } else if wide(c) { size } else { size * 0.5 }
    }
    fn ink(&mut self, _: FontKind, _: Faux, size: f32, c: char) -> Option<(f32, f32)> {
        (!c.is_whitespace()).then_some((size * 0.7, size * 0.1))
    }
}

/// 打开 `text`，光标放在 `caret`，排版一次。
pub(crate) fn open(text: &str, caret: usize) -> Engine {
    let mut e = Engine::new(text, None);
    e.set_selection(text::Selection::caret(caret));
    e.layout(Key::default(), &Theme::light(), &mut Fake);
    e
}

pub(crate) fn relayout(e: &mut Engine) {
    e.layout(Key::default(), &Theme::light(), &mut Fake);
}

/// 打开 `doc`：`‸` 标出光标，`«…»` 标出选区。
pub(crate) fn at(doc: &str) -> Engine {
    let (raw, sel) = match (doc.find('«'), doc.find('»')) {
        (Some(a), Some(b)) => (doc.replace(['«', '»'], ""), text::Selection::new(a, b - '«'.len_utf8())),
        _ => {
            let a = doc.find('‸').expect("要标出光标");
            (doc.replace('‸', ""), text::Selection::caret(a))
        }
    };
    let mut e = open(&raw, 0);
    e.set_selection(sel);
    relayout(&mut e);
    e
}

/// 当前正文，光标处插入 `‸`。
pub(crate) fn shown(e: &Engine) -> String {
    let mut t = e.buffer().text().to_string();
    t.insert(e.buffer().selection().head, '‸');
    t
}
