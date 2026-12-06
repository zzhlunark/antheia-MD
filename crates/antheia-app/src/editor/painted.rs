//! `PaintedRow` / `PaintedCell`：上一帧绘制留下的行几何，命中测试与光标反查读它。

use super::*;

/// 一帧里画过的行。命中测试、光标定位、IME 候选框定位全靠它。
///
/// 三样东西缺一不可：
/// - `box_`：**几何**（窗口坐标）。由 `antheia_doc::row_boxes` 统一产出。
/// - `plan`：排版计划（要什么样式、什么标记）。
/// - `lines`：gpui 排版结果（字形与字节↔x 映射）。
pub struct PaintedRow {
    pub line: usize,
    pub box_: RowBox,
    pub plan: antheia_layout::LinePlan,
    pub lines: Rc<Vec<WrappedLine>>,
    /// 表格行才有内容。
    pub cells: Vec<PaintedCell>,
    pub language: Option<Rc<Vec<WrappedLine>>>,
    pub formulas: Vec<crate::inline_math::FormulaSpan>,
    pub media: bool,
    /// 当前表格行对应的整表列宽缓存键。
    pub(crate) table_key: Option<crate::doc_view::TableCacheKey>,
}

/// 表格里画出来的一个单元格。
///
/// 列宽是**整张表统一算出来的**：同一列在所有行里必须对齐，
/// 否则「名称 / 苹果 / 香蕉」三行的文字会左右错开。
pub struct PaintedCell {
    /// 第几列
    pub col: usize,
    /// 单元格内容的源码区间
    pub src: std::ops::Range<usize>,
    /// 列左边界（窗口坐标）
    pub x: f32,
    /// 列宽
    pub width: f32,
    pub align: antheia_markdown::Align,
    /// 本单元格文字在行 `text` 里的起始下标（用于字节映射）
    pub text_at: usize,
    /// 单元格按当前列宽折行；WrappedLine 内含多个视觉行。
    pub lines: Rc<Vec<WrappedLine>>,
    pub formulas: Vec<crate::inline_math::FormulaSpan>,
}

impl PaintedCell {
    /// 单元格里**文字**的左边界（窗口坐标）。
    ///
    /// 绘制、光标、命中测试、选区**必须全部读这一个值**。之前是各自算各自的：
    /// 绘制加了 `CELL_PAD_X` 与对齐余量，而光标与命中测试直接用 `self.x`
    /// —— 于是表格里的光标恒定偏左（左对齐偏 `CELL_PAD_X`，右对齐偏一整个
    /// `slack`），点哪个字都对不上。同一个量出现第二份算法，迟早会分叉。
    pub fn text_x(&self) -> f32 {
        let natural = self
            .lines
            .first()
            .map(|l| f32::from(l.width()))
            .unwrap_or(0.0);
        let slack = (self.width - natural).max(0.0);
        match self.align {
            // 右对齐同样留出右侧内边距，不贴格线
            antheia_markdown::Align::Right => {
                self.x + (self.width - crate::doc_view::CELL_PAD_X - natural).max(crate::doc_view::CELL_PAD_X)
            }
            antheia_markdown::Align::Center => self.x + slack / 2.0,
            _ => self.x + crate::doc_view::CELL_PAD_X,
        }
    }

    pub fn visual_lines(&self) -> usize {
        self.lines
            .first()
            .map(|line| line.wrap_boundaries().len() + 1)
            .unwrap_or(1)
    }
}

impl PaintedRow {
    pub fn new(box_: RowBox, plan: &antheia_layout::LinePlan, lines: Rc<Vec<WrappedLine>>) -> Self {
        Self {
            line: box_.line,
            box_,
            plan: plan.clone(),
            lines,
            cells: Vec::new(),
            language: None,
            formulas: Vec::new(),
            media: false,
            table_key: None,
        }
    }

    /// 这一行折成了**几个视觉行**。
    ///
    /// ⚠️ **不是 `self.lines.len()`**。
    ///
    /// gpui 的一个 `WrappedLine` 内部就装下了所有折行后的视觉行
    /// （靠 `wrap_boundaries` 记录断点），所以 `lines.len()` 永远是 1。
    /// 曾经拿它当折行数回报给几何层，结果几何层以为每行都是 1 行，
    /// 于是一行折成 4 行的段落会**盖住它后面的三行** ——
    /// 用户报「会吞后面的文字」，而且滚动范围也跟着算错。
    pub fn visual_lines(&self) -> usize {
        if self.is_table() {
            return self
                .cells
                .iter()
                .map(PaintedCell::visual_lines)
                .max()
                .unwrap_or(1);
        }
        self.lines
            .first()
            .map(|l| l.wrap_boundaries().len() + 1)
            .unwrap_or(1)
    }

    pub fn is_table(&self) -> bool {
        self.plan.table.is_some() && !self.plan.table.as_ref().unwrap().delimiter
    }

    /// **一个视觉行**的高度（px）。
    ///
    /// 从 `box_.line_height` 来，而不是 `box_.height / 视觉行数`：
    /// `height` 是 app 层按字形实测算出来的总高，里面混了 `+4.0` 的字形
    /// 余量，除下来每行会比真实行高略大；而画字形、摆光标用的都是
    /// `line_height`。选区矩形必须和字形同一套行高，否则多行选区块
    /// 之间会出现一道道缝。
    pub fn visual_height(&self) -> f32 {
        self.box_.line_height
    }

