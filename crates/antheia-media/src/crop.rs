//! 图片裁剪。
//!
//! ## 交互模型
//!
//! 光标在图片块内时，格式工具栏出现「裁剪」按钮。进入裁剪模式后：
//! 图片上覆盖一个半透明遮罩 + 亮色裁剪框；框可整体拖动、右下角
//! 把手可调大小；Enter 应用 / Esc 取消（按钮在格式栏里，键位同效）。
//!
//! ## 裁剪写回到哪
//!
//! 改图片文件本体是不可逆的 —— 原文件一改，撤销就救不回来。
//! 所以这里另存：`photo.png` 裁出坐标 `(x, y)` 的 800×600 区域 → 同目录
//! `photo.png-crop{x}x{y}-800x600.png`，再把文档里的引用指过去。文档层的替换
//! 走 `Document::replace`，可撤销；原图永远不动。
//!
//! 同名文件（同一次矩形反复裁）直接覆盖 —— 内容只由矩形决定，
//! 覆盖不会丢信息。
//!
//! ## 坐标系
//!
//! 裁剪矩形存图片原始像素坐标，不存窗口坐标：窗口坐标随滚动、
//! 缩放、窗口大小漂移，原始像素才是稳定的事实。窗口 ↔ 像素的换算
//! 只在两个点发生：绘制遮罩时（像素 → 窗口），拖动时（窗口 → 像素）。

use std::ops::Range;
use std::path::{Path, PathBuf};

/// 裁剪矩形（图片原始像素坐标，允许小数 —— 拖动是连续的，落盘时才取整）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// 裁剪框的最小边（图片像素）。小于这个值基本是误触。
pub const MIN_SIZE: f32 = 16.0;

impl CropRect {
    /// 整张图的内缩矩形（进入裁剪模式的初始框）。
    pub fn inset_full(img_w: f32, img_h: f32) -> Self {
        let w = (img_w * 0.9).max(MIN_SIZE).min(img_w);
        let h = (img_h * 0.9).max(MIN_SIZE).min(img_h);
        Self {
            x: (img_w - w) / 2.0,
            y: (img_h - h) / 2.0,
            w,
            h,
        }
    }

    /// 整体平移，夹在图内（不允许把框拖出图片）。
    pub fn moved_by(self, dx: f32, dy: f32, img_w: f32, img_h: f32) -> Self {
        let x = (self.x + dx).clamp(0.0, (img_w - self.w).max(0.0));
        let y = (self.y + dy).clamp(0.0, (img_h - self.h).max(0.0));
        Self { x, y, ..self }
    }

    /// 右下角把手调整大小，夹在图内且不小于 [`MIN_SIZE`]。
    pub fn resized_by(self, dw: f32, dh: f32, img_w: f32, img_h: f32) -> Self {
        let w = (self.w + dw).clamp(MIN_SIZE, img_w - self.x);
        let h = (self.h + dh).clamp(MIN_SIZE, img_h - self.y);
        Self { w, h, ..self }
    }

    /// 取整成 image crate 要的 `(x, y, w, h)`，全部 ≥ 1 且在图内。
    pub fn to_pixels(self, img_w: u32, img_h: u32) -> (u32, u32, u32, u32) {
        let clamp_u = |v: f32, max: u32| -> u32 {
            (v.round() as i64).clamp(1, max as i64) as u32
        };
        let w = clamp_u(self.w, img_w);
        let h = clamp_u(self.h, img_h);
        let x = (self.x.round() as i64).clamp(0, (img_w as i64 - w as i64).max(0)) as u32;
        let y = (self.y.round() as i64).clamp(0, (img_h as i64 - h as i64).max(0)) as u32;
        (x, y, w, h)
    }
}

/// 裁剪模式的全部状态（挂在 Editor 上）。
#[derive(Clone, Debug)]
pub struct CropState {
    /// 正在裁哪个块
    pub block_index: usize,
    /// 段内写着的 URL（文档里的路径写法，可能是相对的）
    pub url: String,
    /// 原图文件路径
    pub path: PathBuf,
    /// 原始像素尺寸
    pub img_w: u32,
    pub img_h: u32,
    /// 裁剪矩形（图片原始像素）
    pub rect: CropRect,
    /// 正在进行的拖动
    pub drag: Option<CropDrag>,
}

/// 拖动语义。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CropDrag {
    /// 整体移动。 是按下点相对框左上角的偏移（窗口坐标）。
    Move { dx: f32, dy: f32 },
    /// 右下角把手：改宽高。
    Resize,
}

/// 窗口坐标 → 图片像素坐标。
///
/// `view_*` 是图片显示区的窗口几何（绘制图片时记录），
/// `scale` 是显示缩放（显示宽 / 原始宽）。
pub fn win_to_img(wx: f32, wy: f32, view_x: f32, view_y: f32, scale: f32) -> (f32, f32) {
    if scale <= 0.0 {
        return (0.0, 0.0);
    }
    ((wx - view_x) / scale, (wy - view_y) / scale)
}

