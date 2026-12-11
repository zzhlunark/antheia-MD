//! 窗口外框：标题栏（自绘，可拖动）、标签条、状态栏、提示条。颜色全部来自主题。

use antheia_theme::Appearance;
use cpui::{Place, Ui};

use super::controls::{icon_button, vsep};
use super::look::{hover, rgb};
use super::{Cmd, Side, Workbench};

const BAR_H: f32 = 38.0;
const BUTTON: f32 = 28.0;
/// Windows 11 窗口圆角（逻辑像素）。
const CORNER: f32 = 8.0;

/// 窗口描边的颜色与圆角：最大化时不画；失焦时淡一半；系统给窗口圆角时跟着圆。
pub(crate) fn window_edge(ui: &Ui<'_>, t: &antheia_theme::Theme) -> Option<(cpui::Color, f32)> {
    if ui.window_maximized() {
        return None;
    }
    let color = if ui.window_focused() { t.window_edge } else { t.window_edge.lerp(t.bg, 0.5) };
    let corner = if crate::platform::rounded_corners() { CORNER } else { 0.0 };
    Some((rgb(color), corner))
}

/// 贴着描边内侧的元素（标题栏、状态栏）用的圆角。
fn inner_corner(ui: &Ui<'_>, t: &antheia_theme::Theme) -> f32 {
    window_edge(ui, t).map_or(0.0, |(_, r)| (r - 1.0).max(0.0))
}

impl Workbench {
    pub(crate) fn titlebar(&mut self, ui: &mut Ui<'_>) {
        let t = self.theme.clone();
        let mut run: Option<Cmd> = None;
        let dirty = self.editor().dirty();
        let name = self.tab_name(self.active);
        let maximized = ui.window_maximized();
        let corner = inner_corner(ui, &t);
        ui.stack().w_fill().h(BAR_H).bg(rgb(t.surface)).when(corner > 0.0, |c| c.rounded_t(corner)).children(|ui| {
            // 拖动区铺满整条，按钮叠在上面；双击最大化由系统处理。
            ui.row().fill().drag_window().children(|_| {});
            ui.row().w_fill().h(BAR_H).items_center().children(|ui| {
                ui.row().gap(2).px(8).items_center().children(|ui| {
                    let side_on = self.sidebar.is_some();
                    for (icon, cmd, on) in [("panel-left", Cmd::ToggleSidebar, side_on), ("file-plus", Cmd::New, false), ("folder-open", Cmd::Open, false), ("save", Cmd::Save, false)] {
                        if icon_button(ui, &t, icon, &cmd.label_with_key(), BUTTON, on).clicked() {
                            run = Some(cmd);
                        }
                    }
                });
                ui.spacer();
                ui.row().gap(2).pr(0).items_center().children(|ui| {
                    let theme_icon = if t.appearance == Appearance::Dark { "sun" } else { "moon" };
                    for (icon, cmd) in [("code", Cmd::ExportHtml), ("file-text", Cmd::ExportPdf), ("keyboard", Cmd::Palette), (theme_icon, Cmd::ToggleTheme), ("settings", Cmd::Settings)] {
                        if icon_button(ui, &t, icon, &cmd.label_with_key(), BUTTON, false).clicked() {
                            run = Some(cmd);
                        }
                    }
                    vsep(ui, &t);
                    ui.row().children(|ui| self.window_buttons(ui, maximized));
                });
            });
            // 文件名绝对居中，不挡拖动。
            ui.row().fill().center().gap(6).children(|ui| {
                if dirty {
                    ui.row().size(5, 5).rounded_full().bg(rgb(t.warning)).children(|_| {});
                }
                ui.row().max_w(420).children(|ui| {
                    ui.text(&name).text_size(12.5).text_color(rgb(t.text_muted)).truncate();
                });
            });
        });
        ui.row().w_fill().h(1).bg(rgb(t.border)).children(|_| {});
        if let Some(cmd) = run {
            cmd.run(self, ui);
        }
    }

