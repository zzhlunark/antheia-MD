//! 程序自带的图像：标志（窗口图标）、欢迎页的花体字标。界面图标是矢量的，见 `shell::look::icon`。

use std::sync::OnceLock;

use cpui::Bitmap;

const LOGO: &[u8] = include_bytes!("../../assets/logo.png");

/// 标志位图（解码一次）。
pub fn logo() -> Option<&'static Bitmap> {
    static CELL: OnceLock<Option<Bitmap>> = OnceLock::new();
    CELL.get_or_init(|| Bitmap::from_png(LOGO).ok()).as_ref()
}

/// 欢迎页的花体字标「Antheia」：灰度遮罩，按主题色着色。
///
/// 字形取自 Great Vibes（SIL OFL 1.1，见 assets/wordmark-GreatVibes-OFL.txt），预先渲成 3 倍大小的
/// 遮罩，不随程序带字体文件。
const WORDMARK: &[u8] = include_bytes!("../../assets/wordmark.png");

/// 着成 `rgb` 色、高 `px` 物理像素的字标（同一颜色、大小只做一次）。在这里按实际大小缩好，
/// 画的时候一比一贴上去，不靠绘制时缩放（大图直接缩小会起颗粒）。
pub fn wordmark(rgb: [u8; 3], px: u32) -> Option<Bitmap> {
    use std::sync::Mutex;
    static MASK: OnceLock<Option<image::GrayImage>> = OnceLock::new();
    // 欢迎页和设置的「关于」可能同时在画，各要一种大小：留几份，免得每帧重新缩放。
    static TINTED: Mutex<Vec<([u8; 3], u32, Bitmap)>> = Mutex::new(Vec::new());
    let mut cache = TINTED.lock().ok()?;
    if let Some((.., b)) = cache.iter().find(|(c, h, _)| *c == rgb && *h == px) {
        return Some(b.clone());
    }
    let mask = MASK.get_or_init(|| image::load_from_memory(WORDMARK).ok().map(|i| i.to_luma8())).as_ref()?;
    let w = (px as f32 * mask.width() as f32 / mask.height() as f32).round() as u32;
    let small = image::imageops::resize(mask, w.max(1), px.max(1), image::imageops::FilterType::Lanczos3);
    let rgba: Vec<u8> = small.pixels().flat_map(|p| [rgb[0], rgb[1], rgb[2], p.0[0]]).collect();
    let bitmap = Bitmap::from_rgba(small.width(), small.height(), rgba)?;
    if cache.len() >= 4 {
        cache.remove(0);
    }
    cache.push((rgb, px, bitmap.clone()));
    Some(bitmap)
}

/// 字标的宽高比（宽 / 高）。
pub fn wordmark_aspect() -> f32 {
    682.0 / 260.0
}