/// 图片像素坐标 → 窗口坐标（画遮罩/框用）。
pub fn img_to_win(ix: f32, iy: f32, view_x: f32, view_y: f32, scale: f32) -> (f32, f32) {
    (view_x + ix * scale, view_y + iy * scale)
}

/// 裁剪并另存为 PNG。返回新文件的完整路径。
///
/// 文件名由原文件名 + 取整后的矩形坐标和尺寸决定：同一矩形重试仍幂等，
/// 不同裁剪区域或不同源文件不会互相覆盖。
pub fn crop_and_save(src: &Path, rect: CropRect) -> Result<PathBuf, String> {
    let img = image::open(src).map_err(|e| format!("读取图片失败：{e}"))?;
    let (img_w, img_h) = (img.width(), img.height());
    let (x, y, w, h) = rect.to_pixels(img_w, img_h);
    let cropped = img.crop_imm(x, y, w, h);
    let source_name = src
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "image".into());
    let name = format!("{source_name}-crop{x}x{y}-{w}x{h}.png");
    let out = src.with_file_name(name);
    cropped
        .save(&out)
        .map_err(|e| format!("写入裁剪结果失败：{e}"))?;
    Ok(out)
}

/// 从图片段源码里提取 URL：返回 `(相对 `seg` 的字节区间, url 字符串)`。
///
/// 认两种形态：`](url)` 与`](url "title")`。URL 的终点取两者更早的
/// 那个：`)`（普通形态）、` "`（title 形态，URL 与标题之间是空格+引号）。
/// URL 里按惯例不出现裸空格（要空格得用 `<>` 包裹或百分号编码），
/// 所以「第一个空格引号」是安全的分界。
///
/// 注意 `rfind("](")`：属性 `{width=50%}` 里不会有 `](`，但整段里
/// 可能有别的内容 —— 图片段通常是单行，`rfind` 取最后一个，落在
/// 图片自身上的概率最大。
pub fn extract_url(seg: &str) -> Option<(Range<usize>, String)> {
    let open = seg.rfind("](")?;
    let rest = &seg[open + 2..];
    let close = rest.find(')').unwrap_or(rest.len());
    let title_at = rest.find(" \"").unwrap_or(rest.len());
    let end = close.min(title_at);
    let candidate = rest[..end].trim();
    if candidate.is_empty() {
        return None;
    }
    // URL 前面若有空白（`]( url )`）不算进区间：替换时前后缀要保留
    let lead = rest.len() - rest.trim_start().len();
    let start = open + 2 + lead;
    let rel = start..start + candidate.len();
    Some((rel, candidate.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 初始框是 90% 居中；极小图不小于 MIN_SIZE。
    #[test]
    fn inset_rect_is_centered_ninety_percent() {
        let r = CropRect::inset_full(1000.0, 800.0);
        assert!((r.w - 900.0).abs() < 0.01 && (r.h - 720.0).abs() < 0.01);
        assert!((r.x - 50.0).abs() < 0.01 && (r.y - 40.0).abs() < 0.01);

        let tiny = CropRect::inset_full(10.0, 8.0);
        assert!(tiny.w >= MIN_SIZE.min(10.0) - 0.01, "小图也要有可用框");
    }

    /// 平移夹在图内：拖出边界会被拉回来，框不缩小。
    #[test]
    fn moving_clamps_inside_the_image() {
        let r = CropRect { x: 10.0, y: 10.0, w: 100.0, h: 100.0 };
        let moved = r.moved_by(-500.0, 500.0, 400.0, 300.0);
        assert_eq!(moved.x, 0.0, "左边界拉回 0");
        assert_eq!(moved.y, 200.0, "下边界贴底：300-100");
        assert_eq!(moved.w, 100.0, "平移不改大小");
    }

    /// 调整大小：不小于 MIN_SIZE、不越出图片右/下边界。
    #[test]
    fn resizing_respects_min_and_bounds() {
        let r = CropRect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 };
        let big = r.resized_by(10_000.0, -10_000.0, 400.0, 300.0);
        assert_eq!(big.w, 400.0, "宽度夹到图片右边界");
        assert_eq!(big.h, MIN_SIZE, "高度不低于最小值");

        let r2 = CropRect { x: 380.0, y: 0.0, w: 20.0, h: 20.0 };
        let over = r2.resized_by(50.0, 0.0, 400.0, 300.0);
        assert_eq!(over.w, 20.0, "x 已贴右边界，宽度不能再大");
    }

    /// 取整：四舍五入、全 ≥ 1、x+w 不越界。
    #[test]
    fn pixel_conversion_rounds_and_clamps() {
        let r = CropRect { x: 10.4, y: 0.0, w: 99.7, h: 50.5 };
        let (x, y, w, h) = r.to_pixels(200, 100);
        assert_eq!((x, y, w, h), (10, 0, 100, 51)); // round
        assert!(x + w <= 200 && y + h <= 100);

        let tiny = CropRect { x: 0.0, y: 0.0, w: 0.2, h: 0.2 };
        let (_, _, w, h) = tiny.to_pixels(200, 100);
        assert_eq!((w, h), (1, 1), "最小 1 像素，不能是 0");
    }

    /// 窗口 ↔ 像素双向换算自洽。
    #[test]
    fn window_pixel_conversion_round_trips() {
        let (vx, vy, scale) = (100.0, 200.0, 0.5);
        let (ix, iy) = win_to_img(150.0, 260.0, vx, vy, scale);
        assert_eq!((ix, iy), (100.0, 120.0));
        let (wx, wy) = img_to_win(ix, iy, vx, vy, scale);
        assert!((wx - 150.0).abs() < 0.001 && (wy - 260.0).abs() < 0.001);
    }

    /// 坐标换算在 scale=0 时不得产生 NaN（除零防线）。
    #[test]
    fn zero_scale_is_safe() {
        let (x, y) = win_to_img(10.0, 10.0, 0.0, 0.0, 0.0);
        assert_eq!((x, y), (0.0, 0.0));
    }

}

#[cfg(test)]
mod crop_and_save_tests {
    use super::*;

    /// 造一张 100×80 的测试 PNG。
    fn make_png(dir: &Path, name: &str) -> PathBuf {
        let img = image::RgbImage::from_fn(100, 80, |x, y| {
            image::Rgb([(x % 255) as u8, (y % 255) as u8, 128])
        });
        let path = dir.join(name);
        img.save_with_format(&path, image::ImageFormat::Png).unwrap();
        path
    }

    /// 同尺寸的不同区域分别保存，同一矩形重试仍保持幂等。
    #[test]
    fn same_size_crops_at_different_positions_do_not_overwrite_each_other() {
        let dir = std::env::temp_dir().join(format!(
            "antheia-crop-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let src = make_png(&dir, "photo.png");

        let first_rect = CropRect { x: 10.0, y: 8.0, w: 50.0, h: 40.0 };
        let second_rect = CropRect { x: 20.0, y: 8.0, w: 50.0, h: 40.0 };
        let first = crop_and_save(&src, first_rect).unwrap();
        let second = crop_and_save(&src, second_rect).unwrap();

        assert!(first.exists());
        assert!(second.exists());
        assert_ne!(first, second);
        assert!(first.file_name().unwrap().to_string_lossy().contains("crop10x8-50x40"));
        assert!(second.file_name().unwrap().to_string_lossy().contains("crop20x8-50x40"));
        for out in [&first, &second] {
            assert_eq!(image::image_dimensions(out).unwrap(), (50, 40));
        }
        assert_eq!(image::open(&first).unwrap().to_rgb8().get_pixel(0, 0), &image::Rgb([10, 8, 128]));
        assert_eq!(image::open(&second).unwrap().to_rgb8().get_pixel(0, 0), &image::Rgb([20, 8, 128]));
        // 原图未动
        let (ow, oh) = image::image_dimensions(&src).unwrap();
        assert_eq!((ow, oh), (100, 80));

        // 幂等：同一矩形再裁一次 → 同一路径
        let again = crop_and_save(&src, first_rect).unwrap();
        assert_eq!(first, again, "同矩形重复裁应当复用同一个文件");
        assert_eq!(
            image::open(&second).unwrap().to_rgb8().get_pixel(0, 0),
            &image::Rgb([20, 8, 128]),
            "保存第一个矩形的重试不能改变另一个裁剪结果"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_stem_sources_with_different_extensions_do_not_overwrite_each_other() {
        let dir = std::env::temp_dir().join(format!(
            "antheia-crop-sources-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let png = make_png(&dir, "photo.png");
        let jpg = dir.join("photo.jpg");
        image::RgbImage::from_pixel(100, 80, image::Rgb([0, 200, 20]))
            .save(&jpg)
            .unwrap();
        let rect = CropRect { x: 10.0, y: 8.0, w: 50.0, h: 40.0 };

        let png_crop = crop_and_save(&png, rect).unwrap();
        let jpg_crop = crop_and_save(&jpg, rect).unwrap();

        assert_ne!(png_crop, jpg_crop);
        assert!(png_crop.exists());
        assert!(jpg_crop.exists());
        assert_eq!(image::image_dimensions(&png_crop).unwrap(), (50, 40));
        assert_eq!(image::image_dimensions(&jpg_crop).unwrap(), (50, 40));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 不存在的源文件报错而不是 panic。
    #[test]
    fn missing_source_fails_gracefully() {
        let r = crop_and_save(Path::new("Z:/definitely/not/here.png"), CropRect {
            x: 0.0,
            y: 0.0,
            w: 10.0,
            h: 10.0,
        });
        assert!(r.is_err());
    }
}
