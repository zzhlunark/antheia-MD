//! `Ctrl+K` 命令面板与 `Ctrl+P` 文件切换器。
//!
//! 设计取舍（用户定的方向）：**设置和命令的入口收敛到一处** ——
//! 凡是有快捷键的功能都进面板（带快捷键提示），开关类的命令在这里
//! 直接显示当前状态（侧栏：开 / 关）。标题栏的图标按钮是快捷键的
//! 可见化入口，不是第二套设置；两者调用的是同一批 `Editor` 方法，
//! 不存在两份逻辑。
//!
//! `Ctrl+P` 是同一块面板的**文件模式**：数据源换成「最近文件 +
//! 同目录文件」，过滤换成子序列模糊匹配，回车直接打开。

use std::path::PathBuf;

use gpui::{Context, Entity, MouseButton, SharedString, div, prelude::*, px};

use crate::editor::Editor;
use crate::text_field::TextField;
use crate::theme_bridge as tb;

/// 面板里的一条命令。`kind` 决定执行什么；标题与状态在渲染时拼。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandKind {
    NewFile,
    Open,
    Save,
    SaveAs,
    Close,
    ExportHtml,
    ExportPdf,
    ViewEdit,
    ViewSource,
    ViewSplit,
    ViewRead,
    ToggleTheme,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Find,
    Replace,
    ToggleSidebar,
    ToggleAutosave,
    ToggleTypewriter,
    ToggleFocusMode,
    Undo,
    Redo,
    OpenSettings,
    /// 把当前窗口截成 PNG，存到 `<数据目录>/screenshots/`。
    Screenshot,
}

/// 面板的两种模式：`Ctrl+K` 列命令，`Ctrl+P` 切文件。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteMode {
    Commands,
    Files,
}

/// 文件模式的一行：最近文件 + 同目录文件。
#[derive(Debug)]
pub struct FileEntry {
    pub path: PathBuf,
    pub label: String,
    /// 所在目录的尾部两段（给「不同目录的同名文件」一点上下文）
    pub dir_hint: String,
}

/// 子序列模糊匹配：`nk` 命中 `markdown`。大小写不敏感。
pub fn fuzzy_match(haystack: &str, needle: &str) -> bool {
    let h: Vec<char> = haystack.to_lowercase().chars().collect();
    let mut hi = 0usize;
    for n in needle.to_lowercase().chars() {
        match h[hi..].iter().position(|&c| c == n) {
            Some(off) => hi += off + 1,
            None => return false,
        }
    }
    true
}

pub struct PaletteCommand {
    pub kind: CommandKind,
    pub title: &'static str,
    /// 快捷键提示（纯展示，真正的键位注册在 `handle_key`）
    pub hint: &'static str,
    /// 过滤关键词：拼音首字母 / 英文别名都放这里
    pub keywords: &'static str,
}

