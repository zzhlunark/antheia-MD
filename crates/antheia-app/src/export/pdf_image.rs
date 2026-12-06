//! PDF 位图嵌入：解码、缩放、透明合成、路径解析与 deflate。

// ═══════════════════════════════════════════════════════════════
//  PDF 导出（CIDFontType2 + Identity-H，内嵌系统 CJK TrueType）
// ═══════════════════════════════════════════════════════════════

// ── 位图嵌入（PDF Image XObject）────────────────────────────────
//
// ## 为什么自己解像素、不用 `image` 的编码器
//
// PDF 的 Image XObject 要的是**原始像素** + `/ColorSpace` + `/BitsPerComponent`，
// 或者一段可解压的流。把解码后的 RGB 直接塞进去（`/FlateDecode` 都不用）
// 是最短的一条路：不引新依赖、不依赖压缩后端、任何阅读器都能读。
//
// 代价是**文件变大**：一张 1200×800 的照片，原始 RGB 是 2.8MB。
// 所以下面做了两道收口（`PDF_IMAGE_MAX_PX` 与降采样），
// 把「导出体积」按在可接受的范围内 —— 见两个常量的注释。

/// 单张图**解码后**允许的最大边长（像素）。
///
/// 超过就等比缩小。这不是为了好看，是为了**文件大小**：
/// 一张 4000px 的手机照片按原始 RGB 塞进 PDF 是 48MB，
/// 而它在纸面上最多也就占 483pt（A4 内容宽）—— 按 300dpi 算
/// 只需要 2000px。取 1600 是「屏幕阅读清晰、文件不失控」的折中。
pub(crate) const PDF_IMAGE_MAX_PX: u32 = 1600;

/// 单张图在 PDF 里的最大显示宽度占比以外的**总像素**上限。
///
/// 再上一道保险：即使边长没超，一张 1600×1600 的图也是 7.7MB 原始数据。
/// 超过这个总像素数就继续缩 —— 保证单张图不会把文件撑到几十 MB。
pub(crate) const PDF_IMAGE_MAX_TOTAL_PX: u64 = 1600 * 1600;

/// 一张已解码、准备写进 PDF 的图。
pub(crate) struct PdfImage {
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// RGB8，`width * height * 3` 字节
    pub(crate) rgb: Vec<u8>,
}

impl PdfImage {
    /// 按比例算它在给定可用宽度下的显示尺寸（pt）。
    ///
    /// 不放大：小图（比如 64×64 的图标）在纸面上等比放大只会糊，
    /// 保持原始点数是更稳的选择。
    pub(crate) fn display_size(&self, max_w: f32) -> (f32, f32) {
        let w = self.width as f32;
        let h = self.height as f32;
        if w <= 0.0 || h <= 0.0 {
            return (0.0, 0.0);
        }
        // 一个 PDF 点当作一个像素（96dpi 观感下最接近屏幕上看到的大小）
        if w <= max_w {
            (w, h)
        } else {
            let k = max_w / w;
            (max_w, h * k)
        }
    }
}

