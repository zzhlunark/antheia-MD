//! 按键 → 引擎命令。只处理非文字键；可打印字符走文字与输入法通道（`ime.rs`）。
//!
//! 快捷键与 Typora 对齐：Ctrl+B/I/` /Shift+` 、Ctrl+Shift+K 删除线、Ctrl+Shift+H 高亮。

use antheia_engine::{Mark, Step};
use cpui::{Key, KeyCode, Shortcut};

use crate::editor::DocEditor;

impl DocEditor {
    /// 处理一个按键；编辑器认得它时返回 `true`（外壳就不再拿它当命令）。
    pub(crate) fn on_key(&mut self, s: Shortcut) -> bool {
        let ctrl = s.mods.ctrl || s.mods.cmd;
        let (shift, alt) = (s.mods.shift, s.mods.alt);
        if self.cropping() {
            match s.key {
                KeyCode::Named(Key::Enter) => {
                    if let Err(e) = self.apply_crop() {
                        eprintln!("裁剪失败：{e}");
                    }
                }
                KeyCode::Named(Key::Escape) => self.cancel_crop(),
                _ => {}
            }
            return true;
        }
        #[cfg(target_os = "macos")]
        if self.mac_navigation(s) {
            return true;
        }
        if alt {
            return false;
        }
        let page = self.viewport_h * 0.85;
        let typing = self.typing;
        let e = &mut self.engine;
        let mut keep_goal = false;
        match (s.key, ctrl) {
            (KeyCode::Named(Key::Enter), false) => e.enter(shift),
            (KeyCode::Named(Key::Backspace), false) => {
                if !(typing.auto_pair && e.delete_pair()) {
                    e.backspace();
                }
            }
            (KeyCode::Named(Key::Delete), false) => e.delete_forward(),
            (KeyCode::Named(Key::Left | Key::WordLeft), _) => {
                let word = ctrl || s.key == KeyCode::Named(Key::WordLeft);
                e.move_horizontal(false, if word { Step::Word } else { Step::Char }, shift)
            }
            (KeyCode::Named(Key::Right | Key::WordRight), _) => {
                let word = ctrl || s.key == KeyCode::Named(Key::WordRight);
                e.move_horizontal(true, if word { Step::Word } else { Step::Char }, shift)
            }
            (KeyCode::Named(Key::Home), false) => e.move_horizontal(false, Step::Line, shift),
            (KeyCode::Named(Key::End), false) => e.move_horizontal(true, Step::Line, shift),
            (KeyCode::Named(Key::Home), true) => e.set_selection(sel_to(e, 0, shift)),
            (KeyCode::Named(Key::End), true) => {
                let len = e.buffer().len();
                e.set_selection(sel_to(e, len, shift));
            }
            (KeyCode::Named(k @ (Key::Up | Key::Down)), false) => {
                self.goal_x = e.move_vertical(k == Key::Down, shift, self.goal_x);
                keep_goal = true;
            }
            (KeyCode::Named(k @ (Key::PageUp | Key::PageDown)), false) => {
                // 翻页：光标按同一 x 落到一屏之外，视口随光标跟过去。
                let dy = if k == Key::PageDown { page } else { -page };
                if let Some((x, y, h)) = e.caret_point()
                    && let Some(at) = e.laid().and_then(|l| l.hit(x, (y + h / 2.0 + dy).max(0.0))).and_then(|h| h.source)
                {
                    e.set_selection(sel_to(e, at, shift));
                }
            }
            (KeyCode::Named(Key::Tab), false) => e.tab(shift),
            (KeyCode::Named(Key::Escape), false) => {
                let head = e.buffer().selection().head;
                e.set_selection(antheia_engine::text::Selection::caret(head));
            }
            (KeyCode::Named(Key::SelectAll), _) | (KeyCode::Char('a'), true) => e.select_all(),
            (KeyCode::Char('z'), true) if shift => drop(e.redo()),
            (KeyCode::Char('z'), true) => drop(e.undo()),
            (KeyCode::Char('y'), true) => drop(e.redo()),
            (KeyCode::Char('b'), true) => e.toggle_mark(Mark::Strong),
            (KeyCode::Char('i'), true) if !shift => e.toggle_mark(Mark::Emphasis),
            (KeyCode::Char('`'), true) => e.toggle_mark(Mark::Code),
            (KeyCode::Char('k'), true) if shift => e.toggle_mark(Mark::Strike),
            (KeyCode::Char('h'), true) if shift => e.toggle_mark(Mark::Highlight),
            (KeyCode::Named(Key::Copy), _) | (KeyCode::Char('c'), true) if !shift => {
                self.copy();
                return true;
            }
            (KeyCode::Named(Key::Cut), _) | (KeyCode::Char('x'), true) if !shift => {
                self.cut();
                return true;
            }
            (KeyCode::Char('v'), true) if !shift => {
                self.paste_request = true;
                return true;
            }
            (KeyCode::Char('=' | '+'), true) => self.base = (self.base + 1.0).min(28.0),
            (KeyCode::Char('-'), true) if !shift => self.base = (self.base - 1.0).max(11.0),
            _ => return false,
        }
        self.touched(keep_goal);
        true
    }

