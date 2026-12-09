//! 崩溃恢复与外部修改：定时把未保存的改动写成草稿；启动时发现草稿就问要不要恢复；
//! 文件在外面被改了：没改动直接重载，有改动先三路合并，冲突时让用户选。

use std::path::PathBuf;
use std::time::Duration;

use super::Workbench;
use super::confirm::{Choice, Confirm};
use super::Tab;
use crate::session::{self, Recovery};

/// 写草稿、查外部修改的间隔。
pub(crate) const TICK: Duration = Duration::from_secs(3);

impl Workbench {
    pub(crate) fn write_drafts(&mut self) {
        for i in 0..self.tabs.len() {
            if !self.tabs[i].editor.dirty() {
                clear_recovery_slot(&mut self.tabs[i].slot);
                continue;
            }
            let e = &self.tabs[i].editor;
            let rec = Recovery {
                path: e.path.as_ref().map(|p| p.to_string_lossy().into_owned()),
                text: e.text(),
                cursor: e.engine.buffer().selection().head,
                saved_at: session::now(),
            };
            let slot = self.tabs[i]
                .slot
                .get_or_insert_with(session::next_recovery_slot)
                .clone();
            let _ = session::write_recovery(&slot, &rec);
        }
    }

    pub(crate) fn offer_recovery(&mut self) {
        let drafts: Vec<(String, Recovery)> = session::recoverable_slots()
            .into_iter()
            .filter_map(|slot| Some((slot.clone(), session::read_recovery(&slot)?)))
            .collect();
        if drafts.is_empty() {
            return;
        }
        let n = drafts.len();
        let c = Confirm::choices(&format!("发现 {n} 份上次未保存的草稿"), "可能是程序意外退出。要恢复吗？", &["恢复", "丢弃"], move |w, choice, _| {
            for (slot, rec) in drafts {
                if choice == Choice::Button(1) {
                    session::clear_recovery(&slot);
                    continue;
                }
                if choice != Choice::Button(0) {
                    continue;
                }
                let path = rec.path.map(PathBuf::from).filter(|path| path.exists());
                let target = match path.map(|path| antheia_io::canonical(&path)) {
                    Some(path) => {
                        let open_tab = w
                            .tabs
                            .iter()
                            .position(|tab| tab.editor.path.as_deref() == Some(path.as_path()));
                        match open_tab {
                            Some(index) if !w.tabs[index].editor.dirty() => index,
                            Some(_) => {
                                w.new_tab();
                                w.active
                            }
                            None => {
                                w.open_path(path.clone());
                                w.tabs
                                    .iter()
                                    .position(|tab| tab.editor.path.as_deref() == Some(path.as_path()))
                                    .unwrap_or_else(|| {
                                        w.new_tab();
                                        w.active
                                    })
                            }
                        }
                    }
                    None => {
                        w.new_tab();
                        w.active
                    }
                };
                w.active = target;
                let tab = &mut w.tabs[target];
                tab.editor.set_text(&rec.text);
                tab.editor.reveal(rec.cursor);
                tab.slot = Some(slot);
            }
        });
        self.ask(c);
    }

    pub(crate) fn check_external(&mut self) {
        for i in 0..self.tabs.len() {
            let Some(change) = self.tabs[i].watcher.as_ref().and_then(|w| w.try_recv()) else { continue };
            let Ok((disk, encoding, eol)) = antheia_io::read_text(&change.path) else { continue };
            let post = self.post();
            let tab = &mut self.tabs[i];
            match reconcile_external(&mut tab.editor, &mut tab.base, &mut tab.encoding, &mut tab.eol, disk, encoding, eol) {
                ExternalReconcile::Unchanged => {}
                ExternalReconcile::AlreadySaved => {
                    clear_recovery_slot(&mut tab.slot);
                    tab.autosave_at = None;
                    let path = change.path;
                    crate::history::record(&path, tab.base.clone(), move |error| post(super::Job::Toast(error)));
                }
                ExternalReconcile::Reloaded => {
                    clear_recovery_slot(&mut tab.slot);
                    tab.autosave_at = None;
                    self.toast("文件已在外部修改，已重新载入");
                }
                ExternalReconcile::Merged => {
                    if !tab.editor.dirty() {
                        clear_recovery_slot(&mut tab.slot);
                        tab.autosave_at = None;
                    }
                    self.toast("文件已在外部修改，已与你的改动合并");
                }
                ExternalReconcile::Conflict { disk, encoding, eol, merged } => {
                    let name = self.tab_name(i);
                    let id = self.tabs[i].id;
                    let c = Confirm::choices(&format!("「{name}」在外部被修改，且与你的改动冲突"), "选择保留哪一份。", &["合并（标出冲突）", "载入磁盘版本", "保留我的"], move |w, choice, _| {
                        let Some(t) = w.tabs.iter_mut().find(|t| t.id == id) else { return };
                        t.base = disk.clone();
                        t.encoding = encoding;
                        t.eol = eol;
                        match choice {
                            Choice::Button(0) => {
                                t.editor.set_text(&merged.text);
                            }
                            Choice::Button(1) => {
                                t.editor.set_text(&disk);
                                t.editor.mark_saved();
                                t.autosave_at = None;
                                clear_recovery_slot(&mut t.slot);
                            }
                            Choice::Button(2) => {}
                            Choice::Button(_) => {}
                            Choice::Cancel => {}
                        }
                    });
                    self.ask(c);
                    return;
                }
            }
        }
    }
}