pub const COMMANDS: &[PaletteCommand] = &[
    PaletteCommand { kind: CommandKind::NewFile, title: "新建文档", hint: "Ctrl+N", keywords: "new xinjian" },
    PaletteCommand { kind: CommandKind::Open, title: "打开文件…", hint: "Ctrl+O", keywords: "open dakai" },
    PaletteCommand { kind: CommandKind::Save, title: "保存", hint: "Ctrl+S", keywords: "save baocun" },
    PaletteCommand { kind: CommandKind::SaveAs, title: "另存为…", hint: "Ctrl+Shift+S", keywords: "saveas lingcun" },
    PaletteCommand { kind: CommandKind::ExportHtml, title: "导出 HTML", hint: "Ctrl+Shift+E", keywords: "export daochu html" },
    PaletteCommand { kind: CommandKind::ExportPdf, title: "导出 PDF", hint: "Ctrl+Shift+P", keywords: "export daochu pdf" },
    PaletteCommand { kind: CommandKind::Close, title: "关闭窗口", hint: "Ctrl+W", keywords: "close guanbi" },
    PaletteCommand { kind: CommandKind::Undo, title: "撤销", hint: "Ctrl+Z", keywords: "undo chexiao" },
    PaletteCommand { kind: CommandKind::Redo, title: "重做", hint: "Ctrl+Shift+Z", keywords: "redo zhongzuo" },
    PaletteCommand { kind: CommandKind::Find, title: "查找…", hint: "Ctrl+F", keywords: "find chazhao search" },
    PaletteCommand { kind: CommandKind::Replace, title: "替换…", hint: "Ctrl+H", keywords: "replace tihuan" },
    PaletteCommand { kind: CommandKind::ViewEdit, title: "视图：编辑（所见即所得）", hint: "Ctrl+1", keywords: "view edit shitu bianji wysiwyg" },
    PaletteCommand { kind: CommandKind::ViewSource, title: "视图：源码", hint: "Ctrl+2", keywords: "view source shitu yuanma" },
    PaletteCommand { kind: CommandKind::ViewSplit, title: "视图：分栏", hint: "Ctrl+3 后循环", keywords: "view split shitu fenlan" },
    PaletteCommand { kind: CommandKind::ViewRead, title: "视图：阅读", hint: "Ctrl+E 循环", keywords: "view read shitu yuedu" },
    PaletteCommand { kind: CommandKind::ToggleTheme, title: "切换深色 / 浅色主题", hint: "Ctrl+Shift+T", keywords: "theme zhuti dark light" },
    PaletteCommand { kind: CommandKind::ZoomIn, title: "字号放大", hint: "Ctrl+=", keywords: "zoom zihao fangda" },
    PaletteCommand { kind: CommandKind::ZoomOut, title: "字号缩小", hint: "Ctrl+-", keywords: "zoom zihao suoxiao" },
    PaletteCommand { kind: CommandKind::ZoomReset, title: "字号复位", hint: "Ctrl+0", keywords: "zoom zihao fuwei reset" },
    PaletteCommand { kind: CommandKind::ToggleSidebar, title: "切换侧栏", hint: "Ctrl+\\", keywords: "sidebar cebian toggle" },
    PaletteCommand { kind: CommandKind::ToggleAutosave, title: "切换自动保存", hint: "", keywords: "autosave zidong baocun toggle" },
    PaletteCommand { kind: CommandKind::ToggleTypewriter, title: "切换打字机模式（光标行居中）", hint: "", keywords: "typewriter daziji toggle" },
    PaletteCommand { kind: CommandKind::ToggleFocusMode, title: "切换专注模式（淡化其他段落）", hint: "", keywords: "focus zhuanzhu toggle" },
    PaletteCommand { kind: CommandKind::OpenSettings, title: "打开设置…", hint: "Ctrl+,", keywords: "settings shezhi" },
    PaletteCommand { kind: CommandKind::Screenshot, title: "窗口截图（存为 PNG）", hint: "", keywords: "screenshot jietu capture png" },
];

pub struct CommandPalette {
    pub open: bool,
    pub mode: PaletteMode,
    pub query: Entity<TextField>,
    /// 过滤后列表里的选中下标（不是 COMMANDS 的下标）
    pub selected: usize,
}

impl CommandPalette {
    pub fn new(cx: &mut Context<Editor>) -> Self {
        let query = cx.new(|cx| {
            let mut f = TextField::new("输入命令…（回车执行，Esc 关闭）", cx);
            f.color = gpui::white();
            f.background = gpui::black();
            f
        });
        Self {
            open: false,
            mode: PaletteMode::Commands,
            query,
            selected: 0,
        }
    }

    /// 打开文件切换模式（Ctrl+P）。
    pub fn open_files(&mut self) {
        self.open = true;
        self.mode = PaletteMode::Files;
        self.selected = 0;
    }

    /// 打开命令模式（Ctrl+K）。
    pub fn open(&mut self) {
        self.open = true;
        self.mode = PaletteMode::Commands;
        self.selected = 0;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.selected = 0;
    }

