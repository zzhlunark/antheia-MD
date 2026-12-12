//! 设置里的「快捷键」页：一行一条命令，右侧按键画成一个个键帽。点一行开始录制，按下的组合键只显示
//! 最后一次；完成、取消、清除，和不同于默认时才出现的「恢复默认」（悬停时行尾也有一个小按钮）。

use std::time::Instant;

use antheia_theme::motion::{self as m, FAST, MICRO, RECORD_PULSE};
use antheia_theme::Theme;
use cpui::{Color, Rect, Shortcut, Ui};

use super::controls::icon_button;
use super::keymap;
use super::look::{hover, icon, motion, rgb, selected_bg};
use super::{Cmd, Workbench};

/// 正在给哪条命令录快捷键，和最后一次按下的组合。
pub(crate) struct Recording {
    cmd: Cmd,
    combo: Option<String>,
    since: Instant,
}

/// 录制时按钮的动作。
enum Pick {
    Start(Cmd),
    Done,
    Cancel,
    Clear,
    Reset,
    /// 悬停时行尾的小按钮：不进录制，直接恢复默认。
    ResetRow(Cmd),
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
            let name = cmd.info().0;
            let default = keymap::default_key(cmd);
            let current = keymap::label(cmd);
            let recording = self.recording.as_ref().filter(|r| r.cmd == cmd);
            let on = recording.is_some();
            let modified = keymap::changed(cmd);
            ui.key(("key-row", keymap::id(cmd)), |ui| {
                // 上一帧行的范围：悬停时才露出「恢复默认」。
                let last = ui.local("rect", || None::<Rect>);
                let hot = !on && last.is_some_and(|r| ui.input().pointer.is_some_and(|(x, y)| r.contains(x, y)));
                let tint = ui.animate_with("tint", if on { 1.0 } else { 0.0 }, motion(FAST));
                let (h, sel) = (hover(&t), selected_bg(&t));
                let mut reset = false;
                let (_, r) = ui
                    .column()
                    .w_fill()
                    .px(8)
                    .py(5)
                    .gap(6)
                    .rounded(6)
                    .when(tint > 0.01, |c| c.bg(sel.alpha(sel.a * tint)))
                    .hover(move |s| if on { s } else { s.bg(h) })
                    .children_with_response(|ui| {
                        ui.row().w_fill().h(24).gap(10).items_center().children(|ui| {
                            ui.glyph(icon(cmd.icon()), 14.0, rgb(t.text_muted));
                            ui.text(name).text_size(13).text_color(rgb(t.text)).w_fill();
                            let k = ui.animate_with("reset", if hot && modified { 1.0 } else { 0.0 }, motion(if hot { FAST } else { MICRO }));
                            if k > 0.01 {
                                ui.row().opacity(k).children(|ui| {
                                    reset = icon_button(ui, &t, "undo-2", "恢复默认", 22.0, false).clicked();
                                });
                            }
                            match recording {
                                Some(Recording { combo: Some(c), .. }) => keycaps(ui, &t, c, rgb(t.accent)),
                                Some(rec) => placeholder(ui, &t, rec.since),
                                None if current.is_empty() => {
                                    ui.text("未设置").text_size(12).text_color(rgb(t.text_faint));
                                }
                                None => keycaps(ui, &t, &current, rgb(if modified { t.accent } else { t.text_muted })),
                            }
                        });
                        let Some(rec) = recording else { return };
                        let owner = rec.combo.as_deref().and_then(keymap::parse).and_then(keymap::lookup).filter(|&c| c != cmd);
                        if let Some(other) = owner {
                            ui.row().pl(24).gap(6).items_center().children(|ui| {
                                ui.glyph(icon("info"), 12.0, rgb(t.warning));
                                ui.text(format_args!("与「{}」冲突，完成后从那里移除", other.info().0))
                                    .text_size(11.5)
                                    .text_color(rgb(t.warning));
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
                            if current != default.as_ref() && ui.button("恢复默认").ghost().small().clicked() {
                                pick = Some(Pick::Reset);
                            }
                        });
                    });
                ui.local_mut("rect", || None, |v| *v = Some(r.rect()));
                if reset {
                    pick = Some(Pick::ResetRow(cmd));
                } else if !on && r.clicked() {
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
            (Pick::Start(c), _) => self.recording = Some(Recording { cmd: c, combo: None, since: Instant::now() }),
            (Pick::ResetRow(c), _) => self.restore_key(c),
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
                self.restore_key(c);
            }
            _ => {}
        }
    }

    /// 改一条命令的快捷键；和默认相同时不再单独记。
    fn set_key(&mut self, cmd: Cmd, combo: String) {
        let id = keymap::id(cmd);
        if combo == keymap::default_key(cmd).as_ref() {
            self.settings.keys.remove(&id);
        } else {
            self.settings.keys.insert(id, combo);
        }
        keymap::install(&self.settings.keys);
        self.configure_all();
    }

    fn restore_key(&mut self, cmd: Cmd) {
        let default = keymap::default_key(cmd).into_owned();
        if let Some(other) = keymap::parse(&default).and_then(keymap::lookup).filter(|&other| other != cmd) {
            self.set_key(other, String::new());
        }
        self.set_key(cmd, default);
    }
}

/// 一串键帽：每个键一个圆角小块，底下 2px 键沿比面暗一档。
fn keycaps(ui: &mut Ui<'_>, t: &Theme, combo: &str, color: Color) {
    ui.row().gap(4).items_center().children(|ui| {
        for cap in keymap::caps(combo) {
            ui.column().rounded(4).border(1, rgb(t.keycap_border)).bg(rgb(t.keycap_lip)).pb(2).children(|ui| {
                ui.row().h(17).min_w(18).px(5).center().rounded(3).bg(rgb(t.keycap_bg)).children(|ui| {
                    ui.text(cap).text_size(11).text_color(color);
                });
            });
        }
    });
}

/// 录制中还没按键：一明一暗的「按下快捷键…」，减少动效时常亮。
fn placeholder(ui: &mut Ui<'_>, t: &Theme, since: Instant) {
    let a = pulse(since.elapsed().as_secs_f32(), m::reduced());
    if !m::reduced() {
        // 只在录制时要帧，停止录制即停。
        ui.request_repaint_after(std::time::Duration::from_millis(33));
    }
    let accent = rgb(t.accent);
    ui.row().h(21).px(8).center().rounded(4).border(1, accent.alpha(0.35 + 0.4 * a)).children(|ui| {
        ui.text("按下快捷键…").text_size(11.5).text_color(accent.alpha(0.4 + 0.6 * a));
    });
}

/// 呼吸亮度 0..=1：从最亮开始，周期 [`RECORD_PULSE`]。
fn pulse(secs: f32, reduced: bool) -> f32 {
    if reduced {
        return 1.0;
    }
    let phase = secs / RECORD_PULSE.as_secs_f32() * std::f32::consts::TAU;
    0.5 + 0.5 * phase.cos()
}

#[cfg(test)]
mod tests {
    use super::{Pick, Workbench, keymap, pulse};
    use crate::shell::commands::Cmd;

