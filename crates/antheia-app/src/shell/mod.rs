//! 工作台：围绕 `antheia_view::DocEditor` 的窗口（标题栏、工具栏、标签页、侧栏大纲与文件、
//! 查找替换、命令面板、右键菜单、状态栏、导出）。
//!
//! 每个操作至少两条入口：键盘快捷键 + 命令面板（`commands.rs` 是唯一的命令表），编辑类操作另有
//! 右键菜单与工具栏。界面每帧整体描述一次（cpui 即时模式），状态都在这里。

mod chrome;
mod code_copy;
mod fold;
mod commands;
mod confirm;
mod link_dialog;
mod controls;
mod file_ops;
mod find;
mod history_view;
pub(crate) mod keymap;
pub(crate) mod look;
mod menu;
mod overlay;
mod paste;
mod recovery;
mod selbar;
mod settings;
mod settings_about;
mod settings_keys;
pub mod shot;
mod side_files;
mod sidebar;
mod table_grid;
mod tip;
mod tabs;
mod toolbar;
mod view_mode;
mod welcome;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use antheia_view::{DocEditor, Fonts};
use cpui::{Frame, Rect, Ui};

use crate::session::{self, Settings};

pub(crate) use commands::Cmd;

/// 提示条停留多久（之后淡出下沉）。
pub(crate) const TOAST_LIFE: Duration = Duration::from_millis(2400);

/// 自绘区域的标记：正文与分栏预览。
pub(crate) const TAG_EDITOR: u32 = 1;
pub(crate) const TAG_PREVIEW: u32 = 2;

/// 一个标签页。
pub(crate) struct Tab {
    pub editor: DocEditor,
    pub encoding: antheia_io::Encoding,
    pub eol: antheia_io::Eol,
    /// 分栏模式右侧的只读预览。
    pub preview: Option<DocEditor>,
    /// 上次读入或保存时的全文（外部修改时三路合并的基准）。
    pub base: String,
    /// 盯住文件的外部修改。
    pub watcher: Option<antheia_io::FileWatcher>,
    /// 崩溃恢复草稿的唯一标识。
    pub slot: Option<String>,
    /// 稳定编号（拖动排序、界面键）。
    pub id: u64,
    /// 上一帧看到的代次（变了才刷新查找、预览、自动保存）。
    pub seen_gen: u64,
    /// 自动保存的时刻。
    pub autosave_at: Option<Instant>,
}

/// 侧栏内容。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Outline,
    Files,
}

/// 工作台：一个窗口。
pub struct Workbench {
    pub(crate) tabs: Vec<Tab>,
    pub(crate) active: usize,
    next_id: u64,
    pub(crate) theme: antheia_theme::Theme,
    pub(crate) settings: Settings,
    pub(crate) fonts: Fonts,
    /// 字体要在下一帧换掉。
    fonts_dirty: bool,
    /// 主题换了，下一帧交给 cpui。
    theme_dirty: bool,
    pub(crate) sidebar: Option<Side>,
    side_last: Side,
    /// 大纲上次高亮的标题（变了才滚动大纲）。
    outline_seen: Option<usize>,
    pub(crate) side_files: side_files::SideFiles,
    pub(crate) find: Option<find::Find>,
    pub(crate) palette: Option<overlay::Palette>,
    /// 命令面板里按 Enter 选中的项，下一帧执行（执行要用到 `Ui`）。
    pub(crate) pending_entry: Option<Result<Cmd, PathBuf>>,
    pub(crate) menu: Option<menu::Menu>,
    pub(crate) toast: Option<(String, Instant)>,
    /// 视图模式。
    pub(crate) mode: view_mode::ViewMode,
    /// 设置面板是否打开。
    pub(crate) show_settings: bool,
    /// 设置面板当前分类。
    pub(crate) settings_tab: usize,
    /// 表格选择器。
    pub(crate) table_picker: Option<table_grid::TablePicker>,
    /// 分栏两侧最近一次同步的滚动比例（防止互相带动时来回抖）。
    pub(crate) sync_ratio: f32,
    /// 欢迎页已被「新建」关掉。
    pub(crate) welcome_dismissed: bool,
    /// 等待确认的操作。
    pub(crate) confirm: Option<confirm::Confirm>,
    pub(crate) link_dialog: Option<link_dialog::LinkDialog>,
    /// 侧栏里正在改名的文件。
    pub(crate) renaming: Option<file_ops::Renaming>,
    /// 历史版本面板。
    pub(crate) history: Option<history_view::HistoryView>,
    /// 等系统文件对话框返回的用途。
    pub(crate) dialogs: Vec<tabs::Pending>,
    /// 后台任务做完时叫醒界面。
    pub(crate) waker: Option<cpui::Waker>,
    /// 后台任务的结果，下一帧在界面线程里处理。
    pub(crate) inbox: std::sync::Arc<std::sync::Mutex<Vec<Job>>>,
    /// 下次检查外部修改、写草稿的时刻。
    next_tick: Instant,
    /// 启动后要做的事（恢复草稿、检查更新）只做一次。
    started: bool,
    /// 关窗确认之后真的关。
    pub(crate) closing: bool,
    /// 设置里正在录的快捷键。
    pub(crate) recording: Option<settings_keys::Recording>,
}

