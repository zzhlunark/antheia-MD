//! 粘贴与插图：剪贴板图片落盘成相对路径引用；网页 / Word 的富文本（CF_HTML）转 Markdown；
//! 拖入图片复制进图片目录、拖入 Markdown 文件就打开；对话框插图。

use std::path::{Path, PathBuf};

use cpui::{FileDialog, Ui};

use super::Workbench;
use super::tabs::Pending;
use crate::image_location::{ImageLocation, markdown_path, unique_path};

const IMAGE_EXT: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "ico"];

pub(crate) fn is_image(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| IMAGE_EXT.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

impl Workbench {
    /// 粘贴：剪贴板里有图片就存成文件插入引用；有网页富文本就转成 Markdown；否则按文字粘贴
    /// （表格里的制表符数据按格填入）。`plain` 只取文字。
    pub(crate) fn paste(&mut self, plain: bool, ui: &Ui<'_>) {
        if self.editor().engine.readonly {
            return;
        }
        if !plain && let Some((bytes, ext)) = crate::platform::clipboard_image(ui) {
            let stem = format!("image-{}", crate::session::now_millis());
            self.store_image(&stem, ext, |dest| std::fs::write(dest, &bytes));
            return;
        }
        let in_table = self.editor().engine.in_table();
        if !plain
            && !in_table
            && let Some(html) = crate::cf_html::read_clipboard_html()
            && crate::cf_html::has_rich_structure(&html)
            && let Some(md) = crate::html_paste::to_markdown(&html)
        {
            self.editor_mut().insert(&md);
            return;
        }
        if let Some(text) = cpui::clipboard::text().filter(|t| !t.is_empty()) {
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            if plain {
                self.editor_mut().insert(&text);
            } else {
                self.editor_mut().paste_text(&text);
            }
        }
    }

    fn store_image(&mut self, stem: &str, ext: &str, write: impl FnOnce(&Path) -> std::io::Result<()>) {
        let Some(doc) = self.editor().path.clone() else {
            return self.toast("先保存文档，才能插入图片");
        };
        let Some((dir, prefix)) = ImageLocation::from_key(&self.settings.image_location).resolve(&doc) else {
            return self.toast("无法确定图片目录");
        };
        if let Err(err) = std::fs::create_dir_all(&dir) {
            return self.toast(format!("创建图片目录失败：{err}"));
        }
        let file = unique_path(&dir, stem, ext, |p| p.exists());
        if let Err(err) = write(&file) {
            return self.toast(format!("写入图片失败：{err}"));
        }
        let name = file.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        let md = format!("![{}]({})", stem, markdown_path(&prefix, &name).replace(' ', "%20"));
        self.editor_mut().insert(&md);
    }

    pub(crate) fn insert_image_file(&mut self, src: &Path) {
        let stem = src.file_stem().map_or("image".into(), |s| s.to_string_lossy().into_owned());
        let ext = src.extension().map_or("png".into(), |s| s.to_string_lossy().to_lowercase());
        let src = src.to_path_buf();
        self.store_image(&stem, &ext, |dest| std::fs::copy(&src, dest).map(|_| ()));
    }

    /// 拖进窗口的文件：图片插入引用，其余当文档打开。
    pub(crate) fn drop_files(&mut self, ui: &mut Ui<'_>) {
        let paths: Vec<PathBuf> = ui.dropped_files().to_vec();
        for p in paths {
            if is_image(&p) {
                self.insert_image_file(&p);
            } else {
                self.open_path(p);
            }
        }
    }

    pub(crate) fn choose_image(&mut self, ui: &mut Ui<'_>) {
        let d = FileDialog::open_files().title("插入图片").filter("图片", IMAGE_EXT);
        self.dialog(ui, Pending::Image, d);
    }

    /// 编辑器提出的请求：粘贴、右键菜单、打开链接。
    pub(crate) fn take_editor_requests(&mut self, ui: &mut Ui<'_>) {
        let e = self.editor_mut();
        let paste = std::mem::take(&mut e.paste_request);
        let menu = e.context_request.take();
        let link = e.link_request.take();
        if paste {
            self.paste(false, ui);
        }
        if let Some(at) = menu {
            self.open_menu(at);
        }
        if let Some(url) = link {
            self.open_link(url);
        }
    }
}