enum ExternalReconcile {
    Unchanged,
    AlreadySaved,
    Reloaded,
    Merged,
    Conflict {
        disk: String,
        encoding: antheia_io::Encoding,
        eol: antheia_io::Eol,
        merged: crate::merge::MergeResult,
    },
}

fn reconcile_external(
    editor: &mut antheia_view::DocEditor,
    base: &mut String,
    tab_encoding: &mut antheia_io::Encoding,
    tab_eol: &mut antheia_io::Eol,
    disk: String,
    encoding: antheia_io::Encoding,
    eol: antheia_io::Eol,
) -> ExternalReconcile {
    let ours = editor.text();
    let was_dirty = editor.dirty();
    if disk == ours {
        *base = disk;
        *tab_encoding = encoding;
        *tab_eol = eol;
        if was_dirty {
            editor.mark_saved();
            return ExternalReconcile::AlreadySaved;
        }
        return ExternalReconcile::Unchanged;
    }
    if disk == *base {
        *tab_encoding = encoding;
        *tab_eol = eol;
        return ExternalReconcile::Unchanged;
    }
    if !editor.dirty() {
        *tab_encoding = encoding;
        *tab_eol = eol;
        editor.set_text(&disk);
        editor.mark_saved();
        *base = disk;
        return ExternalReconcile::Reloaded;
    }
    let merged = crate::merge::diff3(base, &ours, &disk);
    if merged.conflicts > 0 {
        return ExternalReconcile::Conflict { disk, encoding, eol, merged };
    }
    *tab_encoding = encoding;
    *tab_eol = eol;
    editor.set_text(&merged.text);
    *base = disk.clone();
    if merged.text == disk {
        editor.mark_saved();
    }
    ExternalReconcile::Merged
}

fn clear_recovery_slot(slot: &mut Option<String>) {
    if let Some(slot) = slot.take() {
        session::clear_recovery(&slot);
    }
}

pub(super) fn clear_clean_recovery(tab: &mut Tab) {
    if !tab.editor.dirty() {
        clear_recovery_slot(&mut tab.slot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use antheia_io::{Encoding, Eol};

    #[test]
    fn external_eol_only_change_updates_save_format_and_preserves_dirty_text() {
        assert_external_format_change_saves(Encoding::Utf8, Eol::Lf, Encoding::Utf8, Eol::Crlf);
    }

    #[test]
    fn external_encoding_only_change_updates_save_format_and_preserves_dirty_text() {
        assert_external_format_change_saves(Encoding::Utf8, Eol::Lf, Encoding::Utf8Bom, Eol::Lf);
    }

    fn assert_external_format_change_saves(
        original_encoding: Encoding,
        original_eol: Eol,
        external_encoding: Encoding,
        external_eol: Eol,
    ) {
        let dir = std::env::temp_dir().join(format!("antheia-external-format-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("note.md");
        let base_text = "base\n";
        antheia_io::write_atomic_encoded(&path, &original_eol.apply(base_text), original_encoding).unwrap();
        antheia_io::write_atomic_encoded(&path, &external_eol.apply(base_text), external_encoding).unwrap();

        let mut editor = antheia_view::DocEditor::new(base_text, Some(path.clone()));
        editor.mark_saved();
        editor.insert("local ");
        let mut base = base_text.to_string();
        let mut encoding = original_encoding;
        let mut eol = original_eol;
        let (disk, encoding_on_disk, eol_on_disk) = antheia_io::read_text(&path).unwrap();

        let outcome = reconcile_external(&mut editor, &mut base, &mut encoding, &mut eol, disk, encoding_on_disk, eol_on_disk);

        assert!(matches!(outcome, ExternalReconcile::Unchanged));
        assert!(editor.dirty());
        assert_eq!(encoding, external_encoding);
        assert_eq!(eol, external_eol);
        let saved_text = editor.text();
        antheia_io::write_atomic_encoded_if_unchanged(
            &path,
            &eol.apply(&saved_text),
            encoding,
            &base,
            eol,
        )
        .unwrap();
        assert_eq!(antheia_io::read_text(&path).unwrap(), (saved_text, encoding, eol));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn external_content_equal_to_dirty_text_becomes_saved() {
        let mut editor = antheia_view::DocEditor::new("base", None);
        editor.mark_saved();
        editor.insert("changed");
        let mut base = "base".to_string();
        let text = editor.text();

        let outcome = reconcile_external(&mut editor, &mut base, &mut Encoding::Utf8, &mut Eol::Lf, text.clone(), Encoding::Utf8, Eol::Lf);

        assert!(matches!(outcome, ExternalReconcile::AlreadySaved));
        assert!(!editor.dirty());
        assert_eq!(base, text);
    }

    #[test]
    fn clearing_clean_recovery_removes_stale_snapshot() {
        let recovery_slot = session::next_recovery_slot();
        let recovery = Recovery { path: None, text: "stale".into(), cursor: 0, saved_at: 0 };
        session::write_recovery(&recovery_slot, &recovery).unwrap();
        let mut slot = Some(recovery_slot.clone());

        clear_recovery_slot(&mut slot);

        assert!(slot.is_none());
        assert!(session::read_recovery(&recovery_slot).is_none());
    }
}
