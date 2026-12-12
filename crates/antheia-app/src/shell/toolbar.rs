//! 第二栏：编辑工具栏（常驻一行）。左 = 撤销 / 重做 / 查找；中 = 跟着光标所在处换的工具
//! （正文：格式与插入；表格：行内格式与表格操作；代码块：无）；右 = 视图模式（字数在状态栏）。

use antheia_engine::Spot;
use cpui::Ui;

use super::controls::{icon_button, segmented, vsep};
use super::look::rgb;
use super::view_mode::ViewMode;
use super::{Cmd, Workbench};

/// 工具栏高度。
pub(crate) const BAR_H: f32 = 34.0;
const BUTTON: f32 = 26.0;

/// `None` 是分隔线。
const FORMAT: &[Option<Cmd>] = &[
    Some(Cmd::Bold), Some(Cmd::Italic), Some(Cmd::Strike), Some(Cmd::Code), Some(Cmd::Highlight), None,
    Some(Cmd::Heading1), Some(Cmd::Heading2), Some(Cmd::Heading3), None, Some(Cmd::Quote), Some(Cmd::BulletList),
    Some(Cmd::NumberedList), Some(Cmd::TaskList), Some(Cmd::Outdent), Some(Cmd::Indent), None, Some(Cmd::InsertTable), Some(Cmd::InsertLink), Some(Cmd::InsertImage), Some(Cmd::InsertCodeBlock),
    Some(Cmd::InsertMath), Some(Cmd::HorizontalRule),
];

/// 表格里只留行内格式，插入类的换成表格操作。
const TABLE_FORMAT: &[Option<Cmd>] = &[
    Some(Cmd::Bold), Some(Cmd::Italic), Some(Cmd::Strike), Some(Cmd::Code), Some(Cmd::Highlight), Some(Cmd::InsertLink), None,
];

const TABLE: &[Option<Cmd>] = &[
    None, Some(Cmd::RowAbove), Some(Cmd::RowBelow), Some(Cmd::ColumnLeft), Some(Cmd::ColumnRight), Some(Cmd::DeleteRow), Some(Cmd::DeleteColumn),
];

const MODES: [(ViewMode, &str); 4] = [(ViewMode::Edit, "编辑"), (ViewMode::Source, "源码"), (ViewMode::Split, "分栏"), (ViewMode::Read, "阅读")];

impl Workbench {
    pub(crate) fn toolbar(&mut self, ui: &mut Ui<'_>) {
        let t = self.theme.clone();
        let editable = self.mode != ViewMode::Read;
        let spot = self.editor().spot();
        let mut run = None;
        let mut picker_at = None;
        let mut mode = None;
        let find_on = self.find.is_some();
        ui.row().w_fill().h(BAR_H).px(10).gap(2).items_center().bg(rgb(t.surface)).children(|ui| {
            for (cmd, on) in [(Cmd::Undo, false), (Cmd::Redo, false), (Cmd::Find, find_on)] {
                if icon_button(ui, &t, cmd.icon(), &cmd.label_with_key(), BUTTON, on).clicked() {
                    run = Some(cmd);
                }
            }
            // 工具跟着光标所在处换：表格里给表格操作，代码块、公式里格式无意义，只留提示。
            let fade = super::controls::appear(ui, ("tools", format!("{spot:?}")));
            ui.row().w_fill().gap(2).items_center().overflow_hidden().opacity(0.3 + 0.7 * fade).children(|ui| {
                if !editable {
                    return;
                }
                vsep(ui, &t);
                let tools: Vec<Option<Cmd>> = match spot {
                    Spot::Table => TABLE_FORMAT.iter().chain(TABLE).copied().collect(),
                    Spot::Block => Vec::new(),
                    Spot::Prose => FORMAT.to_vec(),
                };
                if tools.is_empty() {
                    ui.row().pl(6).children(|ui| {
                        ui.text("代码与公式按原文编辑").text_size(12).text_color(rgb(t.text_faint));
                    });
                }
                for c in tools {
                    match c {
                        Some(c) => {
                            let r = icon_button(ui, &t, c.icon(), &c.label_with_key(), BUTTON, false);
                            if r.clicked() {
                                if c == Cmd::InsertTable {
                                    picker_at = Some(r.rect());
                                } else {
                                    run = Some(c);
                                }
                            }
                        }
                        None => vsep(ui, &t),
                    }
                }
            });
            if let Some(m) = segmented(ui, &t, &MODES, self.mode) {
                mode = Some(m);
            }
        });
        ui.row().w_fill().h(1).bg(rgb(t.border)).children(|_| {});
        if let Some(cmd) = run {
            cmd.run(self, ui);
            self.focus_editor();
        }
        if let Some(r) = picker_at {
            self.open_table_picker(r.x - 12.0, r.y + r.h + 4.0);
        }
        if let Some(m) = mode {
            self.set_mode(m);
        }
    }

    /// 字数统计提示。
    pub(crate) fn show_stats(&mut self) {
        let s = self.editor().stats();
        let sel = if s.selected > 0 { format!("，选中 {} 字", s.selected) } else { String::new() };
        self.toast(format!("{} 字 · {} 字符 · {} 段 · {} 行 · 约 {} 分钟读完{sel}", s.words, s.chars, s.paragraphs, s.lines, s.minutes));
    }

    /// 手动检查更新（后台请求，有结果就提示）。
    pub(crate) fn check_update(&mut self) {
        self.toast("正在检查更新…");
        #[cfg(windows)]
        if self.settings.auto_update {
            self.schedule_manual_auto_update();
            return;
        }
        let post = self.post();
        std::thread::spawn(move || {
            post(match crate::update::check() {
                Ok(Some(v)) => super::Job::UpdateFound(v, true),
                Ok(None) => super::Job::Toast(format!("已是最新版本 {}", crate::update::CURRENT_VERSION)),
                Err(e) => super::Job::Toast(format!("检查更新失败：{e}")),
            });
        });
    }

    #[cfg(windows)]
    fn schedule_manual_auto_update(&mut self) {
        if let Some(update) = &self.staged_update {
            self.toast(format!(
                "检测到新版本 {}，已安装好，重启应用以更新",
                update.version
            ));
            return;
        }
        if self.update_check_started {
            self.manual_update_requested = true;
            self.toast("正在检查更新…");
            return;
        }
        self.update_check_started = true;
        let post = self.post();
        std::thread::spawn(move || {
            let result = crate::auto_update::check_and_stage();
            post(super::Job::AutoUpdateFinished {
                result,
                manual: true,
            });
        });
    }
}
