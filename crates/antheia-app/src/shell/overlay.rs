//! 命令面板（Ctrl+Shift+P）与查找文件（Ctrl+P），以及导出。

use std::path::PathBuf;

use cpui::{FileDialog, Key, KeyCode, Place, Shortcut, Ui};

use super::Workbench;
use super::commands::Cmd::{self, *};
use super::look::{hover, icon, rgb, rgba};
use super::tabs::Pending;

/// 面板状态。
#[derive(Clone)]
pub(crate) struct Palette {
    query: String,
    selected: usize,
    /// 查找文件（否则是命令）。
    recent: bool,
    focus: bool,
}

#[derive(Clone)]
enum Entry {
    Cmd(Cmd),
    File(PathBuf),
}

/// 面板空着时先列出常用命令。
const COMMON: &[Cmd] = &[
    OpenRecent, New, Open, Save, Find, InsertTable, InsertImage, InsertLink, InsertCodeBlock, ViewSource, ViewSplit,
    ExportHtml, ExportPdf, History, ToggleTheme, Settings, Stats,
];

/// 最多列出几行。
const ROWS: usize = 14;

impl Workbench {
    fn hits_of(&self, p: &Palette) -> Vec<Entry> {
        let q = p.query.to_lowercase();
        if p.recent {
            let mut out: Vec<PathBuf> = self
                .settings
                .recent
                .iter()
                .map(|r| PathBuf::from(&r.path))
                .filter(|path| path.exists() && (q.is_empty() || !antheia_io::index::rank(std::iter::once(&*path.to_string_lossy()), &q, 1).is_empty()))
                .collect();
            if !q.is_empty() {
                for hit in antheia_io::index::search(&q, 40) {
                    if !out.contains(&hit) {
                        out.push(hit);
                    }
                }
            }
            return out.into_iter().map(Entry::File).collect();
        }
        if q.is_empty() {
            return COMMON.iter().copied().map(Entry::Cmd).collect();
        }
        Cmd::ALL
            .iter()
            .copied()
            .filter(|c| c.info().0.to_lowercase().contains(&q) || format!("{c:?}").to_lowercase().contains(&q))
            .map(Entry::Cmd)
            .collect()
    }

    /// 打开命令面板；`recent` 为查找文件。
    pub(crate) fn open_palette(&mut self, recent: bool) {
        self.palette = Some(Palette { query: String::new(), selected: 0, recent, focus: true });
        if recent {
            antheia_io::index::refresh();
        }
    }

    fn close_palette(&mut self) {
        self.palette = None;
        self.focus_editor();
    }

