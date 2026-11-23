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

use gpui::{AnimationExt, Context, Entity, MouseButton, SharedString, div, prelude::*, px};

use crate::editor::Editor;
use crate::text_field::TextField;
use crate::theme_bridge as tb;

/// 面板里的一条命令。`kind` 决定执行什么；标题与状态在渲染时拼。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandKind {
    NewFile,
    /// 另开一个窗口（Ctrl+Shift+N）—— 不动当前窗口。
    NewWindow,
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
    /// 打开文件夹（BACKLOG S6）
    OpenFolder,
    /// 收起当前打开的文件夹
    CloseFolder,
    ToggleAutosave,
    ToggleTypewriter,
    ToggleFocusMode,
    Undo,
    Redo,
    OpenSettings,
    /// 把当前窗口截成 PNG，存到 `<数据目录>/screenshots/`。
    Screenshot,
    /// 把选区包成一个链接（BACKLOG S2）。
    Linkify,
    /// 从磁盘选一张图插进文档（BACKLOG S2）。
    InsertImage,
    /// 文档诊断（F-10）：当前文档的规模、解析路径、缓存压力一览。
    DocDiagnostics,
    /// 手动检查更新（RELEASE.md §四 v1）。与启动时的自动检查不同，
    /// 这条**有回声**：有新版弹 toast、没有也弹「已是最新」。
    CheckUpdates,
}

impl CommandKind {
    fn icon(self, dark: bool) -> &'static str {
        match self {
            Self::NewFile => "file-plus",
            Self::NewWindow | Self::ViewSplit => "columns-2",
            Self::Open | Self::OpenFolder => "folder-open",
            Self::CloseFolder => "folder",
            Self::Save | Self::SaveAs => "save",
            Self::Close => "x",
            Self::ExportHtml | Self::ViewSource => "code-xml",
            Self::ExportPdf | Self::DocDiagnostics => "file-text",
            Self::ViewEdit | Self::Replace => "pen-line",
            Self::ViewRead => "book-open",
            Self::ToggleTheme => if dark { "sun" } else { "moon" },
            Self::ZoomIn => "file-plus",
            Self::ZoomOut => "minus",
            Self::ZoomReset => "maximize",
            Self::Find => "search",
            Self::ToggleSidebar => "panel-left",
            Self::ToggleAutosave => "save",
            Self::ToggleTypewriter => "timer",
            Self::ToggleFocusMode | Self::Screenshot | Self::InsertImage => "crop",
            Self::Undo => "undo-2",
            Self::Redo => "redo-2",
            Self::OpenSettings => "settings",
            Self::Linkify => "code",
            Self::CheckUpdates => "arrow-down",
        }
    }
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
    PaletteCommand { kind: CommandKind::NewWindow, title: "新建窗口", hint: "Ctrl+Shift+N", keywords: "new window xinchuangkou" },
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
    PaletteCommand { kind: CommandKind::ViewSplit, title: "视图：分栏", hint: "Ctrl+3", keywords: "view split shitu fenlan" },
    PaletteCommand { kind: CommandKind::ViewRead, title: "视图：阅读", hint: "Ctrl+4", keywords: "view read shitu yuedu" },
    PaletteCommand { kind: CommandKind::ToggleTheme, title: "切换深色 / 浅色主题", hint: "Ctrl+Shift+T", keywords: "theme zhuti dark light" },
    PaletteCommand { kind: CommandKind::ZoomIn, title: "字号放大", hint: "Ctrl+=", keywords: "zoom zihao fangda" },
    PaletteCommand { kind: CommandKind::ZoomOut, title: "字号缩小", hint: "Ctrl+-", keywords: "zoom zihao suoxiao" },
    PaletteCommand { kind: CommandKind::ZoomReset, title: "字号复位", hint: "Ctrl+0", keywords: "zoom zihao fuwei reset" },
    PaletteCommand { kind: CommandKind::ToggleSidebar, title: "切换侧栏", hint: "Ctrl+\\", keywords: "sidebar cebian toggle" },
    PaletteCommand { kind: CommandKind::OpenFolder, title: "打开文件夹", hint: "", keywords: "folder workspace shuxiang open wenjianjia" },
    PaletteCommand { kind: CommandKind::CloseFolder, title: "收起文件夹", hint: "", keywords: "folder workspace close shou" },
    PaletteCommand { kind: CommandKind::ToggleAutosave, title: "切换自动保存", hint: "", keywords: "autosave zidong baocun toggle" },
    PaletteCommand { kind: CommandKind::ToggleTypewriter, title: "切换打字机模式（光标行居中）", hint: "", keywords: "typewriter daziji toggle" },
    PaletteCommand { kind: CommandKind::ToggleFocusMode, title: "切换专注模式（淡化其他段落）", hint: "", keywords: "focus zhuanzhu toggle" },
    PaletteCommand { kind: CommandKind::OpenSettings, title: "打开设置…", hint: "Ctrl+,", keywords: "settings shezhi" },
    PaletteCommand { kind: CommandKind::Screenshot, title: "窗口截图（存为 PNG）", hint: "", keywords: "screenshot jietu capture png" },
    PaletteCommand { kind: CommandKind::Linkify, title: "把选区转成链接", hint: "Ctrl+Shift+L", keywords: "link lianjie href url" },
    PaletteCommand { kind: CommandKind::InsertImage, title: "插入图片…", hint: "Ctrl+Shift+I", keywords: "image picture tupian charu" },
    PaletteCommand { kind: CommandKind::DocDiagnostics, title: "文档诊断", hint: "", keywords: "diagnostic zhenduan perf xingneng dadocument" },
    PaletteCommand { kind: CommandKind::CheckUpdates, title: "检查更新", hint: "", keywords: "update gengxin check version banben" },
];

