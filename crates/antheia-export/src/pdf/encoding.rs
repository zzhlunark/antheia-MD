//! PDF 文字码与字体轮廓映射。

use std::collections::HashMap;

use ttf_parser::{Face, GlyphId, Tag};

use super::file::FontKind;

pub(crate) struct Encoding<'a> {
    pub(crate) codes: HashMap<char, u16>,
    pub(crate) used: Vec<(u16, u16, char)>,
    pub(crate) cff_data: Option<&'a [u8]>,
    cff: Option<ttf_parser::cff::Table<'a>>,
}

impl<'a> Encoding<'a> {
    pub(crate) fn new(face: &Face<'a>) -> Option<Self> {
        let cff = face.tables().glyf.is_none().then_some(face.tables().cff).flatten();
        let cff_data = if let Some(cff) = cff {
            cff.glyph_cid(GlyphId(0))?;
            Some(face.raw_face().table(Tag::from_bytes(b"CFF "))?)
        } else if face.tables().glyf.is_some() {
            None
        } else {
            return None;
        };
        Some(Self { codes: HashMap::new(), used: Vec::new(), cff_data, cff })
    }

    pub(crate) fn take(&mut self, face: &Face<'_>, text: &str) {
        for character in text.chars() {
            self.codes.entry(character).or_insert_with(|| {
                let gid = face.glyph_index(character).unwrap_or(GlyphId(0));
                let code = self.cff.and_then(|cff| cff.glyph_cid(gid)).unwrap_or(gid.0);
                self.used.push((code, gid.0, character));
                code
            });
        }
    }

    pub(crate) fn kind(&self) -> FontKind {
        if self.cff.is_some() { FontKind::Cff } else { FontKind::TrueType }
    }
}
