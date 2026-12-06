//! 字形测量：排版经这里向 cpui 的文字系统问字宽、度量与墨迹。
//!
//! 逐字落位：每个字的前进宽度就是绘制时笔位前进的距离，光标、选区、命中与屏幕像素一致。
//! 字形与宽度由 cpui 缓存，这里不再另存一份。

use antheia_engine::typeset::{Faux, FontKind, Measure, Metrics};
use cpui::FontSystem;

use crate::fonts::Fonts;

/// 排版用的测量器。
pub struct CpuiMeasure<'a> {
    /// 文字系统。
    pub fonts: &'a FontSystem,
}

impl Measure for CpuiMeasure<'_> {
    fn metrics(&self, kind: FontKind, size: f32) -> Metrics {
        let m = self.fonts.metrics(Fonts::font(kind, Faux::default(), size));
        Metrics { ascent: m.ascent, descent: m.descent, cell: m.cell, x_height: m.x_height, cap_height: m.cap_height }
    }

    fn measure_faux(&mut self, kind: FontKind, faux: Faux, size: f32, text: &str) -> f32 {
        let font = Fonts::font(kind, faux, size);
        text.chars().filter(|c| !matches!(c, '\n' | '\r')).map(|c| self.fonts.advance(font, c)).sum()
    }

    fn advance_faux(&mut self, kind: FontKind, faux: Faux, size: f32, c: char) -> f32 {
        if matches!(c, '\n' | '\r') {
            return 0.0;
        }
        self.fonts.advance(Fonts::font(kind, faux, size), c)
    }

    fn ink(&mut self, kind: FontKind, faux: Faux, size: f32, c: char) -> Option<(f32, f32)> {
        if c.is_whitespace() {
            return None;
        }
        self.fonts.ink(Fonts::font(kind, faux, size), c)
    }
}
