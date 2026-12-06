//! 图片裁剪：进入 / 取消 / 拖拽 / 应用，以及按 url 改写图片源。

use super::*;

impl Editor {
    /// 光标所在块是不是**可裁剪的本地图片**。是就进入裁剪模式。
    pub(crate) fn begin_image_crop(&mut self, cx: &mut Context<Self>) {
        if self.view_mode != ViewMode::Edit {
            return;
        }
        let Some(bi) = self.doc.active_block() else {
            return;
        };
        let Some(path) = self.media.local_image_path(bi) else {
            self.show_toast(
                "只有本地图片支持裁剪（光标要落在图片块内）",
                crate::editor::ToastKind::Warning,
                cx,
            );
            return;
        };
        // 尺寸读**图片头**（不整张解码，秒回）
        let (img_w, img_h) = match image::image_dimensions(&path) {
            Ok(d) => d,
            Err(e) => {
                self.show_toast(
                    format!("读取图片尺寸失败：{e}"),
                    crate::editor::ToastKind::Error,
                    cx,
                );
                return;
            }
        };
        let Some(block) = self.doc.block_doc().blocks.get(bi) else {
            return;
        };
        let seg = self.doc.source_range(block.src.clone());
        // URL 以**段内写法**为准（可能是 `assets/xx.png` 这样的相对路径），
        // 不能拿文件名去猜 —— 段里写什么，应用时就替换什么。
        let Some((_, url)) = crate::image_crop::extract_url(&seg) else {
            self.show_toast(
                "无法定位图片引用，未进入裁剪",
                crate::editor::ToastKind::Error,
                cx,
            );
            return;
        };
        self.image_crop = Some(crate::image_crop::CropState {
            block_index: bi,
            url,
            path,
            img_w,
            img_h,
            rect: crate::image_crop::CropRect::inset_full(img_w as f32, img_h as f32),
            drag: None,
        });
        self.image_resize = None;
        cx.notify();
    }

    pub(crate) fn cancel_image_crop(&mut self, cx: &mut Context<Self>) {
        if self.image_crop.take().is_some() {
            cx.notify();
        }
    }

    /// 裁剪框显示区的窗口几何 `(x, y, w, h)`（从上一帧几何反推）。
    pub(crate) fn image_crop_view(&self) -> Option<(f32, f32, f32, f32)> {
        let c = self.image_crop.as_ref()?;
        // 与绘制同源（`media_image_rect`）：裁剪时光标在图片块里，图片
        // 留在源码之下（STABILITY R2），不能再按 `y_top + 8` 去猜。
        self.rows
            .iter()
            .filter(|r| r.plan.block_index == c.block_index)
            .find_map(|r| self.media_image_rect(r))
    }

    /// 鼠标按下（已确认在裁剪模式）：按命中分派拖动语义。
    /// 返回 `true` 表示事件被裁剪消费，调用方不再往下走。
    pub(crate) fn image_crop_mouse_down(
        &mut self,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        // 先取几何再可变借状态：`image_crop_view` 读 `image_crop`，
        // 与 `as_mut` 冲突。
        let Some(view) = self.image_crop_view() else {
            // 图片滚出视口：不消费，让点击正常走（用户可以先滚回来）
            return false;
        };
        let img_w = self
            .image_crop
            .as_ref()
            .map(|c| c.img_w as f32)
            .unwrap_or(1.0);
        let Some(c) = self.image_crop.as_mut() else {
            return false;
        };
        let scale = view.2 / img_w;
        let (x, y) = (f32::from(pos.x), f32::from(pos.y));
        // 右下把手
        let (cxr, cyr) = crate::image_crop::img_to_win(
            c.rect.x + c.rect.w,
            c.rect.y + c.rect.h,
            view.0,
            view.1,
            scale,
        );
        let h = crate::image_resize::HANDLE_SIZE;
        if (x - cxr).abs() <= h / 2.0 && (y - cyr).abs() <= h / 2.0 {
            c.drag = Some(crate::image_crop::CropDrag::Resize);
            cx.notify();
            return true;
        }
        // 框内：整体移动（记下按下点相对框左上的偏移，拖动时按它平移）
        let (rx, ry) =
            crate::image_crop::img_to_win(c.rect.x, c.rect.y, view.0, view.1, scale);
        let (rw, rh) = (c.rect.w * scale, c.rect.h * scale);
        if x >= rx && x <= rx + rw && y >= ry && y <= ry + rh {
            c.drag = Some(crate::image_crop::CropDrag::Move {
                dx: x - rx,
                dy: y - ry,
            });
            cx.notify();
            return true;
        }
        // 图片区域内、框外：不消费（用户可能想点图片别处取消——见下）
        let in_image =
            x >= view.0 && x <= view.0 + view.2 && y >= view.1 && y <= view.1 + view.3;
        if !in_image {
            // 图片外点击 = 退出裁剪（与表格选择器「点外面收起」同语义）
            self.cancel_image_crop(cx);
            return true;
        }
        false
    }

