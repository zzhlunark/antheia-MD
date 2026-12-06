//! 位图生成：本地图片解码、远程字节解码、SVG（公式 / Mermaid）栅格化。

use super::*;

pub(super) fn render(key: &Key) -> Result<Arc<Bitmap>, String> {
    let (rgba, scale) = match &key.source {
        Source::Math(latex) => {
            let svg = antheia_math::render_svg(
                latex,
                f32::from_bits(key.font_size) as f64 * 1.25,
                key.color,
            )?;
            raster_svg(&svg, key.width)?
        }
        Source::Mermaid(source) => {
            #[cfg(feature = "mermaid")]
            {
                if source.len() > 64 * 1024 {
                    return Err("Diagram exceeds 64 KiB".into());
                }
                let theme = if key.dark { "dark" } else { "default" };
                let source = format!(
                    "---\nconfig:\n  theme: {theme}\n  htmlLabels: false\n  flowchart:\n    htmlLabels: false\n---\n{source}"
                );
                let control = merman::OperationControl::new()
                    .with_deadline(std::time::Duration::from_secs(2));
                let output = merman::Renderer::new()
                    .render(merman::RenderRequest::svg(
                        &source,
                        control,
                        merman::SvgRequest::default(),
                    ))
                    .map_err(|e| e.to_string())?;
                let merman::RenderOutput::Svg(Some(output)) = output else {
                    return Err("No diagram".into());
                };
                raster_svg(output.svg(), key.width)?
            }
            #[cfg(not(feature = "mermaid"))]
            {
                let _ = source;
                return Err("Mermaid feature is disabled".into());
            }
        }
        Source::Image(path) => {
            let bytes =
                antheia_io::read_asset(path, 32 * 1024 * 1024).map_err(|e| e.to_string())?;
            decode_raster(&bytes, key.width)?
        }
        Source::Svg(path) => {
            let svg = antheia_io::read_asset(path, 8 * 1024 * 1024).map_err(|e| e.to_string())?;
            let svg = String::from_utf8(svg).map_err(|e| e.to_string())?;
            raster_svg(&svg, key.width)?
        }
        // 远程图片不走这里：它的字节在下载任务里拿，解码走 `decode_remote`。
        // `render()` 只处理「源码即字节来源」的本地媒体。
        Source::RemoteUrl(_) => unreachable!("remote images are fetched in request_visible_media"),
    };
    Ok(into_bitmap(rgba, scale))
}

/// 远程图片的解码：按**内容**（不是 URL 后缀）走位图或 SVG 光栅化。
pub(crate) fn decode_remote(bytes: &[u8], width: u32) -> Result<Arc<Bitmap>, String> {
    if crate::http::looks_like_svg(bytes) {
        let svg = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
        let (rgba, scale) = raster_svg(svg, width)?;
        Ok(into_bitmap(rgba, scale))
    } else {
        let (rgba, scale) = decode_raster(bytes, width)?;
        Ok(into_bitmap(rgba, scale))
    }
}

/// 测试专用：直接从字节解码（给 `--ignored` 的真网冒烟用，
/// 绕开「必须在编辑器里可见」这一层）。
#[cfg(test)]
pub(crate) fn test_decode_remote(bytes: &[u8], width: u32) -> Result<Arc<Bitmap>, String> {
    decode_remote(bytes, width)
}

/// 位图解码，与本地图片同一套限制（尺寸/内存上限 + 缩略到目标宽）。
pub(crate) fn decode_raster(bytes: &[u8], width: u32) -> Result<(image::RgbaImage, f32), String> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(|e| e.to_string())?;
    Ok((image.thumbnail(width, MAX_SIDE).to_rgba8(), 1.0))
}

/// RGBA → BGRA + 打包成可绘制的 `Bitmap`。渲染路径的公共收尾。
pub(crate) fn into_bitmap(mut rgba: image::RgbaImage, scale: f32) -> Arc<Bitmap> {
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let (width, height) = rgba.dimensions();
    let bytes = rgba.len();
    Arc::new(Bitmap {
        image: Arc::new(RenderImage::new([image::Frame::new(rgba)])),
        width: width as f32 / scale,
        height: height as f32 / scale,
        bytes,
    })
}

pub(crate) fn raster_svg(svg: &str, max_width: u32) -> Result<(image::RgbaImage, f32), String> {
    static FONTS: OnceLock<Arc<resvg::usvg::fontdb::Database>> = OnceLock::new();
    let options = resvg::usvg::Options {
        fontdb: FONTS
            .get_or_init(|| {
                let mut db = resvg::usvg::fontdb::Database::new();
                db.load_system_fonts();
                Arc::new(db)
            })
            .clone(),
        ..Default::default()
    };
    let tree = resvg::usvg::Tree::from_str(svg, &options).map_err(|e| e.to_string())?;
    let size = tree.size();
    let scale = (max_width as f32 * 2.0 / size.width())
        .min(MAX_SIDE as f32 / size.width())
        .min(MAX_SIDE as f32 / size.height())
        .min(2.0);
    let width = (size.width() * scale).ceil().max(1.0) as u32;
    let height = (size.height() * scale).ceil().max(1.0) as u32;
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err("Rendered media is too large".into());
    }
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(width, height).ok_or("Image allocation failed")?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let mut bytes = pixmap.take();
    // tiny-skia 的 RGBA 已预乘 alpha；GPUI 的图片通道接收未预乘 BGRA。
    for pixel in bytes.chunks_exact_mut(4) {
        let alpha = pixel[3] as u32;
        if alpha > 0 {
            for c in &mut pixel[..3] {
                *c = ((*c as u32 * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    let image = image::RgbaImage::from_raw(width, height, bytes).ok_or("Invalid image buffer")?;
    Ok((image, scale))
}
