//! 命中测试：窗口坐标 → 字节偏移，以及正文单击的分派。

use super::*;

impl Editor {
    /// 屏幕坐标 → 源码字节偏移。
    ///
    /// 走上一帧的 `rows`，再用 gpui 的 `index_for_position` 反查。
    /// **不做任何自己的几何计算** —— 这是「一次 shaping」原则的延伸：
    /// 画出来的和点出来的必须是同一套度量。
    pub fn offset_for_point(&self, pos: Point<Pixels>) -> usize {
        if self.rows.is_empty() {
            return 0;
        }
        let y = f32::from(pos.y);
        // 找那一行：RowBox 已经是窗口坐标，直接比 y
        let Some(row) = self
            .rows
            .iter()
            .rev()
            .find(|r| r.box_.contains_y(y))
            .or_else(|| {
                self.rows
                    .iter()
                    .filter(|r| r.box_.height > 0.0)
                    .min_by(|a, b| {
                        let distance =
                            |r: &PaintedRow| (r.box_.y_top - y).max(y - r.box_.y_bottom()).max(0.0);
                        distance(a).total_cmp(&distance(b))
                    })
            })
        else {
            return self.doc.len();
        };
        if y < row.box_.y_top {
            return row.box_.src_start;
        }
        if y >= row.box_.y_bottom() {
            return row.box_.src_end;
        }
        let Some(plan) = self.doc.layout().lines.get(row.line) else {
            return 0;
        };
        let lh = px(row.box_.line_height);
        let local_y = px(y - row.box_.y_top);

        // 表格行：先按 x 落到某一列，再在该列内部反查。
        //
        // 「哪一列」必须用**区间**判（`cell_at`），不能像早先那样按
        // 「离哪个格子的中心最近」—— 那样点在格内偏侧的位置会串到邻格，
        // 和用户看到的「我点的就是这个字」对不上。
        if row.is_table() {
            // 单元格与鼠标都使用窗口坐标，横向滚动已经体现在 cell.x。
            let fx = f32::from(pos.x);
            let Some(cell) = row.cell_at(fx) else {
                return row.box_.src_end;
            };
            // 单元格文字有自己的左边界（对齐余量 + `CELL_PAD_X`），
            // 必须减掉它，否则点出来的位置和画出来的字差一个常量。
            let local_x = px(fx - cell.text_x());
            let Some(line) = cell.lines.first() else {
                return cell.src.start;
            };
            // `index_for_position` 返回的是**字形簇**下标：点汉字正中会
            // 落在「中 | 文」之间，不会把多字节字符切开 —— 这一点由 gpui
            // 的字形层保证，我们只需要把结果夹在格子内。
            let t = match line.index_for_position(point(local_x, local_y), lh) {
                Ok(i) => i,
                Err(i) => i.min(line.len()),
            };
            return plan
                .src_index((cell.text_at + t).min(plan.text_len()))
                .clamp(cell.src.start, cell.src.end);
        }

        let local_x = f32::from(pos.x) - row.box_.text_left;

        // 折行的段落：`row.lines` **只有一条** `WrappedLine`，gpui 把
        // 各个视觉行藏在它的 `wrap_boundaries` 里（这一点 `paint_range`
        // 里已经写明了）。所以这里**不能**按 `row.lines` 循环去找视觉行
        // —— 那个循环只会跑第一个视觉行，点第 2 行及以后一律落到
        // `row.box_.src_end`（行尾）。
        //
        // 用户报的「单行文字多行显示时，无法通过鼠标选中中间段的文字」
        // 就是这个：点在折行后的段落中间，光标直接跳到段落末尾。
        //
        // 正确做法：把**整个行内 y**（`local_y`，已跨视觉行）直接交给
        // `index_for_position` —— 它本来就按 `WrappedLine` 的完整高度处理，
        // 不需要我们自己减 `top`。
        let Some(line) = row.lines.first() else {
            return row.box_.src_end;
        };
        let t = match line.index_for_position(point(px(local_x), local_y), lh) {
            Ok(i) => i,
            // Err(usize) 是「越界但给出应钳到的位置」
            Err(i) => i.min(line.len()),
        };
        plan.src_index(t.min(plan.text_len()))
    }

