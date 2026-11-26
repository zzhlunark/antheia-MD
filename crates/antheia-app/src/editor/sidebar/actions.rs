//! 侧栏交互：文件点击与右键菜单、复制 / 显示路径、重排、键盘导航与开合。

use super::*;

/// 慢双击：同一行已选中，第二次单击与上一次相隔至少这么久才进重命名
/// （更快的是双击 = 打开；太久则当作重新点一下）。
pub(crate) const SLOW_CLICK_MIN: std::time::Duration = std::time::Duration::from_millis(500);
pub(crate) const SLOW_CLICK_MAX: std::time::Duration = std::time::Duration::from_millis(2000);

impl Editor {
    /// 文件行单击：选中并打开；已选中的行隔 0.5~2 秒再点一下 = 原位重命名。
    pub(crate) fn sidebar_file_clicked(
        &mut self,
        pos: usize,
        path: PathBuf,
        click_count: usize,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let now = std::time::Instant::now();
        let slow_second_click = click_count == 1
            && self.sidebar_cursor == Some(pos)
            && self.sidebar_last_click.as_ref().is_some_and(|(last, at)| {
                *last == path && (SLOW_CLICK_MIN..=SLOW_CLICK_MAX).contains(&now.duration_since(*at))
            });
        if slow_second_click {
            self.sidebar_last_click = None;
            self.start_rename(path, window, cx);
            return;
        }
        self.sidebar_last_click = Some((path.clone(), now));
        self.sidebar_cursor = Some(pos);
        self.request_file_action(FileAction::Open(path), window, cx);
    }

    /// 「文件」tab 里第 `pos` 行若是文件，返回它的绝对路径。
    pub(crate) fn sidebar_file_at(&self, pos: usize) -> Option<PathBuf> {
        if self.sidebar_tab != SidebarTab::Files {
            return None;
        }
        match self.workspace_root.as_ref() {
            Some(root) => match crate::workspace::visible_rows(&self.files, &self.collapsed_dirs).get(pos)? {
                crate::workspace::FileRow::File { path, .. } => Some(root.join(path)),
                crate::workspace::FileRow::Dir { .. } => None,
            },
            None => self.files.get(pos).cloned(),
        }
    }

    /// 文件行的右键菜单。
    pub(crate) fn open_file_menu(
        &mut self,
        pos: usize,
        path: PathBuf,
        at: gpui::Point<gpui::Pixels>,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        use crate::context_menu::MenuEntry;
        self.sidebar_cursor = Some(pos);
        self.sidebar_focus.focus(window);
        let open = path.clone();
        let new_tab = path.clone();
        let rename = path.clone();
        let copy = path.clone();
        let reveal = path.clone();
        let delete = path;
        let entries = vec![
            MenuEntry::item("打开", "Enter", move |e, window, cx| {
                e.request_file_action(FileAction::Open(open.clone()), window, cx)
            })
            .icon("file-text"),
            MenuEntry::item("在新标签中打开", "", move |e, _, cx| {
                e.open_in_new_tab(new_tab.clone(), cx)
            })
            .icon("external-link"),
            MenuEntry::Separator,
            MenuEntry::item("重命名", "F2", move |e, window, cx| {
                e.start_rename(rename.clone(), window, cx)
            })
            .icon("pencil"),
            MenuEntry::item("复制路径", "", move |e, window, cx| {
                e.copy_path(&copy, window, cx)
            })
            .icon("copy"),
            MenuEntry::item("在资源管理器中显示", "", move |e, window, cx| {
                e.reveal_path(&reveal, window, cx)
            })
            .icon("folder-open"),
            MenuEntry::Separator,
            MenuEntry::item("删除", "Delete", move |e, window, cx| {
                e.delete_file_at(delete.clone(), window, cx)
            })
            .icon("trash-2")
            .danger(true),
        ];
        self.open_context_menu(at, entries, self.sidebar_focus.clone(), cx);
    }

