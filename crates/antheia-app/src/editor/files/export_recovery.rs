//! 导出（后台快照）与崩溃恢复草稿的还原。

use super::*;

impl Editor {
    /// PERF-04：导出快照一次取齐（路线图 2.2 的 `ExportSnapshot`）——
    /// 全文、AST、主题、图片路径基准、输出文件名。之后的后台生成
    /// 只读这份快照，**不再触碰可变的 Editor**。
    ///
    /// 在 UI 线程上取的成本：一次全文 String 拷贝 + AST 深克隆。
    /// 20k 行 / 600KB 实测见 `export/tests/mod.rs` 的 `export_snapshot_cost` 测试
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
}
