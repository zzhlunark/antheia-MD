//! 每帧绘制的各阶段：shaping、表格排版、几何校正、底色 / 选区、媒体与文字、覆盖层。

use super::*;

impl DocView {
    // 拖列宽的光标：prepaint 里插好的命中条，在 paint 期声明成
    // ResizeColumn —— 悬停到 6px 边界条上时系统光标自动切换，
    // 事件处理器不需要（也不允许）再碰光标 API。
    pub(crate) fn declare_resize_cursors(&self, window: &mut Window, cx: &App) {
        let strips = self.editor.read(cx).resize_strips.clone();
        for hitbox in &strips {
            window.set_cursor_style(gpui::CursorStyle::ResizeColumn, hitbox);
        }
    }

    /// 本帧绘制参数，与正文输入焦点。
    pub(crate) fn paint_ctx(&self, cx: &App) -> (PaintCtx, FocusHandle) {
        let e = self.editor.read(cx);
        (
            PaintCtx {
                syntax: e.syntax.lines.clone(),
                formulas: e.inline_math.ready.clone(),
                math_epoch: e.inline_math.epoch,
                active: e.doc.active_block(),
                theme: e.theme.clone(),
                theme_epoch: e.theme_epoch,
                fonts: e.fonts.clone(),
                view_mode: e.view_mode,
                indent_guides: e.settings.indent_guides,
                scroll_trace: e.scroll_trace,
            },
            e.focus.clone(),
        )
    }

    /// 几何一次算全：本帧可见行的 `RowBox`（绘制 / 光标 / 命中共用）。
    pub(crate) fn frame_boxes(&self, bounds: Bounds<Pixels>, left: f32, viewport_h: f32, cx: &App) -> Vec<RowBox> {
        let e = self.editor.read(cx);
        // **符号**：gpui 的 offset 是内容盒的平移量，范围 `[-max, 0]`
        // （见 div.rs 的 `scroll_offset.y.clamp(-scroll_max, 0)`），
        // 也就是 offset 越负 = 滚得越下。而 `row_boxes` 要的是
        // 「从文首往下滚了多少」这个**正数距离**，所以要取负。
        //
        // 这个符号搞反过一次：`visible_range` 收到负的 top，
        // 会从第 0 行开始算，而行又被画在屏幕外 —— 整屏空白。
        let scroll_y = scroll_distance(f32::from(e.scroll.offset().y));
        row_boxes(
            &e.doc,
            (f32::from(bounds.origin.x), f32::from(bounds.origin.y)),
            left,
            scroll_y,
            viewport_h,
            PAD_TOP,
            OVERSCAN_LINES,
        )
    }

    /// 阶段 1a：逐行 shaping，附上公式、媒体显示态与代码语言 / 提示块标题。
    pub(crate) fn shape_rows(&self, cache: &mut ShapeCache, boxes: &[RowBox], ctx: &PaintCtx, content_w: f32, window: &mut Window, cx: &App) -> Vec<PaintedRow> {
        let mut rows: Vec<PaintedRow> = Vec::new();
        let e = self.editor.read(cx);
        let layout = e.doc.layout();
        for b in boxes {
            if b.height == 0.0 {
                continue;
            }
            let Some(plan) = layout.lines.get(b.line) else {
                continue;
            };
            let (lines, formulas) =
                shape_line(cache, plan, b.line, &ctx, content_w, window);
            rows.push(PaintedRow::new(*b, plan, lines));
            rows.last_mut().unwrap().formulas = formulas;
            rows.last_mut().unwrap().media =
                e.media
                    .is_displayed(plan.block_index, e.doc.active_block(), e.view_mode);
            if let Some(Decoration::CodeLanguage(lang)) = plan
                .decorations
                .iter()
                .find(|d| matches!(d, Decoration::CodeLanguage(_)))
            {
                rows.last_mut().unwrap().language = Some(shape_language(
                    cache,
                    lang,
                    &ctx,
                    b.content_width,
                    window,
                ));
            }
            if let Some(Decoration::CalloutTitle(kind)) = plan
                .decorations
                .iter()
                .find(|d| matches!(d, Decoration::CalloutTitle(_)))
            {
                let title = callout_title_from_source(&e.doc.source_range(plan.src.clone()), *kind);
                rows.last_mut().unwrap().language = Some(shape_callout_title(
                    cache,
                    *kind,
                    &title,
                    &ctx,
                    b.content_width,
                    window,
                ));
            }
        }
        rows
    }

