//! `Editor` 的构造：命令行参数入口与初始状态。

use super::*;

impl Editor {
    /// 从命令行参数打开文档；没有参数时用内置示例。
    pub fn from_args(cx: &mut Context<Self>) -> Self {
        let mut e = Self::new(cx);
        if let Some(arg) = std::env::args_os().nth(1) {
            let path = PathBuf::from(&arg);
            match antheia_io::read_text(&path) {
                Ok((text, enc, eol)) => {
                    e.doc = Document::new(&text, e.doc.params());
                    if e.show_perf {
                        eprintln!(
                            "[antheia] 打开 {} ({}) {} 字节, 排版 {}µs, {} 行, {} 块",
                            path.display(),
                            enc.name(),
                            e.doc.len(),
                            e.doc.stats().layout_us,
                            e.doc.stats().lines,
                            e.doc.stats().blocks,
                        );
                    }
                    let st = e.doc.stats();
                    e.perf.layout_us = st.layout_us;
                    e.perf.parse_us = st.parse_us;
                    e.perf.plan_us = st.plan_us;
                    e.perf.reindex_us = st.reindex_us;
                    e.path = Some(path);
                    e.encoding = enc;
                    e.eol = eol;
                    e.external_stamp = e.path.as_ref().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
                    if let Some(p) = e.path.clone() { crate::session::touch_recent(&mut e.settings, &p); crate::session::save(&e.settings); }
                    e.ensure_external_watch(cx);
                    e.schedule_syntax(cx);
                    // 文件换了，大纲与文件列表都要重建
                    e.refresh_sidebar();
                }
                Err(err) => {
                    eprintln!("[antheia] 打开 {} 失败：{err}", path.display());
                }
            }
        } else {
            // 没传文件：自动回到**上次的文档**（最近文件第一条）。
            // ANTHEIA_SAMPLE=1 强制用内置示例 —— 冒烟脚本与测试用它，
            // 免得测试实例打开用户正在写的文档。
            if std::env::var_os("ANTHEIA_SAMPLE").is_none()
                && let Some(last) = e
                    .settings
                    .recent
                    .first()
                    .map(|r| PathBuf::from(&r.path))
                    .filter(|p| p.is_file())
            {
                e.open_path(last, cx);
                return e;
            }
            if e.show_perf {
                eprintln!(
                    "[antheia] 内置示例：排版 {}µs, {} 行, {} 块",
                    e.doc.stats().layout_us,
                    e.doc.stats().lines,
                    e.doc.stats().blocks,
                );
            }
        }
        e
    }

