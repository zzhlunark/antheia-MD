//! 崩溃恢复与外部修改：定时把未保存的改动写成草稿；启动时发现草稿就问要不要恢复；
//! 文件在外面被改了：没改动直接重载，有改动先三路合并，冲突时让用户选。

use std::path::PathBuf;
use std::time::Duration;

use super::Workbench;
use super::confirm::{Choice, Confirm};
use crate::session::{self, Recovery};

/// 写草稿、查外部修改的间隔。
pub(crate) const TICK: Duration = Duration::from_secs(3);

impl Workbench {
    pub(crate) fn write_drafts(&mut self) {
        for i in 0..self.tabs.len() {
            let e = &self.tabs[i].editor;
            if !e.dirty() {
                continue;
            }
            let rec = Recovery {
                path: e.path.as_ref().map(|p| p.to_string_lossy().into_owned()),
                text: e.text(),
                cursor: e.engine.buffer().selection().head,
                saved_at: session::now(),
            };
            let slot = *self.tabs[i].slot.get_or_insert_with(session::next_recovery_slot);
            session::write_recovery(slot, &rec);
        }
    }

    pub(crate) fn offer_recovery(&mut self) {
        let drafts: Vec<(usize, Recovery)> = session::recoverable_slots().into_iter().filter_map(|s| Some((s, session::read_recovery(s)?))).collect();
        if drafts.is_empty() {
            return;
        }
        let n = drafts.len();
        let c = Confirm::choices(&format!("发现 {n} 份上次未保存的草稿"), "可能是程序意外退出。要恢复吗？", &["恢复", "丢弃"], move |w, choice, _| {
            for (slot, rec) in drafts {
                session::clear_recovery(slot);
                if choice != Choice::Button(0) {
                    continue;
                }
                match rec.path.map(PathBuf::from).filter(|p| p.exists()) {
                    Some(p) => {
                        w.open_path(p);
                        let e = w.editor_mut();
                        e.set_text(&rec.text);
                        e.reveal(rec.cursor);
                    }
                    None => {
                        w.new_tab();
                        w.editor_mut().insert(&rec.text);
                    }
                }
            }
        });
        self.ask(c);
    }

    pub(crate) fn check_external(&mut self) {
        for i in 0..self.tabs.len() {
            let Some(change) = self.tabs[i].watcher.as_ref().and_then(|w| w.try_recv()) else { continue };
            let Ok((disk, _, _)) = antheia_io::read_text(&change.path) else { continue };
            let disk = disk.replace("\r\n", "\n");
            let tab = &mut self.tabs[i];
            let ours = tab.editor.text();
            if disk == ours || disk == tab.base {
                continue; // 我们自己刚保存的，或内容没变。
            }
            if !tab.editor.dirty() {
                tab.editor.set_text(&disk);
                tab.editor.mark_saved();
                tab.base = disk;
                self.toast("文件已在外部修改，已重新载入");
                continue;
            }
            let merged = crate::merge::diff3(&tab.base, &ours, &disk);
            if merged.conflicts == 0 {
                tab.editor.set_text(&merged.text);
                tab.base = disk;
                self.toast("文件已在外部修改，已与你的改动合并");
                continue;
            }
            let name = self.tab_name(i);
            let id = self.tabs[i].id;
            let c = Confirm::choices(&format!("「{name}」在外部被修改，且与你的改动冲突"), "选择保留哪一份。", &["合并（标出冲突）", "载入磁盘版本", "保留我的"], move |w, choice, _| {
                let Some(t) = w.tabs.iter_mut().find(|t| t.id == id) else { return };
                t.base = disk.clone();
                match choice {
                    Choice::Button(0) => t.editor.set_text(&merged.text),
                    Choice::Button(1) => {
                        t.editor.set_text(&disk);
                        t.editor.mark_saved();
                    }
                    _ => {}
                }
            });
            self.ask(c);
            return;
        }
    }
}