    #[test]
    fn pulse_starts_bright_and_stays_in_range() {
        assert_eq!(pulse(0.0, false), 1.0);
        assert!(pulse(0.6, false) < 0.01);
        assert_eq!(pulse(0.6, true), 1.0);
        for i in 0..50 {
            let v = pulse(i as f32 * 0.07, false);
            assert!((0.0..=1.0).contains(&v));
        }
    }

    #[test]
    fn restoring_default_key_clears_its_current_owner() {
        let mut workbench = Workbench::new(Vec::new());
        let prior = workbench.settings.keys.clone();
        let new_key = keymap::default_key(Cmd::New).into_owned();
        let save_key = keymap::default_key(Cmd::Save).into_owned();
        workbench.apply_pick(Pick::Start(Cmd::Save));
        workbench.recording.as_mut().unwrap().combo = Some(new_key);
        workbench.apply_pick(Pick::Done);

        workbench.apply_pick(Pick::Start(Cmd::New));
        workbench.recording.as_mut().unwrap().combo = Some(save_key.clone());
        workbench.apply_pick(Pick::Done);
        workbench.apply_pick(Pick::ResetRow(Cmd::Save));

        let shortcut = keymap::parse(&save_key).unwrap();
        assert_eq!(keymap::lookup(shortcut), Some(Cmd::Save));
        assert!(!keymap::changed(Cmd::Save));
        assert_eq!(keymap::label(Cmd::New), "");

        workbench.apply_pick(Pick::Start(Cmd::New));
        workbench.recording.as_mut().unwrap().combo = Some(save_key);
        workbench.apply_pick(Pick::Done);
        workbench.apply_pick(Pick::Start(Cmd::Save));
        workbench.apply_pick(Pick::Reset);

        assert_eq!(keymap::lookup(shortcut), Some(Cmd::Save));
        assert!(!keymap::changed(Cmd::Save));
        assert_eq!(keymap::label(Cmd::New), "");
        keymap::install(&prior);
    }
}
