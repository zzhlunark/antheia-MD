//! 编辑器视图：持有文档、接收输入、把绘制委托给 [`DocView`]。
//!
//! 这一层只做「意图」：把按键与鼠标事件翻译成对 [`Document`] 的操作。
//! 它**不碰任何几何** —— 坐标换算全部通过上一帧绘制留下的 `rows` 反查，
//! 而那些几何直接来自 gpui 的排版结果。

use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::collections::HashSet;

use antheia_doc::{Document, OutlineItem, RowBox, Selection};
use antheia_theme::{Appearance, Theme};
use gpui::prelude::*;
use gpui::{
    App,

    Animation, AnimationExt, Bounds, Context, Entity, EntityInputHandler, FocusHandle,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollHandle, SharedString, UTF16Selection, Window, WindowControlArea, WrappedLine,
    ExternalPaths, point, px,
};

use crate::doc_view::{DocView, PAD_TOP, TITLEBAR_H, usable_width};
use crate::theme_bridge::{Fonts, layout_params};

mod settings_panel;
mod sidebar;
pub(crate) mod tabs;
mod table_ops;
mod clipboard;
mod toast_tip;
mod text_input;
mod chrome;
mod files;
mod keys;
mod util;
mod caret;
mod overlay;
mod view_state;
mod outline;
mod scroll;
mod source_pane;

pub use caret::CaretAnim;

pub use util::{clipboard_text, scroll_offset_for_line, tsv_to_markdown_table};
pub(crate) use util::{
    caret_range, clamp_range, next_char, ordered_prefix_len, prev_char, snap_for_edit,
    table_character_target, vertical_target, visual_index_at, VerticalTarget,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
use text_input::{byte_to_utf16, input_range, marked_span, utf16_to_byte};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    /// 编辑（WYSIWYG）
    Edit,
    /// 源码
    Source,
    /// 分栏：源码 + 渲染
    Split,
    /// 只读
    Read,
}

impl ViewMode {
    /// 这个模式在标题栏上用的图标（Lucide 图标名，见 `icons.rs`）。
    ///
    /// 原来标题栏是个**文字标签**（「编辑」「源码」…）。文字标签有两个
    /// 问题：宽度随语言变、吸走视线，而且和大片正文比起来毫无必要 ——
    /// 视图模式是个开关，不是数据。改成图标：**
    /// 一个按钮，点一下按顺序循环**四态。
    pub fn icon(self) -> &'static str {
        match self {
            ViewMode::Edit => "pen-line",
            ViewMode::Source => "code-xml",
            ViewMode::Split => "columns-2",
            ViewMode::Read => "book-open",
        }
    }

    /// 中文名（tooltip 用）。
    pub fn label(self) -> &'static str {
        match self {
            ViewMode::Edit => "编辑",
            ViewMode::Source => "源码",
            ViewMode::Split => "分栏",
            ViewMode::Read => "阅读",
        }
    }
}

impl Editor {
    /// 当前视图能不能改内容。阅读模式不能。
    pub fn is_editable(&self) -> bool {
        self.view_mode != ViewMode::Read
    }

    /// 侧栏此刻是否该挂载（含「收起动画还在播」的情形 —— 那时
    /// `sidebar` 已经是 false，但面板还要继续画到滑完为止）。
    pub(crate) fn sidebar_mounted(&self) -> bool {
        self.sidebar || matches!(self.sidebar_anim, Some((false, _)))
    }

    /// 侧栏滑动的当前绘制状态：`(水平偏移 px, 不透明度, 是否动画中)`。
    ///
    /// 偏移是**负的**（内容从左缘外滑进来）。展开：-(1-t)·w → 0；
    /// 收起：0 → -t·w。t 走 smoothstep，与主题切换同一族曲线。
    pub(crate) fn sidebar_slide(&self) -> (f32, f32, bool) {
        match self.sidebar_anim {
            Some((expanding, left)) => {
                let raw = 1.0 - left as f32 / SIDEBAR_ANIM_FRAMES as f32;
                let t = (raw * raw * (3.0 - 2.0 * raw)).clamp(0.0, 1.0);
                if expanding {
                    (-(1.0 - t) * self.sidebar_w, t, true)
                } else {
                    (-t * self.sidebar_w, 1.0 - t, true)
                }
            }
            None => (0.0, 1.0, false),
        }
    }

    /// 测试专用：组字区间是否已清（`marked` 是私有字段）。
    #[cfg(test)]
    pub(crate) fn marked_is_none_for_test(&self) -> bool {
        self.marked.is_none()
    }

    /// 根据当前文档布局把折叠提示块转换为隐藏行。布局重建后行号可能变化，
    /// 因此状态只保存顶层块下标，行集合每帧从最新布局派生。
    pub fn sync_collapsed_callouts(&mut self) {
        let mut hidden = Vec::new();
        for &block in &self.collapsed_callouts {
            let mut in_callout = false;
            for (line, plan) in self.doc.layout().lines.iter().enumerate() {
                if plan.block_index != block {
                    if in_callout {
                        break;
                    }
                    continue;
                }
                if plan
                    .decorations
                    .iter()
                    .any(|d| matches!(d, antheia_layout::Decoration::CalloutTitle(_)))
                {
                    in_callout = true;
                    continue;
                }
                if in_callout {
                    hidden.push(line);
                }
            }
        }
        self.doc.set_collapsed_lines(&hidden);
    }

    fn toggle_callout_at(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let y = f32::from(pos.y);
        let x = f32::from(pos.x);
        let Some(row) = self.rows.iter().find(|row| {
            row.plan.decorations.iter().any(|d| {
                matches!(d, antheia_layout::Decoration::CalloutTitle(_))
            }) && row.box_.contains_y(y)
                && x >= row.box_.text_left - 8.0
                && x <= row.box_.text_right()
        }) else {
            return false;
        };
        let block = row.plan.block_index;
        if !self.collapsed_callouts.insert(block) {
            self.collapsed_callouts.remove(&block);
        }
        self.sync_collapsed_callouts();
        cx.notify();
        true
    }
}

/// 侧栏显示什么。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarTab {
    Outline,
    Files,
    /// 最近打开的文件（数据来自 settings.recent）
    Recent,
    /// 全项目搜索：在当前文档所在目录里找 Markdown 文件的行。
    Search,
}

/// 文件级动作。统一走 `request_file_action` 以获得脏文档确认与保存排队。
pub enum FileAction {
    New,
    Open(PathBuf),
    Close(gpui::AnyWindowHandle),
}

/// 表格里的**当前焦点**：正在编辑哪一格。
///
/// ## 为什么坐标仍然是字节偏移
///
/// 这个项目只有一套坐标：**绝对 UTF-8 字节偏移**（见 `antheia-doc` 的
/// 模块注释）。表格也不例外 —— 焦点只记「这一格的源码区间」，行号/列号
/// **不存**，每次要用时从上一帧画出来的 `rows` 反查。理由：
///
/// - 存 `(行号, 列号)` 就等于引入第二套坐标。表格上方内容一变，所有行号
///   都要平移；项目历史上因为「两套坐标各算各的」出过一串光标错位的
///   bug（`RowBox` 的注释里列了三个），不要再加一套。
/// - 列号在源码里根本不存在：一行是 `| a | b |`，列是排版切出来的。
///   把这一格的 `src.start` 存下来，列号想什么时候推就什么时候推。
///
/// 「选中一个格子」和「在格子里拖选几个字」在**数据上**是同一件事
/// （一个非空选区）。区别只在**入口**：鼠标按下那一刻所在的格子被锁住。
/// 用户从 A 格拖到 B 格，选区跟着变，但「当前格」必须一直是 A —— 否则
/// 每一帧焦点都在换格，高亮会跟着乱跳，截图选区时也不知道该以谁为准。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableFocus {
    /// 按下鼠标时所在格的源码区间（**绝对字节偏移**）
    pub anchor_cell: Range<usize>,
}

impl TableFocus {
    pub fn new(anchor_cell: Range<usize>) -> Self {
        Self { anchor_cell }
    }
}

/// 表格矩形选区覆盖的**行列范围**（`rows` 下标区间 + 格下标区间）。
///
/// 只用于绘制：绘制层拿它去决定「这一格要不要上整格底色」。它不是
/// 坐标 —— 真正的选区仍然是 `Document::selection()` 里那对字节偏移。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableSelectionSpan {
    /// 光标（活动端）所在的 `rows` 下标
    pub head_row: usize,
    /// 焦点（锚点）所在的 `rows` 下标
    pub focus_row: usize,
    /// 光标所在格下标
    pub head_col: usize,
    /// 焦点所在格下标
    pub focus_col: usize,
}

impl TableSelectionSpan {
    pub fn contains(&self, row: usize, col: usize) -> bool {
        let (r0, r1) = if self.focus_row <= self.head_row {
            (self.focus_row, self.head_row)
        } else {
            (self.head_row, self.focus_row)
        };
        let (c0, c1) = if self.focus_col <= self.head_col {
            (self.focus_col, self.head_col)
        } else {
            (self.head_col, self.focus_col)
        };
        row >= r0 && row <= r1 && col >= c0 && col <= c1
    }
}

/// 表格键盘导航的方向。用枚举不用字符串：让「方向键落到边界时要不要
/// 换格」在一个 `match` 里看完。拆成几个 `if` 的话，左右和上下会各写
/// 一份边界判断，早晚不一致。
///
/// 只列**实际会用到**的三个：↑ 也走 `move_vertical`（要保留像素列），
/// 它内部不经过这里。留一个没人构造的 `Up` 只会让读者以为它有效。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TableNav {
    /// Tab / Shift+Tab / 行尾 → 下一行行首
    PrevCell,
    NextCell,
    /// Enter / ↓：同列下一行
    Down,
}

/// 表格列宽拖动状态。宽度属于视图状态，不写回 Markdown；同一张表的
/// 所有行都通过 `TableCacheKey` 共享它，因此拖动后会立即整表同步。
struct TableResize {
    key: crate::doc_view::TableCacheKey,
    col: usize,
    start_x: f32,
    start_width: f32,
}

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
    pub table_key: Option<crate::doc_view::TableCacheKey>,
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
            antheia_markdown::Align::Right => self.x + slack,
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
    fn cell_for_offset(&self, offset: usize) -> Option<&PaintedCell> {
        self.cells
            .iter()
            .find(|c| offset >= c.src.start && offset <= c.src.end)
            .or_else(|| {
                self.cells
                    .iter()
                    .min_by_key(|c| c.src.start.abs_diff(offset).min(c.src.end.abs_diff(offset)))
            })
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
    /// 同一个量出现第二份算法，迟早会分叉（见 `docs/CONVENTIONS.md` §3）。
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

/// 侧栏「搜索」tab 的状态。
///
/// 与面板里的查找（`search_panel`）是**两套**独立状态，这是故意的：
/// 面板查找作用于当前文档、结果是字节偏移，直接在文档里跳转；
/// 项目搜索跨文件、结果是「文件 + 行号」，点击要**打开另一个文件**。
/// 合成一套会让「现在这份结果属于谁」变得含糊，而这个项目已经为
/// 坐标系含糊付过代价（见 docs/CONVENTIONS.md §3）。
pub struct ProjectSearchState {
    pub input: Entity<crate::text_field::TextField>,
    pub result: crate::project_search::ProjectSearchResult,
    /// 正在进行 —— 用来显示「搜索中…」而不是「没有结果」。
    pub running: bool,
    /// 已发起的请求序号。回来的结果对不上就丢弃：用户连打几个字时，
    /// 先发的可能后到，不设这个的话界面会闪回上一个查询的结果。
    pub request: u64,
    task: Option<gpui::Task<()>>,
}

impl ProjectSearchState {
    fn new(cx: &mut Context<Editor>) -> Self {
        Self {
            input: cx.new(|cx| crate::text_field::TextField::new("在项目里搜索", cx)),
            result: Default::default(),
            running: false,
            request: 0,
            task: None,
        }
    }
}

/// 一条瞬态提示（toast）的内容。
///
/// 只存「显示什么」，不存位置 —— 位置由 `render_toast` 统一决定
/// （标题栏下方居中）。这样调用方不用管排版。
#[derive(Clone, Debug)]
pub struct Toast {
    /// 提示正文。`SharedString` 而不是 `&'static str`：
    /// 有时要把失败原因（io error 的 message）一起带上。
    pub text: SharedString,
    /// 严重度。决定左边那条竖条的颜色，也决定是否自动消失：
    /// **错误要用户主动关**（不然没看见就没了），普通提示 2 秒后自己走。
    pub kind: ToastKind,
    /// 可点的动作（目前只有更新提示的「前往下载」）。
    /// 有动作的 toast **不自动消失** —— 2 秒的 Info 还没等用户看清
    /// 就没了，更别说点。动作是 toast 里的一个独立子元素，
    /// 正文区域依旧不吃鼠标事件（见 `render_toast` 的注释）。
    pub action: Option<ToastAction>,
}

/// toast 上可点的动作。点击交给系统打开（`opener::open_external`）。
#[derive(Clone, Debug)]
pub struct ToastAction {
    pub label: SharedString,
    pub url: SharedString,
}

/// toast 的三种严重度。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    /// 普通反馈：切了模式、切了主题。2 秒后自动消失。
    Info,
    /// 成功：保存成功。比 Info 短一点，1.6 秒。
    Success,
    /// 失败：保存失败、导出失败。**不自动消失**，等用户关或重试。
    Error,
}

impl ToastKind {
    /// 自动消失的时长。`None` = 不自动消失（错误）。
    pub fn auto_dismiss(self) -> Option<std::time::Duration> {
        match self {
            ToastKind::Info => Some(std::time::Duration::from_millis(2000)),
            ToastKind::Success => Some(std::time::Duration::from_millis(1600)),
            ToastKind::Error => None,
        }
    }
}

/// 性能探针。旧项目的一条纪律：「没量过的数字不许写进结论」。
#[derive(Default, Clone, Copy, Debug)]
pub struct Perf {
    /// 已绘制的帧数
    pub frames: u64,
    pub frame_us: u128,
    pub layout_us: u128,
    pub parse_us: u128,
    pub plan_us: u128,
    pub reindex_us: u128,
    /// 「输入 → 呈现」延迟：从编辑进入 after_edit 到绘制该编辑的那一帧
    /// 收口。0 = 本帧没有待呈现的编辑。含 GPUI 调度，是用户可感知延迟
    /// 的下界近似。
    pub input_paint_us: u128,
    pub shape_cache_hit_rate: f32,
    /// PERF-09：shape 缓存的完整统计（命中/未命中/淘汰/驻留）。
    /// `shape_cache_hit_rate` 是它的派生值，留着是因为 PERF 行契约里
    /// `cache_pct=` 字段被 `scripts/bench_stat.py` 消费，不能改。
    pub shape_cache: crate::cache_stats::CacheStats,
    pub visible_lines: usize,
    pub total_lines: usize,
}

impl Perf {
    pub fn report(&self) -> String {
        format!(
            "frame={}µs layout={}µs lines={}/{} cache={:.0}%",
            self.frame_us,
            self.layout_us,
            self.visible_lines,
            self.total_lines,
            self.shape_cache_hit_rate * 100.0,
        )
    }

    /// PERF-09：四个缓存的一行汇总（角标第三行用）。
    ///
    /// 只读各自的 `CacheStats`，不触发任何计算 —— 每帧调用的开销是
    /// 四次字符串拼接，且只在开发者角标可见时才调。
    pub fn cache_summary(&self, syntax: &crate::cache_stats::CacheStats, math: &crate::cache_stats::CacheStats, media: &crate::cache_stats::CacheStats) -> String {
        format!(
            "{} | {} | {} | {}",
            self.shape_cache.summary("shape"),
            syntax.summary("syntax"),
            math.summary("math"),
            media.summary("media"),
        )
    }
}

