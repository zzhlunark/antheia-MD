//! 编辑之后：重排 / 滚动跟随 / 自动保存与崩溃恢复调度，行前缀切换。

use super::*;

impl Editor {
    pub(crate) fn after_edit(&mut self, cx: &mut Context<Self>) {
        // PERF-02：记录编辑进入时刻。只记**第一笔**——比帧快的连续
        // 击键共享同一帧呈现，用户感知的延迟从第一笔算起。
        if self.last_edit_instant.is_none() {
            self.last_edit_instant = Some(std::time::Instant::now());
        }
        self.dirty = true;
        // 编辑会让裁剪状态与文档脱钩（段内容变了），退出裁剪模式。
        self.image_crop = None;
        self.collapsed_callouts.clear();
        self.doc.set_collapsed_lines(&[]);
        self.link_hover = None;
        self.no_document = false;

        // 光标位置不在这里算：`prepaint` 按**最新几何**画在真实位置。
        //
        // 光标必须留在可见区里。

        //
        // 之前只有**移动光标**（方向键、点击）才会把它滚进视口，打字不会。
        // 于是在最后一行打字、或一行折行把光标挤到视口下方之后，光标所在
        // 的行不在本帧要画的行里，`paint_caret` 找不到那一行就直接 `return`
        // —— 表现为「光标不见了」，得手动滚一下才回来。
        //
        // 滚动跟随读取本帧上报后的折行与单元格几何，不使用编辑前的字形。
        //
        // **媒体高度必须先于视口补偿恢复**：rebuild 把媒体块的行高重置
        // 成基线（图片的 276px 一类），而 `preserve_view_after_source_edit`
        // 用 `doc.y_of_line` 算补偿 —— 这时编辑点下方的媒体块还没有
        // 恢复高度，补偿就会差出一张图的高度，帧内折行校正又按这个
        // 错位的视口钉锚，用户看到的就是「按回车，视口跳一大截」。
        // 先把媒体高度迁移回来（`media.generation` 与文档代数比对，
        // 幂等）—— 媒体高度恢复先于视口补偿。
        //
        self.sync_media_heights();
        self.cancel_scroll_anim();
        self.preserve_view_after_source_edit();
        self.scroll_follow_pending = true;
        // 重新开始自动保存的静默计时：连续打字时不该每敲一个字写一次盘
        self.since_edit_ms = 0;
        self.ensure_autosave_timer(cx);
        // 大纲跟着内容走 —— 但**只在侧栏开着的时候**算。
        // `outline()` 要遍历全部排版行，20000 行的文档每个按键都白跑一遍
        // 是纯粹的浪费（侧栏收起来时没人看得到）。
        if self.sidebar {
            self.outline = self.doc.outline();
        }
        self.reset_caret_blink();
        // **编辑后立刻按新间隔重排动画定时器。**
        //
        // 不这么做的话：定时器还按上一次的决定在睡（静止期=55ms，实测
        // Windows 上是 62ms），而光标的新目标要等下一帧 `prepaint` 才写得进
        // `caret_anim`；等目标写进去了，那个 62ms 的觉还没睡完 —— 于是光标
        // 先「顿」一下再开始挪。实测中文标点上屏后累计 340ms 才开始动，
        // 500ms 才到位（用户看到的「停顿一会儿，然后闪到位置」）。
        //
        // `reset_caret_blink` 只把 alpha 拉回 1，不动定时器；重排必须显式做。
        self.wake_caret_animation(cx);
        self.refresh_search(cx);
        self.schedule_syntax(cx);
        // 表格列宽缓存的清理（BACKLOG B5）。
        //
        // 早先这里是 `table_cols.clear()` —— **每编辑一次就整份清空**。
        // 但 key 里带 `BlockId`（内容寻址），改了内容的表格自然换 key、
        // 旧条目本来就不会再命中；清空的唯一效果是「用户刚拖好的列宽，
        // 在文档里随便改个字就弹回自适应」。而表格恰恰是打字最频繁的
        // 地方之一，于是列宽几乎永远拖不住。
        //
        // 只淘汰已不存在的块，仍在文档内的列宽和水平滚动位置继续保留。
        self.prune_table_cols();
        // 表格焦点里存的是**字节区间**，内容一变就可能是过期坐标
        // （上方插一个字，整张表都往后挪）。宁可丢掉它、回退到「光标
        // 所在格」的现算结果 —— 那永远是准的。见 `TableFocus` 的注释。
        self.table_focus = None;
        // 「＋」存的也是字节偏移，同理作废，等下一次鼠标移动重算。
        self.table_insert_hint = None;
        self.ensure_recovery_task(cx);
        self.schedule_word_stats(cx);
        self.perf.layout_us = self.doc.stats().layout_us;
        cx.notify();
    }

