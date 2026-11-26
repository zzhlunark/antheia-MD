//! 图片缩放柄与任务勾选框的命中测试、图片宽度拖拽。

use super::*;

impl Editor {
    /// 把光标所在行（或选区覆盖的每一行）加上 / 去掉一个**行首前缀**
    /// （`# ` 标题、`- ` 列表）。
    ///
    /// 已有同款前缀就去掉 —— 与 `toggle_inline_marker` 一样是「开关」而不是
    /// 「叠加」，否则连点两次 H1 会变成 `## # ` 这种废行。
    ///
    /// 前缀本身是块级标记，不需要处理行内标记的劈开问题，但光标位置要
    /// 保持在文字上（而不是前缀里），所以按前缀长度平移。
    /// 图片块（`block_index`）右下角手柄的窗口坐标。
    ///
    /// 从**上一帧绘制留下**的几何反推，不自己算 —— 绘制、命中测试、光标
    /// 必须读同一套度量，这是本项目的一条红线。
    pub(crate) fn image_handle_at(&self, block_index: usize) -> Option<Bounds<Pixels>> {
        // 几何与绘制同源（`media_image_rect`）：未激活的图片、激活后留在源码
        // 之下的图片都有手柄。激活块的图片挂在块的**最后一行**上。
        let (left, top, width, height) = self
            .rows
            .iter()
            .filter(|r| r.plan.block_index == block_index)
            .find_map(|r| self.media_image_rect(r))?;
        let h = crate::image_resize::HANDLE_SIZE;
        Some(Bounds::new(
            point(px(left + width - h * 0.5), px(top + height - h * 0.5)),
            gpui::size(px(h), px(h)),
        ))
    }

    /// 命中的是某个图片的手柄吗？返回块下标。
    pub(crate) fn image_handle_hit(&self, pos: Point<Pixels>) -> Option<usize> {
        if self.view_mode != ViewMode::Edit {
            return None;
        }
        let x = f32::from(pos.x);
        let y = f32::from(pos.y);
        let half = crate::image_resize::HANDLE_SIZE * 0.5;
        for row in &self.rows {
            let bi = row.plan.block_index;
            // 与手柄**绘制**同一套判定（doc_view paint_image_handle）：
            // 只认可缩放的块。数学 / mermaid 块没有 `{width=N%}` 语法，
            // 拖了也是把无效属性写进源码 —— 把手和命中一起关掉。
            if !self
                .doc
                .block_doc()
                .blocks
                .get(bi)
                .is_some_and(|b| {
                    matches!(
                        b.kind,
                        antheia_markdown::BlockKind::Paragraph
                            | antheia_markdown::BlockKind::Html
                            | antheia_markdown::BlockKind::Footnote { .. }
                    )
                })
            {
                continue;
            }
            let Some(bounds) = self.image_handle_at(bi) else {
                continue;
            };
            let bx = f32::from(bounds.origin.x);
            let by = f32::from(bounds.origin.y);
            if (x - bx).abs() <= half && (y - by).abs() <= half {
                return Some(bi);
            }
        }
        None
    }

    // ── 图片裁剪（F-07）────────────────────────────────
    //
    // 入口在格式工具栏（光标在本地图片块内时出现）；交互三件套：
    // 拖动框体、拖右下把手改大小、Enter 应用 / Esc 取消。
    // 应用是「另存新文件 + 改引用」，原图永不被改写。
}

impl Editor {
    /// 命中的是哪个**任务列表**的方框。返回该行在源码里的起点偏移。
    ///
    /// ## 为什么返回 `src_start` 而不是 `block_index`
    ///
    /// `block_index` 是**顶层块**的下标。父任务和它的子任务属于同一个
    /// 顶层块，下标完全一样 —— 返回它，调用方就再也分不清用户点的是
    /// 哪一行，只能在 `rows` 里取第一条匹配的，也就是父任务那一行。
    /// 表现就是「点子任务的框，勾上了父任务」。
    ///
    /// `src_start` 逐行唯一，`toggle_task_at` 正是按它定位的。
    ///
    /// 只认编辑模式：阅读模式下方框不是交互件（Typora 的行为），
    /// 点它就该普通放置光标。
    ///
    /// ## 命中范围比画的框大一圈
    ///
    /// 方框只有字号 0.78 见方，十几个像素。手指和鼠标都不好点，
    /// 所以向外扩 `PAD`。但**不扩到文字上** —— 否则想选中这一行
    /// 时会误触发勾选。
    pub(crate) fn checkbox_hit(&self, pos: Point<Pixels>) -> Option<usize> {
        if self.view_mode != ViewMode::Edit {
            return None;
        }
        let x = f32::from(pos.x);
        let y = f32::from(pos.y);
        for row in &self.rows {
            // 方框由 indent mark 画出来，没有 Checkbox 标记的行不可能命中
            if !row
                .plan
                .indents
                .iter()
                .any(|m| matches!(m, antheia_layout::IndentMark::Checkbox { .. }))
            {
                continue;
            }
            let bounds = crate::doc_view::task_bounds(row.box_, row.plan.metrics.font_size);
            let pad = CHECKBOX_HIT_PAD;
            let bx = f32::from(bounds.origin.x) - pad;
            let by = f32::from(bounds.origin.y) - pad;
            let bw = f32::from(bounds.size.width) + pad * 2.0;
            let bh = f32::from(bounds.size.height) + pad * 2.0;
            if (bx..bx + bw).contains(&x) && (by..by + bh).contains(&y) {
                return Some(row.box_.src_start);
            }
        }
        None
    }


    /// 开始拖图片尺寸。
    pub(crate) fn begin_image_resize(&mut self, block_index: usize, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let percent = self
            .doc
            .block_doc()
            .blocks
            .get(block_index)
            .map(|b| {
                let text = self.doc.source_range(b.src.clone());
                crate::image_resize::parse_width_attr(&text)
                    .map(|a| a.percent)
                    .unwrap_or(100.0)
            })
            .unwrap_or(100.0);
        self.image_resize = Some((block_index, f32::from(pos.x), percent));
        cx.notify();
    }

    /// 拖动中：横移量 → 新百分比 → 写回文档。
    ///
    /// **只认横移**：纵向拖动时手很难保持在一条水平线上，若同时改高就会
    /// 出现「我只是想往下挪一点，图片变窄了」。
    pub(crate) fn update_image_resize(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some((bi, from_x, start)) = self.image_resize else {
            return;
        };
        let dx = f32::from(pos.x) - from_x;
        // 手柄不在了（图片被删 / 滚出视口）就停
        if self.image_handle_at(bi).is_none() {
            return;
        }
        let content_w = self.content_area_width;
        let next = crate::image_resize::percent_from_drag(start, dx, content_w);
        if (next - start).abs() < 0.25 {
            return;
        }
        self.write_image_width(bi, next, cx);
    }

    /// 把宽度写回文档里那个图片块。
    ///
    /// 走 `self.doc.replace` 而不是拼接字符串：必须让文档层知道有改动，
    /// 否则解析、增量重排、保存都不会跟着动。
    pub(crate) fn write_image_width(&mut self, block_index: usize, percent: f32, cx: &mut Context<Self>) {
        let Some(block) = self.doc.block_doc().blocks.get(block_index) else {
            return;
        };
        let text = self.doc.source_range(block.src.clone());
        let new_text = crate::image_resize::write_width_attr(&text, percent);
        if new_text == text {
            return;
        }
        let range = block.src.clone();
        // 只改**这一块**内的文本，不动别处
        self.doc.replace(range.start, range.end, &new_text);
        self.after_edit(cx);
    }
}