    /// 表格里这个偏移落在**哪一格**（格下标，不是列号）。
    ///
    /// 判据是 `[src.start, src.end]` 闭区间 —— 格尾那个位置既是上一格的
    /// 末尾也是下一格开头前面的位置，取 `<=` 才不会在 `|` 左边漏一格。
    pub fn cell_index_at(&self, offset: usize) -> Option<usize> {
        self.cells
            .iter()
            .position(|c| offset >= c.src.start && offset <= c.src.end)
    }

    /// 点在哪一格上。**按 x 区间找，不按「中心距离」找**。
    ///
    /// 早先 `offset_for_point` 用的是「离哪个格子的中心最近」，于是点
    /// 最左一格的左半边会落到左边一个不存在的区域、点最右格的右边界会
    /// 串到邻格。Excel 的语义是「点在格子的矩形内就是这一格」，所以这里
    /// 用 `[x, x + width)` 判，格外的 x 钳到最近的那一格（点表格右侧的
    /// 空白不该掉到表格外面去）。
    pub fn cell_at(&self, x: f32) -> Option<&PaintedCell> {
        if self.cells.is_empty() {
            return None;
        }
        self.cells
            .iter()
            .find(|c| x >= c.x && x < c.x + c.width)
            .or_else(|| {
                if x < self.cells[0].x {
                    self.cells.first()
                } else {
                    self.cells.last()
                }
            })
    }

    /// 本行是不是**要显示**的表格行：分隔行 `| --- |` 在 WYSIWYG 里不画，
    /// 键盘导航、矩形选区都必须跳过它 —— 跳过之后才不会出现「按 ↓ 落在
    /// 一条看不见的行上」。
    pub fn has_cells(&self) -> bool {
        self.is_table() && !self.cells.is_empty()
    }

    /// 本表格行当前的水平滚动量（像素）。
    ///
    /// `cells[0].x` 是 `layout_table_cells` 已经减过 scroll 的**屏幕位**，
    /// 与 `box_.text_left` 的差就是 scroll 本身 —— 绘制、命中、光标全从
    /// 这一个量派生，不存在第二份滚动状态可漂移。
    pub fn table_scroll(&self) -> f32 {
        match self.cells.first() {
            Some(c) => (self.box_.text_left - c.x).max(0.0),
            None => 0.0,
        }
    }

    /// 本表超出可用宽度的部分；> 0 才有得滚。
    pub fn table_overflow(&self) -> f32 {
        if !self.is_table() || self.cells.is_empty() {
            return 0.0;
        }
        let total: f32 = self.cells.iter().map(|c| c.width).sum();
        (total - self.plan.content_width).max(0.0)
    }

    /// 光标所在单元格。落在单元格之间的 `|` 上时取最近的一个。
    pub(crate) fn cell_for_offset(&self, offset: usize) -> Option<&PaintedCell> {
        self.cells
            .iter()
            .find(|c| offset >= c.src.start && offset <= c.src.end)
            .or_else(|| {
                self.cells
                    .iter()
                    .min_by_key(|c| c.src.start.abs_diff(offset).min(c.src.end.abs_diff(offset)))
            })
    }
    /// 格内离窗口 x `goal_x` 最近的落点：首视觉行，或（`last_line`）末视觉行。
    /// ↑/↓ 进入、穿过表格时用它保住目标列；是 [`Self::caret_pos`] 表格分支的逆。
    /// 返回 `(落点, 落点在格内的视觉行)`。
    pub(crate) fn cell_offset_at(
        &self,
        cell: &PaintedCell,
        goal_x: f32,
        last_line: bool,
    ) -> (usize, usize) {
        let sub = if last_line { cell.visual_lines().saturating_sub(1) } else { 0 };
        let Some(line) = cell.lines.first() else {
            return (cell.src.start, 0);
        };
        let lh = px(self.box_.line_height);
        let x = px((goal_x - cell.text_x()).max(0.0));
        let idx = visual_index_at(line, x, px(sub as f32 * f32::from(lh)), lh);
        let at = self
            .plan
            .src_index(cell.text_at + idx)
            .clamp(cell.src.start, cell.src.end);
        (at, sub)
    }

    /// 某个字节偏移在屏幕上的位置（窗口坐标）。表格行走单元格坐标。
    ///
    /// 返回的是 `Point` 而不是只有 `x` —— **折行后的 `y` 不是行顶**。
    ///
    /// gpui 的一个 `WrappedLine` 内部就装下了折行后的所有视觉行
    /// （`wrap_boundaries` 记断点），`position_for_index` 返回的 `y`
    /// 正是「第几个视觉行 × 行高」。早先只取 `x`、`y` 一律用
    /// `box_.y_top`，于是折成 4 行的段落里，落在第 3 个视觉行的光标
    /// 被画在段落**顶部** —— 看起来就是「光标到不了折行出来的那几行」。
    /// 同一个量出现第二份算法，迟早会分叉（见 `AGENTS.md` 的几何约定）。
    pub fn caret_pos(&self, offset: usize, line_height: Pixels) -> Option<Point<Pixels>> {
        if self.is_table() {
            let cell = self.cell_for_offset(offset)?;
            let t = self.plan.text_index(offset).saturating_sub(cell.text_at);
            let t = t.min(cell.lines.first().map(|l| l.len()).unwrap_or(0));
            let inner = cell.lines.first()?.position_for_index(t, line_height)?;
            return Some(point(
                px(cell.text_x()) + inner.x,
                px(self.box_.y_top) + inner.y,
            ));
        }
        let plan = &self.plan;
        let line = self.lines.first()?;
        let t = plan.text_index(offset);
        let pos = line.position_for_index(t, line_height)?;
        Some(point(
            px(self.box_.text_left) + pos.x,
            px(self.box_.y_top) + pos.y,
        ))
    }
}