    /// 最小化、最大化 / 还原、关闭：宽 46 的整高按钮，关闭悬停为警示红。
    fn window_buttons(&mut self, ui: &mut Ui<'_>, maximized: bool) {
        let t = self.theme.clone();
        let (h, danger, muted, white) = (hover(&t), rgb(t.danger), rgb(t.text_muted), rgb(t.accent_text));
        let max_icon = if maximized { "restore" } else { "maximize" };
        for (i, (icon, tip)) in [("minus", "最小化"), (max_icon, if maximized { "还原" } else { "最大化" }), ("x", "关闭")].into_iter().enumerate() {
            let close = i == 2;
            let hot = ui.local(("win-hot", i), || false);
            // Windows 上最大化按钮的鼠标消息归系统（贴靠布局），悬停状态从那边取。
            #[cfg(windows)]
            let snap_hot = i == 1 && crate::platform::snap::hot();
            #[cfg(not(windows))]
            let snap_hot = false;
            let (_, r) = ui
                .row()
                .size(46, BAR_H)
                .center()
                .when(snap_hot, |c| c.bg(h))
                .hover(move |s| s.bg(if close { danger } else { h }))
                .children_with_response(|ui| {
                    let color = if close && hot { white } else { muted };
                    ui.glyph(super::look::icon(icon), 14.0, color);
                });
            ui.local_mut(("win-hot", i), || false, |v| *v = r.hovered());
            #[cfg(windows)]
            if i == 1 {
                let rect = r.rect();
                crate::platform::snap::set_max_button((rect.x, rect.y, rect.x + rect.w, rect.y + rect.h), self.waker.clone());
            }
            super::tip::tip(&r, tip);
            if r.clicked() {
                match i {
                    0 => ui.minimize_window(),
                    1 => ui.set_window_maximized(!maximized),
                    _ => self.closing = self.request_close_window(),
                }
            }
        }
    }

    pub(crate) fn tab_strip(&mut self, ui: &mut Ui<'_>) {
        let t = self.theme.clone();
        let mut pick = None;
        let mut close = None;
        let mut moved = None;
        let names: Vec<(String, bool, u64)> = (0..self.tabs.len()).map(|i| (self.tab_name(i), self.tabs[i].editor.dirty(), self.tabs[i].id)).collect();
        ui.scroll().flex_row().w_fill().h(32).bg(rgb(t.surface_alt)).children(|ui| {
            for (i, (name, dirty, id)) in names.iter().enumerate() {
                let active = i == self.active;
                let h = hover(&t);
                ui.key(*id, |ui| {
                    // 切换标签：底色与字色缓动；新开的标签淡入。
                    let a = super::controls::toggle(ui, "on", active, antheia_theme::motion::FAST);
                    let born = super::controls::appear(ui, "born");
                    let (_, r) = ui
                        .row()
                        .h(32)
                        .max_w(220)
                        .px(12)
                        .gap(6)
                        .items_center()
                        .opacity(born)
                        .when(a > 0.01, |c| c.bg(rgb(t.bg).alpha(a)))
                        .hover(move |s| if active { s } else { s.bg(h) })
                        .children_with_response(|ui| {
                            let color = rgb(t.text_muted).mix(rgb(t.text), a);
                            ui.text(name).text_size(13).text_color(color).truncate();
                            if *dirty {
                                ui.row().size(5, 5).rounded_full().bg(rgb(t.warning)).children(|_| {});
                            }
                            if icon_button(ui, &t, "x", "关闭标签 · Ctrl+W", 16.0, false).clicked() {
                                close = Some(i);
                            }
                        });
                    if r.pressed() && close.is_none() {
                        pick = Some(i);
                    }
                    // 拖着标签越过别的标签：换位置。
                    if ui.input().down && !r.pressed() && r.hovered() && self.active != i && ui.input().pointer.is_some() {
                        moved = Some((self.active, i));
                    }
                    ui.row().w(1).h(32).bg(rgb(t.border)).children(|_| {});
                    if r.hovered() && ui.input().middle_pressed {
                        close = Some(i);
                    }
                });
            }
        });
        ui.row().w_fill().h(1).bg(rgb(t.border)).children(|_| {});
        if let Some(i) = close {
            self.close_tab(i);
        } else if let Some((from, to)) = moved {
            self.move_tab(from, to);
        } else if let Some(i) = pick
            && i != self.active
        {
            self.active = i;
            self.focus_editor();
        }
    }