pub struct Editor {
    pub doc: Document,
    pub theme: Theme,
    /// 换主题时自增。进 shape 缓存键。
    pub theme_epoch: u32,
    /// 主题过渡动画：`Some((起始主题, 目标主题, 剩余帧数))`。
    ///
    /// ⚠️ 两条铁律，都是踩过坑的：
    /// 1. **目标必须单独存**。只存起始主题、拿「当前的 self.theme」当
    ///    目标的话，self.theme 每帧被混合值覆盖，目标每帧退回旧主题，
    ///    数学上必然收敛回旧主题 —— 「主题根本切不过去」。
    /// 2. **按帧数驱动，不用挂钟**。`Instant::elapsed` 在测试执行器的
    ///    虚拟时钟下永远 ≈ 0，动画永远到不了终点；生产上挂钟也受掉帧
    ///    影响。14 帧 × 16ms ≈ 220ms，帧数在两种环境里都确定。
    /// 帧由 `ensure_theme_anim` 的 ticker 排（render 里 notify 不生效），
    /// 播完即清。
    pub(crate) theme_anim: Option<(Theme, Theme, u32)>,
    /// 平滑滚动的目标偏移（内容坐标）。`Some` = 动画在跑。
    ///
    /// **只由跳转类动作设置**（大纲、搜索命中、快速打开）——
    /// 光标跟随与用户滚轮一律直接落位，见 `scroll::animate_scroll_to`
    /// 上面那张表。目标变了只改这个数字，动画不重启。
    pub(crate) scroll_target: Option<f32>,
    /// 滚动动画的帧驱动。
    scroll_anim_task: Option<gpui::Task<()>>,
    /// 动画上一帧写到 `scroll` 里的值。
    ///
    /// 用来**识别用户自己滚动**：滚轮/拖动由 gpui 在 `ScrollHandle`
    /// 内部处理，我们没有事件入口；但如果这一帧读到的 offset 与我们
    /// 上一帧写进去的不一致，就说明有别人动了它 —— 那就是用户。
    /// 此时必须立刻停掉动画（否则动画会把用户拖回去）。
    pub(crate) scroll_anim_last: Option<f32>,
    /// 字数统计缓存（后台 300ms 去抖计算）。`None` = 还没算出来。
    pub word_stats: Option<crate::word_stats::WordStats>,
    word_stats_task: Option<gpui::Task<()>>,
    /// 打字机模式：光标所在行保持视口垂直居中。
    pub typewriter: bool,
    /// 专注模式：非当前段落淡化。
    pub focus_mode: bool,
    /// 自动配对（敲 `(` 补 `)`）与智能引号（直引号转弯引号）。
    ///
    /// 做成可关：写代码的人常常不希望 `(` 自动闭合，而 Markdown 里的
    /// `*` 自动配对也可能与用户的输入习惯打架。默认**开** —— 这是
    /// Typora / Obsidian 的默认行为。
    pub auto_pair: bool,
    /// 按住退格键越删越快。可关（见 `backspace_rush` 模块）。
    pub backspace_rush_on: bool,
    /// 连按计数器。只在按键事件里读写，不需要定时器。
    pub backspace_rush: crate::backspace_rush::BackspaceRush,
    /// 当前悬停的图标按钮 id（气泡 tooltip 的显隐状态）。
    /// `on_hover` 设置；气泡按「id 相等」条件渲染，每次出现带淡入。
    pub hover_tip: Option<SharedString>,
    /// 顶层 tooltip 浮层要显示的文本。
    ///
    /// **为什么不把气泡挂在按钮自己身上**：`uniform_list` 是虚拟列表，
    /// 每一行都被裁剪到列表边界 —— 挂行内的 `deferred` 气泡照样会被切掉
    /// （用户报的「侧边栏 tooltip 被截断」就是这个）。`deferred` 只解决
    /// **绘制顺序**，不解决**裁剪**。
    ///
    /// 所以改成：悬停时把「文本 + 鼠标位置」记到编辑器状态里，由
    /// `render_tip_overlay()` 在**最顶层**统一画。那里没有任何裁剪容器，
    /// 气泡想伸出侧栏、伸出窗口都不会被切。
    pub tip_text: Option<SharedString>,
    /// 触发 tooltip 时报下的鼠标位置（窗口坐标）。浮层按它定位。
    pub tip_pos: Option<gpui::Point<gpui::Pixels>>,
    /// tooltip 的自动消失定时器。
    ///
    /// 没有它的话，鼠标**停在按钮上不动**（刚点完模式按钮正是如此）
    /// 气泡就一直挂着；而且模式切换后按钮位置变了、`tip_pos` 还是旧
    /// 坐标，气泡就钉在远处 —— 用户看到的是「右上角一块常驻 UI」。
    tip_task: Option<gpui::Task<()>>,
    /// 瞬态提示（toast）：**一次性的、会自己消失的**轻量反馈。
    ///
    /// ## 为什么不能沿用 `tip_text`
    ///
    /// `tip_text` 是悬停 tooltip，钉在鼠标 hover 那一刻的坐标上：鼠标
    /// 一动，气泡就留在原地 —— 用户看到的就是「右上角一个常驻提示」
    /// （尤其模式切换后按钮位置变了，坐标却是旧的）。
    ///
    /// toast 是另一回事：
    /// * 由**动作**触发（切模式、切主题、保存失败…），不是悬停
    /// * 位置固定在**标题栏下方居中**，不跟随鼠标，也就不会挡按钮
    /// * 带 `deadline`，到点自己走；连续触发时**重新计时**而不是叠罗汉
    /// * 有关闭按钮 —— 「可以关掉」是用户的明确要求
    ///
    /// ## 动效
    ///
    /// 进场：160ms 淡入 + 从上方 8px 滑入；出场：160ms 淡出。
    /// 两段都是 `with_animation`，没有自己的 ticker —— render 期间
    /// 不 notify（那不会排下一帧）。
    toast: Option<Toast>,
    /// toast 的自动消失定时器。重新触发时先 `drop` 旧的再 spawn，
    /// 所以「连续切模式」只会看到一条、且倒计时从头算。
    toast_task: Option<gpui::Task<()>>,
    /// 被 Error 暂时挡住的提示（BACKLOG P3）：Error 不自动消失，
    /// 期间到达的 Info/Success 在这里排队，Error 被关掉后顶上来。
    /// 只有一个槽 —— 连续多条排队时，用户关心的总是最新那条。
    queued_toast: Option<Toast>,
    /// 动画的帧驱动。**不能在 render 里 notify**：render 期间的 notify
    /// 不会排下一帧，动画会停在 t≈0 —— 症状就是「主题根本切不过去」。
    /// 与光标闪烁同一套办法：spawn 一个 16ms 的 ticker，只负责排帧。
    theme_anim_task: Option<gpui::Task<()>>,
    /// 侧栏滑动动画的 ticker 句柄（见 `ensure_sidebar_anim`）。
    sidebar_anim_task: Option<gpui::Task<()>>,
    pub fonts: Fonts,
    pub focus: FocusHandle,
    /// 侧栏的键盘焦点（BACKLOG S3）。
    ///
    /// 全 App 原本只有两个 `FocusHandle`（正文、文本框），侧栏没有 ——
    /// 于是文件列表 / 大纲 / 搜索结果全部**鼠标专用**。
    pub sidebar_focus: FocusHandle,
    /// 侧栏列表里选中的行（`None` = 还没用键盘选过）。
    ///
    /// 只保留一份：切 tab 时重置。每个 tab 各自记一份选中下标
    /// 听起来更“保存现场”，但用户实际感受到的是“光标在哪”，
    /// 而列表长度随内容变化，保留旧下标反而容易越界。
    pub sidebar_cursor: Option<usize>,
    pub scroll: ScrollHandle,
    /// Keeps the current viewport valid while an edit shortens content at the bottom.
    pub(crate) scroll_extent_compensation: f32,
    /// 侧栏列表的虚拟滚动句柄（uniform_list 专用，支持按行号滚动）
    pub sidebar_scroll: gpui::UniformListScrollHandle,
    /// Split 视图左侧源码窗格的独立滚动位置（虚拟列表）
    pub source_scroll: gpui::UniformListScrollHandle,
    /// Split 源码窗的行缓存：(文档 generation, 按**排版行**切好的源码,
    /// 每行的起始字节)。行号跳转要第三项。
    ///
    /// 行表以 `layout().lines` 为准，不是 `rope.lines()`：结尾换行之后
    /// 排版层还有一条空行（光标可以停在那里），rope 没有。两边行号
    /// 不一致时，光标行高亮与双栏滚动同步在文末会整体错开一行。
    /// 只在分栏模式维护；切走后释放，编辑时按 generation 增量失效。
    source_lines: Option<(u64, Rc<Vec<SharedString>>, Rc<Vec<usize>>)>,
    /// 双栏滚动同步守卫：(上次见到的右栏顶行, 上次见到的左栏顶行)。
    /// 没有它，右栏跟进左栏之后，下一帧右→左同步又把左栏拉回去，
    /// 两边互相拉扯 —— 滚动同步的经典死循环。谁偏离了记录值，
    /// 就是谁被用户动了，另一边跟过去。
    split_sync: Option<(f32, f32)>,
    pub view_mode: ViewMode,
    pub path: Option<PathBuf>,
    pub encoding: antheia_io::Encoding,
    /// 打开时检测到的行尾，保存时原样还原；内存里的文本始终是 LF。
    pub eol: antheia_io::Eol,
    pub document_epoch: u64,
    pub search: crate::search_panel::SearchPanel,
    /// Ctrl+K 命令面板：所有命令与设置项的统一入口
    pub palette: crate::command_palette::CommandPalette,
    pub media: crate::media::MediaState,
    pub syntax: crate::syntax::SyntaxState,
    pub inline_math: crate::inline_math::InlineMathState,
    pending_file_action: Option<FileAction>,
    /// 关标签时用户选了「保存」：存盘成功后要关掉的那个标签下标。
    ///
    /// 保存是异步的（写盘 + fsync 在后台），不能「调完 save 就关」——
    /// 那会在写盘完成前把文档实体丢掉。所以记下目标，由保存成功的
    /// 回调（`files.rs` 里 `pending_close_tab.take()`）收尾。
    pending_close_tab: Option<usize>,
    /// 关窗口时选了「保存全部」：待保存的标签队列。
    ///
    /// 保存是异步的，一次只能存一个标签（文档实体只在活动标签上）。
    /// 这里记着剩下还要存谁，每存完一个由回调取下一个。
    pending_save_queue: Vec<usize>,
    /// 关窗口时选了「保存全部」：全部存完后要关的那个窗口。
    pending_close_window: Option<gpui::AnyWindowHandle>,
    pub(crate) file_prompt: bool,
    /// 设置面板是否打开（Ctrl+,）
    /// 崩溃恢复的槽位（BACKLOG A3）。每个编辑器一份快照，
    /// 不再共用一个 recovery.json 互相覆盖。
    pub(crate) recovery_slot: usize,
    pub(crate) show_settings: bool,
    /// 浮层（设置面板 / 字体选择器）与 Tab 栏的进场动画序号。render
    /// 每帧比对「从关到开 / 从无到有 / 活动标签变化」，变化那一刻 +1
    /// —— 动画 id 变一次，进场动画从头重放一次；保持开着则 id 不变，
    /// 动画停在终点（`with_animation` 的 id 语义，与分段控件同源）。
    pub(crate) settings_enter_seq: u32,
    pub(crate) settings_was_open: bool,
    /// 设置面板分组的滚动句柄（面板内容超高时滚动）。
    pub(crate) settings_scroll: gpui::ScrollHandle,
    pub(crate) font_picker_enter_seq: u32,
    pub(crate) font_picker_was_open: bool,
    pub(crate) tabbar_enter_seq: u32,
    pub(crate) tabbar_was_visible: bool,
    pub(crate) tab_active_seq: u32,
    pub(crate) last_active_tab: usize,
    /// 统计明细弹窗（点标题栏的字数区弹出，再点收起）。
    pub(crate) show_stats: bool,
    /// PERF-02：**最近一次编辑**进入 `after_edit` 的时刻。绘制该编辑的
    /// 那一帧收口时算出「输入 → 呈现」延迟并清空 —— 挂钟一次比较，
    /// 每帧成本可忽略。`None` = 没有待呈现的编辑。
    pub(crate) last_edit_instant: Option<std::time::Instant>,
    /// 测试专用：捕获到非零延迟的次数（帧竞态下无法事后读一闪的值）。
    #[cfg(test)]
    pub(crate) latency_capture_count: u32,
    /// 设置面板「字体」行的选择器（打开时 Some）。列表是系统真实存在的
    /// 族名，点选即生效 = 重建 Fonts + epoch 自增作废全部 shape 缓存。
    /// 实现见 `crate::font_picker`。
    pub(crate) font_picker: Option<crate::font_picker::FontPicker>,
    pub(crate) pending_font_focus: bool,
    /// 表格网格选择器是否展开（格式工具栏的表格按钮）
    pub(crate) table_grid_open: bool,
    /// 网格里当前悬停的 (行, 列)，0-based。`None` = 没停在任何格子上。
    pub(crate) table_grid_hover: Option<(usize, usize)>,
    /// 中键拖动滚动：按下时的 (鼠标 y, 当时的滚动偏移)。
    ///
    /// `Some` = 正在拖。中键拖拽是 CAD / 浏览器 / 编辑器里的通用手势，
    /// 用户明确提到「按下鼠标中键滑动也没有」。
    pub(crate) pan_drag: Option<(f32, f32)>,
    /// 自绘滚动条的滑块拖动状态。`Some` = 正在拖滑块。
    ///
    /// 存的是「按下瞬间鼠标到滑块顶部的距离」—— 拖动时保持这个偏移，
    /// 滑块才不会被瞬间吸到鼠标中心（那是「一跳一跳」的常见原因）。
    ///
    /// ## 为什么自己画滚动条
    ///
    /// gpui 0.2.2 **没有可拖动的滚动条实现**：`scrollbar_width` 只是
    /// 给滚动条**预留布局空间**的一个样式属性，全仓库搜不到任何绘制或
    /// 拖拽逻辑。用户反复报「滚动条拖不动」，根因是那里根本没有可以
    /// 拖动的东西 —— 不是我们的处理器挡住了它。
    ///
    /// 自绘之后拖动、悬停高亮、点击轨道跳转全都是我们自己的代码，
    /// 行为完全可控。
    pub(crate) scrollbar_drag: Option<f32>,
    /// 图片拖拽改尺寸：`(块下标, 按下时的鼠标 x, 当时的宽度占比 0..1)`。
    ///
    /// 只认**右下角的一个手柄**（Typora 是四角 + 四边，八个）。一个手柄
    /// 已经能表达「拖大拖小」，八个手柄的代码量是八倍而体验提升有限 ——
    /// 真需要等比/锁定比例再加。
    pub(crate) image_resize: Option<(usize, f32, f32)>,
    /// 图片裁剪模式（F-07）。`None` = 没在裁。
    ///
    /// 进入方式：格式工具栏「裁剪」按钮（光标在本地图片块内时出现）。
    /// 裁剪框存**图片原始像素**坐标（窗口坐标会随滚动/缩放漂移）；
    /// `view` 由绘制阶段每帧记录，供遮罩与命中换算。
    /// 应用时**另存**为新文件（原图不动，文档引用改过去，可撤销）。
    pub(crate) image_crop: Option<crate::image_crop::CropState>,
    /// 链接就地编辑浮层：`(被编辑 span 的源码区间, 当前草稿)`。
    ///
    /// `None` = 关着。Ctrl+点击链接、或在链接上按 Enter 打开。
    /// 这里**不引入 TextField Entity**：它是个独立组件，跨浮层共享
    /// 光标/焦点会很麻烦，而这个草稿只有一个字符串。
    pub(crate) link_popup: Option<(std::ops::Range<usize>, String)>,
    /// 鼠标是否悬停在滚动条上（用来决定滑块的不透明度）。
    pub(crate) scrollbar_hover: bool,
    /// 重命名目标文件；`Some` 时侧栏上方显示重命名输入框。
    pub rename_target: Option<PathBuf>,
    /// 重命名输入框实体，随 `start_rename` 创建。
    rename_field: Option<Entity<crate::text_field::TextField>>,
    /// 下一帧把焦点交给重命名输入框（焦点要 window，定时器/事件回调里没有）。
    pending_rename_focus: bool,
    pub dirty: bool,
    /// 距上次编辑过去了多久（ms）—— 自动保存的静默计时
    pub since_edit_ms: u64,
    /// 自动保存是否开启（先开着，但要有可见开关）
    pub autosave: bool,
    /// 上次保存是否失败，标题栏要显示出来
    pub save_error: Option<String>,
    /// 后台正在写盘。写盘期间不再发起第二次写。
    pub saving: bool,
    /// 自动保存定时器是否已启动
    autosave_task: Option<gpui::Task<()>>,
    pub perf: Perf,
    pub show_perf: bool,
    /// 复现探针：逐帧打印几何（`ANTHEIA_REPRO=1`）。
    ///
    /// 与 `show_perf` 分开：`show_perf` 是给 `scripts/bench.sh` 统计分位数用
    /// 的稳定口径，`show_repro` 是排查视觉回归时临时打开的「几何快照」，
    /// 字段随时会变。
    pub show_repro: bool,
    /// 滚动溯源（`ANTHEIA_SCROLL_TRACE=1`）：每次滚动写入都落一行日志。
    /// 真机排查「回车/退格后视口跳一截」用 —— 无头测试的桩字体度量与
    /// 真机不同，那边的复现不等于真机行为，只有这条日志能回答
    /// 「真机上是谁在滚、滚了多少、为什么」。stderr 即时看，
    /// debug.log 落盘给「发日志回来」（8MB 轮转）。
    pub scroll_trace: bool,
    /// 编辑之后，滚动跟随推迟到本帧折行数上报、行几何更新之后。
    ///
    /// 为什么：折行数只有 app 层排完字才知道。在折行数修正之前，文档几何
    /// 是错的（`line_visual` 还是旧块的旧值）。而 `scroll_caret_into_view`
    /// 此刻算出来的滚动目标是噪声。等下一帧绘制把真实折行数
    /// 上报、几何修正之后再算，才是准的。
    ///
    /// 这就是「按回车文字上下跳一下再回来」的根源：先按错几何滚了一下，
    /// 几何修正后画面又弹回去。
    pub(crate) scroll_follow_pending: bool,

    // ── 上一帧的几何，供命中测试 ────────────────────────
    pub rows: Vec<PaintedRow>,
    /// 表格列宽拖拽的**命中条**（每条可见列边界一个 6px 的 hitbox）。
    /// 由 `DocView` 在 prepaint 用上一帧行几何插入、paint 阶段声明成
    /// ResizeColumn 光标 —— gpui 规定 `set_window_cursor_style` 只能在
    /// 绘制期调用，事件期调用在 debug-assertions 下直接 panic
    /// （release 也保留断言），真机「点开表格一动鼠标就闪退」就是它。
    pub resize_strips: Vec<gpui::Hitbox>,
    pub viewport: gpui::Size<Pixels>,
    /// 内容区在窗口里的原点。绘制时由 DocView 写入。
    pub content_origin: Point<Pixels>,
    pub content_width: f32,
    /// 内容区左边界（窗口坐标）
    pub content_left: f32,
    /// 内容区**宽度**（扣掉侧栏之后）。
    /// 折行宽度与 DocView 报给布局的宽度都用它，不能用窗口宽度。
    pub content_area_width: f32,
    /// **滚动容器的可见高度**。之前错用了内容盒高度（整篇文档那么高），
    /// 于是「光标是否在视口内」永远为真，滚动跟随形同虚设。
    pub viewport_height: f32,
    /// **整个窗口的宽度**（逻辑像素，含侧栏）。第二栏（format_bar）
    /// 是横跨整窗的，它的按钮容量必须按**窗口宽**算 —— `self.viewport`
    /// 是 DocView（正文栏）的 bounds，**已经扣过侧栏**，再拿去减侧栏
    /// 就会双重扣减，早先就是这里算出「每行只放 3~4 个按钮」。
    pub window_width: f32,
    /// 第二栏省略号的**弹层菜单**状态。收起态永远一行（用户定的铁律），
    /// 放不下的按钮收进省略号；点它弹出**列表菜单**（图标 + 名称）——
    /// 不展开顶栏（用户明确否了展开方案：顶栏本来就只该有一行）。
    pub overflow_menu_open: bool,
    /// 弹层锚点：点下省略号那一刻的指针位置（窗口坐标），弹层从
    /// 按钮正下方展开。
    pub overflow_menu_pos: gpui::Point<Pixels>,
    /// 本帧算出的**被收起按钮**清单（图标 + 名称 + 动作）。
    /// `render_format_bar` 每帧写入，弹层在顶层渲染、拿不到构建现场
    /// 的闭包，只能走这条"寄存"通道。空了就顺带把弹层关掉。
    pub overflow_menu: Vec<crate::format_bar::OverflowEntry>,
    /// 启动后需要主动抢一次焦点，否则第一次按键没人接收
    pub pending_focus: bool,
    /// `ANTHEIA_SCROLL` / `ANTHEIA_CARET` 只在第一帧生效
    scroll_applied: bool,
    caret_applied: bool,
    /// 距离上次打字/移动光标过去了多久。
    /// 编辑之后要等一会儿才恢复闪烁，否则打字时光标一直在闪，很晃眼。
    /// 是否已经安排过闪烁定时器
    blink_task: Option<gpui::Task<()>>,
    blink_last: std::time::Instant,
    /// 当前这只定时器是不是「长睡」（纯明灭阶段，间隔可能上百毫秒）。
    ///
    /// 长睡的那只**允许**被 `wake_caret_animation` 打断重排：它睡下去就没法
    /// 被叫醒，用户在这段睡眠里打字会明显顿住。短睡（追赶阶段，≤16ms）
    /// 打断只会丢掉正在处理的句柄、把动画链弄断，所以短睡一律不打断。
    blink_long_sleep: bool,
    /// 侧栏是否展开
    pub sidebar: bool,
    /// 侧栏宽度（逻辑像素）。拖动右边缘改，夹在 `SIDEBAR_W_MIN..=SIDEBAR_W_MAX`。
    ///
    /// **它是排版输入的一部分**：内容区宽度 = 窗口宽 - 它（见 `render`
    /// 开头的 `area_w`），改了不重新排版就会「侧栏变宽了但文字还按旧宽度
    /// 折行」。所以拖拽过程里每变一次都要走排版（`render` 里的
    /// `content_width` 同步那段负责），不能只在松手时写一次。
    pub sidebar_w: f32,
    /// 正在拖侧栏边缘时的锚点；`None` = 没在拖。
    sidebar_resize: Option<SidebarResize>,
    /// 侧栏当前显示哪一栏
    pub sidebar_tab: SidebarTab,
    /// 侧栏展开/收起动画。`bool` = 正在展开还是收起，`u32` = 剩余帧数。
    ///
    /// 与主题动画同一套帧驱动：帧由 `ensure_sidebar_anim` 的 ticker 排
    /// （render 里 notify 不生效），render 每帧把剩余帧数往下减。
    /// **几何只在首尾离散变化**：展开时宽度立即生效（一次重排），侧栏
    /// 内容做 ml + opacity 的滑入；收起时宽度等动画播完才释放（再一次
    /// 重排）—— 动画期间正文零重排，符合「动效只改绘制坐标，不改文档
    /// 几何」。
    pub(crate) sidebar_anim: Option<(bool, u32)>,
    /// 分段控件高亮 pill 的滑动起点（切 tab 前的段下标）与动画序号。
    /// 序号变一次 = 动画 id 变一次 = 滑动从头重放；不切 tab 时 id 不变，
    /// 动画停在终点（见 `with_animation` 的 id 语义）。
    pub(crate) sidebar_seg_from: usize,
    pub(crate) sidebar_seg_seq: u32,
    /// 同目录下的 markdown 文件
    pub files: Vec<PathBuf>,
    /// 打开的文件夹（BACKLOG S6）。`None` = 没打开，
    /// 侧栏只列当前文档同目录（原来的行为）。
    ///
    /// 有它之后，`files` 里存的是**相对这个根的路径**；
    /// 展开成树时只需按 `/` 切分，不用反复剥前缀。
    pub workspace_root: Option<PathBuf>,
    /// 文件树里被折叠的目录（相对根的路径）。
    pub collapsed_dirs: std::collections::HashSet<PathBuf>,
    /// 标签页（BACKLOG S5）。
    ///
    /// **包含当前活动标签**，但活动那个的快照字段是**陈旧的** ——
    /// 真值在 `Editor` 自己身上（`doc`/`path`/…）。
    /// 这样标签条下标与数组下标永远一致，不用维护“少一个元素”的映射。
    /// 切换时只有两步：先把当前状态写回 `tabs[active]`，再从目标标签读出。
    pub tabs: Vec<crate::editor::tabs::Tab>,
    /// 当前活动标签在 `tabs` 里的下标。`tabs` 为空时无意义。
    pub active_tab: usize,
    /// 当前文档的大纲（标题列表）
    pub outline: Vec<OutlineItem>,
    /// 大纲里**当前这一节**的下标（`outline` 的下标，不是块下标）。
    ///
    /// 由 `update_active_outline` 每帧渲染前按**视口上部 1/3 线**算出来
    /// （与跳转锚点同源），光标跳到大纲某节后另有钉住的规则，见那边的注释。
    ///
    /// 不存进 `OutlineItem` 是因为它每帧都变，而 `outline` 只在内容变化时重建。
    pub active_outline: Option<usize>,
    /// 大纲跳转**钉住**的节：`(标题块源码偏移, 跳转落点的滚动偏移)`。
    ///
    /// 文档顶部/底部滚不动时，标题到不了 1/3 线，探针会落到邻节 ——
    /// 表现为「点第 1 节，侧栏高亮第 3 节」。在落点没被其他滚动/换文档
    /// 破坏之前，以被点的那一节为准。见 `update_active_outline`。
    ///
    /// 存源码偏移而不是大纲下标：编辑可能在大纲里插入/删除标题，下标会
    /// 指向别的节；偏移对不上就自动失效，宁可回退探针也不高亮错节。
    pub(crate) outline_pin: Option<(usize, f32)>,
    /// 侧栏大纲上一次被自动滚到的**可见行号**。
    ///
    /// 侧栏每帧渲染时都会调 `scroll_to_item`，而早先那是无条件
    /// `ScrollStrategy::Top` —— 于是用户自己拖动大纲、或者只是滚动正文，
    /// 侧栏每帧都被拽回「当前节对齐到顶部」，表现为大纲根本滚不动
    /// （BACKLOG U2）。只在目标真的变了时才滚。
    pub last_outline_scroll: Option<usize>,

