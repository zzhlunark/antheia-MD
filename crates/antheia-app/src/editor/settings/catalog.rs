//! 设置项的具体条目（数据）。类型与派生逻辑见 `registry.rs`。
//!
//! 写入一律走 `Editor` 上已有的方法或字段 + `session::save`，与命令面板、
//! 快捷键、标题栏同一条路径。

use antheia_theme::Appearance;

use super::registry::{Category, Control, Cx, Setting};
use crate::command_palette::CommandKind;
use crate::editor::{Editor, ToastKind, ViewMode};

fn persist(e: &mut Editor, cx: Cx) {
    crate::session::save(&e.settings);
    cx.notify();
}

const VIEW_MODES: [ViewMode; 4] = [
    ViewMode::Edit,
    ViewMode::Source,
    ViewMode::Split,
    ViewMode::Read,
];
const AUTOSAVE_MS: [u64; 3] = [1200, 3000, 5000];
const IMAGE_KEYS: [&str; 3] = ["same", "assets", "per-doc"];
const PDF_HEADERS: [&str; 2] = ["", "{title}"];
/// 空串 = 多页时画「3 / 12」页码（`export/pdf.rs` 的默认行为）。
const PDF_FOOTERS: [&str; 3] = ["", "{page} / {pages}", "{title} · {page} / {pages}"];

fn index_of<T: PartialEq>(all: &[T], v: &T) -> Option<usize> {
    all.iter().position(|x| x == v)
}

