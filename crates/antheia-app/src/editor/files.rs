//! 文件层：打开、保存、另存、重命名、删除、导出，以及外部改动监视。
//!
//! ## 为什么这一组单独收拢
//!
//! 它们全部**碰文件系统**，而编辑器内核对磁盘一无所知 —— 这条边界是
//! 项目的纪律（`crates/antheia-doc` 里没有任何 `std::fs`）。把这一组
//! 圈出来，`mod.rs` 剩下的部分就是纯粹的「内存里怎么编辑」。
//!
//! ## 保存的三条不变式
//!
//! 1. **写盘期间不清 `dirty`** —— 用户可能在写的同时继续敲字，
//!    那几个字还没落盘，清了就永远存不下去。靠 `revision` 判断
//!    「写下去的是不是当前内容」。
//! 2. **切了文档就丢弃结果** —— `document_epoch` 一变，回来的是
//!    上一份文档的写入结果，必须丢掉，否则会把新文档标成已保存。
//! 3. **失败必须让用户看见** —— 静默失败等于丢数据。所以走 toast
//!    的 `Error` 分支（不自动消失），而不是只把图标变红。

use super::*;

/// 重命名只编辑 stem；原扩展名不是输入内容，也不能被输入内容替换。
fn rename_destination(target: &std::path::Path, new_stem: &str) -> PathBuf {
    let mut name = new_stem.to_string();
    if let Some(ext) = target.extension() {
        name.push('.');
        name.push_str(&ext.to_string_lossy());
    }
    target.with_file_name(name)
}

