//! 找系统里能嵌进 PDF 的中文 TrueType 或 CID-keyed CFF 字体。

use std::path::{Path, PathBuf};

pub(crate) struct FontData {
    pub(crate) bytes: Vec<u8>,
    pub(crate) face_index: u32,
}

/// 按平台顺序找第一个带 PDF 可嵌入轮廓且覆盖常用中文的字体。
pub(crate) fn find_cjk_font() -> Option<FontData> {
    if let Some(bytes) =
        std::env::var_os("ANTHEIA_PDF_FONT").and_then(|path| std::fs::read(path).ok())
    {
        return Some(FontData {
            bytes,
            face_index: 0,
        });
    }
    #[cfg(target_os = "linux")]
    if let Some(font) = find_linux_cjk_font() {
        return Some(font);
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        let fonts = Path::new(&windir).join("Fonts");
        for name in [
            "simhei.ttf",
            "Deng.ttf",
            "simkai.ttf",
            "simfang.ttf",
            "msyh.ttf",
        ] {
            candidates.push(fonts.join(name));
        }
    }
    #[cfg(target_os = "macos")]
    for path in [
        "/System/Library/Fonts/Supplemental/Songti.ttc",
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
        "/Library/Fonts/Arial Unicode.ttf",
    ] {
        candidates.push(PathBuf::from(path));
    }
    #[cfg(target_os = "linux")]
    for path in [
        "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
        "/usr/share/fonts/truetype/arphic/uming.ttc",
    ] {
        candidates.push(PathBuf::from(path));
    }

    let mut collection_fallback = None;
    for path in candidates {
        if let Some((single_face, font)) = read_cjk_face(&path, 0) {
            if single_face {
                return Some(font);
            }
            collection_fallback.get_or_insert(font);
        }
    }
    collection_fallback
}

#[cfg(target_os = "linux")]
fn find_linux_cjk_font() -> Option<FontData> {
    let config = fontconfig::Fontconfig::new()?;
    let mut pattern = fontconfig::Pattern::new(&config).ok()?;
    pattern
        .add_string(
            fontconfig::FC_FAMILY,
            &std::ffi::CString::new("sans-serif").ok()?,
        )
        .ok()?;
    let mut charset = fontconfig::CharSet::new(&config).ok()?;
    for character in "中文字符简体国".chars() {
        charset.add_char(character).ok()?;
    }
    pattern.add_charset(charset).ok()?;
    let fonts = pattern.sort_fonts(fontconfig::UnicodeCoverage::Trim).ok()?;

    // Fontconfig can return several faces from one TTC. Filter by face metadata first,
    // then load each font file once and check every requested face.
    let mut candidates: Vec<(PathBuf, Vec<(u32, fontconfig::FontFormat)>)> = Vec::new();
    for font in fonts.iter() {
        let (Ok(filename), Ok(index), Ok(format)) =
            (font.filename(), font.face_index(), font.format())
        else {
            continue;
        };
        if !matches!(
            format,
            fontconfig::FontFormat::TrueType | fontconfig::FontFormat::CFF
        ) {
            continue;
        }
        let Ok(index) = u32::try_from(index) else {
            continue;
        };
        let path = PathBuf::from(filename);
        if let Some((_, faces)) = candidates
            .iter_mut()
            .find(|(candidate, _)| candidate == &path)
        {
            faces.push((index, format));
        } else {
            candidates.push((path, vec![(index, format)]));
        }
    }

    for (path, faces) in candidates {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        for (index, format) in faces {
            let Some(face) = supported_face(&bytes, index, &format) else {
                continue;
            };
            if covers_chinese(&face) {
                return Some(FontData {
                    bytes,
                    face_index: index,
                });
            }
        }
    }
    None
}

fn read_cjk_face(path: &Path, index: u32) -> Option<(bool, FontData)> {
    let bytes = std::fs::read(path).ok()?;
    let face = ttf_parser::Face::parse(&bytes, index).ok()?;
    if !supports_pdf_outline(&face) || !covers_chinese(&face) {
        return None;
    }
    let single_face = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("ttf") || extension.eq_ignore_ascii_case("otf")
        });
    Some((
        single_face,
        FontData {
            bytes,
            face_index: index,
        },
    ))
}

#[cfg(target_os = "linux")]
fn supported_face<'a>(
    bytes: &'a [u8],
    index: u32,
    format: &fontconfig::FontFormat,
) -> Option<ttf_parser::Face<'a>> {
    let face = ttf_parser::Face::parse(bytes, index).ok()?;
    let matches_format = match format {
        fontconfig::FontFormat::TrueType => face.tables().glyf.is_some(),
        fontconfig::FontFormat::CFF => is_cid_cff(&face),
        _ => false,
    };
    matches_format.then_some(face)
}

fn supports_pdf_outline(face: &ttf_parser::Face<'_>) -> bool {
    face.tables().glyf.is_some() || is_cid_cff(face)
}

fn is_cid_cff(face: &ttf_parser::Face<'_>) -> bool {
    face.tables()
        .cff
        .as_ref()
        .is_some_and(|cff| cff.glyph_cid(ttf_parser::GlyphId(0)).is_some())
}

fn covers_chinese(face: &ttf_parser::Face<'_>) -> bool {
    "中文标题正文。"
        .chars()
        .all(|character| face.glyph_index(character).is_some())
}