pub struct CommandPalette {
    pub open: bool,
    pub mode: PaletteMode,
    /// 进场动画序号：每次 open/open_files +1 → 动画 id 变一次 →
    /// 进场从头重放；开着的时候 id 不变，动画停在终点。
    pub enter_seq: u32,
    pub query: Entity<TextField>,
    /// 过滤后列表里的选中下标（不是 COMMANDS 的下标）
    pub selected: usize,
    /// 列表滚动句柄。
    ///
    /// **没有它就没法「跟随选中项」** —— 用户按上下键移动选中项时，
    /// 选中项跑到可视区外就看不见了，只看到高亮消失。有了句柄，
    /// 移动后把选中行滚进视野（见 `scroll_selected_into_view`）。
    pub scroll: gpui::ScrollHandle,
}

impl CommandPalette {
    pub fn new(cx: &mut Context<Editor>) -> Self {
        let query = cx.new(|cx| {
            // 占位符只说「要输入什么」。**不写 Esc 关闭、回车执行** ——
            // 这类提示是把快捷键当说明书贴在界面上，用户既读不到需要时
            // 也找不到，还占掉了输入框的文字空间。命令面板的键位是常识，
            // 真要查有命令面板本身和设置。
            let mut f = TextField::new("输入命令…", cx);
            f.color = gpui::white();
            f.background = gpui::black();
            f
        });
        Self {
            open: false,
            mode: PaletteMode::Commands,
            enter_seq: 0,
            query,
            selected: 0,
            scroll: gpui::ScrollHandle::new(),
        }
    }

    /// 打开文件切换模式（Ctrl+P）。
    pub fn open_files(&mut self) {
        self.open = true;
        self.mode = PaletteMode::Files;
        self.selected = 0;
        self.enter_seq += 1;
    }

    /// 打开命令模式（Ctrl+K）。
    pub fn open(&mut self) {
        self.open = true;
        self.mode = PaletteMode::Commands;
        self.selected = 0;
        self.enter_seq += 1;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.selected = 0;
        self.scroll.set_offset(gpui::Point::default());
    }

