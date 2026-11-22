//! 表格的几何与光标：哪一格、格内哪个字节、怎么在格间移动。
//!
//! ## 为什么单独一个文件
//!
//! 表格光标和正文光标**不是同一套几何**。正文里「点哪个字」是一个
//! 一维问题（`offset_for_point` 在行内定位）；表格里是二维的：
//! 先要找到「哪一行」，再在那一行的**单元格**里定位，而单元格的宽度
//! 取决于整列的排版结果（`table_cols` 缓存）。
//!
//! 这套二维逻辑自成体系，和正文的按键处理几乎不共享代码。放在主文件里
//! 会让 `handle_key` 的分支读起来更远 —— 这里单独收拢，主文件只留
//! 「按 Tab 走下一格」这个意图。

use super::*;

impl Editor {
    /// 查找鼠标附近的表格列边界。命中测试使用上一帧已经绘制的单元格几何，
    /// 所以拖动起点与实际看到的竖线完全一致，不再重复推导表格坐标。
    pub(crate) fn table_resize_hit(&self, pos: Point<Pixels>) -> Option<(crate::doc_view::TableCacheKey, usize, f32)> {
        let y = f32::from(pos.y);
        let mut best: Option<(f32, crate::doc_view::TableCacheKey, usize, f32)> = None;
        for row in &self.rows {
            if !row.is_table() || !row.box_.contains_y(y) {
                continue;
            }
            let x = f32::from(pos.x);
            let Some(key) = row.table_key else { continue };
            for cell in &row.cells {
                // 最后一列没有右侧可拖边界，避免把表格外的点击误判为调整。
                if cell.col + 1 >= row.cells.len() {
                    continue;
                }
                let distance = (x - (cell.x + cell.width)).abs();
                if distance > 6.0 {
                    continue;
                }
                if best.as_ref().is_none_or(|b| distance < b.0) {
                    best = Some((distance, key, cell.col, cell.width));
                }
            }
        }
        best.map(|(_, key, col, width)| (key, col, width))
    }

    /// 悬停点命中的溢出表格 + 应用 `dx` 后的新滚动量。
    /// 无表格 / 不溢出 / 光标不在表格水平范围附近 → None（放行给页面滚动）。
    pub(crate) fn table_scroll_target(
        &self,
        pos: Point<Pixels>,
        dx: f32,
    ) -> Option<(antheia_layout::BlockId, f32)> {
        let y = f32::from(pos.y);
        let row = self
            .rows
            .iter()
            .rev()
            .find(|r| r.has_cells() && r.box_.contains_y(y))?;
        let overflow = row.table_overflow();
        if overflow <= 0.0 {
            return None;
        }
        // 光标得在表格的水平范围附近（容差 40px：滚最右一列外面的空白
        // 也算在表上，与 `cell_at` 的「钳到最近一格」语义一致）。
        let scroll = row.table_scroll();
        let left = row.box_.text_left - scroll;
        let right = left + row.cells.iter().map(|c| c.width).sum::<f32>();
        let x = f32::from(pos.x);
        if !(x >= left - 40.0 && x <= right + 40.0) {
            return None;
        }
        Some((row.table_key?.id, (scroll + dx).clamp(0.0, overflow)))
    }

    /// 淘汰已不存在的表格列宽缓存。
    ///
    /// `TableCacheKey` 里带 `BlockId`（内容寻址），所以内容没变的表格
    /// 编辑之后 key 还是同一个 —— 用户拖好的列宽必须留住。会失效的只有
    /// 「那个块本身没了或被改写」的条目，按 id 集合过滤掉即可。
    ///
    pub(super) fn prune_table_cols(&mut self) {
        // 与 `TableCacheKey.id` 同一口径：**content_id**（见 doc_view）。
        let alive: std::collections::HashSet<antheia_layout::BlockId> =
            self.doc.layout().units.iter().map(|u| u.content_id).collect();
        self.table_cols.retain(|k, _| alive.contains(&k.id));
        self.table_widths_loaded.retain(|id, _| alive.contains(id));
        // 滚动量跟着表走：表格被改写产生新 id，旧滚动量就是垃圾
        self.table_scroll_x.retain(|id, _| alive.contains(id));
    }

