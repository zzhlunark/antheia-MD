use std::ops::Range;

use antheia_doc::{
    Selection,
    search::{SearchOptions, SearchQuery, next_match},
};
use gpui::{Context, Entity, Task, Window, div, prelude::*, px};

use crate::{editor::Editor, text_field::TextField, theme_bridge::hsla};

pub const SEARCH_H: f32 = 38.0;

pub struct SearchPanel {
    pub open: bool,
    pub replace: bool,
    pub query: Entity<TextField>,
    pub replacement: Entity<TextField>,
    pub options: SearchOptions,
    pub matches: Vec<Range<usize>>,
    pub current: Option<usize>,
    pub error: Option<String>,
    pub revision: u64,
    pub pending: bool,
    request: u64,
    last_query: String,
    last_options: SearchOptions,
    task: Option<Task<()>>,
}

impl SearchPanel {
    pub fn height(&self) -> f32 {
        if self.replace {
            2.0 * SEARCH_H
        } else {
            SEARCH_H
        }
    }
    pub fn new(cx: &mut Context<Editor>) -> Self {
        Self {
            open: false,
            replace: false,
            query: cx.new(|cx| TextField::new("查找", cx)),
            replacement: cx.new(|cx| TextField::new("替换为", cx)),
            options: SearchOptions::default(),
            matches: Vec::new(),
            current: None,
            error: None,
            revision: u64::MAX,
            pending: false,
            request: 0,
            last_query: String::new(),
            last_options: SearchOptions::default(),
            task: None,
        }
    }
}

impl Editor {
    pub fn open_search(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.search.open = true;
        self.search.replace = replace && self.is_editable();
        let selection = self.doc.slice(self.doc.selection().range());
        if !selection.is_empty() && !selection.contains(['\r', '\n']) {
            self.search
                .query
                .update(cx, |q, cx| q.set_text(selection, cx));
        }
        self.search.query.read(cx).focus.focus(window);
        self.refresh_search(cx);
        cx.notify();
    }