    /// 把选中行滚进可视区。
    ///
    /// 用户按 ↑/↓ 移动选中项时，选中项可能已经滚出面板 —— 看不到高亮
    /// 就等于「按了没反应」。所以每次移动后都调这个。
    ///
    /// `row_h` 是行高（与渲染里的 `.h(px(ROW_H))` 保持一致）；
    /// `view_h` 是列表可视高度。
    pub fn scroll_selected_into_view(&self, row_h: f32, view_h: f32) {
        if !self.open {
            return;
        }
        // ⚠️ gpui 的 `ScrollHandle::offset().y` 是 **[−max, 0] 的平移量**
        // （往下滚是负数），而这里算出来的 top/bottom 是**非负距离**。
        // 直接比较符号是反的 —— `doc_view::scroll_distance()` 就是为了
        // 踩过同一个坑而存在的。换算交给 `follow_offset()`，它单独可测。
        let cur = -f32::from(self.scroll.offset().y);
        if let Some(new_top) = follow_offset(self.selected, row_h, view_h, cur) {
            self.scroll
                .set_offset(gpui::Point::new(px(0.0), px(-new_top)));
        }
    }

    /// 过滤：对标题 / 关键词做大小写不敏感的子串匹配。
    /// 返回命中的 `COMMANDS` 下标，保持声明顺序（常用命令在前）。
    pub fn filtered(&self, query_text: &str) -> Vec<usize> {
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
            let label = crate::session::display_file_name(
                &path,
                editor.settings.show_file_extensions,
            );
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
        // 打开文件夹时 `editor.files` 存的是**相对根**的路径，
        // 直接拿来打开会找不到文件（BACKLOG S6）。
        for rel in &editor.files {
            let (path, dir_hint) = match editor.workspace_root.as_ref() {
                Some(root) => {
                    // 目录提示用相对路径的那一段 —— 树里同一个文件名
                    // 可能在多个目录出现，提示得能区分它们
                    let hint = rel
                        .parent()
                        .map(|d| d.to_string_lossy().replace('\\', "/"))
                        .unwrap_or_default();
                    (
                        root.join(rel),
                        if hint.is_empty() {
                            "根目录".to_string()
                        } else {
                            hint
                        },
                    )
                }
                None => (rel.clone(), "同目录".to_string()),
            };
            let key = path.to_string_lossy().to_string();
            if seen.iter().any(|s| s == &key) {
                continue;
            }
            let label = crate::session::display_file_name(
                &path,
                editor.settings.show_file_extensions,
            );
            out.push(FileEntry {
                path,
                label,
                dir_hint,
            });
        }
        out
    }

    /// 文件模式过滤：对「文件名 + 目录提示」做子序列模糊匹配。
    pub fn filtered_files(&self, editor: &Editor, query: &str) -> Vec<FileEntry> {
        let q = query.trim();
        self.file_entries(editor)
            .into_iter()
            .filter(|f| {
                let file_name = f
                    .path
                    .file_name()
                    .map(|name| name.to_string_lossy())
                    .unwrap_or_default();
                q.is_empty()
                    || fuzzy_match(&format!("{} {file_name} {}", f.label, f.dir_hint), q)
            })
            .collect()
    }

