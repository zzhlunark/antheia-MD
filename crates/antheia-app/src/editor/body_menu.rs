//! 正文的右键菜单（表格以外）：剪切 / 复制 / 粘贴 | 全选。
//!
//! 右键不移动光标、不改选区：菜单作用在用户此刻的选区上。没有选区时
//! 剪切 / 复制置灰；阅读视图里只能复制与全选。

use super::*;
use crate::context_menu::MenuEntry;

#[cfg(target_os = "macos")]
const KEYS: [&str; 4] = ["⌘X", "⌘C", "⌘V", "⌘A"];
#[cfg(not(target_os = "macos"))]
const KEYS: [&str; 4] = ["Ctrl+X", "Ctrl+C", "Ctrl+V", "Ctrl+A"];

impl Editor {
    pub(crate) fn open_body_menu(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let has_sel = !self.doc.selection().is_empty();
        let editable = self.is_editable();
        let entries = vec![
            MenuEntry::item("剪切", KEYS[0], |e, window, cx| e.do_cut(&Cut, window, cx))
                .icon("scissors")
                .enabled(has_sel && editable),
            MenuEntry::item("复制", KEYS[1], |e, window, cx| e.do_copy(&Copy, window, cx))
                .icon("copy")
                .enabled(has_sel),
            MenuEntry::item("粘贴", KEYS[2], |e, window, cx| e.do_paste(&Paste, window, cx))
                .icon("clipboard")
                .enabled(editable),
            MenuEntry::Separator,
            MenuEntry::item("全选", KEYS[3], |e, _, cx| {
                e.doc.set_selection_raw(Selection {
                    anchor: 0,
                    head: e.doc.len(),
                });
                cx.notify();
            }),
        ];
        self.open_context_menu(pos, entries, self.focus.clone(), cx);
    }
}
