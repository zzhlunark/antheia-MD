//! 表格单元格交互：按点取单元格、拖选、焦点 / 活动单元格与跨行 / 纵向 / 相邻单元格移动。

use super::*;

impl Editor {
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
        // 标记切换由 doc_view 的统一滚动锚保持视口稳定。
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
    pub(crate) fn table_row_at(&self, offset: usize) -> Option<(usize, &PaintedRow)> {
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

    /// 在 `rows` 里找下一个**显示出来的**表格行（跳过分隔行）。
    ///
    /// ⚠️ 不能用 `doc.table_position()` 那套行号：那是解析结果里的行号，
    /// 而这里要的是「屏幕上看得见的相邻行」。两者在分隔行是否占位、
    /// 表格是否部分滚出视口时会给出不同答案，而这个交互的全部意义就是
    /// 「看得见的那一格」。
    pub(crate) fn next_table_row(&self, from: usize, forward: bool) -> Option<usize> {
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
    pub(crate) fn cross_row_edge_cell(&self, ri: usize, forward: bool) -> Option<&PaintedCell> {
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

    pub(crate) fn cell_vertical_move(
        &self,
        dir: i32,
        goal_x: f32,
        cur_line: Option<usize>,
    ) -> Option<(usize, usize)> {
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
        // 折行点上的偏移被 `position_for_index` 报成上一视觉行的行尾：
        // 刚由 ↑/↓ 落到这里时以记住的视觉行为准（见 `VerticalGoal`）。
        let k = match cur_line {
            Some(l) => l as i32,
            None => (f32::from(line.position_for_index(t, px(lh))?.y) / lh).round() as i32,
        };
        let target_k = k + dir;
        if target_k < 0 || target_k >= line.wrap_boundaries().len() as i32 + 1 {
            return None; // 出格：交给跨格导航
        }
        let probe_y = (target_k as f32 + 0.5) * lh;
        let x = px((goal_x - cell.text_x()).max(0.0));
        let t2 = match line.index_for_position(point(x, px(probe_y)), px(lh)) {
            Ok(i) => i,
            Err(i) => i.min(line.len()),
        };
        let row_t = (cell.text_at + t2.min(line.len())).min(row.plan.text_len());
        // ⚠️ 行 `text` 是各格文字**拼接**的：甲格末尾的下标 == 乙格开头的
        // 下标（同一个数），`src_index` 在这个边界上取到的是**下一格**的
        // 源码位置。格内移动的落点必须钳回本格的 src 区间 —— 末视觉行
        // 行尾落点才能停在本格末尾，而不是跳进右边的格子（用户报的 bug）。
        // 与 `move_vertical` 跨进表格时的 `.clamp(cell.src.start, cell.src.end)`
        // 是同一套约定。
        Some((
            row.plan
                .src_index(row_t)
                .clamp(cell.src.start, cell.src.end),
            target_k as usize,
        ))
    }

    /// 表格里的 **↑/↓ 方向键**纵向导航（与 Enter 的「同列下一行」分开）。
    ///
    /// ① 先试本格内的视觉行移动（格内容折行时，`cell_vertical_move`）；
    /// ② 到了格的边缘 → 跨到上/下一个**显示行**的同列格
    ///    （`PaintedRow::cell_offset_at`：按目标列落点，向上进入落末视觉行）；
    /// ③ 表格的边缘 → 交给通用纵向导航走出表格（上/下一段）。
    ///
    /// 早先 ↓/↑ 走的是普通行的 `move_vertical`：路径 ① 用的是**整行**
    /// 的 shape 结果，而表格行的格子是**各自独立折行**的 —— 在折行格
    /// 里按 ↓ 既到不了本格第二行，也到不了下一格（用户报的 bug）。
    ///
    /// 三步都按**记住的目标列**落点（[`Editor::vertical_goal_x`]）：高矮
    /// 不一、折行不同的格子之间上下走，光标停在视觉上同一列，而不是
    /// 一律跳回格首。
    pub(crate) fn table_vertical_move(&mut self, down: bool, cx: &mut Context<Self>) {
        let head = self.doc.selection().head;
        let Some(geom) = crate::doc_view::caret_geom(&self.rows, head) else {
            return;
        };
        let goal = self.live_vertical_goal(head);
        let goal_x = goal.map_or(f32::from(geom.rect.origin.x), |g| g.x);
        let cur_line = goal.map(|g| g.line);
        if let Some((off, line)) = self.cell_vertical_move(if down { 1 } else { -1 }, goal_x, cur_line) {
            self.doc.set_selection_raw(Selection::caret(off));
            self.remember_vertical_goal(goal_x, off, line);
        } else {
            let (ri, ci) = match self.table_focus() {
                Some(v) => v,
                None => return,
            };
            match self.next_table_row(ri, down) {
                Some(r) => {
                    let row = &self.rows[r];
                    let cell = &row.cells[ci.min(row.cells.len() - 1)];
                    let (off, line) = row.cell_offset_at(cell, goal_x, !down);
                    self.table_focus = Some(TableFocus::new(cell.src.clone()));
                    self.doc.set_selection_raw(Selection::caret(off));
                    self.remember_vertical_goal(goal_x, off, line);
                }
                // 表格边缘：走出表格（上/下一段），交给通用导航
                None => {
                    let off = self.move_vertical(if down { "down" } else { "up" }, head, cx);
                    self.doc.set_selection_raw(Selection::caret(off));
                }
            }
        }
        self.reset_caret_blink();
        self.scroll_caret_into_view(cx);
        cx.notify();
    }

    pub(crate) fn move_to_adjacent_cell(&mut self, backward: bool, cx: &mut Context<Self>) -> bool {
        if self.view_mode != ViewMode::Edit {
            return false;
        }
        let revision = self.doc.revision();
        if !self.doc.table_tab(backward) {
            return false;
        }
        self.table_focus = None;
        if revision != self.doc.revision() {
            self.after_edit(cx);
        } else {
            self.scroll_caret_into_view(cx);
            cx.notify();
        }
        true
    }
}
