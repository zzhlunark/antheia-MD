//! 文件对话框与待定动作：打开 / 另存、脏文档确认后的动作分派、阅读位置与窗口几何。

use super::*;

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

    pub(crate) fn perform_file_action(&mut self, action: FileAction, cx: &mut Context<Self>) {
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
                        editor.update(cx, |e, _cx| {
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
}