    /// 已折叠的大纲标题下标。双击标题切换，子标题在侧栏中隐藏。
    pub collapsed_outline: HashSet<usize>,
    /// 已折叠的提示块顶层块下标。
    pub collapsed_callouts: HashSet<usize>,
    /// 表格列宽缓存：`块下标 → (排版代数, 列宽)`
    ///
    /// 列宽要跨整张表统一量，不看全表就会在滚动时跳动；但每帧重量一遍
    /// 又太浪费，所以按**排版代数**缓存 —— 只有文档真的重排过才重算。
    pub table_cols: std::collections::HashMap<crate::doc_view::TableCacheKey, Vec<f32>>,
    /// 宽表的水平滚动量（`BlockId → 像素`）。**会话内状态**，不持久化：
    /// 列宽才是用户刻意调的（跟文件走），滚到哪只是浏览位置。
    /// 写入只在滚轮手势（`table_scroll_target`），读取在
    /// `layout_table_cells` —— 那里把 cells 的 x 一次性减成屏幕位，
    /// 之后绘制 / 命中 / 光标全从 PaintedCell 派生，不需要第二份状态。
    pub table_scroll_x: std::collections::HashMap<antheia_layout::BlockId, f32>,
    /// 磁盘上为这份文档存过的列宽（BACKLOG F-05），按表格 `BlockId` 索引。
    ///
    /// 与 `table_cols` 分开存的原因：后者的 key 里带主题 / 字号 / 视图
    /// 模式这些会话内会变的量，换个主题就全体 miss、退回自然列宽；
    /// 而「用户拖好的列宽」应该跟文件走 —— 跨会话、跨主题都成立。
    /// 绘制侧的列宽缓存 miss 时先来这里找，找不到才自然测量。
    pub table_widths_loaded: std::collections::HashMap<antheia_layout::BlockId, Vec<f32>>,
    /// 光标所在表格的冻结列宽（STABILITY R4）。由 `doc_view` 每帧维护。
    pub(crate) table_freeze: Option<crate::doc_view::TableFreeze>,
    /// 稳定性探针（STABILITY P0）：上一帧的（文档代次, 光标, 光标屏幕 y, 滚动偏移）。
    pub(crate) stab_probe: Option<(u64, usize, f32, f32)>,
    /// 「光标没动、文档没改、视口没滚，光标行却在屏幕上挪了」的累计次数。
    pub(crate) stab_shifts: u64,
    table_resize: Option<TableResize>,
    /// 表格当前焦点格（Excel 式的「当前单元格」）。
    ///
    /// 只由鼠标按下、键盘导航、点击设置；**编辑内容时不维护它** ——
    /// 格子随源码变化，把偏移存下来再接内容就是一颗雷（表格上方插一个
    /// 字，所有存下来的格子就全错位）。所以在 `after_edit` 里直接清空，
    /// 之后一律回退到「光标所在格」。这样「选区落在哪一格」永远是
    /// **现算**的，不可能是过期值。
    pub(crate) table_focus: Option<TableFocus>,
    /// 用户偏好与最近文件，保存为轻量 JSON。
    pub settings: crate::session::Settings,
    pub external_stamp: Option<std::time::SystemTime>,
    pub external_warning: bool,
    /// 外部冲突三路合并（F-06）的 **base**：上次打开/保存时已知的文件
    /// 内容。`None` = 没有可用基准（未命名文档、超大文档、已经合并过
    /// 一次带冲突），此时横幅只提供「重新加载 / 覆盖」两条老路。
    ///
    /// 上限 8MiB（与 `last_text` 同一政策）：base 是一份全文副本，
    /// 更大的文档为合并常驻一份不划算 —— 那类文档用户也更可能用
    /// 专门的工具处理。
    /// 窗口当前是否最大化（标题栏据此切「最大化 / 还原」图标）。
    /// render 每帧从 `window.window_bounds()` 同步 —— 它只有窗口句柄
    /// 才能查，而 render_titlebar 没有 window 参数。
    pub(crate) window_maximized: bool,
    pub external_base: Option<std::sync::Arc<str>>,
    /// 合并出冲突后挂起自动保存，直到用户**显式**保存一次。
    ///
    /// 为什么：冲突标记（`<<<<<<<`）在缓冲里等着手工解决，自动保存
    /// 一旦触发就会把标记写进磁盘。挂起的是「自动」；Ctrl+S 是人的
    /// 决定 —— 用户看着标记按下它，写什么是用户的选择。
    pub pending_conflict_resolution: bool,
    pub recovery_available: bool,
    /// 其它窗口槽位里还留着几份崩溃草稿（BACKLOG F-03）。
    ///
    /// 多窗口崩溃后重启只会回来一个窗口，另外几个窗口的草稿困在
    /// 各自的槽位文件里。横幅按这个数把「还有几份」说清楚，
    /// 点击时一并恢复成新标签。只在编辑器创建时数一次，恢复或
    /// 关掉横幅后归零，不逐帧扫目录。
    pub orphan_drafts: usize,
    recovery_task: Option<gpui::Task<()>>,
    /// 外部修改侦测（**事件驱动**，见 `antheia_io::watch`）。
    ///
    /// 取代了早先「每 2 秒轮询 mtime」的实现：那个方案永远在跑
    /// （空闲也每 2 秒摸一次磁盘）、最坏 2 秒才反应、且受 mtime
    /// 精度限制。这里改成一个后台线程 + 一个 `try_recv`。
    external_watch: Option<antheia_io::FileWatcher>,
    external_task: Option<gpui::Task<()>>,
    /// 待释放的旧 watcher / ticker 任务（BACKLOG S5 期间发现的死锁）。
    ///
    /// `Task` 与 `FileWatcher`（内含后台线程 `JoinHandle`）的 drop 都会
    /// **同步等待**。而操作它们的地方恰好都持有 `&mut Editor`，那个
    /// 100ms ticker 任务又需要 `&mut Editor` 才能跑完一步 ——
    /// 两边互相等，就是死锁。
    ///
    /// 所以先挪进这里，等放下 `&mut self` 之后再 `take()` 出去 drop。
    pending_watch_teardown: Vec<antheia_io::FileWatcher>,
    /// ticker 任务的取消标志（见 `stop_external_watch` 的死锁说明）。
    ///
    /// 停 ticker 靠置位**而不靠 drop `Task`**：`Task` 的 drop 会同步等待任务结束，
    /// 而任务正可能在等 `&mut Editor` —— 持有它的正是我们自己。
    pub external_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,

    // ── 输入状态 ──────────────────────────────────────
    /// 点击拖动选择中
    dragging: bool,
    /// 分栏左栏（源码窗）是否正在拖选。
    source_selecting: bool,
    /// 光标动画状态（平滑移动 + 平滑明灭）
    pub caret_anim: CaretAnim,
    /// 显示行号栏。默认关；设置面板里可改，随 settings.json 持久化。
    pub show_line_numbers: bool,
    /// 全项目搜索的状态（侧栏「搜索」tab）。
    pub project_search: ProjectSearchState,
    /// 是否已经给项目搜索的输入框挂过 `observe`。
    ///
    /// `render` 每帧都会跑，不加这个 flag 就会每帧挂一个观察者 ——
    /// 一次按键触发 N 次搜索，而每次搜索要读几百个文件。
    project_search_observed: bool,
    /// 「打开文件后要跳到第几行」。由项目搜索的点击设置，
    /// 由 `install_document` 消费。
    ///
    /// 存在的理由：`open_path` 是异步的，点击那一刻文档还没换，
    /// 直接定位会落到旧文档上。见 `open_project_hit`。
    pub pending_goto_line: Option<usize>,

    /// 下一次 `prepaint` 算完光标目标后，**立刻**把光标落到位，不要滑动。
    ///
    /// 打字必须这样。原来是在 `after_edit` 里直接 `caret_anim.snap()`，
    /// 但那一刻新的目标位置还没算出来（目标是在 `prepaint` 里按最新几何
    /// 求的），snap 只是把光标钉在**旧**位置上，然后靠 42ms 时间常数的
    /// 指数平滑慢慢追过去 —— 手快的时候光标永远在追上一帧的位置，
    /// 看起来就是「光标跟不上手」，甚至滑出可见区像丢了。
    pub caret_snap_pending: bool,
    /// 焦点是否在本窗口（定时器需要它，`is_focused` 要 `&Window`，
    /// 而定时器回调里只有 `Context`）
    pub focused: bool,
    /// 拖动时的锚点
    drag_anchor: usize,
    /// 输入法**正在组字**的区间（源码字节）。
    ///
    /// Windows IME 的协议是这样的：
    ///   组字中  → replace_and_mark_text_in_range(None, 组字串, 光标)
    ///   组字结束 → replace_text_in_range(None, 最终串)
    /// 两次调用之间**选区必须覆盖组字串**，否则最终串会插到组字串前面，
    /// 结果是「nihao你好」这种鬼东西 —— 用户看到的就是「中文输入法完全不能用」。
    ///
    /// 所以组字期间：选区 = 组字串的区间（不是光标），并把这个区间记在这里，
    /// 好让 marked_text_range 能报给系统。
    marked: Option<Range<usize>>,
    /// `marked` 区间里**当时**的文本。上屏（`replace_text_in_range`）时
    /// 校验文档里这段是否仍是它 —— 不等说明区间已过期（上次组字被打断、
    /// 或部分输入法对标点不发自陷消息），此时若仍替换旧区间，新标点会
    /// 落在**旧组字位置**而不是光标处，观感就是「光标不动 / 跳回」。
    /// 过期就回落到选区。
    marked_text: Option<String>,
    /// 组字串**内部**的光标（文档字节偏移，`None` = 组字串开头）。
    ///
    /// 只用来定位输入法候选窗，**不参与替换区间的计算** ——
    /// 把它设成选区的话，上屏时就只会替换掉组字串的一半，剩下的拼音留在文档里。
    marked_cursor: Option<usize>,
}

/// 空文档。
///
/// 以前这里是一篇内置示例（标题、列表、表格、代码块各一段）。用户实测
/// 反馈：**只有示例文档会出现各种奇怪的编辑问题，自己手打的文档从来
/// 没有**。示例里浓缩了太多边界情况（嵌套列表紧跟表格、行内标记紧贴
/// 行尾……），把它当默认内容等于让用户一打开就踩在边界上。
///
/// 现在默认是空文档 + 灰色占位提示（见 [`PLACEHOLDER`]），输入第一个字
/// 后占位自动消失。示例仍然保留给冒烟脚本和测试用 —— 设
/// `ANTHEIA_SAMPLE=1` 即可。
const SAMPLE: &str = "";

/// 给测试用的只读视图（`SAMPLE` 是私有的）。
pub const SAMPLE_FOR_TEST: &str = SAMPLE;

/// 内置示例文档，**只在 `ANTHEIA_SAMPLE=1` 时使用**（冒烟脚本、测试）。
///
/// 它浓缩了各种块类型，用来验证排版与绘制；但**不能**当默认内容 ——
/// 见 [`SAMPLE`] 的注释。
pub const DEMO: &str = "# Antheia\n\n花一般轻的 Markdown 编辑器。**加粗**、`行内代码`、[链接](https://example.com)\n\n- 列表项一\n- 列表项二\n  - 嵌套项，缩进要跟着走\n\n1. 有序列表\n2. 第二条\n\n> 引用块：左侧有一条竖线\n\n```rust\nfn main() { println!(\"hi\"); }\n```\n\n| 列 A | 列 B |\n|---|---|\n| 1 | 2 |\n\n---\n\n最后一段。试着点一下标题、删一个字、或者在粗体里打字。\n";

/// 空文档时显示的灰色提示。
///
/// 只描述「能在这里写什么」，**不写快捷键** —— 用户明确说过不需要
/// 「任何 esc 退出之类的」提示文字。这段话在输入第一个字之后立刻消失，
/// 不占任何常驻空间。
pub const PLACEHOLDER: &str = "开始写吧…支持 Markdown 语法";

impl Editor {
    /// 从命令行参数打开文档；没有参数时用内置示例。
    pub fn from_args(cx: &mut Context<Self>) -> Self {
        let mut e = Self::new(cx);
        if let Some(arg) = std::env::args_os().nth(1) {
            let path = PathBuf::from(&arg);
            match antheia_io::read_text(&path) {
                Ok((text, enc, eol)) => {
                    e.doc = Document::new(&text, e.doc.params());
                    if e.show_perf {
                        eprintln!(
                            "[antheia] 打开 {} ({}) {} 字节, 排版 {}µs, {} 行, {} 块",
                            path.display(),
                            enc.name(),
                            e.doc.len(),
                            e.doc.stats().layout_us,
                            e.doc.stats().lines,
                            e.doc.stats().blocks,
                        );
                    }
                    let st = e.doc.stats();
                    e.perf.layout_us = st.layout_us;
                    e.perf.parse_us = st.parse_us;
                    e.perf.plan_us = st.plan_us;
                    e.perf.reindex_us = st.reindex_us;
                    e.path = Some(path);
                    e.encoding = enc;
                    e.eol = eol;
                    e.external_stamp = e.path.as_ref().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
                    if let Some(p) = e.path.clone() { crate::session::touch_recent(&mut e.settings, &p); crate::session::save(&e.settings); }
                    e.ensure_external_watch(cx);
                    e.schedule_syntax(cx);
                    // 文件换了，大纲与文件列表都要重建
                    e.refresh_sidebar();
                }
                Err(err) => {
                    eprintln!("[antheia] 打开 {} 失败：{err}", path.display());
                }
            }
        } else {
            // 没传文件：自动回到**上次的文档**（最近文件第一条）。
            // ANTHEIA_SAMPLE=1 强制用内置示例 —— 冒烟脚本与测试用它，
            // 免得测试实例打开用户正在写的文档。
            if std::env::var_os("ANTHEIA_SAMPLE").is_none()
                && let Some(last) = e
                    .settings
                    .recent
                    .first()
                    .map(|r| PathBuf::from(&r.path))
                    .filter(|p| p.is_file())
            {
                e.open_path(last, cx);
                return e;
            }
            if e.show_perf {
                eprintln!(
                    "[antheia] 内置示例：排版 {}µs, {} 行, {} 块",
                    e.doc.stats().layout_us,
                    e.doc.stats().lines,
                    e.doc.stats().blocks,
                );
            }
        }
        e
    }