    /// 换文档（打开 / 切标签 / 恢复草稿）时重置列宽状态，并把磁盘上
    /// 为这份文档存过的列宽装进来（BACKLOG F-05）。
    ///
    /// 调用点在 `install_document` 与 `load_tab_state` 里 —— 两处早先
    /// 都是 `table_cols.clear()`，那只清了会话内缓存，没装载存档。
    /// `path` 为 `None`（未命名草稿）没有可归档的键，装出来自然是空。
    pub(super) fn reset_table_widths(&mut self) {
        self.table_cols.clear();
        self.table_freeze = None;
        self.table_widths_loaded.clear();
        // 滚动量是会话内的浏览位置，换文档没有延续的意义
        self.table_scroll_x.clear();
        let Some(p) = self.path.as_ref() else {
            return;
        };
        for entry in crate::session::load_table_widths(&p.to_string_lossy()) {
            self.table_widths_loaded
                .insert(antheia_layout::BlockId(entry.id[0], entry.id[1]), entry.widths);
        }
    }

    /// 开始调整表格列宽。返回 `true` 表示本次鼠标按下已被列宽手势消费。
    pub fn begin_table_resize(&mut self, pos: Point<Pixels>) -> bool {
        let Some((key, col, width)) = self.table_resize_hit(pos) else {
            return false;
        };
        self.table_resize = Some(TableResize {
            key,
            col,
            start_x: f32::from(pos.x),
            start_width: width,
        });
        self.dragging = false;
        true
    }

    /// 按拖动距离更新列宽，并立即写回整张表共享的缓存。
    pub fn update_table_resize(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(resize) = &self.table_resize else { return };
        let width = (resize.start_width + f32::from(pos.x) - resize.start_x)
            .max(crate::doc_view::CELL_MIN_W);
        let cols = self.table_cols.entry(resize.key).or_default();
        if cols.len() <= resize.col {
            cols.resize(resize.col + 1, crate::doc_view::CELL_MIN_W);
        }
        if (cols[resize.col] - width).abs() > 0.25 {
            cols[resize.col] = width;
            cx.notify();
        }
    }

    pub fn end_table_resize(&mut self) {
        // 松手才落盘：鼠标没按在列边界上时这里每个 click 都会被调一次，
        // 不能每次点击都写文件。
        if self.table_resize.take().is_none() {
            return;
        }
        self.refresh_persisted_table_widths();
    }

    /// 把当前列宽并入「已存档」集合并按文档路径落盘（BACKLOG F-05）。
    ///
    /// 会话内的权威宽度先搬进 `table_widths_loaded` —— 之后就算换了
    /// 主题 / 字号让 `table_cols` 全体 miss，也从这里拿，而不是退回
    /// 自然列宽。未命名草稿没有路径键，只并入不落盘。
    pub(crate) fn refresh_persisted_table_widths(&mut self) {
        for (k, v) in &self.table_cols {
            self.table_widths_loaded.insert(k.id, v.clone());
        }
        let Some(p) = self.path.as_ref() else {
            return;
        };
        let entries: Vec<crate::session::TableWidthEntry> = self
            .table_widths_loaded
            .iter()
            .map(|(id, widths)| crate::session::TableWidthEntry {
                id: [id.0, id.1],
                widths: widths.clone(),
            })
            .collect();
        crate::session::save_table_widths(&p.to_string_lossy(), entries);
    }

    /// 某个点在**哪一格**里（返回这一格的源码区间）。
    ///
    /// 与 `offset_for_point` 共用 `rows` 同一套几何，但只回答「哪一格」，
    /// 不回答「格内哪个字节」—— 选中整格、双击选词、拖选起点都需要前者。
    pub(crate) fn cell_range_at_point(&self, pos: Point<Pixels>) -> Option<Range<usize>> {
        let y = f32::from(pos.y);
        let row = self
            .rows
            .iter()
            .rev()
            .find(|r| r.has_cells() && r.box_.contains_y(y))?;
        let cell = row.cell_at(f32::from(pos.x))?;
        Some(cell.src.clone())
    }

