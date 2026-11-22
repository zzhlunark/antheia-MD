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

/// 把草稿拆成 `(url, 可选标题)`。
///
/// 草稿的生成格式见 `open_link_popup`：`url` 或 `url "标题"`。两种形态：
///
/// * **尖括号 url**（`<url with space> "标题"`）：尖括号里可以有空格
///   甚至引号，先按配对的 `>` 截出 url，剩余部分是 ` "标题"`；
/// * **普通 url**：url 不含裸空格，所以**第一个** ` "`（空格 + 引号）
///   就是 url/标题的分界 —— 用「第一个」而不是「最后一个」，标题里
///   再出现引号也不会拆错（`url "a "b"` → 标题是 `a "b`）。
///
/// 两种形态都对不上就整段当 url（用户手打的未加引号标题我们无法
/// 区分，按原文交给 CommonMark 处理）。
fn split_draft_url_title(text: &str) -> (&str, Option<&str>) {
    if let Some(rest) = text.strip_prefix('<')
        && let Some(gt) = rest.find('>')
    {
        let url = &text[..gt + 2];
        let after = &text[gt + 2..];
        // 尖括号后面只认「空格 + 引号标题 + 收尾引号」
        if after.starts_with(" \"") && after.ends_with('"') && after.len() >= 3 {
            return (url, Some(&after[2..after.len() - 1]));
        }
        return (url, None);
    }
    if text.ends_with('"')
        && let Some(i) = text.find(" \"")
    {
        return (&text[..i], Some(&text[i + 2..text.len() - 1]));
    }
    (text, None)
}

