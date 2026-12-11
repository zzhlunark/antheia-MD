//! 历史版本面板：左边按时间列出快照，右边是它和当前内容的对比（只显示改动处和前后几行），
//! 可以一键恢复。恢复是一次普通编辑，Ctrl+Z 能撤回。

use std::path::PathBuf;

use cpui::{Key, KeyCode, Place, Shortcut, Ui};
use similar::{ChangeTag, TextDiff};

use super::Workbench;
use super::look::{hover, rgb, rgba, selected_bg};

/// 对比里的一行。
#[derive(Clone)]
pub(crate) enum Line {
    Same(String),
    Added(String),
    Removed(String),
    /// 省略掉的未改动行数。
    Skip(usize),
}

pub(crate) struct HistoryView {
    path: PathBuf,
    versions: Vec<antheia_io::history::Version>,
    selected: usize,
    /// 选中的快照全文与它的对比。
    text: Option<String>,
    lines: Vec<Line>,
}

const CONTEXT: usize = 3;

/// 快照 `old` 到当前 `new` 的逐行对比，只保留改动和前后 `CONTEXT` 行。
pub(crate) fn diff_lines(old: &str, new: &str) -> Vec<Line> {
    let diff = TextDiff::from_lines(old, new);
    let all: Vec<(ChangeTag, String)> = diff.iter_all_changes().map(|c| (c.tag(), c.value().trim_end_matches(['\n', '\r']).to_string())).collect();
    let near: Vec<bool> = (0..all.len())
        .map(|i| {
            let lo = i.saturating_sub(CONTEXT);
            let hi = (i + CONTEXT + 1).min(all.len());
            all[lo..hi].iter().any(|(t, _)| *t != ChangeTag::Equal)
        })
        .collect();
    let mut out = Vec::new();
    let mut skipped = 0;
    for (i, (tag, text)) in all.into_iter().enumerate() {
        if tag == ChangeTag::Equal && !near[i] {
            skipped += 1;
            continue;
        }
        if skipped > 0 {
            out.push(Line::Skip(skipped));
            skipped = 0;
        }
        out.push(match tag {
            ChangeTag::Equal => Line::Same(text.into()),
            ChangeTag::Insert => Line::Added(text.into()),
            ChangeTag::Delete => Line::Removed(text.into()),
        });
    }
    if skipped > 0 {
        out.push(Line::Skip(skipped));
    }
    out
}

impl Workbench {
    /// 文件现在的内容：打开着就取编辑器里的，否则读磁盘。
    fn current_text(&self, path: &std::path::Path) -> String {
        self.tabs
            .iter()
            .find(|t| t.editor.path.as_deref() == Some(path))
            .map(|t| t.editor.text())
            .or_else(|| antheia_io::read_text(path).ok().map(|r| r.0))
            .unwrap_or_default()
    }

    pub(crate) fn open_history(&mut self, path: PathBuf) {
        let versions = crate::history::list(&path);
        if versions.is_empty() {
            return self.toast("这个文件还没有历史版本：保存后会自动记录");
        }
        self.history = Some(HistoryView { path, versions, selected: 0, text: None, lines: Vec::new() });
        self.pick_version(0);
    }

    pub(crate) fn open_history_current(&mut self) {
        match self.editor().path.clone() {
            Some(path) => self.open_history(path),
            None => self.toast("保存之后才有历史版本"),
        }
    }

    fn pick_version(&mut self, i: usize) {
        let Some(h) = self.history.as_ref() else { return };
        let (path, at) = (h.path.clone(), h.versions.get(i).map(|v| v.at));
        let old = at.and_then(|at| crate::history::load(&path, at));
        let now = self.current_text(&path);
        let lines = old.as_deref().map(|o| diff_lines(o, &now)).unwrap_or_default();
        if let Some(h) = self.history.as_mut() {
            h.selected = i;
            h.text = old;
            h.lines = lines;
        }
    }

    fn restore_version(&mut self) {
        let Some(h) = self.history.take() else { return };
        let Some(text) = h.text else { return };
        self.open_path(h.path.clone());
        if self.editor().path.as_deref() == Some(h.path.as_path()) {
            self.editor_mut().set_text(&text);
            self.toast("已恢复，Ctrl+Z 可撤回");
        }
        self.focus_editor();
    }

    /// 历史面板的按键：上下选版本，Enter 恢复，Esc 关闭。
    pub(crate) fn history_key(&mut self, s: Shortcut) {
        let Some(h) = self.history.as_ref() else { return };
        let (sel, n) = (h.selected, h.versions.len());
        match s.key {
            KeyCode::Named(Key::Escape) => {
                self.history = None;
                self.focus_editor();
            }
            KeyCode::Named(Key::Up) => self.pick_version(sel.saturating_sub(1)),
            KeyCode::Named(Key::Down) => self.pick_version((sel + 1).min(n - 1)),
            KeyCode::Named(Key::Enter) => self.restore_version(),
            _ => {}
        }
    }

