//! 剪贴板：复制、剪切、粘贴，以及粘贴图片落盘。
//!
//! ## 粘贴的分派顺序
//!
//! 剪贴板里可能同时有图像和文本，而文本又可能是 TSV、HTML、或者普通
//! Markdown。顺序是**从最具体到最通用**：
//!
//! 1. 有图像 → 落盘成附件（用户截图的意图明确）
//! 2. 文本是 TSV 且光标不在表格里 → 转成 Markdown 表格
//! 3. 文本像 HTML → 转成 Markdown
//! 4. 其余 → 原样插入，只做 CRLF 归一
//!
//! 在表格里不转 TSV：往单元格里粘带 tab 的内容是合法需求，转了反而错。

use super::*;

impl Editor {
    pub fn do_copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        let text = clipboard_text(&self.doc);
        if text.is_empty() {
            return;
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
    }

    pub fn do_cut(&mut self, _: &Cut, _window: &mut Window, cx: &mut Context<Self>) {
        let sel = self.doc.selection();
        // 没选区时只复制不删 —— 删整行太容易误伤，
        // 而且用户真正的意图往往只是「复制这一行」。
        let text = clipboard_text(&self.doc);
        if !text.is_empty() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
        if sel.is_empty() || !self.is_editable() {
            return;
        }
        self.doc.replace(sel.start(), sel.end(), "");
        self.after_edit(cx);
    }

    pub fn do_paste(&mut self, _: &Paste, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_editable() {
            return;
        }
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        // **图像条目优先**：截图 / 复制的图片直接落盘为相对路径引用。
        if let Some(gpui::ClipboardEntry::Image(image)) = item
            .entries()
            .iter()
            .find(|e| matches!(e, gpui::ClipboardEntry::Image(_)))
        {
            self.insert_clipboard_image(image, cx);
            return;
        }
        let Some(text) = item.text() else { return };
        if text.is_empty() {
            return;
        }
        // **表格粘贴**：Excel / 网页表格复制的 TSV 自动转 Markdown 表格。
        // 正在编辑表格时不转换 —— 单元格里粘贴带 tab 的内容是合法需求。
        if self.doc.table_position().is_none()
            && let Some(table) = tsv_to_markdown_table(&text)
        {
            let r = self.doc.selection().range();
            let a = self.doc.snap_offset(r.start);
            let b = self.doc.snap_offset(r.end.max(a));
            self.doc.replace(a, b, &table);
            self.after_edit(cx);
            return;
        }
        // **HTML 粘贴**：从网页 / Word / 邮件里复制出来的内容，剪贴板里
        // 同时有 HTML 和纯文本两版。gpui 的 `item.text()` 给的通常是纯文本
        // 版，但很多来源给的是 HTML 源码本身（`<p>…</p>`），直接粘进来
        // 就是一堆标签。
        //
        // 判定条件刻意收得很紧（见 `html_paste::looks_like_html`）：
        // 必须是「以标签开头」且含已知块级标签。用户手打的 `<T>` 这种
        // 代码片段不会被误判 —— 那是粘代码的常见场景，改了就是灾难。
        if self.doc.table_position().is_none()
            && let Some(md) = crate::html_paste::to_markdown(&text)
        {
            let r = self.doc.selection().range();
            let a = self.doc.snap_offset(r.start);
            let b = self.doc.snap_offset(r.end.max(a));
            self.doc.replace(a, b, &md);
            self.after_edit(cx);
            return;
        }
        // 外部文本常带 CRLF，直接塞进 Markdown 源会留下 ^M 幽灵字符
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        // 走和打字一样的入口：撤销、marker 重建、光标跟随才一致。
        // 偏移要先 snap 出 marker —— 否则在 `**粗体|` 这种位置粘贴
        // 会插到 `**` 中间去。
        let r = self.doc.selection().range();
        let a = self.doc.snap_offset(r.start);
        let b = self.doc.snap_offset(r.end.max(a));
        self.doc.replace(a, b, &text);
        self.after_edit(cx);
    }

    /// 剪贴板图片 → 文档同目录 `assets/` 落盘，插入相对路径引用。
    ///
    /// 落盘是**同步**写（不带 fsync）——粘贴是用户发起的单次动作，
    /// 几 MB 的截图在 SSD 上远低于一帧预算；乐观插入 + 后台写失败的
    /// 回滚复杂度不值得。文档必须已保存（有路径才能放 assets/）。
    pub(super) fn insert_clipboard_image(&mut self, image: &gpui::Image, cx: &mut Context<Self>) {
        let Some(doc_path) = self.path.clone() else {
            // 图片插入失败同样要弹 toast：只把保存按钮染红的话，
            // 用户以为是文档存盘出了问题（BACKLOG U3）。
            self.show_toast(
                "先保存文档后才能插入图片",
                ToastKind::Error,
                cx,
            );
            return;
        };
        let ext = match image.format {
            gpui::ImageFormat::Png => "png",
            gpui::ImageFormat::Jpeg => "jpg",
            gpui::ImageFormat::Webp => "webp",
            gpui::ImageFormat::Gif => "gif",
            gpui::ImageFormat::Svg => "svg",
            gpui::ImageFormat::Bmp => "bmp",
            gpui::ImageFormat::Tiff => "tif",
        };
        // 存放策略决定两件事：图片落在哪个目录、Markdown 里写什么相对前缀。
        // 两者由同一次 `resolve` 给出（见下面的赋值）。
        let mut image_prefix = String::new();
        let location = crate::image_location::ImageLocation::from_key(&self.settings.image_location);
        let dir = match location.resolve(&doc_path) {
            Some((dir, prefix)) => {
                // 记下相对前缀，一会儿写进 Markdown。目录与前缀必须来自
                // 同一次 resolve —— 分两处各算一次，早晚会不一致。
                image_prefix = prefix;
                dir
            }
            None => {
                self.show_toast(
                    "无法确定图片目录，请先保存文档",
                    ToastKind::Error,
                    cx,
                );
                return;
            }
        };
        if let Err(err) = std::fs::create_dir_all(&dir) {
            self.show_toast(
                format!("创建 assets 目录失败：{err}"),
                ToastKind::Error,
                cx,
            );
            return;
        }
        // 文件名：image-<unix毫秒>.<ext>，撞名则递增后缀 —— 粘贴两次
        // 就是两张图，绝不互相覆盖。撞名判定用真实文件系统。
        let stem = format!(
            "image-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        );
        let file = crate::image_location::unique_path(&dir, &stem, ext, |p| p.exists());
        if let Err(err) = std::fs::write(&file, &image.bytes) {
            self.show_toast(
                format!("写入图片失败：{err}"),
                ToastKind::Error,
                cx,
            );
            return;
        }
        // 相对路径用 `/` 分隔（Markdown 惯例，跨平台预览器都认）
        let name = file
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        let rel = crate::image_location::markdown_path(&image_prefix, &name);
        let text = format!("![{name}]({rel})");
        let r = self.doc.selection().range();
        let a = self.doc.snap_offset(r.start);
        let b = self.doc.snap_offset(r.end.max(a));
        self.doc.replace(a, b, &text);
        self.after_edit(cx);
    }
}