    /// 屏幕坐标 → 源码偏移（点击）。
    pub fn handle_click(
        &mut self,
        pos: Point<Pixels>,
        shift: bool,
        clicks: usize,
        cx: &mut Context<Self>,
    ) {
        #[cfg(test)]
        eprintln!("[dbg-click] pos=({},{}) clicks={clicks}", f32::from(pos.x), f32::from(pos.y));
        // 任何点击（包括下面提前返回的折叠 / 勾选 / 脚注跳转）都让光标回到常亮。
        self.reset_caret_blink();
        if self.is_editable()
            && self.view_mode == ViewMode::Edit
            && clicks == 1
            && self.toggle_callout_at(pos, cx)
        {
            return;
        }
        // 任务列表的方框：点它只翻转 `[x]`/`[ ]`，光标留在原地。
        //
        // 勾 todo 是「看一眼点一下」的动作，光标跳走会打断输入节奏。
        //
        // **必须走 `toggle_task_at`，不能用块级重写**：那个版本在
        // `replace` 之后没有把选区写回去，而换掉一个字符会改变文档长度，
        // `Document` 会把光标钳到新长度上 —— 用户看到的就是「点一下
        // 勾选框，光标跳到行尾」。`toggle_task_at` 内部存了旧选区并在
        // 改完后原样恢复，`antheia-doc` 那边有测试盯着这条。
        //
        // 命中用 `checkbox_hit` 而不是自己再判一次 `task_bounds`：
        // 前者带 `CHECKBOX_HIT_PAD` 的外扩，十几个像素的方框正好点得着。
        // 它返回的 `src_start` 逐行唯一 —— 嵌套任务的父子共享同一个
        // 顶层块下标，用下标定位会勾错行。
        if self.is_editable() && self.view_mode == ViewMode::Edit && clicks == 1 && !shift {
            if let Some(at) = self.checkbox_hit(pos)
                && self.doc.toggle_task_at(at)
            {
                self.dragging = false;
                // 勾选只改一个字符，视口/光标都不该动（`after_edit` 会
                // 把光标滚进视口 —— 用户先滚到别处再点勾选框时就是「跳」）。
                self.after_edit_keeping_view(cx);
                return;
            }
        }
        let off = self.offset_for_point(pos);
        // 脚注引用点击 → 跳到定义（双向，见 `footnote_jump_target`）。
        // 普通单击即可：`[^1]` 渲染成上标强调色，本身就是「可点」的
        // 视觉约定。跳的是**导航**动作，编辑/阅读模式都生效。
        if clicks == 1
            && !shift
            && let Some(target) = self.doc.footnote_jump_target(off)
        {
            self.scroll_to_offset(target, cx);
            return;
        }
        // 点在哪一格：**按下那一刻**就要定下来，后面拖选时以它为准。
        let cell = self.cell_range_at_point(pos);
        if shift {
            let sel = self.doc.selection();
            self.doc.set_selection_raw(Selection {
                anchor: sel.anchor,
                head: off,
            });
        } else if clicks >= 2 {
            // 格内选格内的：双击取格内这个词，三击取整格内容。
            //
            // `word_at` 会**越过格子边界**：表格的源码是
            // `| abc | def |`，词法切分把空格和 `|` 都当分隔符，所以
            // 光靠 `word_at` 得到的是「这个词」，但如果光标正好落在
            // `|` 上，它可能切出 `|` 本身。用格子区间再夹一次，
            // 就保证了「选中的东西一定在这格里面」。
            let range = match (cell.clone(), clicks) {
                (Some(cell), 2) => clamp_range(self.doc.word_at(off), &cell),
                (Some(cell), _) => cell,
                (None, 2) => self.doc.word_at(off),
                (None, _) => self.doc.line_range(off),
            };
            self.doc.set_selection_raw(Selection {
                anchor: range.start,
                head: range.end,
            });
        } else {
            // 单击：光标落在**点到的那个字符之间**（不是格首）。
            //
            // 这是「精确到具体位置」的核心：`off` 来自 `offset_for_point`，
            // 它读的是 gpui 排版结果 `index_for_position` —— 和真正画字
            // 用的是同一套度量，所以点的位置就是字形的位置。这里再做一次
            // 字符边界吸附，保证汉字不会被切开（`offset_for_point` 已经
            // 夹在格子内，`floor_boundary` 再夹在字符边界上）。
            self.doc
                .set_selection_raw(Selection::caret(self.doc.floor_boundary(off)));
        }
        self.table_focus = cell.map(TableFocus::new);
        self.sync_media_heights();
        self.sync_collapsed_callouts();
        self.drag_anchor = self.doc.selection().anchor;
        self.dragging = clicks < 2;
        self.reset_caret_blink();
        cx.notify();
    }



    // ── 复制 / 剪切 / 粘贴 ─────────────────────────────

    // ── 按键 ────────────────────────────────────────────

}

// ═══════════════════════════════════════════════════════════════
//  光标动画
// ═══════════════════════════════════════════════════════════════
