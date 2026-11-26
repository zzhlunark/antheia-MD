//! 标签切换：保存 / 载入活动状态、新建、关闭（含脏文档确认）与标签标题列表。

// ═══════════════════════════════════════════════════════════════
//  切换：保存当前 → 载入目标
// ═══════════════════════════════════════════════════════════════

use super::*;

impl Editor {
    /// 把活动状态写回 `tabs[self.active_tab]`。
    ///
    /// ## 唯一的硬约束：**之后必须紧跟 `load_tab_state`**
    ///
    /// `Document` 没有 `Clone`（含 Rope + 撤销栈，整体复制代价太大），
    /// 所以它只能 move。真值任何时刻只有一份：它要么在 `self.doc` 上
    /// （活动时），要么在 `tabs[i].doc` 上（非活动时）。
    ///
    /// 因此这个函数**会把 `self.doc` 换成一页空占位**，只在
    /// `switch_tab` / `new_tab` / `close_tab` 内部成对调用。别处直接调
    /// 会让当前文档凭空变空 —— 这类 bug 在测试里表现为「切回来是一页白纸」。
    pub(crate) fn save_tab_state(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let sel: Selection = self.doc.selection();
        let params = self.doc.params();
        tab.doc = std::mem::replace(&mut self.doc, Document::new("", params));
        // 路径/名字也是**每标签**的：不同步的话，切走之后
        // 这个标签就不记得自己开的是哪个文件了
        // —— 「已经开着就切过去」也就找不到它。
        tab.path = self.path.clone();
        tab.caret = sel.head;
        tab.anchor = sel.anchor;
        tab.dirty = self.dirty;
        tab.encoding = self.encoding;
        tab.eol = self.eol;
        tab.view_mode = self.view_mode;
        tab.external_stamp = self.external_stamp;
        tab.show_line_numbers = self.show_line_numbers;
        tab.typewriter = self.typewriter;
        tab.focus_mode = self.focus_mode;
        tab.scroll_y = self.scroll.offset().y.into();
        //
        // ⚠️ 阅读位置的**落盘不在这里**：本函数会把 `self.doc` 换成交换
        // 占位符，之后读 selection 永远是 0；而且 close 流程会连调两次
        // （request → close_tab），第二次会把第一次写的真值覆盖成 0。
        // 落盘点在三个转换入口的 `save_tab_state()` **之前**
        // （`remember_reading_position`），那时真文档还在 `self.doc` 上。
    }

    /// 从 `tabs[self.active_tab]` 载入状态到 `Editor`。
    ///
    /// 与 `save_tab_state` 成对使用：那边把真文档交出去，这边取回来。
    /// `Tag.doc` 从此留空占位，直到这个标签下次被切走时再填。
    pub(crate) fn load_tab_state(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        // 占位：真正的文档马上被换进来
        let placeholder = Document::new("", self.doc.params());
        let doc = std::mem::replace(&mut tab.doc, placeholder);
        self.doc = doc;
        self.path = tab.path.clone();
        self.encoding = tab.encoding;
        self.eol = tab.eol;
        self.dirty = tab.dirty;
        self.view_mode = tab.view_mode;
        self.external_stamp = tab.external_stamp;
        self.show_line_numbers = tab.show_line_numbers;
        self.typewriter = tab.typewriter;
        self.focus_mode = tab.focus_mode;
        let scroll_y = tab.scroll_y;
        self.doc.set_selection(Selection {
            anchor: tab.anchor,
            head: tab.caret,
        });
        // 阅读位置跟标签走。宽度变化后偏移可能越界，绘制时由 gpui
        // 夹到合法区间（`doc_view` 里的 `scroll_offset.y.clamp`）。
        self.scroll
            .set_offset(point(self.scroll.offset().x, px(scroll_y)));
        // 切标签必须**丢弃**所有和旧文档绑定的派生状态 —— 否则会拿旧
        // 文档的块 id / 表格列宽去套新文档（坐标系串了）。清完顺手装上
        // 磁盘上为这个标签的文档存过的列宽（BACKLOG F-05）。
        self.rows.clear();
        self.resize_strips.clear();
        self.reset_table_widths();
        self.collapsed_outline.clear();
        self.collapsed_callouts.clear();
        self.link_popup = None;
        self.table_grid_open = false;
        self.table_grid_hover = None;
        self.image_crop = None;
        self.file_rename = None;
        self.external_warning = false;
        self.document_epoch += 1;
        self.syntax = crate::syntax::SyntaxState::default();
        self.schedule_syntax(cx);
        // ── 派生/瞬态状态随文档走，切标签必须重置（整体检查抓到的泄漏）──
        // 这些在 `install_document`（打开新文件）里都有对应清理，
        // `load_tab_state` 早先漏掉了。查找面板**保留**（VS Code 式：
        // 面板是视图层的，不属于文档），但 revision 置 MAX 强制按新
        // 文档重搜 —— 高亮坐标属于旧文档，一条都不能留。
        self.search.revision = u64::MAX;
        self.refresh_search(cx);
        self.media = crate::media::MediaState::default();
        self.inline_math = crate::inline_math::InlineMathState::default();
        self.marked = None;
        self.marked_text = None;
        self.marked_cursor = None;
        // 光标：上一份文档的目标列在这里没有意义；明灭回到常亮。
        self.vertical_goal = None;

        self.reset_caret_blink();
        self.link_hover = None;

        self.source_scroll = gpui::UniformListScrollHandle::new();
        self.save_error = None;
        self.autosave_task = None;
        // 切回来的文档停在上次的位置
        self.scroll_applied = false;
        // 钉住的是**上一份文档**的大纲下标，不能带过来
        self.outline_pin = None;
        // ⚠️ **切标签绝不能置 `pending_focus`**。
        //
        // 那个标志的语义是「窗口刚打开，还没抢过焦点」，而 render 里它会
        // 走到 `window.activate_window()` + `focus.focus()`。切标签时置它，等于每切一次
        // 都去抢一次窗口激活 —— 真机上表现为 **Ctrl+N 直接未响应**：
        // 切换激活会引起焦点变化，焦点变化又要求再激活，两边互相抽。
        //
        // 切标签时正文本来就有焦点（用户正在敲键盘），根本不需要抢。
        self.refresh_sidebar();
        self.ensure_external_watch(cx);
    }