    pub fn handle_drag(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        // **标记切换的滚动锚定**：拖选让选区扫过的块切换 active，标记
        // 露出/隐藏会改变行高、推动内容位移。以**锚点行**（reveal 行，
        // 按下时固定）为锚：y 差补进滚动，视口不因标记切换而跳。
        // 旧 y 必须在选区切换（触发重排）**之前**取。
        let anchor_line = self.doc.line_index_of(self.drag_anchor);
        let anchor_old_y = anchor_line.map(|i| self.doc.y_of_line(i));
        let off = self.offset_for_point(pos);
        // 拖选里的「当前格」保持按下时那一格（见 `TableFocus` 的注释）。
        // 这里**不更新** `self.table_focus`，只更新选区头 —— 更新了就
        // 变成「焦点跟着鼠标跑」，矩形选区会在经过的每一格上重新定锚。
        self.doc.set_selection_raw(Selection {
            anchor: self.drag_anchor,
            head: off,
        });
        if let (Some(i), Some(oy)) = (anchor_line, anchor_old_y) {
            let delta = self.doc.y_of_line(i) - oy;
            if delta.abs() > 0.5 {
                let cur = f32::from(self.scroll.offset().y);
                self.scroll
                    .set_offset(point(self.scroll.offset().x, px(cur - delta)));
            }
        }
        cx.notify();
    }

    pub fn handle_release(&mut self) {
        self.dragging = false;
        // 松开后如果选区塌在一个点（单击），焦点就是光标所在格；
        // 矩形选区则保留按下时那一格。两种情况都靠 `table_focus()` 现算，
        // 这里只收「拖动中」标记，不动区间。
    }

    /// 表格按钮此刻该不该并入格式栏中组：编辑视图 + 光标在表格内。
    ///
    /// 拖选中按**锚点**判（`drag_anchor` 在按下那一刻固定）：拖选里
    /// head 进出表格如果让按钮组中途出现/消失，栏高跟着变、内容整体
    /// 位移，拖选路径全乱（表格 smoke 实测过）—— 锚点整个拖选期间
    /// 不变，天然稳定。
    pub(crate) fn table_tools_visible(&self) -> bool {
        if self.view_mode != crate::editor::ViewMode::Edit {
            return false;
        }
        let at = if self.dragging {
            self.drag_anchor
        } else {
            self.doc.selection().head
        };
        self.doc.table_position_at(at).is_some()
    }

    /// 测试专用：直接摆出「拖选中」状态。`dragging` / `drag_anchor`
    /// 是私有字段，顶层 smoke 摸不到；生产代码不走这里。
    #[cfg(test)]
    pub(crate) fn set_drag_state_for_test(&mut self, dragging: bool, anchor: usize) {
        self.dragging = dragging;
        self.drag_anchor = anchor;
    }

    /// 光标所在的表格行 —— 返回（`rows` 下标, `PaintedRow`）。
    ///
    /// 只认**画出来的**行（`has_cells`）：分隔行 `| --- |` 在 WYSIWYG 里
    /// 看不见，不能当导航目标。`rows` 只有视口附近那几十行，所以这里
    /// 天然只看得到屏幕上的表格行 —— 这正好是「Excel 里看得见的那一格」
    /// 的语义。
    pub(super) fn table_row_at(&self, offset: usize) -> Option<(usize, &PaintedRow)> {
        self.rows
            .iter()
            .enumerate()
            .find(|(_, r)| r.has_cells() && offset >= r.box_.src_start && offset <= r.box_.src_end)
    }

    /// 当前焦点所在的（`rows` 下标, 格下标）。
    ///
    /// 先看显式焦点，再看光标 —— 「Shift+点击把选区拖到表格外面」时
    /// 光标已经不在任何格子里，但用户心里当前格还是按下时那一格。
    pub(crate) fn table_focus(&self) -> Option<(usize, usize)> {
        if let Some(focus) = &self.table_focus
            && let Some((ri, _)) = self.table_row_at(focus.anchor_cell.start)
            && let Some(ci) = self.rows[ri].cell_index_at(focus.anchor_cell.start)
        {
            return Some((ri, ci));
        }
        let (ri, row) = self.table_row_at(self.doc.selection().head)?;
        Some((ri, row.cell_index_at(self.doc.selection().head)?))
    }

