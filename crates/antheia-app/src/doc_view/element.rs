//! `DocView` 的 gpui `Element` 实现：布局尺寸、列宽拖拽命中条与每帧绘制的总流程。

use super::*;

impl IntoElement for DocView {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for DocView {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name("antheia-doc".into()))
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        _cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let editor = self.editor.clone();
        // **不能用 `window.viewport_size().width`**：侧栏展开时内容区窄了
        // SIDEBAR_W。照窗口宽度报，折行宽度会大于实际可用宽度 ——
        // 表现是长段落右侧被截断，表格还会压到段落上面。
        let width = {
            let e = editor.read(_cx);
            // 拖动后的表格列宽可能大于视口。把最大表宽报给滚动节点，
            // 水平滚动范围才会随列宽变化，而不是只在绘制阶段溢出后被裁掉。
            let table_width = e
                .table_cols
                .values()
                .map(|cols| cols.iter().copied().sum::<f32>() + 2.0 * CELL_PAD_X + PAD_X)
                .fold(0.0, f32::max);
            e.content_area_width.max(table_width)
        };
        let layout_id = window.request_measured_layout(
            Style::default(),
            move |_known, _available, _window, cx| {
                let h = editor.update(cx, |e, _| {
                    let base = (e.doc.total_height() + PAD_TOP + PAD_BOTTOM).max(360.0);
                    let max_down = (base - e.viewport_height).max(0.0);
                    if e.scroll_extent_compensation > 0.0
                        && -f32::from(e.scroll.offset().y) <= max_down
                    {
                        e.scroll_extent_compensation = 0.0;
                    }
                    base + e.scroll_extent_compensation
                });
                size(px(width), px(h))
            },
        );
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // 表格列宽拖拽的**命中条**：用上一帧的行几何（`e.rows`）在每个
        // 可见列边界插一个 6px 的 hitbox。几何晚一帧无感知（光标形状而已），
        // 但 hitbox 必须在 prepaint 插 —— `insert_hitbox` 与光标声明
        // 都只允许在绘制期调用，这正是事件处理器里不能直接换光标的原因
        // （debug-assertions 下事件期调用直接 panic，真机「点开表格一动
        // 鼠标就闪退」的元凶）。
        self.editor.update(cx, |e, _| {
            let edit_mode = e.view_mode != crate::editor::ViewMode::Source;
            let mut strips = Vec::new();
            if edit_mode {
                for row in &e.rows {
                    if !row.is_table() {
                        continue;
                    }
                    for (i, cell) in row.cells.iter().enumerate() {
                        // 最后一列没有右侧边界（同 `table_resize_hit`）
                        if i + 1 >= row.cells.len() {
                            continue;
                        }
                        let bounds = gpui::Bounds::new(
                            gpui::point(px(cell.x + cell.width - 3.0), px(row.box_.y_top)),
                            gpui::size(px(6.0), px(row.box_.height)),
                        );
                        strips.push(window.insert_hitbox(bounds, gpui::HitboxBehavior::default()));
                    }
                }
            }
            e.resize_strips = strips;
        });
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(id) = id else { return };
        let t0 = std::time::Instant::now();
        // 侧栏开合期间正文的纯绘制平移（`Editor::doc_shift_x`，静止时 0）。
        // 平移整个元素原点：下面 `row_boxes`、IME、光标、命中测试读到的
        // 都是同一份平移后的几何，不另造补偿。
        let bounds = {
            let shift = self.editor.read(cx).doc_shift_x;
            Bounds::new(point(bounds.origin.x + px(shift), bounds.origin.y), bounds.size)
        };

        // 拖列宽的光标：prepaint 里插好的命中条，在 paint 期声明成
        // ResizeColumn —— 悬停到 6px 边界条上时系统光标自动切换，
        // 事件处理器不需要（也不允许）再碰光标 API。
        self.declare_resize_cursors(window, cx);

        let (ctx, focus) = self.paint_ctx(cx);

        // IME / 系统输入通道。必须在 paint 里挂上，且要求有焦点。
        // **Windows 上没有这一步，键盘输入与中文输入法全都收不到**
        // （WM_CHAR 会被 `with_input_handler` 直接丢掉）。
        if ctx.view_mode != ViewMode::Split {
            window.handle_input(
                &focus,
                crate::ime::element_input_handler(bounds, self.editor.clone()),
                cx,
            );
        }

        let viewport_w = self.editor.read(cx).content_area_width;
        // 注意：不能用 bounds.size.height —— 滚动容器里它是**内容**高度。
        // Editor::render 每帧把真实视口高度写进 editor.viewport_height。
        let viewport_h = self.editor.read(cx).viewport_height.max(1.0);
        // 行号栏要从可用宽度里扣掉，正文才不会被它压住。
        // 这里与 `content_left` 用的是同一个 `show_gutter`，两处必须一致。
        let show_gutter = self.editor.read(cx).show_line_numbers;
        let gutter_w = gutter_inset(show_gutter);
        let content_w = body_width(px(viewport_w), &ctx.theme, show_gutter);
        let left = content_left(px(viewport_w), &ctx.theme) + gutter_w;

        // ── 几何一次算全 ──────────────────────────────
        let boxes = self.frame_boxes(bounds, left, viewport_h, cx);

