//! 光标的水平移动（`move_caret`）与上下移动（`move_vertical`，按上一帧 rows 反查同一视觉列）。

use super::*;

impl Editor {
    pub(crate) fn move_caret(&mut self, dir: &str, shift: bool, ctrl: bool, cx: &mut Context<Self>) {
        self.reset_caret_blink();

        let sel = self.doc.selection();
        let head = sel.head;
        let mut target = match dir {
            "left" => {
                if !shift && !sel.is_empty() {
                    sel.start()
                } else {
                    // 一步跳过整个 marker：snap 之后自然实现
                    self.doc.snap_offset(if ctrl {
                        self.doc.previous_word(head)
                    } else {
                        prev_char(&self.doc, head)
                    })
                }
            }
            "right" => {
                if !shift && !sel.is_empty() {
                    sel.end()
                } else {
                    if ctrl {
                        self.doc.next_word(head)
                    } else {
                        next_char(&self.doc, head)
                    }
                }
            }
            "up" | "down" => {
                // 表格格内（含折行格）：走表格专用纵向导航
                //（本格视觉行 → 同列下一格 → 走出表格）。
                if !shift
                    && self.view_mode == ViewMode::Edit
                    && self.doc.table_position().is_some()
                    && self.table_focus().is_some()
                {
                    self.table_vertical_move(dir == "down", cx);
                    return;
                }
                self.move_vertical(dir, head, cx)
            }
            "home" if ctrl => 0,
            "end" if ctrl => self.doc.len(),
            "home" => self.doc.line_range(head).start,
            "end" => self.doc.line_range(head).end,
            _ => head,
        };
        // ── 表格里的左右 ───────────────────────────────
        //
        // `table_character_target` 负责「格内逐字素走」，并且**在到达
        // 格子两端时返回邻格落点**（Excel：←/→ 在格边才换格）。
        //
        // 但表格源码里两个格子之间隔着 ` | `，终点的吸附规则和普通文本
        // 不同：普通行按 `line_range(head)` 取整行，落一步就到下一行；
        // 表格里如果不管它，光标会先落进 A 格的 `|` 与空格里 —— 那一段
        // 是**看不见的**，视觉上就是「按 → 两次，光标消失了一下又出现
        // 在下一格」。所以格内一律交给 `table_character_target` 收口。
        if self.view_mode == ViewMode::Split {
            let next = Selection { anchor: if shift { sel.anchor } else { target }, head: target };
            self.doc.set_selection_raw(next);
            self.scroll_caret_into_view(cx);
            cx.notify();
            return;
        }
        if let Some((ri, row)) = self.table_row_at(head) {
            if shift || sel.is_empty() || matches!(dir, "home" | "end") {
                // 跨行时给它「上一行最后一格 / 下一行第一格」。
                // 这一步必须在这里算：`table_character_target` 只有一排
                // 格子的视角，不知道行在哪里，更不知道要跳过分隔行。
                let next_cell = match dir {
                    "left" => self.cross_row_edge_cell(ri, false),
                    "right" => self.cross_row_edge_cell(ri, true),
                    _ => None,
                };
                if let Some(at) = table_character_target(
                    &self.doc,
                    &row.cells,
                    head,
                    dir,
                    ctrl,
                    next_cell,
                ) {
                    target = at;
                }
            }
        }
        let next = if shift {
            Selection {
                anchor: sel.anchor,
                head: target,
            }
        } else {
            Selection::caret(target)
        };
        // 选区切换会让新旧两块的标记露出 / 隐藏、媒体块切换「源码 + 渲染」，
        // 上方行高随之变化。以**光标新落点那一行**为锚（行号不随选区变），
        // 差值补进滚动 —— 早先方向键这条路完全没有锚定，进出公式 / 图片
        // 块时整页上下跳（STABILITY R3）。
        let anchor = self.doc.line_index_of(next.head);
        self.with_view_anchor(anchor, |e| {
            e.doc.set_selection_raw(next);
            e.sync_media_heights();
        });
        // 键盘移动之后「当前格」要跟着光标走 —— 否则方向键走到邻格，
        // 高亮还停在上一个格上。注意只在**真的换了格**时才改：
        // Shift+左/右 扩选到邻格时「焦点」应当留在起点那一格（Excel 的
        // 选择区域就是这样，锚点不动、活动端跟着扩）。
        if let Some((ri, _)) = self.table_row_at(target)
            && let Some(ci) = self.rows[ri].cell_index_at(target)
            && self
                .table_focus
                .as_ref()
                .map(|f| f.anchor_cell != self.rows[ri].cells[ci].src)
                .unwrap_or(true)
            && (!shift || sel.is_empty())
        {
            // 方向键是「换格」而不是「扩格」：焦点直接跟着走。
            let src = self.rows[ri].cells[ci].src.clone();
            self.table_focus = Some(TableFocus::new(src));
        }
        self.caret_anim.idle_ms = 0.0;
        self.scroll_caret_into_view(cx);
        cx.notify();
    }

