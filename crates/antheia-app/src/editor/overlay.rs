//! 行内「可点部件」的命中测试：图片缩放柄、任务勾选框、链接气泡。
//!
//! ## 共同点
//!
//! 这三样都是**画在文字旁边、可以点的小东西**，而它们的坐标不能从
//! 源码推出来 —— 必须读上一帧绘制留下的 `rows`（`RowBox` 里有文字
//! 左边界、行顶、行高）。所以这一组全部是「给定屏幕坐标，反查它落在
//! 哪个部件上」。
//!
//! ## 为什么要留余量
//!
//! 视觉尺寸和可点区域**故意不同**：缩放柄画 10px 但可点区域更大，
//! 勾选框画 13px 但加了 `CHECKBOX_HIT_PAD`。小部件精确命中极难用，
//! 而这三样周围都是空白，放宽不会误触别的东西。

use super::*;

impl Editor {
    /// 给选区套 / 去掉一对行内标记（`**` 加粗、`*` 斜体、`` ` `` 代码）。
    ///
    /// 工具栏按钮和 Ctrl+B / Ctrl+I / Ctrl+K 走同一个入口 —— 早先这段
    /// 逻辑内联在按键分支里，加按钮时若照抄一遍就会有两份实现。
    pub(crate) fn toggle_inline_marker(&mut self, marker: &str, cx: &mut Context<Self>) {
        // 先吸出隐藏标记：选区端点落在 `**` 里时，套标记会把标记劈开
        self.snap_selection();
        if self.doc.toggle_inline(marker) {
            self.after_edit(cx);
        }
    }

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
    pub(super) fn image_handle_at(&self, block_index: usize) -> Option<Bounds<Pixels>> {
        if self.media.bitmap(block_index).is_none() {
            return None;
        }
        // 只处理**可见**的图片块
        if !self
            .media
            .is_displayed(block_index, self.doc.active_block(), self.view_mode)
        {
            return None;
        }
        let row = self.rows.iter().find(|r| r.plan.block_index == block_index)?;
        let bitmap = self.media.bitmap(block_index)?;
        let max_w = row.box_.content_width;
        let target_w = crate::image_resize::parse_width_attr(
            &self.doc.source_range(row.box_.src_start..row.box_.src_end),
        )
        .map(|a| max_w * a.percent / 100.0)
        .unwrap_or(max_w);
        let scale = (target_w / bitmap.width).min(1.0).max(0.01);
        let width = bitmap.width * scale;
        let left = row.box_.text_left + (row.box_.content_width - width) * 0.5;
        let h = crate::image_resize::HANDLE_SIZE;
        Some(Bounds::new(
            point(
                px(left + width - h * 0.5),
                px(row.box_.y_top + 8.0 + bitmap.height * scale - h * 0.5),
            ),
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
            let Some(bounds) = self.image_handle_at(bi) else {
                continue;
            };
            let bx = f32::from(bounds.origin.x);
            let by = f32::from(bounds.origin.y);
            let size = f32::from(bounds.size.width) * 2.0;
            if (x - bx).abs() <= half && (y - by).abs() <= half {
                let _ = size;
                return Some(bi);
            }
        }
        None
    }

    /// 命中的是哪个**任务列表**的方框。返回块下标。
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
                return Some(row.plan.block_index);
            }
        }
        None
    }


    /// 翻转任务项勾选状态：只改源码里那个 `[x]` / `[ ]` 字符。
    ///
    /// 不移动光标 —— 勾todo 是「看一眼点一下」的动作，光标跳走反而
    /// 打断输入节奏。
    pub(crate) fn toggle_task(&mut self, block_index: usize, cx: &mut Context<Self>) {
        let src = self
            .doc
            .block_doc()
            .blocks
            .get(block_index)
            .map(|b| b.src.clone());
        let Some(src) = src else {
            return;
        };
        let kind = self.doc.block_doc().blocks[block_index].kind.clone();
        let antheia_markdown::BlockKind::ListItem { checked, .. } = kind else {
            return;
        };
        // 只替换方括号里那一个字符。整块重写会把同级兄弟、重叠样式
        // 一起搅进来，而这里只需要一个字节的变化。
        let text = self.doc.source_range(src.clone());
        let Some(rewritten) = toggle_task_text(&text, checked) else {
            return;
        };
        self.doc.replace(src.start, src.end, &rewritten);
        self.after_edit(cx);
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
        let Some(bounds) = self.image_handle_at(bi) else {
            return;
        };
        let content_w = self.content_area_width;
        let next = crate::image_resize::percent_from_drag(start, dx, content_w);
        if (next - start).abs() < 0.25 {
            return;
        }
        self.write_image_width(bi, next, cx);
        let _ = bounds;
    }

    /// 把宽度写回文档里那个图片块。
    ///
    /// 走 `self.doc.replace` 而不是拼接字符串：必须让文档层知道有改动，
    /// 否则解析、增量重排、保存都不会跟着动。
    pub(super) fn write_image_width(&mut self, block_index: usize, percent: f32, cx: &mut Context<Self>) {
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

    /// 光标所在的链接（若在 `[文字](url)` 的圆括号区间内）。
    ///
    /// 从**上一帧的行内 spans** 反查，不自己扫文档 —— 这是「一次解析」
    /// 原则：pulldown 已判定这是链接，我们只需要它的位置。
    pub(crate) fn link_at_caret(&self) -> Option<crate::link::LinkSpan> {
        // 直接从源码找：往前最近的 `[`，配对 `](`，再配对 `)`。
        // 不从 inline spans 反查 —— 那要先找到块再取 spans，
        // 而链接的判定（pulldown 已做）与手工扫描在这里等价，
        // 少两次查表。
        let caret = self.doc.selection().head;
        let r = caret_range(self);
        let text = self.doc.source_range(r.clone());
        let open = text.find("]] (")?;
        let _ = open;
        let after = text.find("](")?;
        crate::link::parse_at(&text, after + 1 + 1)
            .filter(|_| r.start <= caret && caret <= r.end)
    }

    /// 打开链接编辑浮层。
    pub(crate) fn open_link_popup(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(link) = self.link_at_caret() else {
            return false;
        };
        // 草稿：url + title 都带上。只写 url 会让 title 静默丢失
        let draft = match &link.title {
            Some(t) => format!("{} \"{}\"", link.url_text, t),
            None => link.url_text.clone(),
        };
        self.link_popup = Some((caret_range(self), draft));
        cx.notify();
        true
    }

    /// 关闭浮层（不保存）。
    pub(crate) fn close_link_popup(&mut self, cx: &mut Context<Self>) {
        if self.link_popup.take().is_some() {
            cx.notify();
        }
    }

    /// 浮层里的草稿变更。
    pub(crate) fn set_link_draft(&mut self, text: String) {
        if let Some((_, draft)) = &mut self.link_popup {
            *draft = text;
        }
    }

    /// 提交草稿：改写文档里那个链接的 url/title。
    pub(crate) fn submit_link_popup(&mut self, cx: &mut Context<Self>) {
        let Some((range, draft)) = self.link_popup.clone() else {
            return;
        };
        self.link_popup = None;
        let text = draft.trim().to_string();
        if text.is_empty() {
            cx.notify();
            return;
        }
        // 只替换 `(...)` 内部（保留 `[文字]` 与定界符）
        let old = self.doc.source_range(range.clone());
        let Some(open) = old.find("](") else {
            cx.notify();
            return;
        };
        let close = old.rfind(')');
        let Some(close) = close else {
            cx.notify();
            return;
        };
        if open + 2 > close {
            cx.notify();
            return;
        }
        let inner = open + 2..close;
        // 新 inner：url 本身若含空格，自动补 `<...>`
        let new_inner = if text.contains(char::is_whitespace) && !text.starts_with('<') {
            format!("<{}>", text)
        } else {
            text.clone()
        };
        let mut new_text = String::with_capacity(old.len());
        new_text.push_str(&old[..inner.start]);
        new_text.push_str(&new_inner);
        new_text.push_str(&old[inner.end..]);
        self.doc.replace(range.start, range.end, &new_text);
        self.after_edit(cx);
        cx.notify();
    }
}
