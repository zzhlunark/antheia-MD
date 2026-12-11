//! 确认框：模态卡片（遮罩挡住背后），Enter 确认、Esc 取消。关窗、关标签、删除文件、
//! 打开外部链接、外部修改冲突、恢复草稿都走它。还有链接悬停提示。

use cpui::{Place, Ui};

use super::Workbench;
use super::controls::switch;
use super::look::{hover, rgb, rgba};

/// 用户的选择：第几个按钮，或取消。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Choice {
    Button(usize),
    Cancel,
}

type Then = Box<dyn FnOnce(&mut Workbench, Choice, bool)>;

pub(crate) struct Confirm {
    pub title: String,
    pub body: String,
    /// 等宽显示的细节（网址、路径）。
    pub detail: Option<String>,
    /// 按钮，第一个是主按钮。
    pub buttons: Vec<String>,
    pub danger: bool,
    /// 「不再询问」开关；`None` 不显示。
    pub dont_ask: Option<bool>,
    pub then: Option<Then>,
}

impl Confirm {
    /// 只有一个动作的确认（另有「取消」）。
    pub fn new(title: &str, body: &str, action: &str, then: impl FnOnce(&mut Workbench, bool) + 'static) -> Self {
        Self::choices(title, body, &[action], move |w, c, dont| {
            if c == Choice::Button(0) {
                then(w, dont);
            }
        })
    }

    /// 多个选项（另有「取消」）。
    pub fn choices(title: &str, body: &str, buttons: &[&str], then: impl FnOnce(&mut Workbench, Choice, bool) + 'static) -> Self {
        Confirm {
            title: title.into(),
            body: body.into(),
            detail: None,
            buttons: buttons.iter().map(|s| s.to_string()).collect(),
            danger: false,
            dont_ask: None,
            then: Some(Box::new(then)),
        }
    }
}

impl Workbench {
    pub(crate) fn ask(&mut self, c: Confirm) {
        self.menu = None;
        self.confirm = Some(c);
    }

    pub(crate) fn finish_confirm(&mut self, ok: bool) {
        self.finish_with(if ok { Choice::Button(0) } else { Choice::Cancel });
    }

    fn finish_with(&mut self, choice: Choice) {
        let Some(mut c) = self.confirm.take() else { return };
        if let Some(then) = c.then.take() {
            then(self, choice, c.dont_ask.unwrap_or(false));
        }
        self.focus_editor();
    }

    pub(crate) fn confirm_panel(&mut self, ui: &mut Ui<'_>) {
        let Some(c) = self.confirm.as_ref() else { return };
        let t = self.theme.clone();
        let k = super::controls::appear(ui, "confirm-in");
        let mut choice = None;
        let mut flip = false;
        let (title, body, detail, buttons, danger, dont) = (c.title.clone(), c.body.clone(), c.detail.clone(), c.buttons.clone(), c.danger, c.dont_ask);
        let mut on_card = false;
        let (_, scrim) = ui.overlay(Place::Fill).fill().center().bg(rgba(t.scrim).alpha(rgba(t.scrim).a * k)).children_with_response(|ui| {
            let (_, card) = ui.column()
                .w(400)
                .p(20)
                .gap(10)
                .rounded(12)
                .bg(rgb(t.bg))
                .border(1, rgb(t.border_strong))
                .shadow_lg()
                .opacity(k)
                .offset(0, antheia_theme::motion::ENTER_SHIFT * (1.0 - k))
                .children_with_response(|ui| {
                    ui.text(&title).text_size(15).text_color(rgb(t.text));
                    ui.text(&body).text_size(13).text_color(rgb(t.text_muted));
                    if let Some(d) = &detail {
                        ui.row().w_fill().px(10).py(6).rounded(6).bg(hover(&t)).children(|ui| {
                            ui.text(d).mono().text_size(12).text_color(rgb(t.text)).line_clamp(3);
                        });
                    }
                    ui.row().w_fill().pt(6).gap(8).items_center().children(|ui| {
                        if let Some(on) = dont {
                            if switch(ui, &t, "confirm-dont-ask", on) {
                                flip = true;
                            }
                            ui.text("不再询问").text_size(12.5).text_color(rgb(t.text_muted));
                        }
                        ui.spacer();
                        if ui.button("取消").outline().clicked() {
                            choice = Some(Choice::Cancel);
                        }
                        for (i, b) in buttons.iter().enumerate().rev() {
                            let el = ui.button(b);
                            let el = if i == 0 { if danger { el.danger() } else { el.primary() } } else { el.outline() };
                            if el.clicked() {
                                choice = Some(Choice::Button(i));
                            }
                        }
                    });
                });
            on_card = card.hovered();
        });
        if flip && let Some(c) = self.confirm.as_mut() {
            c.dont_ask = c.dont_ask.map(|v| !v);
        }
        if choice.is_none() && scrim.clicked() && !on_card {
            choice = Some(Choice::Cancel);
        }
        if let Some(c) = choice {
            self.finish_with(c);
        }
    }

    /// Ctrl+点击链接：按设置先确认，再用系统浏览器打开。
    pub(crate) fn open_link(&mut self, url: String) {
        if !self.settings.confirm_links {
            crate::platform::open_url(&url);
            return;
        }
        let mut c = Confirm::new("打开外部链接", "即将使用默认浏览器打开：", "打开", {
            let url = url.clone();
            move |w, dont_ask| {
                if dont_ask {
                    w.settings.confirm_links = false;
                    w.save_settings();
                }
                crate::platform::open_url(&url);
            }
        });
        c.detail = Some(url);
        c.dont_ask = Some(false);
        self.ask(c);
    }

    /// 指针停在链接上：在旁边显示网址与打开方式。
    pub(crate) fn link_tip(&mut self, ui: &mut Ui<'_>) {
        if self.confirm.is_some() || self.menu.is_some() {
            return;
        }
        let Some((url, x, y)) = self.editor().link_hover.clone() else { return };
        let t = self.theme.clone();
        let shown: String = if url.chars().count() > 64 { url.chars().take(61).chain("…".chars()).collect() } else { url };
        let k = super::controls::appear(ui, ("link-tip", shown.clone()));
        ui.overlay(Place::At(x + 12.0, y + 18.0))
            .px(10)
            .py(6)
            .gap(2)
            .rounded(7)
            .bg(rgb(t.surface))
            .border(1, rgb(t.border_strong))
            .shadow_md()
            .opacity(k)
            .flex_col()
            .children(|ui| {
                ui.text(&shown).text_size(12).text_color(rgb(t.text));
                ui.text("Ctrl+点击打开").text_size(11).text_color(rgb(t.text_faint));
            });
    }
}