    /// 勾任务框专用的编辑收尾：内容变了，**视口不动**。
    ///
    /// `after_edit` 在不增删行时会把光标滚进视口。勾 todo 恰恰是
    /// 「光标留在原地、用户看的是另一处」的动作 —— 滚动一次就等于
    /// 点一下把视图拽回旧光标，用户看到的是「点任务项会跳」。
    /// 这里在编辑前后把滚动偏移原样钉住，并停掉期间可能启动的动画。
    pub(crate) fn after_edit_keeping_view(&mut self, cx: &mut Context<Self>) {
        let keep = self.scroll.offset();
        self.after_edit(cx);
        self.scroll.set_offset(keep);
        // after_edit 里的 scroll_caret_into_view 会置「持续跟随」旗标
        // （几何修正落地后把视口带到光标处）—— 本方法的语义是
        // **视口不许动**，旗标必须清掉，否则后续帧的修正照样把
        // 视口拽到光标处（勾选框测试抓住：-3212 → -5626）。
        self.scroll_follow_pending = false;
    }

    pub(crate) fn ensure_recovery_task(&mut self, cx: &mut Context<Self>) {
        if self.recovery_task.is_some() {
            return;
        }
        self.recovery_task = Some(cx.spawn(async move |this, cx| {
            // 去抖：连续打字只留最后一次
            gpui::Timer::after(std::time::Duration::from_millis(500)).await;
            // ── F-04：全文复制搬到后台 ──
            //
            // 早先这里在 UI 线程做 `e.doc.source().to_string()`，然后
            // **>16MiB 直接跳过**（注释说「怕制造同等大小的临时副本」）。
            // 两个问题：
            // 1. 大文档完全没有崩溃恢复 —— 而大文档恰恰是用户最不想
            //    丢的那种；
            // 2. 中等文档（几 MB）每次去抖都要在 UI 线程复制一遍全文，
            //    打字停顿 500ms 就卡一下。
            //
            // 现在只克隆 Rope（ropey 的 Rope 是**结构共享的树**，克隆
            // 只复制少量节点，不复制正文），把 `to_string()` 放到后台
            // 线程。UI 线程只付一次浅拷贝的钱。
            let rope = this
                .update(cx, |e, _| {
                    e.recovery_task = None;
                    (
                        e.doc.rope().clone(),
                        e.path.as_ref().map(|p| p.to_string_lossy().to_string()),
                        e.doc.selection().head,
                        e.recovery_slot,
                    )
                });
            let Ok((rope, path, cursor, slot)) = rope else {
                return;
            };
            cx.background_executor()
                .spawn(async move {
                    let recovery = crate::session::Recovery {
                        path,
                        text: rope.to_string(),
                        cursor,
                        saved_at: crate::session::now(),
                    };
                    crate::session::write_recovery(slot, &recovery);
                })
                .detach();
        }));
    }