/// url 含裸空格时包进 `<>`（CommonMark 的转义形式）；已经是尖括号
/// 形式的原样保留。
fn wrap_url_if_spaced(url: &str) -> String {
    if url.contains(char::is_whitespace) && !url.starts_with('<') {
        format!("<{url}>")
    } else {
        url.to_string()
    }
}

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

    /// 光标所在块是不是**可裁剪的本地图片**。是就进入裁剪模式。
    pub(crate) fn begin_image_crop(&mut self, cx: &mut Context<Self>) {
        if self.view_mode != ViewMode::Edit {
            return;
        }
        let Some(bi) = self.doc.active_block() else {
            return;
        };
        let Some(path) = self.media.local_image_path(bi) else {
            self.show_toast(
                "只有本地图片支持裁剪（光标要落在图片块内）",
                crate::editor::ToastKind::Info,
                cx,
            );
            return;
        };
        // 尺寸读**图片头**（不整张解码，秒回）
        let (img_w, img_h) = match image::image_dimensions(&path) {
            Ok(d) => d,
            Err(e) => {
                self.show_toast(
                    format!("读取图片尺寸失败：{e}"),
                    crate::editor::ToastKind::Error,
                    cx,
                );
                return;
            }
        };
        let Some(block) = self.doc.block_doc().blocks.get(bi) else {
            return;
        };
        let seg = self.doc.source_range(block.src.clone());
        // URL 以**段内写法**为准（可能是 `assets/xx.png` 这样的相对路径），
        // 不能拿文件名去猜 —— 段里写什么，应用时就替换什么。
        let Some((_, url)) = crate::image_crop::extract_url(&seg) else {
            self.show_toast(
                "无法定位图片引用，未进入裁剪",
                crate::editor::ToastKind::Error,
                cx,
            );
            return;
        };
        self.image_crop = Some(crate::image_crop::CropState {
            block_index: bi,
            seg: block.src.clone(),
            url,
            path,
            img_w,
            img_h,
            rect: crate::image_crop::CropRect::inset_full(img_w as f32, img_h as f32),
            drag: None,
            view: None,
        });
        self.image_resize = None;
        cx.notify();
    }

    pub(crate) fn cancel_image_crop(&mut self, cx: &mut Context<Self>) {
        if self.image_crop.take().is_some() {
            cx.notify();
        }
    }

    /// 裁剪框显示区的窗口几何 `(x, y, w, h)`（从上一帧几何反推）。
    pub(crate) fn image_crop_view(&self) -> Option<(f32, f32, f32, f32)> {
        let c = self.image_crop.as_ref()?;
        // 与绘制同源（`media_image_rect`）：裁剪时光标在图片块里，图片
        // 留在源码之下（STABILITY R2），不能再按 `y_top + 8` 去猜。
        self.rows
            .iter()
            .filter(|r| r.plan.block_index == c.block_index)
            .find_map(|r| self.media_image_rect(r))
    }

    /// 鼠标按下（已确认在裁剪模式）：按命中分派拖动语义。
    /// 返回 `true` 表示事件被裁剪消费，调用方不再往下走。
    pub(crate) fn image_crop_mouse_down(
        &mut self,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        // 先取几何再可变借状态：`image_crop_view` 读 `image_crop`，
        // 与 `as_mut` 冲突。
        let Some(view) = self.image_crop_view() else {
            // 图片滚出视口：不消费，让点击正常走（用户可以先滚回来）
            return false;
        };
        let img_w = self
            .image_crop
            .as_ref()
            .map(|c| c.img_w as f32)
            .unwrap_or(1.0);
        let Some(c) = self.image_crop.as_mut() else {
            return false;
        };
        let scale = view.2 / img_w;
        let (x, y) = (f32::from(pos.x), f32::from(pos.y));
        // 右下把手
        let (cxr, cyr) = crate::image_crop::img_to_win(
            c.rect.x + c.rect.w,
            c.rect.y + c.rect.h,
            view.0,
            view.1,
            scale,
        );
        let h = crate::image_resize::HANDLE_SIZE;
        if (x - cxr).abs() <= h / 2.0 && (y - cyr).abs() <= h / 2.0 {
            c.drag = Some(crate::image_crop::CropDrag::Resize);
            cx.notify();
            return true;
        }
        // 框内：整体移动（记下按下点相对框左上的偏移，拖动时按它平移）
        let (rx, ry) =
            crate::image_crop::img_to_win(c.rect.x, c.rect.y, view.0, view.1, scale);
        let (rw, rh) = (c.rect.w * scale, c.rect.h * scale);
        if x >= rx && x <= rx + rw && y >= ry && y <= ry + rh {
            c.drag = Some(crate::image_crop::CropDrag::Move {
                dx: x - rx,
                dy: y - ry,
            });
            cx.notify();
            return true;
        }
        // 图片区域内、框外：不消费（用户可能想点图片别处取消——见下）
        let in_image =
            x >= view.0 && x <= view.0 + view.2 && y >= view.1 && y <= view.1 + view.3;
        if !in_image {
            // 图片外点击 = 退出裁剪（与表格选择器「点外面收起」同语义）
            self.cancel_image_crop(cx);
            return true;
        }
        false
    }

    /// 拖动中：更新裁剪框。
    pub(crate) fn update_image_crop(
        &mut self,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.image_crop_view() else { return };
        let (img_w, img_h, drag) = match self.image_crop.as_ref() {
            Some(c) => (c.img_w as f32, c.img_h as f32, c.drag),
            None => return,
        };
        let Some(drag) = drag else { return };
        let Some(c) = self.image_crop.as_mut() else { return };
        let scale = view.2 / img_w;
        let (wx, wy) = (f32::from(pos.x), f32::from(pos.y));
        let (ix, iy) = crate::image_crop::win_to_img(wx, wy, view.0, view.1, scale);
        match drag {
            crate::image_crop::CropDrag::Move { dx, dy } => {
                // 按下点在框左上角偏移 (dx, dy)，所以框左上目标 = 鼠标 - 偏移
                let (tx, ty) =
                    crate::image_crop::win_to_img(wx - dx, wy - dy, view.0, view.1, scale);
                c.rect = c
                    .rect
                    .moved_by(tx - c.rect.x, ty - c.rect.y, img_w, img_h);
            }
            crate::image_crop::CropDrag::Resize => {
                c.rect = c.rect.resized_by(
                    ix - (c.rect.x + c.rect.w),
                    iy - (c.rect.y + c.rect.h),
                    img_w,
                    img_h,
                );
            }
        }
        cx.notify();
    }

    /// 应用裁剪：后台裁图另存，回主线程改写文档引用。
    pub(crate) fn apply_image_crop(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.image_crop.clone() else { return };
        let epoch = self.document_epoch;
        let path = c.path.clone();
        let rect = c.rect;
        let old_url = c.url.clone();
        self.image_crop = None;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { crate::image_crop::crop_and_save(&path, rect) })
                .await;
            this.update(cx, |e, cx| {
                if e.document_epoch != epoch {
                    return;
                }
                match result {
                    Ok(new_path) => e.replace_image_url(&old_url, &new_path, cx),
                    Err(err) => e.show_toast(
                        format!("裁剪失败：{err}"),
                        crate::editor::ToastKind::Error,
                        cx,
                    ),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 把文档里对 `old_url` 的图片引用改成新文件（相对写法保持相对）。
    ///
    /// 新文件与原图同目录，所以新 URL = 旧 URL 的目录部分 + 新文件名。
    /// 走 `doc.replace`，可撤销。
    pub(crate) fn replace_image_url(
        &mut self,
        old_url: &str,
        new_path: &std::path::Path,
        cx: &mut Context<Self>,
    ) {
        let file_name = new_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let new_url = match old_url.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/{file_name}"),
            None => file_name,
        };
        if new_url == old_url {
            return;
        }
        let Some(range) = self.find_image_url_range(old_url) else {
            self.show_toast(
                "找不到图片引用，裁剪结果已保存但文档未更新",
                crate::editor::ToastKind::Error,
                cx,
            );
            return;
        };
        self.doc.replace(range.start, range.end, &new_url);
        self.after_edit(cx);
        self.show_toast(
            format!("已裁剪为 {new_url}（Ctrl+Z 可回到裁剪前）"),
            crate::editor::ToastKind::Success,
            cx,
        );
    }

    /// 在**全文源码**里找 `![..](old_url …)` 的 URL 字节区间。
    ///
    /// 全文扫描而不是走块树：块树里的段文本要逐块 `source_range`，
    /// 而全文就一个 Cow，一次线性扫完。判据三重：`](` 前一个字节是
    /// `!`（是图片不是链接）、URL 精确相等、URL 在 `)`/` "` 之前。
    fn find_image_url_range(&self, url: &str) -> Option<std::ops::Range<usize>> {
        let src = self.doc.source().to_string();
        let bytes = src.as_bytes();
        let mut from = 0usize;
        while let Some(i) = src[from..].find("](") {
            let at = from + i;
            // 图片判定：`](` 向前找配对的 `[`，`[` 前是 `!` 才是图片。
            // （`!` 在 `[` 前面，不在 `](` 前面 —— 早先写成 `bytes[at-1]`
            // 恒为假，替换永远找不到引用。）
            let is_image = match src[..at].rfind('[') {
                Some(bracket) => bracket > 0 && bytes[bracket - 1] == b'!',
                None => false,
            };
            let rest = &src[at + 2..];
            let close = rest.find(')').unwrap_or(rest.len());
            let title_at = rest.find(" \"").unwrap_or(rest.len());
            let candidate = rest[..close.min(title_at)].trim();
            if is_image && candidate == url {
                let lead = rest.len() - rest.trim_start().len();
                let start = at + 2 + lead;
                return Some(start..start + candidate.len());
            }
            from = at + 2;
        }
        None
    }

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
        let after = text.find("](")?;
        // parse_at 收的是 `(` 的位置（它自己剥括号）—— `after` 是 `]` 的
        // 位置，+1 才是 `(`。早先的 `after + 1 + 1` 恒差一，
        // Ctrl+Shift+K 从模块拆分那次起就再没打开过（无头测试
        // editing_a_titled_link_keeps_the_title 第一次按就抓住了）。
        crate::link::parse_at(&text, after + 1)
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
        // 新 inner：拆出 url 与标题，**只对 url** 做 `<...>` 包裹。
        //
        // 早先把整段草稿判「含空格就包裹」—— 而带标题的草稿天生是
        // `url "标题"`（含空格），于是被写成 `<url "标题">`，
        // 链接直接坏掉（BACKLOG P3）。
        let (url_part, title_part) = split_draft_url_title(&text);
        let url = wrap_url_if_spaced(url_part);
        let new_inner = match title_part {
            Some(t) => format!("{url} \"{t}\""),
            None => url,
        };
        let mut new_text = String::with_capacity(old.len());
        new_text.push_str(&old[..inner.start]);
        new_text.push_str(&new_inner);
        new_text.push_str(&old[inner.end..]);
        self.doc.replace(range.start, range.end, &new_text);
        self.after_edit(cx);
        cx.notify();
    }

    /// 把当前选区包成一个链接（BACKLOG S2）。
    ///
    /// 早先只有「编辑**已有**链接」的浮层，没有任何「新建链接」的入口 ——
    /// 想加链接只能手打 `[文字](url)`，还得自己记语法。
    ///
    /// 做法：直接写成 `[选区文字](url)`（`url` 是字面占位），把 `url`
    /// 选中并打开浮层。填地址走的是**已有的**那条编辑路径，提交逻辑
    /// 不用分叉；用户直接键入就能覆盖掉占位。
    ///
    /// 返回 `false` 表示没有选区，调用方自己决定要不要提示。
    pub(crate) fn linkify_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let r = self.doc.selection().range();
        if r.is_empty() {
            return false;
        }
        // 选区里的换行会破坏行内链接语法 —— 换成空格
        let text = self.doc.source_range(r.clone()).replace(['\n', '\r'], " ");
        let ins = format!("[{text}](url)");
        let a = self.doc.snap_offset(r.start);
        let b = self.doc.snap_offset(r.end.max(a));
        self.doc.replace(a, b, &ins);
        // 光标选中 `url` 这三个字节，键入即覆盖
        let url_start = a + 1 + text.len() + 2; // "[" + 文字 + "]("
        let url_end = url_start + 3; // "url"
        self.doc.set_selection_raw(Selection {
            anchor: url_start,
            head: url_end,
        });
        self.after_edit(cx);
        self.open_link_popup(cx);
        cx.notify();
        true
    }

    /// Ctrl+点击打开链接（BACKLOG S1）。返回 `true` 表示点在链接上、
    /// 已经交给系统打开了（调用方据此不再把这次点击当定位用）。
    ///
    /// 命中判定用**行内扫描**而不是 `link_at_caret`：后者要的是「光标所在
    /// 位置的那个链接」，而这里的位置来自鼠标，文档里还没有对应光标。
    ///
    /// 引用标注（`[^1]`）与脚注定义也是 Ctrl+点击 = 跳转（双向，见
    /// `footnote_jump_target` 的测试）；`#锚点` 跳到 slug 相同的标题。
    pub(crate) fn open_link_at_point(
        &mut self,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        let off = self.offset_for_point(pos);
        // 引用标注 / 脚注定义：`[^id]`，双向跳
        if self.point_in_footnote_span(off)
            && let Some(target) = self.doc.footnote_jump_target(off)
        {
            self.jump_to_offset(target, cx);
            return true;
        }
        let Some(url) = self.link_target_at(off) else {
            return false;
        };
        // `#anchor` 是站内锚点，浏览器语义是「跳到本页某个标题」：
        // slug 匹配大纲里的标题，命中就把光标跳过去。
        if url.starts_with('#') {
            if self.jump_to_anchor(&url[1..], cx) {
                return true;
            }
            self.show_toast("没有找到锚点对应的标题", ToastKind::Info, cx);
            return true;
        }
        if let Err(why) = crate::opener::open_external(&url) {
            self.show_toast(why, ToastKind::Error, cx);
        } else {
            self.show_toast(format!("已打开 {url}"), ToastKind::Info, cx);
        }
        true
    }

    /// `off` 是否落在**引用标注 / 脚注定义**（`[^id]`）里。行内扫描，
    /// 与 [`Self::link_target_at`] 同一套理由：链接语法不跨行，扫一行够。
    fn point_in_footnote_span(&self, off: usize) -> bool {
        let Some(li) = self.doc.line_index_of(off) else {
            return false;
        };
        let line = self.doc.line_range(li);
        let text = self.doc.source_range(line.clone());
        let mut i = 0usize;
        while let Some(rel) = text[i..].find("[^") {
            let s = i + rel;
            let Some(close) = text[s + 2..].find(']') else {
                break;
            };
            let e = s + 2 + close + 1;
            if off < line.start + e {
                return off >= line.start + s;
            }
            i = e;
        }
        false
    }

    /// 跳转到指定源码偏移（光标落位 + 平滑滚动跟随）。脚注/锚点跳转
    /// 共用，滚动走既有的 （含光标吸出块首标记）。
    fn jump_to_offset(&mut self, target: usize, cx: &mut Context<Self>) {
        let at = self.doc.floor_boundary(target);
        self.doc.set_selection_raw(Selection::caret(at));
        self.scroll_to_offset(at, cx);
        self.reset_caret_blink();
        cx.notify();
    }

    /// 跳到 slug 相同的标题（`#站内锚点`）。匹配规则仿 GitHub：
    /// 小写、空白折叠成 `-`、其余标点丢弃（中文保留）。
    fn jump_to_anchor(&mut self, anchor: &str, cx: &mut Context<Self>) -> bool {
        let want = slugify(anchor);
        let target = self
            .outline
            .iter()
            .find(|it| slugify(&it.title) == want)
            .map(|it| it.offset);
        match target {
            Some(t) => {
                self.jump_to_offset(t, cx);
                true
            }
            None => false,
        }
    }

    /// 找出 `off` 落在哪个链接上，返回它的 **url**（不是链接文字）。
    ///
    /// 只在 `off` 所在的那一行里找：链接语法不允许跨行，扫一行就够，
    /// 也不会把相邻两行的 `[...]` 误配成一对。
    ///
    /// 区间用「`[` … 闭合 `)`」自己量，url/title 的解析交给
    /// [`crate::link::parse_at`] —— 转义、尖括号、title 那些规则只在
    /// 那一处维护，不在这里重写一遍。
    fn link_target_at(&self, off: usize) -> Option<String> {
        let line = self.doc.line_index_of(off)?;
        let line_range = self.doc.line_range(line);
        let start = line_range.start;
        let text = self.doc.source_range(line_range);
        let base = off.saturating_sub(start);
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] != b'[' {
                i += 1;
                continue;
            }
            // `[` 之后要找 `](`：中间的链接文字里不允许出现未转义的 `]`
            let Some(rel) = text[i + 1..].find("](") else {
                return None;
            };
            let after_bracket = i + 1 + rel + 1;
            let Some(span) = crate::link::parse_at(&text, after_bracket) else {
                i += 1;
                continue;
            };
            // url 到下一个 `)` 为止（`parse_at` 已经认过转义，这里
            // 用同样的规则找到闭合位置）
            let close = closing_paren(&text, after_bracket + 1)?;
            if base >= i && base <= close {
                return Some(span.url_text);
            }
            i = close;
        }
        None
    }
}

