//! 在标签里打开文件（去重 / 复用空白标签）与活动标签元信息同步。

use super::*;

impl Editor {
    /// 在**标签**里打开一个文件（BACKLOG S5）。
    ///
    /// 三件事：
    ///
    /// 1. 这个文件已经在某个标签里 → 切过去，**不重复打开**。同一个文件
    ///    开成两个标签，用户改哪一份都会和另一份打架。
    /// 2. 当前标签是「没改过的空文档」→ 复用它，而不是留一张白纸在后面。
    ///    否则从空白启动后点几次文件，会攒出一堆空标签。
    /// 3. 否则新开一个标签。
    pub(crate) fn open_in_tab(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.open_in_tab_inner(path, false, cx);
    }

    /// 侧栏右键「在新标签中打开」：与 [`Self::open_in_tab`] 相同，只是不复用
    /// 当前的空白标签（已经开着的文件照样切过去，不开第二份）。
    pub(crate) fn open_in_new_tab(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.open_in_tab_inner(path, true, cx);
    }

    fn open_in_tab_inner(&mut self, path: PathBuf, force_new: bool, cx: &mut Context<Self>) {
        let needle = super::files::file_identity(&path);
        // 1. 已经开着？切过去
        if let Some(idx) = self
            .tabs
            .iter()
            .enumerate()
            .find(|(i, t)| {
                // 活动标签的真值在 `Editor` 上，不在快照里
                let p = if *i == self.active_tab {
                    self.path.as_ref()
                } else {
                    t.path.as_ref()
                };
                p.is_some_and(|path| super::files::file_identity(path) == needle)
            })
            .map(|(i, _)| i)
        {
            self.switch_tab(idx, cx);
            return;
        }
        // 2. 当前是干净的空文档？直接复用这一页
        let reuse = !force_new && self.path.is_none() && !self.dirty;
        if !reuse {
            self.save_tab_state();
            let taken: Vec<String> = self
                .tabs
                .iter()
                .map(|t| t.display_name(self.settings.show_file_extensions))
                .collect();
            let title = untitled_title(&taken);
            self.tabs.push(Tab {
                doc: Document::new("", self.doc.params()),
                path: None,
                encoding: antheia_io::Encoding::Utf8,
                eol: antheia_io::Eol::Lf,
                dirty: false,
                caret: 0,
                anchor: 0,
                scroll_y: 0.0,
                view_mode: self.view_mode,
                title,
                external_stamp: None,
                show_line_numbers: self.show_line_numbers,
                typewriter: self.typewriter,
                focus_mode: self.focus_mode,
            });
            self.active_tab = self.tabs.len() - 1;
            self.load_tab_state(cx);
            self.active_outline = None;
            self.sidebar_cursor = None;
        }
        // 3. 真正读文件（异步）。`open_path` 装好之后会自己
        //    `ensure_external_watch` 并刷新侧栏。
        self.open_path(path, cx);
        cx.notify();
    }

    /// 把当前文档保存成功后，让标签条上的名字跟着变。
    ///
    /// 由 `files.rs` 的保存路径调用。不同步的话「未命名 1」会一直挂着，
    /// 哪怕文件早就存成 `notes.md` 了。
    pub(crate) fn sync_active_tab_meta(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        tab.path = self.path.clone();
        tab.dirty = self.dirty;
        tab.encoding = self.encoding;
        tab.eol = self.eol;
        tab.external_stamp = self.external_stamp;
    }
}