    /// 开关类命令在面板里的显示标题（带当前状态）。
    pub fn display_title(cmd: &PaletteCommand, editor: &Editor) -> String {
        match cmd.kind {
            // 没打开文件夹时“收起”没意义 —— 但不在过滤里删，
            // 而是在标题里说明状态（下面 `is_enabled` 负责置灰）。
            CommandKind::CloseFolder => match editor.workspace_root.as_ref() {
                Some(root) => {
                    let name = root
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| root.display().to_string());
                    format!("收起文件夹（{name}）")
                }
                None => cmd.title.to_string(),
            },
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

    /// 按 ↑/↓ 移动选中项，并让列表**跟随**（选中项出视野时滚进来）。
    ///
    /// `delta` 是方向（+1 下、-1 上）；`hit_count` 用来夹住上界 ——
    /// 原来 `down` 没有上界，`selected` 会一直加下去，变成隐形的
    /// 「越界选中」：按回车什么都执行不了。
    ///
    /// 移动之后调 `scroll_selected_into_view`，用户视线跟着高亮走。
    pub fn move_selection(&mut self, delta: isize, hit_count: usize) {
        if hit_count == 0 || !self.open {
            return;
        }
        let cur = self.selected as isize;
        let next = (cur + delta).clamp(0, hit_count as isize - 1) as usize;
        if next != self.selected {
            self.selected = next;
            // 行高 / 可视高度与 render 里的常量保持一致
            self.scroll_selected_into_view(ROW_H, LIST_MAX_H);
        }
    }
}

/// 列表行高，与渲染里 `.h(px(ROW_H))` 保持一致。
pub const ROW_H: f32 = 28.0;

/// 列表可视高度的上限，与渲染里 `.max_h(...)` 保持一致。
pub const LIST_MAX_H: f32 = 380.0;

/// 算出让选中行进入可视区所需的**滚动距离**（非负，向下为正）。
///
/// 返回 `None` 表示「已经在可视区内，不用动」。
///
/// `selected` 是选中行下标，`row_h` 行高，`view_h` 可视高度，
/// `cur` 是**当前已滚动的距离**（不是 gpui 那个负的平移量）。
fn follow_offset(selected: usize, row_h: f32, view_h: f32, cur: f32) -> Option<f32> {
    if row_h <= 0.0 || view_h <= 0.0 {
        return None;
    }
    let top = selected as f32 * row_h;
    let bottom = top + row_h;
    if top < cur {
        // 选中行在可视区上方
        Some(top)
    } else if bottom > cur + view_h {
        // 在下方：贴到底部
        Some(bottom - view_h)
    } else {
        None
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
        match mode {
            PaletteMode::Commands => {
                let hits = self.palette.filtered(&query_text);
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
                            .h(px(ROW_H))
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
                            .child(gpui::svg()
                                .path(format!("icons/{}.svg", cmd.kind.icon(self.settings.dark_theme)))
                                .size(px(14.0))
                                .flex_shrink_0()
                                .text_color(tb::hsla(if is_sel { theme.accent } else { theme.text_muted })))
                            .child(div().flex_1().overflow_hidden().child(title))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(tb::hsla(theme.text_faint))
                                    .child(cmd.hint),
                            )
                            // 悬停即选中（和所有命令面板一致的手感），点击执行
                            .on_hover(move |hovered, _, cx| {
                                if *hovered {
                                    row_editor.update(cx, |e, cx| {
                                        e.palette.selected = pos;
                                        cx.notify();
                                    });
                                }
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
                            .h(px(ROW_H))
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
                            .child(div().flex_1().min_w_0().truncate().child(entry.label.clone()))
                            .child(
                                div()
                                    .max_w(px(150.0))
                                    .min_w_0()
                                    .text_size(px(11.0))
                                    .text_color(tb::hsla(theme.text_faint))
                                    .truncate()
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

        // 进场动效：遮罩 120ms 淡入、面板 150ms 淡入 + 4px 上滑。
        // id 带 enter_seq —— 每次打开都从头播；开着时停在终点。
        let enter_seq = self.palette.enter_seq;
        let panel = div()
            .id("antheia-palette-panel")
            .flex()
            .flex_col()
            .w(px(460.0))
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
            // ⚠️ 滚动**只在外层容器上**。
            //
            // 原来的写法把 `overflow_y_scroll()` 加在整个面板上（包括
            // 输入框），于是滚轮在面板里滚动时，滚动量会继续传给下层
            // 的正文 —— 用户看到「命令面板滚动会使得底下也滚动」。
            //
            // 改法：
            // 1. 面板本身不滚动，只有列表滚动
            // 2. 面板拦掉滚轮事件（`on_scroll_wheel` + `stop_propagation`），
            //    不让它漏到下面去
            // 3. 挂 `track_scroll`，让「跟随选中项」能拿到真实偏移
            .child(
                div()
                    .id("antheia-palette-list")
                    .max_h(px(LIST_MAX_H))
                    .overflow_y_scroll()
                    .track_scroll(&self.palette.scroll)
                    // 面板内的滚轮到此为止，不要传给正文
                    .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                    .p(px(4.0))
                    .child(list),
            )
            // 进场动效必须是链式最后一步（with_animation 返回包装类型，
            // 不能再补子节点）：淡入 + 4px 上滑，id 带 enter_seq。
            .with_animation(
                ("palette-panel", enter_seq),
                gpui::Animation::new(std::time::Duration::from_millis(
                    crate::editor::PANEL_ENTER_MS,
                )),
                |d, delta| d.opacity(delta).mt(px(4.0 * (1.0 - delta))),
            );

        div()
            .absolute()
            .inset_0()
            // 与设置面板同一套中性压暗；浅色主题下用 theme.bg 只会洗白正文。
            .bg(gpui::Hsla { h: 0.0, s: 0.0, l: 0.0, a: 0.34 })
            .flex()
            // ⚠️ **垂直居中**（原来 `items_start` + `pt(64.0)` 是贴顶的）。
            // 命令面板出现在视野中央是通用预期；贴顶会让眼睛每次都要
            // 往上找。
            .items_center()
            .justify_center()
            // 遮罩本身也拦滚动，避免滚轮落在面板外时滚到正文
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|e, _, window, cx| {
                    e.palette.close();
                    // 查询框持有焦点；关掉面板必须还回正文，否则之后
                    // 所有按键都被 handle_key 的焦点门禁吞掉。
                    e.focus.focus(window);
                    cx.notify();
                }),
            )
            .child(panel)
            // 遮罩淡入是链式最后一步。
            .with_animation(
                ("palette-mask", enter_seq),
                gpui::Animation::new(std::time::Duration::from_millis(
                    crate::editor::MASK_FADE_MS,
                )),
                |d, delta| d.opacity(delta),
            )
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
            CommandKind::NewWindow => self.open_new_window(cx),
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
            CommandKind::ZoomReset => self.zoom_reset(cx),
            CommandKind::OpenFolder => {
                self.prompt_open_folder(cx);
            }
            CommandKind::CloseFolder => {
                self.close_workspace(cx);
            }
            CommandKind::ToggleSidebar => {
                // 持久化在 `toggle_sidebar` 里（BACKLOG P3），这里不必重复。
                self.toggle_sidebar(window, cx);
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
            CommandKind::Linkify => {
                if !self.linkify_selection(cx) {
                    self.show_toast(
                        "先选中要变成链接的文字",
                        crate::editor::ToastKind::Info,
                        cx,
                    );
                }
            }
            CommandKind::InsertImage => self.insert_image_from_dialog(cx),
            CommandKind::DocDiagnostics => {
                let line = self.diagnostics_line();
                self.show_toast(line, crate::editor::ToastKind::Info, cx);
                // debug 开着时把完整报告落盘，方便「发日志回来」
                if self.settings.debug {
                    crate::session::append_debug_log(&self.diagnostics_report());
                }
            }
            CommandKind::CheckUpdates => self.check_updates(cx),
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
                        self.show_toast(
                            "当前平台不支持窗口截图",
                            crate::editor::ToastKind::Error,
                            cx,
                        );
                        return;
                    }
                },
                Err(_) => {
                    self.show_toast(
                        "拿不到窗口句柄，截图失败",
                        crate::editor::ToastKind::Error,
                        cx,
                    );
                    return;
                }
            };
            match crate::screenshot::capture_window(hwnd)
                .and_then(|shot| crate::screenshot::save_png(&shot))
            {
                // 成功**不能**走 `save_error`：那个字段的含义是「保存出错」，
                // 界面上的保存按钮会因此变红、悬停写着「保存失败」（BACKLOG U3）。
                // 提示统一走 toast，字段只留给真正的错误。
                Ok(path) => self.show_toast(
                    format!("截图已保存: {}", path.display()),
                    crate::editor::ToastKind::Success,
                    cx,
                ),
                Err(e) => self.show_toast(
                    format!("截图失败: {e}"),
                    crate::editor::ToastKind::Error,
                    cx,
                ),
            }
        }
        #[cfg(not(windows))]
        {
            let _ = window;
            self.show_toast(
                "截图目前只支持 Windows",
                crate::editor::ToastKind::Error,
                cx,
            );
        }
        cx.notify();
    }
}