    /// 拖动中：更新裁剪框。
    pub(crate) fn update_image_crop(
        &mut self,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.image_crop_view() else { return };
        let (img_w, img_h, drag) = match self.image_crop.as_ref() {
            Some(c) => (c.img_w as f32, c.img_h as f32, c.drag),
            None => return,
        };
        let Some(drag) = drag else { return };
        let Some(c) = self.image_crop.as_mut() else { return };
        let scale = view.2 / img_w;
        let (wx, wy) = (f32::from(pos.x), f32::from(pos.y));
        let (ix, iy) = crate::image_crop::win_to_img(wx, wy, view.0, view.1, scale);
        match drag {
            crate::image_crop::CropDrag::Move { dx, dy } => {
                // 按下点在框左上角偏移 (dx, dy)，所以框左上目标 = 鼠标 - 偏移
                let (tx, ty) =
                    crate::image_crop::win_to_img(wx - dx, wy - dy, view.0, view.1, scale);
                c.rect = c
                    .rect
                    .moved_by(tx - c.rect.x, ty - c.rect.y, img_w, img_h);
            }
            crate::image_crop::CropDrag::Resize => {
                c.rect = c.rect.resized_by(
                    ix - (c.rect.x + c.rect.w),
                    iy - (c.rect.y + c.rect.h),
                    img_w,
                    img_h,
                );
            }
        }
        cx.notify();
    }

    /// 应用裁剪：后台裁图另存，回主线程改写文档引用。
    pub(crate) fn apply_image_crop(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.image_crop.clone() else { return };
        let epoch = self.document_epoch;
        let path = c.path.clone();
        let rect = c.rect;
        let old_url = c.url.clone();
        self.image_crop = None;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { crate::image_crop::crop_and_save(&path, rect) })
                .await;
            this.update(cx, |e, cx| {
                if e.document_epoch != epoch {
                    return;
                }
                match result {
                    Ok(new_path) => e.replace_image_url(&old_url, &new_path, cx),
                    Err(err) => e.show_toast(
                        format!("裁剪失败：{err}"),
                        crate::editor::ToastKind::Error,
                        cx,
                    ),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 把文档里对 `old_url` 的图片引用改成新文件（相对写法保持相对）。
    ///
    /// 新文件与原图同目录，所以新 URL = 旧 URL 的目录部分 + 新文件名。
    /// 走 `doc.replace`，可撤销。
    pub(crate) fn replace_image_url(
        &mut self,
        old_url: &str,
        new_path: &std::path::Path,
        cx: &mut Context<Self>,
    ) {
        let file_name = new_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let new_url = match old_url.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/{file_name}"),
            None => file_name,
        };
        if new_url == old_url {
            return;
        }
        let Some(range) = self.find_image_url_range(old_url) else {
            self.show_toast(
                "找不到图片引用，裁剪结果已保存但文档未更新",
                crate::editor::ToastKind::Error,
                cx,
            );
            return;
        };
        self.doc.replace(range.start, range.end, &new_url);
        self.after_edit(cx);
        self.show_toast(
            format!("已裁剪为 {new_url}（Ctrl+Z 可回到裁剪前）"),
            crate::editor::ToastKind::Success,
            cx,
        );
    }

    /// 在**全文源码**里找 `![..](old_url …)` 的 URL 字节区间。
    ///
    /// 全文扫描而不是走块树：块树里的段文本要逐块 `source_range`，
    /// 而全文就一个 Cow，一次线性扫完。判据三重：`](` 前一个字节是
    /// `!`（是图片不是链接）、URL 精确相等、URL 在 `)`/` "` 之前。
    fn find_image_url_range(&self, url: &str) -> Option<std::ops::Range<usize>> {
        let src = self.doc.source().to_string();
        let bytes = src.as_bytes();
        let mut from = 0usize;
        while let Some(i) = src[from..].find("](") {
            let at = from + i;
            // 图片判定：`](` 向前找配对的 `[`，`[` 前是 `!` 才是图片。
            // （`!` 在 `[` 前面，不在 `](` 前面 —— 早先写成 `bytes[at-1]`
            // 恒为假，替换永远找不到引用。）
            let is_image = match src[..at].rfind('[') {
                Some(bracket) => bracket > 0 && bytes[bracket - 1] == b'!',
                None => false,
            };
            let rest = &src[at + 2..];
            let close = rest.find(')').unwrap_or(rest.len());
            let title_at = rest.find(" \"").unwrap_or(rest.len());
            let candidate = rest[..close.min(title_at)].trim();
            if is_image && candidate == url {
                let lead = rest.len() - rest.trim_start().len();
                let start = at + 2 + lead;
                return Some(start..start + candidate.len());
            }
            from = at + 2;
        }
        None
    }
}
