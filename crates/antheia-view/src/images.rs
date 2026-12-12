//! 图片：排版遇到新图片 → 后台读取解码 → 登记尺寸让引擎重排 → 绘制时按路径取像素。
//!
//! cpui 缩放图片不做插值，缩小的照片会起锯齿；所以按屏幕上的实际像素大小在后台用
//! Catmull-Rom 重采样一份，画的时候原样贴上。重采样好之前先用不插值的缩放顶一下。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use antheia_engine::typeset::{ImageSlot, Item};

use crate::editor::DocEditor;

/// 一张解码好的图片（未预乘的 RGBA）。
pub struct Img {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
}

type Done = Vec<Msg>;

enum Msg {
    Loaded(PathBuf, Result<(Img, u32), String>),
    Scaled(PathBuf, Img),
}

type ScaledKey = (PathBuf, u32, u32);
type ImageSizes = HashMap<PathBuf, HashSet<(u32, u32)>>;

/// 已解码的图片与按显示尺寸重采样的副本。
#[derive(Default)]
pub struct ImageStore {
    ready: HashMap<PathBuf, Img>,
    scaled: HashMap<PathBuf, HashMap<(u32, u32), Img>>,
    /// 正在重采样的（路径、目标像素宽高）。
    scaling: HashSet<ScaledKey>,
    /// 绘制时发现缺的重采样（帧里只记下，下一帧开工）。
    pub(crate) wanted: std::cell::RefCell<Vec<(PathBuf, u32, u32)>>,
    done: Arc<Mutex<Done>>,
}

impl ImageStore {
    /// 原图。
    pub fn get(&self, path: &Path) -> Option<&Img> {
        self.ready.get(path)
    }

    /// 画一张图：有合适尺寸的副本就直接贴，否则先缩放顶上并登记重采样。
    pub(crate) fn draw(
        &self,
        frame: &mut cpui::Frame<'_>,
        path: &Path,
        rect: cpui::Rect,
        clip: cpui::Rect,
    ) -> bool {
        let Some(img) = self.ready.get(path) else {
            return false;
        };
        let s = frame.scale();
        let (pw, ph) = (
            (rect.w * s).round().max(1.0) as u32,
            (rect.h * s).round().max(1.0) as u32,
        );
        if pw == img.width && ph == img.height {
            frame.pixels((rect.x, rect.y), pw, ph, &img.rgba, clip);
        } else if let Some(sc) = self.scaled.get(path).and_then(|sizes| sizes.get(&(pw, ph))) {
            frame.pixels((rect.x, rect.y), pw, ph, &sc.rgba, clip);
        } else {
            frame.pixels_scaled(rect, img.width, img.height, &img.rgba, clip);
            self.wanted.borrow_mut().push((path.to_path_buf(), pw, ph));
        }
        true
    }
}

impl DocEditor {
    /// 收回后台的结果，再把新遇到的图片和缺的重采样派出去。有新结果时返回 `true`。
    pub(crate) fn pump_images(&mut self, scale: f32) -> bool {
        let done = std::mem::take(&mut *self.images.done.lock().unwrap());
        let changed = !done.is_empty();
        let wanted = std::mem::take(&mut *self.images.wanted.borrow_mut());
        for (path, _) in self.engine.take_wanted() {
            let done = self.images.done.clone();
            let waker = self.waker.clone();
            std::thread::spawn(move || {
                let r = antheia_media::load(&path).map(|d| {
                    let (w, h) = d.rgba.dimensions();
                    (
                        Img {
                            width: w,
                            height: h,
                            rgba: Arc::new(d.rgba.into_raw()),
                        },
                        d.density,
                    )
                });
                done.lock().unwrap().push(Msg::Loaded(path, r));
                if let Some(w) = waker {
                    w.wake();
                }
            });
        }
        if done.is_empty() && wanted.is_empty() {
            return false;
        }
        let valid = self.current_image_sizes(scale);
        self.images.retain_scaled(&valid);
        for msg in done {
            match msg {
                Msg::Loaded(path, result) => {
                    let slot = match result {
                        Ok((img, density)) => {
                            let slot = ImageSlot::Ready {
                                width: img.width,
                                height: img.height,
                                density,
                            };
                            self.images.ready.insert(path.clone(), img);
                            slot
                        }
                        Err(err) => {
                            eprintln!("图片读取失败 {}: {err}", path.display());
                            ImageSlot::Failed
                        }
                    };
                    self.engine.set_image(path, slot);
                    self.key.images += 1;
                }
                Msg::Scaled(path, img) => {
                    self.scaling_done(&path, &img);
                    self.images.accept_scaled(path, img, &valid);
                }
            }
        }
        for (path, w, h) in wanted {
            let key = (path.clone(), w, h);
            if !valid.get(&path).is_some_and(|dims| dims.contains(&(w, h))) {
                continue;
            }
            let Some(src) = self.images.ready.get(&path) else {
                continue;
            };
            if self.images.scaling.contains(&key) {
                continue;
            }
            if self
                .images
                .scaled
                .get(&path)
                .is_some_and(|sizes| sizes.contains_key(&(w, h)))
            {
                continue;
            }
            self.images.scaling.insert(key);
            let (sw, sh, rgba) = (src.width, src.height, src.rgba.clone());
            let done = self.images.done.clone();
            let waker = self.waker.clone();
            std::thread::spawn(move || {
                let Some(buf) =
                    image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(sw, sh, rgba.as_slice())
                else {
                    return;
                };
                let out =
                    image::imageops::resize(&buf, w, h, image::imageops::FilterType::CatmullRom);
                done.lock().unwrap().push(Msg::Scaled(
                    path,
                    Img {
                        width: w,
                        height: h,
                        rgba: Arc::new(out.into_raw()),
                    },
                ));
                if let Some(w) = waker {
                    w.wake();
                }
            });
        }
        changed
    }

