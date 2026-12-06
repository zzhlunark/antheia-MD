//! 插入表格的 8×8 方格选择器：悬停预览大小，点击插入。

use cpui::{Place, Ui};

use super::Workbench;
use super::look::rgb;

pub(crate) const GRID: usize = 8;
const CELL: f32 = 16.0;
const GAP: f32 = 2.0;

pub(crate) struct TablePicker {
    at: (f32, f32),
    hover: (usize, usize),
    fresh: bool,
}

impl Workbench {
    pub(crate) fn open_table_picker(&mut self, x: f32, y: f32) {
        self.table_picker = Some(TablePicker { at: (x, y), hover: (0, 0), fresh: true });
    }

    pub(crate) fn table_picker_panel(&mut self, ui: &mut Ui<'_>) {
        let Some(p) = self.table_picker.as_ref() else { return };
        let t = self.theme.clone();
        let (hr, hc) = p.hover;
        let (at, fresh) = (p.at, p.fresh);
        let k = super::controls::appear(ui, "table-picker-in");
        let mut over = None;
        let mut pick = None;
        let (_, r) = ui
            .overlay(Place::At(at.0.round(), (at.1 + 4.0 * (1.0 - k)).round()))
            .p(10)
            .gap(6)
            .rounded(8)
            .bg(rgb(t.surface))
            .border(1, rgb(t.border_strong))
            .shadow_lg()
            .opacity(k)
            .flex_col()
            .children_with_response(|ui| {
                // 指针落在哪一格按位置直接算（格子之间的缝也算），当帧就跟上。
                let grid_rect = ui.local("table-grid-rect", || None::<cpui::Rect>);
                if let (Some(g), Some((px, py))) = (grid_rect, ui.input().pointer)
                    && g.contains(px, py)
                {
                    let step = CELL + GAP;
                    let c = (((px - g.x) / step) as usize).min(GRID - 1);
                    let r = (((py - g.y) / step) as usize).min(GRID - 1);
                    over = Some((r + 1, c + 1));
                }
                let (hr, hc) = over.unwrap_or((hr, hc));
                let (_, grid) = ui.column().gap(GAP).children_with_response(|ui| {
                    for r in 0..GRID {
                        ui.row().gap(GAP).children(|ui| {
                            for c in 0..GRID {
                                let on = r < hr && c < hc;
                                // 选中的格子铺一层淡淡的强调色，没有描边（1px 边落在半像素上会一粗一细）。
                                let fill = if on { rgb(t.accent).alpha(0.28) } else { rgb(t.border).alpha(0.45) };
                                // 每格登记成可命中的部件：指针跨格时悬停对象变了，窗口才会重画。
                                ui.row().size(CELL, CELL).rounded(3).bg(fill).children_with_response(|_| {});
                            }
                        });
                    }
                });
                ui.local_mut("table-grid-rect", || None, |v| *v = Some(grid.rect()));
                // 点击落在格子上（格子本身是部件，网格收不到 clicked），松开时按指针所在格插入。
                if over.is_some() && ui.input().released {
                    pick = over;
                }
                let label = if hr == 0 { "插入表格".to_string() } else { format!("{hr} 行 × {hc} 列") };
                ui.row().pt(6).children(|ui| {
                    ui.text(label).text_size(12).text_color(rgb(t.text_muted));
                });
            });
        if let Some(p) = self.table_picker.as_mut() {
            p.fresh = false;
            if let Some(h) = over {
                p.hover = h;
            }
        }
        if let Some((rows, cols)) = pick {
            self.table_picker = None;
            self.editor_mut().insert_table(rows, cols);
            self.focus_editor();
        } else if !fresh && !super::controls::over(ui, &r) && (ui.input().pressed || ui.input().secondary) {
            self.table_picker = None;
        }
    }
}