    /// 当前正在编辑的格子 `(逻辑行号, 列号)`，供 `paint_table_row` 画
    /// 「当前单元格」底色。`None` 就是「不在表格里」。
    pub fn active_cell(&self) -> Option<(usize, usize)> {
        let (ri, ci) = self.table_focus()?;
        Some((self.rows[ri].line, ci))
    }

    /// 表格的**矩形选区**在上一帧几何里覆盖的行列范围。
    ///
    /// 返回 `None` 表示「没有矩形选区」：选区不在表格里（拖到了表格
    /// 外面）、或者就在一个格子里（那是普通的文字选区，按格内文字画才对）。
    ///
    /// 只依赖 `rows`（上一帧几何）和 `doc.selection()`，不读任何额外的
    /// 坐标 —— 选区覆盖了哪些格子是绘制时现算的，存下来的只有一个
    /// 「焦点在哪一格」的**字节区间**。
    pub fn table_selection_span(&self) -> Option<TableSelectionSpan> {
        let sel = self.doc.selection();
        if sel.is_empty() {
            return None;
        }
        let (head_ri, head_row) = self.table_row_at(sel.head)?;
        let (anchor_ri, anchor_row) = self.table_row_at(sel.anchor)?;
        // 同一张表吗？不同表之间拖选没有矩形语义。用 **`block_index`**
        // 判而不用行号：表格部分滚出视口时行号会跳，块下标才是稳定判据。
        if head_row.plan.block_index != anchor_row.plan.block_index {
            return None;
        }
        // 焦点格 = 「按下时那一格」（拖拽中），否则就是选区锚点那一格。
        let (focus_ri, focus_off) = match &self.table_focus {
            Some(focus) => {
                // 焦点格必须在**当前这一帧的几何**里找得到（滚动 / 重排后
                // 的 `rows` 可能已经换了一批），找不到就退回锚点。
                let ri = self.table_row_at(focus.anchor_cell.start).map(|(ri, _)| ri);
                match ri {
                    Some(ri) => (ri, focus.anchor_cell.start),
                    None => (anchor_ri, sel.anchor),
                }
            }
            None => (anchor_ri, sel.anchor),
        };
        let focus_row = self.rows.get(focus_ri)?;
        let focus_ci = focus_row.cell_index_at(focus_off)?;
        let head_ci = head_row.cell_index_at(sel.head)?;
        if focus_ci == head_ci && focus_ri == head_ri {
            return None;
        }
        Some(TableSelectionSpan {
            head_row: head_ri,
            focus_row: focus_ri,
            head_col: head_ci,
            focus_col: focus_ci,
        })
    }

    /// 把光标挪到某一格的**内容开头**，并把它设为表格焦点。
    ///
    /// 落点选 `src.start`：`src` 已经剔掉了两侧空格与 `|`，所以它就是
    /// 格子里第一个字的位置。早先 `move_to_adjacent_cell` 的注释担心
    /// 「停在 `|` 上像跑出格子」，那个担心针对的是 `src.end`。
    pub(super) fn land_in_cell(&mut self, ri: usize, ci: usize, cx: &mut Context<Self>) {
        let Some(cell) = self.rows.get(ri).and_then(|r| r.cells.get(ci)) else {
            return;
        };
        let at = cell.src.start;
        let src = cell.src.clone();
        self.doc.set_selection_raw(Selection::caret(at));
        self.table_focus = Some(TableFocus::new(src));
        self.dragging = false;
        self.reset_caret_blink();
        self.caret_anim.idle_ms = 0.0;
        self.scroll_caret_into_view(cx);
        cx.notify();
    }

    /// 在 `rows` 里找下一个**显示出来的**表格行（跳过分隔行）。
    ///
    /// ⚠️ 不能用 `doc.table_position()` 那套行号：那是解析结果里的行号，
    /// 而这里要的是「屏幕上看得见的相邻行」。两者在分隔行是否占位、
    /// 表格是否部分滚出视口时会给出不同答案，而这个交互的全部意义就是
    /// 「看得见的那一格」。
    pub(super) fn next_table_row(&self, from: usize, forward: bool) -> Option<usize> {
        if forward {
            (from + 1..self.rows.len()).find(|&i| self.rows[i].has_cells())
        } else {
            (0..from).rev().find(|&i| self.rows[i].has_cells())
        }
    }

