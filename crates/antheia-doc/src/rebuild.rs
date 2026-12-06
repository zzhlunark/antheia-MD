//! 重排：内容变化后的增量 / 全量重建、marker 可见性重排、参数与视图切换。

use super::*;

impl Document {
    /// 内容变化后的完整重建。测了耗时，进 `Stats`。
    pub fn rebuild(&mut self) {
        self.rebuild_with_wrap_edit(self.pending_edit);
    }

    pub(crate) fn rebuild_with_wrap_edit(&mut self, wrap_edit: Option<antheia_markdown::Edit>) {
        self.last_source_edit = wrap_edit;
        for line in self.display_lines.drain(..) {
            if let Some(slot) = self.display_heights.get_mut(line) {
                *slot = NO_DISPLAY_HEIGHT;
            }
        }
        for line in self.extra_lines.drain(..) {
            if let Some(slot) = self.display_extra.get_mut(line) {
                *slot = 0.0;
            }
        }
        let t0 = std::time::Instant::now();
        // 排版代数：任何一次重排都 +1。上层用它判断派生数据
        // （比如表格列宽）是不是过期了 —— 比逐项比较内容便宜得多。
        self.generation += 1;
        let t1 = std::time::Instant::now();
        let text = self.rope.to_string();
        // 文本没变（例如只切了 marker 可见性 / 阅读模式）就完全不重新解析。
        // 比 741KB 的字符串比较（~10µs）便宜得多。
        // 增量重解析给出的「脏块」提示：只有这一个顶层块的内容变了。
        // 排版层靠它跳过其余单元的哈希（见 `try_patch_dirty_block`）——
        // 这是每次按键里最大的一笔开销。
        let mut dirty: Option<antheia_markdown::DirtyBlock> = None;
        let old_wrap_lines = (!self.wrap_dirty && self.layout.lines.len() != self.rope.len_lines())
            .then(|| self.layout.lines.iter().map(|l| l.src.clone()).collect::<Vec<_>>());
        let mut refdef_touched = false;
        if self.last_text.as_deref() != Some(text.as_str()) {
            // 增量重解析：绝大多数按键只是在一个段落/标题里改几个字，
            // 块结构一字不变 —— 只重解析那一个块，其余块整体平移。
            let prev_doc = std::mem::take(&mut self.doc);
            let prev_text = std::mem::take(&mut self.last_text);
            let light = self.pending_light.take();
            let taken = self.pending_edit.take();
            self.doc = match (taken, prev_text, light) {
                // 小文档：全文快照在手，从中提取增量上下文。
                (Some(e), Some(prev_text), _) => {
                    match antheia_markdown::parse_incremental(
                        &text,
                        prev_doc,
                        &e,
                        &e.prev_from(&prev_text),
                    ) {
                        Some((doc, hint)) => {
                            self.parse_diag.incremental += 1;
                            dirty = Some(hint);
                            doc
                        }
                        None => {
                            self.parse_diag.fallback_rejected += 1;
                            antheia_markdown::parse(&text)
                        }
                    }
                }
                // 大文档（PERF-03）：全文快照缺席，用轻量凭证 —— 被换掉的
                // 旧字节 + 引用定义旗标，都在 replace 改动 Rope 前捕获。
                (Some(e), None, Some(light)) => {
                    let inserted = &text[e.start..e.new_end];
                    refdef_touched = light.old_text.contains("]:")
                        || inserted.contains("]:");
                    #[cfg(test)]
                    {
                        self.light_parse_count += 1;
                    }
                    match antheia_markdown::parse_incremental(
                        &text,
                        prev_doc,
                        &e,
                        &antheia_markdown::IncrementalPrev {
                            old_edit_text: &light.old_text,
                            prev_had_refdef: light.prev_had_refdef,
                        },
                    ) {
                        Some((doc, hint)) => {
                            self.parse_diag.incremental += 1;
                            dirty = Some(hint);
                            doc
                        }
                        None => {
                            self.parse_diag.fallback_rejected += 1;
                            antheia_markdown::parse(&text)
                        }
                    }
                }
                // 无凭证（undo / redo / 切视图参数等）：全量解析。撤销本就
                // 跨块结构，全量是既有行为；这里只是不再为它复制全文。
                _ => {
                    self.parse_diag.full_no_voucher += 1;
                    antheia_markdown::parse(&text)
                }
            };
        }
        self.pending_edit = None;
        self.pending_light = None;
        // 引用定义旗标：只在编辑真正触碰 `]:` 时重算（8MiB 的 memmem
        // 每按键都跑太贵）；其余按键旗标必然不变。
        if refdef_touched {
            self.prev_had_refdef = text.contains("]:");
        }
        let t2 = std::time::Instant::now();
        let active = self.active_block();
        // 增量排版：上一份 `Layout` 按值交出去，能复用的单元直接**搬走**
        // （不克隆）。见 `antheia_layout::layout_document_incremental`。
        let mut prev = std::mem::take(&mut self.layout);
        // 旧单元的行跨度 → id。排版完给实测行高做跨 id 过继用（BACKLOG P1b）。
        //
        // ⚠️ 这份索引**只在一个时候有用**：有实测行高要过继的时候。
        // 平时 `measured_heights` 是空的（多数字体没有行内对象超出度量），
        // 于是整段跳过、一次分配都不做。
        //
        // 早先这里是 `HashMap<(line_start, line_count), id>`：15000 个单元
        // 就是 15000 次哈希 + 一次大分配，实测约 1.2ms，比排版本身还贵
        // 一个数量级。换成**按 `line_start` 有序的紧凑 Vec** 后查表变成
        // 二分，省掉哈希与桶数组。
        //
        // 有序成立的前提：块是按源码顺序 push 的，`line_start` 单调不减。
        // 这份 Vec 必须在排版**之前**取 —— `layout_document_incremental`
        // 会把 `prev` 原地改写成新结果。
        let old_spans: Option<Vec<(usize, usize, antheia_layout::BlockId)>> =
            if self.measured_heights.is_empty() {
                None
            } else {
                Some(
                    prev.units
                        .iter()
                        .map(|u| (u.line_start, u.line_count, u.id))
                        .collect(),
                )
            };
        // 脏块快路径只重排被编辑的那一块。上一份排版的光标行若在别的块里，
        // 那一行露出的标记也得收回 —— 交给常规路径按单元 id 判。
        let dirty = dirty.filter(|h| {
            self.last_caret_line
                .is_none_or(|c| prev.owner_of_line(c.start) == Some(h.index))
        });
        antheia_layout::layout_document_incremental_with_caret(
            &text,
            &self.doc,
            &self.params,
            active,
            self.show_all_markers,
            self.caret_line(),
            dirty,
            &mut prev,
        );
        self.layout = prev;
        // ── 实测行高的跨 id 过继 ─────────────────────────
        // 每次按键都会给被编辑的段落生成**新的单元 id**（内容变了），而
        // `measured_heights` 按 id 存 —— 于是那一行的实测行高在这一帧丢失、
        // 退回基线行高，下一帧又被 app 层的折行回报顶回去。CJK 字体下
        // gpui 量出的行高普遍比基线高 1~3px，用户看到的就是
        // 「每次输入，光标附近轻微上下晃一下」。
        //
        // 按「同一行跨度」把旧条目过继给新 id：行数没变时，每行的实测
        // 高度几乎总是仍然成立；真变了（折行数变了）下一帧的折行回报
        // 会把它纠正回来 —— 一次真实回流，而不是每键一次抖动。
        // 没有实测行高就整段跳过 —— 这也是绝大多数按键的情形，
        // 连一趟 15000 个单元的遍历都省掉。
        if let Some(old_spans) = &old_spans {
            for unit in &self.layout.units {
                if self.measured_heights.contains_key(&unit.id) {
                    continue;
                }
                // 二分定位到 `line_start` 相等的那一段（有序），再在里面
                // 从后往前找 `line_count` 相等的 —— **后者胜**，与原
                // HashMap 的语义一致（同一个 key 后写入的覆盖先写入的）。
                let lo = old_spans.partition_point(|(s, _, _)| *s < unit.line_start);
                let hi = old_spans.partition_point(|(s, _, _)| *s <= unit.line_start);
                let hit = old_spans[lo..hi]
                    .iter()
                    .rev()
                    .find(|(_, c, _)| *c == unit.line_count)
                    .map(|(_, _, id)| *id);
                if let Some(old_id) = hit
                    && let Some(heights) = self.measured_heights.remove(&old_id)
                {
                    self.measured_heights.insert(unit.id, heights);
                }
            }
        }
        // 快照留到下一次增量重解析用。放在这里是为了**移动**而不是克隆。
        self.last_text = (text.len() <= SOURCE_SNAPSHOT_LIMIT).then_some(text);
        let t3 = std::time::Instant::now();
        self.last_active = active;
        // **必须与 `last_active` 一起更新**。只更新 `last_active` 的话，
        // `last_caret_line` 会留着编辑前的旧值，下一次光标移动的
        // `rebuild_markers` 就可能误判成「什么都没变」而提前返回。
        self.last_caret_line = self.caret_line();
        let new_n = self.layout.lines.len();
        if let Some(old_lines) = old_wrap_lines {
            self.shift_wrap_counts(wrap_edit, &old_lines);
        }
        let keep_wrap = !self.wrap_dirty && self.line_visual.len() == new_n;
        self.wrap_dirty = false;
        self.reindex(keep_wrap);
        let t4 = std::time::Instant::now();
        self.stats = Stats {
            layout_us: t0.elapsed().as_micros(),
            blocks: self.doc.blocks.len(),
            lines: self.layout.lines.len(),
            parse_us: (t2 - t1).as_micros(),
            plan_us: (t3 - t2).as_micros(),
            reindex_us: (t4 - t3).as_micros(),
        };
    }

