//! 设置里的「快捷键」页：点一条命令开始录制，按下的组合键只显示最后一次；完成、取消、清除，
//! 和不同于默认时才出现的「恢复默认」。

use cpui::{Shortcut, Ui};

use super::keymap;
use super::look::{hover, icon, rgb, selected_bg};
use super::{Cmd, Workbench};

/// 正在给哪条命令录快捷键，和最后一次按下的组合。
pub(crate) struct Recording {
    cmd: Cmd,
    combo: Option<String>,
}

/// 录制时按钮的动作。
enum Pick {
    Start(Cmd),
    Done,
    Cancel,
    Clear,
    Reset,
}

impl Workbench {
    /// 录制中收到的按键：Esc 取消，其余记下最后一次的组合。返回是否用掉了这个键。
    pub(crate) fn record_key(&mut self, s: Shortcut) -> bool {
        let Some(rec) = self.recording.as_mut() else { return false };
        if s.key == cpui::KeyCode::Named(cpui::Key::Escape) && !(s.mods.ctrl || s.mods.alt || s.mods.shift) {
            self.recording = None;
            return true;
        }
        if let Some(text) = keymap::write(s) {
            rec.combo = Some(text);
        }
        true
    }

    pub(super) fn keys_page(&mut self, ui: &mut Ui<'_>) {
        let t = self.theme.clone();
        let mut pick = None;
        ui.row().pb(6).children(|ui| {
            ui.text("点一条命令，再按下新的组合键；Esc 取消。").text_size(11.5).text_color(rgb(t.text_faint));
        });
        for cmd in keymap::commands() {
            let (name, default) = cmd.info();
            let current = keymap::label(cmd);
            let recording = self.recording.as_ref().filter(|r| r.cmd == cmd);
            let (h, sel) = (hover(&t), selected_bg(&t));
            let on = recording.is_some();
            ui.key(("key-row", keymap::id(cmd)), |ui| {
                let (_, r) = ui
                    .column()
                    .w_fill()
                    .px(8)
                    .py(5)
                    .gap(6)
                    .rounded(6)
                    .when(on, |c| c.bg(sel))
                    .hover(move |s| if on { s } else { s.bg(h) })
                    .children_with_response(|ui| {
                        ui.row().w_fill().gap(10).items_center().children(|ui| {
                            ui.glyph(icon(cmd.icon()), 14.0, rgb(t.text_muted));
                            ui.text(name).text_size(13).text_color(rgb(t.text)).w_fill();
                            let (text, color) = match recording {
                                Some(Recording { combo: Some(c), .. }) => (c.clone(), t.accent),
                                Some(_) => ("请按下组合键…".to_string(), t.text_faint),
                                None if current.is_empty() => ("未设置".to_string(), t.text_faint),
                                None => (current.clone(), if keymap::changed(cmd) { t.accent } else { t.text_muted }),
                            };
                            ui.row()
                                .px(8)
                                .py(2)
                                .rounded(4)
                                .border(1, rgb(if on { t.accent } else { t.border }))
                                .children(|ui| {
                                    ui.text(text).text_size(12).text_color(rgb(color));
                                });
                        });
                        let Some(rec) = recording else { return };
                        let owner = rec.combo.as_deref().and_then(keymap::parse).and_then(keymap::lookup).filter(|&c| c != cmd);
                        if let Some(other) = owner {
                            ui.row().pl(24).children(|ui| {
                                ui.text(format_args!("已用于「{}」，完成后从那里移除", other.info().0))
                                    .text_size(11.5)
                                    .text_color(rgb(t.text_faint));
                            });
                        }
                        ui.row().w_fill().gap(6).pl(24).items_center().children(|ui| {
                            if ui.button("完成").small().disabled(rec.combo.is_none()).clicked() {
                                pick = Some(Pick::Done);
                            }
                            if ui.button("取消").outline().small().clicked() {
                                pick = Some(Pick::Cancel);
                            }
                            if !current.is_empty() && ui.button("清除").ghost().small().clicked() {
                                pick = Some(Pick::Clear);
                            }
                            if current != default && ui.button("恢复默认").ghost().small().clicked() {
                                pick = Some(Pick::Reset);
                            }
                        });
                    });
                if !on && r.clicked() {
                    pick = Some(Pick::Start(cmd));
                }
            });
        }
        if let Some(p) = pick {
            self.apply_pick(p);
        }
    }

    fn apply_pick(&mut self, pick: Pick) {
        let cmd = self.recording.as_ref().map(|r| r.cmd);
        match (pick, cmd) {
            (Pick::Start(c), _) => self.recording = Some(Recording { cmd: c, combo: None }),
            (Pick::Cancel, _) => self.recording = None,
            (Pick::Done, Some(c)) => {
                let Some(combo) = self.recording.take().and_then(|r| r.combo) else { return };
                if let Some(other) = keymap::parse(&combo).and_then(keymap::lookup).filter(|&o| o != c) {
                    self.set_key(other, String::new());
                }
                self.set_key(c, combo);
            }
            (Pick::Clear, Some(c)) => {
                self.recording = None;
                self.set_key(c, String::new());
            }
            (Pick::Reset, Some(c)) => {
                self.recording = None;
                self.set_key(c, c.info().1.to_string());
            }
            _ => {}
        }
    }

    /// 改一条命令的快捷键；和默认相同时不再单独记。
    fn set_key(&mut self, cmd: Cmd, combo: String) {
        let id = keymap::id(cmd);
        if combo == cmd.info().1 {
            self.settings.keys.remove(&id);
        } else {
            self.settings.keys.insert(id, combo);
        }
        keymap::install(&self.settings.keys);
        self.configure_all();
    }
}