    /// 跨行时 ← / → 该落到的那一格：上一行的**最后一格** / 下一行的**第一格**。
    ///
    /// 只在「光标已经在行首第一格的开头 / 行尾最后一格的末尾」时才有意义，
    /// 但这里不做那个判断 —— 调用方（`table_character_target`）会先用
    /// `cells.get(index ± 1)` 试本行，本行没有邻居才用这个兜底。
    pub(super) fn cross_row_edge_cell(&self, ri: usize, forward: bool) -> Option<&PaintedCell> {
        let nr = self.next_table_row(ri, forward)?;
        let row = self.rows.get(nr)?;
        if forward {
            row.cells.first()
        } else {
            row.cells.last()
        }
    }

    /// 表格键盘导航：Tab / Shift+Tab / ↑ / ↓ 落到相邻格。
    ///
    /// ## 规则（对齐 Excel）
    ///
    /// - Tab / Shift+Tab：同一行里前后走，跨行会绕过去（行尾 Tab 到下一行
    ///   行首，行首 Shift+Tab 到上一行行尾）；在**表尾**按 Tab 追加一行
    /// - ↑ / ↓：同列上下走，**到边界时不跳** —— Excel 里按 ↓ 已经到底，
    ///   焦点留在原地。跳得太积极会让「在格子里用 ↑↓ 挪光标」变得不可能
    /// - ← / →：不在这里处理，格内字符间走由 `table_character_target`
    ///   管，只有走到格子两端才换格（那一步同样由它返回邻格落点）
    ///
    /// 返回 `true` 表示这次按键已被表格消费。
    /// 格内容折行时，↑/↓ 先在本格的**视觉行**之间移动。
    ///
    /// 返回目标文档偏移；`None` = 已经在格的边缘（首/末视觉行），
    /// 交给调用方走跨格导航。
    ///
    /// ## 为什么不能直接用跨格导航
    ///
    /// 早先 ↑/↓ 一律 `next_table_row` —— 格内容一旦折成两行，按 ↓
    /// 直接跳到下一行同列的格子，本格的第二行永远到不了；按 ↑ 同理
    /// 卡在格首。正文里折行段落的 ↑/↓ 是逐视觉行走的，格子里应该
    /// 同一套语义（Excel 也是）。
    ///
    /// 坐标全部取自格自己的 `WrappedLine`：光标的视觉行号 = 其
    /// `position_for_index` 的 y ÷ 行高；目标行上的落点用
    /// `index_for_position` 找**最接近当前 x** 的字形 —— 与正文的
    /// 纵向移动同一套手感。
    #[cfg(test)]
    pub(crate) fn table_vertical_move_available_for_test(&self) -> bool {
        self.table_focus().is_some() && self.rows[self.table_focus().unwrap().0].is_table()
    }

    pub(super) fn cell_vertical_move(&self, dir: i32) -> Option<usize> {
        let head = self.doc.selection().head;
        let (ri, _ci) = self.table_focus()?;
        let row = self.rows.get(ri)?;
        if !row.is_table() {
            return None;
        }
        let cell = row.cell_for_offset(head)?;
        let line = cell.lines.first()?;
        let lh = row.box_.line_height;
        // 光标在格可见文字里的下标与坐标
        let t = row.plan.text_index(head).saturating_sub(cell.text_at).min(line.len());
        let pos = line.position_for_index(t, px(lh))?;
        let k = (f32::from(pos.y) / lh).round() as i32;
        let target_k = k + dir;
        if target_k < 0 || target_k >= line.wrap_boundaries().len() as i32 + 1 {
            return None; // 出格：交给跨格导航
        }
        // 目标视觉行上找最接近当前 x 的落点。探针 y 取目标行的**中部**
        // —— `index_for_position` 按 y 整除行高定位视觉行，行中部必落
        // 在目标行上。
        //
        // ⚠️ 不要再用 `position_for_index(t2)` 反查 y 来"验证"落点：
        // 折行边界下标（上一行末尾 == 下一行开头共享的字节下标）反查
        // 时会返回**上一行**的 y —— 合法落点被误杀，↓ 永远出不了格
        // （测试 down_moves_within 抓住）。gpui 自己的点击命中用的就是
        // 这一个 `index_for_position`，直接采信。
        let probe_y = (target_k as f32 + 0.5) * lh;
        let t2 = match line.index_for_position(point(pos.x, px(probe_y)), px(lh)) {
            Ok(i) => i,
            Err(i) => i.min(line.len()),
        };
        let row_t = (cell.text_at + t2.min(line.len())).min(row.plan.text_len());
        Some(row.plan.src_index(row_t))
    }