    /// 阶段 1b：表格单元格排版（列宽缓存、冻结、横向滚动）。
    pub(crate) fn layout_tables(&self, cache: &mut ShapeCache, rows: &mut Vec<PaintedRow>, ctx: &PaintCtx, col_cache: &mut HashMap<TableCacheKey, Vec<f32>>, window: &mut Window, cx: &mut App) {
        let e = self.editor.read(cx);
        let generation = e.doc.generation();
        let active_block = e.doc.active_block();
        let (mut table_freeze, mut widths_loaded) = self.editor.update(cx, |e, _| {
            (e.table_freeze.take(), std::mem::take(&mut e.table_widths_loaded))
        });
        let e = self.editor.read(cx);
        let layout = e.doc.layout();
        layout_table_cells(
            cache,
            layout,
            rows,
            &ctx,
            window,
            col_cache,
            &mut widths_loaded,
            &e.table_scroll_x,
            generation,
            active_block,
            &mut table_freeze,
        );
        self.editor.update(cx, |e, _| {
            e.table_freeze = table_freeze;
            e.table_widths_loaded = widths_loaded;
        });
    }

    /// 几何校正（折行数 / 实测行高写回文档，锚定光标行或视口首行），
    /// 必须发生在任何文字 / 背景上屏之前。
    pub(crate) fn correct_geometry(&self, bounds: Bounds<Pixels>, left: f32, content_w: f32, wrap_report: &[(usize, usize, f32)], rows: &mut Vec<PaintedRow>, cx: &mut App) {
        let mut origin_pt = point(bounds.origin.x, bounds.origin.y);
        let viewport = bounds.size;
        // 几何校正必须发生在任何文字/背景上屏之前。否则结构编辑后
        // 会先画一帧估算行高，再画一帧真实行高，段落和光标一起闪。
        let scroll_before = f32::from(self.editor.read(cx).scroll.offset().y);
        let viewport_origin_y = f32::from(bounds.origin.y) - scroll_before;
        let viewport_top = viewport_origin_y + PAD_TOP;
        // 锚点（STABILITY R3）：**光标行可见就锚光标行**，否则锚视口首行。
        //
        // 早先一律锚视口首行：光标上方、视口之内的块一变高（公式渲染
        // 完成、表格格内折行、图片解码到位），首行不动、光标行却被往下
        // 推 —— 用户看到「正在打字的那一行突然跳走」。用户盯着的是光标，
        // 屏幕上不许动的也应该是光标那一行。
        let viewport_bottom = viewport_origin_y + self.editor.read(cx).viewport_height;
        let caret_line = {
            let e = self.editor.read(cx);
            e.doc.line_index_of(e.doc.selection().head)
        };
        let anchor = caret_line
            .filter(|&line| {
                rows.iter().any(|r| {
                    r.line == line
                        && r.box_.height > 0.0
                        && r.box_.y_bottom() > viewport_top
                        && r.box_.y_top < viewport_bottom
                })
            })
            .or_else(|| {
                rows.iter()
                    .find(|r| r.box_.height > 0.0 && r.box_.y_bottom() > viewport_top)
                    .map(|r| r.line)
            });
        let y_before = anchor.map(|line| self.editor.read(cx).doc.y_of_line(line));
        let geometry_changed = self.editor.update(cx, |e, cx| {
            let changed = e.doc.set_line_metrics_batch(wrap_report);
            if changed {
                if let (Some(line), Some(y0)) = (anchor, y_before) {
                    let delta = e.doc.y_of_line(line) - y0;
                    if delta.abs() > 0.01 {
                        let before = f32::from(e.scroll.offset().y);
                        let next = before - delta;
                        e.trace_scroll(
                            "wrap-correct",
                            &format!("delta={delta:.1} anchor_line={line:?}"),
                        );
                        e.scroll
                            .set_offset(point(e.scroll.offset().x, px(next)));
                        origin_pt.y = px(f32::from(origin_pt.y) + next - before);
                        if e.scroll_target.is_some() {
                            e.scroll_anim_last = Some(next);
                        }
                    }
                }
                // 大纲目标上方的高度刚被修正，目标也要按新几何重算；
                // 否则第一次停在旧位置，第二次点击才到真正的位置。
                if e.scroll_target.is_some()
                    && let Some((pin_off, _)) = e.outline_pin
                    && let Some(target) = e.scroll_anchor_target(pin_off, crate::editor::JUMP_ANCHOR_RATIO)
                {
                    e.scroll_target = Some(target);
                    e.outline_pin = Some((pin_off, target));
                }
                cx.notify();
            }
            changed
        });
        // 几何变了也要**继续绘制本帧**：行已在下面同步到修正后的
        // 几何，画出来是自洽的。早先这里 `return`（不画任何东西），
        // 滚动范围随之塌缩，gpui 把偏移夹回 0 —— 滚动翻一点点就
        // 跳回最上面（测试 scrolling_down_through 抓住）。
        if geometry_changed {
            self.editor.update(cx, |e, _| {
                e.content_origin = origin_pt;
                e.viewport = viewport;
                e.content_left = left;
                e.content_width = content_w;
                // 本帧行还是局部变量（尾部才会存进 e.rows），
                // 就地同步，然后照常往下画。
                e.sync_row_boxes(f32::from(origin_pt.y), rows);
                let base_height = (e.doc.total_height() + PAD_TOP + PAD_BOTTOM).max(360.0);
                let max_down = (base_height - e.viewport_height).max(0.0);
                let needed = (-f32::from(e.scroll.offset().y) - max_down).max(0.0);
                e.scroll_extent_compensation = e.scroll_extent_compensation.max(needed);
            });
        }
    }