    /// 上下移动。按**视觉行**走，而不是逻辑行。
    ///
    /// 一个逻辑行折行后会变成多个视觉行，但 `layout().lines` 与 `row_boxes`
    /// 里都只有**一条** —— 折行是 gpui 字形层内部的事（`WrappedLine` 用
    /// `wrap_boundaries` 记断点）。早先按逻辑行上下移动，折行出来的那几行
    /// 被整段跳过：症状是「一行字超出宽度折到下一行后，光标按 ↓ 却下不去」。
    ///
    /// 现在借 `WrappedLine::position_for_index` / `closest_index_for_position`
    /// 在视觉行之间走 —— 与绘制光标、命中测试用的是**同一套度量**
    /// （「一次 shaping」原则）。横向位置按**像素**保留：折行后各行行首的
    /// 字节数不同，按字节列映射会横向乱跳。
    ///
    /// 横向目标是**记住的列**（[`Editor::vertical_goal_x`]）：连按 ↓ 穿过
    /// 短行、空行、表格时，回到长行上光标仍回到最初那一列（Typora 同款）。
    pub(crate) fn move_vertical(&mut self, dir: &str, head: usize, _cx: &mut Context<Self>) -> usize {
        if self.view_mode == ViewMode::Split {
            return self.source_vertical_target(dir == "down", head);
        }
        let Some(geom) = crate::doc_view::caret_geom(&self.rows, head) else {
            return head;
        };
        let goal = self.live_vertical_goal(head);
        let goal_x = goal.map_or(f32::from(geom.rect.origin.x), |g| g.x);
        let (target, line) =
            self.vertical_target_at(dir == "down", head, goal_x, goal.map(|g| g.line));
        self.remember_vertical_goal(goal_x, target, line);
        target
    }

    /// 返回 `(落点, 落点所在视觉行)`；`cur_line` 是上次纵向移动记住的
    /// 当前视觉行（见 [`super::VerticalGoal`]），没有就按光标几何推。
    fn vertical_target_at(
        &self,
        down: bool,
        head: usize,
        goal_x: f32,
        cur_line: Option<usize>,
    ) -> (usize, usize) {
        // 光标所在的逻辑行。交界处取**下**一行 —— 与 `caret_row` 一致，
        // 否则光标刚好落在折行点（上一行末尾 == 下一行开头）时按 ↓ 会原地不动。
        let Some(cur) = self
            .rows
            .iter()
            .rposition(|r| head >= r.box_.src_start && head <= r.box_.src_end)
        else {
            return (head, 0);
        };
        let row = &self.rows[cur];
        let lh = px(row.box_.line_height);
        let Some(pos) = row.caret_pos(head, lh) else {
            return (head, 0);
        };
        // 横向目标用**窗口坐标**的 x：跨逻辑行时两行缩进可能不同，
        // 若按「行内 x」保留，光标会随缩进整体平移。
        let visual = row.visual_lines();
        let sub = cur_line.unwrap_or_else(|| {
            ((f32::from(pos.y) - row.box_.y_top) / f32::from(lh))
                .round()
                .max(0.0) as usize
        });

        // ① 还在本逻辑行内 —— 只换视觉行。
        // ⚠️ 表格行**不走这里**：格子是各自独立折行的，整行 shape 的
        // 视觉行坐标与格子的对不上 —— 折行格里按 ↓ 会落进「整行文本」
        // 的错误位置（用户报「没法换到本格的下一行」）。格内移动由
        // `cell_vertical_move` 处理（见 move_caret 的拦截）。
        if !row.is_table()
            && let VerticalTarget::SameLine(next_sub) = vertical_target(down, sub, visual)
        {
            let Some(line) = row.lines.first() else {
                return (head, 0);
            };
            let y = px(next_sub as f32 * f32::from(lh));
            let x = px((goal_x - row.box_.text_left).max(0.0));
            let idx = visual_index_at(line, x, y, lh);
            let at = row
                .plan
                .snap_out_of_gaps(row.plan.src_index(idx).min(row.box_.src_end));
            return (at, next_sub);
        }

        // ② 跨到上/下一个逻辑行 —— 落在它的最后一个/第一个视觉行
        //
        // 候选行**必须跳过表格分隔行** `| --- |`：它在 WYSIWYG 里根本不
        // 显示，光标落上去就等于「按一下方向键光标消失了」。早先的
        // `eligible` 就是干这个的，保留。
        let eligible = |r: &&PaintedRow| !r.plan.table.as_ref().is_some_and(|t| t.delimiter);
        let next = if down {
            self.rows[cur + 1..].iter().find(eligible)
        } else {
            self.rows[..cur].iter().rev().find(eligible)
        };
        let Some(next) = next else {
            return (head, sub);
        };
        let nlh = px(next.box_.line_height);
        if next.is_table() {
            // 跨行进入表格：列按**像素区间**找（`cell_at`），与命中测试
            // 用的是同一个函数 —— 早先这里自己写了一份「离中心最近」，
            // 与命中测试的判据不一致，于是「按 ↓ 落到的格」和「鼠标点
            // 同一位置落到格」会差一格。
            let Some(cell) = next.cell_at(goal_x) else {
                return (head, sub);
            };
            // 折行的单元格：进入表格时落到**这一段的第一行**（向上则是
            // 最后一行），横向贴着目标列。
            return next.cell_offset_at(cell, goal_x, !down);
        }
        let Some(nline) = next.lines.first() else {
            return (head, sub);
        };
        let n_sub = if down {
            0
        } else {
            next.visual_lines().saturating_sub(1)
        };
        let y = px(n_sub as f32 * f32::from(nlh));
        let x = px((goal_x - next.box_.text_left).max(0.0));
        let idx = visual_index_at(nline, x, y, nlh);
        let at = next
            .plan
            .snap_out_of_gaps(next.plan.src_index(idx).min(next.box_.src_end));
        (at, n_sub)
    }
}