    /// 表格里的 **↑/↓ 方向键**纵向导航（与 Enter 的「同列下一行」分开）。
    ///
    /// ① 先试本格内的视觉行移动（格内容折行时，`cell_vertical_move`）；
    /// ② 到了格的边缘 → 跨到上/下一个**显示行**的同列格
    ///    （`land_in_cell`：Excel 语义，落格首）；
    /// ③ 表格的边缘 → 交给通用纵向导航走出表格（上/下一段）。
    ///
    /// 早先 ↓/↑ 走的是普通行的 `move_vertical`：路径 ① 用的是**整行**
    /// 的 shape 结果，而表格行的格子是**各自独立折行**的 —— 在折行格
    /// 里按 ↓ 既到不了本格第二行，也到不了下一格（用户报的 bug）。
    pub(super) fn table_vertical_move(&mut self, down: bool, cx: &mut Context<Self>) {
        if let Some(off) = self.cell_vertical_move(if down { 1 } else { -1 }) {
            self.doc.set_selection_raw(Selection::caret(off));
        } else {
            let (ri, ci) = match self.table_focus() {
                Some(v) => v,
                None => return,
            };
            match self.next_table_row(ri, down) {
                Some(r) => {
                    let c = ci.min(self.rows[r].cells.len().saturating_sub(1));
                    self.land_in_cell(r, c, cx);
                }
                // 表格边缘：走出表格（上/下一段），交给通用导航
                None => {
                    let head = self.doc.selection().head;
                    let off = self.move_vertical(if down { "down" } else { "up" }, head, cx);
                    self.doc.set_selection_raw(Selection::caret(off));
                }
            }
        }
        self.reset_caret_blink();
        self.scroll_caret_into_view(cx);
        cx.notify();
    }

    pub(super) fn table_navigate(&mut self, step: TableNav, cx: &mut Context<Self>) -> bool {
        if self.view_mode == ViewMode::Source {
            return false;
        }
        let Some((ri, ci)) = self.table_focus() else {
            return false;
        };
        let cols = self.rows[ri].cells.len();
        let clamp_col =
            |row: usize, want: usize| want.min(self.rows[row].cells.len().saturating_sub(1));
        let target = match step {
            TableNav::NextCell => {
                if ci + 1 < cols {
                    Some((ri, ci + 1))
                } else if let Some(r) = self.next_table_row(ri, true) {
                    Some((r, 0))
                } else {
                    // 表尾 Tab：追加一行。**必须走文档层** —— 格子由源码
                    // 决定，视图层不能自己造一个格出来。
                    let revision = self.doc.revision();
                    if self.doc.table_tab(false) && revision != self.doc.revision() {
                        self.table_focus = None;
                        self.after_edit(cx);
                        return true;
                    }
                    None
                }
            }
            TableNav::PrevCell => {
                if ci > 0 {
                    Some((ri, ci - 1))
                } else {
                    self.next_table_row(ri, false)
                        .map(|r| (r, self.rows[r].cells.len().saturating_sub(1)))
                }
            }
            TableNav::Down => self.next_table_row(ri, true).map(|r| (r, clamp_col(r, ci))),
        };
        let Some((tr, tc)) = target else {
            return false;
        };
        self.land_in_cell(tr, tc, cx);
        true
    }

    /// 表格里在单元格之间前后跳转（Tab / Shift+Tab）。
    ///
    /// 不在表格里 → 返回 `false`，交给调用方决定（普通文本里 Tab 缩进）。
    pub(super) fn move_to_adjacent_cell(&mut self, backward: bool, cx: &mut Context<Self>) -> bool {
        self.table_navigate(
            if backward {
                TableNav::PrevCell
            } else {
                TableNav::NextCell
            },
            cx,
        )
    }
}