    /// 底色层：块底色、表格底层、行装饰与 run 背景。返回光标所在的单元格：
    /// (`rows` 下标, 列号)，用来高亮「当前格」。
    ///
    /// ⚠️ 必须换算成 `rows` 下标，**不能**直接用 `active_cell()` 给的
    /// 逻辑行号：阶段 2 遍历的是 `rows`，逻辑行号与 `rows` 下标只在
    /// 「第一行就在视口顶」时才恰好相等。早先拿逻辑行号去和 `row.line`
    /// 比，滚动之后就高亮错行。
    pub(crate) fn paint_underlays(&self, rows: &[PaintedRow], ctx: &PaintCtx, window: &mut Window, cx: &mut App) -> Option<(usize, usize)> {
        let focused_cell: Option<(usize, usize)>;
        {
            let e = self.editor.read(cx);
            // 「当前格」：`active_cell()` 给的是（逻辑行号, 列号），这里
            // 换成 **`rows` 下标** —— 阶段 2 遍历的正是 `rows`，用同一套
            // 下标去比对，才不会因为「逻辑行号 ≠ rows 下标」而高亮错行。
            focused_cell = (ctx.view_mode != ViewMode::Split).then(|| e.active_cell()).flatten().and_then(|(line, col)| {
                let ri = rows.iter().position(|r| r.line == line)?;
                Some((ri, col))
            });
            paint_block_backgrounds(&rows, &ctx, &e.media, e.doc.active_block(), window);
        }
        // run 背景属于底色层，必须排在搜索高亮与选区之前。它要
        // `&mut App`（WrappedLine::paint_background 的签名），所以
        // 每行的只读借用到 `is_displayed` 为止，不能跨出这个循环。
        for (ri, row) in rows.iter().enumerate() {
            let e = self.editor.read(cx);
            if e.media
                .is_displayed(row.plan.block_index, e.doc.active_block(), e.view_mode)
            {
                continue;
            }
            if row.is_table() {
                crate::table_paint::paint_table_under(&rows, ri, &ctx, window);
            }
            paint_row_decorations(row, &ctx, window);
            paint_run_backgrounds(row, window, cx);
        }
        focused_cell
    }