        let cache = window.with_element_state(id, |state: Option<Rc<RefCell<ShapeCache>>>, _| {
            let s = state.unwrap_or_default();
            (s.clone(), s)
        });
        let mut cache = cache.borrow_mut();
        let visible_lines: Vec<_> = boxes.iter().map(|b| b.line).collect();
        self.editor
            .update(cx, |e, cx| e.request_inline_math(&visible_lines, cx));

        // ── 阶段 1：排版 → 装饰 → 选区 ──────────────────
        // 持有 `read` 借用，但这一阶段只需要 `&mut Window`（不需要
        // `&mut App`），所以不会和阶段 2 抢 `cx`。
        //
        // 顺序是硬要求：**块底色在选区之下，光标在一切之上。**
        let mut col_cache = self
            .editor
            .update(cx, |e, _| std::mem::take(&mut e.table_cols));
        let mut rows = self.shape_rows(&mut cache, &boxes, &ctx, content_w, window, cx);
        self.layout_tables(&mut cache, &mut rows, &ctx, &mut col_cache, window, cx);
        // 每行折成了几个视觉行（阶段 1 收集，阶段 2 之后写回文档）
        let wrap_report = wrap_report(&rows);
        self.correct_geometry(bounds, left, content_w, &wrap_report, &mut rows, cx);
        let focused_cell = self.paint_underlays(&rows, &ctx, window, cx);
        self.paint_search_and_selection(&rows, &ctx, window, cx);
        // 行号栏在阶段 2 画（`Line::paint` 需要 `&mut App`，而阶段 1
        // 里只有 `&mut Window`）。放在**所有文字之前**也没问题：
        // 行号栏的横向位置和正文不重叠，不存在遮挡关系。
        if show_gutter {
            let total = self.editor.read(cx).doc.line_count();
            paint_line_numbers(&rows, total, &ctx, window, cx);
        }

        // ── 阶段 2：文字 → 光标 ──────────────────────────
        // 字形需要 `&mut App`（gpui 的 paint 签名如此），必须在借用之外。
        // **光标放在最后**：早先它和选区一起在阶段 1 画，
        // 于是代码块那种不透明的底色把它整个盖掉了 ——
        // 症状就是「代码块内部没有光标」。
        self.paint_media_and_text(&rows, &ctx, focused_cell, window, cx);
        // 阅读模式不画光标
        if self.editor.read(cx).is_editable() {
            self.paint_overlays(&rows, &ctx, window, cx);
        }

        self.dump_geom(&rows, cx);

        let hit_rate = cache.hit_rate();
        let shape_stats = cache.stats;
        let total_lines = { self.editor.read(cx).doc.layout().lines.len() };
        let visible = rows.len();
        let paint_us = t0.elapsed().as_micros();
        let origin_pt = point(bounds.origin.x, bounds.origin.y);
        let viewport = bounds.size;

        self.editor.update(cx, |e, _cx| {
            // 记下本帧光标位置（探针 / 回归测试读它；绘制直接读几何）。
            track_caret(e, &rows);
            e.table_cols = col_cache;
            // 大纲高亮不在这里算 —— `update_active_outline`（渲染前的
            // `Editor::render` 里）是唯一所有者，判据与跳转锚点同源
            // （视口上部 1/3，见 `outline.rs`）。早先这里还有一份
            // 「视口最上面那条行」的旧判据，每帧把那份结果覆盖掉，
            // 侧栏与跳转的判定于是对不上。
            e.content_origin = origin_pt;
            e.viewport = viewport;
            e.content_left = left;
            e.content_width = content_w;
            e.rows = rows;
            // IME 候选框跟**本帧**几何走：输入法只在开始组字时问一次位置，
            // 之后的滚动 / 缩放 / 打字 / 折行若不主动推，候选窗就停在上一
            // 帧的位置。矩形变了才推（下一帧回调里经 `bounds_for_range`
            // 读的正是刚装进去的 `rows`）。
            if e.focused && ctx.view_mode != ViewMode::Split {
                let rect = e.caret_rect_at(e.ime_anchor());
                if rect != e.ime_rect {
                    e.ime_rect = rect;
                    window.invalidate_character_coordinates();
                }
            }
            e.perf.frame_us = paint_us;
            e.perf.shape_cache_hit_rate = hit_rate;
            e.perf.shape_cache = shape_stats;
            e.perf.visible_lines = visible;
            e.perf.total_lines = total_lines;
            e.perf.frames += 1;
        });
        // 结构编辑（插入/删除换行）把滚动跟随推迟到折行上报之后。
        // 此时 e.rows 已装入本帧的字形和几何，跟随不再读取编辑前的行。
        self.editor.update(cx, |e, cx| {
            if e.scroll_follow_pending {
                e.follow_caret_until_visible(cx);
            }
        });

        // PERF-02：本帧收口「输入 → 呈现」延迟。PERF 打印之后只剩
        // 少量尾部绘制，这里的时刻已覆盖几乎整个呈现过程。无编辑的
        // 帧归零 —— 统计侧只取非零值。
        self.close_input_latency(cx);

        // 性能探针。`ANTHEIA_PERF=1` 输出机器可读的一行一帧，
        // 交给 `scripts/bench.sh` 统计分位数 —— 界面上那个角标读不出数字。
        //
        // 输出必须**逐帧**且**格式固定**，否则统计脚本没法用。
        self.emit_perf_probes(cx);
    }
}
