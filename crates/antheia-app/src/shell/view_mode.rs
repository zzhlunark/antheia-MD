//! 视图模式：编辑（所见即所得）、源码、分栏（左源码右预览）、阅读（只读）。

use antheia_view::DocEditor;
use cpui::{Shortcut, Sizing, Ui};

use super::look::rgb;
use super::{TAG_EDITOR, TAG_PREVIEW, Workbench};

/// 视图模式。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ViewMode {
    Edit,
    Source,
    Split,
    Read,
}

impl ViewMode {
    pub fn from_key(key: &str) -> Self {
        match key {
            "source" => Self::Source,
            "split" => Self::Split,
            "read" => Self::Read,
            _ => Self::Edit,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Edit => "edit",
            Self::Source => "source",
            Self::Split => "split",
            Self::Read => "read",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Edit => "编辑",
            Self::Source => "源码",
            Self::Split => "分栏",
            Self::Read => "阅读",
        }
    }
}

impl Workbench {
    /// 把设置（主题、字号、键入辅助）套到一个编辑器上。
    pub(crate) fn configure(&self, e: &mut DocEditor) {
        antheia_md::delims::set_latex_delimiters(self.settings.latex_delimiters);
        antheia_theme::motion::set_reduced(self.settings.reduce_motion);
        let s = &self.settings;
        e.set_theme(&self.theme);
        e.set_font_size(if s.font_size > 0.0 { s.font_size } else { 16.0 });
        e.typing = antheia_engine::Typing { auto_pair: s.auto_pair, smart_punct: s.smart_punct };
        e.waker = self.waker.clone();
        e.passthrough = super::keymap::taken_from_editor();
    }

    /// 设置变了：所有编辑器重新套一遍，并记下设置。
    pub(crate) fn configure_all(&mut self) {
        let mut tabs = std::mem::take(&mut self.tabs);
        for t in &mut tabs {
            self.configure(&mut t.editor);
            if let Some(p) = &mut t.preview {
                self.configure(p);
            }
        }
        self.tabs = tabs;
        self.theme_dirty = true;
        self.save_settings();
    }

    pub(crate) fn set_mode(&mut self, mode: ViewMode) {
        self.mode = if self.mode == mode && mode != ViewMode::Edit { ViewMode::Edit } else { mode };
        self.settings.view_mode = self.mode.key().into();
        self.save_settings();
        for i in 0..self.tabs.len() {
            self.apply_mode_to(i);
        }
        self.focus_editor();
        self.toast(format!("{}模式", self.mode.label()));
    }

    pub(crate) fn apply_mode_to(&mut self, i: usize) {
        let mode = self.mode;
        let ed = &mut self.tabs[i].editor;
        ed.set_source_mode(matches!(mode, ViewMode::Source | ViewMode::Split));
        ed.set_readonly(mode == ViewMode::Read);
        if mode == ViewMode::Split {
            if self.tabs[i].preview.is_none() {
                let ed = &self.tabs[i].editor;
                let mut preview = DocEditor::new(&ed.text(), ed.path.clone());
                self.configure(&mut preview);
                preview.set_readonly(true);
                self.tabs[i].preview = Some(preview);
            }
        } else {
            self.tabs[i].preview = None;
        }
    }

    /// 分栏：预览跟着源码的正文与滚动位置走。
    pub(crate) fn sync_preview(&mut self, i: usize) {
        let tab = &mut self.tabs[i];
        let Some(preview) = &mut tab.preview else { return };
        preview.set_text(&tab.editor.text());
    }

    /// 正文区：一个编辑器，或分栏时左右两个。返回编辑器没用掉的按键。
    pub(crate) fn doc_area(&mut self, ui: &mut Ui<'_>) -> Vec<Shortcut> {
        let border = rgb(self.theme.border);
        let tab = &mut self.tabs[self.active];
        match &mut tab.preview {
            None => tab.editor.show(ui, TAG_EDITOR, Sizing::FILL, Sizing::FILL).1,
            Some(preview) => {
                let mut keys = Vec::new();
                ui.row().fill().items_stretch().children(|ui| {
                    keys = tab.editor.show(ui, TAG_EDITOR, Sizing::FILL, Sizing::FILL).1;
                    ui.row().w(1).h_fill().bg(border).children(|_| {});
                    let (_, more) = preview.show(ui, TAG_PREVIEW, Sizing::FILL, Sizing::FILL);
                    if !tab.editor.is_focused() {
                        keys = more;
                    }
                });
                // 两侧同步滚动：谁动了就带动另一侧。
                let (a, b) = (tab.editor.scroll_ratio(), preview.scroll_ratio());
                if (a - self.sync_ratio).abs() > 0.001 {
                    self.sync_ratio = a;
                    preview.set_scroll_ratio(a);
                } else if (b - self.sync_ratio).abs() > 0.001 {
                    self.sync_ratio = b;
                    tab.editor.set_scroll_ratio(b);
                }
                keys
            }
        }
    }
}
