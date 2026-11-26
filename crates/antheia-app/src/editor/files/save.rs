//! 保存：单文档 / 全部保存后关闭、写前外部改动比对与合并。

use super::*;

impl Editor {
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
    pub(crate) fn save_all_then_close(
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
                ToastKind::Warning,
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
                cx.notify();

            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn disk_changed_since(
        path: &std::path::Path,
        stamp: Option<std::time::SystemTime>,
    ) -> Option<std::time::SystemTime> {
        let old = stamp?;
        let now = std::fs::metadata(path).ok()?.modified().ok()?;
        (now > old).then_some(now)
    }
}
