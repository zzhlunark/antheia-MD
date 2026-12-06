//! 文档构建：`Document::new` 与行索引（折行数搬移、前缀和重建）。

use super::*;

impl Document {
    pub fn new(text: &str, params: LayoutParams) -> Self {
        Self::with_markers(text, params, false)
    }

    /// `show_all_markers` 为真 = 源码视图：所有标记都显示。
    pub fn with_markers(text: &str, params: LayoutParams, show_all_markers: bool) -> Self {
        let t0 = std::time::Instant::now();
        let rope = Rope::from_str(text);
        // 解析与布局直接借用调用方刚读入的文本。此前先 `rope.to_string()`，
        // 打开大文档时会在输入字符串和 Rope 之外再完整复制一份源码。
        let src = text;
        let t1 = std::time::Instant::now();
        let doc = antheia_markdown::parse(&src);
        let t2 = std::time::Instant::now();
        let active = doc.block_at(0).filter(|_| rope.len_chars() > 0);
        // 光标初始在 0（第 0 行）。**必须与运行时用同一套 caret 信息** ——
        // 否则这里生成的单元 id 与后续 `rebuild` 的不一致，
        // 「实测行高跨 id 过继」会在第一次编辑时就断掉。
        // 与 `caret_line()` 逐字段相同（终点是第一行行尾），并记进
        // `last_caret_line`：否则第一次挪光标时 `relayout_active_blocks`
        // 不知道光标是从第 0 行离开的，第 0 行露出的标记就一直留着
        // （第一块前有缩进时尤其明显，随机编辑回归测出来的）。
        let caret = (!show_all_markers).then(|| antheia_layout::CaretLine {
            start: 0,
            end: text.find('\n').unwrap_or(text.len()),
            caret: 0,
        });
        let layout = antheia_layout::layout_document_with_caret(
            &src,
            &doc,
            &params,
            active,
            show_all_markers,
            caret,
        );
        let t3 = std::time::Instant::now();
        // 打开大文档的耗时是第一个要看的数字（用户等的就是这个），
        // 所以这里必须**分段**真的计时 —— 只看总时间不知道该优化哪一段。
        let stats = Stats {
            layout_us: t0.elapsed().as_micros(),
            blocks: doc.blocks.len(),
            lines: layout.lines.len(),
            parse_us: (t2 - t1).as_micros(),
            plan_us: (t3 - t2).as_micros(),
            // reindex 在 `new` 里是下面那次 `d.reindex()`，
            // 这里先留 0，由调用方覆盖不到也无所谓 —— 总时间仍然准确。
            reindex_us: 0,
        };
        let mut d = Self {
            rope,
            revision: 0,
            selection: Selection::caret(0),
            undo: UndoStack::default(),
            params,
            doc,
            last_text: (src.len() <= SOURCE_SNAPSHOT_LIMIT).then(|| src.to_string()),
            // 一次性扫描（仅 >8MiB 文档的构造，约 1ms）—— 此后增量路径
            // 只在编辑真正触碰 `]:` 时重算。
            prev_had_refdef: src.contains("]:"),
            #[cfg(test)]
            light_parse_count: 0,
            parse_diag: ParseDiag::default(),
            pending_edit: None,
            last_source_edit: None,
            pending_light: None,

            layout,
            last_active: active,
            last_caret_line: caret,
            generation: 0,
            line_y: Vec::new(),
            line_h: Vec::new(),
            line_base_h: Vec::new(),
            measured_heights: HashMap::new(),
            line_block: Vec::new(),
            line_visual: Vec::new(),
            display_heights: Vec::new(),
            display_lines: Vec::new(),
            display_extra: Vec::new(),
            extra_lines: Vec::new(),
            collapsed_lines: std::collections::HashSet::new(),
            // 构造时 `line_visual` 还没建（下面 `reindex(false)` 会建一份全 1 的），
            // 没有任何「旧折行数」需要作废。置 true 会让**打完第一个字**那次
            // 重建走进 `fill(1)` 分支，白抖一下。
            wrap_dirty: false,
            block_gap: 0.0,
            stats,
            show_all_markers,
            read_only: false,
        };
        let index_start = std::time::Instant::now();
        d.reindex(false);
        d.stats.reindex_us = index_start.elapsed().as_micros();
        d.stats.layout_us = t0.elapsed().as_micros();
        d
    }

