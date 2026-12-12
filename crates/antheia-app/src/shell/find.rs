//! 查找与替换：右上角浮动面板。Enter 下一个、Shift+Enter 上一个、Esc 关闭；替换框里 Enter 替换当前。

use std::borrow::Cow;
use std::ops::Range;

use cpui::{Key, KeyCode, Shortcut, Ui};

use super::Workbench;
use super::look::{hover, rgb};

/// 命中太多时只标前这么多处。
const MAX_HITS: usize = 10_000;

pub(crate) struct Find {
    pub query: String,
    pub with: String,
    pub replace: bool,
    pub case: bool,
    hits: Vec<Range<usize>>,
    current: usize,
    seen: (String, u64, bool),
    /// 替换框有焦点（Enter 替换当前）。
    in_with: bool,
    /// 下一帧把焦点放进查找框。
    focus: bool,
}

impl Workbench {
    pub(crate) fn open_find(&mut self, replace: bool) {
        let seed = {
            let e = self.editor();
            let sel = e.engine.buffer().selection();
            let s = e.engine.buffer().slice(sel.range()).into_owned();
            (!s.is_empty() && !s.contains('\n')).then_some(s)
        };
        let f = self.find.get_or_insert_with(|| Find {
            query: String::new(),
            with: String::new(),
            replace,
            case: false,
            hits: Vec::new(),
            current: 0,
            seen: (String::new(), u64::MAX, false),
            in_with: false,
            focus: true,
        });
        f.replace = replace;
        f.focus = true;
        if let Some(seed) = seed {
            f.query = seed;
        }
        self.refresh_find();
    }

    pub(crate) fn close_find(&mut self) {
        self.find = None;
        self.editor_mut().set_highlights(Vec::new());
        self.focus_editor();
    }

    pub(crate) fn refresh_find(&mut self) {
        let Some(f) = self.find.as_mut() else { return };
        let ed = &mut self.tabs[self.active].editor;
        let generation = ed.engine.buffer().generation();
        if f.seen.0 == f.query && f.seen.1 == generation && f.seen.2 == f.case {
            return;
        }
        f.seen = (f.query.clone(), generation, f.case);
        f.hits = search(&ed.text(), &f.query, f.case);
        let caret = ed.engine.buffer().selection().start();
        f.current = f.hits.iter().position(|r| r.start >= caret).unwrap_or(0);
        ed.set_highlights(f.hits.clone());
    }

    pub(crate) fn find_step(&mut self, back: bool) {
        self.refresh_find();
        let Some(f) = self.find.as_mut() else { return };
        if f.hits.is_empty() {
            return;
        }
        let ed = &mut self.tabs[self.active].editor;
        let caret = ed.engine.buffer().selection();
        let n = f.hits.len();
        f.current = if back {
            f.hits.iter().rposition(|r| r.end < caret.end()).unwrap_or(n - 1)
        } else {
            f.hits.iter().position(|r| r.start > caret.start()).unwrap_or(0)
        };
        ed.select_range(f.hits[f.current].clone());
    }

    fn replace_current(&mut self) {
        let Some(f) = self.find.as_ref() else { return };
        let with = f.with.clone();
        let ed = &mut self.tabs[self.active].editor;
        let sel = ed.engine.buffer().selection().range();
        if f.hits.contains(&sel) {
            ed.replace_range(sel, &with);
        }
        self.find_step(false);
    }

    fn replace_all(&mut self) {
        self.refresh_find();
        let Some(f) = self.find.as_ref() else { return };
        let (hits, with) = (f.hits.clone(), f.with.clone());
        if hits.is_empty() {
            return;
        }
        let ed = &mut self.tabs[self.active].editor;
        let text = ed.text();
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for r in &hits {
            out.push_str(&text[last..r.start]);
            out.push_str(&with);
            last = r.end;
        }
        out.push_str(&text[last..]);
        ed.replace_range(0..text.len(), &out);
        self.toast(format!("已替换 {} 处", hits.len()));
    }

