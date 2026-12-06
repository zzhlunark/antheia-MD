//! 选中文字时浮在选区上方的格式条：常用行内格式，外加「更多」打开右键菜单。

use cpui::{Place, Ui};

use super::Workbench;
use super::commands::Cmd::{self, *};
use super::controls::{icon_button, vsep};
use super::look::rgb;
use super::view_mode::ViewMode;

const TOOLS: &[Cmd] = &[Bold, Italic, Strike, Code, Highlight, InsertLink];
const H: f32 = 34.0;

impl Workbench {
    pub(crate) fn selection_bar(&mut self, ui: &mut Ui<'_>) {
        if self.mode != ViewMode::Edit || self.menu.is_some() || self.palette.is_some() || self.confirm.is_some() || self.link_dialog.is_some() {
            return;
        }
        let e = self.editor();
        if e.spot() == antheia_engine::Spot::Block {
            return;
        }
        let Some(((x, top), (_, bottom))) = e.selection_box() else { return };
        let t = self.theme.clone();
        let above = top - H - 8.0;
        let y = if above < 90.0 { bottom + 8.0 } else { above };
        let k = super::controls::appear(ui, "selbar-in");
        let mut run = None;
        let mut more = None;
        // 浮条约 220 宽：贴着选区起点，别出右边界。
        let x = x.min(ui.window_size().0 - 230.0).max(8.0);
        ui.overlay(Place::At(x, y + 4.0 * (1.0 - k)))
            .flex_row()
            .h(H)
            .px(4)
            .gap(1)
            .items_center()
            .rounded(8)
            .bg(rgb(t.surface))
            .border(1, rgb(t.border_strong))
            .shadow_md()
            .opacity(k)
            .children(|ui| {
                for &cmd in TOOLS {
                    if icon_button(ui, &t, cmd.icon(), &cmd.label_with_key(), 26.0, false).clicked() {
                        run = Some(cmd);
                    }
                }
                vsep(ui, &t);
                let r = icon_button(ui, &t, "ellipsis", "更多", 26.0, false);
                if r.clicked() {
                    more = Some((r.rect().x, r.rect().y + r.rect().h));
                }
            });
        if let Some(cmd) = run {
            cmd.run(self, ui);
            self.focus_editor();
        }
        if let Some(at) = more {
            self.open_menu(at);
        }
    }
}