    /// 过滤：对标题 / 关键词做大小写不敏感的子串匹配。
    /// 返回命中的 `COMMANDS` 下标，保持声明顺序（常用命令在前）。
    pub fn filtered(&self, editor: &Editor, query_text: &str) -> Vec<usize> {
        let q = query_text.trim().to_ascii_lowercase();
        COMMANDS
            .iter()
            .enumerate()
            .filter(|(_, cmd)| {
                q.is_empty() || cmd.title.to_lowercase().contains(&q) || cmd.keywords.contains(&q)
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// 文件模式的数据源：最近文件在前，同目录文件随后（按 path 去重）。
    pub fn file_entries(&self, editor: &Editor) -> Vec<FileEntry> {
        let mut out: Vec<FileEntry> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        for r in &editor.settings.recent {
            let path = PathBuf::from(&r.path);
            let label = path
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_else(|| r.path.clone());
            let dir = path
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            // 目录提示只留尾部两段，太长的路径在窄面板里没法看
            let parts: Vec<&str> = dir.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
            let dir_hint = parts
                .iter()
                .rev()
                .take(2)
                .rev()
                .copied()
                .collect::<Vec<_>>()
                .join("/");
            seen.push(r.path.clone());
            out.push(FileEntry { path, label, dir_hint });
        }
        for p in &editor.files {
            let key = p.to_string_lossy().to_string();
            if seen.iter().any(|s| s == &key) {
                continue;
            }
            let label = p
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_default();
            out.push(FileEntry {
                path: p.clone(),
                label,
                dir_hint: "同目录".to_string(),
            });
        }
        out
    }

    /// 文件模式过滤：对「文件名 + 目录提示」做子序列模糊匹配。
    pub fn filtered_files(&self, editor: &Editor, query: &str) -> Vec<FileEntry> {
        let q = query.trim();
        self.file_entries(editor)
            .into_iter()
            .filter(|f| q.is_empty() || fuzzy_match(&format!("{} {}", f.label, f.dir_hint), q))
            .collect()
    }

    /// 开关类命令在面板里的显示标题（带当前状态）。
    pub fn display_title(cmd: &PaletteCommand, editor: &Editor) -> String {
        match cmd.kind {
            CommandKind::ToggleSidebar => {
                format!("{}（{}）", cmd.title, if editor.sidebar { "开" } else { "关" })
            }
            CommandKind::ToggleAutosave => {
                format!("{}（{}）", cmd.title, if editor.autosave { "开" } else { "关" })
            }
            CommandKind::ToggleTypewriter => {
                format!("{}（{}）", cmd.title, if editor.typewriter { "开" } else { "关" })
            }
            CommandKind::ToggleFocusMode => {
                format!("{}（{}）", cmd.title, if editor.focus_mode { "开" } else { "关" })
            }
            CommandKind::ToggleTheme => {
                format!(
                    "{}（当前{}）",
                    cmd.title,
                    if editor.theme.appearance == antheia_theme::Appearance::Dark {
                        "深色"
                    } else {
                        "浅色"
                    }
                )
            }
            _ => cmd.title.to_string(),
        }
    }
}

impl Editor {
    /// 渲染命令面板 / 文件切换器。挂在所有层之上。
    pub fn render_palette(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = self.theme.clone();
        let editor = cx.entity();
        let query_text = self.palette.query.read(cx).text.clone();
        let mode = self.palette.mode;
        let body_font = self.fonts.body.family.clone();

        let mut list = gpui::div().flex().flex_col();
        let hit_count;
        match mode {
            PaletteMode::Commands => {
                let hits = self.palette.filtered(self, &query_text);
                hit_count = hits.len();
                if self.palette.selected >= hits.len() {
                    self.palette.selected = hits.len().saturating_sub(1);
                }
                let selected = self.palette.selected;
                for (pos, &ci) in hits.iter().enumerate() {
                    let cmd = &COMMANDS[ci];
                    let row_editor = editor.clone();
                    let run_editor = editor.clone();
                    let title = CommandPalette::display_title(cmd, self);
                    let is_sel = pos == selected;
                    list = list.child(
                        div()
                            .id(SharedString::from(format!("cmd-{ci}")))
                            .cursor(gpui::CursorStyle::PointingHand)
                            .h(px(28.0))
                            .px(px(10.0))
                            .rounded_sm()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(is_sel, |d| d.bg(tb::hsla_alpha(theme.hover)))
                            .hover(move |d| d.bg(tb::hsla_alpha(theme.hover)))
                            .text_color(tb::hsla(if is_sel { theme.accent } else { theme.text }))
                            .text_size(px(12.5))
                            .font_family(body_font.clone())
                            .child(div().flex_1().overflow_hidden().child(title))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(tb::hsla(theme.text_faint))
                                    .child(cmd.hint),
                            )
                            // 悬停即选中（和所有命令面板一致的手感），点击执行
                            .on_hover(move |_hovered, _, cx| {
                                row_editor.update(cx, |e, cx| {
                                    e.palette.selected = pos;
                                    cx.notify();
                                });
                            })
                            .on_click(move |_, window, cx| {
                                run_editor.update(cx, |e, cx| {
                                    e.run_palette_command(ci, window, cx);
                                });
                            }),
                    );
                }
                if hits.is_empty() {
                    list = list.child(
                        div()
                            .h(px(32.0))
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .text_color(tb::hsla(theme.text_faint))
                            .text_size(px(12.0))
                            .font_family(body_font.clone())
                            .child("没有匹配的命令"),
                    );
                }
            }
            PaletteMode::Files => {
                let hits = self.palette.filtered_files(self, &query_text);
                hit_count = hits.len();
                if self.palette.selected >= hits.len() {
                    self.palette.selected = hits.len().saturating_sub(1);
                }
                let selected = self.palette.selected;
                for (pos, entry) in hits.iter().enumerate() {
                    let row_editor = editor.clone();
                    let open_editor = editor.clone();
                    let path = entry.path.clone();
                    let dir_hint = entry.dir_hint.clone();
                    let is_sel = pos == selected;
                    let is_cur = self.path.as_ref() == Some(&entry.path);
                    list = list.child(
                        div()
                            .id(SharedString::from(format!("quick-{}", entry.path.display())))
                            .cursor(gpui::CursorStyle::PointingHand)
                            .h(px(28.0))
                            .px(px(10.0))
                            .rounded_sm()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(is_sel, |d| d.bg(tb::hsla_alpha(theme.hover)))
                            .hover(move |d| d.bg(tb::hsla_alpha(theme.hover)))
                            .text_color(tb::hsla(if is_sel || is_cur {
                                theme.accent
                            } else {
                                theme.text
                            }))
                            .text_size(px(12.5))
                            .font_family(body_font.clone())
                            .child(div().flex_1().overflow_hidden().child(entry.label.clone()))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(tb::hsla(theme.text_faint))
                                    .overflow_hidden()
                                    .child(dir_hint),
                            )
                            .on_hover(move |_hovered, _, cx| {
                                row_editor.update(cx, |e, cx| {
                                    e.palette.selected = pos;
                                    cx.notify();
                                });
                            })
                            .on_click(move |_, window, cx| {
                                open_editor.update(cx, |e, cx| {
                                    e.palette.close();
                                    e.focus.focus(window);
                                    e.request_file_action(
                                        crate::editor::FileAction::Open(path.clone()),
                                        window,
                                        cx,
                                    );
                                });
                            }),
                    );
                }
                if hits.is_empty() {
                    list = list.child(
                        div()
                            .h(px(32.0))
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .text_color(tb::hsla(theme.text_faint))
                            .text_size(px(12.0))
                            .font_family(body_font.clone())
                            .child("没有匹配的文件"),
                    );
                }
            }
        }
        let _ = hit_count;

        let panel = div()
            .id("antheia-palette-panel")
            .flex()
            .flex_col()
            .w(px(460.0))
            .max_h(px(420.0))
            .overflow_y_scroll()
            .rounded_lg()
            .border_1()
            .border_color(tb::hsla(theme.border))
            .bg(tb::hsla(theme.surface))
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .p(px(8.0))
                    .border_b_1()
                    .border_color(tb::hsla(theme.border))
                    .child(self.palette.query.clone()),
            )
            .child(list);

        div()
            .absolute()
            .inset_0()
            .bg(tb::rgba(theme.bg, 0.25))
            .flex()
            .items_start()
            .justify_center()
            .pt(px(64.0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|e, _, _, cx| {
                    e.palette.close();
                    cx.notify();
                }),
            )
            .child(panel)
    }

