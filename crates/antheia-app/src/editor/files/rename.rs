//! 侧栏内联重命名与删除（含撤销删除）。

use super::*;

impl Editor {
    pub(crate) fn start_rename(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let full_name = self.settings.show_file_extensions;
        let (text, selected) = rename_seed(&path, full_name);
        let theme = self.theme.clone();
        let field = cx.new(|cx| {
            let mut f = TextField::inline(cx);
            f.set_text(text, cx);
            f.select(selected, cx);
            f.color = crate::theme_bridge::hsla(theme.text);
            f.background = crate::theme_bridge::hsla(theme.bg);
            f
        });
        let focus = field.read(cx).focus.clone();
        // 失焦 = 确认（Typora / 资源管理器的习惯）；焦点已经去了别处，不抢回来。
        let blur = cx.on_blur(&focus, window, |editor, window, cx| {
            editor.commit_rename(false, window, cx);
        });
        self.file_rename = Some(FileRename { path, field, full_name, _blur: blur });
        focus.focus(window);
        cx.notify();
    }

    /// 取消重命名（Esc）：焦点还给侧栏。
    pub(crate) fn finish_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.file_rename = None;
        self.sidebar_focus.focus(window);
        cx.notify();
    }

    /// 确认重命名（Enter / 失焦 / 点别处）。失败（重名、非法字符）时提示条
    /// 已经说明原因；`refocus` 为假时输入框不再保留 —— 用户已经离开了。
    pub(crate) fn commit_rename(&mut self, refocus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_rename.is_none() {
            return;
        }
        self.confirm_rename(refocus, window, cx);
        if !refocus && self.file_rename.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn confirm_rename(&mut self, refocus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.file_rename.as_ref() else {
            return;
        };
        let target = rename.path.clone();
        let full_name = rename.full_name;
        let new_stem = rename.field.read(cx).text.trim().to_string();
        if new_stem.is_empty() {
            return;
        }
        if new_stem == "." || new_stem == ".." || new_stem.contains(['/', '\\', ':']) {
            self.show_toast("文件名不能包含路径", ToastKind::Error, cx);
            return;
        }
        if self.saving {
            self.show_toast("正在保存，请稍后重命名", ToastKind::Warning, cx);
            return;
        }
        let new_path = rename_destination(&target, &new_stem, full_name);
        if new_path == target {
            self.end_rename(refocus, window, cx);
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
                self.end_rename(refocus, window, cx);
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
                cx.notify();
            }
            Err(err) => {
                self.show_toast(format!("重命名失败：{err}"), ToastKind::Error, cx);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn rename_field(&self) -> Option<Entity<TextField>> {
        self.file_rename.as_ref().map(|r| r.field.clone())
    }

    fn end_rename(&mut self, refocus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if refocus {
            self.finish_rename(window, cx);
        } else {
            self.file_rename = None;
            cx.notify();
        }
    }

    /// 删除文件。Windows 进回收站、不再确认；其它平台没有回收站，
    /// 仍先确认。两边都留字节快照，提示条给「撤销」。
    pub(crate) fn delete_file_at(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if cfg!(windows) {
            self.delete_file_now(path, cx);
            return;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &format!("删除 {name}？"),
            None,
            &["删除", "取消"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                this.update(cx, |e, cx| e.delete_file_now(path, cx)).ok();
            }
        })
        .detach();
    }

    /// 删除当前文件时：内存内容保留，路径清空成「未命名」—— 用户还来得及
    /// 另存，比直接清屏温和。
    pub(crate) fn delete_file_now(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) => {
                self.show_toast(format!("删除失败：{err}"), ToastKind::Error, cx);
                return;
            }
        };
        if let Err(err) = crate::opener::trash_file(&path) {
            let msg = format!("删除失败：{err}");
            self.save_error = Some(msg.clone());
            self.show_toast(msg, ToastKind::Error, cx);
            return;
        }
        let identity = path.clone();
        let is_current = self.path.as_ref() == Some(&identity);
        if is_current {
            self.path = None;
            self.dirty = true;
            self.external_stamp = None;
            self.external_warning = false;
            // 文件已经被删了，侦测必须一起停 —— 否则 watcher 还在盯一个不存在的目录
            self.stop_external_watch();
            self.sync_active_tab_meta();
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        self.last_deleted = Some(DeletedFile {
            path,
            bytes,
            current_epoch: is_current.then_some(self.document_epoch),
        });
        self.refresh_sidebar();
        self.sidebar_cursor = self.sidebar_cursor.map(|c| c.min(self.sidebar_item_count().saturating_sub(1)));
        self.show_action_toast(
            format!("已删除 {name}"),
            ToastKind::Success,
            ToastAction { label: "撤销".into(), kind: ToastActionKind::RestoreDeleted },
            cx,
        );
        cx.notify();
    }

    /// 「撤销」删除：把快照写回原路径。原路径已被占用就不覆盖。
    pub(crate) fn restore_deleted(&mut self, cx: &mut Context<Self>) {
        let Some(deleted) = self.last_deleted.take() else {
            return;
        };
        let written = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&deleted.path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, &deleted.bytes));
        if let Err(err) = written {
            self.show_toast(format!("无法恢复：{err}"), ToastKind::Error, cx);
            return;
        }
        if deleted.current_epoch == Some(self.document_epoch) && self.path.is_none() {
            self.path = Some(deleted.path.clone());
            self.sync_active_tab_meta();
            self.ensure_external_watch(cx);
        }
        self.refresh_sidebar();
        cx.notify();
    }
}