/// 后台任务的结果。
pub(crate) enum Job {
    Toast(String),
    UpdateFound(String, bool),
}

pub(crate) use crate::theme_bridge::fonts;

impl Workbench {
    pub fn new(paths: Vec<PathBuf>) -> Self {
        let settings = session::load();
        keymap::install(&settings.keys);
        let theme = crate::theme_bridge::load_theme(settings.dark_theme);
        let mut wb = Workbench {
            tabs: Vec::new(),
            active: 0,
            next_id: 1,
            theme,
            fonts: fonts(&settings),
            fonts_dirty: false,
            theme_dirty: true,
            sidebar: settings.sidebar.then_some(Side::Outline),
            side_last: Side::Outline,
            outline_seen: None,
            side_files: Default::default(),
            find: None,
            palette: None,
            pending_entry: None,
            menu: None,
            toast: None,
            mode: view_mode::ViewMode::from_key(&settings.view_mode),
            show_settings: false,
            settings_tab: 0,
            table_picker: None,
            sync_ratio: 0.0,
            welcome_dismissed: false,
            confirm: None,
            link_dialog: None,
            renaming: None,
            history: None,
            dialogs: Vec::new(),
            waker: None,
            inbox: Default::default(),
            next_tick: Instant::now() + recovery::TICK,
            started: false,
            closing: false,
            recording: None,
            settings,
        };
        if wb.settings.sidebar_tab == "files" && wb.sidebar.is_some() {
            wb.sidebar = Some(Side::Files);
        }
        for p in paths {
            wb.open_path(p);
        }
        if wb.tabs.is_empty() {
            wb.new_tab();
        }
        wb
    }

    /// 当前标签的编辑器。
    pub(crate) fn editor(&self) -> &DocEditor {
        &self.tabs[self.active].editor
    }

    /// 当前标签的编辑器（可改）。
    pub(crate) fn editor_mut(&mut self) -> &mut DocEditor {
        &mut self.tabs[self.active].editor
    }

    /// 把焦点还给正文。
    pub(crate) fn focus_editor(&mut self) {
        self.editor_mut().focus();
    }

    /// 底部短暂提示（2.4 秒）。
    pub(crate) fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    pub(crate) fn save_settings(&mut self) {
        self.settings.sidebar = self.sidebar.is_some();
        session::save(&self.settings);
    }

