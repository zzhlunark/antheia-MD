//! 面板状态：开合、过滤、文件条目、显示标题、选中项移动与跟随滚动。

use super::*;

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
            in_table: false,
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
            .filter(|(_, cmd)| self.in_table || !matches!(cmd.kind, CommandKind::Table(_)))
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
pub(crate) fn follow_offset(selected: usize, row_h: f32, view_h: f32, cur: f32) -> Option<f32> {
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
