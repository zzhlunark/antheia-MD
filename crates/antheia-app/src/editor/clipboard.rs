//! 剪贴板：复制、剪切、粘贴，以及粘贴图片落盘。
//!
//! ## 粘贴的分派顺序
//!
//! 剪贴板里可能同时有图像和文本，而文本又可能是 TSV、HTML、或者普通
//! Markdown。顺序是**从最具体到最通用**：
//!
//! 1. 有图像 → 落盘成附件（用户截图的意图明确）
//! 2. 文本是 TSV / 多行：光标在表格里 → 按格铺进表格；不在 → 转成 Markdown 表格
//! 3. 文本像 HTML → 转成 Markdown
//! 4. 其余 → 原样插入，只做 CRLF 归一
//!

use super::*;

impl Editor {
    pub fn do_copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        // 链接浮层开着时剪贴板归它（BACKLOG B4）。
        //
        // 早先只有 `keys/` 那条「浮层吞键」的守卫，而它的条件是
        // `link_popup.is_some() && !ctrl` —— Ctrl+C/V/X/A 全从边上漏出去，
        // 作用到了**正文**上。用户看着浮层按 Ctrl+V，粘进的是文档。
        // 浮层草稿永远光标在末尾、没有选区，所以复制/剪切正确行为是
        // 什么都不做，而不是去操作正文。
        if self.link_popup.is_some() {
            return;
        }
        let text = clipboard_text(&self.doc);
        if text.is_empty() {
            return;
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
    }

    pub fn do_cut(&mut self, _: &Cut, _window: &mut Window, cx: &mut Context<Self>) {
        // 同 `do_copy`：浮层里没有选区可剪切，绝不能删正文。
        if self.link_popup.is_some() {
            return;
        }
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
        let changed = if self.view_mode == ViewMode::Split {
            self.doc.replace(sel.start(), sel.end(), "")
        } else {
            self.doc.delete_backward()
        };
        if changed {
            self.after_edit(cx);
        }
    }