pub(super) const SETTINGS: &[Setting] = &[
    // ── 通用 ───────────────────────────────────────────
    Setting {
        id: "sidebar",
        category: Category::General,
        group: "界面",
        title: "显示侧栏",
        hint: "大纲、文件与最近",
        keywords: "sidebar cebian outline dagang",
        control: Control::Toggle {
            get: |e| e.sidebar,
            set: |e, v, w, cx| {
                if e.sidebar != v {
                    e.toggle_sidebar(w, cx);
                }
            },
        },
    },
    Setting {
        id: "view_mode",
        category: Category::General,
        group: "界面",
        title: "视图",
        hint: "",
        keywords: "view shitu edit source split read bianji yuanma fenlan yuedu",
        control: Control::Choice {
            options: &["编辑", "源码", "分栏", "阅读"],
            get: |e| index_of(&VIEW_MODES, &e.view_mode),
            set: |e, i, _, cx| e.set_view(VIEW_MODES[i], cx),
        },
    },
    Setting {
        id: "check_updates",
        category: Category::General,
        group: "更新",
        title: "自动检查更新",
        hint: "启动时查一次新版本",
        keywords: "update gengxin banben version",
        control: Control::Toggle {
            get: |e| e.settings.check_updates,
            set: |e, v, _, cx| {
                e.settings.check_updates = v;
                persist(e, cx);
            },
        },
    },
    Setting {
        id: "debug",
        category: Category::General,
        group: "开发者",
        title: "性能角标",
        hint: "同时写入 debug.log",
        keywords: "debug perf developer kaifazhe xingneng",
        control: Control::Toggle {
            get: |e| e.settings.debug,
            set: |e, v, _, cx| {
                e.settings.debug = v;
                e.show_perf = v;
                persist(e, cx);
            },
        },
    },
    // ── 编辑器 ─────────────────────────────────────────
    Setting {
        id: "auto_pair",
        category: Category::Editor,
        group: "输入",
        title: "自动配对括号",
        hint: "括号、引号成对输入",
        keywords: "auto pair bracket quote kuohao peidui yinhao",
        control: Control::Toggle {
            get: |e| e.auto_pair,
            set: |e, v, _, cx| {
                e.auto_pair = v;
                e.settings.auto_pair = v;
                persist(e, cx);
            },
        },
    },
    Setting {
        id: "smart_punct",
        category: Category::Editor,
        group: "输入",
        title: "智能标点",
        hint: "--→—，...→…",
        keywords: "smart punctuation dash ellipsis zhineng biaodian",
        control: Control::Toggle {
            get: |e| e.settings.smart_punct,
            set: |e, v, _, cx| {
                e.settings.smart_punct = v;
                persist(e, cx);
            },
        },
    },
    Setting {
        id: "backspace_rush",
        category: Category::Editor,
        group: "输入",
        title: "长按退格加速",
        hint: "字 → 词 → 行 → 段",
        keywords: "backspace rush delete lianan jiasu shanchu",
        control: Control::Toggle {
            get: |e| e.backspace_rush_on,
            set: |e, v, _, cx| {
                e.backspace_rush_on = v;
                e.settings.backspace_rush = v;
                // 关掉时清掉进度，否则再打开会从上一个档位继续。
                if !v {
                    e.backspace_rush.reset();
                }
                persist(e, cx);
            },
        },
    },
    Setting {
        id: "typewriter",
        category: Category::Editor,
        group: "写作模式",
        title: "打字机模式",
        hint: "当前行保持居中",
        keywords: "typewriter daziji",
        control: Control::Toggle {
            get: |e| e.typewriter,
            set: |e, v, _, cx| {
                if e.typewriter != v {
                    e.toggle_typewriter(cx);
                }
            },
        },
    },
    Setting {
        id: "focus_mode",
        category: Category::Editor,
        group: "写作模式",
        title: "专注模式",
        hint: "淡化其它段落",
        keywords: "focus zhuanzhu",
        control: Control::Toggle {
            get: |e| e.focus_mode,
            set: |e, v, _, cx| {
                if e.focus_mode != v {
                    e.toggle_focus_mode(cx);
                }
            },
        },
    },
    // ── 外观 ───────────────────────────────────────────
    Setting {
        id: "theme",
        category: Category::Appearance,
        group: "主题",
        title: "主题",
        hint: "",
        keywords: "theme dark light zhuti shense qianse",
        control: Control::Choice {
            options: &["浅色", "深色"],
            get: |e| Some(usize::from(e.settings.dark_theme)),
            set: |e, i, _, cx| {
                let dark = i == 1;
                e.set_appearance(
                    if dark {
                        Appearance::Dark
                    } else {
                        Appearance::Light
                    },
                    cx,
                );
                e.settings.dark_theme = dark;
                persist(e, cx);
            },
        },
    },
    Setting {
        id: "font_family",
        category: Category::Appearance,
        group: "文字",
        title: "字体",
        hint: "",
        keywords: "font family ziti",
        control: Control::Font,
    },
    Setting {
        id: "font_size",
        category: Category::Appearance,
        group: "文字",
        title: "字号",
        hint: "",
        keywords: "font size zoom zihao suofang",
        control: Control::Stepper {
            min: 11.0,
            max: 26.0,
            step: 1.0,
            unit: "px",
            get: |e| e.doc.params().body_size,
            set: |e, v, _, cx| {
                let delta = v - e.doc.params().body_size;
                e.zoom(delta, cx);
            },
        },
    },
    Setting {
        id: "line_numbers",
        category: Category::Appearance,
        group: "辅助",
        title: "行号",
        hint: "",
        keywords: "line number gutter hanghao",
        control: Control::Toggle {
            get: |e| e.show_line_numbers,
            set: |e, v, _, cx| {
                e.show_line_numbers = v;
                e.settings.line_numbers = v;
                persist(e, cx);
            },
        },
    },
    Setting {
        id: "indent_guides",
        category: Category::Appearance,
        group: "辅助",
        title: "列表缩进线",
        hint: "嵌套列表画淡竖线",
        keywords: "indent guide list suojin",
        control: Control::Toggle {
            get: |e| e.settings.indent_guides,
            set: |e, v, _, cx| {
                e.settings.indent_guides = v;
                persist(e, cx);
            },
        },
    },
    // ── 文件与保存 ─────────────────────────────────────
    Setting {
        id: "autosave",
        category: Category::Files,
        group: "保存",
        title: "自动保存",
        hint: "停笔后自动写盘",
        keywords: "autosave save zidong baocun",
        control: Control::Toggle {
            get: |e| e.autosave,
            set: |e, v, _, cx| {
                e.autosave = v;
                e.settings.autosave = v;
                crate::session::save(&e.settings);
                e.ensure_autosave_timer(cx);
                if v {
                    e.save(cx);
                }
                cx.notify();
            },
        },
    },
    Setting {
        id: "autosave_ms",
        category: Category::Files,
        group: "保存",
        title: "保存间隔",
        hint: "停笔多久后保存",
        keywords: "autosave interval delay jiange",
        control: Control::Choice {
            options: &["1.2 秒", "3 秒", "5 秒"],
            get: |e| index_of(&AUTOSAVE_MS, &e.settings.autosave_ms),
            set: |e, i, _, cx| {
                e.settings.autosave_ms = AUTOSAVE_MS[i];
                crate::session::save(&e.settings);
                e.ensure_autosave_timer(cx);
                cx.notify();
            },
        },
    },
    Setting {
        id: "show_file_extensions",
        category: Category::Files,
        group: "文件",
        title: "显示扩展名",
        hint: "文件名带 .md",
        keywords: "extension kuozhanming file name",
        control: Control::Toggle {
            get: |e| e.settings.show_file_extensions,
            set: |e, v, _, cx| {
                e.settings.show_file_extensions = v;
                persist(e, cx);
            },
        },
    },
    Setting {
        id: "image_location",
        category: Category::Files,
        group: "文件",
        title: "图片存放位置",
        hint: "粘贴、插入图片时",
        keywords: "image picture assets tupian weizhi paste",
        control: Control::Choice {
            options: &["同目录", "assets/", "每篇一个"],
            get: |e| index_of(&IMAGE_KEYS, &e.settings.image_location.as_str()),
            set: |e, i, _, cx| {
                e.settings.image_location = IMAGE_KEYS[i].to_string();
                persist(e, cx);
            },
        },
    },
    Setting {
        id: "pdf_header",
        category: Category::Files,
        group: "导出 PDF",
        title: "页眉",
        hint: "",
        keywords: "pdf header export yemei daochu",
        control: Control::Choice {
            options: &["无", "标题"],
            get: |e| index_of(&PDF_HEADERS, &e.settings.pdf_header.as_str()),
            set: |e, i, _, cx| {
                e.settings.pdf_header = PDF_HEADERS[i].to_string();
                persist(e, cx);
            },
        },
    },
    Setting {
        id: "pdf_footer",
        category: Category::Files,
        group: "导出 PDF",
        title: "页脚",
        hint: "自动：多页时画页码",
        keywords: "pdf footer page number export yejiao yema daochu",
        control: Control::Choice {
            options: &["自动", "页码", "页码+标题"],
            get: |e| index_of(&PDF_FOOTERS, &e.settings.pdf_footer.as_str()),
            set: |e, i, _, cx| {
                e.settings.pdf_footer = PDF_FOOTERS[i].to_string();
                persist(e, cx);
            },
        },
    },
];

