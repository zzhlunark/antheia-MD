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
    pub(super) fn table_resize_hit(&self, pos: Point<Pixels>) -> Option<(crate::doc_view::TableCacheKey, usize, f32)> {
        let y = f32::from(pos.y);
        let x = f32::from(pos.x);
        let mut best: Option<(f32, crate::doc_view::TableCacheKey, usize, f32)> = None;
        for row in &self.rows {
            if !row.is_table() || !row.box_.contains_y(y) {
                continue;
            }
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

    /// 淘汰已不存在的表格列宽缓存，并兜一个条数上限（BACKLOG B5）。
    ///
    /// `TableCacheKey` 里带 `BlockId`（内容寻址），所以内容没变的表格
    /// 编辑之后 key 还是同一个 —— 用户拖好的列宽必须留住。会失效的只有
    /// 「那个块本身没了或被改写」的条目，按 id 集合过滤掉即可。
    ///
    /// 上限是兜底：反复改写表格块会不断产生新 key，不清会让会话内的
    /// map 无限长大（每个值是一条列宽向量）。
    pub(super) fn prune_table_cols(&mut self) {
        const MAX_ENTRIES: usize = 64;
        let alive: std::collections::HashSet<antheia_layout::BlockId> =
            self.doc.layout().units.iter().map(|u| u.id).collect();
        self.table_cols.retain(|k, _| alive.contains(&k.id));
        self.table_widths_loaded.retain(|id, _| alive.contains(id));
        if self.table_cols.len() > MAX_ENTRIES {
            // 超了就整份丢掉重建，而不是挑着删：这里没有可靠的
            // 「最近使用」信息，挑着删可能刚好删掉正在看的这张表。
            self.table_cols.clear();
        }
        if self.table_widths_loaded.len() > MAX_ENTRIES {
            self.table_widths_loaded.clear();
        }
    }

    /// 换文档（打开 / 切标签 / 恢复草稿）时重置列宽状态，并把磁盘上
    /// 为这份文档存过的列宽装进来（BACKLOG F-05）。
    ///
    /// 调用点在 `install_document` 与 `load_tab_state` 里 —— 两处早先
    /// 都是 `table_cols.clear()`，那只清了会话内缓存，没装载存档。
    /// `path` 为 `None`（未命名草稿）没有可归档的键，装出来自然是空。
    pub(super) fn reset_table_widths(&mut self) {
        self.table_cols.clear();
        self.table_widths_loaded.clear();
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
    pub(super) fn cell_range_at_point(&self, pos: Point<Pixels>) -> Option<Range<usize>> {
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
        let off = self.offset_for_point(pos);
        // 拖选里的「当前格」保持按下时那一格（见 `TableFocus` 的注释）。
        // 这里**不更新** `self.table_focus`，只更新选区头 —— 更新了就
        // 变成「焦点跟着鼠标跑」，矩形选区会在经过的每一格上重新定锚。
        self.doc.set_selection_raw(Selection {
            anchor: self.drag_anchor,
            head: off,
        });
        cx.notify();
    }

    pub fn handle_release(&mut self) {
        self.dragging = false;
        // 松开后如果选区塌在一个点（单击），焦点就是光标所在格；
        // 矩形选区则保留按下时那一格。两种情况都靠 `table_focus()` 现算，
        // 这里只收「拖动中」标记，不动区间。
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
