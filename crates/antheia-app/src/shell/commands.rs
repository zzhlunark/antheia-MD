//! 唯一的命令表：快捷键、命令面板、右键菜单、标题栏按钮都从这里取，保证同一操作行为一致。

use antheia_engine::Mark;
use cpui::Ui;

use super::view_mode::ViewMode;
use super::{Side, Workbench};

/// 一条命令。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Cmd {
    New,
    Open,
    Save,
    SaveAs,
    CloseTab,
    NextTab,
    PrevTab,
    Find,
    Replace,
    Palette,
    ToggleSidebar,
    Outline,
    Files,
    ToggleTheme,
    ExportHtml,
    ExportPdf,
    Bold,
    Italic,
    Code,
    Strike,
    Highlight,
    Heading1,
    Heading2,
    Heading3,
    Paragraph,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    PastePlain,
    ViewEdit,
    ViewSource,
    ViewSplit,
    ViewRead,
    Settings,
    InsertTable,
    InsertImage,
    InsertLink,
    InsertCodeBlock,
    InsertMath,
    Quote,
    BulletList,
    NumberedList,
    TaskList,
    RowAbove,
    RowBelow,
    ColumnLeft,
    ColumnRight,
    DeleteRow,
    DeleteColumn,
    OpenRecent,
    HorizontalRule,
    Image25,
    Image50,
    Image75,
    Image100,
    ImageOriginal,
    Stats,
    History,
    NewWindow,
    CheckUpdate,
    CropImage,
    Indent,
    Outdent,
}

use Cmd::*;