/// 必须在改名前取身份：改名后旧路径已经无法再 canonicalize。
pub(super) fn file_identity(path: &std::path::Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

impl Editor {
    pub(crate) fn choose_file(&mut self, cx: &mut Context<Self>) {
        if self.file_prompt {
            return;
        }
        self.file_prompt = true;
        let epoch = self.document_epoch;
        let dialog = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("打开 Markdown".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = dialog.await;
            this.update(cx, |e, cx| {
                e.file_prompt = false;
                if epoch != e.document_epoch {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            let entity = cx.entity();
                            cx.defer(move |cx| {
                                if let Some(window) = cx.active_window() {
                                    window
                                        .update(cx, |_, window, cx| {
                                            entity.update(cx, |e, cx| {
                                                e.request_file_action(
                                                    FileAction::Open(path),
                                                    window,
                                                    cx,
                                                )
                                            });
                                        })
                                        .ok();
                                }
                            });
                        }
                    }
                    Ok(Err(err)) => {
                        // 另存为失败也要弹 toast（BACKLOG U3）
                        let msg = err.to_string();
                        e.save_error = Some(msg.clone());
                        e.show_toast(format!("另存为失败：{msg}"), ToastKind::Error, cx);
                    }
                    _ => {}
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn save_as(&mut self, cx: &mut Context<Self>) {
        if self.file_prompt {
            return;
        }
        if self.saving {
            self.save_error = Some("正在保存，请稍后再另存为".into());
            cx.notify();
            return;
        }
        self.file_prompt = true;
        let epoch = self.document_epoch;
        let dir = self
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .unwrap_or(std::path::Path::new("."));
        let name = self
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("untitled.md");
        let dialog = cx.prompt_for_new_path(dir, Some(name));
        cx.spawn(async move |this, cx| {
            let result = dialog.await;
            this.update(cx, |e, cx| {
                e.file_prompt = false;
                if epoch != e.document_epoch {
                    return;
                }
                match result {
                    Ok(Ok(Some(mut path))) => {
                        if path.extension().is_none() {
                            path.set_extension("md");
                        }
                        e.path = Some(path);
                        e.document_epoch += 1;
                        e.dirty = true;
                        e.save(cx);
                        e.refresh_sidebar();
                        cx.notify();
                    }
                    Ok(Err(err)) => {
                        let msg = err.to_string();
                        e.save_error = Some(msg.clone());
                        e.pending_file_action = None;
                        e.show_toast(format!("保存失败：{msg}"), ToastKind::Error, cx);
                    }
                    _ => e.pending_file_action = None,
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn request_file_action(
        &mut self,
        action: FileAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // ── 多标签（BACKLOG S5）之后，「打开文件」不再替换当前文档 ──
        //
        // 原来打开一个文件要走「当前文档有改动吗 → 保存/不保存/取消」
        // 这套确认。多标签之后这套**整个不需要了**：当前文档留在它自己的
        // 标签里，什么都没丢，没什么可问的。
        //
        // 这一步同时消掉了一个老问题：以前点侧栏另一个文件，会被问
        // 「保存当前文档的修改？」，而用户只是想「顺便看看那个」。
        if let FileAction::Open(path) = action {
            self.open_in_tab(path, cx);
            return;
        }
        // ── 关窗口时**别的**标签有脏：弹框，不是拒绝 ──
        //
        // 早先这里是一条 toast「其他标签有未保存的修改，先保存再关闭窗口」，
        // 然后什么都不做 —— 用户的原话是「现在不保存不让关」。多标签
        // 之后这条尤其难受：改了三页、想关窗口，得逐个标签点进去保存。
        //
        // 现在的选择与单文档一致：保存全部 / 全部不保存 / 取消。
        // 「保存全部」把每个脏标签依次存掉（走 `switch_tab` + `save`，
        // 因为文档实体只在活动标签上有一份真值），全部成功后才关窗口。
        if let FileAction::Close(window_handle) = &action {
            let dirty_tabs: Vec<usize> = self
                .tabs
                .iter()
                .enumerate()
                .filter(|(i, tab)| {
                    if *i == self.active_tab {
                        self.dirty
                    } else {
                        tab.dirty
                    }
                })
                .map(|(i, _)| i)
                .collect();
            if !dirty_tabs.is_empty() {
                if self.file_prompt {
                    return;
                }
                let window_handle = *window_handle;
                let count = dirty_tabs.len();
                self.file_prompt = true;
                let epoch = self.document_epoch;
                let answer = window.prompt(
                    gpui::PromptLevel::Warning,
                    &format!("有 {count} 个标签未保存，要保存吗？"),
                    None,
                    &["保存全部", "不保存", "取消"],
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
                            Ok(0) => {
                                e.save_all_then_close(window_handle, cx);
                            }
                            Ok(1) => {
                                // 明确丢弃：全部标记为干净，然后关
                                for tab in e.tabs.iter_mut() {
                                    tab.dirty = false;
                                }
                                e.dirty = false;
                                e.perform_file_action(
                                    FileAction::Close(window_handle),
                                    cx,
                                );
                            }
                            _ => {}
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
                return;
            }
        }
        if self.file_prompt || self.pending_file_action.is_some() {
            return;
        }
        if !self.dirty {
            if self.saving {
                self.pending_file_action = Some(action);
            } else {
                self.perform_file_action(action, cx);
            }
            return;
        }
        self.file_prompt = true;
        let epoch = self.document_epoch;
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            "保存当前文档的修改？",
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
                    Ok(0) => {
                        e.pending_file_action = Some(action);
                        e.save_or_prompt(cx);
                    }
                    Ok(1) => {
                        // 若旧写盘仍在运行，等它结束，避免与新文档写同一路径。
                        if e.saving {
                            e.pending_file_action = Some(action);
                            e.dirty = false;
                        } else {
                            e.perform_file_action(action, cx);
                        }
                    }
                    _ => {}
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn perform_file_action(&mut self, action: FileAction, cx: &mut Context<Self>) {
        match action {
            FileAction::New => {
                let doc = Document::new("", self.doc.params());
                self.install_document(
                    doc,
                    None,
                    antheia_io::Encoding::Utf8,
                    antheia_io::Eol::Lf,
                    cx,
                );
            }
            FileAction::Open(path) => self.open_path(path, cx),
            FileAction::Close(window) => {
                cx.defer(move |cx| {
                    let _ = window.update(cx, |root, window, cx| {
                        // AnyWindowHandle 只给 AnyView；downcast 回 Editor
                        // 才能做落盘。类型对不上（不该发生）就直接关。
                        let Ok(editor) = root.downcast::<Editor>() else {
                            window.remove_window();
                            return;
                        };
                        editor.update(cx, |e, cx| {
                            // 关窗是位置与几何的最后一次落盘机会 ——
                            // 之后实体就没了。标题栏 X、Ctrl+Shift+W、
                            // （经 on_should_close 路由的）Alt+F4 都走到这。
                            e.remember_reading_position();
                            e.save_window_geometry(window);
                        });
                        window.remove_window();
                    });
                });
            }
        }
    }

    /// 把**当前文档**的阅读位置（光标 + 滚动）写进最近文件。
    ///
    /// 早先只在保存成功时写 —— 只读看了一半的文档关掉，位置就丢了。
    /// 现在三个时机都会写：保存（原有）、标签切走（`save_tab_state`）、
    /// 关窗（这里）。没保存过的新文档不在最近列表里，跳过。
    pub(crate) fn remember_reading_position(&mut self) {
        let Some(p) = self.path.clone() else {
            return;
        };
        crate::session::update_recent(
            &mut self.settings,
            &p,
            self.doc.selection().head,
            f32::from(self.scroll.offset().y),
        );
        crate::session::save(&self.settings);
    }

    /// 把窗口几何（位置/大小/是否最大化）写进 settings，启动时还原。
    ///
    /// 最大化时**不**用最大化后的边界覆盖已存的窗口化边界 —— 否则
    /// 「还原」之后窗口占满整屏，而不是回到用户上次拖的那个大小。
    pub(crate) fn save_window_geometry(&mut self, window: &Window) {
        match window.window_bounds() {
            gpui::WindowBounds::Windowed(b) => {
                self.settings.window = Some(crate::session::WindowGeom {
                    x: f32::from(b.origin.x),
                    y: f32::from(b.origin.y),
                    w: f32::from(b.size.width),
                    h: f32::from(b.size.height),
                    maximized: false,
                });
            }
            // 最大化 / 全屏：只记「现在是最大化」，边界沿用上次窗口化的值
            gpui::WindowBounds::Maximized(_) | gpui::WindowBounds::Fullscreen(_) => {
                if let Some(geom) = self.settings.window.as_mut() {
                    geom.maximized = true;
                }
            }
        }
        crate::session::save(&self.settings);
    }

    /// 在**新窗口**开一个空编辑器（Ctrl+Shift+N / 命令面板「新建窗口」）。
    ///
    /// 与「新建文档」（Ctrl+N）的区别：那是把**当前窗口**换成白纸；
    /// 这个是不动当前窗口、另起一个。多窗口共享一份 settings.json
    /// （最后写盘的赢）与最近文件列表，光标/滚动位置按文件记录，
    /// 同一个文件开两个窗口时后关的会覆盖先关的 —— 两个窗口本来
    /// 也该如此，不额外加锁。
    pub(crate) fn open_new_window(&mut self, cx: &mut Context<Self>) {
        // 必须 defer：`open_window` 要 `&mut App`，而这里只有本实体的
        // `Context` —— 逃出去再开（同 `FileAction::Close` 的做法）。
        cx.defer(move |cx| {
            let _ = crate::open_editor_window(cx);
        });
    }

    // ── 文件管理：重命名 / 删除 ─────────────────────────

    /// 开始重命名：侧栏上方展开一个输入框，Enter 确认、Esc 取消。
    pub(super) fn start_rename(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let name = path
            .file_stem()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let theme = self.theme.clone();
        let field = cx.new(|cx| {
            let mut f = crate::text_field::TextField::new("新文件名", cx);
            f.set_text(name, cx);
            f.color = crate::theme_bridge::hsla(theme.text);
            f.background = crate::theme_bridge::hsla(theme.bg);
            f
        });
        self.rename_target = Some(path);
        self.rename_field = Some(field);
        self.pending_rename_focus = true;
        cx.notify();
    }

    pub(super) fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        self.rename_target = None;
        self.rename_field = None;
        cx.notify();
    }

    pub(super) fn confirm_rename(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.rename_target.clone() else {
            return;
        };
        let Some(field) = self.rename_field.as_ref() else {
            return;
        };
        let new_stem = field.read(cx).text.trim().to_string();
        if new_stem.is_empty() {
            return;
        }
        if new_stem == "." || new_stem == ".." || new_stem.contains(['/', '\\', ':']) {
            self.show_toast("文件名不能包含路径", ToastKind::Error, cx);
            return;
        }
        if self.saving {
            self.show_toast("正在保存，请稍后重命名", ToastKind::Info, cx);
            return;
        }
        let new_path = rename_destination(&target, &new_stem);
        if new_path == target {
            self.cancel_rename(cx);
            return;
        }
        // 所有身份比较都赶在改名前完成。尤其 Windows 的大小写差异、相对 /
        // 绝对路径写法，不能靠改名后的字符串比较，也不能再 canonicalize 旧路径。
        let target_identity = file_identity(&target);
        let was_current = self
            .path
            .as_ref()
            .is_some_and(|path| file_identity(path) == target_identity);
        let tab_matches: Vec<bool> = self
            .tabs
            .iter()
            .map(|tab| {
                tab.path
                    .as_ref()
                    .is_some_and(|path| file_identity(path) == target_identity)
            })
            .collect();
        let recent_matches: Vec<bool> = self
            .settings
            .recent
            .iter()
            .map(|entry| file_identity(std::path::Path::new(&entry.path)) == target_identity)
            .collect();
        let mut width_keys: Vec<_> = self.tabs.iter().zip(&tab_matches)
            .filter_map(|(tab, matches)| matches.then_some(tab.path.as_deref()).flatten())
            .chain(self.path.as_deref().filter(|_| was_current))
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        width_keys.push(target.to_string_lossy().into_owned());
        match antheia_io::rename_file(&target, &new_path) {
            Ok(()) => {
                self.cancel_rename(cx);
                // 后台标签保留自己的 doc / caret / scroll，只换磁盘身份。
                for (tab, matches) in self.tabs.iter_mut().zip(tab_matches) {
                    if matches {
                        tab.path = Some(new_path.clone());
                    }
                }
                // 后台文件也要映射 recent，且不打乱 MRU、不抹掉阅读位置。
                let new_key = new_path.to_string_lossy().to_string();
                for (entry, matches) in self.settings.recent.iter_mut().zip(recent_matches) {
                    if matches {
                        entry.path = new_key.clone();
                    }
                }
                let mut seen = std::collections::HashSet::new();
                self.settings.recent.retain(|entry| seen.insert(entry.path.clone()));
                if let Some(order) = target.parent().and_then(|parent| self.settings.file_order.get_mut(parent))
                    && let Some(name) = order.iter_mut().find(|name| name.file_name() == target.file_name())
                {
                    *name = PathBuf::from(new_path.file_name().unwrap());
                }
                crate::session::rename_table_widths(&width_keys, &new_key);
                if was_current {
                    self.path = Some(new_path.clone());
                    self.sync_active_tab_meta();
                    // watcher 还盯着旧路径（文件已经不在了）——
                    // path 更新后按新路径重建，外部修改侦测才接得上。
                    self.ensure_external_watch(cx);
                    if self.dirty {
                        self.ensure_recovery_task(cx);
                    }
                }
                crate::session::save(&self.settings);
                self.refresh_sidebar();
                self.sidebar_cursor = None;
                self.run_project_search(cx);
                cx.notify();
            }
            Err(err) => {
                // 重命名失败不该只让**保存按钮变红** —— 那和「文档保存出错」
                // 是两件事，用户会去检查文档内容。弹 toast 才说得清
                // 是哪个动作失败了（BACKLOG U3）。
                let msg = format!("重命名失败：{err}");
                self.save_error = Some(msg.clone());
                self.show_toast(msg, ToastKind::Error, cx);
            }
        }
    }

    /// 删除文件，带确认。删的是当前文件时：内存内容保留，路径清空成
    /// 「未命名」—— 用户还来得及另存，比直接清屏温和。
    pub(super) fn delete_file_at(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let epoch = self.document_epoch;
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &format!("删除 {name}？此操作无法撤销。"),
            None,
            &["删除", "取消"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |e, cx| {
                if e.document_epoch != epoch {
                    return;
                }
                if answer == Ok(0) {
                    match antheia_io::delete_file(&path) {
                        Ok(()) => {
                            if e.path.as_ref() == Some(&path) {
                                e.path = None;
                                e.dirty = true;
                                e.external_stamp = None;
                                e.external_warning = false;
                                // 文件已经被删了，侦测必须一起停 ——
                                // 否则 watcher 还在盯一个不存在的目录
                                e.stop_external_watch();
                            }
                            e.refresh_sidebar();
                        }
                        Err(err) => {
                            let msg = format!("删除失败：{err}");
                            e.save_error = Some(msg.clone());
                            e.show_toast(msg, ToastKind::Error, cx);
                        }
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn open_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let epoch = self.document_epoch;
        let revision = self.doc.revision();
        let params = self.doc.params();
        let path_for_read = path.clone();
        let read = cx.background_executor().spawn(async move {
            antheia_io::read_text(&path_for_read).map(|(text, enc, eol)| {
                let doc = Document::new(&text, params);
                (text, doc, enc, eol)
            })
        });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |e, cx| {
                if e.document_epoch != epoch || e.doc.revision() != revision {
                    return;
                }
                match result {
                    Ok((text, doc, enc, eol)) => {
                        e.install_document(doc, Some(path), enc, eol, cx);
                        e.capture_external_base(&text);
                    }
                    Err(err) => {
                        let msg = format!("打开失败：{err}");
                        e.save_error = Some(msg.clone());
                        e.show_toast(msg, ToastKind::Error, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn install_document(
        &mut self,
        doc: Document,
        path: Option<PathBuf>,
        enc: antheia_io::Encoding,
        eol: antheia_io::Eol,
        cx: &mut Context<Self>,
    ) {
        self.document_epoch += 1;
        self.source_selecting = false;
        self.media = crate::media::MediaState::default();
        self.inline_math = crate::inline_math::InlineMathState::default();
        let params = self.doc.params();
        self.doc = doc;
        self.doc.set_params(params);
        self.doc
            .set_show_all_markers(self.view_mode == ViewMode::Source);
        self.doc.set_read_only(matches!(self.view_mode, ViewMode::Read | ViewMode::Split));
        self.source_scroll = gpui::UniformListScrollHandle::new();
        self.encoding = enc;
        self.eol = eol;
        // `> [!NOTE]-` 默认收起（Obsidian 语法）：装文档时按解析标志
        // 播种**一次**。同时清掉上一个文档的折叠下标 —— 下标是「顶层块
        // 下标」，跨文档无意义；切标签的路径在 tabs.rs 清，这里兜住
        // 「同标签内打开新文件」的路径。用户展开后集合里就没有它了，
        // 编辑不会把已展开的块重新收起。
        let folded: Vec<usize> = self
            .doc
            .block_doc()
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| b.callout_fold)
            .map(|(i, _)| i)
            .collect();
        self.collapsed_callouts.clear();
        self.collapsed_callouts.extend(folded);
        self.sync_collapsed_callouts();
        self.doc.set_selection_raw(antheia_doc::Selection::caret(0));
        self.path = path;
        self.dirty = false;
        self.external_stamp = self.path.as_ref().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        self.external_warning = false;
        // **阅读位置记忆**：先取旧条目 —— 下面的 update_recent 会以
        // cursor=0 重写它，顺序反了位置就丢了。
        let previous_position = self.path.as_ref().and_then(|p| {
            let key = p.to_string_lossy().to_string();
            self.settings
                .recent
                .iter()
                .find(|r| r.path == key)
                .map(|r| (r.cursor, r.scroll))
        });
        if let Some(p) = &self.path {
            // touch_recent 保留条目里已记录的位置（下面马上用它恢复），
            // 而不是抹成 (0,0) —— 只读不写就关掉的话，位置不该丢。
            crate::session::touch_recent(&mut self.settings, p);
            crate::session::save(&self.settings);
        }
        crate::session::clear_recovery(self.recovery_slot);
        // 换了文件，滚动位置与旧文档的行不再对应
        self.scroll.set_offset(gpui::point(px(0.0), px(0.0)));
        // 大纲钉住的是旧文档的下标，一并作废
        self.outline_pin = None;
        // 光标也一样：旧坐标在新文档里没有意义，下一帧直接落位，
        // 别让它从上一份文档的位置滑过来。
        self.caret_snap_pending = true;
        // **阅读位置记忆**：有的话就回到原处 —— 隔天续写不丢位置。
        // update_recent 存的 scroll 是 gpui 的原始 offset（负数平移量）。
        if let Some((cursor, scroll)) = previous_position {
            let at = cursor.min(self.doc.len());
            self.doc
                .set_selection_raw(Selection::caret(self.doc.snap_offset(at)));
            self.scroll.set_offset(gpui::point(px(0.0), px(scroll)));
            self.caret_snap_pending = true;
        }
        // **项目搜索的跳转必须排在阅读位置记忆之后**：上面那段会把光标
        // 放回上次关闭时的位置，若先跳转就会被它覆盖 ——
        // 症状是「点了搜索结果，文件开了但光标没到那一行」。
        if let Some(line) = self.pending_goto_line.take() {
            self.goto_line(line, cx);
        }
        self.refresh_sidebar();
        // 大纲初始折叠（BACKLOG 大纲项的「自动」一半）：打开文档时把
        // 非祖先节收起，只留 active（第一节）的祖先链展开。只播种一次
        // —— 之后用户手动折叠/展开不被滚动跟随打扰。
        self.seed_outline_autocollapse();
        self.marked = None;
        self.marked_text = None;
        self.marked_cursor = None;
        // 清会话内列宽缓存，并装载磁盘上为**这份**文档存过的列宽
        //（BACKLOG F-05）；`self.path` 在上面已经换成新文档的了。
        self.reset_table_widths();
        // 换文档：旧文档里那一格的字节区间在新文档里毫无意义。
        self.table_focus = None;
        // 裁剪的是旧文档的图：模式整个作废。
        self.image_crop = None;
        // base 快照属于**上一份文档**；open_path 装完新文档后会立刻重设。
        self.external_base = None;
        self.pending_conflict_resolution = false;
        self.rows.clear();
        self.save_error = None;
        self.autosave_task = None;
        self.search.revision = u64::MAX;
        self.refresh_search(cx);
        self.schedule_syntax(cx);
        self.reset_caret_blink();
        self.ensure_external_watch(cx);
        cx.notify();
    }

    /// 停掉外部修改侦测。
    ///
    /// 不直接 drop：`Task` 与 `FileWatcher`（内含后台线程 `JoinHandle`）
    /// 的 drop 都会**同步等待**，而此刻持有 `&mut self` 时那个 ticker
    /// 任务正等我们让出 `&mut self` —— 直接 drop 就是死锁。
    /// 挪进 `pending_watch_teardown`，由调用方在借用结束后释放。
    pub(crate) fn stop_external_watch(&mut self) {
        // 1. 告诉 ticker “下次醒来就别干了”。它会在 ≤100ms 内自己
        //    break，那时任务才真正结束。
        if let Some(flag) = self.external_cancel.as_ref() {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.external_cancel = None;
        // 2. **不能在这里 drop `external_task`**。
        //
        // `Task` 的 drop 会同步等待任务结束；而那个任务正可能卡在
        // `this.update(cx, ...)` 上等 `&mut Editor` —— 而此刻就是我们持有它。
        // 互相等，就是真机上的「Ctrl+N 未响应」。
        // 任务句柄留在原位，等它自己 break 后成为一个已完成的
        // Task；再新建时旧句柄被覆盖 drop —— 那时它已经结束，不会再等。
        //
        // 3. watcher 可以直接挪走：它的后台线程不碰
        //    `&mut Editor`，join 不会和我们互相等。
        if let Some(w) = self.external_watch.take() {
            self.pending_watch_teardown.push(w);
        }
    }

    /// 开始盯住当前文件的**外部**改动。
    ///
    /// 换成事件驱动后，这里只做两件事：建一个 watcher、起一个
    /// 大概每 100ms 醒一次去 `try_recv` 的轻任务。
    ///
    /// 那个 ticker 依然是个定时器，但它**不摸磁盘** —— 只是取一次
    /// 内存里的 channel。真正的等待在后台线程里阻塞着，所以空闲时
    /// CPU 占用是零；这也与「滚轮/光标闪烁用 ticker 排帧」是同一套
    /// 做法（gpui 里没有别的方式把外部线程的事件送进 UI）。
    ///
    /// ## ⚠️ 绝不能在这函数里 drop 旧任务 / 旧 watcher（死锁）
    ///
    /// `external_task` 是 `cx.spawn` 出来的 **`Task`**，`external_watch`
    /// 持有 `FileWatcher`，后者内含后台线程的 `JoinHandle`。**两者的
    /// drop 都会同步等待对方退出**。
    ///
    /// 而我们此刻**正持有 `&mut Editor`**，那个 ticker 任务每 100ms 调
    /// `this.update(cx, |e, cx| ...)` —— 它要的也是 `&mut Editor`。
    /// 在持有 `&mut self` 的地方 drop 任务，就是：
    ///
    /// > 我等它退出 → 它等我让出 `&mut self` → 我永远不放手
    ///
    /// 真机表现是 **Ctrl+N 直接未响应**（新标签没有 path，正好走到
    /// 「停掉旧 watcher」这条分支）。单测抓不到：测试里 `path` 是
    /// `None`、从没起过 watcher，根本走不到这里。
    ///
    /// 所以待停的东西一律 `take()` 到局部变量，由**调用方**在放下
    /// `&mut self` 之后再 drop（见 `Editor::retire_watcher_resources`）。
    pub(super) fn ensure_external_watch(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            // 没保存过的文档没有磁盘对应物，不需要侦测。
            // 必须停掉 watcher：留着它就会继续盯上一个文件，
            // 「新建文档」之后还会弹出旧文件的改动提示。
            //
            // 但**不能在这里 drop** —— 见上面的死锁说明。
            self.stop_external_watch();
            return;
        };
        // 已经在盯同一个文件就不重建（重建会丢事件）
        if self
            .external_watch
            .as_ref()
            .is_some_and(|w| w.path() == path)
            && self.external_task.is_some()
        {
            return;
        }
        // 换文件：同样把旧的挪走，交给调用方 drop
        self.stop_external_watch();
        match antheia_io::FileWatcher::watch(&path) {
            Ok(w) => self.external_watch = Some(w),
            Err(e) => {
                // 侦测起不来不该影响编辑 —— 只是失去了「外部改动」提示
                eprintln!("外部修改侦测不可用：{e}");
                self.external_watch = None;
            }
        }
        if self.external_watch.is_none() {
            // 同样不能 drop：用取消标志让 ticker 自己退出
            if let Some(flag) = self.external_cancel.take() {
                flag.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            return;
        }
        // 取消标志：停 ticker 靠它而**不是 drop Task**（见下面的死锁说明）
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.external_cancel = Some(cancel.clone());
        self.external_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
            // 先看取消标志：下一步 `update` 要拿 `&mut Editor`，
            // 而取消方恰好持有它。已经要停就别去抢了。
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            let alive = this
                .update(cx, |e, cx| {
                    if e.external_watch.is_none() {
                        return false; // 被停掉了，收摊
                    }
                    // 只取内存 channel，**不碰磁盘**
                    let Some(change) = e
                        .external_watch
                        .as_ref()
                        .and_then(antheia_io::FileWatcher::try_recv)
                    else {
                        return true;
                    };
                    // 我们自己刚保存也会产生事件。用时间戳判断：
                    // 不比自己记录的更新就忽略，否则每次 Ctrl+S
                    // 都会弹一次「文件被外部修改」。
                    let newer = match (change.modified, e.external_stamp) {
                        (Some(new), Some(old)) => new > old,
                        // 没有基准时间的（刚打开）不当作外部改动
                        _ => false,
                    };
                    if !newer {
                        return true;
                    }
                    if e.dirty {
                        e.external_warning = true;
                    } else {
                        // 没未保存改动 → 直接重新加载，用户切回来就是新内容
                        e.open_path(change.path.clone(), cx);
                        return true;
                    }
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !alive {
                break;
            }
        }));
    }

    /// PERF-04：导出快照一次取齐（路线图 2.2 的 `ExportSnapshot`）——
    /// 全文、AST、主题、图片路径基准、输出文件名。之后的后台生成
    /// 只读这份快照，**不再触碰可变的 Editor**。
    ///
    /// 在 UI 线程上取的成本：一次全文 String 拷贝 + AST 深克隆。
    /// 20k 行 / 600KB 实测见 `export.rs` 的 `export_snapshot_cost` 测试
    /// （毫秒级，远低于一帧预算）。
    pub(crate) fn export_snapshot(&self, pdf: bool) -> crate::export::ExportSnapshot {
        let base_dir = self
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .unwrap_or(std::path::Path::new("."))
            .to_path_buf();
        let stem = self
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .unwrap_or("untitled");
        let ext = if pdf { "pdf" } else { "html" };
        crate::export::ExportSnapshot {
            source: self.doc.text(),
            doc: self.doc.block_doc().clone(),
            name: format!("{stem}.{ext}"),
            theme: self.theme.clone(),
            base_dir,
            // F-08：页眉页脚模板跟着设置走
            chrome: crate::export::PdfChrome {
                header: self.settings.pdf_header.clone(),
                footer: self.settings.pdf_footer.clone(),
            },
        }
    }

    pub(crate) fn export_file(&mut self, pdf: bool, cx: &mut Context<Self>) {
        if self.file_prompt {
            return;
        }
        self.file_prompt = true;
        let epoch = self.document_epoch;
        // 快照在**打开对话框的那一刻**取齐：弹窗期间内容可能继续变，
        // 但导出的应是用户点「导出」那一刻看到的文档。
        let snapshot = self.export_snapshot(pdf);
        let dir = snapshot.base_dir.as_path();
        let dialog = cx.prompt_for_new_path(dir, Some(&snapshot.name));
        cx.spawn(async move |this, cx| {
            let result = dialog.await;
            this.update(cx, |e, cx| {
                e.file_prompt = false;
                if e.document_epoch != epoch {
                    return;
                }
                let Ok(Ok(Some(path))) = result else { return; };
                // 公式 / Mermaid 渲染、字体解析、断行全在后台 ——
                // 导出卡的是「等结果」，不该卡住输入。图片解码同理
                // （一张 4000px 的照片要几百毫秒）。
                let task = cx.background_executor().spawn(async move {
                    let data = if pdf {
                        crate::export::pdf_from_doc(
                            &snapshot.source,
                            &snapshot.doc,
                            &snapshot.name,
                            &snapshot.theme,
                            &snapshot.base_dir,
                            &snapshot.chrome,
                        )
                    } else {
                        crate::export::html_from_doc(
                            &snapshot.doc,
                            &snapshot.source,
                            &snapshot.name,
                            &snapshot.theme,
                            &snapshot.base_dir,
                        )
                        .into_bytes()
                    };
                    std::fs::write(path, data).map_err(|err| err.to_string())
                });
                cx.spawn(async move |this, cx| {
                    if let Err(err) = task.await {
                        this.update(cx, |e, cx| {
                            let msg = format!("导出失败：{err}");
                            e.save_error = Some(msg.clone());
                            e.show_toast(msg, ToastKind::Error, cx);
                        })
                        .ok();
                    }
                })
                .detach();
            })
            .ok();
        })
        .detach();
    }

    /// 点恢复横幅：把崩溃前的草稿装回来。
    ///
    /// 自己槽位的草稿装进**当前标签**（A3 以来的原语义）；其它窗口槽位
    /// 里剩下的草稿（F-03：多窗口崩溃后重启只会回来一个窗口，另外几份
    /// 困在各自槽位文件里）逐份**开成新标签**，有路径的挂回原路径并标
    /// 脏 —— 用户一存就写回原文件。全部恢复后各槽位文件清掉。
    ///
    /// ## 顺序是硬要求
    ///
    /// 必须先装自己的、再开别家的：装别家要 `new_tab`，装完活动标签
    /// 停在最后一份别家草稿上 —— 这时再装自己的就会**灌进别家那个
    /// 标签**，把刚恢复的内容整个顶掉，而它的槽位文件已经清了，
    /// 那份草稿就真丢了。最后把视图停在自己草稿上（没有就停在
    /// 第一份别家草稿），别让用户落在不相干的标签上。
    pub(crate) fn restore_recovery(&mut self, cx: &mut Context<Self>) {
        let own = crate::session::read_recovery(self.recovery_slot);
        if let Some(recovery) = own.clone() {
            self.install_draft(recovery, cx);
        }
        let mut first_orphan_tab = None;
        for slot in crate::session::recoverable_slots() {
            if slot == self.recovery_slot {
                continue;
            }
            let Some(recovery) = crate::session::read_recovery(slot) else {
                continue;
            };
            self.new_tab(cx);
            if first_orphan_tab.is_none() {
                first_orphan_tab = Some(self.active_tab);
            }
            self.install_draft(recovery, cx);
            crate::session::clear_recovery(slot);
        }
        let landing = if own.is_some() {
            Some(0)
        } else {
            first_orphan_tab
        };
        if let Some(idx) = landing {
            self.switch_tab(idx, cx);
        }
        self.orphan_drafts = 0;
        self.recovery_available = false;
        cx.notify();
    }

    /// 把一份恢复快照装进当前标签：内容、光标、路径，并标脏。
    fn install_draft(&mut self, recovery: crate::session::Recovery, cx: &mut Context<Self>) {
        let mut doc = Document::new(&recovery.text, self.doc.params());
        doc.set_selection_raw(Selection::caret(recovery.cursor.min(doc.len())));
        // 恢复快照存的是内存规范形（LF），行尾按新建文档处理。
        self.install_document(
            doc,
            recovery.path.map(PathBuf::from),
            antheia_io::Encoding::Utf8,
            antheia_io::Eol::Lf,
            cx,
        );
        // `install_document` 会把光标重置到 0，或者套上最近文件里的
        // 旧位置 —— 那份记录比崩溃快照旧，光标以快照里的为准。
        self.doc
            .set_selection_raw(Selection::caret(recovery.cursor.min(self.doc.len())));
        self.dirty = true;
    }

    /// 保存。用 `write_atomic`（先写临时文件再 rename），免得写到一半崩了
    /// 把原文件弄成半截的。
    ///
    /// ## 为什么必须异步
    ///
    /// `write_atomic` 里有 `sync_all()`，也就是 fsync —— 它要等磁盘真的
    /// 把数据刷下去。原来这一步是在自动保存的定时器里**同步**跑的，
    /// 于是每次停止输入 1.2 秒后，UI 线程就要卡住几十到几百毫秒等磁盘：
    /// 症状正是「不输入的时候突然卡住，连退格都没反应」。文档越大、
    /// 磁盘越慢（机械盘、网络盘、开着杀毒扫描）越明显。
    ///
    /// UI 线程只取 Rope 快照，文本转换、编码、写盘与 fsync 都在后台。
    /// **动效与手感不该为 I/O 让路 —— 该让路的是 I/O。**
    /// 保存。**没有文件路径时自动转到「另存为」**。
    ///
    /// 这是「保存按钮」唯一该走的入口，也是 Ctrl+S 走的入口 ——
    /// 两处各写一遍 `if path.is_none()` 迟早有一处忘记，而忘记的那一处
    /// 表现是「点了保存什么也没发生」，用户只会以为软件坏了。
    ///
    /// ## 什么时候弹系统对话框
    ///
    /// * 文档**还没有路径**（新建、或从空白启动）→ 弹「另存为」
    /// * 文档**有路径但没保存过**（`dirty`，比如刚恢复的自动保存内容）
    ///   → 仍然直接写回原文件，这是用户对「保存」的预期，不该再问一次
    /// * 文档有路径 → 直接写回原文件
    ///
    /// 换句话说：**只有「存到哪里还不知道」时才问**。
    pub(crate) fn save_or_prompt(&mut self, cx: &mut Context<Self>) {
        if self.path.is_none() {
            self.save_as(cx);
        } else {
            self.save(cx);
        }
    }

    /// 关窗口时选了「保存全部」：把每个脏标签依次存掉，全部完成后关窗口。
    ///
    /// 为什么不能一次性存：文档实体只在**活动标签**上有一份真值
    /// （非活动标签存的是交换占位符 + 快照字段），保存必须走
    /// `switch_tab` 把真文档换到 `self.doc` 上。
    ///
    /// 为什么要串起来而不是并发：`save()` 是异步的（写盘 + fsync 在后台），
    /// 同时发起多个会同时改 `self.path` / `self.dirty` 这些单文档状态。
    /// 这里按顺序一个个来：存完一个由保存回调触发下一个，最后关窗。
    ///
    /// 有未命名标签（`path == None`）时**没法自动存** —— 那需要用户选
    /// 路径。这种情况退回提示：让用户先给那份草稿选个位置。
    fn save_all_then_close(
        &mut self,
        window: gpui::AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        let dirty: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(i, tab)| {
                if *i == self.active_tab {
                    self.dirty
                } else {
                    tab.dirty
                }
            })
            .map(|(i, _)| i)
            .collect();
        if dirty.is_empty() {
            self.perform_file_action(FileAction::Close(window), cx);
            return;
        }
        // 未命名草稿：路径得由用户选，自动保存做不了
        let untitled: Vec<usize> = dirty
            .iter()
            .copied()
            .filter(|&i| {
                let path = if i == self.active_tab {
                    self.path.as_ref()
                } else {
                    self.tabs[i].path.as_ref()
                };
                path.is_none()
            })
            .collect();
        if !untitled.is_empty() {
            self.show_toast(
                "有未命名的新文档，请先另存为再关闭窗口",
                ToastKind::Info,
                cx,
            );
            return;
        }
        // 按顺序存：切到第一个脏标签，存完由回调继续
        self.pending_close_window = Some(window);
        self.save_next_dirty_tab(dirty, cx);
    }

    /// 依次保存 `queue` 里的标签；存完最后一个就关窗口。
    ///
    /// 由 `save_all_then_close` 与保存成功的回调共同驱动 —— 后者
    /// 检查 `pending_close_window` 还在，就取下一个继续。
    fn save_next_dirty_tab(&mut self, mut queue: Vec<usize>, cx: &mut Context<Self>) {
        while let Some(idx) = queue.first().copied() {
            let is_dirty = if idx == self.active_tab {
                self.dirty
            } else {
                self.tabs.get(idx).is_some_and(|t| t.dirty)
            };
            if !is_dirty {
                queue.remove(0);
                continue;
            }
            if idx != self.active_tab {
                self.switch_tab(idx, cx);
            }
            self.pending_save_queue = queue[1..].to_vec();
            self.save(cx);
            return;
        }
        // 队列清空：所有脏标签都存完了，关窗口
        if let Some(window) = self.pending_close_window.take() {
            self.perform_file_action(FileAction::Close(window), cx);
        }
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            // 未命名文档由快捷键入口发起另存为。
            return;
        };
        if self.saving {
            // 上一次还没写完。这里直接返回：`dirty` 还是 true，
            // 当前保存完成后会为剩余改动安排下一次保存。
            return;
        }
        // ── 写之前先看盘上有没有别人改过（BACKLOG A2）──
        //
        // 早先只有**检测侧**在用 `external_stamp`（`files.rs:503` 的文件监听），
        // 写入侧完全不比对。于是：用户在外面改了文件 → 我们这边还没收到
        // 监听事件（或者用户根本就是自动保存在几秒后就触发）→ 直接把外部
        // 改动覆盖掉，而且**没有任何提示**。这是整份清单里最恶劣的一条，
        // 因为它悄悄毁掉别人（或别的编辑器）写的内容。
        //
        // 判据与检测侧一致：磁盘 mtime 比基准新就是外部改过。
        // 命中就中止本次保存并点亮横幅，等用户选「重新加载」还是「覆盖」。
        if let Some(now) = Self::disk_changed_since(&path, self.external_stamp) {
            self.external_stamp = Some(now);
            if !self.external_warning {
                self.external_warning = true;
                cx.notify();
            }
            return;
        }
        let rope = self.doc.rope().clone();
        // 记下这次要存的是**哪一版**：写盘期间用户可能又敲了几个字，
        // 那种情况下不能把 `dirty` 清掉 —— 否则那几个字永远存不下去。
        let revision = self.doc.revision();
        let epoch = self.document_epoch;
        let encoding = self.encoding;
        let eol = self.eol;
        self.saving = true;
        self.save_error = None;
        let write = cx.background_executor().spawn(async move {
            let text = rope.to_string();
            // 只有写盘的字节还原行尾。回传给 base 快照 / 三路合并的 text
            // 保持 LF 规范形，否则磁盘版本会被判成与缓冲全文不同。
            let disk = eol.apply(&text);
            let result = antheia_io::write_atomic_encoded(&path, &disk, encoding);
            // 写入的正文带回给 base 快照（F-06）：保存成功 = 我们知道的
            // 文件内容与磁盘一致，这正是三路合并需要的祖先版本。
            (result, text)
        });
        cx.spawn(async move |this, cx| {
            let result = write.await;
            this.update(cx, |e, cx| {
                e.saving = false;
                if e.document_epoch != epoch {
                    cx.notify();
                    return;
                }
                match result {
                    (Ok(()), text) => {
                        // 只有「写下去的就是当前内容」才算干净
                        if e.doc.revision() == revision {
                            e.dirty = false;
                            e.since_edit_ms = 0;
                            e.capture_external_base(&text);
                            e.pending_conflict_resolution = false;
                            e.external_stamp = e.path.as_ref().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
                            // 标签条上的名字/脏标记跟着更新（BACKLOG S5）：
                            // 「另存为」换了文件名、或者刚保存让脏点消失，
                            // 都只有这里知道。
                            e.sync_active_tab_meta();
                            crate::session::clear_recovery(e.recovery_slot);
                            if let Some(p) = e.path.clone() {
                                crate::session::update_recent(&mut e.settings, &p, e.doc.selection().head, f32::from(e.scroll.offset().y));
                                e.settings.autosave = e.autosave;
                                e.settings.sidebar = e.sidebar;
                                crate::session::save(&e.settings);
                            }
                        }
                        e.save_error = None;
                        if e.dirty {
                            if e.pending_file_action.is_some() {
                                e.save(cx);
                            } else {
                                e.ensure_autosave_timer(cx);
                            }
                        } else if let Some(action) = e.pending_file_action.take() {
                            e.perform_file_action(action, cx);
                        } else if let Some(idx) = e.pending_close_tab.take() {
                            // 关标签时选了「保存」：存完才真的关掉。
                            e.remember_reading_position();
                            e.close_tab(idx, cx);
                        } else if !e.pending_save_queue.is_empty() {
                            // 关窗口选了「保存全部」：继续存下一个。
                            let queue = std::mem::take(&mut e.pending_save_queue);
                            e.save_next_dirty_tab(queue, cx);
                        } else if e.pending_close_window.is_some() {
                            // 队列已空（上一个就是最后一个）→ 关窗口
                            e.save_next_dirty_tab(Vec::new(), cx);
                        }
                    }
                    // 存失败必须让用户看见 —— 静默失败等于丢数据。
                    // 原来只把标题栏图标变红 + 悬停才看到原因，问题是
                    // 用户不会特意去悬停它，于是失败就这么过去了。
                    // 现在弹一条**不会自动消失**的 toast。
                    (Err(err), _) => {
                        let why = format!("{err}");
                        e.save_error = Some(why.clone());
                        e.pending_file_action = None;
                        e.show_toast(format!("保存失败：{why}"), ToastKind::Error, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 盘上那个文件是不是在我们上次记录之后被别处改过。
    ///
    /// 抽成独立函数（而不是内联在 `save` 里）是为了能直接测：这是
    /// 「无声覆盖别人的改动」那道闸，判错了会毁数据，值得单独钉住。
    ///
    /// 判据与文件监听侧（见 `watch` 分支）保持一致：
    ///
    /// - 没有基准时间（刚打开、还没成功存过）→ **不算**被改过。
    ///   宁可漏一次提示，也不能在首次保存时误报「文件被外部修改」。
    /// - 取不到 mtime（文件被删了、权限问题）→ 不算被改过，
    ///   交给真正写盘那一步去报错。
    /// - 盘上更新 → 算被改过，返回新的时间戳。
    // ── 外部冲突三路合并（F-06）────────────────────────

    /// 记录 base 快照（≤8MiB 才记，见字段注释）。
    pub(crate) fn capture_external_base(&mut self, text: &str) {
        self.external_base = if text.len() <= 8 * 1024 * 1024 {
            Some(std::sync::Arc::from(text))
        } else {
            None
        };
    }

    /// 横幅上的「尝试合并」：base + 当前缓冲 + 磁盘内容做三路合并。
    ///
    /// 合并在后台跑（读盘 + diff），回来后整体替换缓冲内容 —— 走
    /// `doc.replace`，**撤销一次就能回到合并前**，试错零成本。
    ///
    /// - 零冲突：直接采纳，base 更新为合并结果（后续外部改动可继续合并）
    /// - 有冲突：冲突块以 Git 风格标记写进缓冲，**挂起自动保存**
    ///   （防止标记被自动写进磁盘），等用户改完显式保存
    pub(crate) fn try_merge_external(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let Some(base) = self.external_base.clone() else {
            return;
        };
        let epoch = self.document_epoch;
        let ours = self.doc.text();
        let read = cx.background_executor().spawn(async move {
            let theirs = antheia_io::read_text(&path).map(|(t, _, _)| t);
            (theirs, base, ours)
        });
        cx.spawn(async move |this, cx| {
            let (theirs, base, ours) = read.await;
            this.update(cx, |e, cx| {
                if e.document_epoch != epoch {
                    return;
                }
                let Ok(theirs) = theirs else {
                    e.show_toast("合并失败：读取磁盘文件出错", ToastKind::Error, cx);
                    return;
                };
                let merged = crate::merge::diff3(&base, &ours, &theirs);
                if merged.text == ours {
                    // 合并结果与本地一致（外部改动全被本地包含）：什么都不
                    // 用改，只需对齐基准 —— 让写前比对通过，用户可以直接存。
                    e.external_warning = false;
                    e.external_stamp = e
                        .path
                        .as_ref()
                        .and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
                    e.show_toast("外部改动已包含在当前内容里，无需合并", ToastKind::Info, cx);
                    cx.notify();
                    return;
                }
                let conflicts = merged.conflicts;
                e.doc.replace(0, e.doc.len(), &merged.text);
                e.after_edit(cx);
                e.external_warning = false;
                // 对齐基准：写前比对通过。合并后的内容是「已知磁盘状态 +
                // 本地改动」，用户显式保存时写下去是安全的。
                e.external_stamp = e
                    .path
                    .as_ref()
                    .and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
                if conflicts == 0 {
                    e.capture_external_base(&merged.text);
                    e.show_toast("已合并外部修改（无冲突）", ToastKind::Success, cx);
                } else {
                    // 有冲突：base 作废（缓冲已不再是任何一方的纯版本），
                    // 自动保存挂起等显式保存。
                    e.external_base = None;
                    e.pending_conflict_resolution = true;
                    e.show_toast(
                        format!("已合并，{conflicts} 处冲突需要手工解决（自动保存已暂停）"),
                        ToastKind::Error,
                        cx,
                    );
                }
                e.caret_snap_pending = true;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn disk_changed_since(
        path: &std::path::Path,
        stamp: Option<std::time::SystemTime>,
    ) -> Option<std::time::SystemTime> {
        let old = stamp?;
        let now = std::fs::metadata(path).ok()?.modified().ok()?;
        (now > old).then_some(now)
    }
}

#[cfg(test)]
mod external_write_tests {
    use super::{Editor, rename_destination};

    fn temp_file(tag: &str, body: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("antheia-ext-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("doc.md");
        std::fs::write(&path, body).unwrap();
        path
    }

    fn cleanup(path: &std::path::Path) {
        let _ = std::fs::remove_file(path);
        if let Some(d) = path.parent() {
            let _ = std::fs::remove_dir(d);
        }
    }

    #[test]
    fn rename_destination_keeps_original_extension_and_dotted_stems() {
        assert_eq!(
            rename_destination(std::path::Path::new("notes/2026.11.md"), "2027.03"),
            std::path::PathBuf::from("notes/2027.03.md")
        );
        assert_eq!(
            rename_destination(std::path::Path::new("notes/v1.2.markdown"), "v2.0.txt"),
            std::path::PathBuf::from("notes/v2.0.txt.markdown")
        );
        assert_eq!(
            rename_destination(std::path::Path::new("notes/README"), "CONTRIBUTING"),
            std::path::PathBuf::from("notes/CONTRIBUTING")
        );
    }

    /// 盘上比基准新 → 判为「被别人改过」，返回新的时间戳。
    #[test]
    fn a_newer_file_on_disk_counts_as_an_external_change() {
        let path = temp_file("a", "新内容");
        let now = std::fs::metadata(&path).unwrap().modified().unwrap();
        let old = now - std::time::Duration::from_secs(5);
        assert_eq!(Editor::disk_changed_since(&path, Some(old)), Some(now));
        cleanup(&path);
    }

    /// 没有基准时间 → 首次保存不能被误判成「被外部改过」。
    #[test]
    fn a_missing_baseline_never_counts_as_a_change() {
        let path = temp_file("b", "内容");
        assert_eq!(Editor::disk_changed_since(&path, None), None);
        cleanup(&path);
    }

    /// 盘上和基准一样新（就是我们自己刚存的）→ 不算被改过，
    /// 否则每次 Ctrl+S 之后都会弹一次「文件被外部修改」。
    #[test]
    fn saving_ourselves_does_not_look_like_an_external_change() {
        let path = temp_file("c", "内容");
        let now = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(Editor::disk_changed_since(&path, Some(now)), None);
        cleanup(&path);
    }
}

impl Editor {
    /// 打开一个文件夹作为工作区（BACKLOG S6）。
    ///
    /// 打开之后：
    ///
    /// * 侧栏「文件」tab 变成**树**，列出整棵目录树里的 Markdown；
    /// * 项目搜索改为**递归**扫整棵树；
    /// * Ctrl+P 快速打开也扫整棵树。
    ///
    /// 不改变当前打开的文档 —— 「打开文件夹」是**加一个浏览范围**，
    /// 不是「切换工作目录并把当前文档关掉」。用户经常是「我正在写 A，
    /// 顺手把整个笔记库挂上」。
    pub(crate) fn open_workspace(&mut self, root: std::path::PathBuf, cx: &mut Context<Self>) {
        if !root.is_dir() {
            self.show_toast(
                format!("不是文件夹：{}", root.display()),
                ToastKind::Error,
                cx,
            );
            return;
        }
        self.workspace_root = Some(root.clone());
        self.collapsed_dirs.clear();
        self.sidebar_tab = SidebarTab::Files;
        self.sidebar_cursor = None;
        self.refresh_sidebar();
        self.sidebar = true;
        // 真的一个 Markdown 都没有时要说清楚，否则用户看到一片空白
        // 会以为「打开失败了」
        if self.files.is_empty() {
            self.show_toast(
                "这个文件夹里没有 Markdown 文件",
                ToastKind::Info,
                cx,
            );
        } else {
            let n = self.files.len();
            self.show_toast(format!("已打开 {n} 个文档"), ToastKind::Info, cx);
        }
        cx.notify();
    }

    /// 收起工作区，回到「只看当前文档同目录」的行为。
    pub(crate) fn close_workspace(&mut self, cx: &mut Context<Self>) {
        if self.workspace_root.take().is_none() {
            return;
        }
        self.collapsed_dirs.clear();
        self.sidebar_cursor = None;
        self.refresh_sidebar();
        cx.notify();
    }

    /// 弹系统对话框让用户挑一个文件夹并打开。
    pub(crate) fn prompt_open_folder(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("打开文件夹".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return; // 取消
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |e, cx| e.open_workspace(dir, cx)).ok();
        })
        .detach();
    }
}