/// 从 `from`（`(` 之后）往后找闭合的 `)`，跳过 `\)` 与 `<...>` 内部。
fn closing_paren(text: &str, from: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = from;
    let mut in_angle = bytes.get(i) == Some(&b'<');
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'>' if in_angle => {
                in_angle = false;
                i += 1;
            }
            b')' if !in_angle => return Some(i),
            b'(' if !in_angle => return None,
            _ => i += 1,
        }
    }
    None
}

/// GitHub 风格的标题 slug：小写、空白折叠成 `-`、丢掉字母/数字/中文
/// 以外的字符。`#站内锚点` 与大纲标题用同一个函数比对，两边永不分叉。
fn slugify(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_dash = true; // 行首的连字符去掉
    for ch in s.chars() {
        let c = ch.to_lowercase().next().unwrap_or(ch);
        if c.is_alphanumeric() {
            // 中文/字母/数字保留（to_lowercase 对中文是恒等）
            out.push(c);
            last_dash = false;
        } else if c.is_whitespace() || c == '-' || c == '_' {
            if !last_dash {
                out.push('-');
                last_dash = true;
            }
        }
        // 其余标点丢弃
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod closing_paren_tests {
    use super::closing_paren;

    #[test]
    fn a_plain_url_ends_at_the_first_close() {
        let t = "[a](http://x/y) 后续";
        // `(` 在 3，从 4 开始找
        assert_eq!(closing_paren(t, 4), Some(14));
    }

    /// `\)` 是 url 里的字面右括号，不能当结尾。
    #[test]
    fn an_escaped_paren_is_part_of_the_url() {
        let t = r"[a](a\(b\).png)";
        assert_eq!(closing_paren(t, 4), Some(t.len() - 1));
    }

    /// `<...>` 里的括号也不结束链接。
    #[test]
    fn parens_inside_angle_brackets_are_ignored() {
        let t = "[a](<x(1).png>)";
        assert_eq!(closing_paren(t, 4), Some(t.len() - 1));
    }

    /// 没有闭合就是 `None`，不能裁到行尾去。
    #[test]
    fn an_unclosed_link_has_no_end() {
        assert_eq!(closing_paren("[a](http://x", 4), None);
    }
}

/// 草稿的 url / 标题拆分与包裹（BACKLOG P3：带标题的链接编辑）。
///
/// 用户报的现象：`[x](url "T")` 进浮层改一下、回车，源码变成
/// `[x](<url "T">)` —— 链接直接坏掉。根因是提交时把**整段草稿**
/// 判「含空格就包裹」，而带标题的草稿天生含空格。
#[cfg(test)]
mod draft_split_tests {
    use super::{split_draft_url_title, wrap_url_if_spaced};

    /// `open_link_popup` 生成的标准草稿：拆回 url 与原标题。
    #[test]
    fn a_titled_draft_splits_back_into_url_and_title() {
        assert_eq!(
            split_draft_url_title("https://x.com/a \"我的笔记\""),
            ("https://x.com/a", Some("我的笔记"))
        );
    }

    /// 无标题草稿整段是 url。
    #[test]
    fn a_plain_draft_has_no_title() {
        assert_eq!(split_draft_url_title("https://x.com/a"), ("https://x.com/a", None));
    }

    /// 标题里带引号：普通 url 以**第一个** ` "` 为界，拆得对。
    #[test]
    fn a_title_containing_quotes_uses_the_first_delimiter() {
        assert_eq!(
            split_draft_url_title("url \"a \"b\""),
            ("url", Some("a \"b"))
        );
    }

    /// 尖括号 url 里可以有空格和引号：按配对的 `>` 截。
    #[test]
    fn an_angle_wrapped_url_is_split_at_the_close_bracket() {
        assert_eq!(
            split_draft_url_title("<my \"file\".png> \"T\""),
            ("<my \"file\".png>", Some("T"))
        );
        // 尖括号后没有标题
        assert_eq!(
            split_draft_url_title("<my file.png>"),
            ("<my file.png>", None)
        );
    }

    /// 空标题原样保真（用户可能就是想留着 `""` 以后填）。
    #[test]
    fn an_empty_title_is_preserved() {
        assert_eq!(split_draft_url_title("url \"\""), ("url", Some("")));
    }

    /// 结尾是引号但没有 ` "` 分隔 → 整段当 url（奇怪的输入不猜测）。
    #[test]
    fn a_trailing_quote_without_a_delimiter_is_part_of_the_url() {
        assert_eq!(split_draft_url_title("url\""), ("url\"", None));
    }

    /// 包裹只看 url 本身。
    #[test]
    fn wrapping_applies_only_to_spaced_urls() {
        assert_eq!(wrap_url_if_spaced("https://x.com/a"), "https://x.com/a");
        assert_eq!(wrap_url_if_spaced("my file.png"), "<my file.png>");
        // 已是尖括号形式的不重复包
        assert_eq!(wrap_url_if_spaced("<my file.png>"), "<my file.png>");
    }
}