    /// 搜索高亮与选区（排在底色之上、文字之下）。
    pub(crate) fn paint_search_and_selection(&self, rows: &[PaintedRow], ctx: &PaintCtx, window: &mut Window, cx: &App) {
        let e = self.editor.read(cx);
        let layout = e.doc.layout();
        if e.search.open && e.search.revision == e.doc.revision() {
            if let (Some(first), Some(last)) = (rows.first(), rows.last()) {
                let hits = &e.search.matches;
                let lo = hits.partition_point(|r| r.end < first.box_.src_start);
                let hi = hits.partition_point(|r| r.start <= last.box_.src_end);
                let mut color = crate::theme_bridge::hsla(ctx.theme.accent);
                color.a = 0.20;
                for hit in &hits[lo..hi] {
                    paint_range(hit.clone(), layout, &rows, color, window);
                }
            }
        }
        if ctx.view_mode != ViewMode::Split {
            paint_selection(
                &e.doc,
                layout,
                &rows,
                e.focused && window.is_window_active(),
                e.preedit_range(),
                &ctx,
                window,
            );
        }
    }

    /// 阶段 2：媒体位图（手柄 / 裁剪遮罩）与行文字 / 表格行。
    pub(crate) fn paint_media_and_text(&self, rows: &[PaintedRow], ctx: &PaintCtx, focused_cell: Option<(usize, usize)>, window: &mut Window, cx: &mut App) {
        for (ri, row) in rows.iter().enumerate() {
            let e = self.editor.read(cx);
            if ctx.scroll_trace {
                crate::session::append_debug_log(&format!(
                    "MEDIADRAW owner={} displayed={} bitmap={} active={:?}",
                    row.plan.block_index,
                    e.media.is_displayed(row.plan.block_index, e.doc.active_block(), e.view_mode),
                    e.media.bitmap(row.plan.block_index).is_some(),
                    e.doc.active_block(),
                ));
            }
            // 媒体（STABILITY R2）：未激活 → 渲染结果代替源码；激活 → 源码照常
            // 画在上面、渲染结果保留在源码之下。矩形统一由
            // `media_image_rect` 给出（绘制 / 手柄命中 / 裁剪命中同源）。
            let owner = row.plan.block_index;
            let displayed = e.media.is_displayed(owner, e.doc.active_block(), e.view_mode);
            if let Some((ix, iy, iw, ih)) = e.media_image_rect(row)
                && let Some(bitmap) = e.media.bitmap(owner)
            {
                let bounds = Bounds::new(point(px(ix), px(iy)), size(px(iw), px(ih)));
                window
                    .paint_image(bounds, Corners::all(px(0.0)), bitmap.image.clone(), 0, false)
                    .ok();
                // 拖拽手柄：右下角一个小方块，只在**编辑**视图画。
                // **只给真正可缩放的块**（图片 / SVG）画：数学、mermaid
                // 块没有缩放功能，把手画上去就是一个用户看不懂的
                // 「莫名其妙的蓝点」（用户报过）。
                let resizable = e.doc.block_doc().blocks.get(owner).is_some_and(|b| {
                    matches!(
                        b.kind,
                        antheia_markdown::BlockKind::Paragraph
                            | antheia_markdown::BlockKind::Html
                            | antheia_markdown::BlockKind::Footnote { .. }
                    )
                });
                if e.view_mode == crate::editor::ViewMode::Edit && resizable {
                    paint_image_handle(bounds, &ctx, window);
                }
                // 裁剪模式（F-07）：这张图正在被裁 → 画遮罩 + 亮框 + 把手。
                let cropping = e.image_crop.as_ref().is_some_and(|c| c.block_index == owner);
                if cropping {
                    paint_crop_overlay(&e, bounds, window);
                }
            }
            if displayed {
                continue;
            }
            let origin = point(px(row.box_.text_left), px(row.box_.y_top));
            if row.is_table() {
                // 当前格：只有「这一行就是当前格所在行」时才传列号
                let focused = focused_cell
                    .filter(|(ari, _)| *ari == ri)
                    .map(|(_, col)| col);
                crate::table_paint::paint_table_row(&rows, ri, &ctx, focused, window, cx);
            } else {
                paint_row_text(row, &ctx, origin, window, cx);
            }
        }
    }