    pub(crate) fn run_palette_command(
        &mut self,
        index: usize,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let Some(cmd) = COMMANDS.get(index) else { return };
        let kind = cmd.kind;
        self.palette.close();
        // 焦点还给正文，命令里要抢焦点（查找框）的自己会抢
        self.focus.focus(window);
        match kind {
            CommandKind::NewFile => {
                self.request_file_action(crate::editor::FileAction::New, window, cx)
            }
            CommandKind::Open => self.choose_file(cx),
            CommandKind::Save => {
                if self.path.is_none() {
                    self.save_as(cx);
                } else {
                    self.save(cx);
                }
            }
            CommandKind::SaveAs => self.save_as(cx),
            CommandKind::ExportHtml => self.export_file(false, cx),
            CommandKind::ExportPdf => self.export_file(true, cx),
            CommandKind::Close => {
                self.request_file_action(
                    crate::editor::FileAction::Close(window.window_handle()),
                    window,
                    cx,
                );
            }
            CommandKind::Undo => self.undo(cx),
            CommandKind::Redo => self.redo(cx),
            CommandKind::Find => self.open_search(false, window, cx),
            CommandKind::Replace => self.open_search(true, window, cx),
            CommandKind::ViewEdit => self.set_view(crate::editor::ViewMode::Edit, cx),
            CommandKind::ViewSource => self.set_view(crate::editor::ViewMode::Source, cx),
            CommandKind::ViewSplit => self.set_view(crate::editor::ViewMode::Split, cx),
            CommandKind::ViewRead => self.set_view(crate::editor::ViewMode::Read, cx),
            CommandKind::ToggleTheme => self.toggle_theme(cx),
            CommandKind::ZoomIn => self.zoom(1.0, cx),
            CommandKind::ZoomOut => self.zoom(-1.0, cx),
            CommandKind::ZoomReset => {
                let mut p = self.doc.params();
                p.body_size = antheia_theme::DARK.typography.body_size;
                self.theme.typography.body_size = p.body_size;
                self.theme_epoch += 1;
                self.doc.set_params(p);
                self.settings.font_size = p.body_size;
                crate::session::save(&self.settings);
                cx.notify();
            }
            CommandKind::ToggleSidebar => {
                self.sidebar = !self.sidebar;
                self.settings.sidebar = self.sidebar;
                if self.sidebar {
                    self.refresh_sidebar();
                }
                crate::session::save(&self.settings);
                cx.notify();
            }
            CommandKind::ToggleAutosave => {
                self.autosave = !self.autosave;
                self.settings.autosave = self.autosave;
                crate::session::save(&self.settings);
                self.ensure_autosave_timer(cx);
                if self.autosave {
                    self.save(cx);
                }
                cx.notify();
            }
            CommandKind::ToggleTypewriter => self.toggle_typewriter(cx),
            CommandKind::ToggleFocusMode => self.toggle_focus_mode(cx),
            CommandKind::OpenSettings => {
                self.show_settings = true;
                cx.notify();
            }
            CommandKind::Screenshot => self.take_screenshot(window, cx),
        }
        cx.notify();
    }