    #[cfg(target_os = "macos")]
    fn mac_navigation(&mut self, s: Shortcut) -> bool {
        let e = &mut self.engine;
        let extend = s.mods.shift;
        match (s.key, s.mods.cmd, s.mods.alt, s.mods.ctrl) {
            (KeyCode::Named(k @ (Key::Left | Key::Right)), true, false, false) => {
                e.move_horizontal(k == Key::Right, Step::Line, extend);
            }
            (KeyCode::Named(k @ (Key::Up | Key::Down)), true, false, false) => {
                let at = if k == Key::Down { e.buffer().len() } else { 0 };
                e.set_selection(sel_to(e, at, extend));
            }
            (KeyCode::Named(k @ (Key::Left | Key::WordLeft | Key::Right | Key::WordRight)), false, true, false) => {
                e.move_horizontal(matches!(k, Key::Right | Key::WordRight), Step::Word, extend);
            }
            (KeyCode::Named(k @ (Key::Backspace | Key::Delete)), false, true, false) => {
                let forward = k == Key::Delete;
                if e.buffer().selection().is_empty() {
                    e.move_horizontal(forward, Step::Word, true);
                }
                if forward {
                    e.delete_forward();
                } else {
                    e.backspace();
                }
            }
            _ => return false,
        }
        self.touched(false);
        true
    }

    /// 保存到原文件（UTF-8）；没有路径时什么也不做。外壳另有按编码保存与「另存为」。
    pub fn save(&mut self) {
        if let Some(path) = &self.path
            && let Err(err) = std::fs::write(path, self.engine.buffer().text())
        {
            eprintln!("保存失败：{err}");
            return;
        }
        self.mark_saved();
    }

    /// 自上次保存后是否有改动。
    pub fn dirty(&self) -> bool {
        self.saved_gen != self.engine.buffer().generation()
    }
}

fn sel_to(e: &antheia_engine::Engine, at: usize, extend: bool) -> antheia_engine::text::Selection {
    let anchor = if extend { e.buffer().selection().anchor } else { at };
    antheia_engine::text::Selection::new(anchor, at)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use antheia_engine::text::Selection;
    use cpui::Mods;

    #[test]
    fn command_arrows_move_to_line_and_document_edges() {
        let text = "alpha beta\ngamma delta";
        for (key, at) in [(Key::Left, 11), (Key::Right, text.len()), (Key::Up, 0), (Key::Down, text.len())] {
            let mut editor = DocEditor::new(text, None);
            editor.engine.set_selection(Selection::caret(16));
            assert!(editor.on_key(Shortcut { mods: Mods { cmd: true, ..Mods::default() }, key: KeyCode::Named(key) }));
            assert_eq!(editor.engine.buffer().selection(), Selection::caret(at));
        }
    }

    #[test]
    fn option_arrows_extend_selection_by_words() {
        let mut editor = DocEditor::new("alpha beta", None);
        editor.engine.set_selection(Selection::caret(10));
        let mods = Mods { alt: true, shift: true, ..Mods::default() };
        assert!(editor.on_key(Shortcut { mods, key: KeyCode::Named(Key::Left) }));
        assert_eq!(editor.engine.buffer().selection(), Selection::new(10, 6));
        assert!(editor.on_key(Shortcut { mods, key: KeyCode::Named(Key::Right) }));
        assert_eq!(editor.engine.buffer().selection(), Selection::caret(10));
    }

    #[test]
    fn option_delete_reuses_selection_and_word_deletion() {
        let mods = Mods { alt: true, ..Mods::default() };
        for (key, selection, text) in [
            (Key::Backspace, Selection::caret(10), "alpha "),
            (Key::Delete, Selection::caret(6), "alpha "),
            (Key::Backspace, Selection::new(0, 5), " beta"),
            (Key::Backspace, Selection::caret(0), "alpha beta"),
            (Key::Delete, Selection::caret(10), "alpha beta"),
        ] {
            let mut editor = DocEditor::new("alpha beta", None);
            editor.engine.set_selection(selection);
            assert!(editor.on_key(Shortcut { mods, key: KeyCode::Named(key) }));
            assert_eq!(editor.engine.buffer().text(), text);
        }
    }

    #[test]
    fn command_shift_shortcuts_reach_the_workbench() {
        let shortcuts = ['i', 'c', 'x', '-'].map(|key| Shortcut {
            mods: Mods { cmd: true, shift: true, ..Mods::default() },
            key: KeyCode::Char(key),
        });
        let mut editor = DocEditor::new("unchanged", None);
        for shortcut in shortcuts {
            assert!(!editor.on_key(shortcut));
        }
        assert_eq!(editor.engine.buffer().text(), "unchanged");
        assert_eq!(editor.base, 16.0);
    }
}
