//! 欢迎页：只有一张空白未命名的标签时盖在正文上。花体字标、问候语、新建 / 打开、最近打开；直接打字就开始写（输入焦点一直在正文）。

use cpui::Ui;

use super::look::{hover, icon, rgb};
use super::{Cmd, Workbench};

const RECENTS: usize = 6;

impl Workbench {
    pub(crate) fn welcome_visible(&self) -> bool {
        !self.welcome_dismissed && self.tabs.len() == 1 && {
            let e = &self.tabs[0].editor;
            e.path.is_none() && e.engine.buffer().len() == 0 && e.ime.marked().is_none()
        }
    }

    pub(crate) fn welcome(&mut self, ui: &mut Ui<'_>) {
        let t = self.theme.clone();
        let mut run = None;
        let mut open = None;
        let recents: Vec<std::path::PathBuf> =
            self.settings.recent.iter().map(|r| std::path::PathBuf::from(&r.path)).filter(|p| p.exists()).take(RECENTS).collect();
        let k = super::controls::appear(ui, "welcome-in");
        let (_, page) = ui.column().fill().center().gap(28).bg(rgb(t.bg)).opacity(k).offset(0, antheia_theme::motion::ENTER_SHIFT * 1.5 * (1.0 - k)).children_with_response(|ui| {
            ui.column().gap(12).items_center().children(|ui| {
                let c = t.text;
                let h = 68.0;
                let px = (h * ui.scale_factor()).round() as u32;
                if let Some(mark) = crate::icons::wordmark([c.r, c.g, c.b], px) {
                    ui.image(&mark).size(h * crate::icons::wordmark_aspect(), h);
                }
                ui.text(greeting()).text_size(14).text_color(rgb(t.text_muted));
            });
            ui.row().gap(10).children(|ui| {
                for (cmd, primary) in [(Cmd::New, true), (Cmd::Open, false)] {
                    let (name, key) = (cmd.info().0, super::keymap::label(cmd));
                    let h = hover(&t);
                    let (fg, bg) = if primary { (rgb(t.accent_text), rgb(t.accent)) } else { (rgb(t.text), rgb(t.bg)) };
                    let (_, r) = ui
                        .row()
                        .gap(8)
                        .px(16)
                        .py(9)
                        .rounded(8)
                        .items_center()
                        .bg(bg)
                        .when(!primary, |c| c.border(1, rgb(t.border_strong)))
                        .hover(move |s| if primary { s.opacity(0.92) } else { s.bg(h) })
                        .children_with_response(|ui| {
                            ui.glyph(icon(cmd.icon()), 15.0, if primary { fg } else { rgb(t.text_muted) });
                            ui.text(name).text_size(13).text_color(fg);
                            ui.text(key).text_size(11).text_color(fg.alpha(0.7));
                        });
                    if r.clicked() {
                        run = Some(cmd);
                    }
                }
            });
            if !recents.is_empty() {
                ui.column().w(420).gap(2).children(|ui| {
                    ui.row().px(12).pb(4).children(|ui| {
                        ui.text("最近打开").text_size(12).text_color(rgb(t.text_faint));
                    });
                    for p in &recents {
                        let name = crate::session::display_file_name(p, self.settings.show_file_extensions);
                        let dir = p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
                        let h = hover(&t);
                        let (_, r) = ui.row().w_fill().gap(10).px(12).py(6).rounded(6).items_center().hover(move |s| s.bg(h)).children_with_response(|ui| {
                            ui.glyph(icon("file-text"), 14.0, rgb(t.text_faint));
                            ui.text(&name).text_size(13).text_color(rgb(t.text));
                            ui.text(&dir).text_size(11.5).text_color(rgb(t.text_faint)).truncate().w_fill();
                        });
                        if r.clicked() {
                            open = Some(p.clone());
                        }
                    }
                });
            }
        });
        // 点到空白处：焦点回正文，接着打字。
        if page.pressed() && run.is_none() && open.is_none() {
            self.focus_editor();
        }
        if let Some(cmd) = run {
            cmd.run(self, ui);
        }
        if let Some(p) = open {
            self.open_path(p);
        }
    }
}

fn greeting() -> &'static str {
    let hour = crate::clock::local(crate::clock::now_ms()).3;
    match hour {
        5..=10 => "早上好",
        11..=13 => "中午好",
        14..=17 => "下午好",
        18..=22 => "晚上好",
        _ => "夜深了",
    }
}