    /// 把当前窗口截成 PNG，存到 `<数据目录>/screenshots/`。
    ///
    /// 截图在**用户按下命令的这一帧**做：此时命令面板已经关掉
    /// （`self.palette.close()` 在上面），正文完全可见。若等到下一帧再截，
    /// 面板可能还在淡出。
    fn take_screenshot(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        #[cfg(windows)]
        {
            use raw_window_handle::HasWindowHandle;
            let hwnd = match window.window_handle() {
                Ok(h) => match h.as_raw() {
                    raw_window_handle::RawWindowHandle::Win32(w) => w.hwnd.get(),
                    _ => {
                        self.save_error = Some("当前平台不支持窗口截图".into());
                        return;
                    }
                },
                Err(_) => {
                    self.save_error = Some("拿不到窗口句柄，截图失败".into());
                    return;
                }
            };
            match crate::screenshot::capture_window(hwnd)
                .and_then(|shot| crate::screenshot::save_png(&shot))
            {
                // 成功也走 `save_error` 这个渠道：它是项目里唯一
                // 「浮在正文上的一条提示」，成功信息同样需要它。
                Ok(path) => self.save_error = Some(format!("截图已保存: {}", path.display())),
                Err(e) => self.save_error = Some(format!("截图失败: {e}")),
            }
        }
        #[cfg(not(windows))]
        {
            let _ = window;
            self.save_error = Some("截图目前只支持 Windows".into());
        }
        cx.notify();
    }
}