    pub fn new(cx: &mut Context<Self>) -> Self {
        // 崩溃恢复的槽位（BACKLOG A3）：每个编辑器一份。
        // 必须和下面所有 `?` 之前一样在这里取，因为
        // `recovery_available` 等字段就要用它。
        let recovery_slot = crate::session::next_recovery_slot();
        // 先读设置：主题与字号都是持久化项，要用它们初始化文档参数。
        let settings = crate::session::load();
        let theme = crate::theme_bridge::load_theme(settings.dark_theme);
        let fonts = Fonts::resolve(
            cx.text_system(),
            Some(settings.font_family.trim()).filter(|f| !f.is_empty()),
        );
        let params = layout_params(&theme, 700.0);
        // 默认空文档；`ANTHEIA_SAMPLE=1` 时才塞内置示例（冒烟脚本/测试用）。
        let initial = if std::env::var_os("ANTHEIA_SAMPLE").is_some() {
            DEMO
        } else {
            SAMPLE
        };
        let doc = Document::new(initial, params);
        let search = crate::search_panel::SearchPanel::new(cx);
        cx.observe(&search.query, |e, _, cx| e.refresh_search(cx))
            .detach();
        let palette = crate::command_palette::CommandPalette::new(cx);
        cx.observe(&palette.query, |_, _, cx| cx.notify()).detach();
        // 在 `settings` 被移动进结构体之前先取出需要的字段
        let initial_line_numbers = settings.line_numbers;
        let mut editor = Self {
            doc,
            theme: theme.clone(),
            theme_epoch: 1,
            theme_anim: None,
            theme_anim_task: None,
            scroll_target: None,
            scroll_anim_task: None,
            scroll_anim_last: None,
            hover_tip: None,
            tip_text: None,
            tip_pos: None,
            word_stats: None,
            word_stats_task: None,
            typewriter: settings.typewriter,
            focus_mode: settings.focus_mode,
            auto_pair: settings.auto_pair,
            backspace_rush_on: settings.backspace_rush,
            backspace_rush: crate::backspace_rush::BackspaceRush::default(),
            fonts,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            scroll_extent_compensation: 0.0,
            sidebar_scroll: gpui::UniformListScrollHandle::new(),
            sidebar_focus: cx.focus_handle(),
            sidebar_cursor: None,
            source_scroll: gpui::UniformListScrollHandle::new(),
            source_lines: None,
            split_sync: None,
            view_mode: ViewMode::Edit,
            path: None,
            encoding: antheia_io::Encoding::Utf8,
            eol: antheia_io::Eol::Lf,
            document_epoch: 0,
            search,
            palette,
            media: crate::media::MediaState::default(),
            syntax: crate::syntax::SyntaxState::default(),
            inline_math: crate::inline_math::InlineMathState::default(),
            pending_file_action: None,
            pending_close_tab: None,
            pending_save_queue: Vec::new(),
            pending_close_window: None,
            file_prompt: false,
            show_stats: false,
            last_edit_instant: None,
            #[cfg(test)]
            latency_capture_count: 0,
            font_picker: None,
            pending_font_focus: false,
            show_settings: false,
            settings_enter_seq: 0,
            settings_was_open: false,
            settings_scroll: gpui::ScrollHandle::new(),
            font_picker_enter_seq: 0,
            font_picker_was_open: false,
            tabbar_enter_seq: 0,
            tabbar_was_visible: false,
            tab_active_seq: 0,
            last_active_tab: 0,
            table_grid_open: false,
            table_grid_hover: None,
            pan_drag: None,
            scrollbar_drag: None,
            image_resize: None,
            image_crop: None,
            link_popup: None,
            scrollbar_hover: false,
            rename_target: None,
            rename_field: None,
            pending_rename_focus: false,
            dirty: false,
            since_edit_ms: 0,
            autosave: true,
            save_error: None,
            saving: false,
            autosave_task: None,
            tip_task: None,
            toast: None,
            toast_task: None,
            queued_toast: None,
            perf: Perf::default(),
            show_perf: settings.debug || std::env::var("ANTHEIA_PERF").is_ok(),
            scroll_trace: std::env::var("ANTHEIA_SCROLL_TRACE").is_ok(),
            show_repro: std::env::var("ANTHEIA_REPRO").is_ok(),
            scroll_follow_pending: false,
            rows: Vec::new(),
            resize_strips: Vec::new(),
            viewport: gpui::size(px(0.0), px(0.0)),
            window_width: 0.0,
            overflow_menu_open: false,
            overflow_menu_pos: point(px(0.0), px(0.0)),
            overflow_menu: Vec::new(),
            content_origin: point(px(0.0), px(0.0)),
            content_width: 700.0,
            content_left: 28.0,
            content_area_width: 700.0,
            viewport_height: 600.0,
            pending_focus: true,
            scroll_applied: false,
            caret_applied: false,
            sidebar: false,
            sidebar_w: SIDEBAR_W,
            sidebar_anim: None,
            sidebar_anim_task: None,
            sidebar_seg_from: 0,
            sidebar_seg_seq: 0,
            sidebar_resize: None,
            sidebar_tab: SidebarTab::Outline,
            files: Vec::new(),
            workspace_root: None,
            collapsed_dirs: std::collections::HashSet::new(),
            tabs: Vec::new(),
            active_tab: 0,
            outline: Vec::new(),
            active_outline: None,
            outline_pin: None,
            last_outline_scroll: None,
            collapsed_outline: HashSet::new(),
            collapsed_callouts: HashSet::new(),
            blink_task: None,
            blink_last: std::time::Instant::now(),
            blink_long_sleep: false,
            table_cols: std::collections::HashMap::new(),
            table_scroll_x: std::collections::HashMap::new(),
            table_widths_loaded: std::collections::HashMap::new(),
            table_freeze: None,
            stab_probe: None,
            stab_shifts: 0,
            table_resize: None,
            table_focus: None,
            settings,
            external_stamp: None,
            external_warning: false,
            window_maximized: false,
            external_base: None,
            pending_conflict_resolution: false,
            external_watch: None,
            recovery_available: crate::session::read_recovery(recovery_slot).is_some(),
            orphan_drafts: crate::session::recoverable_slots()
                .iter()
                .filter(|&&s| s != recovery_slot)
                .count(),
            recovery_slot,
            recovery_task: None,
            external_task: None,
            pending_watch_teardown: Vec::new(),
            external_cancel: None,
            dragging: false,
            source_selecting: false,
            caret_anim: CaretAnim::new(),
            show_line_numbers: initial_line_numbers,
            project_search: ProjectSearchState::new(cx),
            project_search_observed: false,
            pending_goto_line: None,
            caret_snap_pending: false,
            focused: false,
            drag_anchor: 0,
            marked: None,
            marked_text: None,
            marked_cursor: None,
        };
        editor.schedule_syntax(cx);
        editor.autosave = editor.settings.autosave;
        editor.sidebar = editor.settings.sidebar;
        // 持久化的侧栏宽度。**必须夹一次**：settings.json 是纯文本，
        // 用户手改成 0 或者 99999 都读得进来，不夹就会排版出负宽度 / 侧栏
        // 吃掉整个窗口。夹在读取侧而不是写入侧，坏的配置就永远进不了内存。
        editor.sidebar_w = Self::clamp_sidebar_w(editor.settings.sidebar_w);
        editor.sidebar_tab = match editor.settings.sidebar_tab.as_str() {
            "files" => SidebarTab::Files,
            "recent" => SidebarTab::Recent,
            "search" => SidebarTab::Search,
            _ => SidebarTab::Outline,
        };
        // 持久化的字号：与默认不同才生效，省一次全量重排。
        if (editor.settings.font_size - 16.0).abs() > f32::EPSILON {
            let mut p = editor.doc.params();
            p.body_size = editor.settings.font_size;
            editor.theme.typography.body_size = p.body_size;
            editor.theme_epoch += 1;
            editor.doc.set_params(p);
        }
        // 上次退出时的视图（"edit"/"source"/"split"/"read"）
        let mode = match editor.settings.view_mode.as_str() {
            "source" => ViewMode::Source,
            "split" => ViewMode::Split,
            "read" => ViewMode::Read,
            _ => ViewMode::Edit,
        };
        if mode != editor.view_mode {
            editor.set_view(mode, cx);
        }
        // 首个标签（BACKLOG S5）。上面这一大段都在往 `editor` 上摆当前文档的
        // 状态，所以必须**摆完之后**才抽快照 —— 否则快照里是默认值。
        let params = editor.doc.params();
        editor.tabs.push(crate::editor::tabs::Tab {
            doc: std::mem::replace(&mut editor.doc, Document::new("", params)),
            path: editor.path.clone(),
            encoding: editor.encoding,
            eol: editor.eol,
            dirty: editor.dirty,
            caret: 0,
            anchor: 0,
            scroll_y: 0.0,
            view_mode: editor.view_mode,
            title: "未命名 1".to_string(),
            external_stamp: editor.external_stamp,
            show_line_numbers: editor.show_line_numbers,
            typewriter: editor.typewriter,
            focus_mode: editor.focus_mode,
        });
        editor.active_tab = 0;
        // 把文档换回来：上面那次 `replace` 把它换成了空的占位
        editor.load_tab_state(cx);
        // 自动更新检查（RELEASE.md §四 v1）：整个进程一次，30 秒后。
        // 无头测试里 HTTP 客户端未安装，check() 静默失败，不会碰网络。
        crate::update::schedule_on_startup(cx);
        editor
    }

    // ── 编辑动作 ────────────────────────────────────────

    /// 打字或移动光标后调用：重新开始静默期，光标**立刻**回到全亮。
    ///
    /// alpha 也不能平滑恢复：明灭是个周期 1.1s 的曲线，光标可能在
    /// alpha≈0.5 时被打断，平滑回 1.0 要好几帧，每帧一次全窗口重绘。
    /// 打字本来就该是「立刻亮起来」，直接赋值即可。
    pub(crate) fn reset_caret_blink(&mut self) {
        // **不碰 `blink_task`**。
        //
        // 这里原来有一句 `self.blink_task = None`，是整条动画链断掉的根因：
        // 丢弃 `gpui::Task` 只是 detach，那只正在睡的 `Timer::after` 照常
        // 会在原定时刻醒来，然后执行 `e.blink_task = None` —— 清掉的是别人
        // 刚安排好的那只的句柄。句柄一丢，就再没有人给它续命。
        //
        // 实测：中文标点上屏时 `after_edit` 先调这里再 `wake_caret_animation`，
        // 新任务在 ~780µs 后才被第一次 poll，而旧任务在原定时刻醒来把它顶掉
        // —— 日志里 `blink_arm wait=16` 之后 **340ms** 没有任何 `blink_woke`，
        // 光标先顿住、再一跳一跳地挪，五六百毫秒才到位。
        //
        // 定时器只归它自己管（见 `ensure_blink_timer`）。这里只重置明灭相位。
        self.blink_last = std::time::Instant::now();
        self.caret_anim.idle_ms = 0.0;
        self.caret_anim.alpha = 1.0;
    }

    /// 启动光标动画定时器。只启动一次。
    ///
    /// 关键点：
    /// - **间隔自适应**：移动时 16ms，明灭时 55ms，空闲 300ms。
    /// - **只在状态真的变了才 notify**：静止时一次重绘都没有。
    ///   之前是 60ms 死循环无条件重绘，空闲也在满负荷跑，这才是延迟的来源。
    pub(crate) fn ensure_blink_timer(&mut self, cx: &mut Context<Self>) {
        if !self.focused || !self.is_editable() {
            self.blink_task = None;
            return;
        }
        // **已经有一只定时器在跑就什么都别做。**
        //
        // 这里返回是整条链唯一的生存规则：定时器只由它自己醒来后续命，
        // 外部永远不新增第二只。加一次「重排」就意味着丢掉一个处理中的
        // 句柄 —— 而 `gpui::Task` 丢弃只是 detach，睡眠不会中止 —— 于是
        // 那只被丢掉的定时器仍然醒来、仍然清 `blink_task`，把别人刚安排的
        // 那只顶掉。实测代价：`blink_arm wait=16` 之后 342ms 没有任何
        // `blink_woke`，动画链断在那里，光标先顿再跳。
        if self.blink_task.is_some() {
            return;
        }
        // 行过渡动画和光标明灭共用这一个定时器：两者都是「有变化才醒」，
        // 取两者中更急的那个间隔。不新开第二个定时器 —— 那会让空闲时
        // 也有两条链在跑。
        //
        // ## 追赶阶段必须分片，明灭阶段不能分片
        //
        // `blink_task` 一旦睡下去就**没法被外部打断**（`gpui::Task` 丢弃
        // 只是 detach），所以「睡多久」直接决定了光标响应有多钝：
        //
        // - 空闲时 `idle_ms > CARET_IDLE_MS`，`next_tick_ms` 给的是明灭间隔
        //   （55ms）或「距离开始明灭还差多久」（可能是 236ms）。用户恰好
        //   在这段睡眠里打字时，新目标要等睡眠结束才被追踪 —— 实测
        //   `blink_woke wait=236 slept_us=264154`，光标先顿 264ms 再挪。
        // - 追赶阶段（`moving()` 或还没到明灭时刻）间隔本来就 ≤40ms，
        //   分片没有额外代价。
        //
        // 所以**只在追赶阶段**把睡眠封顶在 `CARET_TICK_MS`；一旦进入纯明灭
        // （`idle_ms >= CARET_IDLE_MS` 且不在移动），就让定时器整段睡下去。
        // 否则每 16ms 醒一次，而明灭期间 `alpha` 每帧都在变，`advance` 会
        // 一直返回「变了」→ 每帧重绘 —— 实测空闲时白烧到 16.8 帧/秒。
        let base = self.caret_anim.next_tick_ms();
        let chasing = self.caret_anim.moving() || self.caret_anim.idle_ms < CARET_IDLE_MS;
        let wait = if chasing { base.min(CARET_TICK_MS) } else { base };
        // 记下这一只是不是「长睡」。只有长睡的才允许被 `wake_caret_animation`
        // 打断重排（见那里）；追赶阶段的是短睡，重排反而会丢句柄。
        self.blink_long_sleep = !chasing;
        self.blink_task = Some(cx.spawn(async move |this, cx| {
            gpui::Timer::after(std::time::Duration::from_millis(wait)).await;
            this.update(cx, |e, cx| {
                e.blink_task = None;
                let now = std::time::Instant::now();
                let dt = now.duration_since(e.blink_last).as_secs_f64() * 1000.0;
                e.blink_last = now;
                // 拖选中光标保持实心：它正在被拖动，明灭会让用户以为
                // 松手点没选上（ANEWTypora 同款处理）。
                let caret_moved = e.caret_anim.advance(dt, e.focused && !e.dragging);
                if caret_moved {
                    cx.notify();
                }
                e.ensure_blink_timer(cx);
            })
            .ok();
        }));
    }

    /// 光标目标变了：让动画尽快反映新的目标。
    ///
    /// 分两种情况：
    ///
    /// - **短睡（追赶阶段，≤16ms）**：什么都不用做，它马上就醒。**绝不能**
    ///   丢弃重排 —— `gpui::Task` 丢弃只是 detach，睡眠不会中止，被丢掉的
    ///   那只稍后醒来仍会清 `blink_task`，把新安排的顶掉。实测代价：
    ///   `blink_arm wait=16` 之后 342ms 没有任何一次唤醒，光标先顿再跳。
    /// - **长睡（纯明灭，可能上百毫秒）**：打断它，立刻按短的间隔重排。
    ///   不打断的话，用户正好在这段睡眠里打字就会明显顿住 —— 实测
    ///   `slept_us=264154`，光标先停 264ms 才开始挪。
    ///
    /// 这里只复位 `blink_last`，让醒来时的 `dt` 从「刚刚」开始算，
    /// 不把用户连打的这段时间当成一次插值步长。
    pub(crate) fn wake_caret_animation(&mut self, cx: &mut Context<Self>) {
        self.blink_last = std::time::Instant::now();
        if self.blink_task.is_some() && self.blink_long_sleep {
            // 长睡可以安全打断：它不会在近期醒来，丢掉它没有副作用
            self.blink_task = None;
            self.blink_long_sleep = false;
        }
        self.ensure_blink_timer(cx);
    }

    pub(crate) fn after_edit(&mut self, cx: &mut Context<Self>) {
        // PERF-02：记录编辑进入时刻。只记**第一笔**——比帧快的连续
        // 击键共享同一帧呈现，用户感知的延迟从第一笔算起。
        if self.last_edit_instant.is_none() {
            self.last_edit_instant = Some(std::time::Instant::now());
        }
        self.dirty = true;
        // 编辑会让裁剪状态与文档脱钩（段内容变了），退出裁剪模式。
        self.image_crop = None;
        self.collapsed_callouts.clear();
        self.doc.set_collapsed_lines(&[]);
        // 光标**不**在这里落位，也不设 `caret_snap_pending`：目标由
        // `prepaint` 按**最新几何**重算，插值自己去追
        // （见 docs/CONVENTIONS.md §2「改目标而不是改插值」）。
        //
        // 这里踩过两次坑：先是直接 `snap()` —— 那一刻新几何还没算出来，
        // 只是把光标钉在旧位置上，手快时永远慢一拍；后来改成「打字一律
        // snap」，那是把动效删掉换性能，方向也是错的。正确做法只有一个：
        // 每帧把目标更新到位，让插值去追。
        // 光标必须留在可见区里。
        //
        // 之前只有**移动光标**（方向键、点击）才会把它滚进视口，打字不会。
        // 于是在最后一行打字、或一行折行把光标挤到视口下方之后，光标所在
        // 的行不在本帧要画的行里，`paint_caret` 找不到那一行就直接 `return`
        // —— 表现为「光标不见了」，得手动滚一下才回来。
        //
        // 滚动跟随读取本帧上报后的折行与单元格几何，不使用编辑前的字形。
        //
        // **媒体高度必须先于视口补偿恢复**：rebuild 把媒体块的行高重置
        // 成基线（图片的 276px 一类），而 `preserve_view_after_source_edit`
        // 用 `doc.y_of_line` 算补偿 —— 这时编辑点下方的媒体块还没有
        // 恢复高度，补偿就会差出一张图的高度，帧内折行校正又按这个
        // 错位的视口钉锚，用户看到的就是「按回车，视口跳一大截」。
        // 先把媒体高度迁移回来（`media.generation` 与文档代数比对，
        // 幂等），再算补偿 —— 上次真机溯源日志里 preserve 时 total
        // 1018 / 帧尾 1294 的差（正好一张图）就是它。
        self.sync_media_heights();
        self.cancel_scroll_anim();
        self.preserve_view_after_source_edit();
        self.scroll_follow_pending = true;
        // 重新开始自动保存的静默计时：连续打字时不该每敲一个字写一次盘
        self.since_edit_ms = 0;
        self.ensure_autosave_timer(cx);
        // 大纲跟着内容走 —— 但**只在侧栏开着的时候**算。
        // `outline()` 要遍历全部排版行，20000 行的文档每个按键都白跑一遍
        // 是纯粹的浪费（侧栏收起来时没人看得到）。
        if self.sidebar {
            self.outline = self.doc.outline();
        }
        self.reset_caret_blink();
        // **编辑后立刻按新间隔重排动画定时器。**
        //
        // 不这么做的话：定时器还按上一次的决定在睡（静止期=55ms，实测
        // Windows 上是 62ms），而光标的新目标要等下一帧 `prepaint` 才写得进
        // `caret_anim`；等目标写进去了，那个 62ms 的觉还没睡完 —— 于是光标
        // 先「顿」一下再开始挪。实测中文标点上屏后累计 340ms 才开始动，
        // 500ms 才到位（用户看到的「停顿一会儿，然后闪到位置」）。
        //
        // `reset_caret_blink` 只把 alpha 拉回 1，不动定时器；重排必须显式做。
        self.wake_caret_animation(cx);
        self.refresh_search(cx);
        self.schedule_syntax(cx);
        // 表格列宽缓存的清理（BACKLOG B5）。
        //
        // 早先这里是 `table_cols.clear()` —— **每编辑一次就整份清空**。
        // 但 key 里带 `BlockId`（内容寻址），改了内容的表格自然换 key、
        // 旧条目本来就不会再命中；清空的唯一效果是「用户刚拖好的列宽，
        // 在文档里随便改个字就弹回自适应」。而表格恰恰是打字最频繁的
        // 地方之一，于是列宽几乎永远拖不住。
        //
        // 只淘汰已不存在的块，仍在文档内的列宽和水平滚动位置继续保留。
        self.prune_table_cols();
        // 表格焦点里存的是**字节区间**，内容一变就可能是过期坐标
        // （上方插一个字，整张表都往后挪）。宁可丢掉它、回退到「光标
        // 所在格」的现算结果 —— 那永远是准的。见 `TableFocus` 的注释。
        self.table_focus = None;
        self.ensure_recovery_task(cx);
        self.schedule_word_stats(cx);
        self.perf.layout_us = self.doc.stats().layout_us;
        cx.notify();
    }

    /// 勾任务框专用的编辑收尾：内容变了，**视口不动**。
    ///
    /// `after_edit` 在不增删行时会把光标滚进视口。勾 todo 恰恰是
    /// 「光标留在原地、用户看的是另一处」的动作 —— 滚动一次就等于
    /// 点一下把视图拽回旧光标，用户看到的是「点任务项会跳」。
    /// 这里在编辑前后把滚动偏移原样钉住，并停掉期间可能启动的动画。
    pub(crate) fn after_edit_keeping_view(&mut self, cx: &mut Context<Self>) {
        let keep = self.scroll.offset();
        self.after_edit(cx);
        self.scroll.set_offset(keep);
        // after_edit 里的 scroll_caret_into_view 会置「持续跟随」旗标
        // （几何修正落地后把视口带到光标处）—— 本方法的语义是
        // **视口不许动**，旗标必须清掉，否则后续帧的修正照样把
        // 视口拽到光标处（勾选框测试抓住：-3212 → -5626）。
        self.scroll_follow_pending = false;
    }

    fn ensure_recovery_task(&mut self, cx: &mut Context<Self>) {
        if self.recovery_task.is_some() {
            return;
        }
        self.recovery_task = Some(cx.spawn(async move |this, cx| {
            // 去抖：连续打字只留最后一次
            gpui::Timer::after(std::time::Duration::from_millis(500)).await;
            // ── F-04：全文复制搬到后台 ──
            //
            // 早先这里在 UI 线程做 `e.doc.source().to_string()`，然后
            // **>16MiB 直接跳过**（注释说「怕制造同等大小的临时副本」）。
            // 两个问题：
            // 1. 大文档完全没有崩溃恢复 —— 而大文档恰恰是用户最不想
            //    丢的那种；
            // 2. 中等文档（几 MB）每次去抖都要在 UI 线程复制一遍全文，
            //    打字停顿 500ms 就卡一下。
            //
            // 现在只克隆 Rope（ropey 的 Rope 是**结构共享的树**，克隆
            // 只复制少量节点，不复制正文），把 `to_string()` 放到后台
            // 线程。UI 线程只付一次浅拷贝的钱。
            let rope = this
                .update(cx, |e, _| {
                    e.recovery_task = None;
                    (
                        e.doc.rope().clone(),
                        e.path.as_ref().map(|p| p.to_string_lossy().to_string()),
                        e.doc.selection().head,
                        e.recovery_slot,
                    )
                });
            let Ok((rope, path, cursor, slot)) = rope else {
                return;
            };
            cx.background_executor()
                .spawn(async move {
                    let recovery = crate::session::Recovery {
                        path,
                        text: rope.to_string(),
                        cursor,
                        saved_at: crate::session::now(),
                    };
                    crate::session::write_recovery(slot, &recovery);
                })
                .detach();
        }));
    }

