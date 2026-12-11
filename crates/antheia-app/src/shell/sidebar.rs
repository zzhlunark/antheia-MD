//! 侧栏：大纲 / 文件两页，可拖右缘调宽（双击恢复默认），开合有动画（收起时裁切，不挤压文字）。

use cpui::{CursorIcon, Ui};

use super::controls::icon_button;
use super::look::{hover, rgb, selected_bg};
use super::{Side, Workbench};

const SIDE_MIN: f32 = 160.0;
const SIDE_MAX: f32 = 480.0;
const SIDE_DEFAULT: f32 = 240.0;

impl Workbench {
    pub(crate) fn sidebar_panel(&mut self, ui: &mut Ui<'_>) {
        if let Some(side) = self.sidebar {
            self.side_last = side;
        }
        let k = super::controls::toggle(ui, "sidebar-open", self.sidebar.is_some(), antheia_theme::motion::BASE);
        if k < 0.001 {
            return;
        }
        let t = self.theme.clone();
        let width = self.settings.sidebar_w.clamp(SIDE_MIN, SIDE_MAX);
        let side = self.side_last;
        let mut switch_to = None;
        let mut find_file = false;
        ui.row().w((width * k).round()).h_fill().overflow_hidden().bg(rgb(t.surface)).opacity(0.4 + 0.6 * k).children(|ui| {
            // 内容按全宽排，收起时外层裁切，文字不被挤压。
            ui.column().w(width).h_fill().children(|ui| {
                ui.row().w_fill().p(8).gap(4).items_center().children(|ui| {
                    for (label, which) in [("大纲", Side::Outline), ("文件", Side::Files)] {
                        let on = side == which;
                        let (h, sel) = (hover(&t), selected_bg(&t));
                        let (_, r) = ui
                            .row()
                            .px(10)
                            .py(4)
                            .rounded(6)
                            .when(on, |c| c.bg(sel))
                            .hover(move |s| if on { s } else { s.bg(h) })
                            .children_with_response(|ui| {
                                ui.text(label).text_size(13).text_color(if on { rgb(t.accent) } else { rgb(t.text_muted) });
                            });
                        if r.clicked() {
                            switch_to = Some(which);
                        }
                    }
                    ui.spacer();
                    // 大纲页保留查找文件入口；文件页顶部就有筛选框。
                    if side == Side::Outline {
                        find_file = icon_button(ui, &t, "search", "查找文件 · Ctrl+P", 24.0, false).clicked();
                    }
                });
                match side {
                    Side::Outline => self.outline_list(ui),
                    Side::Files => self.file_list(ui),
                }
            });
        });
        self.side_grip(ui, width, k);
        if let Some(which) = switch_to {
            self.sidebar = Some(which);
            self.settings.sidebar_tab = if which == Side::Files { "files".into() } else { "outline".into() };
            self.save_settings();
        }
        if find_file {
            self.open_palette(true);
        }
    }

    /// 右缘的拖动条：拖动调宽，双击恢复默认宽度。
    fn side_grip(&mut self, ui: &mut Ui<'_>, width: f32, k: f32) {
        let t = self.theme.clone();
        let dragging = ui.local("side-drag", || None::<(f32, f32)>);
        let color = if dragging.is_some() { rgb(t.accent).alpha(0.35) } else { rgb(t.border) };
        let h = hover(&t);
        // 看得见的是 1px 分隔线，能拖的是 5px 宽的一条。
        let (_, r) = ui.row().w(if k > 0.999 { 5 } else { 1 }).h_fill().hover(move |s| s.bg(h)).children_with_response(|ui| {
            ui.row().w(1).h_fill().bg(color).children(|_| {});
        });
        if r.hovered() || dragging.is_some() {
            ui.set_cursor(CursorIcon::ResizeHorizontal);
        }
        let px = ui.pointer().map_or(0.0, |p| p.0);
        if r.double_clicked() {
            self.settings.sidebar_w = SIDE_DEFAULT;
            self.save_settings();
            return;
        }
        match dragging {
            None if r.pressed() => ui.local_mut("side-drag", || None::<(f32, f32)>, |d| *d = Some((px, width))),
            Some((x0, w0)) if ui.input().down => {
                let w = (w0 + px - x0).clamp(SIDE_MIN, SIDE_MAX).round();
                self.settings.sidebar_w = w;
            }
            Some(_) => {
                ui.local_mut("side-drag", || None::<(f32, f32)>, |d| *d = None);
                self.save_settings();
            }
            None => {}
        }
    }

    fn outline_list(&mut self, ui: &mut Ui<'_>) {
        let t = self.theme.clone();
        let items = self.editor().outline();
        let reading = self.editor().reading_at();
        let min = items.iter().map(|h| h.level).min().unwrap_or(1);
        let active = items.iter().rposition(|h| h.at <= reading);
        let follow = active != self.outline_seen;
        self.outline_seen = active;
        let mut jump = None;
        ui.scroll().w_fill().h_fill().px(8).pb(12).children(|ui| {
            if items.is_empty() {
                ui.row().p(8).children(|ui| {
                    ui.text("没有标题").text_size(13).text_color(rgb(t.text_faint));
                });
            }
            for (i, h) in items.iter().enumerate() {
                let on = active == Some(i);
                let rest = rgb(if h.level <= min { t.text } else { t.text_muted });
                let (hv, sel) = (hover(&t), selected_bg(&t));
                ui.key(("outline", i), |ui| {
                    // 跟读位置换行时，高亮淡入淡出。
                    let a = super::controls::toggle(ui, "lit", on, antheia_theme::motion::FAST);
                    let color = rest.mix(rgb(t.accent), a);
                    let (_, r) = ui
                        .row()
                        .w_fill()
                        .pl(8.0 + 14.0 * (h.level - min) as f32)
                        .pr(8)
                        .py(4)
                        .rounded(5)
                        .when(a > 0.01, |c| c.bg(sel.alpha(sel.a * a)))
                        .hover(move |s| if on { s } else { s.bg(hv) })
                        .children_with_response(|ui| {
                            let text = ui.text(&h.title).text_size(13).text_color(color).truncate();
                            if on { text.font_medium() } else { text };
                        });
                    if on && follow {
                        ui.scroll_into_view(&r);
                    }
                    if r.pressed() {
                        jump = Some(h.at);
                    }
                });
            }
        });
        if let Some(at) = jump {
            self.editor_mut().jump_to(at);
            self.focus_editor();
        }
    }
}
