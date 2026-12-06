//! 插入链接：一张小卡片，填文字和地址，Enter 插入、Esc 取消。
//! 有选区时选中的文字就是链接文字（选中的是网址则当地址）；剪贴板里是网址时地址直接填好。

use std::ops::Range;

use cpui::{Place, Ui};

use super::Workbench;
use super::look::{rgb, rgba};

pub(crate) struct LinkDialog {
    range: Range<usize>,
    text: String,
    url: String,
}

fn looks_url(s: &str) -> bool {
    let s = s.trim();
    !s.contains(char::is_whitespace) && ["http://", "https://", "mailto:", "www.", "#", "./", "../"].iter().any(|p| s.starts_with(p))
}

impl Workbench {
    pub(crate) fn open_link_dialog(&mut self) {
        let (range, picked) = self.editor().selected();
        let clip = cpui::clipboard::text().filter(|c| looks_url(c)).map(|c| c.trim().to_string()).unwrap_or_default();
        let (text, url) = if looks_url(&picked) { (String::new(), picked.trim().to_string()) } else { (picked, clip) };
        self.menu = None;
        self.link_dialog = Some(LinkDialog { range, text, url });
    }

    pub(crate) fn finish_link(&mut self, ok: bool) {
        let Some(d) = self.link_dialog.take() else { return };
        if ok && !d.url.trim().is_empty() {
            let url = d.url.trim();
            let text = if d.text.trim().is_empty() { url } else { d.text.trim() };
            self.editor_mut().insert_link(d.range, text, url);
        }
        self.focus_editor();
    }

    pub(crate) fn link_dialog_panel(&mut self, ui: &mut Ui<'_>) {
        let Some(d) = self.link_dialog.as_mut() else { return };
        let t = self.theme.clone();
        let k = super::controls::appear(ui, "link-in");
        let focus_url = !d.text.is_empty() && d.url.is_empty();
        let mut done = None;
        let mut on_card = false;
        let (_, scrim) = ui.overlay(Place::Fill).fill().items_center().pt(120).flex_col().bg(rgba(t.scrim).alpha(rgba(t.scrim).a * k * 0.6)).children_with_response(|ui| {
            let (_, card) = ui
                .column()
                .w(380)
                .p(16)
                .gap(10)
                .rounded(10)
                .bg(rgb(t.bg))
                .border(1, rgb(t.border_strong))
                .shadow_lg()
                .opacity(k)
                .offset(0, antheia_theme::motion::ENTER_SHIFT * (1.0 - k))
                .children_with_response(|ui| {
                    ui.text("插入链接").text_size(14).text_color(rgb(t.text));
                    field(ui, &t, "文字", &mut d.text, "显示的文字（可空，空则用地址）", !focus_url);
                    field(ui, &t, "地址", &mut d.url, "https://", focus_url);
                    ui.row().w_fill().pt(4).gap(8).children(|ui| {
                        ui.text("Enter 插入 · Esc 取消").text_size(11.5).text_color(rgb(t.text_faint));
                        ui.spacer();
                        if ui.button("取消").outline().clicked() {
                            done = Some(false);
                        }
                        if ui.button("插入").primary().clicked() {
                            done = Some(true);
                        }
                    });
                });
            on_card = card.hovered();
        });
        if done.is_none() && scrim.clicked() && !on_card {
            done = Some(false);
        }
        if let Some(ok) = done {
            self.finish_link(ok);
        }
    }
}

fn field(ui: &mut Ui<'_>, t: &antheia_theme::Theme, label: &str, value: &mut String, hint: &str, focus: bool) {
    ui.row().w_fill().gap(10).items_center().children(|ui| {
        ui.row().w(32).children(|ui| {
            ui.text(label).text_size(12.5).text_color(rgb(t.text_muted));
        });
        let input = ui.text_input(value).placeholder(hint).small().w_fill();
        if focus { input.autofocus(); }
    });
}