    pub(crate) fn set_line_prefix(&mut self, prefix: &str, cx: &mut Context<Self>) {
        let sel = self.doc.selection();
        let r = sel.range();
        // 收集涉及的行首偏移。用 `line_range` 逐行推进而不是按索引查表：
        // 索引 API 只用来取行数，行首仍以 `line_range(offset)` 为准，
        // 保证和别处的「行」定义完全一致。
        let mut starts = Vec::new();
        {
            let mut off = r.start;
            let end = r.end;
            loop {
                let line = self.doc.line_range(off);
                starts.push(line.start);
                // 下一行从本行末尾之后开始
                if line.end >= end {
                    break;
                }
                off = line.end;
                // `line_range` 的 end 可能停在 `\n` 之前，跳过它
                if off < self.doc.len()
                    && self.doc.source_range(off..off + 1).as_ref() == "\n"
                {
                    off += 1;
                }
                if off > self.doc.len() {
                    break;
                }
            }
        }
        let mut changed = false;
        // 从后往前改：前面的行改动不会影响后面行的偏移
        for line_start in starts.into_iter().rev() {
            let line = self.doc.line_range(line_start);
            let existing = self.doc.source_range(line.clone()).to_string();
            let has = existing.starts_with(prefix);
            // 同一家族的其它前缀也先摘掉，避免 `# 标题` 按 H2 变成 `## # 标题`。
            //
            // 家族划分（同族互斥）：
            //   * 标题：`#`/`##`/…   —— 任意级换任意级
            //   * 列表：`- `/`* `/`+ ` —— 不分种类
            //   * 有序列表：`1. `/`2) ` 等数字序号
            //   * 任务：`- [ ] `/`- [x] `
            //   * 引用：`> `/`>> `
            //   * 分隔线：`---`/`***`/`___`
            //
            // 注意**任务列表与无序列表前缀重叠**：`- [ ] ` 也以 `- ` 开头。
            // 所以判断顺序是从长到短，先认任务再认列表 —— 否则给一个任务行
            // 按「无序列表」会变成 `- - [ ] `。
            let strip = if has {
                prefix.len()
            } else if prefix.starts_with('#') {
                existing.chars().take_while(|c| *c == '#').count()
                    + usize::from(existing.trim_start_matches('#').starts_with(' '))
            } else if prefix == "- [ ] " || prefix == "- [x] " {
                // 现有的任务标记（`- [x] `、`* [ ] ` 都算）
                let t = existing.trim_start_matches(['-', '*', '+']);
                if t.starts_with(" [ ] ") || t.starts_with(" [x] ") || t.starts_with(" [X] ") {
                    existing.len() - t.len() + 6
                } else {
                    0
                }
            } else if prefix == "- " {
                // 无序列：含任务行（`- [ ] ` 也先缩成 `- `）
                if existing.starts_with("- ") || existing.starts_with("* ") || existing.starts_with("+ ") {
                    2
                } else if let Some(n) = ordered_prefix_len(&existing) {
                    // 有序 → 无序也要换族，否则会叠成 `- 1. 项目`
                    n
                } else {
                    0
                }
            } else if prefix == "1. " {
                ordered_prefix_len(&existing).unwrap_or(0)
            } else if prefix == "> " {
                existing.chars().take_while(|c| *c == '>').count()
                    + usize::from(existing.trim_start_matches('>').starts_with(' '))
            } else if prefix == "---" {
                let t = existing.trim_end();
                if t == "***" || t == "___" || t == "- - -" || t == "* * *" {
                    t.len()
                } else {
                    0
                }
            } else {
                0
            };
            if strip > 0 {
                self.doc.replace(line.start, line.start + strip, "");
                changed = true;
            }
            if !has {
                self.doc.replace(line.start, line.start, prefix);
                changed = true;
            }
        }
        if changed {
            // 光标落到文字起点：重新吸附一次，避免停在刚插入的 `# ` 中间
            let head = self.doc.selection().head;
            let snapped = self.doc.snap_offset(head);
            self.doc
                .set_selection_raw(Selection::caret(snapped.min(self.doc.len())));
            self.after_edit(cx);
        }
    }

    pub fn insert_text(&mut self, s: &str, cx: &mut Context<Self>) {
        if s.is_empty() {
            return;
        }
        self.snap_selection();
        if self.doc.insert(s) {
            self.after_edit(cx);
        }
    }

    pub fn backspace(&mut self, cx: &mut Context<Self>) {
        self.snap_selection();
        let revision = self.doc.revision();
        self.doc.delete_backward();
        if self.doc.revision() != revision {
            self.after_edit(cx);
        }
    }

    /// 按住删除键时的加速删除：按 [`Granularity`] 一次删掉更多。
    ///
    /// 四档都由**已有**的 API 组合，不新增文档层逻辑：
    /// - `Char`   —— 走正常的 `delete_backward()`
    /// - `Word`   —— `previous_word()`
    /// - `Line`   —— `line_range()`
    /// - `Paragraph` —— 往上找连续非空行
    ///
    /// 有选区时**一律删选区**，不管哪一档 —— 选中了东西再按住删除，
    /// 用户的意图是清除选区，不是清除选区所在的行。
    /// 测试用：直接按指定步长删。
    ///
    /// 生产路径是 `on_key_down` 里「先问 `BackspaceRush` 要步长、再删」，
    /// 而测试环境没法模拟平台的 `is_held`（gpui 的 test window 不走
    /// Windows 消息循环），所以把「按步长删」这一步单独露出来。
    pub(crate) fn delete_backward_fast_for_test(&mut self, step: crate::backspace_rush::Step, cx: &mut Context<Self>) {
        self.delete_backward_step(step, cx);
    }

    /// 按 [`Step`] 往左删。
    ///
    /// ## 为什么是「删 N 个字符」而不是「删一个词/行/段」
    ///
    /// 第一版按整词/整行/整段删，用户反馈**「一下全删了」** ——
    /// 从「删一个词」跳到「删一整行」没有过渡，跳到「删整段」更是一下
    /// 吃掉几百字。现在只删**固定个数的字符**，上界 12 个（约半行汉字），
    /// 想删更多就多按一会儿 —— 删的过程始终是看得见、来得及松手的。
    ///
    /// 有选区时**一律删选区**：选中了东西再按住退格，用户想清掉选区。
    fn delete_backward_step(
        &mut self,
        step: crate::backspace_rush::Step,
        cx: &mut Context<Self>,
    ) {
        self.snap_selection();
        // 表格格内的边界护栏在 **doc 层**（delete_backward 本体）。
        let sel = self.doc.selection();
        if !sel.is_empty() {
            self.doc.delete_backward();
            self.after_edit(cx);
            return;
        }
        if step.chars <= 1 {
            // 普通删除：走原有路径（它处理 grapheme 边界与 marker 吸附）
            let revision = self.doc.revision();
            self.doc.delete_backward();
            if self.doc.revision() != revision {
                self.after_edit(cx);
            }
            return;
        }
        // 加速删除：一次删 N 个**字素**（不是字节，也不是 UTF-16 单元）。
        // 用 prev_char 逐字回退，避免把汉字/emoji 从中间切断。
        let mut start = sel.head;
        for _ in 0..step.chars {
            if start == 0 {
                break;
            }
            start = prev_char(&self.doc, start);
        }
        // 表格格内：加速删除也不许越过本格边界
        if let antheia_doc::TableDeleteContext::InCell(cell) =
            self.doc.table_delete_context(sel.head)
            && start < cell.start
        {
            start = cell.start;
        }
        if start >= sel.head {
            return;
        }
        // 加速删除**整体一次撤销**：按住删掉一段后按 Ctrl+Z，
        // 期望一次退回去，而不是一下一下撤销几十次。
        self.doc.break_undo_group();
        if self.doc.replace(start, sel.head, "") {
            self.after_edit(cx);
        }
    }

    /// 当前命令面板里有几条命中项。
    ///
    /// 上下键需要它来夹住 `selected`（原来 `down` 没有上界，一直加，
    /// 变成隐形的「越界选中」—— 按回车什么都执行不了）。
    fn palette_hit_count(&self, cx: &Context<Self>) -> usize {
        let q = self.palette.query.read(cx).text.clone();
        match self.palette.mode {
            crate::command_palette::PaletteMode::Files => self.palette.filtered_files(self, &q).len(),
            crate::command_palette::PaletteMode::Commands => self.palette.filtered(&q).len(),
        }
    }

    pub fn delete_forward(&mut self, cx: &mut Context<Self>) {
        self.snap_selection();
        // 表格格内的边界护栏在 **doc 层**（delete_forward 本体）：
        // 格子的源码区间只有文档层有权威答案，视图层二手数据不可靠。
        let revision = self.doc.revision();
        self.doc.delete_forward();
        if self.doc.revision() != revision {
            self.after_edit(cx);
        }
    }