    pub(crate) fn status_bar(&mut self, ui: &mut Ui<'_>) {
        let t = self.theme.clone();
        let e = self.editor();
        let (line, col) = e.caret_line_col();
        let stats = e.stats();
        let words = if stats.selected > 0 { format!("{} / {} 字", stats.selected, stats.words) } else { format!("{} 字", stats.words) };
        let tab = &self.tabs[self.active];
        let (enc, eol) = (tab.encoding.name(), if tab.eol == antheia_io::Eol::Crlf { "CRLF" } else { "LF" });
        let side = match self.sidebar {
            Some(Side::Outline) => "大纲",
            Some(Side::Files) => "文件",
            None => "",
        };
        let mut stats_click = false;
        let corner = inner_corner(ui, &t);
        ui.row().w_fill().h(1).bg(rgb(t.border)).children(|_| {});
        ui.row().w_fill().h(24).px(12).gap(16).items_center().bg(rgb(t.surface)).when(corner > 0.0, |c| c.rounded_b(corner)).children(|ui| {
            let faint = rgb(t.text_faint);
            ui.text(side).text_size(11.5).text_color(faint);
            ui.spacer();
            let h = hover(&t);
            let (_, r) = ui.row().px(6).rounded(4).hover(move |s| s.bg(h)).children_with_response(|ui| {
                ui.text(&words).text_size(11.5).text_color(faint);
            });
            stats_click = r.clicked();
            ui.text(format_args!("行 {line}，列 {col}")).text_size(11.5).text_color(faint);
            ui.text(enc).text_size(11.5).text_color(faint);
            ui.text(eol).text_size(11.5).text_color(faint);
        });
        if stats_click {
            self.show_stats();
        }
    }

    /// 底部居中的短暂提示：淡入上浮。
    pub(crate) fn toast_panel(&mut self, ui: &mut Ui<'_>) {
        let Some((msg, at)) = self.toast.clone() else { return };
        let t = self.theme.clone();
        let alive = at.elapsed() < super::TOAST_LIFE;
        // 进场淡入上浮，到点后淡出下沉，走完才移除。
        let key = ("toast", msg.clone(), format!("{at:?}"));
        let k = if alive { super::controls::appear(ui, key) } else { super::controls::disappear(ui, key) };
        if !alive && k < 0.02 {
            self.toast = None;
            return;
        }
        let (w, h) = ui.window_size();
        let width = (msg.chars().count() as f32 * 13.0 + 40.0).min(w - 40.0);
        ui.overlay(Place::At((w - width) / 2.0, h - 80.0 + antheia_theme::motion::ENTER_SHIFT * (1.0 - k)))
            .w(width)
            .px(14)
            .py(7)
            .rounded(8)
            .bg(rgb(t.surface_alt))
            .border(1, rgb(t.border_strong))
            .shadow_md()
            .opacity(k)
            .children(|ui| {
                ui.text(&msg).text_size(13).text_color(rgb(t.text)).text_align(cpui::Align::Center).w_fill();
            });
    }

    /// 把第 `from` 个标签挪到第 `to` 个的位置。
    pub(crate) fn move_tab(&mut self, from: usize, to: usize) {
        if from == to || from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }
        let active = self.tabs[self.active].id;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = self.tabs.iter().position(|t| t.id == active).unwrap_or(0);
    }
}
