//! 打开文档：读盘、安装进编辑器，外部改动监视的启停。

use super::*;

impl Editor {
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
        // 新建 / 打开 / 恢复：从此是一份打开着的文档（哪怕是空的）。
        self.no_document = false;
        self.file_rename = None;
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
        // 下标」，跨文档无意义；切标签的路径在 tabs/switching.rs 清，这里兜住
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
        // 标签快照跟上新身份：否则在当前标签里打开文件后，标签条和
        // 关闭确认里仍是「未命名 N」。
        self.sync_active_tab_meta();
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
        self.vertical_goal = None;
        // **阅读位置记忆**：有的话就回到原处 —— 隔天续写不丢位置。
        // update_recent 存的 scroll 是 gpui 的原始 offset（负数平移量）。
        if let Some((cursor, scroll)) = previous_position {
            let at = cursor.min(self.doc.len());
            self.doc
                .set_selection_raw(Selection::caret(self.doc.snap_offset(at)));
            self.scroll.set_offset(gpui::point(px(0.0), px(scroll)));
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
    pub(crate) fn ensure_external_watch(&mut self, cx: &mut Context<Self>) {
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
}