    /// 切到第 `idx` 个标签。越界 / 就是当前这个都直接返回。
    pub(crate) fn switch_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() || idx == self.active_tab {
            return;
        }
        // 切走前把阅读位置写进最近文件 —— 只读没保存的文档也在此列：
        // 用户看了一半关程序，下次打开应该还在原地（BACKLOG P3）。
        // 必须在 `save_tab_state` 交换 `self.doc` **之前**。
        self.remember_reading_position();
        self.save_tab_state();
        self.active_tab = idx;
        self.load_tab_state(cx);
        // 大纲 tab 的数据跟着文档走，光标行得重新算
        self.active_outline = None;
        self.last_outline_scroll = None;
        self.sidebar_cursor = None;
        cx.notify();
    }

    /// 新建一个空标签，并切过去。
    pub(crate) fn new_tab(&mut self, cx: &mut Context<Self>) {
        // 欢迎页上那张白纸就是「还没开始的新文档」：直接拿它进入编辑，
        // 别在它后面再开一个标签、把空白页留在身后。
        if self.welcome_visible() {
            self.no_document = false;
            self.reset_caret_blink();
            cx.notify();
            return;
        }
        self.remember_reading_position();
        self.save_tab_state();

        let taken: Vec<String> = self
            .tabs
            .iter()
            .map(|t| t.display_name(self.settings.show_file_extensions))
            .collect();
        let title = untitled_title(&taken);
        let doc = Document::new("", self.doc.params());
        self.tabs.push(Tab {
            doc,
            path: None,
            encoding: antheia_io::Encoding::Utf8,
            eol: antheia_io::Eol::Lf,
            dirty: false,
            caret: 0,
            anchor: 0,
            scroll_y: 0.0,
            view_mode: ViewMode::Edit,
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
        cx.notify();
    }

    /// 关闭第 `idx` 个标签。
    ///
    /// **最后一个标签关掉 = 换成一个空文档**，不是退出程序。理由：多标签
    /// 编辑器里「关掉最后一页」的直觉是「我暂时不想看任何东西」，
    /// 而不是「我要退出」—— 后者有窗口的关闭按钮。
    ///
    /// 脏文档**不在这里**弹确认：确认框由调用方（`request_close_tab`）
    /// 负责，这里假设已经确认过了。把「问」和「做」分开，是因为
    /// 提示框是异步的，混在一起会让这个函数没法在测试里直接调。
    pub(crate) fn close_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        let was_active = idx == self.active_tab;
        // 残影：原位置画一个收窄淡出的同名标签（`fast`），不参与任何交互。
        if self.tabs.len() > 2 {
            let name = self.tab_labels().swap_remove(idx).0;
            self.tab_leave = Some((idx, name.into(), std::time::Instant::now()));
        }
        // 关活动标签前先把它的最新状态写回去（虽然马上就丢弃，
        // 但保持"快照永远是最新的"这条不变量，别让别处读到陈旧值）
        if was_active {
            self.save_tab_state();
        }
        self.tabs.remove(idx);
        if self.tabs.is_empty() {
            // 一份文档都不剩：换成一张白纸，显示欢迎页（`no_document`）。
            self.no_document = true;

            self.tabs.push(Tab {
                doc: Document::new("", self.doc.params()),
                path: None,
                encoding: antheia_io::Encoding::Utf8,
                eol: antheia_io::Eol::Lf,
                dirty: false,
                caret: 0,
                anchor: 0,
                scroll_y: 0.0,
                view_mode: ViewMode::Edit,
                title: "未命名 1".to_string(),
                external_stamp: None,
                show_line_numbers: self.show_line_numbers,
                typewriter: self.typewriter,
                focus_mode: self.focus_mode,
            });
            self.active_tab = 0;
            self.load_tab_state(cx);
        } else if was_active {
            // 关掉当前标签：选中右邻居；关的是最后一个就选新的最后一个
            self.active_tab = idx.min(self.tabs.len() - 1);
            self.load_tab_state(cx);
        } else if idx < self.active_tab {
            // 关掉的是左边的：活动标签在数组里前移一位
            self.active_tab -= 1;
        }
        self.sidebar_cursor = None;
        cx.notify();
    }

    /// 关掉一个标签。有未保存修改时**弹确认框**，不是拒绝关闭。
    ///
    /// ## 为什么改成弹框
    ///
    /// 早先这里是一条 toast：「有未保存的修改，先保存再关闭」，然后
    /// 什么都不做。用户的原话是「现在不保存不让关」—— 这条提示既没有
    /// 按钮也没有出路，想关掉这个标签只能自己先按 Ctrl+S。而这正是
    /// 一个确认框该干的事：**给选择**，不是拦路。
    ///
    /// 三个选项与 Typora / VS Code 一致：保存 / 不保存 / 取消。
    /// 「不保存」是**真的丢弃**，所以必须由用户明确点一次。
    ///
    /// ## 为什么 `window` 是必需的
    ///
    /// `Window::prompt` 只能在有窗口时调用。`None` 走原来的 toast 路径
    /// —— 测试与无窗口路径（比如程序退出时的批量清理）用它。
    pub(crate) fn request_close_tab(
        &mut self,
        idx: usize,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        let dirty = if idx == self.active_tab {
            self.dirty
        } else {
            tab.dirty
        };
        if !dirty {
            if idx == self.active_tab {
                self.remember_reading_position();
            }
            self.close_tab(idx, cx);
            return;
        }
        let name = tab.display_name(self.settings.show_file_extensions);
        let Some(window) = window else {
            // 没有窗口（测试 / 批量清理）：不能弹框，保持原行为
            self.show_toast(
                format!("「{name}」有未保存的修改，先保存再关闭"),
                crate::editor::ToastKind::Warning,
                cx,
            );
            return;
        };
        if self.file_prompt {
            return;
        }
        self.file_prompt = true;
        let epoch = self.document_epoch;
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &format!("「{name}」有未保存的修改，要保存吗？"),
            None,
            &["保存", "不保存", "取消"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |e, cx| {
                e.file_prompt = false;
                if e.document_epoch != epoch {
                    return;
                }
                match answer {
                    // 保存：先切到那个标签，再走保存流程，成功后关掉
                    Ok(0) => {
                        if idx == e.active_tab {
                            e.save_or_prompt(cx);
                            e.pending_close_tab = Some(idx);
                        } else {
                            // 非活动标签保存要走「切过去再存」——
                            // 文档实体只在活动标签上有一份真值。
                            e.switch_tab(idx, cx);
                            e.save_or_prompt(cx);
                            e.pending_close_tab = Some(idx);
                        }
                    }
                    // 不保存：明确丢弃
                    Ok(1) => {
                        if idx == e.active_tab {
                            e.remember_reading_position();
                        }
                        e.close_tab(idx, cx);
                    }
                    _ => {}
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 关掉当前标签（走未保存检查）。
    pub(crate) fn request_close_active_tab(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.request_close_tab(self.active_tab, window, cx);
    }

    /// 标签条的显示数据：`(名字, 是否脏, 是否活动)`。
    ///
    /// 活动那个的**真值在 `Editor` 上**，所以单独补一次 —— 否则切换之后
    /// 标签条上那个 tab 的脏标记会停在旧值（用户改了内容但圆点不出现）。
    pub(crate) fn tab_labels(&self) -> Vec<(String, bool, bool)> {
        self.tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                if i == self.active_tab {
                    // 名字同样以 `Editor` 上的路径为准：在当前标签里打开 /
                    // 改名 / 另存为时，快照的 `path` 可能还没同步。
                    let name = match &self.path {
                        Some(p) => crate::session::display_file_name(p, self.settings.show_file_extensions),
                        None => t.title.clone(),
                    };
                    (
                        name,
                        self.dirty,
                        true,
                    )
                } else {
                    (
                        t.display_name(self.settings.show_file_extensions),
                        t.dirty,
                        false,
                    )
                }
            })
            .collect()
    }
}

// ═══════════════════════════════════════════════════════════════
//  标签条
// ═══════════════════════════════════════════════════════════════
