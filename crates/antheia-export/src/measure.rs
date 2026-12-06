//! 按 TrueType 字体量字宽；没有字体时按常见比例估算（拉丁字母半角、中日韩全角）。

use std::collections::HashMap;

use antheia_engine::typeset::{Faux, FontKind, Measure, Metrics};
use ttf_parser::Face;

pub(crate) struct FontMeasure<'a> {
    face: Option<Face<'a>>,
    upem: f32,
    /// 每个字的前进宽度（em）。
    em: HashMap<char, f32>,
}

impl<'a> FontMeasure<'a> {
    pub(crate) fn new(face: Option<Face<'a>>) -> Self {
        let upem = face.as_ref().map_or(1000.0, |f| f32::from(f.units_per_em()));
        FontMeasure { face, upem, em: HashMap::new() }
    }

    fn em(&mut self, c: char) -> f32 {
        if let Some(&w) = self.em.get(&c) {
            return w;
        }
        let guess = if c.is_ascii() { 0.55 } else if wide(c) { 1.0 } else { 0.6 };
        let w = self
            .face
            .as_ref()
            .and_then(|f| f.glyph_index(c).and_then(|g| f.glyph_hor_advance(g)))
            .map_or(guess, |a| f32::from(a) / self.upem);
        self.em.insert(c, w);
        w
    }
}

fn wide(c: char) -> bool {
    matches!(c as u32, 0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6)
}

impl Measure for FontMeasure<'_> {
    fn metrics(&self, _kind: FontKind, size: f32) -> Metrics {
        let Some(f) = &self.face else {
            return Metrics { ascent: size * 0.8, descent: size * 0.2, cell: size * 0.55, x_height: size * 0.5, cap_height: size * 0.7 };
        };
        let k = size / self.upem;
        let adv = |c| f.glyph_index(c).and_then(|g| f.glyph_hor_advance(g)).map_or(self.upem * 0.55, f32::from);
        Metrics {
            ascent: f32::from(f.ascender()) * k,
            descent: -f32::from(f.descender()) * k,
            cell: adv('0') * k,
            x_height: f.x_height().map_or(size * 0.5, |h| f32::from(h) * k),
            cap_height: f.capital_height().map_or(size * 0.7, |h| f32::from(h) * k),
        }
    }

    fn measure_faux(&mut self, _kind: FontKind, _faux: Faux, size: f32, text: &str) -> f32 {
        text.chars().map(|c| self.em(c)).sum::<f32>() * size
    }

    fn advance_faux(&mut self, _kind: FontKind, _faux: Faux, size: f32, c: char) -> f32 {
        self.em(c) * size
    }

    fn ink(&mut self, _kind: FontKind, _faux: Faux, size: f32, c: char) -> Option<(f32, f32)> {
        if c.is_whitespace() {
            return None;
        }
        let k = size / self.upem;
        match &self.face {
            Some(f) => {
                let b = f.glyph_bounding_box(f.glyph_index(c)?)?;
                Some((f32::from(b.y_max) * k, -f32::from(b.y_min) * k))
            }
            None => Some((size * 0.7, size * 0.05)),
        }
    }
}