    pub(crate) fn alloc_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// 后台线程用的投递口：结果放进收件箱，再叫醒界面。
    pub(crate) fn post(&self) -> impl Fn(Job) + Send + 'static {
        let (inbox, waker) = (self.inbox.clone(), self.waker.clone());
        move |job| {
            inbox.lock().unwrap().push(job);
            if let Some(w) = &waker {
                w.wake();
            }
        }
    }

    /// 每帧开头：接上叫醒器、处理后台结果、到点的定时工作。
    fn housekeeping(&mut self, ui: &mut Ui<'_>) {
        if self.waker.is_none() {
            let w = ui.waker();
            for t in &mut self.tabs {
                t.editor.waker = Some(w.clone());
                if let Some(p) = &mut t.preview {
                    p.waker = Some(w.clone());
                }
            }
            self.waker = Some(w);
        }
        if !self.started {
            self.started = true;
            if self.settings.window.as_ref().is_some_and(|g| g.maximized) && !ui.window_maximized() {
                ui.set_window_maximized(true);
            }
            self.offer_recovery();
            if self.settings.check_updates {
                let post = self.post();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(30));
                    if let Ok(Some(v)) = crate::update::check() {
                        post(Job::UpdateFound(v, false));
                    }
                });
            }
        }
        if self.theme_dirty {
            self.theme_dirty = false;
            ui.set_theme(look::ui_theme(&self.theme, self.settings.font_size));
        }
        if std::mem::take(&mut self.fonts_dirty) {
            ui.set_fonts(self.fonts.font_set());
            for t in &mut self.tabs {
                t.editor.fonts_changed();
                if let Some(p) = &mut t.preview {
                    p.fonts_changed();
                }
            }
        }
        let jobs = std::mem::take(&mut *self.inbox.lock().unwrap());
        for job in jobs {
            match job {
                Job::Toast(m) => self.toast(m),
                Job::UpdateFound(v, open) => {
                    if open {
                        self.toast(format!("有新版本 {v}，正在打开下载页"));
                        crate::platform::open_url(crate::update::RELEASES_PAGE);
                    } else {
                        self.toast(format!("有新版本 {v}，可在命令面板「检查更新」打开下载页"));
                    }
                }
            }
        }
        let now = Instant::now();
        if now >= self.next_tick {
            self.next_tick = now + recovery::TICK;
            self.write_drafts();
            self.check_external();
        }
        ui.request_repaint_after(self.next_tick.saturating_duration_since(now));
        self.after_edits(ui);
        if let Some((_, at)) = &self.toast {
            let left = TOAST_LIFE.saturating_sub(at.elapsed());
            if !left.is_zero() {
                ui.request_repaint_after(left);
            }
        }
        self.dialog_results(ui);
    }

    /// 正文改了之后的连带工作：查找结果、分栏预览、自动保存。
    fn after_edits(&mut self, ui: &mut Ui<'_>) {
        let now = Instant::now();
        for i in 0..self.tabs.len() {
            let gen_ = self.tabs[i].editor.engine.buffer().generation();
            if gen_ != self.tabs[i].seen_gen {
                self.tabs[i].seen_gen = gen_;
                if !self.tabs[i].editor.dirty() {
                    recovery::clear_clean_recovery(&mut self.tabs[i]);
                }
                if i == self.active {
                    self.refresh_find();
                }
                self.sync_preview(i);
                self.schedule_autosave(i);
            }
            if let Some(at) = self.tabs[i].autosave_at {
                if now >= at {
                    self.tabs[i].autosave_at = None;
                    let e = &self.tabs[i].editor;
                    if e.dirty()
                        && let Some(path) = e.path.clone()
                    {
                        self.write_tab(i, &path);
                    }
                } else {
                    ui.request_repaint_after(at - now);
                }
            }
        }
    }

    /// 外壳的快捷键：浮层优先，其次是命令表。
    fn shortcuts(&mut self, ui: &mut Ui<'_>, keys: Vec<cpui::Shortcut>) {
        use cpui::{Key, KeyCode};
        for s in keys {
            let named = |k: Key| s.key == KeyCode::Named(k) && !(s.mods.ctrl || s.mods.alt);
            if self.show_settings && self.record_key(s) {
                continue;
            }
            if self.confirm.is_some() {
                if named(Key::Enter) {
                    self.finish_confirm(true);
                } else if named(Key::Escape) {
                    self.finish_confirm(false);
                }
                continue;
            }
            if self.link_dialog.is_some() {
                if named(Key::Enter) {
                    self.finish_link(true);
                } else if named(Key::Escape) {
                    self.finish_link(false);
                }
                continue;
            }
            if self.history.is_some() {
                self.history_key(s);
                continue;
            }
            if self.renaming.is_some() {
                if named(Key::Enter) {
                    self.commit_rename();
                } else if named(Key::Escape) {
                    self.renaming = None;
                    self.focus_editor();
                }
                continue;
            }
            if named(Key::Escape) && (self.menu.is_some() || self.show_settings || self.table_picker.is_some()) {
                self.menu = None;
                self.table_picker = None;
                self.show_settings = false;
                self.focus_editor();
                continue;
            }
            if self.menu.is_some() {
                self.menu = None;
            }
            if self.show_settings {
                continue;
            }
            if self.palette.is_some() && self.palette_key(s) {
                continue;
            }
            if self.find.is_some() && self.find_key(s) {
                continue;
            }
            if let Some(cmd) = keymap::lookup(s) {
                if cmd.needs_editor() && !self.editor().is_focused() {
                    continue;
                }
                cmd.run(self, ui);
            }
        }
    }
}