    pub fn do_paste(&mut self, _: &Paste, _window: &mut Window, cx: &mut Context<Self>) {
        // 浮层开着：粘贴进草稿，不碰正文（BACKLOG B4）。
        //
        // 只取纯文本。图片/表格的粘贴路径都是「往文档里插一个块」，
        // 而 url 字段只接受文本 —— 让它走那条路只会插到正文里去。
        if self.link_popup.is_some() {
            if let Some(text) = cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .filter(|t| !t.is_empty())
            {
                // 链接里不该有换行：换成空格，免得草稿变成一个多行框
                let clean = text.replace(['\n', '\r'], "");
                if let Some((_, draft)) = &mut self.link_popup {
                    draft.push_str(&clean);
                }
                cx.notify();
            }
            return;
        }
        if !self.is_editable() {
            return;
        }
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        if self.view_mode == ViewMode::Split {
            if let Some(text) = item.text() {
                let selection = self.doc.selection().range();
                let text = text.replace("\r\n", "\n").replace('\r', "\n");
                if self.doc.replace(selection.start, selection.end, &text) {
                    self.after_edit(cx);
                }
            }
            return;
        }
        // **图像条目优先**：截图 / 复制的图片直接落盘为相对路径引用。
        if let Some(gpui::ClipboardEntry::Image(image)) = item
            .entries()
            .iter()
            .find(|e| matches!(e, gpui::ClipboardEntry::Image(_)))
        {
            self.insert_clipboard_image(image, cx);
            return;
        }
        // ── 富文本粘贴（BACKLOG P3）：CF_HTML 优先 ──
        //
        // 浏览器 / Word / 邮件复制时剪贴板里同时有 HTML 与纯文本两版，
        // gpui 只给纯文本 —— 格式全丢。这里直接读 "HTML Format" 注册
        // 格式，转成 Markdown 后替换选区；拿不到（记事本等纯文本来源）
        // 或转不出（解析失败）就走下面的纯文本路径。
        //
        // ⚠️ 两道门槛，都是拿惨痛教训换的：
        // 1. **只认「有富文本结构」的 HTML**。从 VS Code 复制代码也带
        //    CF_HTML（语法高亮的 span 壳），转 Markdown 会把代码改坏
        //    —— 粘代码是开发者最高频的操作，绝不能误伤。判据：出现
        //    结构/强调标签（p/h1-6/b/strong/i/em/ul/ol/table/a）才转，
        //    纯 span/pre 壳不转。
        // 2. 表格来源不在这转：网页表格的纯文本版走下面 TSV 路径，
        //    效果更好。
        if self.doc.table_position().is_none()
            && let Some(html) = crate::cf_html::read_clipboard_html()
            && crate::cf_html::has_rich_structure(&html)
            && let Some(md) = crate::html_paste::to_markdown(&html)
        {
            let r = self.doc.selection().range();
            let a = self.doc.snap_offset(r.start);
            let b = self.doc.snap_offset(r.end.max(a));
            self.doc.replace(a, b, &md);
            self.after_edit(cx);
            return;
        }
        let Some(text) = item.text() else { return };
        if text.is_empty() {
            return;
        }
        // ── 表格里粘制表符 / 多行文本：按格铺开 ──
        //
        // Excel / WPS / 本编辑器多格复制出来的都是 TSV。粘进格子时一行一行、
        // 一格一格往右下填，不够的行列自动补；一个撤销步。多行纯文本同理
        // （每行一格）—— 原样插入会把换行写进表格源码、当场拆表。
        if self.view_mode == ViewMode::Edit && self.doc.table_position().is_some() {
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            if self.doc.paste_table_grid(&text) {
                self.after_edit(cx);
                return;
            }
        }
        // ── 智能粘贴：选区 + 剪贴板是单个 URL → 变成 `[选区](url)` ──
        //
        // 用户复制一个链接、选中几个字按 Ctrl+V，意图显然是「给这几个
        // 字加链接」，而不是「用 URL 替换掉它们」（Typora 同款行为）。
        // 判据从严：选区非空、剪贴板Trim后无空白、以 http(s):// 开头 ——
        // 三条都过才走链接，否则宁可当普通文本。
        {
            let r = self.doc.selection().range();
            let trimmed = text.trim();
            let is_url = !r.is_empty()
                && trimmed == text
                && !trimmed.contains(char::is_whitespace)
                && (trimmed.starts_with("http://") || trimmed.starts_with("https://"));
            if is_url {
                let a = self.doc.snap_offset(r.start);
                let b = self.doc.snap_offset(r.end.max(a));
                let label = self.doc.source_range(a..b);
                let md = format!("[{label}]({trimmed})");
                self.doc.replace(a, b, &md);
                // 光标落在 `)` 后，紧接继续输入
                let caret = a + md.len();
                self.doc.set_selection_raw(antheia_doc::Selection::caret(caret));
                self.after_edit(cx);
                return;
            }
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
        // 表格吸收保护（同打字入口，见 replace_text_in_range 的注释）：
        // 在表格后的空行上粘贴纯文本，同样会被 GFM 吸收成表格行。
        let text = if !text.starts_with('\n') && self.doc.table_absorbs_at(a) {
            format!("\n{text}")
        } else {
            text
        };
        self.doc.set_selection_raw(Selection { anchor: a, head: b });
        if self.doc.insert(&text) {
            self.after_edit(cx);
        }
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
                ToastKind::Warning,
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
        // 两者由同一次 `resolve` 给出，不分开重算。
        let location = crate::image_location::ImageLocation::from_key(&self.settings.image_location);
        let (dir, image_prefix) = match location.resolve(&doc_path) {
            Some(resolved) => resolved,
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

    /// 从文件对话框选一张图插进文档（BACKLOG S2）。
    ///
    /// 早先插图只有「粘贴」和「拖拽」两条路 —— 想用文件管理器里的图，
    /// 得先复制一份再粘贴。这里补上最朴素的入口：选文件 → 复制进
    /// 文档同目录的 `assets/` → 插相对路径。
    ///
    /// 走 `prompt_for_paths` 而不是自己调系统对话框：项目里另存为用的
    /// 就是它，行为和取消语义都一致（返回空 = 用户取消，不报错）。
    pub(crate) fn insert_image_from_dialog(&mut self, cx: &mut Context<Self>) {
        if !self.is_editable() {
            return;
        }
        if self.path.is_none() {
            self.show_toast("先保存文档后才能插入图片", ToastKind::Warning, cx);
            return;
        }
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return; // 取消或对话框出错：什么都不做
            };
            let Some(src) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |e, cx| e.copy_image_into_assets(&src, cx))
                .ok();
        })
        .detach();
    }

    /// 把磁盘上的图片复制进 `assets/` 并插入引用。
    ///
    /// 与粘贴路径共用同一套「目录 + 前缀来自同一次 resolve」的约定
    /// （见 `insert_clipboard_image` 的注释）。
    fn copy_image_into_assets(&mut self, src: &std::path::Path, cx: &mut Context<Self>) {
        let Some(doc_path) = self.path.clone() else {
            return;
        };
        let Some(ext) = src.extension().and_then(|e| e.to_str()) else {
            self.show_toast("无法识别图片格式", ToastKind::Error, cx);
            return;
        };
        let ext = ext.to_ascii_lowercase();
        if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp") {
            self.show_toast(
                format!("不支持的图片格式：{ext}"),
                ToastKind::Error,
                cx,
            );
            return;
        }
        let location =
            crate::image_location::ImageLocation::from_key(&self.settings.image_location);
        let Some((dir, prefix)) = location.resolve(&doc_path) else {
            self.show_toast("无法确定图片目录，请先保存文档", ToastKind::Error, cx);
            return;
        };
        if let Err(err) = std::fs::create_dir_all(&dir) {
            self.show_toast(format!("创建 assets 目录失败：{err}"), ToastKind::Error, cx);
            return;
        }
        let bytes = match std::fs::read(src) {
            Ok(b) => b,
            Err(err) => {
                self.show_toast(format!("读取图片失败：{err}"), ToastKind::Error, cx);
                return;
            }
        };
        // 沿用原文件名（去扩展名），撞名则递增 —— 比一律叫 image-<时间戳>
        // 更容易让用户认出来源
        let stem = src
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "image".to_string());
        let file = crate::image_location::unique_path(&dir, &stem, &ext, |p| p.exists());
        if let Err(err) = std::fs::write(&file, &bytes) {
            self.show_toast(format!("写入图片失败：{err}"), ToastKind::Error, cx);
            return;
        }
        let name = file
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        let rel = crate::image_location::markdown_path(&prefix, &name);
        let text = format!("![{name}]({rel})");
        let r = self.doc.selection().range();
        let a = self.doc.snap_offset(r.start);
        let b = self.doc.snap_offset(r.end.max(a));
        self.doc.replace(a, b, &text);
        self.after_edit(cx);
    }
}