    /// 文件夹行的右键菜单（文件夹不在这里改名 / 删除：一次误操作会波及整棵子树）。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn open_dir_menu(
        &mut self,
        pos: usize,
        rel: PathBuf,
        abs: PathBuf,
        collapsed: bool,
        at: gpui::Point<gpui::Pixels>,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        use crate::context_menu::MenuEntry;
        self.sidebar_cursor = Some(pos);
        self.sidebar_focus.focus(window);
        let copy = abs.clone();
        let entries = vec![
            MenuEntry::item(if collapsed { "展开" } else { "折叠" }, if collapsed { "→" } else { "←" }, move |e, _, cx| {
                e.toggle_dir_collapsed(rel.clone(), cx);
                e.sidebar_cursor = Some(pos);
            })
            .icon(if collapsed { "chevron-right" } else { "chevron-down" }),
            MenuEntry::Separator,
            MenuEntry::item("复制路径", "", move |e, window, cx| e.copy_path(&copy, window, cx))
                .icon("copy"),
            MenuEntry::item("在资源管理器中显示", "", move |e, window, cx| {
                e.reveal_path(&abs, window, cx)
            })
            .icon("folder-open"),
        ];
        self.open_context_menu(at, entries, self.sidebar_focus.clone(), cx);
    }

    fn copy_path(&mut self, path: &std::path::Path, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.sidebar_focus.focus(window);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(path.display().to_string()));
        self.show_toast("已复制路径", ToastKind::Success, cx);
    }

    fn reveal_path(&mut self, path: &std::path::Path, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.sidebar_focus.focus(window);
        if let Err(err) = crate::opener::reveal_in_file_manager(path) {
            self.show_toast(err, ToastKind::Error, cx);
        }
    }

    pub(crate) fn reorder_file(&mut self, source: &std::path::Path, target: &std::path::Path, cx: &mut Context<Self>) {
        let Some(parent) = target.parent() else { return };
        if source == target || source.parent() != Some(parent) {
            return;
        }
        let root = self.workspace_root.as_deref().unwrap_or(std::path::Path::new(""));
        let mut names: Vec<_> = self.files.iter().map(|path| root.join(path))
            .filter(|path| path.parent() == Some(parent))
            .filter_map(|path| path.file_name().map(PathBuf::from))
            .collect();
        let Some(from) = names.iter().position(|name| name.as_os_str() == source.file_name().unwrap()) else { return };
        let Some(to) = names.iter().position(|name| name.as_os_str() == target.file_name().unwrap()) else { return };
        let name = names.remove(from);
        names.insert(to, name);
        self.settings.file_order.insert(parent.to_path_buf(), names);
        self.apply_file_order();
        self.sidebar_cursor = None;
        crate::session::save(&self.settings);
        cx.notify();
    }

    /// 「文件」tab 的可见行数。
    ///
    /// 打开文件夹时是**树的可见行**（含目录行、不含折叠掉的），
    /// 否则就是平铺文件数。键盘下标与屏幕上看到的行必须一一对应。
    fn file_row_count(&self) -> usize {
        if self.workspace_root.is_some() {
            crate::workspace::visible_rows(&self.files, &self.collapsed_dirs).len()
        } else {
            self.files.len()
        }
    }

    /// 当前分段的可见行数。
    pub(crate) fn sidebar_item_count(&self) -> usize {
        match self.sidebar_tab {
            SidebarTab::Outline => (0..self.outline.len())
                .filter(|&k| !self.outline_item_hidden(k))
                .count(),
            SidebarTab::Files => self.file_row_count(),
            SidebarTab::Recent => self.settings.recent.len(),
        }
    }

    /// 键盘移动选中行。返回 `true` 表示这次按键被侧栏消费了。
    ///
    /// `delta` 为正向下。越过两端就停在边界（不环绕）—— 环绕会让
    /// 「一直按 ↓」永远停不下来，用户找不到尽头。
    pub(crate) fn sidebar_move_cursor(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let n = self.sidebar_item_count();
        if n == 0 {
            return false;
        }
        let cur = self.sidebar_cursor.unwrap_or(0) as isize;
        let next = (cur + delta).clamp(0, n as isize - 1) as usize;
        self.sidebar_cursor = Some(next);
        self.sidebar_scroll
            .scroll_to_item(next, gpui::ScrollStrategy::Nearest);
        cx.notify();
        true
    }

    /// 执行当前选中的那一项（Enter）。
    pub(crate) fn sidebar_activate(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(pos) = self.sidebar_cursor else {
            return false;
        };
        match self.sidebar_tab {
            SidebarTab::Outline => {
                // 光标按「可见行」走，要换算回大纲数组下标
                let visible: Vec<usize> = (0..self.outline.len())
                    .filter(|&k| !self.outline_item_hidden(k))
                    .collect();
                let Some(&k) = visible.get(pos) else {
                    return false;
                };
                self.scroll_to_outline(k, cx);
            }
            SidebarTab::Files => {
                if self.workspace_root.is_some() {
                    // 树：目录行 = 折叠/展开，文件行 = 打开（BACKLOG S6）
                    let rows = crate::workspace::visible_rows(&self.files, &self.collapsed_dirs);
                    let Some(row) = rows.get(pos) else {
                        return false;
                    };
                    match row {
                        crate::workspace::FileRow::Dir { path, .. } => {
                            let rel = path.clone();
                            self.toggle_dir_collapsed(rel, cx);
                        }
                        crate::workspace::FileRow::File { path, .. } => {
                            let Some(root) = self.workspace_root.clone() else {
                                return false;
                            };
                            let abs = root.join(path);
                            self.request_file_action(FileAction::Open(abs), window, cx);
                        }
                    }
                    return true;
                }
                let Some(path) = self.files.get(pos).cloned() else {
                    return false;
                };
                self.request_file_action(FileAction::Open(path), window, cx);
            }
            SidebarTab::Recent => {
                let Some(entry) = self.settings.recent.get(pos) else {
                    return false;
                };
                let path = std::path::PathBuf::from(&entry.path);
                self.request_file_action(FileAction::Open(path), window, cx);
            }
        }
        true
    }

    /// 文件夹树里的 ←/→：→ 展开目录（已展开则进第一个子项），
    /// ← 折叠目录（已折叠或在文件上则跳到所在目录）。
    fn sidebar_tree_key(&mut self, right: bool, cx: &mut Context<Self>) -> bool {
        if self.sidebar_tab != SidebarTab::Files || self.workspace_root.is_none() {
            return false;
        }
        let Some(pos) = self.sidebar_cursor else {
            return false;
        };
        let rows = crate::workspace::visible_rows(&self.files, &self.collapsed_dirs);
        let Some(row) = rows.get(pos) else {
            return false;
        };
        let is_dir = matches!(row, crate::workspace::FileRow::Dir { .. });
        let collapsed = matches!(row, crate::workspace::FileRow::Dir { collapsed: true, .. });
        let rel = row.path().to_path_buf();
        let depth = row.depth();
        if right {
            if !is_dir {
                return true;
            }
            if collapsed {
                self.toggle_dir_collapsed(rel, cx);
                self.sidebar_cursor = Some(pos);
                return true;
            }
            return self.sidebar_move_cursor(1, cx);
        }
        if is_dir && !collapsed {
            self.toggle_dir_collapsed(rel, cx);
            self.sidebar_cursor = Some(pos);
            return true;
        }
        // 跳到上一级目录行：往上找第一个更浅的目录。
        if let Some(parent) = rows[..pos].iter().rposition(|r| {
            matches!(r, crate::workspace::FileRow::Dir { .. }) && r.depth() < depth
        }) {
            self.sidebar_cursor = Some(parent);
            self.sidebar_scroll
                .scroll_to_item(parent, gpui::ScrollStrategy::Nearest);
            cx.notify();
        }
        true
    }

    /// 折叠 / 展开文件夹树里的一个目录（BACKLOG S6）。
    pub(crate) fn toggle_dir_collapsed(
        &mut self,
        rel: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        if !self.collapsed_dirs.remove(&rel) {
            self.collapsed_dirs.insert(rel.clone());
        }
        self.dir_fold = Some((rel, std::time::Instant::now()));
        // 折叠会改变可见行数，键盘选中下标得重置，
        // 否则下一次按 Enter 会去执行一行已经不在屏幕上的内容
        self.sidebar_cursor = None;
        cx.notify();
    }

    /// 切换侧栏显示（BACKLOG S3）。
    ///
    /// 与早先两处内联的 `self.sidebar = !self.sidebar` 不同：这里还负责**把键盘焦点
    /// 送进去 / 送回来**。侧栏没有焦点时，就算看得见也按不动 ——
    /// 而“看得见但按不动”正是用户报的那个问题。
    pub fn toggle_sidebar(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let expanding = !self.sidebar;
        self.sidebar = expanding;
        let now = std::time::Instant::now();
        if !self.sidebar_reveal.running(now) {
            // 静止时从当前状态起播（侧栏也可能是别处直接置的可见性）。
            self.sidebar_reveal.snap(if expanding { 0.0 } else { 1.0 });
        }
        // 侧栏可见性是持久化项 —— Ctrl+\、命令面板、标题栏按钮都走
        // 这里，不写盘的话快捷键切完、重启就回退（BACKLOG P3）。
        self.settings.sidebar = self.sidebar;
        crate::session::save(&self.settings);
        if self.sidebar {
            // 刚展开才需要数据
            self.refresh_sidebar();
            // 展开就把键盘焦点送进去（BACKLOG S3）。用户按下
            // Ctrl+\ 的意图就是“我要用下面那个面板”。
            self.sidebar_focus.focus(window);
        } else {
            // 收起：选中行清掉，焦点还给正文
            self.file_rename = None;
            self.sidebar_cursor = None;
            self.focus.focus(window);
        }
        // 滑入/滑出（见 `sidebar_reveal` 字段注释：几何只在首尾离散
        // 变化，动画期间正文零重排）。中途再切一次从当前位置反向接续。
        let (target, dur) = if expanding {
            (1.0, crate::motion::BASE)
        } else {
            (0.0, crate::motion::FAST)
        };
        self.sidebar_reveal.set(
            target,
            dur,
            crate::motion::ease_out_cubic,
            now,
        );
        cx.notify();
    }

    /// 侧栏的按键入口。焦点在侧栏时由 `on_key_down` 调到这里。
    ///
    /// 返回 `true` 表示已消费，调用方应 `stop_propagation` ——
    /// 否则方向键会继续漏到正文，把光标也一起挪走。
    pub(crate) fn sidebar_key(
        &mut self,
        key: &str,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if key == "escape" && self.show_stats && !self.stats_closing {
            self.close_stats_card(cx);
            return true;
        }
        // 右键菜单开着：↑/↓/Enter/Esc 归它（菜单是从侧栏打开的，焦点还在这里）。
        if self.context_menu_open() {
            self.context_menu_key(key, window, cx);
            return true;
        }
        match key {
            "f2" => match self.sidebar_cursor.and_then(|pos| self.sidebar_file_at(pos)) {
                Some(path) => {
                    self.start_rename(path, window, cx);
                    true
                }
                None => false,
            },
            "delete" => match self.sidebar_cursor.and_then(|pos| self.sidebar_file_at(pos)) {
                Some(path) => {
                    self.delete_file_at(path, window, cx);
                    true
                }
                None => false,
            },
            "left" | "right" => self.sidebar_tree_key(key == "right", cx),
            "down" | "j" => self.sidebar_move_cursor(1, cx),
            "up" | "k" => self.sidebar_move_cursor(-1, cx),
            "home" => {
                self.sidebar_cursor = None;
                self.sidebar_move_cursor(1, cx)
            }
            "end" => {
                let n = self.sidebar_item_count();
                if n == 0 {
                    false
                } else {
                    self.sidebar_cursor = Some(n);
                    self.sidebar_move_cursor(-1, cx)
                }
            }
            "enter" => self.sidebar_activate(window, cx),
            // Esc：把焦点还给正文 —— 这是「我不想在侧栏里了」的统一退出口
            "escape" => {
                self.focus.focus(window);
                cx.notify();
                true
            }
            // Ctrl+\ 再按一次 = 收起侧栏（与打开时同一个键，符合直觉）
            "\\" => {
                self.toggle_sidebar(window, cx);
                true
            }
            _ => false,
        }
    }
}