/// 把任意 `image::DynamicImage` 转成 RGB8，并按上限等比缩小。
///
/// 统一转 RGB8 是因为 PDF 的 `/DeviceRGB` 最通用：灰度、调色板、
/// 带 alpha 的图各写一套 `/ColorSpace` 只会让代码分叉，
/// 而 alpha 在 PDF 里还要额外的 `/SMask` 对象 —— 笔者的取舍是
/// **先把图放进去**，透明通道按背景色合成（见 `flatten_alpha`）。
pub(crate) fn to_pdf_image(img: image::DynamicImage) -> PdfImage {
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return PdfImage {
            width: 0,
            height: 0,
            rgb: Vec::new(),
        };
    }
    // ① 先按边长收口
    let mut img = if w > PDF_IMAGE_MAX_PX || h > PDF_IMAGE_MAX_PX {
        let k = (PDF_IMAGE_MAX_PX as f32 / w.max(h) as f32).min(1.0);
        let nw = ((w as f32 * k).round() as u32).max(1);
        let nh = ((h as f32 * k).round() as u32).max(1);
        img.resize_exact(nw, nh, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    // ② 再按总像素收口（1600×900 这类宽图边长没过，但面积已经很大）
    let (w2, h2) = (img.width(), img.height());
    if u64::from(w2) * u64::from(h2) > PDF_IMAGE_MAX_TOTAL_PX {
        let k = (PDF_IMAGE_MAX_TOTAL_PX as f64 / (u64::from(w2) * u64::from(h2)) as f64).sqrt();
        let nw = ((w2 as f64 * k).round() as u32).max(1);
        let nh = ((h2 as f64 * k).round() as u32).max(1);
        img = img.resize_exact(nw, nh, image::imageops::FilterType::Triangle);
    }

    let rgb = flatten_alpha(img.to_rgba8());
    PdfImage {
        width: img.width(),
        height: img.height(),
        rgb,
    }
}

/// RGBA → RGB，把透明像素**按白底合成**。
///
/// 深色主题下文档背景是深色，但 PDF 是给纸面/白底看的，
/// 所以用白底。不合成（直接丢 alpha）的话，透明区域会变成黑块 ——
/// 而带透明背景的 PNG（截图、logo）恰恰最常见。
pub(crate) fn flatten_alpha(rgba: image::RgbaImage) -> Vec<u8> {
    let mut out = Vec::with_capacity((rgba.width() * rgba.height() * 3) as usize);
    for px in rgba.pixels() {
        let [r, g, b, a] = px.0;
        if a == 255 {
            out.extend_from_slice(&[r, g, b]);
        } else if a == 0 {
            out.extend_from_slice(&[255, 255, 255]);
        } else {
            let af = f32::from(a) / 255.0;
            let mix = |c: u8| (f32::from(c) * af + 255.0 * (1.0 - af)).round() as u8;
            out.extend_from_slice(&[mix(r), mix(g), mix(b)]);
        }
    }
    out
}

/// 读一个图片文件并解码成 `PdfImage`。
///
/// SVG 走 resvg 光栅化（与编辑器里预览用的是同一条路，
/// 见 `media::raster_svg`），位图走 `image`。
pub(crate) fn load_pdf_image(path: &std::path::Path) -> Option<PdfImage> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if ext == "svg" {
        // SVG 必须先光栅化 —— PDF 的 Image XObject 只认像素。
        // 用 2 倍宽度光栅化，纸面放大时不至于太糊。
        let text = std::fs::read_to_string(path).ok()?;
        let (rgba, _) = crate::media::raster_svg(&text, PDF_IMAGE_MAX_PX).ok()?;
        let img = image::DynamicImage::ImageRgba8(rgba);
        return Some(to_pdf_image(img));
    }
    // `ImageReader` 靠**内容**判断格式，不靠后缀 ——
    // `.jpg` 里其实是 PNG 的文件很常见，按后缀猜会解不开。
    let bytes = std::fs::read(path).ok()?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()?;
    // 与预览同款的上限，挡住「图片炸弹」（解压后几十 GB 的畸形文件）
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    Some(to_pdf_image(img))
}

/// 把 Markdown 里的图片地址解析成**文件路径**。
///
/// 只处理本地相对/绝对路径；`http(s):`、`data:` 一律返回 `None`
/// （PDF 导出是同步的，不能为了导出去拉网络）。
pub(crate) fn resolve_image_path(base: &std::path::Path, src: &str) -> Option<std::path::PathBuf> {
    let s = src.trim();
    if s.is_empty() || s.starts_with("http://") || s.starts_with("https://") || s.starts_with("data:") {
        return None;
    }
    // 解码 %20 这类转义：Markdown 里带空格的路径常常写成 `my%20pic.png`
    let decoded = percent_decode(s);
    let p = std::path::Path::new(&decoded);
    if p.is_absolute() {
        Some(p.to_path_buf())
    } else {
        Some(base.join(p))
    }
}

/// 最小化的百分号解码。只处理 `%XX`，非法序列原样保留。
///
/// 不引 `percent-encoding`：这里只有一条路径要用它，
/// 而这个项目对「多一个依赖」是谨慎的（见 Cargo.toml 里 ttf-parser 那条注释）。
pub(crate) fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    // 解码后不是合法 UTF-8 就退回原串：宁可找不到图，也不要乱码路径
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// zlib 压缩（PDF 的 `/FlateDecode` 要的就是 zlib 流，不是裸 deflate）。
///
/// 用 `ZlibEncoder` 而不是 `DeflateEncoder`：PDF 规范里 `/FlateDecode`
/// 指的是 **zlib** 格式（带 2 字节头 + Adler-32 尾）。
/// 用裸 deflate 的话阅读器会报「流损坏」—— 这是个很常见的坑。
///
/// 压缩失败时**退回未压缩**（并让调用方不带 `/Filter`）——
/// 宁可文件大，也不能因为压缩出问题就丢掉整张图。
pub(crate) fn deflate(raw: &[u8]) -> Option<Vec<u8>> {
    use flate2::Compression;
    use flate2::write::ZlibEncoder;
    use std::io::Write as _;
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(raw).ok()?;
    enc.finish().ok()
}