#[cfg(test)]
mod palette_scroll_tests {
    use super::{follow_offset, LIST_MAX_H, ROW_H};

    /// 选中行已经在可视区内 → 不该动，返回 None。
    ///
    /// 这是「按上下键时列表乱跳」的防线：不该滚的时候坚决不滚。
    #[test]
    fn no_scroll_when_selection_is_already_visible() {
        // 可视 10 行，当前在顶部，选中第 3 行
        assert_eq!(follow_offset(3, 28.0, 280.0, 0.0), None);
    }

    /// 选中行在下方出界 → 把它贴到底部。
    #[test]
    fn scrolls_down_when_selection_goes_below() {
        // 可视 5 行（140px），选中第 6 行（top=168, bottom=196）
        let got = follow_offset(6, 28.0, 140.0, 0.0).expect("应当需要滚动");
        // 期望：bottom(196) - view(140) = 56
        assert!((got - 56.0).abs() < 0.01, "应当滚 56，实际 {got}");
    }

    /// 选中行在上方出界 → 滚回它。
    #[test]
    fn scrolls_up_when_selection_goes_above() {
        // 已滚到 200，选中第 2 行（top=56）在可视区上方
        let got = follow_offset(2, 28.0, 140.0, 200.0).expect("应当需要滚动");
        assert!((got - 56.0).abs() < 0.01, "应当回到 56，实际 {got}");
    }