impl cpui::App for Workbench {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        controls::next_frame();
        self.housekeeping(ui);
        ui.set_title(self.window_title());
        let t = self.theme.clone();
        let mut keys = Vec::new();
        let modal = self.confirm.is_some() || self.link_dialog.is_some() || self.show_settings || self.history.is_some();
        self.editor_mut().modal = modal;
        let covered = self.welcome_visible();
        self.editor_mut().covered = covered;
        // 1px 窗口描边画在根容器上，内容内缩 1px，不压在描边上（不挡自绘区的整块搬移）。
        let edge = chrome::window_edge(ui, &t);
        let root = ui.column().fill().bg(look::rgb(t.bg));
        let root = match edge {
            Some((color, corner)) => root.p(1).border(1, color).rounded(corner),
            None => root,
        };
        root.children(|ui| {
            self.titlebar(ui);
            self.toolbar(ui);
            // 标签栏、侧栏时有时无：按键标识，免得后面的控件顺位错位、拿到别人上一帧的位置
            // （收起侧栏后正文曾按侧栏的宽度排版）。
            if self.tabs.len() > 1 {
                ui.key("tab-strip", |ui| self.tab_strip(ui));
            }
            ui.key("body", |ui| ui.row().fill().items_stretch().children(|ui| {
                ui.key("sidebar", |ui| self.sidebar_panel(ui));
                ui.key("doc", |ui| ui.stack().fill().children(|ui| {
                    keys = self.doc_area(ui);
                    if self.welcome_visible() {
                        self.welcome(ui);
                    }
                    if self.find.is_some() {
                        self.find_panel(ui);
                    }
                }));
            }));
            self.status_bar(ui);
        });
        self.drop_files(ui);
        self.shortcuts(ui, keys);
        self.take_editor_requests(ui);
        self.selection_bar(ui);
        self.link_tip(ui);
        self.palette_panel(ui);
        self.menu_panel(ui);
        self.table_picker_panel(ui);
        self.settings_panel(ui);
        self.history_panel(ui);
        self.link_dialog_panel(ui);
        self.confirm_panel(ui);
        self.toast_panel(ui);
        let popup = self.menu.is_some() || self.palette.is_some() || self.table_picker.is_some() || self.confirm.is_some() || self.link_dialog.is_some();
        self.code_copy(ui, popup || modal || self.show_settings || self.history.is_some());
        tip::panel(ui, &self.theme, popup);
        if self.closing {
            self.remember_window(ui);
            ui.close_window();
        }
    }

    fn paint(&mut self, tag: u32, frame: &mut Frame<'_>, rect: Rect) {
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        match tag {
            TAG_EDITOR => tab.editor.paint(frame, rect),
            TAG_PREVIEW => {
                if let Some(p) = &mut tab.preview {
                    p.paint(frame, rect);
                }
            }
            _ => {}
        }
    }

    fn close_requested(&mut self, _window: cpui::Window) -> bool {
        self.request_close_window()
    }
}

/// 打开主窗口；`paths` 为空时开一张白纸。
pub fn run() -> Result<(), cpui::Error> {
    let paths: Vec<PathBuf> = std::env::args().skip(1).filter(|a| !a.starts_with("--")).map(PathBuf::from).collect();
    let wb = Workbench::new(paths);
    let options = crate::window_options(wb.settings.window.clone(), &wb.fonts, &wb.theme, wb.settings.font_size);
    cpui::run(options, wb)
}
