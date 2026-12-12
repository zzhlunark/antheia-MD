use cpui::{Key, KeyCode, Shortcut, Ui};

use super::Workbench;

impl Workbench {
    /// 外壳的快捷键：浮层优先，其次是命令表。
    pub(super) fn shortcuts(&mut self, ui: &mut Ui<'_>, keys: Vec<Shortcut>) {
        for shortcut in keys {
            let named = |key| {
                shortcut.key == KeyCode::Named(key) && !(shortcut.mods.ctrl || shortcut.mods.alt)
            };
            if self.show_settings && self.record_key(shortcut) {
                continue;
            }
            if self.confirm.is_some() {
                if named(Key::Enter) {
                    self.finish_confirm(true);
                } else if named(Key::Escape) {
                    self.finish_confirm(false);
                }
                continue;
            }
            if self.link_dialog.is_some() {
                if named(Key::Enter) {
                    self.finish_link(true);
                } else if named(Key::Escape) {
                    self.finish_link(false);
                }
                continue;
            }
            if self.history.is_some() {
                self.history_key(shortcut);
                continue;
            }
            if self.renaming.is_some() {
                if named(Key::Enter) {
                    self.commit_rename();
                } else if named(Key::Escape) {
                    self.renaming = None;
                    self.focus_editor();
                }
                continue;
            }
            if named(Key::Escape)
                && (self.menu.is_some() || self.show_settings || self.table_picker.is_some())
            {
                self.menu = None;
                self.table_picker = None;
                self.show_settings = false;
                self.focus_editor();
                continue;
            }
            if self.menu.is_some() {
                self.menu = None;
            }
            if self.show_settings {
                continue;
            }
            if self.palette.is_some() && self.palette_key(shortcut) {
                continue;
            }
            if self.find.is_some() && self.find_key(shortcut) {
                continue;
            }
            if let Some(command) = super::keymap::lookup(shortcut) {
                if command.needs_editor() && !self.editor().is_focused() {
                    continue;
                }
                command.run(self, ui);
            }
        }
    }
}