    /// 只改了光标位置 —— 通常只需重算 marker 可见性，不必重新解析。
    ///
    /// **判据必须同时看块与行**。只看块的话，光标在同一个多行块内上下移动
    /// 会直接 `return`：标记停在上一行不动。用户按上下键，`>` 不跟着走 ——
    /// 这就是「逻辑上不丝滑」的根源。
    pub fn rebuild_markers(&mut self) {
        let active = self.active_block();
        let caret = self.caret_line();
        if active == self.last_active && caret == self.last_caret_line {
            return;
        }
        let t0 = std::time::Instant::now();
        // 文本没变、只有光标动了 —— 单元划分与上一份完全对应，
        // 所以只重排 marker 可见性变了的那一两个单元。
        let mut prev = std::mem::take(&mut self.layout);
        let source = self.source();
        antheia_layout::relayout_active_blocks(
            &source,
            &self.doc,
            &self.params,
            self.last_active,
            active,
            self.show_all_markers,
            self.last_caret_line,
            caret,
            &mut prev,
        );
        self.layout = prev;
        self.last_active = active;
        self.last_caret_line = caret;
        // marker 不改变行的字体度量；折行变化由绘制层批量回报。
        self.stats.layout_us = t0.elapsed().as_micros();
        self.stats.parse_us = 0;
        self.stats.plan_us = self.stats.layout_us;
        self.stats.reindex_us = 0;
    }

    pub fn set_params(&mut self, params: LayoutParams) {
        if params == self.params {
            return;
        }
        self.params = params;
        // 字号/行高/宽度一变，折行数全部作废
        self.wrap_dirty = true;
        // 与 `last_active` 成对清零（见 `set_read_only` 的注释）
        self.last_active = None;
        self.last_caret_line = None;
        self.rebuild();
    }
}

impl Document {
    /// 切换「源码视图」（显示全部标记）并重排。
    pub fn set_show_all_markers(&mut self, on: bool) {
        if self.show_all_markers == on {
            return;
        }
        self.show_all_markers = on;
        // marker 可见性变了，但行数与 y 都不变 —— 不需要 bump generation，
        // 上层缓存（列宽之类）仍然有效。
        self.rebuild();
    }
}
