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
use crate::editor::table_menu::*;
use antheia_doc::TableEdit;
use antheia_markdown::Align;
use crate::text_field::TextField;
use crate::theme_bridge as tb;

mod model;
mod render;
mod run;

pub use model::*;
#[cfg(test)]
mod tests;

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
    /// 插入 3×3 表格（Ctrl+T）。
    InsertTable,
    /// 表格结构编辑。只在光标位于表格时列出（见 `CommandPalette::in_table`）。
    Table(antheia_doc::TableEdit),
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
            Self::InsertTable => "table",
            Self::Table(edit) => match edit {
                TableEdit::Align(Align::Left) => "align-left",
                TableEdit::Align(Align::Center) => "align-center",
                TableEdit::Align(Align::Right) => "align-right",
                TableEdit::DeleteRow => "row-minus",
                TableEdit::DeleteColumn => "column-minus",
                TableEdit::DeleteTable => "table-minus",
                TableEdit::DuplicateTable => "copy",
                _ => "table",
            },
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
    PaletteCommand { kind: CommandKind::Close, title: "关闭窗口", hint: "Ctrl+Shift+W", keywords: "close window guanbi chuangkou" },
    PaletteCommand { kind: CommandKind::Undo, title: "撤销", hint: "Ctrl+Z", keywords: "undo chexiao" },
    PaletteCommand { kind: CommandKind::Redo, title: "重做", hint: "Ctrl+Shift+Z", keywords: "redo zhongzuo" },
    PaletteCommand { kind: CommandKind::Find, title: "查找…", hint: "Ctrl+F", keywords: "find chazhao search" },
    PaletteCommand { kind: CommandKind::Replace, title: "替换…", hint: "Ctrl+H", keywords: "replace tihuan" },
    PaletteCommand { kind: CommandKind::ViewEdit, title: "视图：编辑", hint: "Ctrl+1", keywords: "view edit shitu bianji wysiwyg" },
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
    PaletteCommand { kind: CommandKind::ToggleTypewriter, title: "打字机模式", hint: "", keywords: "typewriter daziji toggle" },
    PaletteCommand { kind: CommandKind::ToggleFocusMode, title: "专注模式", hint: "", keywords: "focus zhuanzhu toggle" },
    PaletteCommand { kind: CommandKind::OpenSettings, title: "打开设置…", hint: "Ctrl+,", keywords: "settings shezhi" },
    PaletteCommand { kind: CommandKind::Screenshot, title: "窗口截图", hint: "", keywords: "screenshot jietu capture png" },
    PaletteCommand { kind: CommandKind::Linkify, title: "把选区转成链接", hint: "Ctrl+Shift+L", keywords: "link lianjie href url" },
    PaletteCommand { kind: CommandKind::InsertImage, title: "插入图片…", hint: "Ctrl+Shift+I", keywords: "image picture tupian charu" },
    PaletteCommand { kind: CommandKind::DocDiagnostics, title: "文档诊断", hint: "", keywords: "diagnostic zhenduan perf xingneng dadocument" },
    PaletteCommand { kind: CommandKind::CheckUpdates, title: "检查更新", hint: "", keywords: "update gengxin check version banben" },
    PaletteCommand { kind: CommandKind::InsertTable, title: "插入表格", hint: KEY_INSERT_TABLE, keywords: "table biaoge charu insert" },
    PaletteCommand { kind: CommandKind::Table(TableEdit::InsertRowBefore), title: "表格：在上方插入行", hint: KEY_ROW_ABOVE, keywords: "table biaoge row hang insert charu shang" },
    PaletteCommand { kind: CommandKind::Table(TableEdit::InsertRowAfter), title: "表格：在下方插入行", hint: KEY_ROW_BELOW, keywords: "table biaoge row hang insert charu xia" },
    PaletteCommand { kind: CommandKind::Table(TableEdit::MoveRowUp), title: "表格：上移行", hint: KEY_ROW_UP, keywords: "table biaoge row hang move shangyi" },
    PaletteCommand { kind: CommandKind::Table(TableEdit::MoveRowDown), title: "表格：下移行", hint: KEY_ROW_DOWN, keywords: "table biaoge row hang move xiayi" },
    PaletteCommand { kind: CommandKind::Table(TableEdit::DeleteRow), title: "表格：删除行", hint: KEY_ROW_DELETE, keywords: "table biaoge row hang delete shanchu" },
    PaletteCommand { kind: CommandKind::Table(TableEdit::InsertColumnBefore), title: "表格：在左侧插入列", hint: KEY_COL_LEFT, keywords: "table biaoge column lie insert charu zuo" },
    PaletteCommand { kind: CommandKind::Table(TableEdit::InsertColumnAfter), title: "表格：在右侧插入列", hint: KEY_COL_RIGHT, keywords: "table biaoge column lie insert charu you" },
    PaletteCommand { kind: CommandKind::Table(TableEdit::MoveColumnLeft), title: "表格：左移列", hint: KEY_COL_MOVE_LEFT, keywords: "table biaoge column lie move zuoyi" },
    PaletteCommand { kind: CommandKind::Table(TableEdit::MoveColumnRight), title: "表格：右移列", hint: KEY_COL_MOVE_RIGHT, keywords: "table biaoge column lie move youyi" },
    PaletteCommand { kind: CommandKind::Table(TableEdit::DeleteColumn), title: "表格：删除列", hint: KEY_COL_DELETE, keywords: "table biaoge column lie delete shanchu" },
    PaletteCommand { kind: CommandKind::Table(TableEdit::Align(Align::Left)), title: "表格：左对齐", hint: KEY_ALIGN_LEFT, keywords: "table biaoge align duiqi left zuo" },
    PaletteCommand { kind: CommandKind::Table(TableEdit::Align(Align::Center)), title: "表格：居中对齐", hint: KEY_ALIGN_CENTER, keywords: "table biaoge align duiqi center juzhong" },
    PaletteCommand { kind: CommandKind::Table(TableEdit::Align(Align::Right)), title: "表格：右对齐", hint: KEY_ALIGN_RIGHT, keywords: "table biaoge align duiqi right you" },
    PaletteCommand { kind: CommandKind::Table(TableEdit::DuplicateTable), title: "表格：复制一份表格", hint: "", keywords: "table biaoge duplicate fuzhi copy" },
    PaletteCommand { kind: CommandKind::Table(TableEdit::DeleteTable), title: "表格：删除表格", hint: "", keywords: "table biaoge delete shanchu" },
];

pub struct CommandPalette {
    pub open: bool,
    pub mode: PaletteMode,
    /// 进场动画序号：每次 open/open_files +1 → 动画 id 变一次 →
    /// 进场从头重放；开着的时候 id 不变，动画停在终点。
    pub enter_seq: u32,
    pub query: Entity<TextField>,
    /// 打开时光标是否在表格里：表格命令只在这时列出。
    pub in_table: bool,
    /// 过滤后列表里的选中下标（不是 COMMANDS 的下标）
    pub selected: usize,
    /// 列表滚动句柄。
    ///
    /// **没有它就没法「跟随选中项」** —— 用户按上下键移动选中项时，
    /// 选中项跑到可视区外就看不见了，只看到高亮消失。有了句柄，
    /// 移动后把选中行滚进视野（见 `scroll_selected_into_view`）。
    pub scroll: gpui::ScrollHandle,
}