    pub(crate) fn palette_key(&mut self, s: Shortcut) -> bool {
        if s.mods.ctrl || s.mods.alt {
            return false;
        }
        let Some(p) = self.palette.clone() else { return false };
        let n = self.hits_of(&p).len().min(ROWS);
        let p = self.palette.as_mut().unwrap();
        match s.key {
            KeyCode::Named(Key::Escape) => self.close_palette(),
            KeyCode::Named(Key::Up) => p.selected = p.selected.saturating_sub(1),
            KeyCode::Named(Key::Down) => p.selected = (p.selected + 1).min(n.saturating_sub(1)),
            KeyCode::Named(Key::Enter) => {
                let pick = self.hits_of(&self.palette.clone().unwrap()).get(self.palette.as_ref().unwrap().selected).cloned();
                self.pending_entry = pick.map(|e| match e {
                    Entry::Cmd(c) => Ok(c),
                    Entry::File(p) => Err(p),
                });
                self.palette = None;
                self.focus_editor();
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn palette_panel(&mut self, ui: &mut Ui<'_>) {
        if let Some(entry) = self.pending_entry.take() {
            match entry {
                Ok(cmd) => cmd.run(self, ui),
                Err(path) => self.open_path(path),
            }
        }
        let Some(p) = self.palette.clone() else { return };
        let t = self.theme.clone();
        let hits = self.hits_of(&p);
        let k = super::controls::appear(ui, "palette-in");
        let (mut query, mut chosen, mut close) = (p.query.clone(), None, false);
        let placeholder = if p.recent { "文件名、路径或拼音首字母…" } else { "输入命令…" };
        let mut on_card = false;
        let (_, scrim) = ui.overlay(Place::Fill).fill().pt(60).items_center().justify_start().bg(rgba(t.scrim).alpha(rgba(t.scrim).a * k)).children_with_response(|ui| {
            let (_, card) = ui
                .column()
                .w(480)
                .p(8)
                .gap(4)
                .rounded(12)
                .bg(rgb(t.surface))
                .border(1, rgb(t.border_strong))
                .shadow_lg()
                .opacity(k)
                .offset(0, antheia_theme::motion::ENTER_SHIFT * (1.0 - k))
                .children_with_response(|ui| {
                    let field = ui.text_input(&mut query).placeholder(placeholder).response();
                    if p.focus {
                        ui.focus(&field);
                    }
                    for (i, entry) in hits.iter().take(ROWS).enumerate() {
                        let (ic, name, key) = match entry {
                            Entry::Cmd(c) => (c.icon(), c.info().0.to_string(), super::keymap::label(*c)),
                            Entry::File(path) => (
                                "file-text",
                                path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                                path.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(),
                            ),
                        };
                        let on = i == p.selected;
                        let h = hover(&t);
                        let (_, r) = ui
                            .row()
                            .w_fill()
                            .px(10)
                            .py(6)
                            .gap(10)
                            .items_center()
                            .rounded(6)
                            .when(on, |c| c.bg(h))
                            .hover(move |s| s.bg(h))
                            .children_with_response(|ui| {
                                ui.glyph(icon(ic), 15.0, rgb(t.text_muted));
                                ui.text(&name).text_size(13).text_color(rgb(t.text)).truncate().w_fill();
                                ui.row().max_w(220).children(|ui| {
                                    ui.text(&key).text_size(12).text_color(rgb(t.text_faint)).truncate();
                                });
                            });
                        if r.clicked() {
                            chosen = Some(entry.clone());
                        }
                    }
                });
            on_card = card.hovered();
        });
        if scrim.clicked() && !on_card {
            close = true;
        }
        if let Some(pal) = self.palette.as_mut() {
            pal.focus = false;
            if pal.query != query {
                pal.query = query;
                pal.selected = 0;
            }
        }
        if close {
            self.close_palette();
        } else if let Some(entry) = chosen {
            self.close_palette();
            match entry {
                Entry::Cmd(cmd) => cmd.run(self, ui),
                Entry::File(path) => self.open_path(path),
            }
        }
    }

    /// 导出：先选保存位置。
    pub(crate) fn export(&mut self, pdf: bool, ui: &mut Ui<'_>) {
        let e = self.editor();
        let dir = e.path.as_ref().and_then(|p| p.parent()).map_or_else(super::tabs::home, |p| p.to_path_buf());
        let stem = e.path.as_ref().and_then(|p| p.file_stem()).map_or("untitled".to_string(), |s| s.to_string_lossy().into_owned());
        let ext = if pdf { "pdf" } else { "html" };
        let d = FileDialog::save_file().title(if pdf { "导出 PDF" } else { "导出 HTML" }).directory(dir).file_name(format!("{stem}.{ext}")).filter(ext.to_uppercase(), &[ext]);
        self.dialog(ui, Pending::Export { pdf }, d);
    }

    /// 在后台把当前文档导出到 `target`。
    pub(crate) fn export_to(&mut self, pdf: bool, target: PathBuf) {
        let e = self.editor();
        let source = e.text();
        let base_dir = e.path.as_ref().and_then(|p| p.parent()).map_or_else(|| PathBuf::from("."), |p| p.to_path_buf());
        let title = target.file_stem().map_or("untitled".to_string(), |s| s.to_string_lossy().into_owned());
        let theme = if pdf { antheia_view::palette::light().0 } else { antheia_view::palette::from_theme(&self.theme).0 };
        let chrome = antheia_export::Chrome { header: self.settings.pdf_header.clone(), footer: self.settings.pdf_footer.clone() };
        let post = self.post();
        std::thread::spawn(move || {
            let data = if pdf {
                antheia_export::pdf(&source, &title, &theme, Some(&base_dir), &chrome, None)
            } else {
                antheia_export::html(&source, &title, &theme, Some(&base_dir)).into_bytes()
            };
            post(super::Job::Toast(match std::fs::write(&target, data) {
                Ok(()) => "导出完成".into(),
                Err(err) => format!("导出失败：{err}"),
            }));
        });
    }
}
