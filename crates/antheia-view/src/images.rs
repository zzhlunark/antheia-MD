//! 图片：排版遇到新图片 → 后台读取解码 → 登记尺寸让引擎重排 → 绘制时按路径取像素。
//!
//! cpui 缩放图片不做插值，缩小的照片会起锯齿；所以按屏幕上的实际像素大小在后台用
//! Catmull-Rom 重采样一份，画的时候原样贴上。重采样好之前先用不插值的缩放顶一下。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use antheia_engine::typeset::ImageSlot;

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

/// 已解码的图片与按显示尺寸重采样的副本。
#[derive(Default)]
pub struct ImageStore {
    ready: HashMap<PathBuf, Img>,
    scaled: HashMap<PathBuf, Img>,
    /// 正在重采样的（路径、目标像素宽高）。
    scaling: HashSet<(PathBuf, u32, u32)>,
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
    pub(crate) fn draw(&self, frame: &mut cpui::Frame<'_>, path: &Path, rect: cpui::Rect, clip: cpui::Rect) -> bool {
        let Some(img) = self.ready.get(path) else { return false };
        let s = frame.scale();
        let (pw, ph) = ((rect.w * s).round().max(1.0) as u32, (rect.h * s).round().max(1.0) as u32);
        if pw == img.width && ph == img.height {
            frame.pixels((rect.x, rect.y), pw, ph, &img.rgba, clip);
        } else if let Some(sc) = self.scaled.get(path).filter(|sc| sc.width == pw && sc.height == ph) {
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
    pub(crate) fn pump_images(&mut self) -> bool {
        let done = std::mem::take(&mut *self.images.done.lock().unwrap());
        let changed = !done.is_empty();
        for msg in done {
            match msg {
                Msg::Loaded(path, result) => {
                    let slot = match result {
                        Ok((img, density)) => {
                            let slot = ImageSlot::Ready { width: img.width, height: img.height, density };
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
                    self.images.scaled.insert(path, img);
                }
            }
        }
        for (path, _) in self.engine.take_wanted() {
            let done = self.images.done.clone();
            let waker = self.waker.clone();
            std::thread::spawn(move || {
                let r = antheia_media::load(&path).map(|d| {
                    let (w, h) = d.rgba.dimensions();
                    (Img { width: w, height: h, rgba: Arc::new(d.rgba.into_raw()) }, d.density)
                });
                done.lock().unwrap().push(Msg::Loaded(path, r));
                if let Some(w) = waker {
                    w.wake();
                }
            });
        }
        let wanted = std::mem::take(&mut *self.images.wanted.borrow_mut());
        for (path, w, h) in wanted {
            let key = (path.clone(), w, h);
            let Some(src) = self.images.ready.get(&path) else { continue };
            if self.images.scaling.contains(&key) {
                continue;
            }
            self.images.scaling.insert(key);
            let (sw, sh, rgba) = (src.width, src.height, src.rgba.clone());
            let done = self.images.done.clone();
            let waker = self.waker.clone();
            std::thread::spawn(move || {
                let Some(buf) = image::RgbaImage::from_raw(sw, sh, rgba.to_vec()) else { return };
                let out = image::imageops::resize(&buf, w, h, image::imageops::FilterType::CatmullRom);
                done.lock().unwrap().push(Msg::Scaled(path, Img { width: w, height: h, rgba: Arc::new(out.into_raw()) }));
                if let Some(w) = waker {
                    w.wake();
                }
            });
        }
        changed
    }

    fn scaling_done(&mut self, path: &Path, img: &Img) {
        self.images.scaling.remove(&(path.to_path_buf(), img.width, img.height));
    }
}