    pub(crate) fn history_panel(&mut self, ui: &mut Ui<'_>) {
        let Some(h) = self.history.as_ref() else { return };
        let t = self.theme.clone();
        let now = crate::clock::now_ms();
        let k = super::controls::appear(ui, "history-in");
        let name = h.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let empty = h.lines.iter().all(|l| matches!(l, Line::Same(_) | Line::Skip(_)));
        let (mut pick, mut close, mut restore, mut on_card) = (None, false, false, false);
        let (_, scrim) = ui.overlay(Place::Fill).fill().center().bg(rgba(t.scrim).alpha(rgba(t.scrim).a * k)).children_with_response(|ui| {
            let (_, card) = ui
                .column()
                .size(820, 540)
                .rounded(12)
                .overflow_hidden()
                .bg(rgb(t.bg))
                .border(1, rgb(t.border_strong))
                .shadow_lg()
                .opacity(k)
                .offset(0, antheia_theme::motion::ENTER_SHIFT * (1.0 - k))
                .children_with_response(|ui| {
                    ui.row().w_fill().px(18).py(12).gap(8).items_center().children(|ui| {
                        ui.text(format_args!("「{name}」的历史版本")).text_size(15).text_color(rgb(t.text));
                        ui.spacer();
                        ui.text("红色是该版本有、现在没有的，绿色是现在新增的").text_size(12).text_color(rgb(t.text_faint));
                    });
                    ui.row().w_fill().h(1).bg(rgb(t.border)).children(|_| {});
                    ui.row().fill().items_stretch().children(|ui| {
                        ui.scroll().w(200).h_fill().p(8).gap(2).bg(rgb(t.surface)).children(|ui| {
                            for (i, v) in h.versions.iter().enumerate() {
                                let on = i == h.selected;
                                let (hv, sel) = (hover(&t), selected_bg(&t));
                                let (_, r) = ui
                                    .column()
                                    .w_fill()
                                    .px(10)
                                    .py(6)
                                    .rounded(6)
                                    .when(on, |c| c.bg(sel))
                                    .hover(move |s| if on { s } else { s.bg(hv) })
                                    .children_with_response(|ui| {
                                        ui.text(crate::clock::describe(v.at, now)).text_size(13).text_color(if on { rgb(t.accent) } else { rgb(t.text) });
                                        if i == 0 {
                                            ui.text("最近一次保存").text_size(11).text_color(rgb(t.text_faint));
                                        }
                                    });
                                if r.clicked() {
                                    pick = Some(i);
                                }
                            }
                        });
                        ui.row().w(1).h_fill().bg(rgb(t.border)).children(|_| {});
                        let rows = if empty { 0 } else { h.lines.len() };
                        if empty {
                            ui.column().fill().p(16).children(|ui| {
                                ui.text("和当前内容一样").text_size(13).text_color(rgb(t.text_faint));
                            });
                        } else {
                            ui.list(rows).row_height(20).fill().show(|ui, i| {
                                let (mark, text, bg, fg) = match &h.lines[i] {
                                    Line::Same(s) => (" ", s.clone(), None, t.text_muted),
                                    Line::Added(s) => ("+", s.clone(), Some(t.success), t.text),
                                    Line::Removed(s) => ("−", s.clone(), Some(t.danger), t.text),
                                    Line::Skip(n) => ("", format!("⋯ {n} 行未改动"), None, t.text_faint),
                                };
                                ui.row().w_fill().h(20).px(10).items_center().when_some(bg, |c, b| c.bg(rgb(b).alpha(0.12))).children(|ui| {
                                    ui.text(mark).mono().text_size(12.5).w(16).text_color(rgb(bg.unwrap_or(t.text_faint)));
                                    ui.text(&text).mono().text_size(12.5).text_color(rgb(fg)).truncate();
                                });
                            });
                        }
                    });
                    ui.row().w_fill().h(1).bg(rgb(t.border)).children(|_| {});
                    ui.row().w_fill().px(18).py(12).gap(8).children(|ui| {
                        ui.spacer();
                        close = ui.button("关闭").outline().clicked();
                        restore = ui.button("恢复此版本").primary().clicked();
                    });
                });
            on_card = card.hovered();
        });
        if let Some(i) = pick {
            self.pick_version(i);
        }
        if restore {
            self.restore_version();
        } else if close || (scrim.clicked() && !on_card) {
            self.history = None;
            self.focus_editor();
        }
    }
}