    pub(crate) fn find_key(&mut self, s: Shortcut) -> bool {
        if s.mods.ctrl || s.mods.alt {
            return false;
        }
        match s.key {
            KeyCode::Named(Key::Escape) => self.close_find(),
            KeyCode::Named(Key::Enter) => {
                if self.find.as_ref().is_some_and(|f| f.in_with) {
                    self.replace_current();
                } else {
                    self.find_step(s.mods.shift);
                }
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn find_panel(&mut self, ui: &mut Ui<'_>) {
        let t = self.theme.clone();
        let area = ui.available_width();
        let Some(f) = self.find.as_mut() else { return };
        let count = if f.hits.is_empty() { "无结果".to_string() } else { format!("{}/{}", f.current + 1, f.hits.len()) };
        let mut act = None;
        let k = super::controls::appear(ui, "find-in");
        let _ = area;
        ui.column()
            .self_start()
            .justify_self_end()
            .offset(-18.0, 10.0 + 4.0 * (1.0 - k))
            .opacity(k)
            .gap(6)
            .p(8)
            .rounded(10)
            .bg(rgb(t.surface))
            .border(1, rgb(t.border_strong))
            .shadow_lg()
            .children(|ui| {
                ui.row().gap(6).items_center().children(|ui| {
                    let q = ui.text_input(&mut f.query).placeholder("查找").w(220).response();
                    if std::mem::take(&mut f.focus) {
                        ui.focus(&q);
                    }
                    if q.focused() {
                        f.in_with = false;
                    }
                    ui.text(&count).text_size(12).text_color(rgb(t.text_faint)).w(56);
                    for (label, what) in [(if f.case { "Aa ✓" } else { "Aa" }, 0), ("↑", 1), ("↓", 2), ("✕", 3)] {
                        if text_button(ui, &t, label) {
                            act = Some(what);
                        }
                    }
                });
                if f.replace {
                    ui.row().gap(6).items_center().children(|ui| {
                        let w = ui.text_input(&mut f.with).placeholder("替换为").w(220).response();
                        if w.focused() {
                            f.in_with = true;
                        }
                        if text_button(ui, &t, "替换") {
                            act = Some(4);
                        }
                        if text_button(ui, &t, "全部替换") {
                            act = Some(5);
                        }
                    });
                }
            });
        match act {
            Some(0) => {
                if let Some(f) = self.find.as_mut() {
                    f.case = !f.case;
                }
            }
            Some(1) => self.find_step(true),
            Some(2) => self.find_step(false),
            Some(3) => return self.close_find(),
            Some(4) => self.replace_current(),
            Some(5) => self.replace_all(),
            _ => {}
        }
        self.refresh_find();
    }
}

/// 面板里的文字按钮。
fn text_button(ui: &mut Ui<'_>, t: &antheia_theme::Theme, label: &str) -> bool {
    let h = hover(t);
    let (_, r) = ui.row().px(8).py(3).rounded(5).hover(move |s| s.bg(h)).children_with_response(|ui| {
        ui.text(label).text_size(12.5).text_color(rgb(t.text_muted));
    });
    r.clicked()
}

fn search(text: &str, query: &str, case: bool) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let (hay, needle) = if case {
        (Cow::Borrowed(text), Cow::Borrowed(query))
    } else {
        (Cow::Owned(text.to_ascii_lowercase()), Cow::Owned(query.to_ascii_lowercase()))
    };
    hay.match_indices(needle.as_ref()).take(MAX_HITS).map(|(i, m)| i..i + m.len()).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn search_folds_ascii_case_only() {
        assert_eq!(super::search("Ab ab 中文AB", "ab", false), vec![0..2, 3..5, 12..14]);
        assert_eq!(super::search("Ab ab", "ab", true), vec![3..5]);
    }
}
