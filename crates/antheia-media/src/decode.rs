//! 解码：按内容判断 SVG 还是位图。

use std::io::Cursor;
use std::sync::{Arc, OnceLock};

use crate::MAX_SIDE;

/// 解码结果。
pub struct Decoded {
    /// 未预乘的 RGBA 像素。
    pub rgba: image::RgbaImage,
    /// 每逻辑像素的像素数（SVG 按 2 倍光栅化以保证高分屏清晰，位图为 1）。
    pub density: u32,
}

/// 按内容解码一段字节。
pub fn decode_bytes(bytes: &[u8]) -> Result<Decoded, String> {
    if looks_like_svg(bytes) {
        let svg = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
        return raster_svg(svg);
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().map_err(|e| e.to_string())?;
    let img = if img.width() > MAX_SIDE || img.height() > MAX_SIDE { img.thumbnail(MAX_SIDE, MAX_SIDE) } else { img };
    Ok(Decoded { rgba: img.to_rgba8(), density: 1 })
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(512)];
    let head = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
    let trimmed: &[u8] = &head[head.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(0)..];
    trimmed.starts_with(b"<svg") || (trimmed.starts_with(b"<?xml") && head.windows(4).any(|w| w == b"<svg"))
}

/// SVG 按 2 倍光栅化（单边不超过上限），转成未预乘 RGBA。
fn raster_svg(svg: &str) -> Result<Decoded, String> {
    static FONTS: OnceLock<Arc<resvg::usvg::fontdb::Database>> = OnceLock::new();
    let fontdb = FONTS
        .get_or_init(|| {
            let mut db = resvg::usvg::fontdb::Database::new();
            db.load_system_fonts();
            Arc::new(db)
        })
        .clone();
    let options = resvg::usvg::Options { fontdb, ..Default::default() };
    let tree = resvg::usvg::Tree::from_str(svg, &options).map_err(|e| e.to_string())?;
    let size = tree.size();
    let scale = 2.0f32.min(MAX_SIDE as f32 / size.width()).min(MAX_SIDE as f32 / size.height());
    let (w, h) = ((size.width() * scale).ceil().max(1.0) as u32, (size.height() * scale).ceil().max(1.0) as u32);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h).ok_or("图片内存分配失败")?;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    let mut bytes = pixmap.take();
    for p in bytes.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    let rgba = image::RgbaImage::from_raw(w, h, bytes).ok_or("图片缓冲无效")?;
    Ok(Decoded { rgba, density: scale.round().max(1.0) as u32 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_png_and_svg() {
        let mut png = Vec::new();
        image::RgbaImage::new(3, 2).write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let d = decode_bytes(&png).unwrap();
        assert_eq!(d.rgba.dimensions(), (3, 2));
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="5"><rect width="10" height="5" fill="red"/></svg>"#;
        let d = decode_bytes(svg).unwrap();
        assert_eq!((d.rgba.width(), d.density), (20, 2));
    }
}