    fn scaling_done(&mut self, path: &Path, img: &Img) {
        self.images
            .scaling
            .remove(&(path.to_path_buf(), img.width, img.height));
    }

    fn current_image_sizes(&self, scale: f32) -> ImageSizes {
        let mut sizes = ImageSizes::new();
        let Some(laid) = self.engine.laid() else {
            return sizes;
        };
        for (_, block) in &laid.blocks {
            for item in &block.items {
                let Item::Image { rect, path, .. } = item else {
                    continue;
                };
                let width = (rect.w * scale).round().max(1.0) as u32;
                let height = (rect.h * scale).round().max(1.0) as u32;
                sizes
                    .entry(path.clone())
                    .or_default()
                    .insert((width, height));
            }
        }
        sizes
    }
}

impl ImageStore {
    fn retain_scaled(&mut self, valid: &ImageSizes) {
        self.scaled.retain(|path, cached| {
            let Some(sizes) = valid.get(path) else {
                return false;
            };
            cached.retain(|size, _| sizes.contains(size));
            !cached.is_empty()
        });
    }

    fn accept_scaled(&mut self, path: PathBuf, img: Img, valid: &ImageSizes) -> bool {
        let size = (img.width, img.height);
        if !valid.get(&path).is_some_and(|sizes| sizes.contains(&size)) {
            return false;
        }
        self.scaled.entry(path).or_default().insert(size, img);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use antheia_engine::typeset::{Faux, FontKind, Measure, Metrics};

    struct MeasureText;

    impl Measure for MeasureText {
        fn metrics(&self, _: FontKind, size: f32) -> Metrics {
            Metrics {
                ascent: size * 0.8,
                descent: size * 0.2,
                cell: size * 0.5,
                x_height: size * 0.5,
                cap_height: size * 0.7,
            }
        }

        fn measure_faux(&mut self, _: FontKind, _: Faux, size: f32, text: &str) -> f32 {
            text.chars().count() as f32 * size * 0.5
        }

        fn advance_faux(&mut self, _: FontKind, _: Faux, size: f32, _: char) -> f32 {
            size * 0.5
        }

        fn ink(&mut self, _: FontKind, _: Faux, _: f32, _: char) -> Option<(f32, f32)> {
            None
        }
    }

    fn img(width: u32, height: u32) -> Img {
        Img {
            width,
            height,
            rgba: Arc::new(vec![0; width as usize * height as usize * 4]),
        }
    }

    fn editor_with_images(text: &str) -> (DocEditor, PathBuf) {
        let doc = std::env::temp_dir().join("antheia-images.md");
        let path = doc.parent().unwrap().join("image.png");
        let mut editor = DocEditor::new(text, Some(doc));
        editor.set_readonly(true);
        editor.engine.set_image(
            path.clone(),
            ImageSlot::Ready {
                width: 100,
                height: 100,
                density: 1,
            },
        );
        editor.images.ready.insert(path.clone(), img(100, 100));
        relayout(&mut editor);
        (editor, path)
    }

    fn relayout(editor: &mut DocEditor) {
        let theme = editor.theme.clone();
        editor.engine.layout(editor.key, &theme, &mut MeasureText);
    }

    #[test]
    fn borrowed_source_keeps_resampled_pixels_identical() {
        let source = image::RgbaImage::from_fn(11, 7, |x, y| {
            image::Rgba([(x * 19) as u8, (y * 31) as u8, 173, ((x + y) * 13) as u8])
        });
        let shared = Arc::new(source.as_raw().clone());
        let borrowed =
            image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(11, 7, shared.as_slice())
                .unwrap();
        assert_eq!(borrowed.as_raw().as_ptr(), shared.as_ptr());
        for (width, height) in [(5, 3), (18, 12)] {
            let expected = image::imageops::resize(
                &source,
                width,
                height,
                image::imageops::FilterType::CatmullRom,
            );
            let actual = image::imageops::resize(
                &borrowed,
                width,
                height,
                image::imageops::FilterType::CatmullRom,
            );
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn keeps_current_sizes_and_rejects_old_dimensions() {
        let path = PathBuf::from("image.png");
        let mut store = ImageStore::default();
        let valid = [(path.clone(), [(8, 8), (16, 16)].into_iter().collect())]
            .into_iter()
            .collect();

        assert!(store.accept_scaled(path.clone(), img(8, 8), &valid));
        assert!(store.accept_scaled(path.clone(), img(16, 16), &valid));
        assert_eq!(store.scaled.get(&path).unwrap().len(), 2);

        let current = [(path.clone(), [(24, 24)].into_iter().collect())]
            .into_iter()
            .collect();
        store.retain_scaled(&current);
        assert!(!store.accept_scaled(path.clone(), img(8, 8), &current));
        assert!(store.accept_scaled(path.clone(), img(24, 24), &current));
        assert_eq!(store.scaled.get(&path).unwrap().len(), 1);
        assert!(store.scaled.get(&path).unwrap().contains_key(&(24, 24)));
    }

    #[test]
    fn keeps_same_image_at_different_sizes_including_outside_viewport() {
        let text =
            "<img src=\"image.png\" width=\"8\">\n\ntext\n\n<img src=\"image.png\" width=\"16\">";
        let (mut editor, path) = editor_with_images(text);
        editor.viewport_h = 1.0;
        editor.images.done.lock().unwrap().extend([
            Msg::Scaled(path.clone(), img(16, 16)),
            Msg::Scaled(path.clone(), img(8, 8)),
        ]);
        editor
            .images
            .wanted
            .borrow_mut()
            .extend([(path.clone(), 8, 8), (path.clone(), 16, 16)]);

        assert!(editor.pump_images(1.0));

        let cached = editor.images.scaled.get(&path).unwrap();
        assert!(cached.contains_key(&(8, 8)));
        assert!(cached.contains_key(&(16, 16)));
        assert!(
            editor.images.scaling.is_empty(),
            "completed sizes are not scheduled again"
        );
    }

    #[test]
    fn rejects_late_sizes_after_layout_and_dpi_changes() {
        let (mut editor, path) = editor_with_images("<img src=\"image.png\" width=\"50%\">");
        editor.key.width = 64.0;
        relayout(&mut editor);
        editor
            .images
            .done
            .lock()
            .unwrap()
            .push(Msg::Scaled(path.clone(), img(32, 32)));
        assert!(editor.pump_images(1.0));
        assert!(
            editor
                .images
                .scaled
                .get(&path)
                .unwrap()
                .contains_key(&(32, 32))
        );

        let generation = editor.engine.buffer().generation();
        editor.key.width = 48.0;
        relayout(&mut editor);
        editor.images.done.lock().unwrap().extend([
            Msg::Scaled(path.clone(), img(24, 24)),
            Msg::Scaled(path.clone(), img(32, 32)),
        ]);
        assert!(editor.pump_images(1.0));
        assert_eq!(editor.engine.buffer().generation(), generation);
        let cached = editor.images.scaled.get(&path).unwrap();
        assert_eq!(cached.len(), 1);
        assert!(cached.contains_key(&(24, 24)));

        editor.images.done.lock().unwrap().extend([
            Msg::Scaled(path.clone(), img(48, 48)),
            Msg::Scaled(path.clone(), img(24, 24)),
        ]);
        assert!(editor.pump_images(2.0));
        let cached = editor.images.scaled.get(&path).unwrap();
        assert_eq!(cached.len(), 1);
        assert!(cached.contains_key(&(48, 48)));
    }
}