    /// 插入/删除前，把选区端点拉出 marker（否则会插到 `**` 中间）。
    ///
    /// **有选区时绝不能把它塌成光标** —— 见 [`snap_for_edit`]。
    /// `doc.delete_backward()` / `insert()` 本身就会整段处理选区，
    /// 我们要做的只是别把选区弄丢。
    fn snap_selection(&mut self) {
        let sel = snap_for_edit(&self.doc);
        self.doc.set_selection_raw(sel);
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if self.doc.undo() {
            self.after_edit(cx);
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        if self.doc.redo() {
            self.after_edit(cx);
        }
    }

    /// 实测高度落地后，绘制、光标和命中测试一起采用最新的 RowBox。
    pub(crate) fn sync_row_boxes(&self, oy: f32, rows: &mut Vec<PaintedRow>) {
        let boxes = antheia_doc::row_boxes(
            &self.doc,
            (f32::from(self.content_origin.x), oy),
            self.content_left,
            -f32::from(self.scroll.offset().y),
            self.viewport_height,
            PAD_TOP,
            crate::doc_view::OVERSCAN_LINES,
        );
        rows.retain_mut(|row| {
            if let Ok(i) = boxes.binary_search_by_key(&row.line, |b| b.line) {
                row.box_ = boxes[i];
                true
            } else {
                false
            }
        });
    }

    pub(crate) fn ensure_autosave_timer(&mut self, cx: &mut Context<Self>) {
        self.autosave_task = None;
        if !self.autosave || !self.dirty || self.path.is_none() {
            return;
        }
        // 合并冲突未解决：自动保存挂起（见字段注释），等显式保存。
        if self.pending_conflict_resolution {
            return;
        }
        // 间隔在进定时器时捕获即可；用户改设置后下一次编辑会用新值。
        let delay = self.settings.autosave_ms.max(200);
        self.autosave_task = Some(cx.spawn(async move |this, cx| {
            gpui::Timer::after(std::time::Duration::from_millis(delay)).await;
            this.update(cx, |e, cx| {
                e.autosave_task = None;
                if e.marked.is_some() {
                    e.ensure_autosave_timer(cx);
                    return;
                }
                if e.autosave && e.dirty {
                    e.save(cx);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    // ── 命中测试 ────────────────────────────────────────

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
        // **标记切换的滚动锚定**（用户报「鼠标按下就会下滑」）：点击会
        // 切换 active 块 —— 新块露标记（长行重新折行、变高），旧块藏
        // 标记（收缩），两个方向的高度变化叠加成整页位移。以**点击
        // 目标行**为锚：重排前后它的 y 差直接补进滚动偏移，光标行在
        // 屏幕上纹丝不动，剩下的只有该行自身的折行变化。
        let click_line = self.doc.line_index_of(off);
        let click_line_old_y = click_line.map(|i| self.doc.y_of_line(i));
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
        // **滚动锚定补偿**：上面的选区切换让 active 块的标记露出/隐藏，
        // 目标行的 y 随之变化（上方行高变化之和）。差值补进滚动偏移，
        // 光标行在屏幕上纹丝不动。
        if let (Some(i), Some(oy)) = (click_line, click_line_old_y) {
            let delta = self.doc.y_of_line(i) - oy;
            if delta.abs() > 0.5 {
                let cur = f32::from(self.scroll.offset().y);
                self.scroll
                    .set_offset(point(self.scroll.offset().x, px(cur - delta)));
            }
        }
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

/// 侧栏的初始宽度。`render_sidebar` 与折行宽度的扣减必须用**同一个值**，
/// 而这个值现在是用户可拖的（`Editor::sidebar_w`），常量只负责初值。
pub const SIDEBAR_W: f32 = 216.0;

/// 侧栏宽度的下限：160px。
///
/// 收窄的极限不是「看起来还能看」而是**标签页还能并排**：侧栏顶部四个
/// 标签「大纲 / 文件 / 最近 / 搜索」各约 26~28px 宽再加间距与 8px 内边距，
/// 合计约 140px —— 再窄就开始挤成两行，或者被 flex 压到没法点。
pub const SIDEBAR_W_MIN: f32 = 160.0;

/// 侧栏宽度的上限：420px。
///
/// 上限的约束在**正文**而不是侧栏自己：编辑视图的正文有行宽天花板
/// （46em，16px 字号下约 736px），但窗口最小宽度只有 640px 左右，
/// 侧栏一旦超过 420，正文可排版宽度就掉到 `usable_width` 的 200px 兜底
/// 附近 —— 每行只剩十来个字，折行密到没法读。420 时 1400px 宽的窗口
/// 还剩 ~980px 给正文，够用。
pub const SIDEBAR_W_MAX: f32 = 420.0;

// 复制/剪切/粘贴**不在** `handle_key` 里手写快捷键，而是走 gpui 的
// action 系统：
// - macOS 是 Cmd、Windows/Linux 是 Ctrl，一处写全平台生效
// - Linux/X11 的**中键粘贴**由平台层直接派发这个动作，不用自己实现
// - 与 gpui 自己的键位分发顺序一致，不会和 on_key_down 抢同一个按键
gpui::actions!(editor, [Copy, Cut, Paste]);

/// 侧栏右边缘拖拽条的宽度。
///
/// 6px 与表格列宽拖拽条一致：3px 太细，鼠标要瞄；再宽就会吃掉侧栏里
/// 大纲行右侧的点击面积（大纲整行可点跳转），8px 开始会有「点行跳转
/// 却调出拖拽」的误触。
pub(crate) const SIDEBAR_DRAG_W: f32 = 6.0;

/// 侧栏展开/收起动画的帧数。10 帧 × 16ms ≈ 160ms —— Apple HIG 的
/// 「200ms 以内、缓出」区间，与 toast 进场同一档。
pub(crate) const SIDEBAR_ANIM_FRAMES: u32 = 10;

/// 任务方框的**命中放大值**（px）。
///
/// 方框本身只有字号 0.78 见方（16px 字号 ≈ 12px），鼠标和手指都不好点。
/// 向外扩 5px 后命中区约 22px，但仍小于字号 —— 不会伸到文字上，
/// 于是「想选中这一行」不会误触发勾选。
const CHECKBOX_HIT_PAD: f32 = 5.0;

/// 侧栏一次拖拽的起点（`<width>` 是拖拽瞬间的宽度）。
///
/// 存「按下时的宽度 + 按下时的 x」而不是每帧 `sidebar_w += dx`：
/// 后者会把每一次鼠标移动的舍入误差累加进去，而且鼠标移动事件有合并
/// （快速拖动时一帧可能跳 20px），累加会丢增量。用「起点 + 总位移」
/// 再夹上下限，结果只取决于当前位置，与帧率无关。
///
/// 为什么放在 `Editor` 上而不是 gpui 的 `on_drag`：本项目的拖动手势
/// （表格列宽、正文拖选）全是「mouse_down 记起点 → on_mouse_move 更新」
/// 这一套，没有用过 gpui 的 drag 抽象；沿用同一套，光标和事件就都只有
/// 一条路径。代价是**拖到侧栏外面（正文上）鼠标松开**时收不到 mouse_up，
/// 所以拖拽期间把 body 最外层也当成兜底监听点（见 `render` 里的
/// `on_mouse_up`），任何一处松开都能收尾。
#[derive(Clone, Copy, Debug)]
pub struct SidebarResize {
    pub start_x: f32,
    pub start_w: f32,
}

/// 主题过渡动画的帧数：12 帧 × 16ms ticker ≈ 192ms。
///
/// 取值原则：200ms 以内做完，超过就是「等它动画」而不是「操作有反馈」。
pub const THEME_ANIM_FRAMES: u32 = 12;

/// Split 源码窗每行的固定高度。行高恒定是 uniform_list 的前提，
/// 也是「滚动偏移 ÷ 行高 = 行号」换算的前提 —— 布局与换算必须同源。
pub(crate) const SOURCE_ROW_H: f32 = 20.0;

/// toast 的顶边距。标题栏 34px（`TITLEBAR_H`）+ 6px 间隙。
///
/// 小于 34 会压住标题栏右侧的按钮；再大就离产生动作的地方太远，
/// 视线要往下找 —— 40px 时 toast 就贴在「视图模式 / 保存 / 菜单」
/// 那一排的正下方。
pub const TOAST_TOP: f32 = 40.0;

/// toast 的右边距。取 12，与标题栏右侧按钮组的内边距同一档，
/// toast 右边缘因此落在菜单按钮右边缘下方，视觉上对齐成一列。
pub const TOAST_RIGHT: f32 = 12.0;

/// 悬停 tooltip 的寿命。鼠标停在按钮上超过这个时间还没走，
/// 说明用户已经不指望它了，自己消失。
///
/// 1.2 秒是这么定的：读一句「编辑视图 → 源码」大约 0.4 秒，
/// 再留 2~3 倍余量让人能读完并反应；macOS 的 tooltip 也是秒级。
pub const TIP_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1200);

/// 标题栏字数统计的悬停说明。
///
/// 「字」「词」的口径不解释就容易被当成 bug（中文文档报「0 词」、
/// 标点也算一个字）。压成一行，与其它 tooltip 一样用「·」分档，
/// 只说定义，不重复标题栏已有的数字。
pub const WORD_STATS_TIP: &str = "字数：非空白字符 · 词数：西文单词";

/// 格式工具栏高度（`format_bar::render_format_bar` 里的 `h(px(34.0))`）。
/// 视口高度计算要扣掉它。
pub const FORMAT_BAR_H: f32 = 34.0;

/// 滚动条的横向命中宽度（像素）。
///
/// 实际滚动条宽度由 `scrollbar_width` 设成 8px。这里放宽到 16px：
/// 拖动时手往往会滑出去一两个像素，命中区窄了就会「拖着拖着松手」。
pub const SCROLLBAR_HIT_W: f32 = 16.0;

/// 跳转（大纲点击、搜索命中、快速打开）后目标行在视口里的位置比例。
///
/// 0.33 = 上部三分之一。用户要求「跳到中间偏上的位置」——
/// 放到正中会让上文占掉一半，而跳转的主要意图是读**下面的内容**。
///
/// 侧栏「当前是哪一节」的判断也用这个值（见 `update_active_outline`）：
/// 两处必须同源，否则跳过去之后高亮的不是刚点的那一节。
pub const JUMP_ANCHOR_RATIO: f32 = 0.33;

// ══════════════════════════════════════════════════════════════
//  动效时长 —— 全部集中在这里
// ══════════════════════════════════════════════════════════════
//
// 编辑器里所有会动的东西（光标、行、滚动、主题切换）共用这一组时间。
// 散落着写魔法数字的结果是：每一处单独看都合理，凑在一起节奏就对不上
// —— 光标 20ms、行 32ms、滚动 190ms，同一次回车里三个速度一起出现，
// 就看出「先顿一下、再弹一下」。
//
// 取值依据（Apple HIG 的 Motion 一节）：
// - 界面要**立刻**回应，200ms 以内做完；超过这个数是「等它动画」，
//   不是「操作有反馈」。
// - 用缓出（ease-out），起步快、收尾慢 —— 物体在减速停下，
//   符合人眼对质量的预期。
// - 同一时刻只让**一组**东西动。上下级同时各自插值必然看起来别扭。

/// 光标跟随的时间常数（毫秒）。21ms → 95% 到位约 63ms。
///
/// 光标是「一个点」，必须跟手。再慢就会被读成延迟。
const CARET_MOVE_TAU_MS: f64 = 21.0;


/// 单帧插值的步长上限（毫秒）。定时器可能睡过头，不封顶就会「跳一下再滑」。
pub(crate) const ANIM_MAX_STEP_MS: f64 = 16.0;

/// 跳转滚动的平滑时间常数（毫秒）。46ms → 95% 到位约 138ms。
///
/// 落在「看得出顺滑、但不用等」的区间。只影响跳转（大纲、搜索命中），
/// 光标跟随是直接落位的，不读这个值。
pub(crate) const SCROLL_TAU_MS: f64 = 46.0;

/// 浮层（命令面板 / 设置面板 / 字体选择器）进场：淡入 + 4px 上滑，
/// 遮罩单独淡入。退场即时 —— gpui 的动画是单向的，同一元素做不了
/// 两段（toast 的同款取舍，见 toast 进场注释）。
pub(crate) const PANEL_ENTER_MS: u64 = 150;
pub(crate) const MASK_FADE_MS: u64 = 120;
/// Tab 栏首次出现 / 活动标签切换的淡入。
pub(crate) const TAB_ANIM_MS: u64 = 150;

/// 动画定时器的**睡眠分片**（ms）。整段睡下去的话，动画最多晚 `wait`
/// 才开始，第一帧就会跳。
const CARET_TICK_MS: u64 = 16;

/// 打字/移动光标之后，等这么久才开始明灭。
pub const CARET_IDLE_MS: f64 = 420.0;
/// 明灭一个完整周期。
pub const CARET_BLINK_PERIOD_MS: f64 = 1100.0;
/// 位置变化超过这个量才值得重绘（px）。
const CARET_MOVE_EPS: f32 = 0.1;
/// alpha 变化超过这个量才值得重绘。
///
/// 明灭是余弦，一个 1.1s 的周期里每帧只动 1.5% 左右 —— 用 0.008 的
/// 阈值就得每帧重绘（约 18 次/秒），而这正是「延迟高」的来源：
/// 每次重绘都要把整篇可见内容重新画一遍。
/// 取 0.08 相当于一个周期只重绘十来次，肉眼看仍是平滑渐变。
const CARET_ALPHA_EPS: f32 = 0.08;

impl Editor {
    /// 欢迎页可见性：**无路径**且正文为空。有路径的空文档（新建标签
    /// 还没写）不算 —— 那是一张正在写的纸，别拿欢迎页盖住它。
    pub(crate) fn welcome_visible(&self) -> bool {
        self.path.is_none() && self.doc.is_empty()
    }

    /// 空文档欢迎页。取代原来的「开始写吧…」一行灰字：应用名、
    /// 打开 / 新建两个入口、最近文件 —— 启动后第一眼就能落到下一步。
    ///
    /// 与占位提示同一个机制：**独立的绝对定位层**，不是文档内容
    /// （内容会被保存/删掉）；是 `DocView` 的兄弟节点，不包父层
    /// （包了会遮断滚动）。外围空白不拦鼠标 —— 点空白仍会落光标。
    /// 没放快捷键提示行：把快捷键当说明书贴在界面上是本项目明令
    /// 不要的 UI（见 render 里 mode badge 的删除记录）。
    pub(crate) fn render_welcome(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme.clone();
        let body_font = self.fonts.body.family.clone();
        let editor = cx.entity();
        let show_ext = self.settings.show_file_extensions;
        // 最近文件前 6 个。recent 本身「最近用的在前」（打开即顶到最前），
        // 前 6 个正好是高频续写的那几篇。
        let recents: Vec<(String, String, PathBuf)> = self
            .settings
            .recent
            .iter()
            .take(6)
            .map(|r| {
                let path = PathBuf::from(&r.path);
                let label =
                    crate::session::display_file_name(&path, show_ext);
                // 目录提示只留尾部两段（与命令面板文件模式同一拼法）：
                // 「不同目录的同名文件」需要一点上下文。
                let dir = path
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                let parts: Vec<&str> =
                    dir.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
                let hint = parts
                    .iter()
                    .rev()
                    .take(2)
                    .rev()
                    .copied()
                    .collect::<Vec<_>>()
                    .join("/");
                (label, hint, path)
            })
            .collect();

        let mut col = gpui::div()
            .id("antheia-welcome")
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(18.0));

        col = col
            .child(
                gpui::div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        gpui::div()
                            .text_size(px(22.0))
                            .font_family(body_font.clone())
                            .text_color(crate::theme_bridge::hsla(theme.text))
                            .child("Antheia"),
                    )
                    .child(
                        gpui::div()
                            .text_size(px(12.5))
                            .font_family(body_font.clone())
                            .text_color(crate::theme_bridge::hsla(theme.text_faint))
                            .child("本地优先 · 所见即所得的 Markdown 编辑器"),
                    ),
            )
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child({
                        let ed = editor.clone();
                        gpui::div()
                            .id("welcome-open")
                            .cursor(gpui::CursorStyle::PointingHand)
                            .h(px(30.0))
                            .px(px(14.0))
                            .flex()
                            .items_center()
                            .gap_1()
                            .rounded_md()
                            .bg(crate::theme_bridge::hsla(theme.accent))
                            .text_color(crate::theme_bridge::hsla(theme.accent_text))
                            .text_size(px(12.5))
                            .font_family(body_font.clone())
                            .hover(|d| d.opacity(0.92))
                            .child("打开 Markdown 文件…")
                            .on_click(move |_, _, cx| {
                                ed.update(cx, |e, cx| e.choose_file(cx));
                            })
                    })
                    .child({
                        let ed = editor.clone();
                        gpui::div()
                            .id("welcome-new")
                            .cursor(gpui::CursorStyle::PointingHand)
                            .h(px(30.0))
                            .px(px(14.0))
                            .flex()
                            .items_center()
                            .gap_1()
                            .rounded_md()
                            .border_1()
                            .border_color(crate::theme_bridge::hsla(theme.border))
                            .text_color(crate::theme_bridge::hsla(theme.text_muted))
                            .text_size(px(12.5))
                            .font_family(body_font.clone())
                            .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                            .child(
                                gpui::svg()
                                    .path("icons/file-plus.svg")
                                    .size(px(14.0))
                                    .text_color(crate::theme_bridge::hsla(theme.text_muted)),
                            )
                            .child("新建")
                            .on_click(move |_, window, cx| {
                                ed.update(cx, |e, cx| {
                                    e.request_file_action(FileAction::New, window, cx);
                                });
                            })
                    }),
            );

        if !recents.is_empty() {
            let mut list = gpui::div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.0))
                .child(
                    gpui::div()
                        .mt(px(10.0))
                        .text_size(px(11.0))
                        .font_family(body_font.clone())
                        .text_color(crate::theme_bridge::hsla(theme.text_faint))
                        .child("最近文件"),
                );
            for (i, (label, hint, path)) in recents.into_iter().enumerate() {
                let open_ed = editor.clone();
                list = list.child(
                    gpui::div()
                        .id(SharedString::from(format!("welcome-recent-{i}")))
                        .cursor(gpui::CursorStyle::PointingHand)
                        .h(px(26.0))
                        .px(px(10.0))
                        .rounded_sm()
                        .w(px(340.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                        .text_size(px(12.0))
                        .font_family(body_font.clone())
                        .text_color(crate::theme_bridge::hsla(theme.text_muted))
                        .child(
                            gpui::div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(label),
                        )
                        .child(
                            gpui::div()
                                .max_w(px(160.0))
                                .min_w_0()
                                .truncate()
                                .text_size(px(10.5))
                                .text_color(crate::theme_bridge::hsla(theme.text_faint))
                                .child(hint),
                        )
                        .on_click(move |_, window, cx| {
                            open_ed.update(cx, |e, cx| {
                                e.request_file_action(FileAction::Open(path.clone()), window, cx);
                            });
                        }),
                );
            }
            col = col.child(list);
        }
        // 160ms 淡入：只在挂载（切到空文档）时播一次。动画是链式最后
        // 一步（with_animation 返回包装类型，不能再补子节点）。
        col.with_animation(
            "welcome-fade",
            Animation::new(std::time::Duration::from_millis(160)),
            |d, delta| d.opacity(delta),
        )
        .into_any_element()
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        // 最大化状态给标题栏的「最大化 / 还原」按钮用。每帧同步，
        // 别处（拖动标题栏到屏幕边缘的 Windows 吸附）改动也能跟上。
        self.window_maximized =
            matches!(window.window_bounds(), gpui::WindowBounds::Maximized(_));
        // 释放上一次换文档时挪出来的旧 watcher。
        //
        // （为什么不在挪的地方直接 drop：那里持有 `&mut self`，而
        // `FileWatcher` 内含后台线程的 `JoinHandle`，join 会同步等待。
        // 虽然那线程不碰 `&mut Editor`，但把“等待”放在渲染开头更安全、
        // 也更容易看出是谁在等。）
        if !self.pending_watch_teardown.is_empty() {
            let retired: Vec<_> = self.pending_watch_teardown.drain(..).collect();
            drop(retired);
        }
        // 每帧先看：滚动是不是被用户接管了。是就停掉动画，
        // 否则动画会每帧把用户拖回原目标（「滚不动」）。
        self.detect_user_scroll();
        // 打开后主动抢一次焦点。
        //
        // 为什么必须在这里做：`open_window` 的 root 构建回调里调
        // `focus.focus(window)` 太早了 —— 那时窗口还没显示，焦点请求会被丢弃。
        // 结果是「窗口打开了但没人接收按键」，用户表现为「打字没反应」。
        //
        // 只做一次（`pending_focus`），否则每次渲染都抢焦点会打断用户切窗口。
        if self.pending_focus {
            self.pending_focus = false;
            let editor = cx.weak_entity();
            window.on_window_should_close(cx, move |window, cx| {
                editor
                    .update(cx, |e, cx| {
                        if e.dirty || e.saving || e.file_prompt {
                            e.request_file_action(
                                FileAction::Close(window.window_handle()),
                                window,
                                cx,
                            );
                            false
                        } else {
                            true
                        }
                    })
                    .unwrap_or(true)
            });
            if !self.focus.is_focused(window) {
                window.activate_window();
                self.focus.focus(window);
            }
        }
        // 重命名输入框的焦点请求同样不能在元素构建期做，推迟到帧上。
        if self.pending_rename_focus {
            self.pending_rename_focus = false;
            if let Some(field) = self.rename_field.as_ref() {
                field.read(cx).focus.focus(window);
            }
        }
        if self.pending_font_focus {
            self.pending_font_focus = false;
            if let Some(picker) = self.font_picker.as_ref() {
                picker.query.read(cx).focus.focus(window);
            }
        }

        // 失焦 = 组字一定已经结束（系统会自己收掉组字状态，但 gpui 的
        // Windows 后端不一定转达过来）。不在这里清掉 `marked`，
        // 窗口就可能在重新获得焦点后一直被认为「正在组字」——
        // 那时**所有按键都会被转交给输入法**，Ctrl+Z / Ctrl+A / Delete
        // 全部失灵。宁可多清一次。
        let now_focused = self.focus.is_focused(window);
        if self.focused && !now_focused {
            self.doc.end_undo_group();
            self.marked = None;
            self.marked_text = None;
            self.marked_cursor = None;
        }
        if self.focused != now_focused {
            self.reset_caret_blink();
            // 失焦期间光标不推进也不绘制。重新拿到焦点时直接落位 ——
            // 从旧坐标滑过来会先停在别的行上闪一下。
            if now_focused {
                self.caret_snap_pending = true;
            }
        }
        self.focused = now_focused;
        self.ensure_blink_timer(cx);

        // 主题过渡动画：朝**固定的目标主题**按帧插值（见字段注释的两条铁律）。
        if let Some((from, target, left)) = self.theme_anim.clone() {
            let raw = 1.0 - left as f32 / THEME_ANIM_FRAMES as f32; // 0→1
            let t = (raw * raw * (3.0 - 2.0 * raw)).clamp(0.0, 1.0); // smoothstep
            self.theme = from.blend(&target, t);
            self.theme_epoch += 1;
            let left = left.saturating_sub(1);
            if left == 0 {
                self.theme = target;
                self.theme_anim = None;
            } else {
                self.theme_anim = Some((from, target, left));
            }
        }

        // 侧栏展开/收起动画：同一套帧驱动，render 每帧把剩余帧数往下减。
        if let Some((expanding, left)) = self.sidebar_anim.clone() {
            let left = left.saturating_sub(1);
            if left == 0 {
                // 收起的最后一帧：动画清掉，宽度在这一帧释放（一次重排）。
                self.sidebar_anim = None;
            } else {
                self.sidebar_anim = Some((expanding, left));
            }
        }

        // **选区不再切源码态**（2026-11-22 改，推翻旧的「选中 → 源码态」）：
        // 旧的规则是「选区非空 → 全文档显示源码」，拖选扫过哪里哪里就
        // 变源码、重新折行 —— 内容跳来跳去，用户明确要求 Typora 那种
        // 「舒服的选中」。源码态现在只属于源码视图；编辑视图选中期间
        // 保持渲染态，标记露出只跟**锚点行**走（见 `Doc::reveal_at`）。
        // 复制语义不受影响：复制走的本来就是源码区间。
        let want_source_markers = self.view_mode == ViewMode::Source;
        if self.doc.show_all_markers != want_source_markers {
            self.doc.set_show_all_markers(want_source_markers);
        }
        // 浮层 / Tab 栏进场动画的序号推进（见字段注释）。
        if self.show_settings && !self.settings_was_open {
            self.settings_enter_seq += 1;
        }
        self.settings_was_open = self.show_settings;
        if self.font_picker.is_some() && !self.font_picker_was_open {
            self.font_picker_enter_seq += 1;
        }
        self.font_picker_was_open = self.font_picker.is_some();
        let tab_bar_visible = self.tabs.len() > 1;
        if tab_bar_visible && !self.tabbar_was_visible {
            self.tabbar_enter_seq += 1;
        }
        self.tabbar_was_visible = tab_bar_visible;
        if self.active_tab != self.last_active_tab {
            self.last_active_tab = self.active_tab;
            self.tab_active_seq += 1;
        }

        // 内容区宽度 = 窗口宽 - 侧栏宽 - 拖拽条宽。
        //
        // 之前一律用 `window.viewport_size().width`，侧栏展开后就比
        // 实际可用宽度大 216px：长段落右侧被截断，表格压到段落上。
        //
        // 现在侧栏宽是**用户拖出来的**（`self.sidebar_w`），不能再写死
        // `SIDEBAR_W` —— 否则侧栏变宽了、正文还按旧宽度折行，表格与段落
        // 就会互相压（这个 bug 在写死常量的版本里存在过，只是没人拖动，
        // 所以没暴露）。拖拽条那 6px 也要扣：它是 flex 行里的一个子项，
        // 不扣的话正文区域会比实际宽 6px，右边少折一行字。
        let sidebar_w = if self.sidebar_mounted() {
            self.sidebar_w + SIDEBAR_DRAG_W
        } else {
            0.0
        };
        self.window_width = f32::from(window.viewport_size().width);
        let split_scale = if self.view_mode == ViewMode::Split { 0.5 } else { 1.0 };
        let area_w = ((f32::from(window.viewport_size().width) - sidebar_w) * split_scale).max(240.0);
        self.content_area_width = area_w;

        // 侧栏章节同步：**每次渲染前**按视口上部 1/3 重算当前章节。
        //
        // 放在这里而不是滚动事件里，是因为滚动来源有四条（滚轮、滚动条、
        // 方向键、中键拖拽），逐个挂钩子必然漏掉一条。渲染是它们最终的
        // 汇合点。这里只写字段、**不 notify**（在 render 里 notify 会
        // 死循环），而滚动本身已经触发重绘了。
        self.update_active_outline();

        // 内容区宽度变了要同步给排版，否则折行位置会错
        let want = usable_width(px(area_w), &self.theme);
        if (want - self.content_width).abs() > 0.5 {
            self.content_width = want;
            let mut p = self.doc.params();
            p.content_width = want;
            self.doc.set_params(p);
        }

        // **真正的视口高度**：滚动容器里子元素的 bounds.size.height 是
        // 「整篇文档那么高」，拿它当视口会让 visible_range 一次返回所有行
        // （大文档直接卡死），也会让 scroll_caret_into_view 永远不滚动。
        //
        // 内容区上面有多少东西要扣多少：标题栏、标签条、横幅、查找面板、
        // 格式工具栏。它们和滚动条 / 分栏点击用的是**同一份**高度
        // （`content_top_y`）—— 各算各的就会出现「视口比实际高一段」，
        // 表现为滚到底时最后几行被别的栏挡住、光标跟随也一起偏。
        self.viewport_height =
            (f32::from(window.viewport_size().height) - self.content_top_y()).max(1.0);

        self.sync_media_heights_anchored();
        let range = self.doc.visible_range(
            (-f32::from(self.scroll.offset().y) - PAD_TOP).max(0.0),
            self.viewport_height,
            4,
        );
        let mut owners: Vec<_> = self.doc.layout().lines[range]
            .iter()
            .map(|line| line.block_index)
            .collect();
        owners.sort_unstable();
        owners.dedup();
        // 只在可见块真的拿到了新的媒体尺寸时才再同步一次 —— 之前无条件
        // 连调两遍，第二遍把同一份高度表整个重算并重写。
        if self.request_visible_media(&owners, cx) {
            self.sync_media_heights_anchored();
        }

        let editor = cx.entity();
        let theme = self.theme.clone();
        let view_mode = self.view_mode;

        // `ANTHEIA_SCROLL=<px>`：启动时滚到指定偏移。
        //
        // gpui 0.2.2 的滚动容器不会把偏移夹到 >= 0，向上滚过头会得到
        // 负偏移。此时内容盒被抬到屏幕上方，而 `visible_range` 收到一个
        // 负的 top，仍然从第 0 行开始算，于是每一行都画在屏幕外 ——
        // 整个窗口一片空白（用户描述为「滚到一定位置东西就不见了」）。
        //
        // 上界要按**滚动容器的内容高度**算：内容高 = 全文高 + 上下留白，
        // 少了 PAD_BOTTOM 会在文档末尾差一屏时提前夹住滚动。
        // `ANTHEIA_SCROLL=<px>`：启动时滚到指定偏移。
        // 滚动相关的 bug（「滚到某处东西不见了」）只能靠**逐个偏移量截图比对**
        // 才能稳定复现，靠手动滚是碰运气。
        if let Ok(v) = std::env::var("ANTHEIA_CARET")
            && let Ok(off) = v.parse::<usize>()
            && !self.caret_applied
        {
            self.caret_applied = true;
            let off = off.min(self.doc.len());
            self.doc.set_selection_raw(Selection::caret(off));
        }

        if let Ok(v) = std::env::var("ANTHEIA_SCROLL")
            && let Ok(target) = v.parse::<f32>()
            && !self.scroll_applied
        {
            self.scroll_applied = true;
            self.scroll
                .set_offset(point(self.scroll.offset().x, px(target)));
        }

        let body = gpui::div()
            .size_full()
            .bg(crate::theme_bridge::hsla(theme.bg))
            .flex()
            .flex_col()
            // 侧栏拖拽与滚动条滑块的**兜底收尾**。
            //
            // 拖拽条只有 6px 宽、滑块更窄，指针一拖就离开它们了 —— 拖进
            // 正文区之后鼠标松开的事件如果只挂在拖拽条/滑块上，它们收不到
            // （gpui 的 up 只派发给光标所在元素），对应状态就一直留着：
            // `sidebar_resize` 残留会让宽度不写盘；`scrollbar_drag` 残留
            // 更糟，用户报过「滚动条没按住也能拖」。挂在 body 上（事件冒泡
            // 到最外层）保证无论在哪松手都能收尾。
            //
            // 这只是**兜底**：真正的收尾仍由拖拽条/滑块自己的 on_mouse_up
            // 负责，两处都用 `take()`，天然幂等。
            .on_mouse_up(MouseButton::Left, cx.listener(|e, _, _, cx| {
                e.end_sidebar_resize();
                e.source_selecting = false;
                if e.scrollbar_drag.take().is_some() {
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Middle, cx.listener(|e, _, _, cx| {
                if e.pan_drag.take().is_some() {
                    cx.notify();
                }
            }))
            // 滚动条拖动的**跟随**挂在 body 上，而不是滑块上。
            //
            // `on_mouse_move` 只派发给光标悬停着的元素（`hitbox.is_hovered`，
            // 按**上一帧**的几何判定）。长文档里滑块只有 28px（`MIN_THUMB_H`
            // 下限），快速拖动时鼠标一帧就能滑出它上一次渲染的位置 ——
            // 滑块收不到 move 就不动，光标还在它外面，之后永远收不到，
            // 表现就是用户报的「范围一大，拖到一半停住然后卡住」。
            // body 覆盖整个窗口，拖动中光标逃不出去；没在拖拽时第一个
            // 判断就返回，零开销。几何在事件当下现算（滑块位置每帧都在变，
            // 事件回调里不能信任何捕获的旧值）。
            .on_mouse_move(cx.listener(|e, ev: &gpui::MouseMoveEvent, window, cx| {
                // 侧栏拖拽同样必须挂在 body 上：拖拽条只有 6px 宽，
                // 指针一旦甩出去（幅度大、速度快），条本身再也收不到
                // move —— 表现就是「只有鼠标贴着边缘时才拖得动」。
                if e.in_sidebar_resize() {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        e.update_sidebar_resize(ev.position, cx);
                    } else {
                        e.end_sidebar_resize();
                        cx.notify();
                    }
                    return;
                }
                // 分栏左栏拖选：同一理由挂在 body 上，指针甩到右栏也继续选。
                if e.source_selecting {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        e.source_drag_update(ev.position, window, cx);
                    } else {
                        e.source_selecting = false;
                    }
                    return;
                }
                let Some(grab) = e.scrollbar_drag else {
                    return;
                };
                // 残留状态不拖（没按住左键），见上面 up 兜底的注释。
                if ev.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                let viewport_h = e.viewport_height;
                let content_h = e.doc.total_height();
                let Some(m) = crate::scrollbar::scrollbar_metrics(
                    viewport_h,
                    content_h,
                    -f32::from(e.scroll.offset().y),
                    viewport_h,
                ) else {
                    return;
                };
                let in_track = f32::from(ev.position.y) - e.scrollbar_origin_y();
                let want = crate::scrollbar::scroll_for_thumb_top(
                    viewport_h,
                    content_h,
                    (in_track - grab).max(0.0),
                    m.track_h,
                );
                e.scroll.set_offset(point(e.scroll.offset().x, px(-want)));
                cx.notify();
            }))
            .on_key_down(cx.listener(|e, ev, window, cx| {
                e.handle_key(ev, window, cx);
            }))
            // Ctrl + 滚轮缩放。
            //
            // 放在最外层的 body 上而不是编辑区上：滚轮事件从子往父冒泡，
            // 编辑区自己会先处理纵向滚动，所以必须**先**在 body 截住
            // Ctrl 态这一种情况，其余情况原样放行给下层。
            //
            // cx.stop_propagation() 只在真的缩放时调用 —— 不按 Ctrl 的
            // 普通滚轮必须继续冒泡，否则整个页面滚不动。
            .on_scroll_wheel(cx.listener(|e, ev: &gpui::ScrollWheelEvent, _window, cx| {
                // ── 宽表横向滚动 ──
                // Shift+滚轮（Windows 的水平滚轮语义）或触控板横扫
                //（delta.x）：悬停的表格若溢出，横向滚动归它，页面不动。
                // 纯纵向滚轮原样放行 —— 表格不抢页面滚动。
                let (dx_raw, dy) = match ev.delta {
                    gpui::ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
                    gpui::ScrollDelta::Lines(l) => (l.x * 24.0, l.y * 24.0),
                };
                let mut dx = dx_raw;
                if ev.modifiers.shift {
                    dx += dy;
                }
                if dx != 0.0
                    && let Some((id, new_scroll)) = e.table_scroll_target(ev.position, dx)
                {
                    e.table_scroll_x.insert(id, new_scroll);
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                if !(ev.modifiers.control || ev.modifiers.platform) {
                    return; // 普通滚动：放行
                }
                // Pixels 是像素增量；Lines 是「行」增量，按一行约 24px 折算
                let dy = match ev.delta {
                    gpui::ScrollDelta::Pixels(p) => f32::from(p.y),
                    gpui::ScrollDelta::Lines(p) => p.y * 24.0,
                };
                if dy == 0.0 {
                    return;
                }
                // 向上滚 = 放大。阶梯取 1px，一次滚轮格通常 40~120px，
                // 会连跳好几级 —— 所以对增量做压缩，避免一下从 11 冲到 26。
                let step = (dy.abs() / 60.0).clamp(0.5, 2.0);
                e.zoom(if dy > 0.0 { step } else { -step }, cx);
                cx.stop_propagation();
            }))
            .child(self.render_titlebar(cx))
            .when(self.tabs.len() > 1, |d| d.child(self.render_tab_bar(cx)))
            .when(self.external_warning, |d| {
                let editor = editor.clone();
                let path = self.path.clone();
                let editor2 = editor.clone();
                d.child(
                    gpui::div()
                        .id("antheia-external-warning")
                        .h(px(28.0))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .gap_3()
                        .bg(crate::theme_bridge::hsla(theme.callout_warning.bg))
                        .text_color(crate::theme_bridge::hsla(theme.callout_warning.fg))
                        .text_size(px(12.0))
                        // 必须给两个**明确的出路**。早先只有「重新加载」一个
                        // 点击目标，用户想保住自己的版本时无路可走 ——
                        // 而 `save()` 又会中止（见 A2 的写前比对），于是
                        // 文档变成「存不下去也回不去」。
                        .child("文件已被外部修改。")
                        // F-06：有 base 快照时提供三路合并 —— 本地与外部
                        // 改了不同段落时，两条老路（整份重载 / 整份覆盖）
                        // 都会丢一边的工作。
                        .when(self.external_base.is_some(), {
                            let ed = editor.clone();
                            move |d| {
                                d.child(
                                    gpui::div()
                                        .id("ext-merge")
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .hover(|d| {
                                            d.bg(crate::theme_bridge::hsla_alpha(
                                                theme.hover,
                                            ))
                                        })
                                        .child("尝试合并")
                                        .on_click(move |_, _, cx| {
                                            ed.update(cx, |e, cx| {
                                                e.try_merge_external(cx)
                                            });
                                        }),
                                )
                            }
                        })
                        .child(
                            gpui::div()
                                .id("ext-reload")
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded_sm()
                                .cursor_pointer()
                                .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                                .child("重新加载")
                                .on_click(move |_, window, cx| {
                                    if let Some(path) = path.clone() {
                                        editor.update(cx, |e, cx| {
                                            e.external_warning = false;
                                            e.request_file_action(
                                                FileAction::Open(path),
                                                window,
                                                cx,
                                            );
                                        });
                                    }
                                }),
                        )
                        .child(
                            gpui::div()
                                .id("ext-overwrite")
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded_sm()
                                .cursor_pointer()
                                .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                                .child("用当前内容覆盖")
                                .on_click(move |_, window, cx| {
                                    editor2.update(cx, |e, cx| {
                                        e.external_warning = false;
                                        // 把基准对齐到盘上的当前 mtime，
                                        // 让 `save()` 的写前比对通过。
                                        e.external_stamp = e
                                            .path
                                            .as_ref()
                                            .and_then(|p| {
                                                std::fs::metadata(p)
                                                    .and_then(|m| m.modified())
                                                    .ok()
                                            });
                                        e.save(cx);
                                        let _ = window;
                                    });
                                }),
                        ),
                )
            })
            // 恢复横幅（A3/F-03）：自己槽位有草稿，**或**其它窗口的槽位
            // 里还困着草稿（多窗口崩溃后重启只会回来一个窗口）时出现。
            // 点击全部恢复 —— 自己的进当前标签，别家的逐份开成新标签。
            .when(self.recovery_available || self.orphan_drafts > 0, |d| {
                let editor = editor.clone();
                let close_editor = editor.clone();
                // 横幅文字按草稿份数说清楚：只说「有恢复内容」会让
                // 多窗口用户以为只有当前窗口那一份。
                let draft_count = self.orphan_drafts + usize::from(self.recovery_available);
                let banner_text = if self.orphan_drafts > 0 {
                    format!("检测到上次异常退出的 {draft_count} 份草稿，点击全部恢复")
                } else {
                    "检测到上次异常退出的恢复内容，点击恢复".to_string()
                };
                d.child(
                    gpui::div()
                        .id("antheia-recovery")
                        .h(px(28.0))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .bg(crate::theme_bridge::hsla(theme.callout_note.bg))
                        .text_color(crate::theme_bridge::hsla(theme.callout_note.fg))
                        .text_size(px(12.0))
                        // 文字**可伸缩**、叉号不收缩：
                        // 这一条是在主 body 的 flex 列里，宽度跟着窗口走。
                        // 文字若不给 `flex_1`，它会按内容宽占位，叉号就紧贴
                        // 在文字后面而不是贴在最右边；给了 `flex_1` 之后
                        // `min_w_0` 必不可少 —— flex 子项默认 `min-width: auto`，
                        // 窄窗口下会被长中文顶开、把叉号挤出屏幕。
                        .child(gpui::div().flex_1().min_w_0().child(banner_text))
                        // 关闭叉号。**不是**「忽略这条提示」的装饰 —— 它真的
                        // 把恢复入口收掉（`recovery_available = false`）。
                        //
                        // 为什么需要它：快照文件（`recovery.json`）在正常保存
                        // 并退出时才会清，而用户崩溃后常常直接重新打开原文、
                        // 或者根本不需要那份草稿 —— 那时这条蓝条会**一直挂到
                        // 关窗口为止**，每次启动都来一次。没有叉号的横幅等于
                        // 一个关不掉的系统通知。
                        //
                        // 尺寸 / 配色 / hover 全部照抄 toast 的关闭按钮
                        // （`antheia-toast-close`）：两个都是「关掉一条浮出来的
                        // 提示」，长得不一样会显得是两个不相干的东西。
                        .child({
                            let entity = close_editor;
                            gpui::div()
                                .id("antheia-recovery-close")
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(18.0))
                                .h(px(18.0))
                                .rounded_sm()
                                .cursor(gpui::CursorStyle::PointingHand)
                                .text_color(crate::theme_bridge::hsla(
                                    theme.callout_note.fg,
                                ))
                                // 底色用 `element.bg` 的 hover token：横幅本身
                                // 是带色底（callout_note.bg），叠一层半透明
                                // 黑/白比换成第二个不透明度版本更稳。
                                .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                                .child(
                                    // 与 toast 的关闭同档（18 容器 → 12px）：
                                    // 两个「关掉浮出的提示」长得必须一样，
                                    // 11px 是 x 家族的第四种规格。
                                    gpui::svg()
                                        .path("icons/x.svg")
                                        .size(px(12.0))
                                        .text_color(crate::theme_bridge::hsla(
                                            theme.callout_note.fg,
                                        )),
                                )
                                .on_click(move |_, _, cx| {
                                    // 先停冒泡：整条横幅本身挂了「点击恢复」，
                                    // 不停的话点叉号 = 恢复 —— 正好点反。
                                    cx.stop_propagation();
                                    entity.update(cx, |e, cx| {
                                        e.recovery_available = false;
                                        // 叉号把整条横幅收掉，别家草稿的
                                        // 恢复入口也一并关（F-03）。
                                        e.orphan_drafts = 0;
                                        cx.notify();
                                    });
                                })
                        })
                        // 整条横幅本身仍然是「点一下恢复内容」。叉号在
                        // 它自己的 on_click 里 stop_propagation，所以两者
                        // 不会同时触发。
                        .on_click(move |_, _window, cx| {
                            editor.update(cx, |e, cx| e.restore_recovery(cx))
                        }),
                )
            })
            .when(self.search.open, |d| d.child(self.render_search(cx)))
            // 第二栏（编辑工具栏）：撤销 / 重做 / 查找 + 格式按钮（编辑
            // 视图）+ 导出 / 主题 / 视图 / 设置 / 字数。**常驻** —— 两栏
            // 分区后它不再随视图模式出现消失（content_top_y 同步恒计入）。
            .when(!self.show_settings, |d| d.child(self.render_format_bar(cx)))
            .when_some(self.table_grid_overlay(cx), |d, grid| d.child(grid))

            .child(
                // 这一层是加侧栏时引入的。**它必须有确定的高度**，
                // 否则里面的 `overflow_y_scroll` 拿不到视口高度，
                // gpui 会认为「没有可滚动区域」—— 表现为滚轮完全没反应。
                //
                // `min_h_0` 是关键：flex 子项默认 `min-height: auto`，
                // 会被内容顶开，于是滚动容器自己长到文档那么高，
                // 滚动范围算出来是 0。
                gpui::div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .relative()
                    .overflow_hidden()
                    .when(self.sidebar_mounted(), |d| {
                        d.child(self.render_sidebar(window, cx))
                    })
                    .child(
                        gpui::div()
                            .id("antheia-content")
                            .min_h_0()
                            .flex_1()
                            .relative()
                            .when(view_mode == ViewMode::Split, |d| d.flex().flex_row())
                            .when(view_mode != ViewMode::Split, |d| {
                                d.overflow_y_scroll()
                                    .overflow_x_scroll()
                                    .scrollbar_width(px(8.0))
                                    .track_scroll(&self.scroll)
                            })
                            .when(view_mode == ViewMode::Split, |d| d.overflow_hidden())
                            .focusable()
                            .track_focus(&self.focus)
                            .on_drop::<ExternalPaths>({
                                let editor = editor.clone();
                                move |paths, _window, cx| {
                                    editor.update(cx, |e, cx| e.insert_dropped_files(paths, cx));
                                }
                            })
                            .on_mouse_down(MouseButton::Left, {
                                let editor = editor.clone();
                                move |ev: &MouseDownEvent, window, cx| {
                                    // 点在右侧滚动条上时**什么都不做**，
                                    // 事件原样放行给滚动条自己。
                                    //
                                    // gpui 的滚动条是 `overflow_y_scroll`
                                    // 容器的内部子元素，拖动由 gpui 处理；
                                    // 但事件先冒泡到内容区这个处理器，一旦
                                    // 这里调 `handle_click` 把光标挪走、
                                    // 又把事件吃掉，滚动条就再也拿不到拖拽
                                    // —— 这就是「没法按住滚动条拖动」。
                                    if editor.read(cx).is_on_scrollbar(ev.position) {
                                        return;
                                    }
                                    // 裁剪模式优先于一切点击：框/把手/取消
                                    // 都在这里分派（F-07）。
                                    if editor.read(cx).image_crop.is_some() {
                                        let consumed = editor.update(cx, |e, cx| {
                                            e.image_crop_mouse_down(ev.position, cx)
                                        });
                                        if consumed {
                                            return;
                                        }
                                    }
                                    // 图片拖拽手柄优先于普通点击：
                                    // 命中手柄时不能同时把光标挪走
                                    if let Some(bi) = editor.read(cx).image_handle_hit(ev.position)
                                    {
                                        editor.update(cx, |e, cx| {
                                            e.begin_image_resize(bi, ev.position, cx);
                                        });
                                        return;
                                    }
                                    // 勾选框**不**在这里单独处理：它曾经是
                                    // 一份独立实现（`toggle_task`，按块整段
                                    // 重写），而那份没有保存/恢复选区，点一下
                                    // 光标就跳到行尾。现在统一由 `handle_click`
                                    // 里的 `toggle_task_at` 负责，那里改完会把
                                    // 光标放回原处。
                                    editor.update(cx, |e, cx| {
                                        window.activate_window();
                                        e.focus.focus(window);
                                        // 点回正文 = 放弃重命名（BACKLOG A4）。
                                        //
                                        // 早先重命名是个**隐藏模态**：`keys.rs`
                                        // 全局拦 Enter，只要 `rename_target` 还在，
                                        // 按 Enter 就是「确认改名」——哪怕用户
                                        // 已经点回正文、正在写文档。点正文这一下
                                        // 是最自然的「我不改了」的信号。
                                        if e.rename_target.is_some() {
                                            e.cancel_rename(cx);
                                        }
                                        // 点回正文 = 放弃链接编辑（BACKLOG B4）。
                                        // 早先只有 Esc 和提交会关浮层，点正文
                                        // 之后浮层还挂着、继续吞后面的按键。
                                        if e.link_popup.is_some() {
                                            e.close_link_popup(cx);
                                        }
                                        if e.begin_table_resize(ev.position) {
                                            cx.notify();
                                            return;
                                        }
                                        // Ctrl+点击 = 打开链接（BACKLOG S1）。
                                        //
                                        // 放在 `handle_click` **之前**并提前 return：
                                        // 打开链接不该顺带把光标挪过去、也不该进入
                                        // 拖选状态 —— 用户要的是「打开」，不是「定位」。
                                        //
                                        // 这里判 modifiers 而不是给 `handle_click`
                                        // 加参数：那个签名被五处测试直接调用，加一个
                                        // 只有 UI 层关心的布尔值会逼着测试跟着改。
                                        let ctrl_click = ev.modifiers.control
                                            || ev.modifiers.platform;
                                        if ctrl_click
                                            && ev.click_count == 1
                                            && e.open_link_at_point(ev.position, cx)
                                        {
                                            cx.stop_propagation();
                                            return;
                                        }
                                        e.handle_click(
                                            ev.position,
                                            ev.modifiers.shift,
                                            ev.click_count,
                                            cx,
                                        );
                                    });
                                }
                            })
                            // ── 中键拖动滚动 ────────────────────
                            //
                            // 中键按下时记下「鼠标 y + 当前滚动偏移」，之后
                            // 鼠标移动多少，内容就反向移动多少 —— 像抓住纸张
                            // 拖，而不是像拖动滚动条。
                            //
                            // 不用 gpui 的 `on_drag`：项目里所有拖动手势都是
                            // 「down 记起点 → move 更新 → up 收尾」这一套，沿用
                            // 同一套光标状态只有一条路径。
                            .on_mouse_down(MouseButton::Middle, {
                                let editor = editor.clone();
                                move |ev: &MouseDownEvent, _window, cx| {
                                    editor.update(cx, |e, cx| {
                                        // 平滑滚动已删除（2026-10-30），
                                        // 这里不再需要取消动画。
                                        e.pan_drag = Some((
                                            f32::from(ev.position.y),
                                            f32::from(e.scroll.offset().y),
                                        ));
                                        cx.notify();
                                    });
                                }
                            })
                            .on_mouse_up(MouseButton::Middle, {
                                let editor = editor.clone();
                                move |_: &MouseUpEvent, _window, cx| {
                                    editor.update(cx, |e, cx| {
                                        if e.pan_drag.take().is_some() {
                                            cx.notify();
                                        }
                                    });
                                }
                            })
                            .on_mouse_move({
                                let editor = editor.clone();
                                move |ev: &MouseMoveEvent, _window, cx| {
                                    editor.update(cx, |e, cx| {
                                        // 光标形状改由绘制期的命中条声明
                                        // （`resize_strips`，见 DocView）——
                                        // 这里**不许**再调 set_window_cursor_style：
                                        // 它只允许在绘制期调用，事件期一调就是
                                        // debug-assert panic（release 也带断言）。
                                        let y = f32::from(ev.position.y);
                                        if let Some((from_y, from_off)) = e.pan_drag {
                                            // 中键没按住就不平移：`pan_drag`
                                            // 可能因「别处松手没收到 up」残留
                                            // （body 的兜底 up 会清掉它），不判
                                            // 按键它会变成无按键跟滚。
                                            if ev.pressed_button == Some(MouseButton::Middle) {
                                                // 手势方向：**鼠标往上 → 页面向下走
                                                // （看后面的内容）**，与拖动网页一样。
                                                //
                                                // offset 越负 = 滚得越下。鼠标往上
                                                // 移动时 `y - from_y` 为负，要得到更负
                                                // 的 offset，所以这里是**加**。
                                                // 上一版写反了（鼠标往下才往下滚）。
                                                let target = from_off + (y - from_y);
                                                e.scroll.set_offset(point(
                                                    e.scroll.offset().x,
                                                    px(target),
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                        }
                                        if e.table_resize.is_some() {
                                            e.update_table_resize(ev.position, cx);
                                        } else if e.image_crop.as_ref().is_some_and(|c| c.drag.is_some()) {
                                            e.update_image_crop(ev.position, cx);
                                        } else if e.image_resize.is_some() {
                                            e.update_image_resize(ev.position, cx);
                                        } else if e.dragging {
                                            e.handle_drag(ev.position, cx);
                                        }
                                    });
                                }
                            })
                            .on_mouse_up(MouseButton::Left, {
                                let editor = editor.clone();
                                move |_: &MouseUpEvent, _window, cx| {
                                    editor.update(cx, |e, cx| {
                                        // 图片尺寸/裁剪拖拽收尾。放在表格之后：
                                        // 两者不会同时进行，谁先结束都一样
                                        e.image_resize = None;
                                        if let Some(c) = e.image_crop.as_mut() {
                                            c.drag = None;
                                        }
                                        e.end_table_resize();
                                        e.handle_release();
                                        cx.notify();
                                    });
                                }
                            })
                            // 复制/剪切/粘贴走 action，不在 handle_key 里手写快捷键
                            .on_action(cx.listener(Self::do_copy))
                            .on_action(cx.listener(Self::do_cut))
                            .on_action(cx.listener(Self::do_paste))
                            .when(view_mode == ViewMode::Split, |d| {
                                // 源码窗按**物理行**虚拟化：只有可见行进元素树，
                                // 大文档不再退化为一句摘要。行缓存按文档 generation
                                // 失效，切走视图即释放；超大文档（>16MiB）不缓存 ——
                                // 分栏本来就是看个大概，内存红线优先。
                                let source_pane: gpui::AnyElement = if self.doc.len() > 16 * 1024 * 1024 {
                                    gpui::div()
                                        .id("antheia-split-source")
                                        .w(gpui::relative(0.5))
                                        .h_full()
                                        .p(px(18.0))
                                        .bg(crate::theme_bridge::hsla(theme.surface))
                                        .text_color(crate::theme_bridge::hsla(theme.text_muted))
                                        .text_size(px(13.0))
                                        .font_family(self.fonts.mono.family.clone())
                                        .child("大文档已启用低内存分栏模式，源码窗只显示当前文档摘要。")
                                        .into_any_element()
                                } else {
                                    // 双栏滚动同步（S4）：契约与守卫见
                                    // `sync_split_scroll`。必须在源码窗
                                    // 元素构建之前调 —— 延迟滚动在本帧
                                    // layout 生效。
                                    self.sync_split_scroll();
                                    // 行表与**排版行**同源（含文末空行），
                                    // 光标行高亮、滚动同步、点击全都按它下标记。
                                    let (lines, starts) = self.source_lines_cached();
                                    let mono = self.fonts.mono.family.clone();
                                    let font = self.fonts.mono.clone();
                                    let color = crate::theme_bridge::hsla(theme.text);
                                    let faint = crate::theme_bridge::hsla(theme.text_faint);
                                    let caret_base = crate::theme_bridge::hsla(theme.caret);
                                    let caret_alpha = self.caret_anim.alpha;
                                    let caret_color = gpui::Hsla {
                                        a: caret_base.a * caret_alpha,
                                        ..caret_base
                                    };
                                    let selection = crate::theme_bridge::hsla_alpha(theme.selection);
                                    let hover = crate::theme_bridge::hsla_alpha(theme.hover);
                                    let surface = crate::theme_bridge::hsla(theme.surface);
                                    // 光标所在的物理行：左栏给它一层淡底色。
                                    let caret_line = self
                                        .doc
                                        .line_index_of(self.doc.selection().head)
                                        .unwrap_or(usize::MAX);
                                    let caret = self.doc.selection().head;
                                    let sel = self.doc.selection().range();
                                    let editor = cx.entity();
                                    gpui::uniform_list(
                                        "antheia-split-source",
                                        lines.len().max(1),
                                        move |range, window, _cx| {
                                            range
                                                .map(|i| {
                                                    let text = lines
                                                        .get(i)
                                                        .cloned()
                                                        .unwrap_or_default();
                                                    let start = *starts.get(i).unwrap_or(&0);
                                                    let end = start + text.len();
                                                    let caret_here = i == caret_line;
                                                    let intersects = sel.start < sel.end
                                                        && sel.start < end
                                                        && sel.end > start;
                                                    // 只在需要横坐标的行上 shaping：
                                                    // 等宽字体下每行 shaping 都会命中
                                                    // 文本系统的缓存，但仍不该对整屏
                                                    // 无关行白跑一遍。
                                                    let shaped = (caret_here || intersects).then(|| {
                                                        crate::editor::source_pane::shape_source_line(
                                                            window,
                                                            &font,
                                                            text.clone(),
                                                            color,
                                                        )
                                                    });
                                                    let mut fills = Vec::new();
                                                    if intersects
                                                        && let Some(shaped) = &shaped
                                                    {
                                                        let from = sel.start.max(start) - start;
                                                        let to = sel.end.min(end) - start;
                                                        if to > from {
                                                            let x0 = shaped.x_for_index(from);
                                                            let x1 = shaped.x_for_index(to);
                                                            if x1 > x0 {
                                                                fills.push(
                                                                    gpui::div()
                                                                        .absolute()
                                                                        .left(x0)
                                                                        .top(px(0.0))
                                                                        .w(x1 - x0)
                                                                        .h(px(SOURCE_ROW_H))
                                                                        .bg(selection)
                                                                        .into_any_element(),
                                                                );
                                                            }
                                                        }
                                                    }
                                                    let caret_x = if caret_here {
                                                        let idx = caret.clamp(start, end) - start;
                                                        shaped
                                                            .as_ref()
                                                            .map(|s| s.x_for_index(idx))
                                                            .unwrap_or(px(0.0))
                                                    } else {
                                                        px(0.0)
                                                    };
                                                    let mut row = gpui::div()
                                                        .relative()
                                                        .h(px(SOURCE_ROW_H))
                                                        .flex()
                                                        .items_center()
                                                        .px(px(crate::editor::source_pane::SOURCE_PAD_X))
                                                        .text_size(px(
                                                            crate::editor::source_pane::SOURCE_FONT_SIZE,
                                                        ))
                                                        .font_family(mono.clone())
                                                        .text_color(color)
                                                        .when(i == caret_line, |d| d.bg(hover))
                                                        .child(
                                                            gpui::div()
                                                                .w(px(crate::editor::source_pane::SOURCE_GUTTER_W))
                                                                .flex()
                                                                .justify_end()
                                                                .pr(px(10.0))
                                                                .text_size(px(11.0))
                                                                .text_color(faint)
                                                                .child(format!("{}", i + 1)),
                                                        )
                                                        .child(
                                                            gpui::div()
                                                                .flex_1()
                                                                .relative()
                                                                .overflow_hidden()
                                                                .whitespace_nowrap()
                                                                .children(fills)
                                                                .when(
                                                                    caret_here && caret_alpha > 0.01,
                                                                    |d| {
                                                                        d.child(
                                                                            gpui::div()
                                                                                .absolute()
                                                                                .left(caret_x)
                                                                                .top(px(3.0))
                                                                                .w(px(2.0))
                                                                                .h(px(SOURCE_ROW_H - 6.0))
                                                                                .bg(caret_color),
                                                                        )
                                                                    },
                                                                )
                                                                .child(text),
                                                        );
                                                    if i != caret_line {
                                                        row = row.bg(surface);
                                                    }
                                                    row
                                                })
                                                .collect()
                                        },
                                    )
                                    .track_scroll(self.source_scroll.clone())
                                    // 点击源码行：右栏光标跳到那一行行首并滚
                                    // 过去。这同时是「点击不再穿透」的修法 ——
                                    // 早先左栏没有任何 mouse_down，事件冒泡到
                                    // body 的命中测试，把右栏光标挪到不相干的
                                    // 位置。
                                    //
                                    // ⚠️ 处理器挂在**列表层**而不是每一行：
                                    // uniform_list 的行 hitbox 在本 gpui 版本
                                    // 不参与 mouse_down 命中（列表自身的
                                    // hitbox 参与 —— 实测），行号由「列表顶 +
                                    // 已滚距离 + 点击 y - 列表顶 y」推出。
                                    // 列表顶与视口高度同源（`content_top_y`）。
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        move |ev: &gpui::MouseDownEvent, window, cx| {
                                            if ev.button != gpui::MouseButton::Left {
                                                return;
                                            }
                                            editor.update(cx, |e, cx| {
                                                e.source_click(
                                                    ev.position,
                                                    ev.modifiers.shift,
                                                    ev.click_count,
                                                    window,
                                                    cx,
                                                );
                                            });
                                            // 不让事件冒泡到正文命中测试
                                            cx.stop_propagation();
                                        },
                                    )
                                    .w(gpui::relative(0.5))
                                    .h_full()
                                    .bg(crate::theme_bridge::hsla(theme.surface))
                                    .into_any_element()
                                };
                                d.child(source_pane).child(
                                    gpui::div()
                                        .id("antheia-split-rendered")
                                        .w(gpui::relative(0.5))
                                        .h_full()
                                        .relative()
                                        .overflow_y_scroll()
                                        .overflow_x_scroll()
                                        .scrollbar_width(px(8.0))
                                        .track_scroll(&self.scroll)
                                        .child(DocView::new(editor.clone())),
                                )
                            })
                            .when(view_mode != ViewMode::Split, |d| {
                                // ⚠️ **不要把 DocView 再包一层 div。**
                                //
                                // 外层 `antheia-content` 自己就是滚动容器
                                // （`overflow_y_scroll` + `track_scroll`）。
                                // 中间插一层 `.relative().size_full()` 会遮断
                                // 滚动链：gpui 算出的可滚动区域变成 0，
                                // 表现为「滚轮只滑一点点就停」。这是回归事故。
                                d.child(DocView::new(editor.clone()))
                            })
                            // 空文档时的灰色占位提示。
                            //
                            // 画成**独立的绝对定位层**而不是文档内容：内容会
                            // 被保存进文件、也会被退格删掉；提示只能影响绘制。
                            //
                            // 它是 `DocView` 的**兄弟**节点，不是父节点 —— 包一层
                            // 父节点会遮断滚动（见上）。
                            //
                            // `left` / `top` 与 `DocView` 的视口内边距用同一组
                            // 常量，正好落在第一行文字的排版起点；`top` 还要减去
                            // 当前滚动偏移，否则滚动时提示会浮在原处不动。
                            // 无路径的空文档 → 欢迎页（打开 / 新建 / 最近文件）；
                            // 有路径的空文档（新建标签还没写）→ 原灰色占位，
                            // 别让欢迎页盖住一张「正在写的新纸」。
                            .when(self.welcome_visible(), |d| {
                                d.child(self.render_welcome(cx))
                            })
                            .when(self.doc.is_empty() && self.path.is_some(), |d| {
                                // 左边界必须用 `content_left`，不能用 `PAD_X`：
                                // 正文是**居中**排的（还会计入行号栏宽度），
                                // 宽窗口下两者能差一百多像素 —— 这就是「灰色
                                // 提示没对齐」的原因。
                                // `content_area_width` 是上面刚算好的「内容区
                                // 宽度」（已扣侧栏、已按分栏折半），正是
                                // DocView 排版时用的那个宽度。
                                let left = crate::doc_view::content_left(
                                    px(self.content_area_width),
                                    &self.theme,
                                ) + crate::doc_view::gutter_inset(self.show_line_numbers);
                                d.child(
                                    gpui::div()
                                        .id("antheia-placeholder")
                                        .absolute()
                                        .left(px(left))
                                        .top(px(
                                            crate::doc_view::PAD_TOP
                                                - f32::from(self.scroll.offset().y),
                                        ))
                                        // 不拦鼠标：点提示应当像点空白一样
                                        // 把光标放到文档开头
                                        .cursor(gpui::CursorStyle::IBeam)
                                        .text_size(px(self.doc.params().body_size))
                                        // 比 `text_faint` 再淡一档：它是提示
                                        // 不是内容，不能让人误以为文档里有字
                                        .text_color(gpui::Hsla {
                                            a: 0.55,
                                            ..crate::theme_bridge::hsla(theme.text_faint)
                                        })
                                        .child(PLACEHOLDER),
                                )
                            })
                    )
                    .child(self.render_scrollbar(cx)),
            )
            .when(self.show_perf, |d| d.child(self.render_perf(cx)))
            // 这里原来还挂了一个 `render_mode_badge()` —— 右上角一块常驻的
            // 「源码视图：标记全部显示。Ctrl+E 切换」。已删除：
            //
            // 用户原话「UI 不需要额外的提示，比方说什么 esc 退出之类的，
            // 这是很愚蠢的 UI」。常驻徽标比提示气泡更糟 —— 它不是帮你
            // 找功能，而是**一直占着**一块地方，而且关不掉。
            //
            // 那些信息并没有丢：视图模式的说明改放在**图标按钮的
            // tooltip** 里（悬停才出现、1.2 秒自动消失），切换动作本身
            // 则由 toast 确认。
            .when(self.show_settings, |d| d.child(self.render_settings(cx)))
            // 字体选择器盖在设置面板之上：挂在它后面 = 更高一层。
            // 只能从设置面板打开，关设置时一并收起（见 close_settings）。
            .when(self.font_picker.is_some(), |d| {
                d.child(self.render_font_picker(cx))
            })
            // 命令面板最后挂 —— 绝对定位，谁在最上谁盖住谁。
            .when(self.palette.open, |d| d.child(self.render_palette(cx)))
            // tooltip 浮层挂在**所有东西之上**，包括命令面板。
            //
            // 这是「侧边栏 tooltip 被截断」的修法：行内挂气泡会被
            // `uniform_list` 裁剪（只解决绘制顺序的 `deferred` 不解决裁剪），
            // 所以统一由顶层画。放最后挂载保证它在最上层。
            // 表格浮动工具条（STABILITY R6）：在 tooltip 之下挂，按钮悬停时
            // tooltip 能盖在它上面。
            .children(self.render_table_float(cx))
            .when(self.tip_text.is_some(), |d| d.child(self.render_tip_overlay()))
            // 省略号弹层（被收起按钮的列表菜单）与 tooltip 同层约定：
            // 顶层浮层，谁在后谁更上。
            .children(self.render_overflow_menu(cx))
            // toast 在 tooltip 之下、其余内容之上 —— 它是要被读的，
            // 但悬停 tooltip 是更即时的反馈，冲突时 tooltip 赢。
            .when(self.toast.is_some(), |d| d.child(self.render_toast(cx)))
            .when(self.show_stats, |d| d.child(self.render_stats_popup()))
            // 链接编辑浮层在 tooltip 之下、正文之上。
            // 不能在最顶层：它自己要能被点，而 tooltip 出现说明鼠标
            // 正悬在某个按钮上，两者不会同屏。
            .when_some(self.render_link_popup(cx), |d, p| d.child(p));

        body
    }

}

// ═══════════════════════════════════════════════════════════════
//  IME
// ═══════════════════════════════════════════════════════════════

/// 某个字节偏移处的光标矩形（窗口坐标）。候选窗定位与滚动跟随都用它。
impl Editor {
    /// 自动配对总开关。仅在可编辑模式下生效。
    fn auto_pair_enabled(&self) -> bool {
        self.settings.auto_pair && self.view_mode != ViewMode::Read
    }

    /// 智能标点：把刚敲下的字符连同前面几个字节一起换成规范符号。
    ///
    /// 返回 `true` 表示已处理（调用方直接 return）。
    ///
    /// ## 为什么在 `auto_pair` 之前跑
    ///
    /// `smart_quote` 会把 `"` 换成单个弯引号，而中文写作要的是一对；
    /// 让这里先看到原始 `"` 才能给对。非中文上下文返回 `false`，
    /// 控制权交回 `auto_pair`，英文段落的行为与以前完全一致。
    ///
    /// ## 只在 `insert_text_in_range` 的单字符路径调用
    ///
    /// 粘贴、输入法整词上屏、撤销重做都**不该**走这里 —— 那些是
    /// 「用户已经决定要这段文本」，再去改标点就是篡改。
    fn apply_smart_punct(
        &mut self,
        typed: char,
        at: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.settings.smart_punct || !self.is_editable() {
            return false;
        }
        // 代码块 / front matter 里一个标点都不能换：那里是字面量。
        if !self.smart_quote_allowed(at) {
            return false;
        }

        // ── 引号：中文上下文给一对 ────────────────────
        //
        // 只在**成对**场合替换。`auto_pair::smart_quote` 已经把半角引号
        // 换成左右之一了，但中文里更常见的是「敲一下就想要一对」。
        // 这两条不冲突：那边处理的是「想要单个弯引号」，这里只在
        // 中文上下文接管。
        if typed == '"' && crate::auto_pair::pairing(typed, None, false).is_none() {
            let prev = self.char_before(at);
            if let Some((open, close)) = crate::smart_punct::cjk_quotes(prev) {
                let mut s = String::with_capacity(8);
                s.push(open);
                s.push(close);
                self.doc.replace(at, at, &s);
                // 光标停在一对引号中间
                let caret = at + open.len_utf8();
                self.doc.set_selection_raw(Selection {
                    anchor: caret,
                    head: caret,
                });
                self.doc.end_undo_group();
                self.after_edit(cx);
                return true;
            }
            return false;
        }

        // ── 破折号 / 省略号：吃掉前面的字符一起换 ────────
        //
        // 需要看光标前最多 3 个字节（`--` 是 2 个，`..` 是 2 个）。
        let back_from = at.saturating_sub(3);
        let before = self.doc.source_range(back_from..at).into_owned();
        let Some(rep) = crate::smart_punct::replacement(typed, &before) else {
            return false;
        };
        // 前 `rep.back` 个字节 + 刚敲下的这一个，一起换成一个字符
        let from = at - rep.back;
        let mut s = String::with_capacity(4);
        s.push(rep.with);
        self.doc.replace(from, at, &s);
        self.doc.end_undo_group();
        self.after_edit(cx);
        true
    }

    /// 智能引号不能在代码块 / front matter 里改 —— 那里的引号是字面量。
    fn smart_quote_allowed(&self, offset: usize) -> bool {
        self.doc.block_doc().blocks.iter().all(|b| {
            !(b.src.contains(&offset)
                && matches!(
                    b.kind,
                    antheia_markdown::BlockKind::CodeBlock { .. }
                        | antheia_markdown::BlockKind::FrontMatter
                ))
        })
    }

    /// 光标前一个字符（UTF-8）。`offset` 是字节位置。
    fn char_before(&self, offset: usize) -> Option<char> {
        if offset == 0 {
            return None;
        }
        // 往上最多回退 4 个字节（UTF-8 单字符最长 4 字节）
        let start = offset.saturating_sub(4);
        self.doc.source_range(start..offset).chars().next_back()
    }

    /// 光标后一个字符。`offset` 是字节位置。
    fn char_at(&self, offset: usize) -> Option<char> {
        let end = (offset + 4).min(self.doc.len());
        if end <= offset {
            return None;
        }
        self.doc.source_range(offset..end).chars().next()
    }

    pub fn caret_rect_at(&self, offset: usize) -> Option<Bounds<Pixels>> {
        let row = self
            .rows
            .iter()
            .rev()
            .find(|r| offset >= r.box_.src_start && offset <= r.box_.src_end)?;
        let lh = px(row.box_.line_height);
        // `caret_pos` 的 y **含折行偏移** —— 候选窗要贴在折行后的那一行上
        let p = row.caret_pos(offset, lh)?;
        Some(Bounds::new(
            point(p.x, p.y),
            gpui::size(px(crate::doc_view::CARET_W), lh),
        ))
    }
}