    pub fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.open = false;
        self.search.task = None;
        self.search.request += 1;
        self.search.matches.clear();
        self.search.pending = false;
        self.search.revision = u64::MAX;
        self.focus.focus(window);
        cx.notify();
    }

    pub fn refresh_search(&mut self, cx: &mut Context<Self>) {
        if !self.search.open {
            return;
        }
        let query = self.search.query.read(cx).text.clone();
        let options = self.search.options;
        let revision = self.doc.revision();
        if query == self.search.last_query
            && options == self.search.last_options
            && revision == self.search.revision
        {
            return;
        }
        self.search.last_query = query.clone();
        self.search.last_options = options;
        self.search.revision = revision;
        self.search.request += 1;
        self.search.matches.clear();
        self.search.current = None;
        self.search.error = None;
        self.search.task = None;
        self.search.pending = !query.is_empty();
        if query.is_empty() {
            cx.notify();
            return;
        }
        let request = self.search.request;
        let rope = self.doc.rope().clone();
        self.search.task = Some(cx.spawn(async move |this, cx| {
            gpui::Timer::after(std::time::Duration::from_millis(90)).await;
            let result = cx
                .background_executor()
                .spawn(async move {
                    SearchQuery::new(&query, options).map(|q| q.matches(&rope.to_string()))
                })
                .await;
            this.update(cx, |e, cx| {
                if e.search.request != request || e.doc.revision() != revision {
                    return;
                }
                e.search.pending = false;
                match result {
                    Ok(matches) => e.search.matches = matches,
                    Err(err) => e.search.error = Some(err.to_string()),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub fn navigate_search(&mut self, backwards: bool, cx: &mut Context<Self>) {
        if self.search.pending {
            return;
        }
        let current = self.search.current;
        let index = current
            .map(|i| {
                if backwards {
                    i.checked_sub(1)
                        .unwrap_or(self.search.matches.len().saturating_sub(1))
                } else {
                    (i + 1) % self.search.matches.len().max(1)
                }
            })
            .or_else(|| next_match(&self.search.matches, self.doc.selection().head, backwards));
        let Some(i) = index else {
            return;
        };
        let Some(range) = self.search.matches.get(i).cloned() else {
            return;
        };
        self.search.current = Some(i);
        self.doc.set_selection_raw(Selection {
            anchor: range.start,
            head: range.end,
        });
        self.scroll_caret_into_view(cx);
        cx.notify();
    }

    pub fn replace_search(&mut self, all: bool, cx: &mut Context<Self>) {
        if !self.is_editable() || self.search.pending || self.search.error.is_some() {
            return;
        }
        let query = self.search.query.read(cx).text.clone();
        if query.is_empty() {
            return;
        }
        let replacement = self.search.replacement.read(cx).text.clone();
        let options = self.search.options;
        let selected = self
            .search
            .current
            .and_then(|i| self.search.matches.get(i).cloned());
        if !all && selected.as_ref() != Some(&self.doc.selection().range()) {
            self.navigate_search(false, cx);
            return;
        }
        let revision = self.doc.revision();
        let rope = self.doc.rope().clone();
        let request = self.search.request;
        self.search.pending = true;
        self.search.task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    SearchQuery::new(&query, options).map(|q| {
                        let edits = q.replacements(&rope.to_string(), &replacement);
                        edits
                            .into_iter()
                            .filter(|(r, _)| all || selected.as_ref() == Some(r))
                            .collect::<Vec<_>>()
                    })
                })
                .await;
            this.update(cx, |e, cx| {
                if e.doc.revision() != revision || e.search.request != request {
                    return;
                }
                e.search.pending = false;
                if !e.is_editable() {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(edits) => {
                        if e.doc.replace_many(&edits) {
                            e.after_edit(cx);
                        }
                    }
                    Err(err) => {
                        e.search.error = Some(err.to_string());
                        cx.notify();
                    }
                }
            })
            .ok();
        }));
        cx.notify();
    }

    pub fn render_search(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let color = hsla(self.theme.text);
        let bg = hsla(self.theme.bg);
        for field in [&self.search.query, &self.search.replacement] {
            field.update(cx, |f, _| {
                f.color = color;
                f.background = bg;
            });
        }
        let status = if self.search.pending {
            "...".to_string()
        } else if self.search.error.is_some() {
            "正则无效".to_string()
        } else {
            format!(
                "{}/{}",
                self.search.current.map_or(0, |i| i + 1),
                self.search.matches.len()
            )
        };
        let entity = cx.entity();
        let mut bar = div()
            .w_full()
            .h(px(SEARCH_H))
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .child(self.search.query.clone())
            .child(div().w(px(66.0)).flex_shrink_0().child(status));
        for (id, label, on) in [
            ("case", "Aa", self.search.options.case_sensitive),
            ("word", "W", self.search.options.whole_word),
            ("regex", ".*", self.search.options.regex),
        ] {
            let entity = entity.clone();
            bar = bar.child(
                div()
                    .id(id)
                    .w(px(26.0))
                    .h(px(26.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(gpui::CursorStyle::PointingHand)
                    .when(on, |d| {
                        d.bg(crate::theme_bridge::hsla_alpha(self.theme.selection))
                    })
                    .child(label)
                    .on_click(move |_, _, cx| {
                        entity.update(cx, |e, cx| {
                            match id {
                                "case" => e.search.options.case_sensitive ^= true,
                                "word" => e.search.options.whole_word ^= true,
                                _ => e.search.options.regex ^= true,
                            }
                            e.refresh_search(cx);
                        })
                    }),
            );
        }
        for (id, icon, tooltip) in [
            ("previous", "arrow-up", "上一个"),
            ("next", "arrow-down", "下一个"),
            ("close", "x", "关闭查找"),
        ] {
            let entity = entity.clone();
            bar = bar.child(crate::icons::button(
                id,
                icon,
                tooltip,
                color,
                self.tip_on(id),
                hsla(self.theme.tooltip_bg),
                hsla(self.theme.tooltip_fg),
                Editor::tip_watcher(&entity, id),
            ).on_click(
                move |_, window, cx| {
                    entity.update(cx, |e, cx| {
                        if id == "close" {
                            e.close_search(window, cx);
                        } else {
                            e.navigate_search(id == "previous", cx);
                        }
                    })
                },
            ));
        }
        let mut band = div()
            .w_full()
            .h(px(self.search.height()))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(hsla(self.theme.surface))
            .text_color(color)
            .text_size(px(12.0))
            .child(bar);
        if self.search.replace {
            let mut replacement_row = div()
                .w_full()
                .h(px(SEARCH_H))
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(8.0))
                .child(self.search.replacement.clone());
            for (id, label) in [("replace", "替换"), ("replace-all", "全部替换")] {
                let entity = entity.clone();
                replacement_row = replacement_row.child(
                    div()
                        .id(id)
                        .px(px(6.0))
                        .h(px(26.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .cursor(gpui::CursorStyle::PointingHand)
                        .child(label)
                        .on_click(move |_, _, cx| {
                            entity.update(cx, |e, cx| e.replace_search(id == "replace-all", cx))
                        }),
                );
            }
            band = band.child(replacement_row);
        }
        band
    }
}