pub(super) const ABOUT: &[Setting] = &[
    Setting {
        id: "version",
        category: Category::About,
        group: "Antheia-MD",
        title: "版本",
        hint: "",
        keywords: "version banben about guanyu",
        control: Control::Info(|_| crate::update::CURRENT_VERSION.to_string()),
    },
    Setting {
        id: "check_updates_now",
        category: Category::About,
        group: "Antheia-MD",
        title: "检查更新",
        hint: "",
        keywords: "update gengxin check",
        control: Control::Action {
            label: "检查",
            run: |e, _, cx| e.check_updates(cx),
        },
    },
    Setting {
        id: "releases",
        category: Category::About,
        group: "Antheia-MD",
        title: "发布页",
        hint: "GitHub Releases",
        keywords: "release github download xiazai",
        control: Control::Action {
            label: "打开",
            run: |e, _, cx| {
                if let Err(err) = crate::opener::open_external(crate::update::RELEASES_PAGE) {
                    e.show_toast(err, ToastKind::Error, cx);
                }
            },
        },
    },
    Setting {
        id: "data_dir",
        category: Category::About,
        group: "Antheia-MD",
        title: "配置文件夹",
        hint: "settings.json 所在",
        keywords: "config data folder settings peizhi wenjianjia",
        control: Control::Action {
            label: "打开",
            run: |e, _, cx| {
                let dir = crate::session::data_dir();
                if let Err(err) = crate::opener::open_external(&dir.to_string_lossy()) {
                    e.show_toast(err, ToastKind::Error, cx);
                }
            },
        },
    },
];

/// 不在命令面板里、但用户需要知道的全局键（`handle_key` / 表格菜单）。
pub(super) const EXTRA_KEYS: &[(&str, &str, &str)] = &[
    ("命令面板", "Ctrl+K", "常用"),
    ("快速打开文件", "Ctrl+P", "常用"),
    ("切换编辑 / 阅读", "Ctrl+E", "视图"),
    ("全屏", "F11", "视图"),
    ("下一个标签", "Ctrl+Tab", "常用"),
    ("查找下一个", "F3", "编辑"),
    ("编辑链接", "Ctrl+Shift+K", "编辑"),
    (
        "表格菜单",
        crate::editor::table_menu::KEY_TABLE_MENU,
        "表格",
    ),
];

pub(super) fn shortcut_group(kind: CommandKind) -> &'static str {
    match kind {
        CommandKind::Table(_) | CommandKind::InsertTable => "表格",
        CommandKind::NewFile
        | CommandKind::NewWindow
        | CommandKind::Open
        | CommandKind::Save
        | CommandKind::SaveAs
        | CommandKind::Close
        | CommandKind::ExportHtml
        | CommandKind::ExportPdf
        | CommandKind::OpenSettings => "常用",
        CommandKind::ViewEdit
        | CommandKind::ViewSource
        | CommandKind::ViewSplit
        | CommandKind::ViewRead
        | CommandKind::ToggleTheme
        | CommandKind::ToggleSidebar
        | CommandKind::ZoomIn
        | CommandKind::ZoomOut
        | CommandKind::ZoomReset => "视图",
        _ => "编辑",
    }
}