    /// **符号必须是「距离」不是 gpui 的负平移量。**
    ///
    /// 这个 bug 踩过：`ScrollHandle::offset().y` 是 [-max, 0]，
    /// 直接拿去和正数比较，永远判成「在上方」，列表会被滚到底。
    #[test]
    fn offset_is_a_positive_distance_not_a_negative_translation() {
        // 已滚 140px、可视 5 行：第 6 行（top=168, bottom=196）已经落在
        // [140, 280] 里，**不该滚**。如果谁把符号弄反了，`cur` 会算成
        // -140，第 6 行就会被判成「在上方」而把列表滚回去 —— 这条断言
        // 就会失败。
        assert_eq!(
            follow_offset(6, 28.0, 140.0, 140.0),
            None,
            "第 6 行已经在可视区内，不该滚动"
        );

        // 继续往下走到第 10 行（top=280, bottom=308）—— 确实出界了
        let got = follow_offset(10, 28.0, 140.0, 140.0).expect("应当需要滚动");
        assert!(
            got > 0.0,
            "返回的必须是正的距离（非负），实际 {got} —— 若为负说明符号又写反了"
        );
        // 期望：bottom(308) - view(140) = 168
        assert!((got - 168.0).abs() < 0.01, "应当滚 168，实际 {got}");
    }

    /// 参数退化时不崩、不乱滚。
    #[test]
    fn degenerate_sizes_do_not_scroll() {
        assert_eq!(follow_offset(5, 0.0, 100.0, 0.0), None, "行高为 0");
        assert_eq!(follow_offset(5, 28.0, 0.0, 0.0), None, "可视高度为 0");
    }

    /// 从第 0 行一路按 ↓ 走到底：每一行都必须能被看见。
    #[test]
    fn every_row_becomes_visible_when_walking_down() {
        let view_h = LIST_MAX_H;
        let mut cur = 0.0f32;
        for sel in 0..60usize {
            if let Some(d) = follow_offset(sel, ROW_H, view_h, cur) {
                cur = d;
            }
            let top = sel as f32 * ROW_H;
            let bottom = top + ROW_H;
            assert!(
                top >= cur - 0.01 && bottom <= cur + view_h + 0.01,
                "走到第 {sel} 行时它不在可视区（top={top} bottom={bottom} cur={cur}）"
            );
        }
    }
}