    /// 文字之上的覆盖层：专注模式淡化、提示块折叠遮罩、光标。
    pub(crate) fn paint_overlays(&self, rows: &[PaintedRow], ctx: &PaintCtx, window: &mut Window, cx: &App) {
        let e = self.editor.read(cx);
        // 专注模式：非当前块的整体淡化（画在文字之上、光标之下 ——
        // 光标和活跃块保持全亮，视线自然聚焦）。
        if e.focus_mode
            && ctx.view_mode == crate::editor::ViewMode::Edit
            && let Some(active) = e.doc.active_block()
        {
            let dim = crate::theme_bridge::rgba(ctx.theme.bg, 0.55);
            for row in rows {
                if row.plan.block_index != active {
                    window.paint_quad(gpui::PaintQuad {
                        bounds: gpui::Bounds::new(
                            gpui::point(px(row.box_.text_left - 12.0), px(row.box_.y_top)),
                            gpui::size(px(row.box_.text_right() - row.box_.text_left + 24.0), px(row.box_.height)),
                        ),
                        corner_radii: gpui::Corners::all(px(0.0)),
                        background: dim.into(),
                        border_widths: gpui::Edges::all(px(0.0)),
                        border_color: clear(),
                        border_style: gpui::BorderStyle::Solid,
                    });
                }
            }
        }
        // 提示块折叠的淡入 / 淡出：在块内容上盖一层与块同色的遮罩，
        // 透明度随进度变。几何（`row_boxes`）不动 —— 高度只在收起播完
        // 那一刻变一次（见 `toggle_callout_at`）。
        if let Some((block, shown)) = e.callout_fold_veil() {
            window.request_animation_frame();
            for row in rows.iter().filter(|r| r.plan.block_index == block) {
                let Some(kind) = row.plan.decorations.iter().find_map(|d| match d {
                    Decoration::CalloutBackground(k) => Some(*k),
                    _ => None,
                }) else {
                    continue;
                };
                if row
                    .plan
                    .decorations
                    .iter()
                    .any(|d| matches!(d, Decoration::CalloutTitle(_)))
                {
                    continue;
                }
                let veil = crate::theme_bridge::rgba(callout_colors(kind, &ctx).bg, 1.0 - shown);
                window.paint_quad(gpui::PaintQuad {
                    bounds: gpui::Bounds::new(
                        gpui::point(px(row.box_.text_left - 2.0), px(row.box_.y_top)),
                        gpui::size(
                            px(row.box_.text_right() - row.box_.text_left + 4.0),
                            px(row.box_.height),
                        ),
                    ),
                    corner_radii: gpui::Corners::all(px(0.0)),
                    background: veil.into(),
                    border_widths: gpui::Edges::all(px(0.0)),
                    border_color: clear(),
                    border_style: gpui::BorderStyle::Solid,
                });
            }
        }
        // 焦点不在正文（窗口失焦 / 点了侧栏）时不画。
        //
        // 光标的推进只挂在编辑器的明灭定时器上，而那个定时器失焦
        // 即停：目标还在逐帧更新，位置却不再插值 —— 跳转后光标会
        // 定格在**跳转前的屏幕坐标**上，看起来既错位又一直亮着。
        // 分栏里右栏是**预览**，编辑发生在左侧源码窗：光标画在右栏
        // 会让人以为在左边打字没生效（一边一个光标）。
        // **空首页（欢迎页）**也不画：欢迎页盖着一张谁都没在写的
        // 白纸，左上角闪一个光标只会让人以为页面坏了。
        if e.focused && !e.welcome_visible() && ctx.view_mode != ViewMode::Split {
            paint_caret(e.caret_offset(), &rows, &e.caret_anim, &ctx, window);
        }
    }
}

/// 每行的（行号, 视觉行数, 实测高度）—— 折行数只有 app 层用 gpui 排完字才知道。
pub(crate) fn wrap_report(rows: &[PaintedRow]) -> Vec<(usize, usize, f32)> {
    let mut wrap_report = Vec::new();
    for row in rows {
        // WrappedLine 只保存一份字形度量，折行数量记录在
        // wrap_boundaries；表格单元格同理。高度必须乘上视觉行数，
        // 否则折行后的内容会覆盖下一行。
        let glyph_line = row
            .lines
            .iter()
            .chain(row.cells.iter().flat_map(|c| c.lines.iter()))
            .map(|l| f32::from(l.ascent() + l.descent()) + 4.0)
            .fold(row.plan.metrics.line_height, f32::max);
        let height = if row.is_table() {
            (row.visual_lines() as f32 * glyph_line).max(glyph_line)
        } else {
            (row.visual_lines() as f32 * glyph_line).max(glyph_line)
        };
        wrap_report.push((row.line, row.visual_lines(), height));
    }
    wrap_report
}