    pub fn new(cx: &mut Context<Self>) -> Self {
        // 崩溃恢复的槽位（BACKLOG A3）：每个编辑器一份。
        // 必须和下面所有 `?` 之前一样在这里取，因为
        // `recovery_available` 等字段就要用它。
        let recovery_slot = crate::session::next_recovery_slot();
        // 先读设置：主题与字号都是持久化项，要用它们初始化文档参数。
        let settings = crate::session::load();
        let theme = crate::theme_bridge::load_theme(settings.dark_theme);
        let fonts = Fonts::resolve(
            cx.text_system(),
            Some(settings.font_family.trim()).filter(|f| !f.is_empty()),
        );
        let params = layout_params(&theme, 700.0);
        // 默认空文档；`ANTHEIA_SAMPLE=1` 时才塞内置示例（冒烟脚本/测试用）。
        let initial = if std::env::var_os("ANTHEIA_SAMPLE").is_some() {
            DEMO
        } else {
            SAMPLE
        };
        let doc = Document::new(initial, params);
        let search = crate::search_panel::SearchPanel::new(cx);
        cx.observe(&search.query, |e, _, cx| e.refresh_search(cx))
            .detach();
        let palette = crate::command_palette::CommandPalette::new(cx);
        let settings_page = settings::SettingsPage::new(cx);
        // 搜索词一变：选中回到第一条命中，重画。
        cx.observe(&settings_page.query, |e, _, cx| {
            e.settings_page.selected = 0;
            cx.notify();
        })
        .detach();
        cx.observe(&palette.query, |_, _, cx| cx.notify()).detach();
        // 在 `settings` 被移动进结构体之前先取出需要的字段
        let initial_line_numbers = settings.line_numbers;
        let mut editor = Self {
            doc,
            theme: theme.clone(),
            theme_epoch: 1,
            theme_anim: None,
            theme_anim_task: None,
            scroll_target: None,
            scroll_anim_task: None,
            scroll_anim_last: None,
            word_stats: None,
            word_stats_task: None,
            typewriter: settings.typewriter,
            focus_mode: settings.focus_mode,
            auto_pair: settings.auto_pair,
            backspace_rush_on: settings.backspace_rush,
            backspace_rush: crate::backspace_rush::BackspaceRush::default(),
            fonts,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            scroll_extent_compensation: 0.0,
            sidebar_scroll: gpui::UniformListScrollHandle::new(),
            sidebar_focus: cx.focus_handle(),
            sidebar_cursor: None,
            source_scroll: gpui::UniformListScrollHandle::new(),
            view_mode: ViewMode::Edit,
            path: None,
            encoding: antheia_io::Encoding::Utf8,
            eol: antheia_io::Eol::Lf,
            document_epoch: 0,
            search,
            palette,
            media: crate::media::MediaState::default(),
            syntax: crate::syntax::SyntaxState::default(),
            inline_math: crate::inline_math::InlineMathState::default(),
            pending_file_action: None,
            pending_close_tab: None,
            pending_save_queue: Vec::new(),
            pending_close_window: None,
            file_prompt: false,
            show_stats: false,
            stats_closing: false,
            stats_seq: 0,
            stats_anchor: gpui::Point::default(),
            stats_close_task: None,
            selection_chars: None,
            last_edit_instant: None,
            #[cfg(test)]
            latency_capture_count: 0,
            font_picker: None,
            pending_font_focus: false,
            show_settings: false,
            settings_presence: Default::default(),
            settings_page,
            font_picker_presence: Default::default(),
            palette_presence: Default::default(),
            search_presence: Default::default(),
            overflow_presence: Default::default(),
            tabbar_enter_seq: 0,
            tabbar_was_visible: false,
            tab_enter: None,
            tab_leave: None,
            tab_count_seen: 0,
            tab_bounds: Vec::new(),
            tab_indicator_x: crate::motion::Tween::new(0.0),
            tab_indicator_w: crate::motion::Tween::new(0.0),
            table_grid_open: false,
            table_grid_hover: None,
            pan_drag: None,
            scrollbar_drag: None,
            image_resize: None,
            image_crop: None,
            link_popup: None,
            link_hover: None,
            no_document: true,
            scrollbar_hover: false,
            file_rename: None,
            sidebar_last_click: None,
            last_deleted: None,
            dirty: false,
            since_edit_ms: 0,
            autosave: true,
            save_error: None,
            saving: false,
            autosave_task: None,
            toast: None,
            toast_leaving: None,
            toast_leave_task: None,
            toast_task: None,
            queued_toast: None,
            perf: Perf::default(),
            show_perf: settings.debug || std::env::var("ANTHEIA_PERF").is_ok(),
            scroll_trace: std::env::var("ANTHEIA_SCROLL_TRACE").is_ok(),
            show_repro: std::env::var("ANTHEIA_REPRO").is_ok(),
            scroll_follow_pending: false,
            rows: Vec::new(),
            resize_strips: Vec::new(),
            viewport: gpui::size(px(0.0), px(0.0)),
            window_width: 0.0,
            overflow_menu_open: false,
            overflow_menu_pos: point(px(0.0), px(0.0)),
            overflow_menu: Vec::new(),
            context_menu: None,
            context_menu_seq: 0,
            context_menu_task: None,
            table_insert_hint: None,
            content_origin: point(px(0.0), px(0.0)),
            content_width: 700.0,
            content_left: 28.0,
            content_area_width: 700.0,
            viewport_height: 600.0,
            pending_focus: true,
            scroll_applied: false,
            caret_applied: false,
            sidebar: false,
            sidebar_w: SIDEBAR_W,
            sidebar_reveal: crate::motion::Tween::new(0.0),
            sidebar_t: 0.0,
            sidebar_leaving: false,
            sidebar_layout_open: false,
            doc_shift_x: 0.0,
            sidebar_seg: crate::motion::Tween::new(0.0),
            sidebar_resize: None,
            sidebar_tab: SidebarTab::Outline,
            files: Vec::new(),
            workspace_root: None,
            collapsed_dirs: std::collections::HashSet::new(),
            tabs: Vec::new(),
            active_tab: 0,
            outline: Vec::new(),
            active_outline: None,
            outline_pin: None,
            last_outline_scroll: None,
            collapsed_outline: HashSet::new(),
            outline_fold: None,
            dir_fold: None,
            collapsed_callouts: HashSet::new(),
            callout_fold: None,
            callout_fold_task: None,
            blink_task: None,
            blink_last: std::time::Instant::now(),
            blink_long_sleep: false,
            table_cols: std::collections::HashMap::new(),
            table_scroll_x: std::collections::HashMap::new(),
            table_widths_loaded: std::collections::HashMap::new(),
            table_freeze: None,
            stab_probe: None,
            stab_shifts: 0,
            table_resize: None,
            table_focus: None,
            settings,
            external_stamp: None,
            external_warning: false,
            window_maximized: false,
            external_base: None,
            pending_conflict_resolution: false,
            external_watch: None,
            recovery_available: crate::session::read_recovery(recovery_slot).is_some(),
            orphan_drafts: crate::session::recoverable_slots()
                .iter()
                .filter(|&&s| s != recovery_slot)
                .count(),
            recovery_saved_at: recovery_prompt::newest_draft_time(),
            recovery_slot,
            recovery_task: None,
            external_task: None,
            pending_watch_teardown: Vec::new(),
            external_cancel: None,
            dragging: false,
            source_selecting: false,
            caret_anim: CaretAnim::new(),
            show_line_numbers: initial_line_numbers,

            vertical_goal: None,
            ime_rect: None,
            focused: false,
            drag_anchor: 0,
            marked: None,
            marked_text: None,
            marked_cursor: None,
        };
        editor.schedule_syntax(cx);
        editor.autosave = editor.settings.autosave;
        editor.sidebar = editor.settings.sidebar;
        // 持久化的侧栏宽度。**必须夹一次**：settings.json 是纯文本，
        // 用户手改成 0 或者 99999 都读得进来，不夹就会排版出负宽度 / 侧栏
        // 吃掉整个窗口。夹在读取侧而不是写入侧，坏的配置就永远进不了内存。
        editor.sidebar_w = Self::clamp_sidebar_w(editor.settings.sidebar_w);
        editor.sidebar_tab = match editor.settings.sidebar_tab.as_str() {
            "files" => SidebarTab::Files,
            "recent" => SidebarTab::Recent,
            _ => SidebarTab::Outline,
        };
        // 下划线开机就停在记住的那一页，不从第一页滑过去。
        editor.sidebar_seg = crate::motion::Tween::new(editor.sidebar_tab.segment() as f32);
        // 持久化的字号：与默认不同才生效，省一次全量重排。
        if (editor.settings.font_size - 16.0).abs() > f32::EPSILON {
            let mut p = editor.doc.params();
            p.body_size = editor.settings.font_size;
            editor.theme.typography.body_size = p.body_size;
            editor.theme_epoch += 1;
            editor.doc.set_params(p);
        }
        // 上次退出时的视图（"edit"/"source"/"split"/"read"）
        let mode = match editor.settings.view_mode.as_str() {
            "source" => ViewMode::Source,
            "split" => ViewMode::Split,
            "read" => ViewMode::Read,
            _ => ViewMode::Edit,
        };
        if mode != editor.view_mode {
            editor.set_view(mode, cx);
        }
        // 首个标签（BACKLOG S5）。上面这一大段都在往 `editor` 上摆当前文档的
        // 状态，所以必须**摆完之后**才抽快照 —— 否则快照里是默认值。
        let params = editor.doc.params();
        editor.tabs.push(crate::editor::tabs::Tab {
            doc: std::mem::replace(&mut editor.doc, Document::new("", params)),
            path: editor.path.clone(),
            encoding: editor.encoding,
            eol: editor.eol,
            dirty: editor.dirty,
            caret: 0,
            anchor: 0,
            scroll_y: 0.0,
            view_mode: editor.view_mode,
            title: "未命名 1".to_string(),
            external_stamp: editor.external_stamp,
            show_line_numbers: editor.show_line_numbers,
            typewriter: editor.typewriter,
            focus_mode: editor.focus_mode,
        });
        editor.active_tab = 0;
        // 把文档换回来：上面那次 `replace` 把它换成了空的占位
        editor.load_tab_state(cx);
        // 自动更新检查（RELEASE.md §四 v1）：整个进程一次，30 秒后。
        // 无头测试里 HTTP 客户端未安装，check() 静默失败，不会碰网络。
        crate::update::schedule_on_startup(cx);
        editor
    }

    // ── 编辑动作 ────────────────────────────────────────
}
