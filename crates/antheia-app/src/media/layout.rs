//! 媒体块的高度同步（`sync_media_heights`）与图片在行内的绘制矩形。

use super::*;

impl Editor {
    pub fn sync_media_heights(&mut self) {
        let generation = self.doc.generation();
        if self.media.generation != generation {
            // 文本编辑会重排块下标；未改动的媒体高度必须迁移，否则滚动位置会跳变。
            let previous: HashMap<_, _> = self
                .media
                .entries
                .drain()
                .map(|(_, entry)| (entry.key.source.clone(), entry))
                .collect();
            if !previous.is_empty() {
                let base = self
                    .path
                    .as_ref()
                    .and_then(|p| p.parent())
                    .unwrap_or(std::path::Path::new("."));
                for (owner, block) in self.doc.block_doc().blocks.iter().enumerate() {
                    if let Some(source) = block_source(block, &self.doc.source_range(block.src.clone()), base)
                        && let Some(old) = previous.get(&source)
                    {
                        self.media.entries.insert(
                            owner,
                            Entry {
                                key: old.key.clone(),
                                width: old.width,
                                height: old.height,
                            },
                        );
                    }
                }
            }
            self.media.requests.clear();
            self.media.generation = generation;
        }
        let active = self.doc.active_block();
        let mut heights = Vec::new();
        // 激活块（STABILITY R2）：源码行保持自然高度，渲染结果的高度
        // **追加**在块的最后一行之后。
        let mut extras = Vec::new();
        if self.view_mode != ViewMode::Source {
            for (&owner, entry) in &self.media.entries {
                if self.media.bitmap(owner).is_none() {
                    continue;
                }
                let is_active = active == Some(owner);
                // 激活块只在编辑视图里「源码 + 渲染」并排；阅读 / 分栏没有
                // 光标语义，`active_block` 即使有值也按未激活处理。
                if is_active && self.view_mode != ViewMode::Edit {
                    continue;
                }
                let Some(block) = self.doc.block_doc().blocks.get(owner) else {
                    continue;
                };
                let lo = self
                    .doc
                    .layout()
                    .units
                    .partition_point(|u| u.src_start + u.byte_len < block.src.start);
                let scale = (self.content_width / entry.width).min(1.0);
                let rendered = entry.height * scale + 16.0;
                let mut first = true;
                let mut last_line = None;
                for unit in self.doc.layout().units.iter().skip(lo) {
                    if unit.src_start > block.src.end {
                        break;
                    }
                    if unit.owner != owner {
                        continue;
                    }
                    for line in unit.line_start..unit.line_start + unit.line_count {
                        last_line = Some(line);
                        if !is_active {
                            heights.push((line, if first { rendered } else { 0.0 }));
                        }
                        first = false;
                    }
                }
                if is_active && let Some(line) = last_line {
                    extras.push((line, rendered));
                }
            }
        }
        heights.sort_unstable_by_key(|(line, _)| *line);
        extras.sort_unstable_by_key(|(line, _)| *line);
        self.doc.set_display_heights(&heights);
        self.doc.set_display_extras(&extras);
    }

    /// 媒体渲染结果在窗口里的矩形 `(x, y, w, h)`。
    ///
    /// 绘制、缩放手柄命中、裁剪框命中**全部读这一个函数** —— 早先三处各写
    /// 一份「`y_top + 8` + 按宽度属性缩放」，R2 让激活块的图片落到源码行
    /// 之下以后，三份公式必然分叉。
    ///
    /// 未激活：图片占整行，从 `y_top + 8` 起；激活：图片在本行源码之下，
    /// 从 `y_top + 行高 − 追加高 + 8` 起（追加高只挂在块的最后一行上，其余
    /// 行返回 `None`）。
    pub(crate) fn media_image_rect(&self, row: &crate::editor::PaintedRow) -> Option<(f32, f32, f32, f32)> {
        let owner = row.plan.block_index;
        let active = self.doc.active_block();
        let displayed = self.media.is_displayed(owner, active, self.view_mode);
        let extra = if !displayed && self.media.renders_below(owner, active, self.view_mode) {
            self.doc.display_extra_of(row.line)
        } else {
            0.0
        };
        if !displayed && extra <= 0.0 {
            return None;
        }
        let bitmap = self.media.bitmap(owner)?;
        let max_w = row.box_.content_width;
        // 宽度属性读**整块**源码：激活的多行块里，最后一行（`$$` 之类）
        // 并不含 `{width=N%}`。
        let src = self
            .doc
            .block_doc()
            .blocks
            .get(owner)
            .map(|b| self.doc.source_range(b.src.clone()))
            .unwrap_or_default();
        let target_w = match crate::image_resize::parse_width_attr(&src) {
            Some(attr) => max_w * attr.percent / 100.0,
            None => max_w,
        };
        // 图片本身比目标窄时**不放大**：矢量/小图拉大会糊
        let scale = (target_w / bitmap.width).min(1.0).max(0.01);
        let width = bitmap.width * scale;
        let left = row.box_.text_left + (row.box_.content_width - width) * 0.5;
        let top = if displayed {
            row.box_.y_top + 8.0
        } else {
            row.box_.y_top + row.box_.height - extra + 8.0
        };
        Some((left, top, width, bitmap.height * scale))
    }
}