    /// 重建 y 前缀和。每次内容/排版变化后必须调。
    ///
    /// 「块间间距」在这里算一次，`total_height` / `y_of_line` /
    /// `visible_range` 全部读同一份数据 —— 它们不可能再算出不同的结果。
    /// `keep_wrap` 为真时**保留**已有的折行数。
    ///
    /// 以前这里无条件把 `line_visual` 全清成 1。后果是每次按键，所有
    /// 折了行的可见行都会被当成「折行数变了」，于是
    /// `set_visual_lines` 逐个触发 `reindex_from`（每个都是 O(剩余行数)），
    /// 并且 `wrap_changed` 为真又逼出一整帧重绘。一篇全是长中文段落的
    /// 文档，这就是每按键一次几十万次写入 + 双倍帧。
    ///
    /// 按编辑前后的源码区间搬移折行数。未改内容的行保持原值；只有真正
    /// 被拆分/合并的行分摊原有视觉行数，新增空行固定占一行。
    pub(crate) fn shift_wrap_counts(
        &mut self,
        edit: Option<antheia_markdown::Edit>,
        old_lines: &[Range<usize>],
    ) {
        let Some(edit) = edit else {
            // 批量撤销没有单次编辑凭证，沿用原行号的高度估计。
            self.line_visual.resize(self.layout.lines.len(), 1);
            return;
        };
        let old = std::mem::take(&mut self.line_visual);
        let mut next = vec![0usize; self.layout.lines.len()];
        let mut cursor = 0;
        let mut changed_visual = 0;
        for (src, visual) in old_lines.iter().zip(old) {
            let mapped = if src.end <= edit.start {
                Some(src.clone())
            } else if src.start >= edit.old_end {
                Some((src.start - edit.old_end + edit.new_end)
                    ..(src.end - edit.old_end + edit.new_end))
            } else {
                None
            };
            if let Some(mapped) = mapped {
                while cursor < next.len() && self.layout.lines[cursor].src.start < mapped.start {
                    cursor += 1;
                }
                if cursor < next.len() && self.layout.lines[cursor].src == mapped {
                    next[cursor] = visual;
                    continue;
                }
            }
            changed_visual += visual;
        }
        let changed_lines = next.iter().filter(|&&v| v == 0).count();
        let mut first = true;
        for visual in next.iter_mut().filter(|v| **v == 0) {
            *visual = if first {
                first = false;
                changed_visual.saturating_sub(changed_lines - 1).max(1)
            } else {
                1
            };
        }
        self.line_visual = next;
    }

    /// 行数没变、参数没变时，折行数只可能在**被编辑的那一行**变化，
    /// 而 app 层每帧都会把可见行的真实值回报回来 —— 保留旧值只会更准。
    pub(crate) fn reindex(&mut self, keep_wrap: bool) {
        self.block_gap = self.params.body_size * self.params.line_height * BLOCK_GAP_RATIO;
        let n = self.layout.lines.len();
        // 复用缓冲区，不 clear + push：那样每次都要重新 push 两万次，
        // 而且 `Vec::push` 到容量边界还要再分配一次。
        self.line_y.resize(n, 0.0);
        self.line_h.resize(n, 0.0);
        self.line_base_h.resize(n, 0.0);
        self.line_block.resize(n, NO_BLOCK);
        self.line_visual.resize(n, 1);
        self.display_heights.resize(n, NO_DISPLAY_HEIGHT);
        self.display_extra.resize(n, 0.0);
        if !keep_wrap {
            self.line_visual.fill(1);
        }
        for (i, line) in self.layout.lines.iter().enumerate() {
            self.line_h[i] = line.metrics.line_height;
            self.line_base_h[i] = line.metrics.line_height;
        }
        if !self.measured_heights.is_empty() {
            let mut retained = HashMap::new();
            for unit in &self.layout.units {
                if let Some(heights) = self.measured_heights.remove(&unit.id) {
                    retained.insert(unit.id, heights);
                }
                if let Some(heights) = retained.get(&unit.id) {
                    for (&offset, &height) in heights {
                        if offset < unit.line_count {
                            self.line_h[unit.line_start + offset] = height;
                        }
                    }
                }
            }
            self.measured_heights = retained;
        }

        let mut y = 0.0f32;
        let mut prev_block: Option<usize> = None;
        for (i, l) in self.layout.lines.iter().enumerate() {
            if let Some(b) = prev_block
                && b != l.block_index
                && Self::gap_across(b, l.block_index, &self.doc.blocks)
            {
                y += self.block_gap;
            }
            prev_block = Some(l.block_index);
            self.line_y[i] = y;
            self.line_block[i] = if l.block_index > u32::MAX as usize {
                NO_BLOCK
            } else {
                l.block_index as u32
            };
            // **含折行**的高度，不是单行行高。
            //
            // 写成 `l.metrics.line_height` 是错的：`line_y` 会比真实位置小
            // 一截，差值 = 上方所有折行行多出来的高度之和。视口下方的行于是
            // 被整体抬高、压在文字上 —— 用户看到的是「在文档中间打字，
            // 后面的文字全被替换了」，大文件尤其明显（上方的折行段落更多）。
            //
            // 这和 `reindex_from` 必须**用同一个**高度，否则两处算出的
            // `line_y` 在衔接处会有一个跳变。见
            // `typing_keeps_wrapped_heights_in_line_y`。
            // `line_h[i]` 刚写过，所以这里直接读 `height_at(i)` 就是最新值。
            y += self.height_at(i);
        }
    }
}