    pub(crate) fn set_line_prefix(&mut self, prefix: &str, cx: &mut Context<Self>) {
        let sel = self.doc.selection();
        let r = sel.range();
        // 收集涉及的行首偏移。用 `line_range` 逐行推进而不是按索引查表：
        // 索引 API 只用来取行数，行首仍以 `line_range(offset)` 为准，
        // 保证和别处的「行」定义完全一致。
        let mut starts = Vec::new();
        {
            let mut off = r.start;
            let end = r.end;
            loop {
                let line = self.doc.line_range(off);
                starts.push(line.start);
                // 下一行从本行末尾之后开始
                if line.end >= end {
                    break;
                }
                off = line.end;
                // `line_range` 的 end 可能停在 `\n` 之前，跳过它
                if off < self.doc.len()
                    && self.doc.source_range(off..off + 1).as_ref() == "\n"
                {
                    off += 1;
                }
                if off > self.doc.len() {
                    break;
                }
            }
        }
        let mut changed = false;
        // 从后往前改：前面的行改动不会影响后面行的偏移
        for line_start in starts.into_iter().rev() {
            let line = self.doc.line_range(line_start);
            let existing = self.doc.source_range(line.clone()).to_string();
            let has = existing.starts_with(prefix);
            // 同一家族的其它前缀也先摘掉，避免 `# 标题` 按 H2 变成 `## # 标题`。
            //
            // 家族划分（同族互斥）：
            //   * 标题：`#`/`##`/…   —— 任意级换任意级
            //   * 列表：`- `/`* `/`+ ` —— 不分种类
            //   * 有序列表：`1. `/`2) ` 等数字序号
            //   * 任务：`- [ ] `/`- [x] `
            //   * 引用：`> `/`>> `
            //   * 分隔线：`---`/`***`/`___`
            //
            // 注意**任务列表与无序列表前缀重叠**：`- [ ] ` 也以 `- ` 开头。
            // 所以判断顺序是从长到短，先认任务再认列表 —— 否则给一个任务行
            // 按「无序列表」会变成 `- - [ ] `。
            let strip = if has {
                prefix.len()
            } else if prefix.starts_with('#') {
                existing.chars().take_while(|c| *c == '#').count()
                    + usize::from(existing.trim_start_matches('#').starts_with(' '))
            } else if prefix == "- [ ] " || prefix == "- [x] " {
                // 现有的任务标记（`- [x] `、`* [ ] ` 都算）
                let t = existing.trim_start_matches(['-', '*', '+']);
                if t.starts_with(" [ ] ") || t.starts_with(" [x] ") || t.starts_with(" [X] ") {
                    existing.len() - t.len() + 6
                } else {
                    0
                }
            } else if prefix == "- " {
                // 无序列：含任务行（`- [ ] ` 也先缩成 `- `）
                if existing.starts_with("- ") || existing.starts_with("* ") || existing.starts_with("+ ") {
                    2
                } else if let Some(n) = ordered_prefix_len(&existing) {
                    // 有序 → 无序也要换族，否则会叠成 `- 1. 项目`
                    n
                } else {
                    0
                }
            } else if prefix == "1. " {
                ordered_prefix_len(&existing).unwrap_or(0)
            } else if prefix == "> " {
                existing.chars().take_while(|c| *c == '>').count()
                    + usize::from(existing.trim_start_matches('>').starts_with(' '))
            } else if prefix == "---" {
                let t = existing.trim_end();
                if t == "***" || t == "___" || t == "- - -" || t == "* * *" {
                    t.len()
                } else {
                    0
                }
            } else {
                0
            };
            if strip > 0 {
                self.doc.replace(line.start, line.start + strip, "");
                changed = true;
            }
            if !has {
                self.doc.replace(line.start, line.start, prefix);
                changed = true;
            }
        }
        if changed {
            // 光标落到文字起点：重新吸附一次，避免停在刚插入的 `# ` 中间
            let head = self.doc.selection().head;
            let snapped = self.doc.snap_offset(head);
            self.doc
                .set_selection_raw(Selection::caret(snapped.min(self.doc.len())));
            self.after_edit(cx);
        }
    }
}
