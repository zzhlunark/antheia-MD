//! 图片裁剪：光标所在行的图片上蒙一层遮罩，拖出要保留的区域，Enter 应用、Esc 取消。
//!
//! 原图不动：裁剪结果另存为 `原名-cropWxH.png`（同目录），文档里的引用改指向它，可撤销。

use std::path::PathBuf;

use antheia_engine::text::Selection;
use antheia_media::crop::{CropRect, crop_and_save, extract_url};
use antheia_engine::typeset::Item;
use cpui::{Frame, Rect};

use crate::editor::DocEditor;
use crate::paint::color;

/// 裁剪中的状态。
pub struct Crop {
    path: PathBuf,
    /// 图片在内容坐标中的位置。
    rect: (f32, f32, f32, f32),
    /// 保留区域（内容坐标）。
    sel: (f32, f32, f32, f32),
    drag: Option<(f32, f32)>,
    /// 引用所在行的起点（原文字节）与该行文字。
    line: (usize, String),
}

impl DocEditor {
    /// 进入裁剪模式。光标所在行没有可裁的本地图片时返回原因。
    pub fn start_crop(&mut self) -> Result<(), &'static str> {
        let b = self.engine.buffer();
        let head = b.selection().head;
        let lr = b.line_range(b.line_of(head));
        let line = b.slice(lr.clone()).into_owned();
        let (_, url) = extract_url(&line).ok_or("光标所在行没有图片")?;
        let path = self.engine.resolve_image(&url).filter(|p| p.exists()).ok_or("只能裁剪本地图片")?;
        let laid = self.engine.laid().ok_or("还没排版")?;
        let i = laid.block_of(head).ok_or("找不到图片")?;
        let top = laid.tops[i];
        let rect = laid.blocks[i].1.items.iter().find_map(|it| match it {
            Item::Image { rect, path: p, .. } if *p == path => Some((rect.x, rect.y + top, rect.w, rect.h)),
            _ => None,
        });
        let rect = rect.filter(|r| r.2 > 4.0).ok_or("图片还没显示出来")?;
        let inset = (rect.0 + rect.2 * 0.05, rect.1 + rect.3 * 0.05, rect.2 * 0.9, rect.3 * 0.9);
        self.crop = Some(Crop { path, rect, sel: inset, drag: None, line: (lr.start, line) });
        self.revision += 1;
        Ok(())
    }

    /// 是否在裁剪。
    pub fn cropping(&self) -> bool {
        self.crop.is_some()
    }

    /// 取消裁剪。
    pub fn cancel_crop(&mut self) {
        self.crop = None;
        self.revision += 1;
    }

    /// 应用裁剪：另存新图并改引用。
    pub fn apply_crop(&mut self) -> Result<(), String> {
        let Some(c) = self.crop.take() else { return Ok(()) };
        self.revision += 1;
        let (px_w, _) = self.engine.image_pixels(&c.path).ok_or("图片尺寸未知")?;
        // 图片按原比例显示，横纵同一个缩放比。
        let k = px_w as f32 / c.rect.2;
        let r = CropRect { x: (c.sel.0 - c.rect.0) * k, y: (c.sel.1 - c.rect.1) * k, w: c.sel.2 * k, h: c.sel.3 * k };
        let out = crop_and_save(&c.path, r)?;
        let (range, url) = extract_url(&c.line.1).ok_or("找不到图片地址")?;
        let name = out.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let new_url = match url.rfind('/') {
            Some(i) => format!("{}{}", &url[..=i], name),
            None => name,
        };
        let at = c.line.0 + range.start;
        self.engine.set_selection(Selection::new(at, at + range.len()));
        self.engine.insert_text(&new_url);
        self.touched(false);
        Ok(())
    }

    /// 鼠标按下（内容坐标）：在图片里开始拖新的保留区域。返回是否由裁剪处理。
    pub(crate) fn crop_down(&mut self, x: f32, y: f32) -> bool {
        let Some(c) = self.crop.as_mut() else { return false };
        let (x, y) = clamp_in(c.rect, x, y);
        c.drag = Some((x, y));
        c.sel = (x, y, 0.0, 0.0);
        true
    }

    /// 拖动中。
    pub(crate) fn crop_move(&mut self, x: f32, y: f32) -> bool {
        let Some(c) = self.crop.as_mut() else { return false };
        let Some((x0, y0)) = c.drag else { return true };
        let (x, y) = clamp_in(c.rect, x, y);
        c.sel = (x0.min(x), y0.min(y), (x - x0).abs(), (y - y0).abs());
        true
    }

    /// 松开：太小的框视为误触，恢复整图。
    pub(crate) fn crop_up(&mut self) -> bool {
        let Some(c) = self.crop.as_mut() else { return false };
        c.drag = None;
        if c.sel.2 < 8.0 || c.sel.3 < 8.0 {
            c.sel = c.rect;
        }
        true
    }

    /// 画遮罩与保留框。
    pub(crate) fn paint_crop(&self, frame: &mut Frame<'_>, clip: Rect) {
        let Some(c) = &self.crop else { return };
        let (ox, oy) = self.origin;
        let dim = color(self.theme.surface.alpha(0.6));
        let (rx, ry, rw, rh) = c.rect;
        let (sx, sy, sw, sh) = c.sel;
        let mut shade = |x: f32, y: f32, w: f32, h: f32| {
            if w > 0.0 && h > 0.0 {
                frame.rect_clipped(Rect::new(ox + x, oy + y, w, h), 0.0, dim, clip);
            }
        };
        shade(rx, ry, rw, sy - ry);
        shade(rx, sy + sh, rw, ry + rh - sy - sh);
        shade(rx, sy, sx - rx, sh);
        shade(sx + sw, sy, rx + rw - sx - sw, sh);
        let (x0, y0, x1, y1) = (ox + sx, oy + sy, ox + sx + sw, oy + sy + sh);
        let edge = [
            cpui::Stroke::Line(x0, y0, x1, y0),
            cpui::Stroke::Line(x1, y0, x1, y1),
            cpui::Stroke::Line(x1, y1, x0, y1),
            cpui::Stroke::Line(x0, y1, x0, y0),
        ];
        frame.stroke(&edge, 1.0, color(self.palette.caret), clip);
    }
}

fn clamp_in(r: (f32, f32, f32, f32), x: f32, y: f32) -> (f32, f32) {
    (x.clamp(r.0, r.0 + r.2), y.clamp(r.1, r.1 + r.3))
}