impl Cmd {
    /// 命令面板里列出的全部命令。
    pub const ALL: &'static [Cmd] = &[
        New, Open, Save, SaveAs, CloseTab, NextTab, PrevTab, Find, Replace, ToggleSidebar, Outline, Files, ToggleTheme,
        ExportHtml, ExportPdf, Bold, Italic, Code, Strike, Highlight, Heading1, Heading2, Heading3, Paragraph, Undo, Redo,
        Cut, Copy, Paste, PastePlain, SelectAll, ZoomIn, ZoomOut, ZoomReset, ViewEdit, ViewSource, ViewSplit, ViewRead,
        Settings, InsertTable, InsertImage, InsertLink, InsertCodeBlock, InsertMath, Quote,
        BulletList, NumberedList, TaskList, RowAbove, RowBelow, ColumnLeft, ColumnRight, DeleteRow, DeleteColumn, OpenRecent,
        HorizontalRule, Image25, Image50, Image75, Image100, ImageOriginal, CropImage, Indent, Outdent, Stats, History, NewWindow, CheckUpdate,
    ];

    /// 名称与快捷键。
    pub fn info(self) -> (&'static str, &'static str) {
        match self {
            New => ("新建", "Ctrl+N"),
            Open => ("打开…", "Ctrl+O"),
            Save => ("保存", "Ctrl+S"),
            SaveAs => ("另存为…", "Ctrl+Shift+S"),
            CloseTab => ("关闭标签", "Ctrl+W"),
            NextTab => ("下一个标签", "Ctrl+Tab"),
            PrevTab => ("上一个标签", "Ctrl+Shift+Tab"),
            Find => ("查找", "Ctrl+F"),
            Replace => ("替换", "Ctrl+H"),
            Palette => ("命令面板", "Ctrl+Shift+P"),
            ToggleSidebar => ("显示 / 隐藏侧栏", "Ctrl+\\"),
            Outline => ("侧栏：大纲", "Ctrl+Shift+1"),
            Files => ("侧栏：文件", "Ctrl+Shift+2"),
            ToggleTheme => ("切换浅色 / 深色", "Ctrl+Shift+T"),
            ExportHtml => ("导出 HTML…", "Ctrl+Shift+E"),
            ExportPdf => ("导出 PDF…", ""),
            Bold => ("粗体", "Ctrl+B"),
            Italic => ("斜体", "Ctrl+I"),
            Code => ("行内代码", "Ctrl+`"),
            Strike => ("删除线", "Ctrl+Shift+K"),
            Highlight => ("高亮", "Ctrl+Shift+H"),
            Heading1 => ("一级标题", "Ctrl+1"),
            Heading2 => ("二级标题", "Ctrl+2"),
            Heading3 => ("三级标题", "Ctrl+3"),
            Paragraph => ("正文", "Ctrl+0"),
            Undo => ("撤销", "Ctrl+Z"),
            Redo => ("重做", "Ctrl+Y"),
            Cut => ("剪切", "Ctrl+X"),
            Copy => ("复制", "Ctrl+C"),
            Paste => ("粘贴", "Ctrl+V"),
            SelectAll => ("全选", "Ctrl+A"),
            ZoomIn => ("放大字号", "Ctrl+="),
            ZoomOut => ("缩小字号", "Ctrl+-"),
            ZoomReset => ("恢复字号", ""),
            PastePlain => ("粘贴为纯文本", "Ctrl+Shift+V"),
            ViewEdit => ("视图：编辑", ""),
            ViewSource => ("视图：源码", "Ctrl+/"),
            ViewSplit => ("视图：分栏", "Ctrl+Shift+/"),
            ViewRead => ("视图：阅读", "Ctrl+Shift+R"),
            Settings => ("设置…", "Ctrl+,"),
            InsertTable => ("插入表格", "Ctrl+T"),
            InsertImage => ("插入图片…", "Ctrl+Shift+I"),
            InsertLink => ("插入链接", "Ctrl+K"),
            InsertCodeBlock => ("插入代码块", "Ctrl+Shift+C"),
            InsertMath => ("插入公式块", "Ctrl+Shift+M"),
            Quote => ("引用", "Ctrl+Shift+Q"),
            BulletList => ("无序列表", "Ctrl+Shift+]"),
            NumberedList => ("有序列表", "Ctrl+Shift+["),
            TaskList => ("任务列表", "Ctrl+Shift+X"),
            RowAbove => ("表格：上方插入行", ""),
            RowBelow => ("表格：下方插入行", "Ctrl+Enter"),
            ColumnLeft => ("表格：左侧插入列", ""),
            ColumnRight => ("表格：右侧插入列", ""),
            DeleteRow => ("表格：删除行", ""),
            DeleteColumn => ("表格：删除列", ""),
            OpenRecent => ("查找文件…", "Ctrl+P"),
            HorizontalRule => ("分隔线", "Ctrl+Shift+-"),
            Image25 => ("图片宽度 25%", ""),
            Image50 => ("图片宽度 50%", ""),
            Image75 => ("图片宽度 75%", ""),
            Image100 => ("图片宽度 100%", ""),
            ImageOriginal => ("图片原始大小", ""),
            Stats => ("字数统计", "Ctrl+Shift+W"),
            History => ("历史版本…", ""),
            NewWindow => ("新建窗口", "Ctrl+Shift+N"),
            CheckUpdate => ("检查更新", ""),
            CropImage => ("裁剪图片（拖选保留区域，Enter 应用）", ""),
            Indent => ("增加缩进", "Ctrl+]"),
            Outdent => ("减少缩进", "Ctrl+["),
        }
    }

    /// 图标（assets/icons 下的文件名）。
    pub fn icon(self) -> &'static str {
        match self {
            New | NewWindow => "file-plus",
            Open => "folder-open",
            OpenRecent => "search",
            Save | SaveAs => "save",
            CloseTab => "x",
            NextTab => "chevron-right",
            PrevTab => "arrow-left",
            Find | Replace => "search",
            Palette => "keyboard",
            ToggleSidebar | Outline => "panel-left",
            Files => "folder",
            ToggleTheme => "moon",
            ExportHtml => "file-code",
            ExportPdf => "file-text",
            Bold => "bold",
            Italic => "italic",
            Code => "code",
            Strike => "strikethrough",
            Highlight => "highlighter",
            Heading1 => "heading-1",
            Heading2 => "heading-2",
            Heading3 => "heading-3",
            Paragraph => "pen-line",
            Undo => "undo-2",
            Redo => "redo-2",
            Cut => "scissors",
            Copy => "copy",
            Paste | PastePlain => "clipboard",
            SelectAll => "square-check",
            ZoomIn => "plus",
            ZoomOut => "minus",
            ZoomReset => "maximize",
            ViewEdit => "pencil",
            ViewSource => "code-xml",
            ViewSplit => "columns-2",
            ViewRead => "book-open",
            Settings => "settings",
            InsertTable => "table",
            InsertImage | Image25 | Image50 | Image75 | Image100 | ImageOriginal => "image",
            InsertLink => "link",
            InsertCodeBlock => "braces",
            InsertMath => "superscript",
            Quote => "quote",
            BulletList => "list",
            NumberedList => "list-ordered",
            TaskList => "square-check",
            RowAbove => "arrow-up-to-line",
            RowBelow => "arrow-down-to-line",
            ColumnLeft => "arrow-left-to-line",
            ColumnRight => "arrow-right-to-line",
            DeleteRow => "row-minus",
            DeleteColumn => "column-minus",
            HorizontalRule => "divider",
            Stats => "info",
            History => "history",
            CheckUpdate => "history",
            CropImage => "crop",
            Indent => "arrow-right-to-line",
            Outdent => "arrow-left-to-line",
        }
    }

    /// 「名称 · 快捷键」，用作提示。
    pub fn label_with_key(self) -> String {
        match (self.info().0, super::keymap::label(self)) {
            (n, k) if k.is_empty() => n.to_string(),
            (n, k) => format!("{n} · {k}"),
        }
    }

    /// 是否作用于正文（焦点在查找框、命令面板等输入框里时不截获它的快捷键）。
    pub fn needs_editor(self) -> bool {
        matches!(
            self,
            Paste | PastePlain | InsertTable | InsertLink | InsertCodeBlock | InsertMath | Quote | BulletList | NumberedList
                | TaskList | RowBelow | Heading1 | Heading2 | Heading3 | Paragraph | HorizontalRule | Indent | Outdent
                | Bold | Italic | Code | Strike | Highlight | Undo | Redo | Cut | Copy | SelectAll
        )
    }

    /// 执行。
    pub fn run(self, w: &mut Workbench, ui: &mut Ui<'_>) {
        w.menu = None;
        if matches!(self, Image25 | Image50 | Image75 | Image100 | ImageOriginal) {
            let pct = match self {
                Image25 => Some(25),
                Image50 => Some(50),
                Image75 => Some(75),
                Image100 => Some(100),
                _ => None,
            };
            if !w.editor_mut().image_width(pct) {
                w.toast("光标所在行没有图片");
            }
            return;
        }
        let e = w.editor_mut();
        match self {
            Bold => return e.format(Mark::Strong),
            Italic => return e.format(Mark::Emphasis),
            Code => return e.format(Mark::Code),
            Strike => return e.format(Mark::Strike),
            Highlight => return e.format(Mark::Highlight),
            Heading1 => return e.set_heading(1),
            Heading2 => return e.set_heading(2),
            Heading3 => return e.set_heading(3),
            Paragraph => return e.set_heading(0),
            Undo => return e.undo(),
            Redo => return e.redo(),
            Cut => return e.cut(),
            Copy => return e.copy(),
            InsertCodeBlock => return e.insert_block("```\n", "\n```"),
            InsertMath => return e.insert_block("$$\n", "\n$$"),
            Quote => return e.toggle_line_prefix("> "),
            BulletList => return e.toggle_line_prefix("- "),
            NumberedList => return e.toggle_line_prefix("1. "),
            TaskList => return e.toggle_line_prefix("- [ ] "),
            InsertTable => return e.insert_table(3, 3),
            HorizontalRule => return e.insert_rule(),
            Indent => return e.indent(false),
            Outdent => return e.indent(true),
            RowAbove => return e.table(antheia_engine::TableChange::RowAbove),
            RowBelow => return e.table(antheia_engine::TableChange::RowBelow),
            ColumnLeft => return e.table(antheia_engine::TableChange::ColumnLeft),
            ColumnRight => return e.table(antheia_engine::TableChange::ColumnRight),
            DeleteRow => return e.table(antheia_engine::TableChange::DeleteRow),
            DeleteColumn => return e.table(antheia_engine::TableChange::DeleteColumn),
            SelectAll => return e.select_all(),
            _ => {}
        }
        match self {
            New if w.welcome_visible() => {
                // 欢迎页上点「新建」：直接用这张白纸，不再多开一个未命名。
                w.welcome_dismissed = true;
                w.focus_editor();
            }
            New => w.new_tab(),
            Open => w.choose_files(ui),
            Save => w.save(ui),
            SaveAs => w.save_as(ui),
            CloseTab => w.close_tab(w.active),
            NextTab | PrevTab => {
                let n = w.tabs.len();
                w.active = if self == NextTab { (w.active + 1) % n } else { (w.active + n - 1) % n };
                w.focus_editor();
            }
            Find => w.open_find(false),
            Replace => w.open_find(true),
            Palette => w.open_palette(false),
            ToggleSidebar => {
                w.sidebar = if w.sidebar.is_some() { None } else { Some(Side::Outline) };
                w.save_settings();
            }
            Outline => w.sidebar = Some(Side::Outline),
            Files => w.sidebar = Some(Side::Files),
            ToggleTheme => {
                w.settings.dark_theme = !w.settings.dark_theme;
                w.theme = crate::theme_bridge::load_theme(w.settings.dark_theme);
                w.configure_all();
            }
            Paste => w.paste(false, ui),
            PastePlain => w.paste(true, ui),
            ViewEdit => w.set_mode(ViewMode::Edit),
            ViewSource => w.set_mode(ViewMode::Source),
            ViewSplit => w.set_mode(ViewMode::Split),
            ViewRead => w.set_mode(ViewMode::Read),
            Settings => w.open_settings(),
            InsertImage => w.choose_image(ui),
            InsertLink => w.open_link_dialog(),
            OpenRecent => w.open_palette(true),
            Stats => w.show_stats(),
            History => w.open_history_current(),
            NewWindow => crate::platform::spawn_new_window(),
            CheckUpdate => w.check_update(),
            CropImage => match w.editor_mut().start_crop() {
                Err(e) => w.toast(e),
                Ok(()) => w.toast("拖出要保留的区域，Enter 应用，Esc 取消"),
            },
            ExportHtml => w.export(false, ui),
            ExportPdf => w.export(true, ui),
            ZoomIn | ZoomOut | ZoomReset => {
                let size = w.editor().base;
                w.settings.font_size = match self {
                    ZoomIn => size + 1.0,
                    ZoomOut => size - 1.0,
                    _ => 16.0,
                }
                .clamp(11.0, 28.0);
                w.configure_all();
            }
            _ => {}
        }
    }
}
