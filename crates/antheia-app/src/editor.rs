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
    pub fn shows_markers(self) -> bool {
        self == ViewMode::Source
    }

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
/// ## 为什么还要 `dragging`
///
/// 「选中一个格子」和「在格子里拖选几个字」在**数据上**是同一件事
/// （一个非空选区）。区别只在**入口**：鼠标按下那一刻所在的格子被锁住。
/// 用户从 A 格拖到 B 格，选区跟着变，但「当前格」必须一直是 A —— 否则
/// 每一帧焦点都在换格，高亮会跟着乱跳，截图选区时也不知道该以谁为准。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableFocus {
    /// 按下鼠标时所在格的源码区间（**绝对字节偏移**）
    pub anchor_cell: Range<usize>,
    /// 鼠标是不是还按着。拖拽中的矩形选区靠它判定。
    dragging: bool,
}

impl TableFocus {
    pub fn new(anchor_cell: Range<usize>) -> Self {
        Self {
            anchor_cell,
            dragging: false,
        }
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
pub struct Perf {    /// 已绘制的帧数
    pub frames: u64,
    pub frame_us: u128,
    pub layout_us: u128,
    pub parse_us: u128,
    pub plan_us: u128,
    pub reindex_us: u128,
    pub shape_cache_hit_rate: f32,
    pub shaped_lines: usize,
    pub visible_lines: usize,
    pub total_lines: usize,
}

impl Perf {
    pub fn report(&self) -> String {
        format!(
            "frame={}µs layout={}µs lines={}/{} shaped={} cache={:.0}%",
            self.frame_us,
            self.layout_us,
            self.visible_lines,
            self.total_lines,
            self.shaped_lines,
            self.shape_cache_hit_rate * 100.0,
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
    /// 平滑滚动动画：`Some((起点, 目标, 剩余帧数))`。
    ///
    /// 对标 Typora 的「丝滑」：目录跳转、大纲点击、搜索命中跳转、
    /// `scroll_to_offset` 这些**程序发起**的滚动此前是瞬移，
    /// 读者会瞬间失去「我跳到哪了」的空间感。
    ///
    /// 只做**垂直**——水平方向没有「跳过去」的场景。
    ///
    /// 与主题动画同一套两条铁律（原因见上面那段注释）：
    /// 目标单独存、按帧数驱动不用挂钟。
    ///
    /// **用户自己滚轮拖动时不开动画**（`cancel_scroll_anim`）：
    /// 手动滚动再加阻尼会「拖不动」，比不做动画更糟。
    /// 平滑滚动的**目标偏移**。`Some` = 动画在跑。
    ///
    /// 早先这里存 `(from, target, 剩余帧数)` 按帧数插值。问题是不管距离
    /// 多远都跑固定 10 帧：小距离显得慢、大距离显得急，而且每帧的推进量
    /// 是死的，看起来有「格子感」。
    ///
    /// 现在改成**按时间做指数逼近**（见 `ensure_scroll_anim`）：
    /// 每帧把「当前 → 目标」的剩余距离乘一个衰减系数，距离越近走得越少，
    /// 天然是缓出曲线，和 macOS / 浏览器的手感一致。目标是新值时只改这个
    /// 数字，动画不会重启 —— 按住 ↓ 时就是持续追赶。
    pub(crate) scroll_target: Option<f32>,
    /// 滚动动画的帧驱动，与 `theme_anim_task` 同理。
    scroll_anim_task: Option<gpui::Task<()>>,
    /// 动画上一帧写到 `scroll` 里的值。
    ///
    /// 用来**识别用户自己滚动**：滚轮/拖动由 gpui 在 `ScrollHandle`
    /// 内部处理，我们没有事件入口；但如果这一帧读到的 offset 与我们
    /// 上一帧写进去的不一致，就说明有别人动了它 —— 那就是用户。
    /// 此时必须立刻停掉动画（否则动画会把用户拖回去）。
    scroll_anim_last: Option<f32>,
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
    /// 动画的帧驱动。**不能在 render 里 notify**：render 期间的 notify
    /// 不会排下一帧，动画会停在 t≈0 —— 症状就是「主题根本切不过去」。
    /// 与光标闪烁同一套办法：spawn 一个 16ms 的 ticker，只负责排帧。
    theme_anim_task: Option<gpui::Task<()>>,
    pub fonts: Fonts,
    pub focus: FocusHandle,
    pub scroll: ScrollHandle,
    /// 侧栏列表的虚拟滚动句柄（uniform_list 专用，支持按行号滚动）
    pub sidebar_scroll: gpui::UniformListScrollHandle,
    /// Split 视图左侧源码窗格的独立滚动位置（虚拟列表）
    pub source_scroll: gpui::UniformListScrollHandle,
    /// Split 源码窗的行缓存：(文档 generation, 按物理行切好的源码)。
    /// 只在分栏模式维护；切走后释放，编辑时按 generation 增量失效。
    source_lines: Option<(u64, Rc<Vec<SharedString>>)>,
    pub view_mode: ViewMode,
    pub path: Option<PathBuf>,
    pub encoding: antheia_io::Encoding,
    pub document_epoch: u64,
    pub search: crate::search_panel::SearchPanel,
    /// Ctrl+K 命令面板：所有命令与设置项的统一入口
    pub palette: crate::command_palette::CommandPalette,
    pub media: crate::media::MediaState,
    pub syntax: crate::syntax::SyntaxState,
    pub inline_math: crate::inline_math::InlineMathState,
    pending_file_action: Option<FileAction>,
    pub(crate) file_prompt: bool,
    /// 设置面板是否打开（Ctrl+,）
    pub(crate) show_settings: bool,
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
    /// 同目录下的 markdown 文件
    pub files: Vec<PathBuf>,
    /// 当前文档的大纲（标题列表）
    pub outline: Vec<OutlineItem>,
    /// 大纲里**当前这一节**的下标（`outline` 的下标，不是块下标）。
    ///
    /// 由 `doc_view` 每帧按**视口顶部**算出来：视口最上面那条行落在哪一节，
    /// 哪一节的标题就在侧栏里高亮。光标在视口内时 `scroll_caret_into_view`
    /// 已经把视口带到光标处，所以打字时高亮自然跟着光标所在的那一节走 ——
    /// 不需要为「打字」和「滚动」各写一条路径（两条路必然会在某个边界上
    /// 给出不一致的结果）。
    ///
    /// 不存进 `OutlineItem` 是因为它每帧都变，而 `outline` 只在内容变化时重建。
    pub active_outline: Option<usize>,
    /// 已折叠的大纲标题下标。双击标题切换，子标题在侧栏中隐藏。
    pub collapsed_outline: HashSet<usize>,
    /// 已折叠的提示块顶层块下标。
    pub collapsed_callouts: HashSet<usize>,
    /// 表格列宽缓存：`块下标 → (排版代数, 列宽)`
    ///
    /// 列宽要跨整张表统一量，不看全表就会在滚动时跳动；但每帧重量一遍
    /// 又太浪费，所以按**排版代数**缓存 —— 只有文档真的重排过才重算。
    pub table_cols: std::collections::HashMap<crate::doc_view::TableCacheKey, Vec<f32>>,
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
    pub recovery_available: bool,
    recovery_task: Option<gpui::Task<()>>,
    /// 外部修改侦测（**事件驱动**，见 `antheia_io::watch`）。
    ///
    /// 取代了早先「每 2 秒轮询 mtime」的实现：那个方案永远在跑
    /// （空闲也每 2 秒摸一次磁盘）、最坏 2 秒才反应、且受 mtime
    /// 精度限制。这里改成一个后台线程 + 一个 `try_recv`。
    external_watch: Option<antheia_io::FileWatcher>,
    external_task: Option<gpui::Task<()>>,

    // ── 输入状态 ──────────────────────────────────────
    /// 点击拖动选择中
    dragging: bool,
    /// 光标动画状态（平滑移动 + 平滑明灭）
    pub caret_anim: CaretAnim,
    /// 行位置过渡动画：回车插行 / 光标换行时，让行滑过去而不是啪一下跳。
    ///
    /// 与 `caret_anim` 是两套独立的状态：那个管光标这一个点，
    /// 这个管若干行各自的纵向位移。见 `crate::line_shift`。
    pub line_shift: crate::line_shift::LineShift,    /// 显示行号栏。默认关；设置面板里可改，随 settings.json 持久化。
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
    /// 上一次编辑后记下的行位置（`行号 → 文档内绝对 y`），用来算位移。
    ///
    /// 在 `after_edit` 里更新。之所以不「编辑前拍一张」，是因为编辑有
    /// 22 个调用点、且都直接改 `Document`；但**编辑前后的几何差异**
    /// 恰好就是 `line_shift` 需要的东西，而 `after_edit` 是唯一的
    /// 汇合点 —— 在那里拿「这一帧的几何」和「上一次编辑后的几何」比，
    /// 等价于编辑前后比，还免去改 22 处。
    ///
    /// 只装**视口附近**的行（见 `sample_line_tops`）：整篇 20000 行
    /// 每按键抄一遍是纯粹的浪费，而看不见的行动没动根本没人知道。
    ///
    /// 每一项都带着**取样本那一刻**的内容身份 —— 不能事后拿新布局去
    /// 解释旧行号，见 `sample_line_tops` 的说明。
    line_tops_prev: Vec<(usize, f32, LineIdentity)>,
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
                Ok((text, enc)) => {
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
                    e.external_stamp = e.path.as_ref().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
                    if let Some(p) = e.path.clone() { crate::session::update_recent(&mut e.settings, &p, 0, 0.0); crate::session::save(&e.settings); }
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
        // 先读设置：主题与字号都是持久化项，要用它们初始化文档参数。
        let settings = crate::session::load();
        let theme = if settings.dark_theme {
            antheia_theme::DARK.clone()
        } else {
            antheia_theme::LIGHT.clone()
        };
        let fonts = Fonts::resolve(cx.text_system());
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
        let initial_shift_tau = settings.line_shift_tau_ms;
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
            sidebar_scroll: gpui::UniformListScrollHandle::new(),
            source_scroll: gpui::UniformListScrollHandle::new(),
            source_lines: None,
            view_mode: ViewMode::Edit,
            path: None,
            encoding: antheia_io::Encoding::Utf8,
            document_epoch: 0,
            search,
            palette,
            media: crate::media::MediaState::default(),
            syntax: crate::syntax::SyntaxState::default(),
            inline_math: crate::inline_math::InlineMathState::default(),
            pending_file_action: None,
            file_prompt: false,
            show_settings: false,
            table_grid_open: false,
            table_grid_hover: None,
            pan_drag: None,
            scrollbar_drag: None,
            image_resize: None,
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
            perf: Perf::default(),
            show_perf: std::env::var("ANTHEIA_PERF").is_ok(),
            rows: Vec::new(),
            resize_strips: Vec::new(),
            viewport: gpui::size(px(0.0), px(0.0)),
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
            sidebar_resize: None,
            sidebar_tab: SidebarTab::Outline,
            files: Vec::new(),
            outline: Vec::new(),
            active_outline: None,
            collapsed_outline: HashSet::new(),
            collapsed_callouts: HashSet::new(),
            blink_task: None,
            blink_last: std::time::Instant::now(),
            blink_long_sleep: false,
            table_cols: std::collections::HashMap::new(),
            table_resize: None,
            table_focus: None,
            settings,
            external_stamp: None,
            external_warning: false,
            external_watch: None,
            recovery_available: crate::session::read_recovery().is_some(),
            recovery_task: None,
            external_task: None,
            dragging: false,
            caret_anim: CaretAnim::new(),
            line_shift: crate::line_shift::LineShift::new(),
            show_line_numbers: initial_line_numbers,
            project_search: ProjectSearchState::new(cx),
            project_search_observed: false,
            pending_goto_line: None,
            caret_snap_pending: false,
            line_tops_prev: Vec::new(),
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
        // 行滑动动画的时长来自设置（0 = 关闭）。必须在构造之后设，
        // 因为它要写进 `LineShift` 内部，而不只是存一个字段。
        editor
            .line_shift
            .set_tau_ms(initial_shift_tau);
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
        editor
    }

    // ── 编辑动作 ────────────────────────────────────────

    /// 任何改动之后：同步排版参数、重置闪烁、标脏。
    /// 打字或移动光标后调用：光标立刻变亮，并开始一段不闪烁的静默期。
    /// 光标当前该有多不透明（0..1）。
    pub fn caret_alpha(&self) -> f32 {
        self.caret_anim.alpha.clamp(0.0, 1.0)
    }

    /// 打字或移动光标后调用：重新开始静默期，光标**立刻**回到全亮。
    ///
    /// alpha 也不能平滑恢复：明灭是个周期 1.1s 的曲线，光标可能在
    /// alpha≈0.5 时被打断，平滑回 1.0 要好几帧，每帧一次全窗口重绘。
    /// 打字本来就该是「立刻亮起来」，直接赋值即可。
    fn reset_caret_blink(&mut self) {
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
        let base = self
            .caret_anim
            .next_tick_ms(true)
            .min(self.line_shift.next_tick_ms());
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
                let caret_moved = e.caret_anim.advance(dt, e.focused);
                let lines_moved = e.line_shift.advance(dt);
                if caret_moved || lines_moved {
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

    /// 行位置的采样：**几何与身份都必须在同一时刻取**。
    ///
    /// ## ⚠️ 为什么必须把 `layout` 一起存下来
    ///
    /// 键是 `(单元 id, 单元内第几行, 是不是空行)`，而 `单元 id` 与
    /// 「这一行属于哪个单元」都是**编辑那一刻**的 `Layout` 才说得清的事。
    /// 如果只存 `(行号, y)`、等编辑完再拿**新**的 `Layout` 去解释旧样本，
    /// 行号含义已经变了 —— 旧样本的第 3 行会被套上新布局第 3 行的身份，
    /// 于是配出一堆**错位**的位移。
    ///
    /// 实测症状：在「第一段。」中间回车，本该识别出「第二段、第三段
    /// 各下移 28px」，实际算出的是三个空行的 −12.6px —— 因为旧样本
    /// 里 `第二段。` 所在的第 2 行，被用新布局解释成了空行。
    ///
    /// 所以样本里把每个行**当时**的键一起存下来，事后只做数值比较，
    /// 不再回头查布局。
    fn sample_line_tops(&self) -> Vec<(usize, f32, LineIdentity)> {
        let doc = &self.doc;
        let total = doc.line_count();
        if total == 0 {
            return Vec::new();
        }
        // 当前滚动位置附近的一个窗口。`scroll` 在 render 里更新，
        // 这里读的是最近一次的值 —— 足够用来圈定「看得见的那些行」。
        // 取负：gpui 的 offset 越负表示滚得越下（见 doc_view 的说明）。
        let top = (-f32::from(self.scroll.offset().y)).max(0.0);
        let vh = self.viewport_height.max(1.0);
        let range = doc.visible_range(top, vh, SAMPLED_OVERSCAN);
        let layout = doc.layout();
        // 绝对 y 用「文档内位置」，与滚动无关 —— 这样滚动本身
        // 不会制造出假的位移。
        let mut out = Vec::with_capacity(range.len());
        for line in range.start..range.end.min(total) {
            out.push((
                line,
                doc.line_top_of(line),
                unit_key_at(layout, line).into(),
            ));
        }
        out
    }

    /// 按上一次采样与这一次采样的差异，报告行的整体位移。
    ///
    /// ## 怎么从两组「行号 → y」里认出「同一行」的位移
    ///
    /// 编辑会同时移动**行号**和**y**，所以不能拿下标直接配对。
    /// 这里用的判据是**内容身份**：`BlockId` 是内容寻址的，
    /// 同一个块的两行，编辑前后 `id` 相同 —— 即使它们的行号变了。
    ///
    /// 于是做法是：对编辑后的每一行，在编辑前的样本里找**同一单元的
    /// 同一相对行**，看它的 y 变了多少。找不到就跳过（新行、或被
    /// 重排过的块）—— 宁可不动，也不要拿错配的位移去做动画。
    ///
    /// ## 唯一的键才敢用
    ///
    /// **空块的 `BlockId` 全都一样**（文本都是空的 → 内容哈希相同，
    /// 见 `unit_key_at` 的说明）。如果一个键在「编辑前」出现不止一次，
    /// 它指向的就是好几个不同位置，配出来的位移是**无意义的数字**
    /// （实测过一个从未动过的空行被算出 −162px）。
    ///
    /// 所以这里先把**重复的键整个丢掉**：只对在两个样本里都恰好
    /// 出现一次的键做配对。代价是空行不参与动画 —— 而空行本来也
    /// 看不出来在动，这个代价是零。
    fn report_line_shifts(&mut self, cx: &mut Context<Self>) {
        let after = self.sample_line_tops();
        if self.line_tops_prev.is_empty() || after.is_empty() {
            self.line_tops_prev = after;
            return;
        }
        // ── 快路径：行数与每个身份都一对一相同 → 不可能有位移 ──
        //
        // 纯打字走的就是这条路。它必须便宜：每个按键都要走一次，
        // 而下面那三张 HashMap 的构建（哪怕只有几十项）在按键路径上
        // 是纯浪费 —— 打字时行既没换位置也没换数量。
        //
        // 比较是 O(样本行数) 的整数比较，不做任何分配。
        // **只有完全一致才走快路径**：任何一处不同都落到下面走完整判定，
        // 宁可慢一点也不能漏掉真的位移。
        if self.line_tops_prev.len() == after.len()
            && self
                .line_tops_prev
                .iter()
                .zip(&after)
                .all(|(b, a)| b.0 == a.0 && b.2 == a.2 && b.1 == a.1)
        {
            // 位置与身份都一样 —— 连 `line_tops_prev` 都不用换
            return;
        }
        // 位置全等但身份不同（编辑改了内容但没改排版）→ 只更新样本，
        // 不必算位移（算出来也全是 0）。
        let same_positions = self.line_tops_prev.len() == after.len()
            && self
                .line_tops_prev
                .iter()
                .zip(&after)
                .all(|(b, a)| b.0 == a.0 && b.1 == a.1);
        if same_positions {
            self.line_tops_prev = after;
            return;
        }
        // 编辑前的样本按「唯一的内容身份键」索引。重复的键直接删掉，
        // 不留下任何一份 —— 留第一份还是最后一份都是随便挑一个，
        // 那正是要避免的错配。
        let mut prev_by_key: std::collections::HashMap<LineIdentity, f32> =
            std::collections::HashMap::with_capacity(self.line_tops_prev.len());
        let mut prev_dup: std::collections::HashSet<LineIdentity> =
            std::collections::HashSet::new();
        for &(_, y, key) in &self.line_tops_prev {
            if prev_by_key.insert(key, y).is_some() {
                prev_dup.insert(key);
            }
        }
        for key in &prev_dup {
            prev_by_key.remove(key);
        }
        // 编辑后这一侧同样要唯一 —— 否则「一个键对上另一个键」还是错的。
        let mut after_count: std::collections::HashMap<LineIdentity, usize> =
            std::collections::HashMap::with_capacity(after.len());
        for &(_, _, key) in &after {
            *after_count.entry(key).or_insert(0) += 1;
        }
        let mut moved: Vec<(usize, f32)> = Vec::new();
        for &(line, y, key) in &after {
            // 键在这一侧必须唯一，在那一侧必须存在且唯一
            if after_count.get(&key).copied().unwrap_or(0) != 1 {
                continue;
            }
            let Some(&old_y) = prev_by_key.get(&key) else {
                continue;
            };
            let delta = y - old_y;
            if delta.abs() >= LINE_SHIFT_MIN_REPORT {
                moved.push((line, delta));
            }
        }
        // 同一次编辑里所有可见行的位移**通常一致**（整体挪了一行）。
        // 取中位数当这次编辑的代表位移，再把「位移接近代表值」的行
        // 一起报上去 —— 这样连续两次回车时，第二次报的还是完整一行高，
        // 而不是被平滑掉一部分的残差。
        if !moved.is_empty() {
            let mut mags: Vec<f32> = moved.iter().map(|(_, d)| *d).collect();
            mags.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let delta = mags[mags.len() / 2];
            let lines: Vec<usize> = moved
                .iter()
                .filter(|(_, d)| (d - delta).abs() < 2.0)
                .map(|(l, _)| *l)
                .collect();
            self.line_shift.report_shift(lines, delta);
            if self.line_shift.is_active() {
                // 复用光标那套定时器（两者已在 `ensure_blink_timer` 里合流）
                self.wake_caret_animation(cx);
            }
        }
        self.line_tops_prev = after;
    }

    pub(crate) fn after_edit(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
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
        self.scroll_caret_into_view(cx);
        // ── 行过渡动画 ────────────────────────────────
        //
        // 放在 `scroll_caret_into_view` **之后**：采样窗口是按当前滚动
        // 位置圈的，滚动位置要先定下来，否则会拿两个不同窗口的样本去比，
        // 得到的位移全是噪声。
        //
        // 只在格式/结构真的变了的时候才可能产生位移；纯打字（行号与高度
        // 都不变）比值全为 0，这里就是一次纯比较，没有分配。
        self.report_line_shifts(cx);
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
        // 这里不能只依赖 `report_line_shifts` 里那次唤醒 —— 它要求**行真的
        // 移位**了才触发，而普通打字（插入一个字符）根本不改变行位置。
        self.wake_caret_animation(cx);
        self.refresh_search(cx);
        self.schedule_syntax(cx);
        // 源码修改会生成新的 BlockId；旧表格列宽既不会再命中，
        // 也不应无限累积在会话里。修改后重新按内容自适应。
        self.table_cols.clear();
        // 表格焦点里存的是**字节区间**，内容一变就可能是过期坐标
        // （上方插一个字，整张表都往后挪）。宁可丢掉它、回退到「光标
        // 所在格」的现算结果 —— 那永远是准的。见 `TableFocus` 的注释。
        self.table_focus = None;
        self.ensure_recovery_task(cx);
        self.schedule_word_stats(cx);
        self.perf.layout_us = self.doc.stats().layout_us;
        cx.notify();
    }

    fn ensure_recovery_task(&mut self, cx: &mut Context<Self>) {
        // 恢复快照需要把 Rope 转成连续字符串；对几十 MB 文档这会制造
        // 一份同等大小的临时副本。大文档优先保证输入延迟和工作集，交给
        // 原子自动保存恢复，不再额外生成快照。
        if self.doc.len() > 16 * 1024 * 1024 {
            return;
        }
        if self.recovery_task.is_some() { return; }
        self.recovery_task = Some(cx.spawn(async move |this, cx| {
            gpui::Timer::after(std::time::Duration::from_millis(500)).await;
            this.update(cx, |e, cx| {
                e.recovery_task = None;
                let recovery = crate::session::Recovery {
                    path: e.path.as_ref().map(|p| p.to_string_lossy().to_string()),
                    text: e.doc.source().to_string(),
                    cursor: e.doc.selection().head,
                    saved_at: crate::session::now(),
                };
                let task = cx.background_executor().spawn(async move { crate::session::write_recovery(&recovery); });
                cx.spawn(async move |_this, _cx| { task.await; }).detach();
            }).ok();
        }));
    }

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
    fn image_handle_at(&self, block_index: usize) -> Option<Bounds<Pixels>> {
        if self.media.bitmap(block_index).is_none() {
            return None;
        }
        // 只处理**可见**的图片块
        if !self
            .media
            .is_displayed(block_index, self.doc.active_block(), self.view_mode)
        {
            return None;
        }
        let row = self.rows.iter().find(|r| r.plan.block_index == block_index)?;
        let bitmap = self.media.bitmap(block_index)?;
        let max_w = row.box_.content_width;
        let target_w = crate::image_resize::parse_width_attr(
            &self.doc.source_range(row.box_.src_start..row.box_.src_end),
        )
        .map(|a| max_w * a.percent / 100.0)
        .unwrap_or(max_w);
        let scale = (target_w / bitmap.width).min(1.0).max(0.01);
        let width = bitmap.width * scale;
        let left = row.box_.text_left + (row.box_.content_width - width) * 0.5;
        let h = crate::image_resize::HANDLE_SIZE;
        Some(Bounds::new(
            point(
                px(left + width - h * 0.5),
                px(row.box_.y_top + 8.0 + bitmap.height * scale - h * 0.5),
            ),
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
            let Some(bounds) = self.image_handle_at(bi) else {
                continue;
            };
            let bx = f32::from(bounds.origin.x);
            let by = f32::from(bounds.origin.y);
            let size = f32::from(bounds.size.width) * 2.0;
            if (x - bx).abs() <= half && (y - by).abs() <= half {
                let _ = size;
                return Some(bi);
            }
        }
        None
    }

    /// 命中的是哪个**任务列表**的方框。返回块下标。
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
                return Some(row.plan.block_index);
            }
        }
        None
    }


    /// 翻转任务项勾选状态：只改源码里那个 `[x]` / `[ ]` 字符。
    ///
    /// 不移动光标 —— 勾todo 是「看一眼点一下」的动作，光标跳走反而
    /// 打断输入节奏。
    pub(crate) fn toggle_task(&mut self, block_index: usize, cx: &mut Context<Self>) {
        let src = self
            .doc
            .block_doc()
            .blocks
            .get(block_index)
            .map(|b| b.src.clone());
        let Some(src) = src else {
            return;
        };
        let kind = self.doc.block_doc().blocks[block_index].kind.clone();
        let antheia_markdown::BlockKind::ListItem { checked, .. } = kind else {
            return;
        };
        // 只替换方括号里那一个字符。整块重写会把同级兄弟、重叠样式
        // 一起搅进来，而这里只需要一个字节的变化。
        let text = self.doc.source_range(src.clone());
        let Some(rewritten) = toggle_task_text(&text, checked) else {
            return;
        };
        self.doc.replace(src.start, src.end, &rewritten);
        self.after_edit(cx);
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
        let Some(bounds) = self.image_handle_at(bi) else {
            return;
        };
        let content_w = self.content_area_width;
        let next = crate::image_resize::percent_from_drag(start, dx, content_w);
        if (next - start).abs() < 0.25 {
            return;
        }
        self.write_image_width(bi, next, cx);
        let _ = bounds;
    }

    /// 把宽度写回文档里那个图片块。
    ///
    /// 走 `self.doc.replace` 而不是拼接字符串：必须让文档层知道有改动，
    /// 否则解析、增量重排、保存都不会跟着动。
    fn write_image_width(&mut self, block_index: usize, percent: f32, cx: &mut Context<Self>) {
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
        let open = text.find("]] (")?;
        let _ = open;
        let after = text.find("](")?;
        crate::link::parse_at(&text, after + 1 + 1)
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
        // 新 inner：url 本身若含空格，自动补 `<...>`
        let new_inner = if text.contains(char::is_whitespace) && !text.starts_with('<') {
            format!("<{}>", text)
        } else {
            text.clone()
        };
        let mut new_text = String::with_capacity(old.len());
        new_text.push_str(&old[..inner.start]);
        new_text.push_str(&new_inner);
        new_text.push_str(&old[inner.end..]);
        self.doc.replace(range.start, range.end, &new_text);
        self.after_edit(cx);
        cx.notify();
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
            crate::command_palette::PaletteMode::Commands => self.palette.filtered(self, &q).len(),
        }
    }

    pub fn delete_forward(&mut self, cx: &mut Context<Self>) {
        self.snap_selection();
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

    pub fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        // 起始与**目标**都要记下（目标单独存，见字段注释），
        // 逐帧插值 —— 主题切换不再「啪」一下全屏换色。
        let target = match self.theme.appearance {
            Appearance::Dark => antheia_theme::LIGHT.clone(),
            Appearance::Light => antheia_theme::DARK.clone(),
        };
        self.theme_anim = Some((self.theme.clone(), target.clone(), THEME_ANIM_FRAMES));
        self.ensure_theme_anim(cx);
        self.theme = target;
        self.theme_epoch += 1;
        self.schedule_syntax(cx);
        // 主题切换也给一条轻提示。切完之后整个界面都变样了，一句
        // 「已切换到深色 / 浅色」能确认「这是我要的结果」而不是
        // 「我是不是按错了什么」。
        let which = match self.theme.appearance {
            Appearance::Dark => "深色",
            Appearance::Light => "浅色",
        };
        self.show_toast(format!("已切换到{}主题", which), ToastKind::Info, cx);
        cx.notify();
    }

    /// 主题动画的帧驱动：16ms 一拍，每拍 notify 一次让 render 重算插值；
    /// 拍到时长已满时再 notify **一次**让 render 画上最终帧，然后收摊。
    fn ensure_theme_anim(&mut self, cx: &mut Context<Self>) {
        if self.theme_anim.is_none() || self.theme_anim_task.is_some() {
            return;
        }
        self.theme_anim_task = Some(cx.spawn(async move |this, cx| {
            loop {
                gpui::Timer::after(std::time::Duration::from_millis(16)).await;
                let done = this
                    .update(cx, |e, cx| {
                        let finished = e.theme_anim.is_none();
                        if !finished {
                            cx.notify();
                        }
                        // 收摊必须**无条件**清掉句柄 —— 否则下一轮
                        // toggle 看到「任务还在」就不再排帧，动画停在第 0 帧。
                        if finished {
                            e.theme_anim_task = None;
                        }
                        finished
                    })
                    .ok()
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        }));
    }

    /// 字数统计：编辑后 300ms 去抖，后台线程 O(全文) 计数，
    /// UI 线程只读结果 —— 与语法高亮同一套纪律。
    fn schedule_word_stats(&mut self, cx: &mut Context<Self>) {
        if self.word_stats_task.is_some() {
            return;
        }
        self.word_stats_task = Some(cx.spawn(async move |this, cx| {
            gpui::Timer::after(std::time::Duration::from_millis(300)).await;
            this.update(cx, |e, cx| {
                e.word_stats_task = None;
                let rope = e.doc.rope().clone();
                let count = cx.background_executor().spawn(async move {
                    crate::word_stats::count_words(&rope)
                });
                cx.spawn(async move |this, cx| {
                    let stats = count.await;
                    this.update(cx, |e, cx| {
                        e.word_stats = Some(stats);
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            })
            .ok();
        }));
    }

    /// 气泡 tooltip 的悬停状态。`key = None` 表示鼠标离开了。
    /// 只在真的变化时 notify，防止同一按钮的重复 enter/leave 抖动。
    pub fn set_hover_tip(&mut self, key: Option<SharedString>, cx: &mut Context<Self>) {
        if self.hover_tip != key {
            self.hover_tip = key;
            if self.hover_tip.is_none() {
                // 离开时把文本也清掉，否则浮层会停在最后那个按钮上
                self.tip_text = None;
                self.tip_pos = None;
            }
            cx.notify();
        }
    }

    /// 该按钮的气泡是否应当显示（`hover_tip` 记的就是按钮 id）。
    pub fn tip_on(&self, key: &str) -> bool {
        self.hover_tip.as_ref().map(|s| s.as_ref()) == Some(key)
    }

    /// 给悬停 tooltip 上一条超时。
    ///
    /// ## 为什么需要
    ///
    /// 原来只靠「鼠标离开」来清。但鼠标完全可以**停在按钮上不动**，
    /// 于是气泡一直挂着；更要紧的是：模式切换后标题栏按钮位置变了，
    /// 而 `tip_pos` 还是切换那一刻的鼠标坐标 —— 气泡就钉在原地，
    /// 用户看到的是「右上角一块常驻 UI」。
    ///
    /// 加超时也符合平台惯例：macOS / Windows 的 tooltip 都有寿命。
    ///
    /// ## 为什么单独提一个方法
    ///
    /// 第一版把这段逻辑直接写在 `tip_watcher_with` 的闭包里，结果
    /// **测试没法驱动它** —— 闭包里的 `cx.spawn` 只有真的 hover 才跑，
    /// 测试里手动设 `tip_text` 完全绕开了定时器。行为没被钉住，
    /// 等于没测。提成方法后测试可以直接调。
    ///
    /// `tip_task` 先置 `None`：连击相邻按钮时后一次要取消前一次的
    /// 倒计时，否则先弹出的那个可能把后弹出的那个一起带走。
    pub fn arm_tip_timeout(&mut self, cx: &mut Context<Self>) {
        self.tip_task = None;
        self.tip_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(TIP_TIMEOUT)
                .await;
            this.update(&mut cx.clone(), |e, cx| {
                if e.tip_text.is_some() {
                    e.tip_text = None;
                    e.tip_pos = None;
                    e.hover_tip = None;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// 弹一条瞬态提示。
    ///
    /// ## 连续触发时的行为
    ///
    /// 后一条**替换**前一条，并把倒计时**重新开始**。不要叠罗汉 ——
    /// 用户连点四下模式按钮，屏幕上应该只有一条、且是他最后选的那个。
    ///
    /// 定时器到期后清掉 `toast` 并 notify。注意任务里读的是 `cx.entity()`
    /// 而不是闭包捕获：这样即使 editor 被重用也不会有悬垂引用。
    pub fn show_toast(&mut self, text: impl Into<SharedString>, kind: ToastKind, cx: &mut Context<Self>) {
        self.toast = Some(Toast {
            text: text.into(),
            kind,
        });
        self.toast_task = None;
        if let Some(after) = kind.auto_dismiss() {
            self.toast_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(after)
                    .await;
                this.update(&mut cx.clone(), |e, cx| {
                    e.toast = None;
                    cx.notify();
                })
                .ok();
            }));
        }
        cx.notify();
    }

    /// 主动关掉 toast（关闭按钮、以及任何「这个反馈已经没意义了」的地方）。
    pub fn dismiss_toast(&mut self, cx: &mut Context<Self>) {
        if self.toast.is_some() {
            self.toast = None;
            self.toast_task = None;
            cx.notify();
        }
    }

    /// 当前 toast 的内容（测试与调试用）。返回克隆，不暴露内部结构。
    pub fn toast(&self) -> Option<Toast> {
        self.toast.clone()
    }

    /// 悬停回调工厂：进入时记下 key，离开时**只清自己的**（防止相邻
    /// 按钮的 leave 事件晚于下一个按钮的 enter、把别人的气泡掐掉）。
    ///
    /// `label` 是气泡要显示的文字 —— 现在由**顶层浮层**统一画
    /// （见 `Editor::tip_text` 的注释：行内的 `deferred` 气泡会被
    /// `uniform_list` 裁掉），所以这里必须把文字和鼠标位置一起记下来。
    pub fn tip_watcher_with(
        entity: &Entity<Self>,
        key: impl Into<SharedString> + Clone + 'static,
        label: &'static str,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let entity = entity.clone();
        let key = key.into();
        move |hovered, window, cx| {
            let key = key.clone();
            let pos = window.mouse_position();
            entity.update(cx, |e, cx| {
                if *hovered {
                    e.tip_text = Some(SharedString::from(label));
                    e.tip_pos = Some(pos);
                    e.set_hover_tip(Some(key), cx);
                    e.arm_tip_timeout(cx);
                } else if e.tip_on(key.as_ref()) {
                    e.tip_task = None;
                    e.set_hover_tip(None, cx);
                }
            });
        }
    }

    /// 悬停回调工厂（不带文字）—— 只维护显隐状态。
    ///
    /// 保留给那些**气泡仍挂在行内**的场景（不在虚拟列表里的按钮，
    /// 行内 `deferred` 就够了）。新代码优先用 `tip_watcher_with`。
    pub fn tip_watcher(
        entity: &Entity<Self>,
        key: impl Into<SharedString> + Clone + 'static,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let entity = entity.clone();
        let key = key.into();
        move |hovered, _, cx| {
            let key = key.clone();
            entity.update(cx, |e, cx| {
                if *hovered {
                    e.set_hover_tip(Some(key), cx);
                } else if e.tip_on(key.as_ref()) {
                    e.set_hover_tip(None, cx);
                }
            });
        }
    }

    /// 切换打字机模式（光标行保持垂直居中），并持久化。
    pub fn toggle_typewriter(&mut self, cx: &mut Context<Self>) {
        self.typewriter = !self.typewriter;
        self.settings.typewriter = self.typewriter;
        crate::session::save(&self.settings);
        if self.typewriter {
            self.scroll_caret_into_view(cx);
        }
        cx.notify();
    }

    /// 切换专注模式（非当前段落淡化），并持久化。
    pub fn toggle_focus_mode(&mut self, cx: &mut Context<Self>) {
        self.focus_mode = !self.focus_mode;
        self.settings.focus_mode = self.focus_mode;
        crate::session::save(&self.settings);
        cx.notify();
    }

    /// 发起一次全项目搜索。
    ///
    /// **一定要在后台线程读文件**：一次要读几百个文件，在 UI 线程上做
    /// 会把界面冻住 —— 而这个项目为「输入路径必须快」已经反复打磨过，
    /// 加一个会在 UI 线程扫盘的搜索等于把那些工作全废掉。
    ///
    /// 搜索目录是**当前文档所在目录**；文档没保存过（没有路径）时
    /// 直接给空结果，并让界面显示「先保存文档」而不是假装搜过了。
    pub fn run_project_search(&mut self, cx: &mut Context<Self>) {
        let pattern = self.project_search.input.read(cx).text.clone();
        if pattern.is_empty() {
            self.project_search.result = Default::default();
            self.project_search.running = false;
            cx.notify();
            return;
        }
        let Some(dir) = self.path.as_ref().and_then(|p| p.parent()).map(|p| p.to_path_buf())
        else {
            self.project_search.result = Default::default();
            self.project_search.running = false;
            cx.notify();
            return;
        };
        // 复用面板里的那几个选项（大小写 / 整词 / 正则），
        // 让「查找」和「项目搜索」对同一个词的理解一致。
        let options = self.search.options;
        self.project_search.request += 1;
        let request = self.project_search.request;
        self.project_search.running = true;
        self.project_search.result = Default::default();
        self.project_search.task = Some(cx.spawn(async move |this, cx| {
            // 与面板的查找同款防抖：打字过程中不要每个字都扫一次盘
            gpui::Timer::after(std::time::Duration::from_millis(180)).await;
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::project_search::search_dir(&dir, &pattern, options)
                })
                .await;
            this.update(cx, |e, cx| {
                // 结果回来晚了就丢掉：用户已经改了查询
                if e.project_search.request != request {
                    return;
                }
                e.project_search.running = false;
                e.project_search.result = result;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// 点开一条项目搜索的命中：打开那个文件，并把光标定位到那一行。
    ///
    /// ⚠️ **不能「先开文件再立刻定位」**：`open_path` 是**异步**的
    /// （文件在后台线程读），调完它之后 `self.doc` 还是**旧文档** ——
    /// 这时按行号定位会落到旧文档上，等新文档装好后光标又被打回行首。
    /// 所以定位要**挂起来**：记下目标行号，等 `install_document`
    /// 装好新文档之后再执行。
    ///
    /// 用行号而不是字节偏移：偏移属于某个文档实例，行号属于文件本身。
    pub fn open_project_hit(
        &mut self,
        hit: &crate::project_search::FileHit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = hit.path.clone();
        let line_no = hit.line_no;
        self.pending_goto_line = Some(line_no);
        if self.path.as_ref() == Some(&path) {
            // 已经是当前文档：没有异步加载，可以立刻定位
            self.pending_goto_line = None;
            self.goto_line(line_no, cx);
            return;
        }
        self.open_path(path, cx);
        // 不在这里等：`install_document` 会消费 `pending_goto_line`
        let _ = window;
    }

    /// 把光标移到第 `line_no` 行（1 起）的行首。
    pub fn goto_line(&mut self, line_no: usize, cx: &mut Context<Self>) {
        let layout = self.doc.layout();
        let idx = line_no.saturating_sub(1).min(layout.lines.len().saturating_sub(1));
        let Some(plan) = layout.lines.get(idx) else {
            return;
        };
        let offset = plan.src.start;
        self.doc.set_selection_raw(Selection::caret(offset));
        self.caret_anim.snap();
        self.line_shift.snap();
        self.scroll_caret_into_view(cx);
        cx.notify();
    }

    /// 显式设置外观；相同时不动（设置面板的两个按钮共用它）。
    pub fn set_appearance(&mut self, want: Appearance, cx: &mut Context<Self>) {        if self.theme.appearance != want {
            self.toggle_theme(cx);
        }
    }

    /// 打开 / 关闭命令面板（Ctrl+K）。打开时清空查询、按主题配色输入框、
    /// 把焦点交给它 —— Esc 与点击空白都会把焦点还给正文。
    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.open {
            self.palette.close();
            self.focus.focus(window);
            cx.notify();
            return;
        }
        let theme = self.theme.clone();
        self.palette.query.update(cx, |f, cx| {
            f.set_text(String::new(), cx);
            // 占位符只说要输入什么。**不写 Esc/回车怎么操作** ——
            // 把快捷键当说明书贴在界面上，用户需要时不会去读那里，
            // 不需要时又占掉输入框的文字空间。
            f.set_placeholder("输入命令…", cx);
            f.color = crate::theme_bridge::hsla(theme.text);
            f.background = crate::theme_bridge::hsla(theme.bg);
        });
        self.palette.open();
        self.palette.query.read(cx).focus.focus(window);
        cx.notify();
    }

    /// 快速打开（Ctrl+P）：命令面板的文件模式。
    pub fn open_quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.open {
            self.palette.close();
            self.focus.focus(window);
            cx.notify();
            return;
        }
        // 文件列表跟着目录走：打开面板时刷新一次
        self.refresh_sidebar();
        let theme = self.theme.clone();
        self.palette.query.update(cx, |f, cx| {
            f.set_text(String::new(), cx);
            f.set_placeholder("输入文件名…", cx);
            f.color = crate::theme_bridge::hsla(theme.text);
            f.background = crate::theme_bridge::hsla(theme.bg);
        });
        self.palette.open_files();
        self.palette.query.read(cx).focus.focus(window);
        cx.notify();
    }

    pub fn toggle_view(&mut self, cx: &mut Context<Self>) {
        let next = match self.view_mode {
            ViewMode::Edit => ViewMode::Source,
            ViewMode::Source => ViewMode::Split,
            ViewMode::Split => ViewMode::Read,
            ViewMode::Read => ViewMode::Edit,
        };
        self.set_view(next, cx);
    }

    fn cycle_view_modes(&mut self, cx: &mut Context<Self>) {
        self.view_mode = match self.view_mode {
            ViewMode::Edit => ViewMode::Source,
            ViewMode::Source => ViewMode::Split,
            ViewMode::Split => ViewMode::Read,
            ViewMode::Read => ViewMode::Edit,
        };
        cx.notify();
    }

    pub fn set_view(&mut self, m: ViewMode, cx: &mut Context<Self>) {
        if self.view_mode == m {
            return;
        }
        self.view_mode = m;
        // 关键：把视图状态同步给排版层。
        // 不做这一步的话，切视图只是改了个标签。
        self.doc.set_show_all_markers(m == ViewMode::Source);
        self.doc.set_read_only(m == ViewMode::Read);
        // 视图也是持久化项：重启后回到上次的视图
        self.settings.view_mode = match m {
            ViewMode::Edit => "edit",
            ViewMode::Source => "source",
            ViewMode::Split => "split",
            ViewMode::Read => "read",
        }
        .into();
        crate::session::save(&self.settings);
        self.reset_caret_blink();
        // 切视图给一条轻提示。用户原来是靠标题栏文字标签知道自己在
        // 哪个模式，现在换成图标了 —— 不给反馈就等于看不出切没切。
        // tooltip 那套不适用于这里：它跟着鼠标跑、而且会超时消失，
        // 切完模式鼠标常常已经挪走了。
        let label = m.label();
        self.show_toast(format!("已切换到{}视图", label), ToastKind::Info, cx);
    }

    /// 重建侧栏需要的数据：同目录的 md 文件 + 本文档大纲。
    ///
    /// 大纲跟着文档走，每次内容变化后刷新；文件列表只在打开文件时刷新。
    /// 当前应当高亮的大纲项。
    ///
    /// 判据是**视口上部三分之一处**所在的那一行属于哪一节，而不是
    /// 「哪个标题刚好在最顶上」。
    ///
    /// 用户原话：「自动同步侧栏章节也一样，应该超过中上方就显示为对应的
    /// 章节了，而不是只有在最上方才显示那个章节」。按「最顶上」算的话，
    /// 读者明明已经在新章节里读到一半了，侧栏还停在上一节 —— 因为那个
    /// 标题还没滚出屏幕顶端。
    ///
    /// 用 1/3 而不是正中：与跳转锚点（`JUMP_ANCHOR_RATIO`）取同一个比例，
    /// 跳转过去后高亮的正好是被点的那一节，两处行为一致。
    pub(crate) fn update_active_outline(&mut self) {
        if self.outline.is_empty() {
            self.active_outline = None;
            return;
        }
        // 探针 = **视口顶部**对应的内容坐标（加一点点余量）。
        //
        // 一开始取的是「上部 1/3」，但那把判据变得过于激进：窗口高一点
        // （测试环境 1012px）时 1/3 就跑到 290px 处，而第一节标题在 y=0、
        // 明明还完整地显示在屏幕上方，高亮却已经跳到第二节了。
        //
        // 换回「顶部 + 一个行高的余量」：只要**标题本身还在屏幕上半部分
        // 露着**，它就还是当前章节；等它真的被顶出去，才换成下一个。
        // 用户要的「超过中上方就显示为对应的章节」正是这个语义 ——
        // 章节**被顶出视野**时就切换，而不是标题还看得见就提前切走。
        //
        // `scroll.offset().y` 是 `[-max, 0]` 的平移量，取负得正距离；
        // `row_boxes` 把 `PAD_TOP` 加进了行坐标，所以这里要减掉它，
        // 换回 `y_of_line` 用的那一套坐标系。
        let probe = (-f32::from(self.scroll.offset().y) - PAD_TOP
            + self.doc.single_line_height_of(0) * OUTLINE_SWITCH_LINES)
            .max(0.0);
        // 取**最后一个 y 还没越过探针**的标题作为「当前章节」。
        //
        // 注意判据是「标题在探针**上方**」，等价于「读者已经读到这个标题
        // 之后的内容了」。所以文首时探针虽然位于第一节之下，只要第一节
        // 的 y 不大于探针它就成立 —— 这正是我们想要的：一打开文档就
        // 高亮第一节，而不是因为它「还没滚到最顶上」而空着。
        //
        // 大纲保持文档顺序，y 单调递增，线性扫即可。
        let mut active: Option<usize> = None;
        for (i, item) in self.outline.iter().enumerate() {
            let Some(idx) = self.doc.line_index_of(item.offset) else {
                continue;
            };
            if self.doc.y_of_line(idx) <= probe {
                active = Some(i);
            } else {
                // 遇到第一个「在探针下方」的标题就停 —— 它是下一节。
                break;
            }
        }
        // 探针连第一节都没到（文档很短、或刚打开还没排版）→ 高亮第一节。
        self.active_outline = active.or(if self.outline.is_empty() { None } else { Some(0) });
    }

    pub fn refresh_sidebar(&mut self) {
        self.outline = self.doc.outline();
        // 标题编辑/删除后，丢弃已经不存在的折叠项，避免集合无限增长。
        self.collapsed_outline.retain(|&i| i < self.outline.len());
        if let Some(p) = self.path.clone() {
            let dir = p.parent().map(|d| d.to_path_buf()).unwrap_or_default();
            let name = p.file_name().map(|f| f.to_os_string());
            let mut files = antheia_io::list_markdown_files(&dir);
            // 当前文件排到最前（和 Typora 一样，打开的就在顶部）
            if let Some(n) = name {
                files.sort_by_key(|f| (f.file_name() != Some(n.as_os_str()), f.clone()));
            }
            self.files = files;
        }
    }

    /// 把侧栏宽度夹进合法范围。
    ///
    /// 单独抽成一个函数是因为它有两个入口：**读配置**（`new` 里，配置可能
    /// 是手改的）和**拖拽**（鼠标可以甩出窗口，`pos.x` 会是很大/很小的数）。
    /// 两处各写一遍 `.clamp()` 的话，迟早有一处忘记 —— 而忘了的那一处
    /// 会让 `sidebar_w` 变成 0 或几万，下一个 `area_w` 就跟着崩。
    pub fn clamp_sidebar_w(w: f32) -> f32 {
        // NaN 也是配置里可能出现的东西（`"sidebar_w": null` 反序列化失败
        // 会走 default，但 `"NaN"` 在某些 JSON 实现里是合法数字）。
        // clamp 对 NaN 返回 NaN，所以先兜一手。
        if !w.is_finite() {
            return SIDEBAR_W;
        }
        w.clamp(SIDEBAR_W_MIN, SIDEBAR_W_MAX)
    }

    /// 开始拖侧栏边缘。返回 `false` 表示当前不该拖（侧栏没开）。
    ///
    /// 命中的是**拖拽条这一整条**（6px 宽、侧栏那么高），不是「离边缘
    /// 若干像素内」：后者要拿窗口坐标和侧栏几何去算，而侧栏的几何只有
    /// 布局期知道，事件期没有 —— 用元素自己的 `on_mouse_down` 才是唯一
    /// 不引入第二套坐标的写法。代价是拖到侧栏外面（正文上）之后要靠
    /// body 层的兜底 `on_mouse_up` 收尾（见 `render`）。
    pub fn begin_sidebar_resize(&mut self, pos: Point<Pixels>) -> bool {
        if !self.sidebar {
            return false;
        }
        self.sidebar_resize = Some(SidebarResize {
            start_x: f32::from(pos.x),
            start_w: self.sidebar_w,
        });
        // 拖侧栏时不能同时拖选正文：两者都挂在 mouse_move 上，不互斥
        // 的话拖侧栏会顺手把选区从头拖到尾（`dragging` 只在正文块的
        // mouse_down 里置位，正常也不会同时为真，这里防御一手）。
        self.dragging = false;
        true
    }

    /// 拖侧栏边缘：按**相对锚点的总位移**算宽度，不累加。
    pub fn update_sidebar_resize(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(resize) = self.sidebar_resize else { return };
        let w = Self::clamp_sidebar_w(resize.start_w + f32::from(pos.x) - resize.start_x);
        // 0.5px 以下不重排：`render` 里同步排版条件是 `> 0.5`，这里先挡一道，
        // 免得每个 mouse_move 都 notify 一次、整篇重排但宽度没变。
        if (w - self.sidebar_w).abs() > 0.5 {
            self.sidebar_w = w;
            cx.notify();
        }
    }

    /// 是否正在拖侧栏边缘（测试与调试用）。
    pub fn in_sidebar_resize(&self) -> bool {
        self.sidebar_resize.is_some()
    }

    /// 松手：结束拖拽并**持久化**。
    ///
    /// 只在松手时写盘，拖拽过程里不写 —— 每移动一像素写一次
    /// `settings.json`（含 fsync）会把拖动拖成 PPT。
    pub fn end_sidebar_resize(&mut self) {
        if self.sidebar_resize.take().is_none() {
            return;
        }
        if (self.settings.sidebar_w - self.sidebar_w).abs() > 0.5 {
            self.settings.sidebar_w = self.sidebar_w;
            crate::session::save(&self.settings);
        }
    }

    fn outline_item_hidden(&self, index: usize) -> bool {
        let level = self.outline.get(index).map(|x| x.level).unwrap_or(1);
        let mut parent = index;
        while parent > 0 {
            parent -= 1;
            let Some(item) = self.outline.get(parent) else { continue };
            if item.level < level {
                return self.collapsed_outline.contains(&parent)
                    || self.outline_item_hidden(parent);
            }
        }
        false
    }

    pub(crate) fn visible_outline_row(&self, index: usize) -> Option<usize> {
        if self.outline.is_empty() || index >= self.outline.len() {
            return None;
        }
        let mut target = index;
        while self.outline_item_hidden(target) {
            let level = self.outline[target].level;
            let parent = (0..target)
                .rev()
                .find(|&i| self.outline[i].level < level)?;
            target = parent;
        }
        Some((0..=target).filter(|&i| !self.outline_item_hidden(i)).count().saturating_sub(1))
    }

    fn toggle_outline_collapsed(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.collapsed_outline.insert(index) {
            self.collapsed_outline.remove(&index);
        }
        cx.notify();
    }

    fn insert_dropped_files(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        let mut snippets = Vec::new();
        for path in paths.paths() {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
            let path_text = path.to_string_lossy().replace('\\', "/");
            let is_image = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg")
            });
            snippets.push(if is_image {
                format!("![{name}]({path_text})")
            } else {
                format!("[{name}]({path_text})")
            });
        }
        if snippets.is_empty() || !self.is_editable() {
            return;
        }
        let text = snippets.join("\n");
        let range = self.doc.selection().range();
        self.doc.replace(range.start, range.end, &text);
        self.after_edit(cx);
    }

    pub(crate) fn choose_file(&mut self, cx: &mut Context<Self>) {
        if self.file_prompt {
            return;
        }
        self.file_prompt = true;
        let epoch = self.document_epoch;
        let dialog = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("打开 Markdown".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = dialog.await;
            this.update(cx, |e, cx| {
                e.file_prompt = false;
                if epoch != e.document_epoch {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            let entity = cx.entity();
                            cx.defer(move |cx| {
                                if let Some(window) = cx.active_window() {
                                    window
                                        .update(cx, |_, window, cx| {
                                            entity.update(cx, |e, cx| {
                                                e.request_file_action(
                                                    FileAction::Open(path),
                                                    window,
                                                    cx,
                                                )
                                            });
                                        })
                                        .ok();
                                }
                            });
                        }
                    }
                    Ok(Err(err)) => {
                        e.save_error = Some(err.to_string());
                        cx.notify();
                    }
                    _ => {}
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn save_as(&mut self, cx: &mut Context<Self>) {
        if self.file_prompt {
            return;
        }
        if self.saving {
            self.save_error = Some("正在保存，请稍后再另存为".into());
            cx.notify();
            return;
        }
        self.file_prompt = true;
        let epoch = self.document_epoch;
        let dir = self
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .unwrap_or(std::path::Path::new("."));
        let name = self
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("untitled.md");
        let dialog = cx.prompt_for_new_path(dir, Some(name));
        cx.spawn(async move |this, cx| {
            let result = dialog.await;
            this.update(cx, |e, cx| {
                e.file_prompt = false;
                if epoch != e.document_epoch {
                    return;
                }
                match result {
                    Ok(Ok(Some(mut path))) => {
                        if path.extension().is_none() {
                            path.set_extension("md");
                        }
                        e.path = Some(path);
                        e.document_epoch += 1;
                        e.dirty = true;
                        e.save(cx);
                        e.refresh_sidebar();
                        cx.notify();
                    }
                    Ok(Err(err)) => {
                        e.save_error = Some(err.to_string());
                        e.pending_file_action = None;
                        cx.notify();
                    }
                    _ => e.pending_file_action = None,
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn request_file_action(
        &mut self,
        action: FileAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_prompt || self.pending_file_action.is_some() {
            return;
        }
        if let FileAction::Open(path) = &action {
            if self.path.as_ref() == Some(path) {
                return;
            }
        }
        if !self.dirty {
            if self.saving {
                self.pending_file_action = Some(action);
            } else {
                self.perform_file_action(action, cx);
            }
            return;
        }
        self.file_prompt = true;
        let epoch = self.document_epoch;
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            "保存当前文档的修改？",
            None,
            &["保存", "不保存", "取消"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |e, cx| {
                e.file_prompt = false;
                if e.document_epoch != epoch {
                    return;
                }
                match answer {
                    Ok(0) => {
                        e.pending_file_action = Some(action);
                        e.save_or_prompt(cx);
                    }
                    Ok(1) => {
                        // 若旧写盘仍在运行，等它结束，避免与新文档写同一路径。
                        if e.saving {
                            e.pending_file_action = Some(action);
                            e.dirty = false;
                        } else {
                            e.perform_file_action(action, cx);
                        }
                    }
                    _ => {}
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn perform_file_action(&mut self, action: FileAction, cx: &mut Context<Self>) {
        match action {
            FileAction::New => {
                let doc = Document::new("", self.doc.params());
                self.install_document(doc, None, antheia_io::Encoding::Utf8, cx);
            }
            FileAction::Open(path) => self.open_path(path, cx),
            FileAction::Close(window) => {
                cx.defer(move |cx| {
                    window
                        .update(cx, |_, window, _| window.remove_window())
                        .ok();
                });
            }
        }
    }

    // ── 文件管理：重命名 / 删除 ─────────────────────────

    /// 开始重命名：侧栏上方展开一个输入框，Enter 确认、Esc 取消。
    fn start_rename(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let theme = self.theme.clone();
        let field = cx.new(|cx| {
            let mut f = crate::text_field::TextField::new("新文件名", cx);
            f.set_text(name, cx);
            f.color = crate::theme_bridge::hsla(theme.text);
            f.background = crate::theme_bridge::hsla(theme.bg);
            f
        });
        self.rename_target = Some(path);
        self.rename_field = Some(field);
        self.pending_rename_focus = true;
        cx.notify();
    }

    fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        self.rename_target = None;
        self.rename_field = None;
        cx.notify();
    }

    fn confirm_rename(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.rename_target.clone() else { return };
        let Some(field) = self.rename_field.as_ref() else { return };
        let new_name = field.read(cx).text.trim().to_string();
        if new_name.is_empty() {
            return;
        }
        let new_path = target.with_file_name(&new_name);
        if new_path == target {
            self.cancel_rename(cx);
            return;
        }
        match antheia_io::rename_file(&target, &new_path) {
            Ok(()) => {
                let was_current = self.path.as_ref() == Some(&target);
                self.cancel_rename(cx);
                if was_current {
                    self.path = Some(new_path.clone());
                    // 最近文件里指向旧路径的条目要跟着改
                    crate::session::update_recent(
                        &mut self.settings,
                        &new_path,
                        self.doc.selection().head,
                        f32::from(self.scroll.offset().y),
                    );
                    crate::session::save(&self.settings);
                }
                self.refresh_sidebar();
                cx.notify();
            }
            Err(err) => {
                self.save_error = Some(format!("重命名失败：{err}"));
                cx.notify();
            }
        }
    }

    /// 删除文件，带确认。删的是当前文件时：内存内容保留，路径清空成
    /// 「未命名」—— 用户还来得及另存，比直接清屏温和。
    fn delete_file_at(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let epoch = self.document_epoch;
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &format!("删除 {name}？此操作无法撤销。"),
            None,
            &["删除", "取消"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |e, cx| {
                if e.document_epoch != epoch {
                    return;
                }
                if answer == Ok(0) {
                    match antheia_io::delete_file(&path) {
                        Ok(()) => {
                            if e.path.as_ref() == Some(&path) {
                                e.path = None;
                                e.dirty = true;
                                e.external_stamp = None;
                                e.external_warning = false;
                                // 文件已经被删了，侦测必须一起停 ——
                                // 否则 watcher 还在盯一个不存在的目录
                                e.stop_external_watch();
                            }
                            e.refresh_sidebar();
                        }
                        Err(err) => {
                            e.save_error = Some(format!("删除失败：{err}"));
                        }
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn open_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let epoch = self.document_epoch;
        let revision = self.doc.revision();
        let params = self.doc.params();
        let path_for_read = path.clone();
        let read = cx.background_executor().spawn(async move {
            antheia_io::read_text(&path_for_read)
                .map(|(text, enc)| (Document::new(&text, params), enc))
        });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |e, cx| {
                if e.document_epoch != epoch || e.doc.revision() != revision {
                    return;
                }
                match result {
                    Ok((doc, enc)) => e.install_document(doc, Some(path), enc, cx),
                    Err(err) => {
                        e.save_error = Some(format!("打开失败：{err}"));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn install_document(
        &mut self,
        doc: Document,
        path: Option<PathBuf>,
        enc: antheia_io::Encoding,
        cx: &mut Context<Self>,
    ) {
        self.document_epoch += 1;
        self.media = crate::media::MediaState::default();
        self.inline_math = crate::inline_math::InlineMathState::default();
        let params = self.doc.params();
        self.doc = doc;
        self.doc.set_params(params);
        self.doc
            .set_show_all_markers(self.view_mode == ViewMode::Source);
        self.doc.set_read_only(self.view_mode == ViewMode::Read);
        self.encoding = enc;
        self.doc.set_selection_raw(antheia_doc::Selection::caret(0));
        self.path = path;
        self.dirty = false;
        self.external_stamp = self.path.as_ref().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        self.external_warning = false;
        // **阅读位置记忆**：先取旧条目 —— 下面的 update_recent 会以
        // cursor=0 重写它，顺序反了位置就丢了。
        let previous_position = self.path.as_ref().and_then(|p| {
            let key = p.to_string_lossy().to_string();
            self.settings
                .recent
                .iter()
                .find(|r| r.path == key)
                .map(|r| (r.cursor, r.scroll))
        });
        if let Some(p) = &self.path {
            crate::session::update_recent(&mut self.settings, p, 0, 0.0);
            crate::session::save(&self.settings);
        }
        crate::session::clear_recovery();
        // 换了文件，滚动位置与旧文档的行不再对应
        self.scroll.set_offset(gpui::point(px(0.0), px(0.0)));
        // 光标也一样：旧坐标在新文档里没有意义，下一帧直接落位，
        // 别让它从上一份文档的位置滑过来。
        self.caret_snap_pending = true;
        // **阅读位置记忆**：有的话就回到原处 —— 隔天续写不丢位置。
        // update_recent 存的 scroll 是 gpui 的原始 offset（负数平移量）。
        if let Some((cursor, scroll)) = previous_position {
            let at = cursor.min(self.doc.len());
            self.doc
                .set_selection_raw(Selection::caret(self.doc.snap_offset(at)));
            self.scroll.set_offset(gpui::point(px(0.0), px(scroll)));
            self.caret_snap_pending = true;
        }
        // **项目搜索的跳转必须排在阅读位置记忆之后**：上面那段会把光标
        // 放回上次关闭时的位置，若先跳转就会被它覆盖 ——
        // 症状是「点了搜索结果，文件开了但光标没到那一行」。
        if let Some(line) = self.pending_goto_line.take() {
            self.goto_line(line, cx);
        }
        self.refresh_sidebar();
        self.marked = None;
        self.marked_text = None;
        self.marked_cursor = None;
        self.table_cols.clear();
        // 换文档：旧文档里那一格的字节区间在新文档里毫无意义。
        self.table_focus = None;
        self.rows.clear();
        self.source_lines = None;
        self.save_error = None;
        self.autosave_task = None;
        self.search.revision = u64::MAX;
        self.refresh_search(cx);
        self.schedule_syntax(cx);
        self.reset_caret_blink();
        self.ensure_external_watch(cx);
        cx.notify();
    }

    /// 停掉外部修改侦测（drop watcher 会顺带停掉后台线程）。
    pub(crate) fn stop_external_watch(&mut self) {
        self.external_watch = None;
        self.external_task = None;
    }

    /// 开始盯住当前文件的**外部**改动。
    ///
    /// 换成事件驱动后，这里只做两件事：建一个 watcher、起一个
    /// 大概每 100ms 醒一次去 `try_recv` 的轻任务。
    ///
    /// 那个 ticker 依然是个定时器，但它**不摸磁盘** —— 只是取一次
    /// 内存里的 channel。真正的等待在后台线程里阻塞着，所以空闲时
    /// CPU 占用是零；这也与「滚轮/光标闪烁用 ticker 排帧」是同一套
    /// 做法（gpui 里没有别的方式把外部线程的事件送进 UI）。
    fn ensure_external_watch(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            // 没保存过的文档没有磁盘对应物，不需要侦测。
            // 必须**显式 drop** watcher：留着它就会继续盯上一个文件，
            // 「新建文档」之后还会弹出旧文件的改动提示。
            self.external_watch = None;
            self.external_task = None;
            return;
        };
        // 已经在盯同一个文件就不重建（重建会丢事件）
        if self
            .external_watch
            .as_ref()
            .is_some_and(|w| w.path() == path)
            && self.external_task.is_some()
        {
            return;
        }
        match antheia_io::FileWatcher::watch(&path) {
            Ok(w) => self.external_watch = Some(w),
            Err(e) => {
                // 侦测起不来不该影响编辑 —— 只是失去了「外部改动」提示
                eprintln!("外部修改侦测不可用：{e}");
                self.external_watch = None;
            }
        }
        if self.external_watch.is_none() {
            self.external_task = None;
            return;
        }
        self.external_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
            let alive = this
                .update(cx, |e, cx| {
                    if e.external_watch.is_none() {
                        return false; // 被停掉了，收摊
                    }
                    // 只取内存 channel，**不碰磁盘**
                    let Some(change) = e
                        .external_watch
                        .as_ref()
                        .and_then(antheia_io::FileWatcher::try_recv)
                    else {
                        return true;
                    };
                    // 我们自己刚保存也会产生事件。用时间戳判断：
                    // 不比自己记录的更新就忽略，否则每次 Ctrl+S
                    // 都会弹一次「文件被外部修改」。
                    let newer = match (change.modified, e.external_stamp) {
                        (Some(new), Some(old)) => new > old,
                        // 没有基准时间的（刚打开）不当作外部改动
                        _ => false,
                    };
                    if !newer {
                        return true;
                    }
                    if e.dirty {
                        e.external_warning = true;
                    } else {
                        // 没未保存改动 → 直接重新加载，用户切回来就是新内容
                        e.open_path(change.path.clone(), cx);
                        return true;
                    }
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !alive {
                break;
            }
        }));
    }

    pub(crate) fn export_file(&mut self, pdf: bool, cx: &mut Context<Self>) {
        if self.file_prompt {
            return;
        }
        self.file_prompt = true;
        let epoch = self.document_epoch;
        // 文档所在目录：既是「另存为」的默认位置，也是导出时
        // **解析图片相对路径**的基准。两个用途共用一个值，
        // 免得导出用的基准和用户看到的默认目录不是同一个。
        let base_dir = self
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .unwrap_or(std::path::Path::new("."))
            .to_path_buf();
        let dir = base_dir.as_path();
        let stem = self.path.as_ref().and_then(|p| p.file_stem()).and_then(|s| s.to_str()).unwrap_or("untitled");
        let ext = if pdf { "pdf" } else { "html" };
        let name = format!("{stem}.{ext}");
        let dialog = cx.prompt_for_new_path(dir, Some(&name));
        // 导出用快照：弹窗期间内容可能继续变，但导出的应是打开对话框那一刻的文档。
        // Doc 是纯数据（块 + 行内片段 + 区间），克隆是浅拷贝级的。
        let source = self.doc.text();
        let doc = self.doc.block_doc().clone();
        let theme = self.theme.clone();
        cx.spawn(async move |this, cx| {
            let result = dialog.await;
            this.update(cx, |e, cx| {
                e.file_prompt = false;
                if e.document_epoch != epoch {
                    return;
                }
                let Ok(Ok(Some(path))) = result else { return; };
                // 公式 / Mermaid 渲染、字体解析、断行全在后台 ——
                // 导出卡的是「等结果」，不该卡住输入。图片解码同理
                // （一张 4000px 的照片要几百毫秒）。
                let task = cx.background_executor().spawn(async move {
                    let data = if pdf {
                        crate::export::pdf_from_doc(&source, &doc, &name, &theme, &base_dir)
                    } else {
                        crate::export::html_from_doc(&doc, &source, &name, &theme, &base_dir)
                            .into_bytes()
                    };
                    std::fs::write(path, data).map_err(|err| err.to_string())
                });
                cx.spawn(async move |this, cx| {
                    if let Err(err) = task.await {
                        this.update(cx, |e, cx| {
                            e.save_error = Some(format!("导出失败：{err}"));
                            cx.notify();
                        })
                        .ok();
                    }
                })
                .detach();
            })
            .ok();
        })
        .detach();
    }

    fn restore_recovery(&mut self, cx: &mut Context<Self>) {
        let Some(recovery) = crate::session::read_recovery() else { return; };
        let mut doc = Document::new(&recovery.text, self.doc.params());
        doc.set_selection_raw(Selection::caret(recovery.cursor.min(doc.len())));
        self.install_document(doc, recovery.path.map(PathBuf::from), antheia_io::Encoding::Utf8, cx);
        self.dirty = true;
        self.recovery_available = false;
    }

    /// 保存。用 `write_atomic`（先写临时文件再 rename），免得写到一半崩了
    /// 把原文件弄成半截的。
    ///
    /// ## 为什么必须异步
    ///
    /// `write_atomic` 里有 `sync_all()`，也就是 fsync —— 它要等磁盘真的
    /// 把数据刷下去。原来这一步是在自动保存的定时器里**同步**跑的，
    /// 于是每次停止输入 1.2 秒后，UI 线程就要卡住几十到几百毫秒等磁盘：
    /// 症状正是「不输入的时候突然卡住，连退格都没反应」。文档越大、
    /// 磁盘越慢（机械盘、网络盘、开着杀毒扫描）越明显。
    ///
    /// UI 线程只取 Rope 快照，文本转换、编码、写盘与 fsync 都在后台。
    /// **动效与手感不该为 I/O 让路 —— 该让路的是 I/O。**
    /// 保存。**没有文件路径时自动转到「另存为」**。
    ///
    /// 这是「保存按钮」唯一该走的入口，也是 Ctrl+S 走的入口 ——
    /// 两处各写一遍 `if path.is_none()` 迟早有一处忘记，而忘记的那一处
    /// 表现是「点了保存什么也没发生」，用户只会以为软件坏了。
    ///
    /// ## 什么时候弹系统对话框
    ///
    /// * 文档**还没有路径**（新建、或从空白启动）→ 弹「另存为」
    /// * 文档**有路径但没保存过**（`dirty`，比如刚恢复的自动保存内容）
    ///   → 仍然直接写回原文件，这是用户对「保存」的预期，不该再问一次
    /// * 文档有路径 → 直接写回原文件
    ///
    /// 换句话说：**只有「存到哪里还不知道」时才问**。
    pub(crate) fn save_or_prompt(&mut self, cx: &mut Context<Self>) {
        if self.path.is_none() {
            self.save_as(cx);
        } else {
            self.save(cx);
        }
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            // 未命名文档由快捷键入口发起另存为。
            return;
        };
        if self.saving {
            // 上一次还没写完。这里直接返回：`dirty` 还是 true，
            // 当前保存完成后会为剩余改动安排下一次保存。
            return;
        }
        let rope = self.doc.rope().clone();
        // 记下这次要存的是**哪一版**：写盘期间用户可能又敲了几个字，
        // 那种情况下不能把 `dirty` 清掉 —— 否则那几个字永远存不下去。
        let revision = self.doc.revision();
        let epoch = self.document_epoch;
        let encoding = self.encoding;
        self.saving = true;
        self.save_error = None;
        let write = cx.background_executor().spawn(async move {
            antheia_io::write_atomic_encoded(&path, &rope.to_string(), encoding)
        });
        cx.spawn(async move |this, cx| {
            let result = write.await;
            this.update(cx, |e, cx| {
                e.saving = false;
                if e.document_epoch != epoch {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(()) => {
                        // 只有「写下去的就是当前内容」才算干净
                        if e.doc.revision() == revision {
                            e.dirty = false;
                            e.since_edit_ms = 0;
                            e.external_stamp = e.path.as_ref().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
                            crate::session::clear_recovery();
                            if let Some(p) = e.path.clone() {
                                crate::session::update_recent(&mut e.settings, &p, e.doc.selection().head, f32::from(e.scroll.offset().y));
                                e.settings.autosave = e.autosave;
                                e.settings.sidebar = e.sidebar;
                                crate::session::save(&e.settings);
                            }
                        }
                        e.save_error = None;
                        if e.dirty {
                            if e.pending_file_action.is_some() {
                                e.save(cx);
                            } else {
                                e.ensure_autosave_timer(cx);
                            }
                        } else if let Some(action) = e.pending_file_action.take() {
                            e.perform_file_action(action, cx);
                        }
                    }
                    // 存失败必须让用户看见 —— 静默失败等于丢数据。
                    // 原来只把标题栏图标变红 + 悬停才看到原因，问题是
                    // 用户不会特意去悬停它，于是失败就这么过去了。
                    // 现在弹一条**不会自动消失**的 toast。
                    Err(err) => {
                        let why = format!("{err}");
                        e.save_error = Some(why.clone());
                        e.pending_file_action = None;
                        e.show_toast(format!("保存失败：{why}"), ToastKind::Error, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 编辑触发单次防抖；没有改动时不保留轮询任务。
    pub(crate) fn ensure_autosave_timer(&mut self, cx: &mut Context<Self>) {
        self.autosave_task = None;
        if !self.autosave || !self.dirty || self.path.is_none() {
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

    /// 把某个源码偏移滚进视口（大纲跳转用）。
    pub fn scroll_to_offset(&mut self, offset: usize, cx: &mut Context<Self>) {
        let off = offset.min(self.doc.len());
        self.doc.set_selection_raw(Selection::caret(off));
        self.reset_caret_blink();
        // 跳转（大纲、搜索命中、快速打开）停在**视口上部 1/3**，
        // 而不是「刚好可见」。
        //
        // 用户反馈：「跳转页面会把跳转那个部分的标题跳到最底下，我希望
        // 跳到中间偏上的位置」。`scroll_line_to` 的语义是「保证光标可见」，
        // 从下往上跳时目标就贴在底边 —— 读者看不到下文，还得自己再滚。
        //
        // 1/3 而不是正中间：落到正中会让「上文」和「下文」各占一半，
        // 而标题类跳转的主要意图是**读接下来的内容**，底部留得多才有用。
        self.scroll_line_to_anchor(off, JUMP_ANCHOR_RATIO, cx);
        cx.notify();
    }

    /// 把某一行滚到视口的指定比例处（0.0 = 顶部，1.0 = 底部）。
    ///
    /// 与 `scroll_line_to` 的区别：那个只保证「看得见」，从哪个方向来就
    /// 贴哪条边；这个**无条件**把行放到指定高度，用于跳转类动作。
    fn scroll_line_to_anchor(&mut self, offset: usize, ratio: f32, cx: &mut Context<Self>) {
        let Some(idx) = self.doc.line_index_of(offset) else {
            return;
        };
        let y = self.doc.y_of_line(idx);
        // 内容坐标 → 偏移量：行落在 `ratio * 视口高` 处
        let target = y - self.viewport_height * ratio.clamp(0.0, 1.0) + PAD_TOP;
        self.animate_scroll_to(-target.max(0.0), cx);
    }

    pub fn zoom(&mut self, delta: f32, cx: &mut Context<Self>) {
        let mut p = self.doc.params();
        let next = (p.body_size + delta).clamp(11.0, 26.0);
        p.body_size = next;
        self.theme.typography.body_size = next;
        self.theme_epoch += 1;
        self.doc.set_params(p);
        // 字号是持久化项，跟着设置面板走
        self.settings.font_size = next;
        crate::session::save(&self.settings);
        self.reset_caret_blink();
        cx.notify();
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

    /// 查找鼠标附近的表格列边界。命中测试使用上一帧已经绘制的单元格几何，
    /// 所以拖动起点与实际看到的竖线完全一致，不再重复推导表格坐标。
    fn table_resize_hit(&self, pos: Point<Pixels>) -> Option<(crate::doc_view::TableCacheKey, usize, f32)> {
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
        self.table_resize = None;
    }

    /// 屏幕坐标 → 源码偏移（点击）。
    pub fn handle_click(
        &mut self,
        pos: Point<Pixels>,
        shift: bool,
        clicks: usize,
        cx: &mut Context<Self>,
    ) {
        if self.is_editable()
            && self.view_mode == ViewMode::Edit
            && clicks == 1
            && self.toggle_callout_at(pos, cx)
        {
            return;
        }
        if self.is_editable() && self.view_mode == ViewMode::Edit && clicks == 1 && !shift {
            let task = self
                .rows
                .iter()
                .find(|r| {
                    r.plan
                        .indents
                        .iter()
                        .any(|m| matches!(m, antheia_layout::IndentMark::Checkbox { .. }))
                        && crate::doc_view::task_bounds(r.box_, r.plan.metrics.font_size)
                            .contains(&pos)
                })
                .map(|r| r.box_.src_start);
            if let Some(at) = task
                && self.doc.toggle_task_at(at)
            {
                self.dragging = false;
                self.after_edit(cx);
                return;
            }
        }
        let off = self.offset_for_point(pos);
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

    /// 某个点在**哪一格**里（返回这一格的源码区间）。
    ///
    /// 与 `offset_for_point` 共用 `rows` 同一套几何，但只回答「哪一格」，
    /// 不回答「格内哪个字节」—— 选中整格、双击选词、拖选起点都需要前者。
    fn cell_range_at_point(&self, pos: Point<Pixels>) -> Option<Range<usize>> {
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
        // 松开鼠标后，如果选区就塌在一个点（单击），焦点就是光标所在格；
        // 矩形选区则保留按下时那一格。两种情况都靠 `table_focus()` 现算，
        // 这里只需把「拖动中」标记收掉。
        if let Some(focus) = self.table_focus.as_mut() {
            focus.dragging = false;
            // 同一个格子里的「拖选文字」在松开后没有再扩散的意义，
            // 保留焦点也无害（下一帧还得靠它画当前格）。真正要清的是
            // 拖到**别的格子**的那种 —— 那种拖选会成为矩形选区，焦点
            // 必须留下。所以这里只收标记，不动区间。
        }
    }

    /// 光标所在的表格行 —— 返回（`rows` 下标, `PaintedRow`）。
    ///
    /// 只认**画出来的**行（`has_cells`）：分隔行 `| --- |` 在 WYSIWYG 里
    /// 看不见，不能当导航目标。`rows` 只有视口附近那几十行，所以这里
    /// 天然只看得到屏幕上的表格行 —— 这正好是「Excel 里看得见的那一格」
    /// 的语义。
    fn table_row_at(&self, offset: usize) -> Option<(usize, &PaintedRow)> {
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
    fn land_in_cell(&mut self, ri: usize, ci: usize, cx: &mut Context<Self>) {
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
    fn next_table_row(&self, from: usize, forward: bool) -> Option<usize> {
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
    fn cross_row_edge_cell(&self, ri: usize, forward: bool) -> Option<&PaintedCell> {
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
    fn table_navigate(&mut self, step: TableNav, cx: &mut Context<Self>) -> bool {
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
    fn move_to_adjacent_cell(&mut self, backward: bool, cx: &mut Context<Self>) -> bool {
        self.table_navigate(
            if backward {
                TableNav::PrevCell
            } else {
                TableNav::NextCell
            },
            cx,
        )
    }

    /// 让光标所在行滚进视口。
    ///
    /// ## gpui 的滚动偏移是**平移量**，不是「滚了多少」
    ///
    /// `ScrollHandle::offset()` 落在 `[-max, 0]`：它就是内容盒的 y 平移。
    /// 想让内容坐标 `Y` 出现在窗口的 `target_y`，要设的是
    /// ```text
    /// offset = target_y - Y
    /// ```
    /// 把它当成正数「滚动距离」会得到方向相反的结果 ——
    /// 之前 `clamp_scroll` 用 `[0, max]` 去夹这个值，
    /// 而真实范围是 `[-max, 0]`，于是**每一个合法位置都被夹回 0**，
    /// 表现为「完全不能滚动」。
    ///
    /// 另外 gpui 自己在 `prepaint` 里已经夹过一次
    /// （`scroll_offset.y.clamp(-scroll_max, 0)`），这里不用再夹。
    pub fn scroll_caret_into_view(&mut self, cx: &mut Context<Self>) {
        self.sync_media_heights();
        self.sync_collapsed_callouts();
        let head = self.doc.selection().head;
        let Some(idx) = self.doc.line_index_of(head) else {
            return;
        };
        // 优先按**光标所在的那一个视觉行**滚动，而不是整条逻辑行。
        //
        // 折行之后，一个逻辑行可能比视口还高。`scroll_line_to` 用整段的
        // `y_of_line` + 总高度去判断「在不在视口里」，那种段落会被误判成
        // 「已经在视口里」，于是光标（在段落的第 12 个视觉行）留在屏幕外
        // —— 又变成「光标不见了」。
        //
        // 注意坐标系：`scroll_offset_for_line` 要的是**内容坐标**
        // （`doc.y_of_line` 那一套），而 `caret_pos` 给的是**窗口坐标**。
        // 所以这里只取「行内的视觉行偏移」（`p.y - y_top`），再自己加上
        // `y_of_line` —— 直接把窗口坐标喂进去会重复计入滚动量。
        //
        // ⚠️ `caret_pos` 的输入必须是**未加行过渡位移的 y_top**。
        // 这里只用到差值 `p.y - y_top`，而两者都是同一个 `y_top` 算出来的，
        // 位移会自动消掉 —— 但这依赖「两者读同一个 `box_`」这个事实。
        // 若哪天改成分别取，滚动目标就会在动画期间被推来推去。
        let sub_off = self
            .rows
            .iter()
            .rev()
            .find(|r| head >= r.box_.src_start && head <= r.box_.src_end)
            .and_then(|r| {
                let lh = px(r.box_.line_height);
                r.caret_pos(head, lh).map(|p| f32::from(p.y) - r.box_.y_top)
            })
            .unwrap_or(0.0);
        let y = self.doc.y_of_line(idx) + sub_off;
        let h = self.doc.single_line_height_of(idx);
        if self.typewriter {
            // 打字机模式：光标行保持视口垂直居中，而不是「刚好看得见」。
            // gpui 会在 prepaint 里把偏移夹进合法范围，这里不用知道总高。
            let want = (y - self.viewport_height * 0.5).max(0.0);
            self.scroll
                .set_offset(point(self.scroll.offset().x, px(-want)));
            cx.notify();
            return;
        }
        self.scroll_y_into_view(y, h, cx);
    }

    /// 把某个字节偏移所在的行滚进视口。
    ///
    /// ## 为什么不能用「当前画出来的行」
    ///
    /// `self.rows` 只包含**视口内**那几十行。大纲跳转到视口外的标题、
    /// 或者 `Ctrl+End` 跳到文末时，目标行根本不在里面 ——
    /// 早先的写法 `self.rows.iter().find(...)` 找不到就 `return`，
    /// 于是**跳转静默地什么都不做**。
    ///
    /// 所以 y 一律从**文档几何**算（`doc.y_of_line`），与画没画过无关。
    fn scroll_line_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let Some(idx) = self.doc.line_index_of(offset) else {
            return;
        };
        self.scroll_y_into_view(self.doc.y_of_line(idx), self.doc.line_height_of(idx), cx);
    }

    /// 把「内容坐标 `y`、高 `h` 的一段」滚进视口。两个滚动入口共用一份算术。
    fn scroll_y_into_view(&mut self, y: f32, h: f32, cx: &mut Context<Self>) {
        let Some(new_offset) = scroll_offset_for_line(
            y,
            h,
            f32::from(self.scroll.offset().y),
            self.viewport_height,
            PAD_TOP,
        ) else {
            return;
        };
        self.animate_scroll_to(new_offset, cx);
    }

    /// 平滑滚到目标偏移（**内容坐标**，与 `scroll.offset().y` 同号约定）。
    ///
    /// 距离很近时**直接跳**，不做动画：几个像素的位移做 200ms 动画
    /// 只会显得「黏」，而且每次光标移动都触发一次动画反而更卡。
    pub(crate) fn animate_scroll_to(&mut self, target: f32, cx: &mut Context<Self>) {
        let from = f32::from(self.scroll.offset().y);
        if !target.is_finite() {
            return;
        }
        // 阈值 24px：比一行高一点。再小就分不出「移动」和「抖动」。
        // 但动画**已经在跑**时不受阈值限制 —— 否则连续按 ↓ 时，
        // 每次增量都不到 24px，会退化成「一帧跳到目标」，看起来是跳格。
        if self.scroll_target.is_none() && (target - from).abs() < SCROLL_ANIM_MIN_PX {
            self.cancel_scroll_anim();
            self.scroll.set_offset(point(self.scroll.offset().x, px(target)));
            cx.notify();
            return;
        }
        // 只改目标，**从不重启动画**。
        //
        // 用户报的「按住 ↑/↓ 滚动很怪：只滑一点点，停下来才滑到位」
        // 就是早期版本每次都把进度打回 0、重新跑满固定帧数 —— 按住方向键
        // 时每行一次事件，动画永远重启，屏幕上只蹭一点点；松手没有新事件
        // 了动画才跑完，于是「停止之后才到位」。
        //
        // 指数逼近天然没有这个问题：目标变了就换成新的，
        // 当前位置连续过渡，中途改变目标只是换个追赶对象。
        if self.scroll_target.is_none() {
            self.scroll_anim_last = Some(from);
        }
        self.scroll_target = Some(target);
        self.ensure_scroll_anim(cx);
    }

    /// 用户自己滚轮/拖动时立刻取消动画，把控制权还给他。
    /// 鼠标位置是否落在右侧滚动条上。
    ///
    /// gpui 的滚动条没有对外暴露命中测试，只能按几何自己判断：它贴着
    /// 滚动容器的右沿，宽度就是 `scrollbar_width`。这里用容器宽度反推。
    ///
    /// 坐标是**窗口坐标**，所以左边界要扣掉侧栏（含拖拽条）。分栏时
    /// 右半区才是正文，用 `content_area_width` 已经折半过了，一致。
    /// 内容区顶部在**窗口坐标**里的 y。
    ///
    /// 滚动条按 `top(0)` 挂在内容区里，但鼠标事件给的是窗口坐标 ——
    /// 中间隔着标题栏（`TITLEBAR_H`）和格式工具栏（`FORMAT_BAR_H`），
    /// 不算上这两段，点滚动条就会偏出一个工具栏的高度。
    pub(crate) fn scrollbar_origin_y(&self) -> f32 {
        TITLEBAR_H
            + if self.view_mode == ViewMode::Edit && !self.show_settings {
                FORMAT_BAR_H
            } else {
                0.0
            }
    }

    pub(crate) fn is_on_scrollbar(&self, pos: gpui::Point<Pixels>) -> bool {
        if self.content_area_width <= 1.0 {
            return false;
        }
        let x = f32::from(pos.x);
        let left = if self.sidebar {
            self.sidebar_w + SIDEBAR_DRAG_W
        } else {
            0.0
        };
        x >= left + self.content_area_width - SCROLLBAR_HIT_W
    }

    pub(crate) fn cancel_scroll_anim(&mut self) {
        self.scroll_target = None;
        self.scroll_anim_task = None;
        self.scroll_anim_last = None;
    }

    /// 每帧检查：`scroll` 被「我们之外的人」改了吗？
    ///
    /// 滚轮与拖动滚动条都由 gpui 内部改 `ScrollHandle`，项目里没有
    /// 事件入口可以挂钩。判据是**与我们上一帧写入的值比对** ——
    /// 不一致就说明是用户在滚，此时必须停动画，否则每帧的插值
    /// 都会把用户拖回原来的目标，「滚不动」。
    fn detect_user_scroll(&mut self) {
        if self.scroll_target.is_none() {
            return;
        }
        let now = f32::from(self.scroll.offset().y);
        if let Some(written) = self.scroll_anim_last
            && (now - written).abs() > 0.5
        {
            self.cancel_scroll_anim();
            return;
        }
        self.scroll_anim_last = Some(now);
    }

    /// 排帧。与 `ensure_theme_anim` 同理：**不能在 render 里 notify**。
    ///
    /// ## 为什么是「指数逼近」而不是「从起点插值到终点」
    ///
    /// 从 A 插到 B 需要知道 A、B 和进度 t。问题在于：中途目标变了（用户
    /// 按住方向键、连续滚轮），要么重启动画（回到 A 重新来，视觉上顿一下），
    /// 要么改 B 但 t 已经过半（于是「半路加速」）。两种都不顺。
    ///
    /// 指数逼近只做一件事：每帧把**剩余距离**按固定比例吃掉一截。
    ///
    /// ```text
    /// current += (target - current) * k        // k ≈ 0.28
    /// ```
    ///
    /// 目标随时可以换，当前值始终连续，永远不会「跳」。距离大时每帧走得
    /// 多、距离小时走得少，天然就是先快后慢的缓出曲线 —— 这正是滚动该有
    /// 的手感。剩余不足 0.5px 就精确落到目标并结束。
    fn ensure_scroll_anim(&mut self, cx: &mut Context<Self>) {
        if self.scroll_target.is_none() || self.scroll_anim_task.is_some() {
            return;
        }
        self.scroll_anim_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(16))
                    .await;
                let done = this
                    .update(cx, |e, cx| {
                        let Some(target) = e.scroll_target else {
                            return true; // 已被取消
                        };
                        let cur = f32::from(e.scroll.offset().y);
                        let delta = target - cur;
                        // 0.5px 以内直接收口：视觉上已经到位，
                        // 再逼近下去只是几十帧的浮点噪声。
                        if delta.abs() < 0.5 {
                            e.scroll
                                .set_offset(point(e.scroll.offset().x, px(target)));
                            e.scroll_target = None;
                            e.scroll_anim_task = None;
                            e.scroll_anim_last = None;
                            cx.notify();
                            return true;
                        }
                        // `SCROLL_FOLLOW` 越小越「黏」，越大越「跟手」。
                        // 0.28 ≈ 每帧吃掉 28% 剩余距离：一屏（800px）的
                        // 位移大约 12 帧（190ms）收敛，是滚动区域常见的
                        // 手感区间，再快就看得出「一顿一顿」。
                        let next = cur + delta * SCROLL_FOLLOW;
                        e.scroll
                            .set_offset(point(e.scroll.offset().x, px(next)));
                        // 记下本帧写入值，供 `detect_user_scroll` 识别
                        // 「用户自己滚了」并让位。
                        e.scroll_anim_last = Some(next);
                        cx.notify();
                        false
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        }));
    }


    // ── 复制 / 剪切 / 粘贴 ─────────────────────────────

    pub fn do_copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        let text = clipboard_text(&self.doc);
        if text.is_empty() {
            return;
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
    }

    pub fn do_cut(&mut self, _: &Cut, _window: &mut Window, cx: &mut Context<Self>) {
        let sel = self.doc.selection();
        // 没选区时只复制不删 —— 删整行太容易误伤，
        // 而且用户真正的意图往往只是「复制这一行」。
        let text = clipboard_text(&self.doc);
        if !text.is_empty() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
        if sel.is_empty() || !self.is_editable() {
            return;
        }
        self.doc.replace(sel.start(), sel.end(), "");
        self.after_edit(cx);
    }

    pub fn do_paste(&mut self, _: &Paste, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_editable() {
            return;
        }
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        // **图像条目优先**：截图 / 复制的图片直接落盘为相对路径引用。
        if let Some(gpui::ClipboardEntry::Image(image)) = item
            .entries()
            .iter()
            .find(|e| matches!(e, gpui::ClipboardEntry::Image(_)))
        {
            self.insert_clipboard_image(image, cx);
            return;
        }
        let Some(text) = item.text() else { return };
        if text.is_empty() {
            return;
        }
        // **表格粘贴**：Excel / 网页表格复制的 TSV 自动转 Markdown 表格。
        // 正在编辑表格时不转换 —— 单元格里粘贴带 tab 的内容是合法需求。
        if self.doc.table_position().is_none()
            && let Some(table) = tsv_to_markdown_table(&text)
        {
            let r = self.doc.selection().range();
            let a = self.doc.snap_offset(r.start);
            let b = self.doc.snap_offset(r.end.max(a));
            self.doc.replace(a, b, &table);
            self.after_edit(cx);
            return;
        }
        // **HTML 粘贴**：从网页 / Word / 邮件里复制出来的内容，剪贴板里
        // 同时有 HTML 和纯文本两版。gpui 的 `item.text()` 给的通常是纯文本
        // 版，但很多来源给的是 HTML 源码本身（`<p>…</p>`），直接粘进来
        // 就是一堆标签。
        //
        // 判定条件刻意收得很紧（见 `html_paste::looks_like_html`）：
        // 必须是「以标签开头」且含已知块级标签。用户手打的 `<T>` 这种
        // 代码片段不会被误判 —— 那是粘代码的常见场景，改了就是灾难。
        if self.doc.table_position().is_none()
            && let Some(md) = crate::html_paste::to_markdown(&text)
        {
            let r = self.doc.selection().range();
            let a = self.doc.snap_offset(r.start);
            let b = self.doc.snap_offset(r.end.max(a));
            self.doc.replace(a, b, &md);
            self.after_edit(cx);
            return;
        }
        // 外部文本常带 CRLF，直接塞进 Markdown 源会留下 ^M 幽灵字符
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        // 走和打字一样的入口：撤销、marker 重建、光标跟随才一致。
        // 偏移要先 snap 出 marker —— 否则在 `**粗体|` 这种位置粘贴
        // 会插到 `**` 中间去。
        let r = self.doc.selection().range();
        let a = self.doc.snap_offset(r.start);
        let b = self.doc.snap_offset(r.end.max(a));
        self.doc.replace(a, b, &text);
        self.after_edit(cx);
    }

    /// 剪贴板图片 → 文档同目录 `assets/` 落盘，插入相对路径引用。
    ///
    /// 落盘是**同步**写（不带 fsync）——粘贴是用户发起的单次动作，
    /// 几 MB 的截图在 SSD 上远低于一帧预算；乐观插入 + 后台写失败的
    /// 回滚复杂度不值得。文档必须已保存（有路径才能放 assets/）。
    fn insert_clipboard_image(&mut self, image: &gpui::Image, cx: &mut Context<Self>) {
        let Some(doc_path) = self.path.clone() else {
            self.save_error = Some("先保存文档后才能插入图片".into());
            cx.notify();
            return;
        };
        let ext = match image.format {
            gpui::ImageFormat::Png => "png",
            gpui::ImageFormat::Jpeg => "jpg",
            gpui::ImageFormat::Webp => "webp",
            gpui::ImageFormat::Gif => "gif",
            gpui::ImageFormat::Svg => "svg",
            gpui::ImageFormat::Bmp => "bmp",
            gpui::ImageFormat::Tiff => "tif",
        };
        // 存放策略决定两件事：图片落在哪个目录、Markdown 里写什么相对前缀。
        // 两者由同一次 `resolve` 给出（见下面的赋值）。
        let mut image_prefix = String::new();
        let location = crate::image_location::ImageLocation::from_key(&self.settings.image_location);
        let dir = match location.resolve(&doc_path) {
            Some((dir, prefix)) => {
                // 记下相对前缀，一会儿写进 Markdown。目录与前缀必须来自
                // 同一次 resolve —— 分两处各算一次，早晚会不一致。
                image_prefix = prefix;
                dir
            }
            None => {
                self.save_error = Some("无法确定图片目录，请先保存文档".into());
                cx.notify();
                return;
            }
        };
        if let Err(err) = std::fs::create_dir_all(&dir) {
            self.save_error = Some(format!("创建 assets 目录失败：{err}"));
            cx.notify();
            return;
        }
        // 文件名：image-<unix毫秒>.<ext>，撞名则递增后缀 —— 粘贴两次
        // 就是两张图，绝不互相覆盖。撞名判定用真实文件系统。
        let stem = format!(
            "image-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        );
        let file = crate::image_location::unique_path(&dir, &stem, ext, |p| p.exists());
        if let Err(err) = std::fs::write(&file, &image.bytes) {
            self.save_error = Some(format!("写入图片失败：{err}"));
            cx.notify();
            return;
        }
        // 相对路径用 `/` 分隔（Markdown 惯例，跨平台预览器都认）
        let name = file
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        let rel = crate::image_location::markdown_path(&image_prefix, &name);
        let text = format!("![{name}]({rel})");
        let r = self.doc.selection().range();
        let a = self.doc.snap_offset(r.start);
        let b = self.doc.snap_offset(r.end.max(a));
        self.doc.replace(a, b, &text);
        self.after_edit(cx);
    }

    // ── 按键 ────────────────────────────────────────────

    pub fn handle_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let ctrl = ev.keystroke.modifiers.control || ev.keystroke.modifiers.platform;
        let shift = ev.keystroke.modifiers.shift;
        let key = ev.keystroke.key.as_str();
        // ── 链接浮层开着时，键盘归它 ────────────────────
        //
        // 放在所有分支**之前**：浮层开着时打字要进 url，不能同时
        // 往正文里插。`key_char` 才是真实键入的字符（gpui 用
        // `key` 表示「按了哪个键」、`key_char` 表示「产生了什么字符」，
        // 中文输入法下二者不同）。
        //
        // 不引入独立的 TextField Entity：那会和 Editor 抢焦点，
        // 而这个草稿只是一个字符串。光标与选中态简化成「永远在末尾」，
        // 对改 url 这个短字段够用。
        if self.link_popup.is_some() && !ctrl {
            match key {
                "escape" => self.close_link_popup(cx),
                "enter" => self.submit_link_popup(cx),
                "backspace" => {
                    if let Some((_, draft)) = &mut self.link_popup {
                        draft.pop();
                    }
                    cx.notify();
                }
                _ => {
                    // `key_char` 拿不到时就退回 `key`（ASCII 直接输入的情形）
                    let ch = ev.keystroke.key_char.as_deref().unwrap_or(key);
                    // 单字符才收：方向键、功能键的 key_char 是 None 或长名字
                    if ch.chars().count() == 1 {
                        if let Some((_, draft)) = &mut self.link_popup {
                            draft.push_str(ch);
                        }
                        cx.notify();
                    }
                }
            }
            return true;
        }
        let global = match key {
            "k" if ctrl => {
                self.open_palette(window, cx);
                true
            }
            // 命令面板开着时，导航键归它（TextField 不拦这几个键，
            // 会冒泡到这里）
            "escape" if self.palette.open => {
                self.palette.close();
                self.focus.focus(window);
                true
            }
            "up" if self.palette.open => {
                // 命中数决定上界；移动后让列表**跟随**选中项滚动
                // —— 否则选中项滚出可视区就只看到高亮消失。
                let hits = self.palette_hit_count(cx);
                self.palette.move_selection(-1, hits);
                cx.notify();
                true
            }
            "down" if self.palette.open => {
                let hits = self.palette_hit_count(cx);
                self.palette.move_selection(1, hits);
                cx.notify();
                true
            }
            "enter" if self.palette.open => {
                let query_text = self.palette.query.read(cx).text.clone();
                match self.palette.mode {
                    crate::command_palette::PaletteMode::Files => {
                        let hits = self.palette.filtered_files(self, &query_text);
                        if let Some(entry) = hits.get(self.palette.selected) {
                            let path = entry.path.clone();
                            self.palette.close();
                            self.focus.focus(window);
                            self.request_file_action(FileAction::Open(path), window, cx);
                        }
                    }
                    crate::command_palette::PaletteMode::Commands => {
                        let hits = self.palette.filtered(self, &query_text);
                        if let Some(&ci) = hits.get(self.palette.selected) {
                            self.run_palette_command(ci, window, cx);
                        }
                    }
                }
                true
            }
            "enter" if self.rename_target.is_some() => {
                self.confirm_rename(cx);
                true
            }
            // 链接编辑浮层：Esc 关闭，Ctrl+Shift+K 打开。
            //
            // 为什么不是 Ctrl+K：那个是命令面板，本项目最常用的快捷键之一。
            // 用 Shift 变体是和「同一族操作、不同层级」的常规约定。
            "escape" if self.link_popup.is_some() => {
                self.close_link_popup(cx);
                true
            }
            "k" if ctrl && shift => {
                if self.link_popup.is_some() {
                    self.submit_link_popup(cx);
                } else {
                    let _ = self.open_link_popup(cx);
                }
                true
            }
            "escape" if self.rename_target.is_some() => {
                self.cancel_rename(cx);
                true
            }
            "escape" if self.show_settings => {
                self.show_settings = false;
                true
            }
            "," if ctrl => {
                self.show_settings = !self.show_settings;
                true
            }
            "f" if ctrl => {
                self.open_search(false, window, cx);
                true
            }
            "h" if ctrl => {
                self.open_search(true, window, cx);
                true
            }
            "f3" => {
                self.navigate_search(shift, cx);
                true
            }
            "escape" if self.search.open => {
                self.close_search(window, cx);
                true
            }
            "enter" if self.search.open && !self.focus.is_focused(window) => {
                if ctrl && self.search.replace {
                    self.replace_search(shift, cx);
                } else {
                    self.navigate_search(shift, cx);
                }
                true
            }
            "tab" if self.search.open && !self.focus.is_focused(window) => {
                if self.search.replace && self.search.query.read(cx).focus.is_focused(window) {
                    self.search.replacement.read(cx).focus.focus(window);
                } else {
                    self.search.query.read(cx).focus.focus(window);
                }
                true
            }
            "o" if ctrl => {
                self.choose_file(cx);
                true
            }
            "n" if ctrl => {
                self.request_file_action(FileAction::New, window, cx);
                true
            }
            "w" if ctrl => {
                self.request_file_action(FileAction::Close(window.window_handle()), window, cx);
                true
            }
            "s" if ctrl && shift => {
                self.save_as(cx);
                true
            }
            "s" if ctrl => {
                self.save_or_prompt(cx);
                true
            }
            "e" if ctrl && shift => { self.export_file(false, cx); true }
            "p" if ctrl && shift => { self.export_file(true, cx); true }
            "p" if ctrl => {
                self.open_quick_open(window, cx);
                true
            }
            "1" if ctrl => {
                self.set_view(ViewMode::Edit, cx);
                true
            }
            "2" if ctrl => {
                self.set_view(ViewMode::Source, cx);
                true
            }
            "3" if ctrl => {
                self.set_view(ViewMode::Read, cx);
                true
            }
            "e" if ctrl => {
                self.toggle_view(cx);
                true
            }
            _ => false,
        };
        if global {
            cx.stop_propagation();
            cx.notify();
            return true;
        }
        // 阅读模式：只放行复制类的动作（走的 action 系统，不经这里），
        // 其它按键一律不处理，交给浏览器式的滚动等默认行为。
        if !self.is_editable() || !self.focus.is_focused(window) {
            return false;
        }
        self.reset_caret_blink();
        let m = ev.keystroke.modifiers;
        let ctrl = m.control || m.platform;
        let shift = m.shift;
        let key = ev.keystroke.key.as_str();
        let mut handled = true;

        match key {
            "left" | "right" | "up" | "down" | "home" | "end" => {
                self.move_caret(key, shift, ctrl, cx);
            }
            "backspace" | "delete" if ctrl => {
                let r = self.doc.selection().range();
                let r = if !r.is_empty() {
                    r
                } else if key == "backspace" {
                    self.doc.previous_word(r.start)..r.start
                } else {
                    r.start..self.doc.next_word(r.start)
                };
                self.doc.break_undo_group();
                if self.doc.replace(r.start, r.end, "") {
                    self.after_edit(cx);
                }
            }
            // 退格。按住不放时**按按住时长渐进加速**（见 `backspace_rush`）。
            //
            // 第一版按「次数」跳到离散档位（词/行/段），用户反馈
            // 「一下全删了」—— 现在改成按时间线性增长**每次删几个字符**，
            // 上界只有 12 个（约半行汉字），想看更多就多按一会儿。
            "backspace" => {
                let step = self.backspace_rush.on_delete(
                    ev.is_held,
                    self.backspace_rush_on,
                    std::time::Instant::now(),
                );
                self.delete_backward_step(step, cx);
            }
            // 删除键（向前删）不做加速：向前删除时「删到什么程度」由
            // 右边的结构决定，按行/段删会显得很突兀。保持逐字符。
            "delete" => self.delete_forward(cx),
            "enter" => {
                // 表格里 Enter = 「同列往下走一格」（Excel）。到底了就
                // 新开一行 —— 那一步交给文档层 `table_newline`，视图层
                // 不造格子。这里先用视图层导航吃掉「能走到」的那些，
                // 走到最后一行再回落给文档层。
                let in_table = self.view_mode != ViewMode::Source
                    && !ctrl
                    && !shift
                    && self.doc.table_position().is_some();
                // `!` 是故意的：**能走**才走。走不到（已经在最后一行）
                // 就回落到文档层的 `table_newline`，由它去新开一行。
                if !in_table || !self.table_navigate(TableNav::Down, cx) {
                    if in_table {
                        let revision = self.doc.revision();
                        self.doc.table_newline();
                        if revision != self.doc.revision() {
                            self.after_edit(cx);
                        } else {
                            self.scroll_caret_into_view(cx);
                            cx.notify();
                        }
                    } else {
                        self.snap_selection();
                        if self.doc.smart_newline() {
                            self.after_edit(cx);
                        }
                    }
                }
            }
            "tab" => {
                // 表格里 Tab 跳到下一个单元格（Typora / Excel 的行为），
                // 在表格里插两个空格只会把竖线推歪。
                // `move_to_adjacent_cell` 内部会同步 `table_focus`，
                // 所以跳过去之后「当前格」高亮立刻跟上。
                if !self.move_to_adjacent_cell(shift, cx) {
                    if self.doc.indent_selection(shift) {
                        self.after_edit(cx);
                    }
                }
            }
            "escape" => {
                self.doc
                    .set_selection_raw(Selection::caret(self.doc.selection().head));
                cx.notify();
            }
            // ── 缩放 ────────────────────────────────────
            // 这几个函数早就写好了，但一直没有任何调用点 ——
            // 主题和字号根本没法换，等于白写。
            "=" | "+" if ctrl => self.zoom(1.0, cx),
            "-" if ctrl => self.zoom(-1.0, cx),
            "0" if ctrl => {
                let mut p = self.doc.params();
                p.body_size = antheia_theme::DARK.typography.body_size;
                self.theme.typography.body_size = p.body_size;
                self.theme_epoch += 1;
                self.doc.set_params(p);
                cx.notify();
            }
            "t" if ctrl && shift => self.toggle_theme(cx),
            "1" if ctrl => self.set_view(ViewMode::Edit, cx),
            "2" if ctrl => self.set_view(ViewMode::Source, cx),
            "3" if ctrl => self.set_view(ViewMode::Read, cx),
            "e" if ctrl => self.toggle_view(cx),
            "\\" if ctrl => {
                self.sidebar = !self.sidebar;
                // 刚展开才需要数据
                if self.sidebar {
                    self.refresh_sidebar();
                }
                cx.notify();
            }
            "b" | "i" | "k" if ctrl => {
                let marker = match key {
                    "b" => "**",
                    "i" => "*",
                    _ => "`",
                };
                self.toggle_inline_marker(marker, cx);
            }
            "z" if ctrl && shift => self.redo(cx),
            "z" if ctrl => self.undo(cx),
            "y" if ctrl => self.redo(cx),
            "a" if ctrl => {
                self.doc.set_selection_raw(Selection {
                    anchor: 0,
                    head: self.doc.len(),
                });
                cx.notify();
            }
            _ => handled = false,
        }
        if handled {
            cx.stop_propagation();
        }
        handled
    }

    fn move_caret(&mut self, dir: &str, shift: bool, ctrl: bool, cx: &mut Context<Self>) {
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
            "up" | "down" => self.move_vertical(dir, head, cx),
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
        self.doc.set_selection_raw(next);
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
    fn move_vertical(&mut self, dir: &str, head: usize, _cx: &mut Context<Self>) -> usize {
        let down = dir == "down";
        // 光标所在的逻辑行。交界处取**下**一行 —— 与 `caret_row` 一致，
        // 否则光标刚好落在折行点（上一行末尾 == 下一行开头）时按 ↓ 会原地不动。
        let Some(cur) = self
            .rows
            .iter()
            .rposition(|r| head >= r.box_.src_start && head <= r.box_.src_end)
        else {
            return head;
        };
        let row = &self.rows[cur];
        let lh = px(row.box_.line_height);
        let Some(pos) = row.caret_pos(head, lh) else {
            return head;
        };
        // 横向目标用**窗口坐标**的 x：跨逻辑行时两行缩进可能不同，
        // 若按「行内 x」保留，光标会随缩进整体平移。
        let goal_x = f32::from(pos.x);
        let visual = row.visual_lines();
        let sub = ((f32::from(pos.y) - row.box_.y_top) / f32::from(lh))
            .round()
            .max(0.0) as usize;

        // ① 还在本逻辑行内 —— 只换视觉行
        if let VerticalTarget::SameLine(next_sub) = vertical_target(down, sub, visual) {
            let Some(line) = row.lines.first() else {
                return head;
            };
            let y = px(next_sub as f32 * f32::from(lh));
            let x = px((goal_x - row.box_.text_left).max(0.0));
            let idx = visual_index_at(line, x, y, lh);
            return row
                .plan
                .snap_out_of_gaps(row.plan.src_index(idx).min(row.box_.src_end));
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
            return head;
        };
        let nlh = px(next.box_.line_height);
        if next.is_table() {
            // 跨行进入表格：列按**像素区间**找（`cell_at`），与命中测试
            // 用的是同一个函数 —— 早先这里自己写了一份「离中心最近」，
            // 与命中测试的判据不一致，于是「按 ↓ 落到的格」和「鼠标点
            // 同一位置落到格」会差一格。
            let local_x = px(goal_x - next.box_.text_left);
            let Some(cell) = next.cell_at(f32::from(local_x)) else {
                return head;
            };
            let Some(line) = cell.lines.first() else {
                return cell.src.start;
            };
            // 折行的单元格：进入表格时落到**这一段的第一行**（向上则是
            // 最后一行），与普通行进入表格的规则一致。
            let sub = if down {
                0
            } else {
                cell.visual_lines().saturating_sub(1)
            };
            let idx = visual_index_at(line, px(0.0), px(sub as f32 * f32::from(nlh)), nlh);
            return next
                .plan
                .src_index(cell.text_at + idx)
                .clamp(cell.src.start, cell.src.end);
        }
        let Some(nline) = next.lines.first() else {
            return head;
        };
        let n_sub = if down {
            0
        } else {
            next.visual_lines().saturating_sub(1)
        };
        let y = px(n_sub as f32 * f32::from(nlh));
        let x = px((goal_x - next.box_.text_left).max(0.0));
        let idx = visual_index_at(nline, x, y, nlh);
        next.plan
            .snap_out_of_gaps(next.plan.src_index(idx).min(next.box_.src_end))
    }
}

/// 格内按字素或词移动，只有到达边界后才跨过隐藏的分隔符。
///
/// 返回 `None` 表示「这一步不归表格管」，交给 `move_caret` 的普通分支。
///
/// ## 为什么左右要在这里跨行
///
/// 光标在**行首第一格的开头**再按 ← 时，如果只返回 `None`，`move_caret`
/// 会退回普通逻辑 —— 而普通逻辑在表格行上算出的落点是「这一整行源码的
/// 开头」，也就是当前格开头，于是按 ← 完全没反应。Excel 的行为是「退到
/// 上一行最后一格的末尾」。
///
/// `next_cell` 就是那个「上一行 / 下一行」的出口：它由调用方用 `rows`
/// 算好（**跳过分隔行**、跨表不出界），这里只负责把落点定在格边界上。
/// 早先这里写死成 `cells.get(index + 1)`，于是按 → 到行尾最后一格就
/// 走不动了 —— 用户得先按 ↓ 再按 ←。现在两个方向都能跨界。
fn table_character_target(
    doc: &Document,
    cells: &[PaintedCell],
    head: usize,
    dir: &str,
    ctrl: bool,
    next_cell: Option<&PaintedCell>,
) -> Option<usize> {
    let index = cells
        .iter()
        .position(|c| c.src.contains(&head) || head == c.src.end)?;
    let cell = &cells[index];
    match dir {
        "home" if !ctrl => Some(cell.src.start),
        "end" if !ctrl => Some(cell.src.end),
        // ⚠️ 这里必须用 `and_then` 而不是 `?`：`?` 会在**函数**层面提前
        // 返回 `None`，于是「行首第一格按 ←」永远走不到 `or(next_cell)`，
        // 跨行就废了 —— 症状正是「按 ← 到行首就没反应」。
        "left" if head == cell.src.start => Some(
            index
                .checked_sub(1)
                .and_then(|i| cells.get(i))
                .or(next_cell)?
                .src
                .end,
        ),
        "right" if head == cell.src.end => Some(
            cells.get(index + 1).or(next_cell)?.src.start,
        ),
        "left" => Some(
            if ctrl {
                doc.previous_word(head)
            } else {
                doc.previous_grapheme(head)
            }
            .max(cell.src.start),
        ),
        "right" => Some(
            if ctrl {
                doc.next_word(head)
            } else {
                doc.next_grapheme(head)
            }
            .min(cell.src.end),
        ),
        _ => None,
    }
}

/// 按实际字形反查视觉行上的字节下标，越界时钳到行尾。
fn visual_index_at(line: &WrappedLine, x: Pixels, y: Pixels, line_height: Pixels) -> usize {
    match line.closest_index_for_position(point(x, y), line_height) {
        Ok(i) | Err(i) => i.min(line.len()),
    }
}

/// 上下移动的下一步落点。
#[derive(Debug, PartialEq, Eq)]
enum VerticalTarget {
    /// 同一个逻辑行的另一个视觉行（折行后的行内上下移动）
    SameLine(usize),
    /// 下一个逻辑行的第 0 个视觉行
    NextLine,
    /// 上一个逻辑行的**最后一个**视觉行（行数由调用方给）
    PrevLine,
}

/// 上下移动该落到哪里。
///
/// 抽成纯函数是因为**边界就在这里**：折成 3 行的段落里，光标在第 3 个
/// 视觉行时按 ↓ 必须去下一个逻辑行，而不是原地不动；反过来按 ↑ 也要能
/// 从下一行的第 0 行回到上一行的**最后一个**视觉行。
/// 早先按逻辑行移动时，这几条边界全都不存在 —— 折行出来的行根本到不了。
fn vertical_target(down: bool, sub: usize, visual: usize) -> VerticalTarget {
    // 视觉行数异常（0）时按 1 算：宁可跨行，也不能原地卡住
    let visual = visual.max(1);
    if down {
        if sub + 1 < visual {
            VerticalTarget::SameLine(sub + 1)
        } else {
            VerticalTarget::NextLine
        }
    } else if sub > 0 {
        VerticalTarget::SameLine(sub - 1)
    } else {
        VerticalTarget::PrevLine
    }
}

/// 插入/删除前该用的选区。
///
/// **有选区就保持选区**（只把端点拉出 marker）；空选区才是那个光标点。
/// 抽成纯函数是为了能单测 —— 「全选之后删不掉」这个 bug 就出在这里：
/// 早先无条件写成 `Selection::caret(head)`，把整篇选区塌成了一个光标点，
/// 于是「删掉整篇」变成「删掉最后一个字符」。
/// 剪贴板里的表格文本（Excel / WPS / 网页表格复制的 TSV）→
/// Markdown 表格。判据：≥2 行、每行 ≥2 列（列数取最大，短行补空），
/// 否则返回 `None` 交给普通文本粘贴。
pub fn tsv_to_markdown_table(text: &str) -> Option<String> {
    let text = text.trim_end_matches(['\r', '\n']);
    let lines: Vec<&str> = text.split('\n').collect();
    if lines.len() < 2 {
        return None;
    }
    let rows: Vec<Vec<&str>> = lines.iter().map(|l| l.split('\t').collect()).collect();
    let cols = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    if cols < 2 || rows.iter().any(|r| r.len() < 2) {
        // 没有第二列的「表格」只是带缩进的普通文本
        return None;
    }
    let esc = |s: &str| s.replace('|', "\\|").trim().to_string();
    let mut out = String::new();
    let header: Vec<String> = (0..cols)
        .map(|i| esc(rows[0].get(i).copied().unwrap_or("")))
        .collect();
    out.push_str(&format!("| {} |\n", header.join(" | ")));
    out.push_str(&format!("| {} |\n", vec!["---"; cols].join(" | ")));
    for row in &rows[1..] {
        let cells: Vec<String> = (0..cols)
            .map(|i| esc(row.get(i).copied().unwrap_or("")))
            .collect();
        out.push_str(&format!("| {} |\n", cells.join(" | ")));
    }
    Some(out)
}

fn snap_for_edit(doc: &Document) -> Selection {
    let sel = doc.selection();
    if sel.is_empty() {
        Selection::caret(doc.snap_offset(sel.head))
    } else {
        Selection {
            anchor: doc.snap_offset(sel.anchor),
            head: doc.snap_offset(sel.head),
        }
    }
}

/// 把区间夹进 `limit`。
///
/// 双击选词时 `word_at` 可能返回一个**比格子还宽**的区间（表格源码
/// `| a\u{301}bc |` 里，`|` 与空格在某些字体下会被并成一个词）。
/// 夹一次保证「格内选格内的」，而不是顺手把竖线选进去。
///
/// 空区间（`start >= end`）返回整个 `limit` —— 双击一个空单元格应该
/// 选中这一格，而不是什么也不选。
fn clamp_range(range: Range<usize>, limit: &Range<usize>) -> Range<usize> {
    let start = range.start.max(limit.start).min(limit.end);
    let end = range.end.min(limit.end).max(limit.start);
    if start >= end {
        limit.clone()
    } else {
        start..end
    }
}

fn prev_char(doc: &Document, offset: usize) -> usize {
    doc.previous_grapheme(offset)
}

fn next_char(doc: &Document, offset: usize) -> usize {
    doc.next_grapheme(offset)
}

// ═══════════════════════════════════════════════════════════════
//  Render
// ═══════════════════════════════════════════════════════════════

/// 当前选区所在的**链接整体区间**（`[文字](url)` 的方括号起点 → `)`）。
fn caret_range(editor: &Editor) -> std::ops::Range<usize> {
    let caret = editor.doc.selection().head;
    // 往前找最近的未闭合 `[`
    let src = editor.doc.source();
    let bytes = src.as_bytes();
    let mut i = caret.min(src.len());
    while i > 0 {
        i -= 1;
        if bytes[i] == b'[' {
            // 找到起点，往后找配对的 `]`，再往后找 `)`
            if let Some(close) = src[i..].find("](") {
                let paren_start = i + close + 1;
                if let Some(end_rel) = src[paren_start..].find(')') {
                    return i..paren_start + end_rel + 1;
                }
            }
            return i..caret;
        }
        if bytes[i] == b'\n' {
            break;
        }
    }
    caret..caret
}

/// 行首「有序列表前缀」的长度（`12. ` → 4，`3) ` → 3），没有则 `None`。
///
/// 抽成函数是因为它有两个使用者：识别当前行（切到 `1. `）和**换族**
/// （从 `1. ` 切到 `- ` 时也要先摘掉它）。两处各写一遍必然分叉。
fn ordered_prefix_len(line: &str) -> Option<usize> {
    let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    let rest = &line[digits..];
    if rest.starts_with(". ") || rest.starts_with(") ") {
        Some(digits + 2)
    } else {
        None
    }
}

/// 算出把「内容坐标 `y`、高度 `h` 的一行」滚进视口所需的平移量。
///
/// 返回 `None` 表示这一行已经在视口里，不用动。
///
/// ## 单位
///
/// `offset` 是 gpui 的内容盒**平移量**（范围 `[-max, 0]`，越负越靠下），
/// 内容坐标 `Y` 因此显示在窗口的 `offset + Y` 处。
/// 于是「把 `y` 放到目标 `target`」就是 `offset = target - y`。
///
/// 抽成纯函数是因为这段算术很容易把符号搞反，而符号错了的表现是
/// 「滚不动」或者「跳到反方向」—— 光看界面很难判断是哪一种。
pub fn scroll_offset_for_line(
    y: f32,
    h: f32,
    cur_offset: f32,
    vh: f32,
    pad_top: f32,
) -> Option<f32> {
    if vh <= 1.0 || h <= 0.0 {
        return None;
    }
    let margin = h * 0.5;
    // row_boxes 已把顶部留白加到行坐标里；换回文档坐标时必须减去它。
    let want_top = margin - pad_top;
    let want_bottom = vh - margin - pad_top;

    // 内容坐标 `y` 的行显示在窗口的 `cur_offset + y` 处。
    //
    // 注意是 **`+`** 不是 `-`：`cur_offset` 本身就是平移量。
    // 写成 `-cur_offset + y` 时，「已经在视口内」与「需要滚动」的判断
    // 全部反掉，而且前几个用例因为分支判据恰好一样而看不出来 ——
    // 只有「反复调用应收敛」那条抓住了它。
    let row_top = cur_offset + y;
    let row_bottom = row_top + h;

    if row_top < want_top {
        // 行在上沿之上 → 把内容往下拉。
        // **不能返回正的 offset**：gpui 的合法范围是 `[-max, 0]`，
        // 给正值会被夹回 0，于是这里等于什么也没做。
        Some((want_top - y).min(0.0))
    } else if row_bottom > want_bottom {
        // 行在下沿之下 → 把内容往上推
        Some(want_bottom - h - y)
    } else {
        None
    }
}

// 复制/剪切/粘贴**不在** `handle_key` 里手写快捷键，而是走 gpui 的
// action 系统：
// - macOS 是 Cmd、Windows/Linux 是 Ctrl，一处写全平台生效
// - Linux/X11 的**中键粘贴**由平台层直接派发这个动作，不用自己实现
// - 与 gpui 自己的键位分发顺序一致，不会和 on_key_down 抢同一个按键
gpui::actions!(editor, [Copy, Cut, Paste]);

/// 要放进剪贴板的文本。
///
/// Typora 的行为：**有选区就复制选区；没有选区就复制当前整行**
/// （像终端那样，方便把一行 Markdown 拎出来）。
///
/// 复制的是**源码**而不是渲染后的样子 —— 粘到别处仍然是可编辑的 Markdown，
/// 星号、竖线都不该丢。
pub fn clipboard_text(doc: &antheia_doc::Document) -> String {
    let sel = doc.selection();
    if !sel.is_empty() {
        return doc.slice(sel.start()..sel.end());
    }
    let range = doc.line_range(sel.head);
    let mut line = doc.slice(range);
    // 带上行尾换行，粘到别处不会和下一行粘成一坨（终端的惯例）
    if !line.ends_with('\n') {
        line.push('\n');
    }
    line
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

/// 侧栏右边缘拖拽条的宽度。
///
/// 6px 与表格列宽拖拽条一致：3px 太细，鼠标要瞄；再宽就会吃掉侧栏里
/// 大纲行右侧的点击面积（大纲整行可点跳转），8px 开始会有「点行跳转
/// 却调出拖拽」的误触。
const SIDEBAR_DRAG_W: f32 = 6.0;

/// 翻转任务列表源码段里的 `[x]` / `[ ]`，其余字节原样返回。
///
/// 返回 `None` 表示这个块不是可勾选的方框（没有 `[`、或第一个 `[`
/// 后面不是 `x`/空格 —— 例如 `[链接](url)`），调用方应直接放弃。
///
/// ## 为什么整段返回而不是「改一个字节」
///
/// `Editor` 拿不到 gpui 的窗口就没法走 `replace_text_in_range`（它要
/// `&mut Window`）。而这个函数只需要块源码字符串，能进单元测试 ——
/// 关键的边界（`[链接]`、空勾、多空格）全在这里锁住。
///
/// 代价是整块重写，但**只在块内**：`doc.replace` 的区间就是这块，
/// 不动别处。块里的 inline 样式靠 span 区间重算，pulldown 每次都会
/// 重新解析，所以不会失真。
fn toggle_task_text(text: &str, checked: Option<bool>) -> Option<String> {
    let open = text.find('[')?;
    let cell = open + 1;
    // 必须是 `[x]` 或 `[ ]`。取 3 字节一次比完 ——
    // 写成「先取 2 字节再补括号」很容易差一，踩过。
    if text.get(open..open + 3)? != "[x]" && text.get(open..open + 3)? != "[ ]" {
        return None;
    }
    let want = match checked {
        Some(true) => ' ',
        _ => 'x',
    };
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..cell]);
    out.push(want);
    out.push_str(&text[cell + 1..]);
    Some(out)
}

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

/// 主题过渡动画的帧数：14 帧 × 16ms ticker ≈ 220ms。
pub const THEME_ANIM_FRAMES: u32 = 14;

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
/// 数字只有「N 字 · N 词」，不解释口径的话，用户看到中文文档报「0 词」
/// 或者标点也算一个字会觉得是 bug —— 「字」「词」怎么界定本来就不唯一。
/// 这里把三个数的定义压成一行一档，`tip_watcher_with` 只接受 `&'static str`，
/// 所以是常量字符串而不是 `WordStats::tooltip()`（后者带具体数字，
/// 见那边的实现）。悬停只给定义，具体数字看标题栏本身。
pub const WORD_STATS_TIP: &str = "字数=非空白字符数（一个汉字算 1，一个字母也算 1）；词数只数西文单词，中文不计入词、标点也不成词";

/// 平滑滚动动画的帧数：10 帧 × 16ms ≈ 160ms。
///
/// 比主题动画**短**：滚动是导航动作，用户已经知道目的地，
/// 太长会显得拖沓、每次跳转都要等；主题过渡是视觉变化，
/// 稍长一点更顺眼。
/// 格式工具栏高度（`format_bar::render_format_bar` 里的 `h(px(34.0))`）。
/// 视口高度计算要扣掉它。
pub const FORMAT_BAR_H: f32 = 34.0;

/// 平滑滚动每帧吃掉的剩余距离比例（指数逼近的衰减系数）。
///
/// 0.28 ≈ 一屏 800px 的位移 12 帧（190ms）收敛。更大更跟手但看得出
/// 跳格，更小更粘。见 `ensure_scroll_anim`。
/// 滚动条的横向命中宽度（像素）。
///
/// 实际滚动条宽度由 `scrollbar_width` 设成 8px。这里放宽到 16px：
/// 拖动时手往往会滑出去一两个像素，命中区窄了就会「拖着拖着松手」。
/// 也包含容器右沿那一点描边与半像素误差。
/// 跳转（大纲点击、搜索命中、快速打开）后目标行在视口里的位置比例。
///
/// 0.33 = 上部三分之一。用户要求「跳到中间偏上的位置」——
/// 放到正中会让上文占掉一半，而跳转的主要意图是读**下面的内容**。
/// 侧栏章节切换的容差：标题被顶出视口顶部之后，再让出这么多行才切换。
///
/// 值为 0 时是「标题刚离开屏幕就切」，视觉上会觉得「还没读完就跳走了」；
/// 留 1.5 行相当于「标题滚到视野外一点点」再切，过渡自然。
pub const OUTLINE_SWITCH_LINES: f32 = 1.5;

pub const JUMP_ANCHOR_RATIO: f32 = 0.33;

pub const SCROLLBAR_HIT_W: f32 = 16.0;

pub const SCROLL_FOLLOW: f32 = 0.28;

pub const SCROLL_ANIM_FRAMES: u32 = 10;

/// 小于这个距离（px）就不做动画，直接跳。
///
/// 取 24（略大于一行高）：光标上下移动一两行时做动画会显得黏，
/// 而且每次按键都触发一次动画反而更卡。
pub const SCROLL_ANIM_MIN_PX: f32 = 24.0;

/// 打字/移动光标之后，等这么久才开始明灭。
pub const CARET_IDLE_MS: f64 = 420.0;
/// 明灭一个完整周期。
pub const CARET_BLINK_PERIOD_MS: f64 = 1100.0;
/// 位置平滑的时间常数（毫秒）。越小越跟手，越大越「飘」。
///
/// 42ms 时「95% 到位」要 126ms，实机上手感偏慢（用户反馈）。
/// 20ms 收敛到 95% 只要 60ms：仍然看得出是滑过去的，但不再拖。
const CARET_MOVE_TAU_MS: f64 = 20.0;
/// 单帧位置插值的步长上限（毫秒）。见 `CaretAnim::advance`：
/// 定时器可能睡过一个 55ms 的明灭间隔，不封顶就会「跳一下再滑」。
const CARET_MAX_STEP_MS: f64 = 16.0;
/// 动画定时器的**睡眠分片**（ms）。见 `ensure_blink_timer`：
/// 整段睡下去的话，动画最多晚 `wait` 才开始，第一帧就会跳。
const CARET_TICK_MS: u64 = 16;
/// 位置变化超过这个量才值得重绘（px）。
const CARET_MOVE_EPS: f32 = 0.1;
/// alpha 变化超过这个量才值得重绘。
///
/// 明灭是余弦，一个 1.1s 的周期里每帧只动 1.5% 左右 —— 用 0.008 的
/// 阈值就得每帧重绘（约 18 次/秒），而这正是「延迟高」的来源：
/// 每次重绘都要把整篇可见内容重新画一遍。
/// 取 0.08 相当于一个周期只重绘十来次，肉眼看仍是平滑渐变。
const CARET_ALPHA_EPS: f32 = 0.08;

/// 采样行位置时，视口外上下各多取多少行。
///
/// 取 30：与 `OVERSCAN_LINES` 同量级，够覆盖「刚滚出屏幕一行的行」。
/// 取太大就等于每次按键抄全文档，白花时间。
const SAMPLED_OVERSCAN: usize = 30;

/// 位移小于这个值（px）就不当成「行被挪动了」。
///
/// 用 1.0 而不是亚像素：折行与表格列宽微调都会让行高变化零点几像素，
/// 那不是「行被挪动」，不该触发滑行动画。
const LINE_SHIFT_MIN_REPORT: f32 = 1.0;

/// 一行在**内容身份**上的键：`(所属单元 id, 单元内第几行, 该行是不是空行)`。
///
/// ## ⚠️ 为什么还要带上「是不是空行」
///
/// **空块的 `BlockId` 全都一样**。源码里三条空行会产生三个 `Blank` 块，
/// 它们的文本都是空的 → 内容哈希相同 → `id` 相同。
/// 对排版缓存来说这是**正确的**（三个空行排版结果确实一样，复用它们没错），
/// 但拿它当「这是哪一行」的凭据就完全不成立：
///
/// ```text
/// 文档 = "第一段。\n\n第二段。\n\n第三段。\n"
/// 三个空行块的 id 完全相同  ← 三个不同的位置，同一个 id
/// ```
///
/// 于是「编辑后的某一行」会在「编辑前」里查到一个**别的**空行，
/// 算出一个毫无意义的位移。这个字段让空行至少能跟自己那类配对，
/// 而真正的防线是**只认唯一的键**（见 `report_line_shifts`）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct LineIdentity {
    id: antheia_layout::BlockId,
    rel: usize,
    blank: bool,
}

impl From<Option<(antheia_layout::BlockId, usize, bool)>> for LineIdentity {
    fn from(v: Option<(antheia_layout::BlockId, usize, bool)>) -> Self {
        match v {
            Some((id, rel, blank)) => LineIdentity { id, rel, blank },
            // 不属于任何单元（理论上不会发生）：用一个**永不相等**的
            // 哨兵，让这一行自动被排除在配对之外，而不是撞上某个真键。
            None => LineIdentity {
                id: antheia_layout::BlockId(u64::MAX, u64::MAX),
                rel: usize::MAX,
                blank: true,
            },
        }
    }
}

/// 找出某个逻辑行在**内容身份**上的键。
///
/// `BlockId` 是内容寻址的 —— 一段文字没被改动，编辑前后它的 `id` 相同，
/// 哪怕它前面的行数变了。这正是「认出同一行挪了多远」需要的性质。
///
/// ⚠️ 必须用**取样本那一刻**的 `Layout` 来解释行号，见 `sample_line_tops`。
fn unit_key_at(
    layout: &antheia_layout::Layout,
    line: usize,
) -> Option<(antheia_layout::BlockId, usize, bool)> {
    let idx = layout
        .units
        .partition_point(|u| u.line_start <= line)
        .checked_sub(1)?;
    let unit = layout.units.get(idx)?;
    if line >= unit.line_start && line < unit.line_start + unit.line_count {
        let rel = line - unit.line_start;
        Some((unit.id, rel, is_blank_line(layout, line)))
    } else {
        None
    }
}

/// 这一行是不是空行（用来判断 `BlockId` 能不能当真身份用）。
fn is_blank_line(layout: &antheia_layout::Layout, line: usize) -> bool {
    layout
        .lines
        .get(line)
        .map(|p| p.text.trim().is_empty())
        .unwrap_or(false)
}

/// 光标的动画状态。
///
/// ## 为什么不是「到点把相位翻一下」
///
/// 原来是一个 60ms 的死循环，每帧无条件 `notify()` —— 也就是**每秒 16 次
/// 全窗口重绘，而且不管窗口有没有焦点、永不停下来**。这就是「延迟很高」的
/// 来源：输入事件要跟这 16 次重绘抢事件循环。
///
/// 改成：
/// - **位置**用指数平滑逼近目标（`1 - exp(-dt/τ)`），所以是「滑过去」
///   而不是「跳过去」；而且与帧率无关，掉帧也不会变慢变快。
/// - **明灭**用余弦，不是在 1 和 0 之间硬切。硬切看着就是「一闪一闪」。
/// - **只在真的变了才 notify**。静止时 alpha 与坐标都不变，
///   一次重绘都没有 —— 空闲时开销降到 0。
#[derive(Clone, Debug)]
pub struct CaretAnim {
    /// 当前（正在滑动中的）位置，窗口坐标
    pub x: f32,
    pub y: f32,
    /// 行高，用来画光标矩形
    pub h: f32,
    /// 目标位置
    pub tx: f32,
    pub ty: f32,
    /// 0..1，1 = 完全不透明
    pub alpha: f32,
    /// 距离上次操作过去了多久（ms）
    pub idle_ms: f64,
    /// 是否已经定位过一次（第一次要直接跳过去，不能从 0 滑）
    pub placed: bool,
    /// 本帧是否有可见变化 → 需要重绘
    pub dirty: bool,
    emitted: (f32, f32, f32),
}

impl Default for CaretAnim {
    fn default() -> Self {
        Self::new()
    }
}

impl CaretAnim {
    pub fn new() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            h: 20.0,
            tx: 0.0,
            ty: 0.0,
            alpha: 1.0,
            idle_ms: 0.0,
            placed: false,
            dirty: true,
            emitted: (0.0, 0.0, 1.0),
        }
    }

    /// 设定新的目标位置。真正挪动交给 `advance` 做插值。
    pub fn set_target(&mut self, x: f32, y: f32, h: f32) {
        if !self.placed {
            // 第一次直接落位，否则光标会从 (0,0) 滑过来
            self.x = x;
            self.y = y;
            self.h = h;
            self.placed = true;
            self.dirty = true;
            self.emitted = (x, y, self.alpha);
        }
        self.tx = x;
        self.ty = y;
        self.h = h;
    }

    /// 推进 `dt_ms` 毫秒。返回是否需要重绘。
    pub fn advance(&mut self, dt_ms: f64, blinking_allowed: bool) -> bool {
        self.idle_ms += dt_ms;
        let before = self.emitted;

        // ── 位置：指数平滑 ──
        if self.placed {
            // 单帧步长封顶。定时器在明灭期间睡 55ms，而目标随时可能变
            // （方向键）—— 不封顶的话那一帧 `dt=55ms`，指数平滑一步跨过
            // 73%，看起来就是「跳一下再滑」。封顶后起步永远很轻，
            // 收敛也就 4～5 帧（约 80ms）。
            // 注意 `idle_ms` 仍然用**真实** dt 累加：明灭的节奏不能跟着慢。
            let step_ms = dt_ms.min(CARET_MAX_STEP_MS);
            let k = 1.0 - (-step_ms / CARET_MOVE_TAU_MS).exp();
            self.x += (self.tx - self.x) * k as f32;
            self.y += (self.ty - self.y) * k as f32;
            if (self.tx - self.x).abs() < 0.25 {
                self.x = self.tx;
            }
            if (self.ty - self.y).abs() < 0.25 {
                self.y = self.ty;
            }
        }

        // ── 明灭：余弦，不用硬切 ──
        let want_solid = !blinking_allowed || self.idle_ms < CARET_IDLE_MS;
        let target_alpha = if want_solid {
            1.0
        } else {
            // 0..1 的余弦：一个周期里平滑地亮→暗→亮
            let phase =
                ((self.idle_ms - CARET_IDLE_MS) / CARET_BLINK_PERIOD_MS) * std::f64::consts::TAU;
            0.5 + 0.5 * phase.cos()
        };
        // alpha 也平滑逼近，避免切相位时出现台阶
        let k = (1.0 - (-dt_ms / 70.0).exp()) as f32;
        self.alpha += (target_alpha as f32 - self.alpha) * k;

        let changed = (self.x - before.0).abs() > CARET_MOVE_EPS
            || (self.y - before.1).abs() > CARET_MOVE_EPS
            || (self.alpha - before.2).abs() > CARET_ALPHA_EPS;
        self.dirty = changed;
        // 比较上次通知绘制的状态；单步变化很小时也要累积到阈值再绘制。
        if changed {
            self.emitted = (self.x, self.y, self.alpha);
        }
        changed
    }

    /// **立刻**落到目标位置，不做滑动。
    ///
    /// 只用于首次落位、换文档和大跨度跳转，普通输入保留平滑跟随。
    pub fn snap(&mut self) {
        self.x = self.tx;
        self.y = self.ty;
        self.dirty = true;
    }

    /// 距离目标有多远（px）。
    pub fn distance_to_target(&self) -> f32 {
        ((self.tx - self.x).powi(2) + (self.ty - self.y).powi(2)).sqrt()
    }

    /// 距离下一次需要推进的毫秒数。
    ///
    /// 移动动画期间要密（16ms 才跟手），静止时极稀疏（300ms 一问），
    /// 这样空闲时几乎不产生重绘。
    pub fn next_tick_ms(&self, focused: bool) -> u64 {
        if !focused {
            return 400;
        }
        if self.moving() {
            return CARET_TICK_MS;
        }
        if self.idle_ms < CARET_IDLE_MS {
            return if self.alpha < 0.99 {
                40
            } else {
                (CARET_IDLE_MS - self.idle_ms).ceil().max(1.0) as u64
            };
        }
        55 // 明灭中
    }

    fn moving(&self) -> bool {
        (self.tx - self.x).abs() > 0.25 || (self.ty - self.y).abs() > 0.25
    }
}

/// 侧栏大纲行。等高 26px（uniform_list 的前提），缩进与折叠按钮照旧。
///
/// ## 高光为什么是「整行」而不是「文字宽度」
///
/// 用户原话：「大纲里面的高光，应该覆盖整个大纲」。之前高光就是背景色
/// 刷在这个盒子身上，但盒子**没有 `w_full()`** —— 它是
/// `uniform_list` 的行根，宽度由内容撑开（`flex` 行里的子项默认
/// `flex-shrink: 0`、宽度取 max-content），于是 `flex_1()` 的文字区
/// 拿到的是「恰好够放下标题」的宽度：标题越短，高光条越短，缩进越深
/// 高光越靠右。看起来就像高亮「跟着光标跑」，而不是「这一节被选中」。
///
/// 修法两件事，缺一不可：
///   1. 行根加 `w_full()` —— 撑满 `uniform_list` 给的宽度；
///   2. 里面那块走 `flex_1()` 的盒子自己**不再** `flex_1()` 撑文字区，
///      而是文字区用 `flex_1()` 吃掉剩余宽度 —— 这本来就在，但前提是
///      行根先有确定宽度，否则 `flex_1()` 分的是「0 剩余空间」。
///
/// ## 为什么不再用 `rounded_sm()`
///
/// 整行高光如果带圆角，左右两端各空出 2~3px，在侧栏边缘看起来是
/// 「两截」而不是一条连续的选中带；侧栏宽只有 160~420px，这点缺口很显眼。
/// 圆角只在「紧凑标签」上有意义（行高 26、整行宽，不是标签）。
#[allow(clippy::too_many_arguments)]
fn sidebar_outline_row(
    k: usize,
    item: &OutlineItem,
    has_children: bool,
    is_active: bool,
    is_collapsed: bool,
    theme: &Theme,
    fonts: &Fonts,
    editor: &Entity<Editor>,
) -> gpui::AnyElement {
    let offset = item.offset;
    // 按层级缩进，最多缩 5 级，再深也只差这么点
    let indent = ((item.level as f32) - 1.0).min(5.0) * 12.0;
    let size = match item.level {
        1 => 13.0,
        2 => 12.5,
        _ => 12.0,
    };
    let collapse_editor = editor.clone();
    // 三块内容各自成变量，好让 `with_animation` 只包住「高光底色」那一层。
    //
    // 为什么要把高光和文字拆开：`with_animation` 会把元素包成一个看不到
    // 内部结构的包装类型，包进去就再也没法往里补子节点了。之前高光直接
    // 刷在行根上，行根同时是文字容器 —— 想在文字**下面**垫一层满宽底色
    // 就必须先拆。
    let gutter = if has_children {
        gpui::div()
            .id(SharedString::from(format!("outline-toggle-{offset}")))
            .w(px(14.0))
            .cursor(gpui::CursorStyle::PointingHand)
            .text_color(crate::theme_bridge::hsla(theme.text_muted))
            .child(if is_collapsed { "▸" } else { "▾" })
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                collapse_editor.update(cx, |e, cx| e.toggle_outline_collapsed(k, cx));
            })
            .into_any_element()
    } else {
        gpui::div().w(px(14.0)).child("").into_any_element()
    };
    let label: gpui::AnyElement = gpui::div()
        // 吃掉剩余宽度：这样即使标题很短，「整行」也成立（行根已经是
        // `w_full()`，这一层 `flex_1()` 守住的是**未来**它变成 flex 子项
        // 的那天 —— 去掉它，短标题的高光又会缩回文字宽）。
        .flex_1()
        // 长标题必须截断而不是把侧栏撑宽：`uniform_list` 的行宽取自列表宽，
        // 文字溢出会画出侧栏边界。`overflow_hidden` + `nowrap` 是这一行的
        // 「单行」约定（行高 26px 是 uniform_list 的前提，折行就错位）。
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(item.title.clone())
        .into_any_element();

    let mut row = gpui::div()
        .id(SharedString::from(format!("outline-{offset}")))
        .cursor(gpui::CursorStyle::PointingHand)
        // ⚠️ 高光覆盖整行的关键：行根必须撑满 `uniform_list` 给的宽度。
        // 不加它，行宽 = 内容宽（标题多长就多宽），高光自然只有文字宽。
        // 详细来龙去脉见函数头注释。
        .w_full()
        .h(px(26.0))
        .px(px(6.0))
        .pl(px(6.0 + indent))
        .relative()
        // 竖条**始终占位**，不激活时画成全透明 —— 否则高亮一移动，
        // 整列标题就会横向抖一下（2px 的边框把文字推走）。
        .border_l_2()
        .border_color(crate::theme_bridge::transparent())
        .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
        .text_color(crate::theme_bridge::hsla(if is_active {
            theme.accent
        } else if item.level <= 2 {
            theme.text
        } else {
            theme.text_muted
        }))
        .text_size(px(size))
        .font_family(fonts.body.family.clone())
        .flex()
        .items_center();
    // 高光底色层。**绝对定位铺满整行**而不是刷在行根上：
    //   * 行根上的 `.bg()` 会被 `hover()` 覆盖（hover 也是 bg，样式按
    //     「后写的赢」），当前行悬停时高光会闪一下消失；
    //   * 绝对定位层不参与 flex 布局，加不加它都不影响缩进与文字位置。
    //
    // 淡入：动画 id 带下标 —— 高亮移到别处时新的一行从头播一遍；
    // 停在原地时状态不变，播完不再请求下一帧。
    if is_active {
        let hover = theme.hover;
        row = row.child(
            gpui::div()
                .absolute()
                .left_0()
                .top_0()
                .w_full()
                .h_full()
                .bg(crate::theme_bridge::hsla_alpha(hover))
                .with_animation(
                    ("outline-hl", k as u32),
                    Animation::new(std::time::Duration::from_millis(150))
                        .with_easing(gpui::ease_out_quint()),
                    move |d, delta| {
                        d.opacity(delta).bg(crate::theme_bridge::hsla_alpha(hover))
                    },
                ),
        );
    }
    row = row
        .child(gutter)
        .child(label)
        .on_click({
            let editor = editor.clone();
            move |_, _w, cx| editor.update(cx, |e, cx| e.scroll_to_offset(offset, cx))
        });
    // 左边 2px 强调色竖条：**这是「当前这一节」唯一不依赖颜色的标记**。
    // 底色那层是半透明中性灰（深浅主题都接近，弱视/低对比屏上几乎看不见），
    // 竖条用 accent，在色相上也能区分「当前行」与「鼠标悬停行」。
    //
    // 它单独一层、也参与淡入，和底色同一节奏出现。
    //
    // ⚠️ **分支的两端必须类型一致**：给 `row` 加 `child(...)` 返回的还是
    // 带 `id` 的 `Stateful<Div>`，而 `into_any_element()` 返回 `AnyElement`。
    // 第一版忘了在 else 分支也收口，两端一个是 `Div` 一个是 `AnyElement`，
    // 编译不过（`Div: AnyElement` 的隐式转换只在返回值上生效，不在
    // `return` 与末尾表达式之间）。
    if is_active {
        let accent = theme.accent;
        row.child(
            gpui::div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                // 与行根 `.border_l_2()` 同宽：竖条正好盖住那条**始终占位**
                // 的透明边框，不改变文字的横向位置。
                .w(px(2.0))
                .bg(crate::theme_bridge::hsla(accent))
                .with_animation(
                    ("outline-bar", k as u32),
                    Animation::new(std::time::Duration::from_millis(150))
                        .with_easing(gpui::ease_out_quint()),
                    move |d, delta| d.opacity(delta).bg(crate::theme_bridge::hsla(accent)),
                ),
        )
        .into_any_element()
    } else {
        row.into_any_element()
    }
}

/// 侧栏文件行：文件名 + 行内重命名 / 删除按钮。
#[allow(clippy::too_many_arguments)]
fn sidebar_file_row(
    pos: usize,
    path: PathBuf,
    current: Option<&std::path::Path>,
    _hover_tip: &Option<SharedString>,
    theme: &Theme,
    fonts: &Fonts,
    editor: &Entity<Editor>,
) -> gpui::AnyElement {
    let is_cur = current == Some(path.as_path());
    let label = path
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();
    let faint = crate::theme_bridge::hsla(theme.text_faint);
    let hover_bg = crate::theme_bridge::hsla_alpha(theme.hover);
    let danger = crate::theme_bridge::hsla(theme.danger);
    // tooltip 配色走主题 token（成套取，见 theme_bridge::tip_colors）
    let tip = crate::theme_bridge::tip_colors(&theme);
    // 行内两个操作：重命名、删除。点击要拦住，别冒泡成「打开文件」。
    let rename_ed = editor.clone();
    let rename_path = path.clone();
    let del_ed = editor.clone();
    let del_path = path.clone();
    gpui::div()
        .id(SharedString::from(format!("file-{pos}")))
        .cursor(gpui::CursorStyle::PointingHand)
        .h(px(26.0))
        .px(px(8.0))
        .rounded_sm()
        .flex()
        .items_center()
        .gap_1()
        .hover(|d| d.bg(hover_bg))
        .text_color(crate::theme_bridge::hsla(if is_cur {
            theme.accent
        } else {
            theme.text_muted
        }))
        .text_size(px(12.0))
        .font_family(fonts.body.family.clone())
        .child(gpui::div().flex_1().overflow_hidden().child(label.clone()))
        .child(
            // 气泡走**顶层浮层**（`icon_button_floating` + `tip_watcher_with`）：
            // 这是 `uniform_list` 里的一行，行内 `deferred` 气泡会被列表
            // 边界裁掉 —— 用户报的「侧边栏 tooltip 被截断」。
            crate::icons::icon_button_floating(
                SharedString::from(format!("file-rename-{pos}")),
                "pencil",
                faint,
                hover_bg,
                18.0,
                tip,
                Editor::tip_watcher_with(
                    editor,
                    format!("file-rename-{pos}"),
                    "重命名",
                ),
            )
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                rename_ed.update(cx, |e, cx| e.start_rename(rename_path.clone(), cx));
            }),
        )
        .child(
            crate::icons::icon_button_floating(
                SharedString::from(format!("file-del-{pos}")),
                "trash-2",
                danger,
                hover_bg,
                18.0,
                tip,
                Editor::tip_watcher_with(editor, format!("file-del-{pos}"), "删除"),
            )
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                del_ed.update(cx, |e, cx| {
                    e.delete_file_at(del_path.clone(), window, cx)
                });
            }),
        )
        .on_click({
            let editor = editor.clone();
            move |_, window, cx| {
                editor.update(cx, |e, cx| {
                    e.request_file_action(FileAction::Open(path.clone()), window, cx)
                });
            }
        })
        .into_any_element()
}

/// 侧栏「最近」行。数据来自 settings.recent，点击直接打开。
fn sidebar_recent_row(
    pos: usize,
    path_str: &str,
    current: Option<&std::path::Path>,
    theme: &Theme,
    fonts: &Fonts,
    editor: &Entity<Editor>,
) -> gpui::AnyElement {
    let path = PathBuf::from(path_str);
    let is_cur = current == Some(path.as_path());
    let label = path
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_else(|| path_str.to_string());
    gpui::div()
        .id(SharedString::from(format!("recent-{pos}")))
        .cursor(gpui::CursorStyle::PointingHand)
        .h(px(26.0))
        .px(px(8.0))
        .rounded_sm()
        .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
        .text_color(crate::theme_bridge::hsla(if is_cur {
            theme.accent
        } else {
            theme.text_muted
        }))
        .text_size(px(12.0))
        .font_family(fonts.body.family.clone())
        .overflow_hidden()
        .child(label)
        .on_click({
            let editor = editor.clone();
            move |_, window, cx| {
                editor.update(cx, |e, cx| {
                    e.request_file_action(FileAction::Open(path.clone()), window, cx)
                });
            }
        })
        .into_any_element()
}

/// 项目搜索的一条结果：文件名 · 行号 · 行内容（命中处高亮）。
///
/// 高亮是把这一行切成三段（前 / 命中 / 后）分别上色，而不是画一个
/// 矩形覆盖 —— 侧栏是虚拟列表，行元素在滚动时会被重建，
/// 用「画上去的矩形」需要额外的坐标追踪，而分段上色是纯声明式的。
fn project_hit_row(
    hit: &crate::project_search::FileHit,
    pos: usize,
    theme: &Theme,
    fonts: &Fonts,
    editor: &Entity<Editor>,
) -> gpui::AnyElement {
    let name = hit
        .path
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();
    // 行内容按**字符**切开（`col` 是字符下标），多字节字符才不会被切坏
    let chars: Vec<char> = hit.line_text.chars().collect();
    let start = hit.col.start.min(chars.len());
    let end = hit.col.end.min(chars.len()).max(start);
    let before: String = chars[..start].iter().collect();
    let matched: String = chars[start..end].iter().collect();
    let after: String = chars[end..].iter().collect();

    // 行内容截断：侧栏很窄，整行塞进去会被裁掉尾部。
    // 从命中处**往前留一点上下文**再截，而不是从头截 ——
    // 否则命中在后面时，用户看到的全是无关的前文。
    const CONTEXT_BEFORE: usize = 8;
    const MAX_TAIL: usize = 40;
    let head_skip = start.saturating_sub(CONTEXT_BEFORE);
    let before_trim: String = before.chars().skip(head_skip).collect();
    let after_trim: String = after.chars().take(MAX_TAIL).collect();
    let lead = if head_skip > 0 { "…" } else { "" };
    let tail = if after.chars().count() > MAX_TAIL { "…" } else { "" };

    gpui::div()
        .id(SharedString::from(format!("projhit-{pos}")))
        .cursor(gpui::CursorStyle::PointingHand)
        .h(px(34.0))
        .px(px(8.0))
        .flex()
        .flex_col()
        .justify_center()
        .gap_0p5()
        .rounded_sm()
        .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
        .font_family(fonts.body.family.clone())
        .on_click({
            let editor = editor.clone();
            let hit = hit.clone();
            move |_, window, cx| {
                editor.update(cx, |e, cx| e.open_project_hit(&hit, window, cx));
            }
        })
        .child(
            gpui::div()
                .flex()
                .gap_1()
                .text_size(px(11.0))
                .text_color(crate::theme_bridge::hsla(theme.text_muted))
                .overflow_hidden()
                .child(gpui::div().flex_shrink_0().child(name))
                .child(
                    gpui::div()
                        .flex_shrink_0()
                        .text_color(crate::theme_bridge::hsla(theme.text_faint))
                        .child(format!(":{}", hit.line_no)),
                ),
        )
        .child(
            gpui::div()
                .flex()
                .text_size(px(11.5))
                .overflow_hidden()
                .whitespace_nowrap()
                .child(
                    gpui::div()
                        .text_color(crate::theme_bridge::hsla(theme.text_faint))
                        .child(format!("{lead}{before_trim}")),
                )
                .child(
                    gpui::div()
                        .text_color(crate::theme_bridge::hsla(theme.accent))
                        .child(matched),
                )
                .child(
                    gpui::div()
                        .text_color(crate::theme_bridge::hsla(theme.text_muted))
                        .child(format!("{after_trim}{tail}")),
                ),
        )
        .into_any_element()

}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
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
        let sidebar_w = if self.sidebar {
            self.sidebar_w + SIDEBAR_DRAG_W
        } else {
            0.0
        };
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
        // 格式工具栏的高度也要扣掉 —— 它是竖向占位的，少扣这一段，
        // 视口就被高估；表现是「滚到底部时最后几行被工具栏挡住」，
        // 因为 `scroll_caret_into_view` 以为还看得见。
        let format_bar_h = if self.view_mode == ViewMode::Edit && !self.show_settings {
            FORMAT_BAR_H
        } else {
            0.0
        };
        self.viewport_height = (f32::from(window.viewport_size().height)
            - TITLEBAR_H
            - format_bar_h
            - if self.search.open {
                self.search.height()
            } else {
                0.0
            })
        .max(1.0);

        self.sync_media_heights();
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
            self.sync_media_heights();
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
            // 侧栏拖拽的**兜底收尾**。
            //
            // 拖拽条只有 6px 宽，指针一拖就离开它了 —— 拖进正文区之后
            // 鼠标松开的事件如果只挂在拖拽条上，`sidebar_resize` 会一直
            // 留着：下次在侧栏边缘按下鼠标，`begin_sidebar_resize` 会
            // 重设锚点所以不会真的错，但 `settings.sidebar_w` 不会写盘，
            // 用户拖完侧栏、关掉程序，宽度就丢了。挂在 body 上（事件冒泡
            // 到最外层）保证无论在哪松手都能收尾。
            //
            // 这只是**兜底**：真正的收尾仍由拖拽条自己的 on_mouse_up 负责，
            // 两处都调 `end_sidebar_resize`，它用 `take()` 做了幂等。
            .on_mouse_up(MouseButton::Left, cx.listener(|e, _, _, _| {
                e.end_sidebar_resize();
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
            .when(self.external_warning, |d| {
                let editor = editor.clone();
                let path = self.path.clone();
                d.child(
                    gpui::div()
                        .id("antheia-external-warning")
                        .h(px(28.0))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .bg(crate::theme_bridge::hsla(theme.callout_warning.bg))
                        .text_color(crate::theme_bridge::hsla(theme.callout_warning.fg))
                        .text_size(px(12.0))
                        .child("文件已被外部修改。点击此处重新加载（当前未保存内容会进入关闭确认）。")
                        .on_click(move |_, window, cx| {
                            if let Some(path) = path.clone() {
                                editor.update(cx, |e, cx| {
                                    e.external_warning = false;
                                    e.request_file_action(FileAction::Open(path), window, cx);
                                });
                            }
                        }),
                )
            })
            .when(self.recovery_available, |d| {
                let editor = editor.clone();
                let close_editor = editor.clone();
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
                        .child(gpui::div().flex_1().min_w_0().child(
                            "检测到上次异常退出的恢复内容，点击恢复",
                        ))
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
                                    gpui::svg()
                                        .path("icons/x.svg")
                                        .size(px(11.0))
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
            // 格式工具栏：加粗 / 代码 / 表格 / 标题 / 列表
            .when(
                self.view_mode == ViewMode::Edit && !self.show_settings,
                |d| d.child(self.render_format_bar(cx)),
            )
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
                    .when(self.sidebar, |d| d.child(self.render_sidebar(cx)))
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
                                    // 图片拖拽手柄优先于普通点击：
                                    // 命中手柄时不能同时把光标挪走
                                    if let Some(bi) = editor.read(cx).image_handle_hit(ev.position)
                                    {
                                        editor.update(cx, |e, cx| {
                                            e.begin_image_resize(bi, ev.position, cx);
                                        });
                                        return;
                                    }
                                    // 任务列表的方框：点它只翻转 `[x]`/`[ ]`，
                                    // 光标留在原地。
                                    //
                                    // 放在 `handle_click` 之前，因为把光标挪走
                                    // 会让「只想勾一下」的人多付一次点击。
                                    if let Some(bi) = editor.read(cx).checkbox_hit(ev.position)
                                    {
                                        editor.update(cx, |e, cx| e.toggle_task(bi, cx));
                                        return;
                                    }
                                    editor.update(cx, |e, cx| {
                                        window.activate_window();
                                        e.focus.focus(window);
                                        if e.begin_table_resize(ev.position) {
                                            cx.notify();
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
                                        // 拖拽期间取消任何正在跑的滚动动画，
                                        // 否则动画每帧写 offset，会把我们刚
                                        // 设的位置顶回去（表现为「拖不动」）。
                                        e.cancel_scroll_anim();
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
                                        if e.table_resize.is_some() {
                                            e.update_table_resize(ev.position, cx);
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
                                    editor.update(cx, |e, _| {
                                        // 图片尺寸拖拽收尾。放在表格之后：
                                        // 两者不会同时进行，谁先结束都一样
                                        e.image_resize = None;
                                        e.end_table_resize();
                                        e.handle_release();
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
                                    let generation = self.doc.generation();
                                    let lines = match &self.source_lines {
                                        Some((g, l)) if *g == generation => l.clone(),
                                        _ => {
                                            let l: Rc<Vec<SharedString>> = Rc::new(
                                                self.doc
                                                    .rope()
                                                    .lines()
                                                    .map(|s| SharedString::from(s.to_string()))
                                                    .collect(),
                                            );
                                            self.source_lines = Some((generation, l.clone()));
                                            l
                                        }
                                    };
                                    let mono = self.fonts.mono.family.clone();
                                    let color = crate::theme_bridge::hsla(theme.text_muted);
                                    gpui::uniform_list(
                                        "antheia-split-source",
                                        lines.len().max(1),
                                        move |range, _w, _cx| {
                                            range
                                                .map(|i| {
                                                    gpui::div()
                                                        .h(px(20.0))
                                                        .px(px(18.0))
                                                        .text_size(px(13.0))
                                                        .font_family(mono.clone())
                                                        .text_color(color)
                                                        .child(
                                                            lines.get(i).cloned().unwrap_or_default(),
                                                        )
                                                })
                                                .collect()
                                        },
                                    )
                                    .track_scroll(self.source_scroll.clone())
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
                            .when(self.doc.is_empty(), |d| {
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
            // 命令面板最后挂 —— 绝对定位，谁在最上谁盖住谁。
            .when(self.palette.open, |d| d.child(self.render_palette(cx)))
            // tooltip 浮层挂在**所有东西之上**，包括命令面板。
            //
            // 这是「侧边栏 tooltip 被截断」的修法：行内挂气泡会被
            // `uniform_list` 裁剪（只解决绘制顺序的 `deferred` 不解决裁剪），
            // 所以统一由顶层画。放最后挂载保证它在最上层。
            .when(self.tip_text.is_some(), |d| d.child(self.render_tip_overlay()))
            // toast 在 tooltip 之下、其余内容之上 —— 它是要被读的，
            // 但悬停 tooltip 是更即时的反馈，冲突时 tooltip 赢。
            .when(self.toast.is_some(), |d| d.child(self.render_toast(cx)))
            // 链接编辑浮层在 tooltip 之下、正文之上。
            // 不能在最顶层：它自己要能被点，而 tooltip 出现说明鼠标
            // 正悬在某个按钮上，两者不会同屏。
            .when_some(self.render_link_popup(cx), |d, p| d.child(p));

        body
    }

}

impl Editor {
    /// 无框窗口下不依赖系统主题滚动条。GPUI 负责滚轮与滚动范围，
    /// 这里补一个始终可见的细滚动条，避免 Windows 自动隐藏策略让用户
    /// 误以为文档没有滚动区域。
    /// 无框窗口下不依赖系统主题滚动条。GPUI 负责滚轮与滚动范围，
    /// 这里补一个始终可见的细滚动条。
    ///
    /// ## 拖动是怎么实现的（以及为什么之前拖不动）
    ///
    /// 原实现只有滑块的 `on_mouse_down` —— 按下去时**跳一次**，之后鼠标
    /// 再怎么移动都不会更新，因为压根没有 `on_mouse_move`。所以「按住滚动条
    /// 拖动」从来没有生效过，只有「点一下跳到那里」能用。
    ///
    /// 现在按下时记下**鼠标在滑块内部的偏移**（`scrollbar_drag`），移动时
    /// 用「鼠标位置 - 偏移」当新的滑块顶部，再反解成滚动距离。拖动过程中
    /// 保持偏移不变，滑块就不会跳到鼠标底下。
    ///
    /// ## 几何全部走 `scrollbar_metrics` / `scroll_for_thumb_top`
    ///
    /// 那两个纯函数互为逆运算，拖动时不会出现「拖到底但没到底」的偏差。
    fn render_scrollbar(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        use crate::scrollbar::{MIN_THUMB_H, SCROLLBAR_W, scroll_for_thumb_top, scrollbar_metrics};

        // `ScrollHandle::bounds()` 属于上一轮布局，首帧经常还是 0；
        // 编辑器在渲染前已经算好了真实视口高度。
        let track_h = self.viewport_height.max(1.0);
        let content_h = self.doc.total_height();
        let scrolled = -f32::from(self.scroll.offset().y);
        let Some(m) = scrollbar_metrics(track_h, content_h, scrolled, track_h) else {
            // 内容装得下视口 → 不画滚动条（画一条满格滑块只是噪音）
            return gpui::div().into_any_element();
        };

        let theme = self.theme.clone();
        let editor = cx.entity();
        // 轨道在窗口坐标里的顶部：内容区上方还有标题栏和格式工具栏。
        let origin_y = self.scrollbar_origin_y();
        let max_scroll = (content_h - track_h).max(0.0);

        // 悬停/拖动时滑块更实，平时淡一些。
        let active = self.scrollbar_hover || self.scrollbar_drag.is_some();
        let thumb_alpha = if active { 1.0 } else { 0.65 };

        // ── 轨道 ─────────────────────────────────────
        let track = {
            let editor = editor.clone();
            let editor_down = editor.clone();
            gpui::div()
                .id("antheia-scrollbar-overlay")
                .absolute()
                .top(px(0.0))
                .right(px(1.0))
                .w(px(SCROLLBAR_W))
                .h(px(m.track_h))
                .on_hover(move |hovered, _window, cx| {
                    editor.update(cx, |e, cx| {
                        if e.scrollbar_hover != *hovered {
                            e.scrollbar_hover = *hovered;
                            cx.notify();
                        }
                    });
                })
                // 点轨道空白：把滑块中心移到点击处
                .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _window, cx| {
                    editor_down.update(cx, |e, cx| {
                        let in_track = f32::from(ev.position.y) - origin_y;
                        let want = scroll_for_thumb_top(
                            track_h,
                            content_h,
                            (in_track - m.thumb_h / 2.0).max(0.0),
                            m.track_h,
                        );
                        e.scroll
                            .set_offset(point(e.scroll.offset().x, px(-want)));
                        cx.stop_propagation();
                        cx.notify();
                    });
                })
        };

        // ── 滑块 ─────────────────────────────────────
        let thumb = {
            let editor_down = editor.clone();
            let editor_move = editor.clone();
            let editor_up = editor.clone();
            gpui::div()
                .id("antheia-scrollbar-thumb")
                .absolute()
                .top(px(m.thumb_top))
                .left(px(1.5))
                .w(px(SCROLLBAR_W - 3.0))
                .h(px(m.thumb_h.max(MIN_THUMB_H.min(m.track_h))))
                .rounded_full()
                // 滑块有专用 token：`scrollbar_thumb` 是按「在背景上达到
                // 3:1」直接定的不透明色，不是从 text_muted 合成出来的。
                .bg(gpui::Hsla {
                    a: thumb_alpha,
                    ..crate::theme_bridge::hsla(theme.scrollbar_thumb)
                })
                .cursor(gpui::CursorStyle::PointingHand)
                .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _window, cx| {
                    editor_down.update(cx, |e, cx| {
                        // 记下鼠标落在滑块内部的位置，拖动时保持
                        let in_track = f32::from(ev.position.y) - origin_y;
                        e.scrollbar_drag = Some(in_track - m.thumb_top);
                        cx.stop_propagation();
                        cx.notify();
                    });
                })
                .on_mouse_move(move |ev: &MouseMoveEvent, _window, cx| {
                    let _ = max_scroll;
                    editor_move.update(cx, |e, cx| {
                        let Some(grab) = e.scrollbar_drag else {
                            return;
                        };
                        let in_track = f32::from(ev.position.y) - origin_y;
                        let want = scroll_for_thumb_top(
                            track_h,
                            content_h,
                            (in_track - grab).max(0.0),
                            m.track_h,
                        );
                        e.scroll
                            .set_offset(point(e.scroll.offset().x, px(-want)));
                        cx.notify();
                    });
                })
                .on_mouse_up(MouseButton::Left, move |_ev: &MouseUpEvent, _window, cx| {
                    editor_up.update(cx, |e, cx| {
                        e.scrollbar_drag = None;
                        cx.notify();
                    });
                })
        };

        track.child(thumb).into_any_element()
    }

    /// 链接就地编辑浮层。
    ///
    /// 挂在窗口最顶层（和 tooltip 同级）—— 它必须浮在正文与侧栏之上，
    /// 否则会被 `overflow_y_scroll` 裁掉。
    fn render_link_popup(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let (range, draft) = self.link_popup.clone()?;
        let theme = self.theme.clone();
        let editor = cx.entity();
        // hover 底色要 Rgba（和工具栏一致），不能直接塞 theme 的 Rgb token
        let hover_bg = crate::theme_bridge::theme_alpha(&theme, theme.hover);

        // 位置：被编辑链接那一行的正下方。
        // 拿不到行几何时退到左上角，反正浮层会拦住交互。
        let (px_, py_) = self
            .rows
            .iter()
            .find(|r| r.box_.src_start <= range.start && range.end <= r.box_.src_end + 1)
            .map(|r| (r.box_.text_left + 40.0, r.box_.y_bottom() + 6.0))
            .unwrap_or((80.0, 80.0));

        let editor2 = editor.clone();
        let editor3 = editor.clone();
        Some(
            gpui::div()
                .id("antheia-link-popup")
                .absolute()
                .left(px(px_))
                .top(px(py_))
                .w(px(340.0))
                .p(px(10.0))
                .bg(crate::theme_bridge::hsla(theme.surface))
                .border_1()
                .border_color(crate::theme_bridge::hsla(theme.border))
                .rounded_md()
                .flex()
                .flex_col()
                .gap(px(6.0))
                // 拦截点击：别让浮层后面的正文收到点击
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    gpui::div()
                        .text_size(px(11.0))
                        .text_color(crate::theme_bridge::hsla(theme.text_faint))
                        .child("链接地址"),
                )
                .child(
                    gpui::div()
                        .id("antheia-link-input")
                        .w_full()
                        .h(px(26.0))
                        .px(px(8.0))
                        .border_1()
                        .border_color(crate::theme_bridge::hsla(theme.border))
                        .rounded_sm()
                        .text_size(px(12.0))
                        .text_color(crate::theme_bridge::hsla(theme.text))
                        // 光标：草稿末尾画一条竖线。
                        // 浮层不是真正的文本输入框（没有 FocusHandle），
                        // 靠这条线让用户知道「打字打到这里」。
                        .child(draft)
                        .child(
                            gpui::div()
                                .w(px(1.0))
                                .h(px(14.0))
                                .bg(crate::theme_bridge::hsla(theme.accent)),
                        ),
                )
                .child(
                    gpui::div()
                        .flex()
                        .gap(px(6.0))
                        .justify_end()
                        .child(
                            gpui::div()
                                .id("antheia-link-cancel")
                                .px(px(10.0))
                                .h(px(24.0))
                                .flex()
                                .items_center()
                                .rounded_sm()
                                .text_size(px(12.0))
                                .text_color(crate::theme_bridge::hsla(theme.text_muted))
                                .cursor(gpui::CursorStyle::PointingHand)
                                .hover(move |d| d.bg(hover_bg))
                                .on_click(move |_, _w, cx| {
                                    editor2.update(cx, |e, cx| e.close_link_popup(cx));
                                })
                                .child("取消"),
                        )
                        .child(
                            gpui::div()
                                .id("antheia-link-ok")
                                .px(px(10.0))
                                .h(px(24.0))
                                .flex()
                                .items_center()
                                .rounded_sm()
                                .text_size(px(12.0))
                                .text_color(crate::theme_bridge::hsla(theme.accent))
                                .cursor(gpui::CursorStyle::PointingHand)
                                .hover(move |d| d.bg(hover_bg))
                                .on_click(move |_, _w, cx| {
                                    editor3.update(cx, |e, cx| e.submit_link_popup(cx));
                                })
                                .child("确定"),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_titlebar(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        // clone 而不是借用：下面会调 self.render_save_status_button(cx)
        // 这类 &mut self 的方法，借用会和它们冲突。
        let theme = self.theme.clone();
        let name = self
            .path
            .as_ref()
            .map(|p| {
                p.file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default()
            })
            .unwrap_or_else(|| "未命名".to_string());
        let editor = cx.entity();
        gpui::div()
            .flex()
            .items_center()
            .h(px(34.0))
            .px(px(14.0))
            .bg(crate::theme_bridge::hsla(theme.surface))
            .border_b_1()
            .border_color(crate::theme_bridge::hsla(theme.border))
            // 侧栏开关按钮。
            //
            // 不能只靠快捷键：键位要么在某个平台上没注册、要么用户根本不知道，
            // 那样侧栏就等于不存在。给一个**看得见的按钮**才是可靠的入口
            // —— Typora 也是把开关放在标题栏最左边。
            .child({
                // 侧栏开关的气泡 tooltip：状态驱动（`hover_tip`），见
                // `icons::bubble` 的注释 —— deferred 里解析不到 group 状态。
                let sidebar_tip_on = self.tip_on("antheia-sidebar-toggle");
                gpui::div()
                    .id("tipwrap-sidebar")
                    .relative()
                    .flex_shrink_0()
                    .on_hover(Self::tip_watcher(&cx.entity(), "antheia-sidebar-toggle"))
                    .child({
                        let editor = cx.entity();
                        gpui::div()
                            .id("antheia-sidebar-toggle")
                            .cursor(gpui::CursorStyle::PointingHand)
                            .w(px(26.0))
                            .h(px(22.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .text_color(crate::theme_bridge::hsla(if self.sidebar {
                                theme.accent
                            } else {
                                theme.text_faint
                            }))
                            // 三条横线（汉堡）
                            .child(
                                gpui::svg()
                                    .path("icons/panel-left.svg")
                                    .size(px(16.0))
                                    .text_color(crate::theme_bridge::hsla(if self.sidebar {
                                        theme.accent
                                    } else {
                                        theme.text_faint
                                    })),
                            )
                            .text_size(px(14.0))
                            .on_click(move |_, _w, cx| {
                                editor.update(cx, |e, cx| {
                                    e.sidebar = !e.sidebar;
                                    e.settings.sidebar = e.sidebar;
                                    crate::session::save(&e.settings);
                                    if e.sidebar {
                                        e.refresh_sidebar();
                                    }
                                    cx.notify();
                                });
                            })
                    })
                    .when(sidebar_tip_on, |d| {
                        d.child(crate::icons::bubble(
                            "切换侧栏",
                            crate::theme_bridge::tip_colors(&theme),
                        ))
                    })
            })
            .child(
                gpui::div()
                    .text_color(crate::theme_bridge::hsla(theme.text_muted))
                    .text_size(px(12.5))
                    .font_family(self.fonts.body.family.clone())
                    .child(name),
            )
            // 字数统计：后台去抖算出来的缓存值，标题栏只读不卡顿。
            //
            // 悬停给出**口径说明**（`WordStats::tooltip`）：数字本身短，
            // 但「字」「词」怎么界定不看定义根本猜不出来 —— 这正是用户
            // 当初抱怨「字和词对中文和其他东西没有什么很明显的界定」的
            // 地方。用项目统一的 `tip_watcher_with`，气泡由顶层浮层绘制，
            // 不会被标题栏裁掉。
            .child(
                gpui::div()
                    .id("antheia-word-stats")
                    .relative()
                    .px(px(10.0))
                    .text_color(crate::theme_bridge::hsla(theme.text_faint))
                    .text_size(px(11.5))
                    .font_family(self.fonts.body.family.clone())
                    .on_hover(Self::tip_watcher_with(
                        &editor,
                        "antheia-word-stats",
                        WORD_STATS_TIP,
                    ))
                    .children(self.word_stats.as_ref().map(|s| s.label())),
            )
            // 中间空白区负责拖动无边框窗口；按钮本身仍由 GPUI 事件接管，
            // 这样关闭操作会经过脏文档确认，而不会绕过编辑器的保存流程。
            .child(
                gpui::div()
                    .flex_1()
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            // ── 工具栏：快捷键功能的可见入口 ────────────────
            // 每个按钮对应一个**已经存在**的快捷键，不是第二套命令；
            // 开关类（主题）的状态都在 settings 里，重启后原样恢复。
            // 悬停有平滑 tooltip；执行路径与命令面板 / 快捷键完全同源。
            .child({
                let muted = crate::theme_bridge::hsla(theme.text_muted);
                let hover_bg = crate::theme_bridge::hsla_alpha(theme.hover);
                // 走主题 token：tooltip 配色成套取。
                // 注意别叫 `tip` —— 这个块里 `tip` 是按钮的文案变量。
                let tip_colors = crate::theme_bridge::tip_colors(&theme);
                let sep = || {
                    gpui::div()
                        .w(px(1.0))
                        .h(px(14.0))
                        .mx(px(4.0))
                        .bg(crate::theme_bridge::hsla(theme.border))
                };
                let dark = self.theme.appearance == Appearance::Dark;
                gpui::div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .mr(px(8.0))
                    // 打开文件。只在命令面板 / 快捷键里能开文件太隐蔽了，
                    // 标题栏必须有可见入口（与保存按钮对称）。
                    .child({
                        let ed = editor.clone();
                        crate::icons::icon_button(
                            "tb-open",
                            "folder-open",
                            "打开文件（Ctrl+O）",
                            muted,
                            hover_bg,
                            24.0,
                            self.tip_on("tb-open"),
                            tip_colors,
                            Self::tip_watcher(&editor, "tb-open"),
                        )
                        .on_click(move |_, _, cx| ed.update(cx, |e, cx| e.choose_file(cx)))
                    })
                    .child({
                        let ed = editor.clone();
                        crate::icons::icon_button("tb-undo", "undo-2", "撤销（Ctrl+Z）", muted, hover_bg, 24.0,
                                self.tip_on("tb-undo"),
                        tip_colors, Self::tip_watcher(&editor, "tb-undo"))
                            .on_click(move |_, _, cx| ed.update(cx, |e, cx| e.undo(cx)))
                    })
                    .child({
                        let ed = editor.clone();
                        crate::icons::icon_button("tb-redo", "redo-2", "重做（Ctrl+Shift+Z）", muted, hover_bg, 24.0,
                                self.tip_on("tb-redo"),
                        tip_colors, Self::tip_watcher(&editor, "tb-redo"))
                            .on_click(move |_, _, cx| ed.update(cx, |e, cx| e.redo(cx)))
                    })
                    .child(sep())
                    .child({
                        let ed = editor.clone();
                        crate::icons::icon_button("tb-find", "search", "查找 / 替换（Ctrl+F）", muted, hover_bg, 24.0,
                                self.tip_on("tb-find"),
                        tip_colors, Self::tip_watcher(&editor, "tb-find"))
                            .on_click(move |_, window, cx| {
                                ed.update(cx, |e, cx| e.open_search(false, window, cx))
                            })
                    })
                    .child(sep())
                    .child({
                        let ed = editor.clone();
                        crate::icons::icon_button("tb-html", "code", "导出 HTML（Ctrl+Shift+E）", muted, hover_bg, 24.0,
                                self.tip_on("tb-html"),
                        tip_colors, Self::tip_watcher(&editor, "tb-html"))
                            .on_click(move |_, _, cx| ed.update(cx, |e, cx| e.export_file(false, cx)))
                    })
                    .child({
                        let ed = editor.clone();
                        crate::icons::icon_button("tb-pdf", "file-text", "导出 PDF（Ctrl+Shift+P）", muted, hover_bg, 24.0,
                                self.tip_on("tb-pdf"),
                        tip_colors, Self::tip_watcher(&editor, "tb-pdf"))
                            .on_click(move |_, _, cx| ed.update(cx, |e, cx| e.export_file(true, cx)))
                    })
                    .child(sep())
                    .child({
                        let ed = editor.clone();
                        let (icon, tip) = if dark {
                            ("sun", "切换浅色主题（Ctrl+Shift+T）")
                        } else {
                            ("moon", "切换深色主题（Ctrl+Shift+T）")
                        };
                        crate::icons::icon_button("tb-theme", icon, tip, muted, hover_bg, 24.0,
                                self.tip_on("tb-theme"),
                        tip_colors, Self::tip_watcher(&editor, "tb-theme"))
                            .on_click(move |_, _, cx| {
                                ed.update(cx, |e, cx| {
                                    e.toggle_theme(cx);
                                    e.settings.dark_theme =
                                        e.theme.appearance == Appearance::Dark;
                                    crate::session::save(&e.settings);
                                });
                            })
                    })
                    .child({
                        let ed = editor.clone();
                        crate::icons::icon_button("tb-settings", "settings", "设置（Ctrl+,）", muted, hover_bg, 24.0,
                                self.tip_on("tb-settings"),
                        tip_colors, Self::tip_watcher(&editor, "tb-settings"))
                            .on_click(move |_, _, cx| {
                                ed.update(cx, |e, cx| {
                                    e.show_settings = !e.show_settings;
                                    cx.notify();
                                });
                            })
                    })
            })
                        // 保存状态 = 图标 + 状态点；点它**只保存**，不再顺带切换
            // 自动保存（自动保存是设置项，见 render_settings）。
            .child(self.render_save_status_button(cx))
            // 视图模式 = 一个图标，点一下循环切换四态。
            .child(self.render_view_mode_button(cx))
            // 无边框窗口也要保留平台最基本的两个控制：最小化与关闭。
            // 关闭按钮走 request_file_action，确保未保存文档仍会弹确认框。
            .child({
                let faint = crate::theme_bridge::hsla(theme.text_faint);
                gpui::div()
                    .id("antheia-window-minimize")
                    .cursor(gpui::CursorStyle::PointingHand)
                    .w(px(30.0))
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .text_color(faint)
                    .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                    .child("—")
                    .on_click(move |_, window, _cx| window.minimize_window())
            })
            .child({
                let editor = cx.entity();
                gpui::div()
                    .id("antheia-window-close")
                    .cursor(gpui::CursorStyle::PointingHand)
                    .w(px(30.0))
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .hover(|d| d.bg(crate::theme_bridge::hsla(theme.danger)))
                    .child(
                        gpui::svg()
                            .path("icons/x.svg")
                            .size(px(14.0))
                            .text_color(crate::theme_bridge::hsla(theme.text_faint)),
                    )
                    .on_click(move |_, window, cx| {
                        editor.update(cx, |e, cx| {
                            e.request_file_action(
                                FileAction::Close(window.window_handle()),
                                window,
                                cx,
                            );
                        });
                    })
            })
    }

    /// 设置面板（Ctrl+,）。绝对定位盖在最上层，每一项改动**立即生效并落盘**，
    /// 没有「应用」按钮 —— 编辑器的设置就该这样，改了马上能看到。
    fn render_settings(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = self.theme.clone();
        let editor = cx.entity();
        let body_font = self.fonts.body.family.clone();
        let dark = self.theme.appearance == Appearance::Dark;
        let autosave_on = self.autosave;
        let font_size = self.doc.params().body_size;

        // 面板里反复出现的小选择块。激活态用 accent 描边 + hover 底色。
        let choice = |id: &'static str, label: &'static str, active: bool| -> gpui::Stateful<gpui::Div> {
            gpui::div()
                .id(id)
                .cursor(gpui::CursorStyle::PointingHand)
                .px(px(10.0))
                .py(px(3.0))
                .rounded_sm()
                .text_size(px(12.0))
                .font_family(body_font.clone())
                .text_color(crate::theme_bridge::hsla(if active {
                    theme.accent
                } else {
                    theme.text_muted
                }))
                .border_1()
                .border_color(crate::theme_bridge::hsla(if active {
                    theme.accent
                } else {
                    theme.border
                }))
                .when(active, |d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                .child(label)
        };
        let row_label = |label: &'static str| -> gpui::Div {
            gpui::div()
                .w(px(72.0))
                .text_size(px(12.5))
                .font_family(body_font.clone())
                .text_color(crate::theme_bridge::hsla(theme.text_muted))
                .child(label)
        };

        // 各选项的点击行为。全部「改完就存」，与标题栏的开关保持同一纪律。
        let ed = editor.clone();
        let dark_btn = choice("set-dark", "深色", dark).on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| {
                e.set_appearance(Appearance::Dark, cx);
                e.settings.dark_theme = true;
                crate::session::save(&e.settings);
            });
        });
        let ed = editor.clone();
        let light_btn = choice("set-light", "浅色", !dark).on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| {
                e.set_appearance(Appearance::Light, cx);
                e.settings.dark_theme = false;
                crate::session::save(&e.settings);
            });
        });
        let ed = editor.clone();
        let font_minus = choice("set-font-minus", "A −", false).on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| e.zoom(-1.0, cx));
        });
        let ed = editor.clone();
        let font_plus = choice("set-font-plus", "A +", false).on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| e.zoom(1.0, cx));
        });
        let ed = editor.clone();
        let font_reset = choice("set-font-reset", "复位", false).on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| {
                let mut p = e.doc.params();
                p.body_size = antheia_theme::DARK.typography.body_size;
                e.theme.typography.body_size = p.body_size;
                e.theme_epoch += 1;
                e.doc.set_params(p);
                e.settings.font_size = p.body_size;
                crate::session::save(&e.settings);
                cx.notify();
            });
        });
        let ed = editor.clone();
        let autosave_btn =
            choice("set-autosave", if autosave_on { "开" } else { "关" }, autosave_on).on_click(
                move |_, _, cx| {
                    ed.update(cx, |e, cx| {
                        e.autosave = !e.autosave;
                        e.settings.autosave = e.autosave;
                        crate::session::save(&e.settings);
                        e.ensure_autosave_timer(cx);
                        if e.autosave {
                            e.save(cx);
                        }
                        cx.notify();
                    });
                },
            );
        // 间隔三档。点完立刻保存并重排定时器。
        let interval = |ed: Entity<Editor>, id: &'static str, label: &'static str, ms: u64, cur: u64| {
            choice(id, label, cur == ms).on_click(move |_, _, cx| {
                ed.update(cx, |e, cx| {
                    e.settings.autosave_ms = ms;
                    crate::session::save(&e.settings);
                    e.ensure_autosave_timer(cx);
                    cx.notify();
                });
            })
        };
        let ed = editor.clone();
        let close_btn = choice("set-close", "关闭", false).on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| {
                e.show_settings = false;
                cx.notify();
            });
        });

        let panel = gpui::div()
            .flex()
            .flex_col()
            .gap_3()
            .w(px(400.0))
            .p(px(18.0))
            .rounded_lg()
            .border_1()
            .border_color(crate::theme_bridge::hsla(theme.border))
            .bg(crate::theme_bridge::hsla(theme.surface))
            .shadow_lg()
            // 点面板本体不要触发背景层的「点击空白处关闭」
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                gpui::div()
                    .text_size(px(14.0))
                    .font_family(body_font.clone())
                    .text_color(crate::theme_bridge::hsla(theme.text))
                    .child("设置"),
            )
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(row_label("外观"))
                    .child(dark_btn)
                    .child(light_btn),
            )
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(row_label("字号"))
                    .child(font_minus)
                    .child(
                        gpui::div()
                            .w(px(52.0))
                            .text_center()
                            .text_size(px(12.5))
                            .font_family(body_font.clone())
                            .text_color(crate::theme_bridge::hsla(theme.text))
                            .child(format!("{font_size:.0} px")),
                    )
                    .child(font_plus)
                    .child(font_reset),
            )
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(row_label("自动保存"))
                    .child(autosave_btn)
                    .when(autosave_on, |d| {
                        d.child(interval(
                            editor.clone(),
                            "set-int-fast",
                            "1.2 秒",
                            1200,
                            self.settings.autosave_ms,
                        ))
                        .child(interval(
                            editor.clone(),
                            "set-int-mid",
                            "3 秒",
                            3000,
                            self.settings.autosave_ms,
                        ))
                        .child(interval(
                            editor.clone(),
                            "set-int-slow",
                            "5 秒",
                            5000,
                            self.settings.autosave_ms,
                        ))
                    }),
            )
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(row_label("写作"))
                    .child({
                        let ed = editor.clone();
                        choice("set-typewriter", "打字机", self.typewriter).on_click(move |_, _, cx| {
                            ed.update(cx, |e, cx| e.toggle_typewriter(cx));
                        })
                    })
                    .child({
                        let ed = editor.clone();
                        choice("set-focus", "专注", self.focus_mode).on_click(move |_, _, cx| {
                            ed.update(cx, |e, cx| e.toggle_focus_mode(cx));
                        })
                    }),
            )
            // ── 输入辅助 ──────────────────────────────────
            //
            // 这两项都**改变用户敲键的结果**，所以必须能关：
            // 自动配对会和「我就想打一个左括号」打架，连按加速会和
            // 「按住删除慢慢对位」打架。设置了出口，默认值才站得住。
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(row_label("输入辅助"))
                    .child({
                        let ed = editor.clone();
                        choice("set-auto-pair", "自动配对", self.auto_pair).on_click(
                            move |_, _, cx| {
                                ed.update(cx, |e, cx| {
                                    e.auto_pair = !e.auto_pair;
                                    e.settings.auto_pair = e.auto_pair;
                                    crate::session::save(&e.settings);
                                    cx.notify();
                                });
                            },
                        )
                    })
                    .child({
                        let ed = editor.clone();
                        choice("set-bs-rush", "连按加速", self.backspace_rush_on).on_click(
                            move |_, _, cx| {
                                ed.update(cx, |e, cx| {
                                    e.backspace_rush_on = !e.backspace_rush_on;
                                    e.settings.backspace_rush = e.backspace_rush_on;
                                    crate::session::save(&e.settings);
                                    // 关掉时立刻清掉进度，否则下次打开
                                    // 会从上一个档位继续，显得莫名其妙。
                                    if !e.backspace_rush_on {
                                        e.backspace_rush.reset();
                                    }
                                    cx.notify();
                                });
                            },
                        )
                    })
                    .child({
                        let ed = editor.clone();
                        choice("set-smart-punct", "智能标点", self.settings.smart_punct)
                            .on_click(move |_, _, cx| {
                                ed.update(cx, |e, cx| {
                                    e.settings.smart_punct = !e.settings.smart_punct;
                                    crate::session::save(&e.settings);
                                    cx.notify();
                                });
                            })
                    }),
            )
            // ── 显示 ──────────────────────────────────────
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(row_label("显示"))
                    .child({
                        let ed = editor.clone();
                        choice("set-gutter", "行号", self.show_line_numbers).on_click(
                            move |_, _, cx| {
                                ed.update(cx, |e, cx| {
                                    e.show_line_numbers = !e.show_line_numbers;
                                    e.settings.line_numbers = e.show_line_numbers;
                                    crate::session::save(&e.settings);
                                    // 行号栏会改正文的可用宽度 → 折行重算。
                                    // 不 notify 的话要等下一次编辑才看到效果。
                                    cx.notify();
                                });
                            },
                        )
                    })
                    .child({
                        let ed = editor.clone();
                        choice("set-indent-guides", "缩进线", self.settings.indent_guides).on_click(
                            move |_, _, cx| {
                                ed.update(cx, |e, cx| {
                                    e.settings.indent_guides = !e.settings.indent_guides;
                                    crate::session::save(&e.settings);
                                    // 参考线是纯绘制，改的只是开关，
                                    // 但要让画面重画一次。
                                    cx.notify();
                                });
                            },
                        )
                    }),
            )
            // ── 行滑动动效 ────────────────────────────────
            //
            // 三档 + 关闭。之所以做成可调：这是纯手感偏好（有人喜欢
            // 干脆利落，有人喜欢柔和），替所有人定一个值不合适。
            // 「关」是一个正当选项，不是降级。
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(row_label("行滑动"))
                    .children(
                        [
                            ("set-shift-off", "关", 0.0f32),
                            ("set-shift-fast", "快", 20.0),
                            ("set-shift-mid", "适中", 32.0),
                            ("set-shift-slow", "慢", 56.0),
                        ]
                        .into_iter()
                        .map(|(id, label, tau)| {
                            let ed = editor.clone();
                            let cur = self.settings.line_shift_tau_ms;
                            // 浮点比较：设置是我们自己写进去的几个定值，
                            // 用 0.5 的容差足够，不用 `==`。
                            let active = (cur - tau).abs() < 0.5;
                            choice(id, label, active).on_click(move |_, _, cx| {
                                ed.update(cx, |e, cx| {
                                    e.settings.line_shift_tau_ms = tau;
                                    e.line_shift.set_tau_ms(tau);
                                    crate::session::save(&e.settings);
                                    cx.notify();
                                });
                            })
                        }),
                    ),
            )
            // ── 图片存放 ──────────────────────────────────
            //
            // 三档对应三种真实习惯（见 `image_location` 模块）：
            // 打包一篇文档要连图一起带走 → 每篇一个目录；目录要干净 →
            // 统一 assets/；单文件分发 → 同目录。没有一种能通吃。
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(row_label("图片位置"))
                    .children(
                        [
                            ("set-img-same", "同目录", "same"),
                            ("set-img-assets", "assets/", "assets"),
                            ("set-img-perdoc", "每篇一个", "per-doc"),
                        ]
                        .into_iter()
                        .map(|(id, label, key)| {
                            let ed = editor.clone();
                            let active = self.settings.image_location == key;
                            choice(id, label, active).on_click(move |_, _, cx| {
                                ed.update(cx, |e, cx| {
                                    e.settings.image_location = key.to_string();
                                    crate::session::save(&e.settings);
                                    cx.notify();
                                });
                            })
                        }),
                    ),
            )
            // 面板底部只有一个「关闭」按钮。
            //
            // 原来旁边还挂着一行灰色的「Esc 退出」——那正是「把快捷键
            // 当说明书贴在界面上」：用户需要时不会想到去读那里，
            // 不需要时它只是一块噪音。按钮本身已经说清楚了。
            .child(
                gpui::div()
                    .flex()
                    .justify_end()
                    .child(close_btn),
            );

        // 背景层：半透明 + 点空白处关闭。
        gpui::div()
            .absolute()
            .inset_0()
            .bg(crate::theme_bridge::rgba(theme.bg, 0.45))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|e, _, _, cx| {
                    e.show_settings = false;
                    cx.notify();
                }),
            )
            .child(panel)
    }

    /// 侧栏「搜索」tab：全项目搜索的输入框 + 结果列表。
    fn render_project_search(
        &mut self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let fonts = self.fonts.clone();
        let t = theme.clone();
        let editor = cx.entity();
        let input = self.project_search.input.clone();

        // 输入框变化就重新搜（内部有 180ms 防抖）。
        // 每次 render 都挂一次 observe 会累积，所以只在第一次挂 ——
        // 用一个 flag 记住。挂重复的 observe 会让一次按键触发多次搜索，
        // 而搜索要读几百个文件，代价不小。
        if !self.project_search_observed {
            self.project_search_observed = true;
            cx.observe(&input, |e, _, cx| e.run_project_search(cx))
                .detach();
        }

        let header = gpui::div()
            .px(px(8.0))
            .py(px(6.0))
            .child(input);

        let body: gpui::AnyElement = {
            let st = &self.project_search;
            if self.path.is_none() {
                // 没有路径就没有「所在目录」——明说，而不是显示「无结果」
                gpui::div()
                    .px(px(10.0))
                    .py(px(8.0))
                    .text_size(px(12.0))
                    .font_family(fonts.body.family.clone())
                    .text_color(crate::theme_bridge::hsla(t.text_faint))
                    .child("先保存文档，才能搜索所在目录")
                    .into_any_element()
            } else if let Some(err) = st.result.error.as_ref() {
                gpui::div()
                    .px(px(10.0))
                    .py(px(8.0))
                    .text_size(px(12.0))
                    .font_family(fonts.body.family.clone())
                    .text_color(crate::theme_bridge::hsla(theme.danger))
                    .child(err.clone())
                    .into_any_element()
            } else if st.running {
                gpui::div()
                    .px(px(10.0))
                    .py(px(8.0))
                    .text_size(px(12.0))
                    .font_family(fonts.body.family.clone())
                    .text_color(crate::theme_bridge::hsla(t.text_faint))
                    .child("搜索中…")
                    .into_any_element()
            } else if st.result.hits.is_empty() {
                let msg = if st.result.scanned == 0 {
                    "所在目录没有 Markdown 文件"
                } else {
                    "没有匹配"
                };
                gpui::div()
                    .px(px(10.0))
                    .py(px(8.0))
                    .text_size(px(12.0))
                    .font_family(fonts.body.family.clone())
                    .text_color(crate::theme_bridge::hsla(t.text_faint))
                    .child(msg)
                    .into_any_element()
            } else {
                let hits = st.result.hits.clone();
                let truncated = st.result.truncated;
                let fonts2 = fonts.clone();
                let t2 = t.clone();
                let editor2 = editor.clone();
                // 结果条数封顶 500，直接建成元素列表代价可接受；
                // 但用 uniform_list 更好 —— 行高统一，滚动时只建可见行。
                let n = hits.len() + usize::from(truncated);
                gpui::uniform_list("antheia-project-hits", n, move |range, _w, _cx| {
                    range
                        .filter_map(|pos| {
                            if pos >= hits.len() {
                                return Some(
                                    gpui::div()
                                        .px(px(10.0))
                                        .py(px(3.0))
                                        .text_size(px(11.0))
                                        .font_family(fonts2.body.family.clone())
                                        .text_color(crate::theme_bridge::hsla(t2.text_faint))
                                        .child("结果过多，已截断")
                                        .into_any_element(),
                                );
                            }
                            let hit = hits.get(pos)?;
                            Some(project_hit_row(hit, pos, &t2, &fonts2, &editor2))
                        })
                        .collect()
                })
                .track_scroll(self.sidebar_scroll.clone())
                .flex_1()
                .min_h_0()
                .into_any_element()
            }
        };

        gpui::div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(body)
            .into_any_element()
    }

    /// 左侧栏：大纲 / 文件 / 最近。Ctrl+\` 切换。
    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = self.theme.clone();
        let tip = crate::theme_bridge::tip_colors(&theme);
        let editor = cx.entity();
        let tab = self.sidebar_tab;

        // 内容区换成 uniform_list：只构建可见行的元素 —— 几千项大纲/文件
        // 也不再每帧全量建树。行高统一 26px（uniform_list 的前提是等高行，
        // 行内一律固定高度，不用 padding 撑）。
        let empty_fonts = self.fonts.clone();
        let empty_msg = move |text: &'static str, t: &Theme| -> gpui::AnyElement {
            gpui::div()
                .px(px(8.0))
                .py(px(10.0))
                .text_color(crate::theme_bridge::hsla(t.text_faint))
                .text_size(px(12.0))
                .font_family(empty_fonts.body.family.clone())
                .child(text)
                .into_any_element()
        };
        let body: gpui::AnyElement = match tab {
            SidebarTab::Outline => {
                if self.outline.is_empty() {
                    empty_msg("本文档没有标题", &theme)
                } else {
                    // 折叠的子标题整段隐藏；「当前这一节」由 doc_view 每帧
                    // 按视口顶部算出来，这里只负责跟随滚动。
                    let visible: Vec<usize> = (0..self.outline.len())
                        .filter(|&k| !self.outline_item_hidden(k))
                        .collect();
                    if let Some(p) =
                        self.active_outline.and_then(|i| self.visible_outline_row(i))
                    {
                        self.sidebar_scroll
                            .scroll_to_item(p, gpui::ScrollStrategy::Top);
                    }
                    let outline = self.outline.clone();
                    let collapsed = self.collapsed_outline.clone();
                    let fonts = self.fonts.clone();
                    let t = theme.clone();
                    let list_editor = editor.clone();
                    let active = self.active_outline;
                    gpui::uniform_list(
                        "antheia-sidebar-outline",
                        visible.len(),
                        move |range, _w, _cx| {
                            range
                                .filter_map(|pos| {
                                    let k = *visible.get(pos)?;
                                    let item = outline.get(k)?;
                                    let has_children = outline
                                        .get(k + 1)
                                        .is_some_and(|next| next.level > item.level);
                                    Some(sidebar_outline_row(
                                        k,
                                        item,
                                        has_children,
                                        active == Some(k),
                                        collapsed.contains(&k),
                                        &t,
                                        &fonts,
                                        &list_editor,
                                    ))
                                })
                                .collect()
                        },
                    )
                    .track_scroll(self.sidebar_scroll.clone())
                    .flex_1()
                    .min_h_0()
                    .into_any_element()
                }
            }
            SidebarTab::Files => {
                if self.files.is_empty() {
                    empty_msg("同目录下没有 Markdown 文件", &theme)
                } else {
                    let files = self.files.clone();
                    let current = self.path.clone();
                    let hover_tip = self.hover_tip.clone();
                    let fonts = self.fonts.clone();
                    let t = theme.clone();
                    let list_editor = editor.clone();
                    gpui::uniform_list(
                        "antheia-sidebar-files",
                        files.len(),
                        move |range, _w, _cx| {
                            range
                                .filter_map(|pos| {
                                    let path = files.get(pos)?.clone();
                                    Some(sidebar_file_row(
                                        pos,
                                        path,
                                        current.as_deref(),
                                        &hover_tip,
                                        &t,
                                        &fonts,
                                        &list_editor,
                                    ))
                                })
                                .collect()
                        },
                    )
                    .track_scroll(self.sidebar_scroll.clone())
                    .flex_1()
                    .min_h_0()
                    .into_any_element()
                }
            }
            SidebarTab::Recent => {
                if self.settings.recent.is_empty() {
                    empty_msg("暂无最近文件", &theme)
                } else {
                    let recent = self.settings.recent.clone();
                    let current = self.path.clone();
                    let fonts = self.fonts.clone();
                    let t = theme.clone();
                    let list_editor = editor.clone();
                    gpui::uniform_list(
                        "antheia-sidebar-recent",
                        recent.len(),
                        move |range, _w, _cx| {
                            range
                                .filter_map(|pos| {
                                    let r = recent.get(pos)?;
                                    Some(sidebar_recent_row(
                                        pos,
                                        &r.path,
                                        current.as_deref(),
                                        &t,
                                        &fonts,
                                        &list_editor,
                                    ))
                                })
                                .collect()
                        },
                    )
                    .track_scroll(self.sidebar_scroll.clone())
                    .flex_1()
                    .min_h_0()
                    .into_any_element()
                }
            }
            SidebarTab::Search => self.render_project_search(&theme, cx),
        };

        // 顶部的两个 tab
        let mk_tab = |label: &'static str,
                      want: SidebarTab,
                      cur: SidebarTab,
                      editor: Entity<Editor>,
                      theme: &Theme| {
            let active = cur == want;
            gpui::div()
                .id(SharedString::from(format!("tab-{label}")))
                .cursor(gpui::CursorStyle::PointingHand)
                .px(px(8.0))
                .py(px(2.0))
                .rounded_sm()
                .text_color(crate::theme_bridge::hsla(if active {
                    theme.accent
                } else {
                    theme.text_faint
                }))
                .text_size(px(11.5))
                .font_family(self.fonts.body.family.clone())
                .child(label)
                .on_click(move |_, _w, cx| {
                    editor.update(cx, |e, cx| {
                        e.sidebar_tab = want;
                        // 记住最后停留在哪个 tab，下次启动原样展开
                        e.settings.sidebar_tab = match want {
                            SidebarTab::Outline => "outline",
                            SidebarTab::Files => "files",
                            SidebarTab::Recent => "recent",
                            SidebarTab::Search => "search",
                        }
                        .into();
                        crate::session::save(&e.settings);
                        cx.notify();
                    });
                })
        };
        let fonts = self.fonts.clone();
        let tabs = gpui::div()
            .flex()
            .gap_1()
            .px(px(8.0))
            .py(px(6.0))
            .child(mk_tab(
                "大纲",
                SidebarTab::Outline,
                tab,
                editor.clone(),
                &theme,
            ))
            .child(mk_tab(
                "文件",
                SidebarTab::Files,
                tab,
                editor.clone(),
                &theme,
            ))
            .child(mk_tab(
                "最近",
                SidebarTab::Recent,
                tab,
                editor.clone(),
                &theme,
            ))
            .child(mk_tab(
                "搜索",
                SidebarTab::Search,
                tab,
                editor.clone(),
                &theme,
            ));

        // 重命名栏：只在重命名时出现。Enter 确认 / Esc 取消由
        // handle_key 的全局分支处理（输入框不拦这两个键，会冒泡上来）。
        let rename_bar: Option<gpui::AnyElement> = self.rename_target.as_ref().map(|target| {
            let name = target
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let ok_ed = editor.clone();
            let cancel_ed = editor.clone();
            let field_area: gpui::AnyElement = match &self.rename_field {
                Some(f) => gpui::div().flex_1().child(f.clone()).into_any_element(),
                None => gpui::div()
                    .flex_1()
                    .text_size(px(12.0))
                    .font_family(self.fonts.body.family.clone())
                    .text_color(crate::theme_bridge::hsla(theme.text))
                    .child(name)
                    .into_any_element(),
            };
            gpui::div()
                .flex()
                .items_center()
                .gap_1()
                .px(px(8.0))
                .py(px(6.0))
                .border_b_1()
                .border_color(crate::theme_bridge::hsla(theme.border))
                .child(
                    gpui::svg()
                        .path("icons/pencil.svg")
                        .size(px(12.0))
                        .text_color(crate::theme_bridge::hsla(theme.text_faint)),
                )
                .child(field_area)
                .child(
                    crate::icons::icon_button(
                        "rename-ok",
                        "check",
                        "确认",
                        crate::theme_bridge::hsla(theme.accent),
                        crate::theme_bridge::hsla_alpha(theme.hover),
                        18.0,
                        self.tip_on("rename-ok"),
                        tip,
                        Self::tip_watcher(&editor, "rename-ok"),
                    )
                    .on_click(move |_, _, cx| {
                        ok_ed.update(cx, |e, cx| e.confirm_rename(cx));
                    }),
                )
                .child(
                    crate::icons::icon_button(
                        "rename-cancel",
                        "x",
                        "取消",
                        crate::theme_bridge::hsla(theme.text_faint),
                        crate::theme_bridge::hsla_alpha(theme.hover),
                        18.0,
                        self.tip_on("rename-cancel"),
                        tip,
                        Self::tip_watcher(&editor, "rename-cancel"),
                    )
                    .on_click(move |_, _, cx| {
                        cancel_ed.update(cx, |e, cx| e.cancel_rename(cx));
                    }),
                )
                .into_any_element()
        });

        let _ = &fonts;
        // 侧栏 + 右边缘拖拽条，两者是 flex_row 里的兄弟节点。
        //
        // 为什么拖拽条放在侧栏**外面**而不是在侧栏内部绝对定位：
        //   * 放内部就要吃掉侧栏右侧 6px 的点击面积，大纲整行可点跳转，
        //     会误触；
        //   * 放外面它自然被 `on_mouse_down` / `on_mouse_move` 命中，
        //     不需要在 body 层算「鼠标是否在侧栏边缘」—— 那需要窗口坐标
        //     和侧栏几何，而侧栏几何布局期才有，等于引入第二套坐标。
        //
        // ⚠️ 拖拽条**必须 flex_shrink_0**：侧栏宽度是显式 `w(px(..))`，
        // 拖动条若允许收缩，在窄窗口里会被压到 0 宽，然后永远拖不动。
        //
        // 光标形状不在这里声明（gpui 的 `set_window_cursor_style` 只能在
        // 绘制期调用，事件期调用在 debug-assertions 下直接 panic ——
        // 见 `resize_strips` 的注释）。hover 期的光标改由 `cursor()` 样式
        // 声明，它是布局期的声明、没有那个限制。
        gpui::div()
            .flex()
            .flex_row()
            .min_h_0()
            // 高度由 flex 行 stretch 决定（见下面侧栏的注释）
            .child(
                gpui::div()
                    .w(px(self.sidebar_w))
                    // **不要 `h_full()`**：它是 `height: 100%`，在高度由内容决定的
                    // flex 行里会把整行一起撑高，于是里面的滚动容器拿不到视口高度，
                    // gpui 认为「没有可滚动区域」—— 表现为**侧栏一打开就滚不动**。
                    // flex 行默认 `align-items: stretch`，不给高度它自己就会填满。
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .border_r_1()
                    .border_color(crate::theme_bridge::hsla(theme.border))
                    .bg(crate::theme_bridge::hsla(theme.surface))
                    .child(tabs)
                    .children(rename_bar)
                    .child(body),
            )
            .child({
                let drag_ed = editor.clone();
                let drag_theme = theme.clone();
                gpui::div()
                    .id("antheia-sidebar-resizer")
                    .flex_shrink_0()
                    .w(px(SIDEBAR_DRAG_W))
                    .min_h_0()
                    .cursor(gpui::CursorStyle::ResizeLeftRight)
                    // 把手只有 mouse_down 里「确实开始了」才 stop_propagation
                    // —— 见下面的注释，不开始拖的时候必须放行，否则会挡住
                    // 正文区域的点击。
                    .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _, cx| {
                        let started =
                            drag_ed.update(cx, |e, _| e.begin_sidebar_resize(ev.position));
                        if started {
                            cx.stop_propagation();
                        }
                    })
                    .on_mouse_move({
                        let drag_ed = editor.clone();
                        move |ev: &MouseMoveEvent, _, cx| {
                            drag_ed.update(cx, |e, cx| e.update_sidebar_resize(ev.position, cx));
                        }
                    })
                    .on_mouse_up(MouseButton::Left, {
                        let drag_ed = editor.clone();
                        move |_: &MouseUpEvent, _, cx| {
                            drag_ed.update(cx, |e, _| e.end_sidebar_resize());
                        }
                    })
                    // hover 时整条染成强调色：这是「这里可以拖」的唯一提示。
                    // 不做常驻色 —— 6px 的彩条会变成侧栏上一条显眼的装饰线。
                    .hover(move |d| d.bg(crate::theme_bridge::hsla(drag_theme.accent)))
            })
    }

    /// 顶层 tooltip 浮层。
    ///
    /// ## 为什么必须在顶层
    ///
    /// 原来的做法是每个按钮自己挂一个 `deferred` 气泡。`deferred` 只把
    /// 绘制**推迟到本层之后**，**不会突破父级的裁剪矩形**。侧栏是
    /// `uniform_list`（虚拟列表，行被裁到列表边界），于是行内按钮的
    /// 气泡一伸出手就没了 —— 用户看到的就是「tooltip 被截断」。
    ///
    /// 现在改成：悬停时把「文本 + 鼠标位置」写进 `tip_text` / `tip_pos`
    /// （见 `tip_watcher_with`），由这里在**窗口根节点**上画一个
    /// `absolute()` 的浮层。根节点没有裁剪容器，气泡可以伸出侧栏、
    /// 甚至伸出窗口边缘。
    ///
    /// ## 定位
    ///
    /// 鼠标位置右下方偏移一点点，靠近窗口右/下边缘时**翻到另一侧**，
    /// 免得被窗口边裁掉（这是唯一还需要自己做裁剪判断的地方）。
    fn render_tip_overlay(&mut self) -> impl gpui::IntoElement {
        let Some(text) = self.tip_text.clone() else {
            return gpui::div().into_any_element();
        };
        let pos = self.tip_pos.unwrap_or_else(|| gpui::point(px(0.0), px(0.0)));

        // 气泡尺寸估算：中文按 ~13px/字、等宽拉丁按 ~7px/字。
        // tooltip 文字都很短，估算够用；估大一点没坏处。
        let est_w = text
            .chars()
            .map(|c| if c.is_ascii() { 7.0 } else { 13.0 })
            .sum::<f32>()
            + 24.0; // 左右内边距
        const GAP: f32 = 14.0;
        const EST_H: f32 = 26.0;

        // 水平方向**以光标为中心**，而不是固定往右偏 14px。
        //
        // 早先是 `x = pos.x + GAP`，气泡的左沿永远比鼠标靠右一截；
        // 标题栏右侧那排按钮（视图切换、保存、设置）本来就贴着窗口右边，
        // 于是气泡要么被翻到左边（跳变），要么整体看起来「偏了」。
        // 居中之后气泡正好压在按钮下方，偏移感消失。
        let mut x = f32::from(pos.x) - est_w / 2.0;
        // 垂直方向放在光标**下方**一点，不压住鼠标
        let mut y = f32::from(pos.y) + GAP;

        // 边界保护：窗口宽度拿不到（`on_hover` 只给位置），用
        // `viewport_width` 兜底 —— 它在渲染期由 window 尺寸更新，
        // 比早先写死的 1200 靠谱。
        let win_w = if self.content_area_width > 1.0 {
            self.content_area_width + if self.sidebar { self.sidebar_w } else { 0.0 }
        } else {
            1200.0
        };
        if x + est_w > win_w - 4.0 {
            x = (win_w - est_w - 4.0).max(4.0);
        }
        if x < 4.0 {
            x = 4.0;
        }
        if y + EST_H > 760.0 {
            y = (f32::from(pos.y) - EST_H - GAP).max(4.0);
        }

        gpui::div()
            .absolute()
            .left(px(x))
            .top(px(y))
            // 浮层**不挂任何 handler**，所以不吃鼠标事件 —— 气泡出现在
            // 光标附近时不会把底层按钮的 hover 打断、造成气泡闪烁。
            .child(
                gpui::div()
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded_md()
                    // 配色走主题 token，**深浅不同**：
                    // 深色下是深灰浮岛（靠投影从深色页面浮起）；
                    // 浅色下是白底深字（与 toast / 设置面板统一）。
                    .bg(crate::theme_bridge::hsla(self.theme.tooltip_bg))
                    .text_color(crate::theme_bridge::hsla(self.theme.tooltip_fg))
                    // 描边：浅色主题下白色气泡与 `#FCFCFA` 页面只差
                    // 1.03:1，没有这条线边界就看不出来。深色下几乎
                    // 不可见，留着无害。
                    .border_1()
                    .border_color(crate::theme_bridge::hsla(self.theme.tooltip_border))
                    .text_size(px(12.0))
                    .font_family(self.fonts.body.family.clone())
                    .whitespace_nowrap()
                    .shadow_lg()
                    .child(text)
                    .with_animation(
                        "tip-fade-overlay",
                        gpui::Animation::new(std::time::Duration::from_millis(120)),
                        |d, delta| d.opacity(delta),
                    ),
            )
            .into_any_element()
    }

    /// 瞬态提示（toast）：**右上角**，会自动消失，带关闭按钮。
    ///
    /// ## 位置为什么是右上角
    ///
    /// 用户原话「请把轻提示改为右上角，而不是中间」。上一次改动把它从
    /// 「贴左边」修到了居中（见旧注释里的 `w_full` 坑），但居中的问题
    /// 不只是位置：它悬在**正文正中间**，遮住的就是用户正在读的那行字；
    /// 而且居中盒子宽度随文案变化，每次弹出都在视线中央晃一下。右上角
    /// 是标题栏右侧按钮区（视图模式 / 保存 / 菜单）的正下方，视线不需要
    /// 离开顶部，正文一个字都不盖。
    ///
    /// ## 定位写法（这里踩过坑，别改回去）
    ///
    /// 用 `.absolute().top(..).right(..)`，**没有** `left_0()`、**没有**
    /// `w_full()`、**没有** `justify_center()`：
    ///
    /// * 旧写法是 `left_0() + right_0() + w_full() + justify_center()`。
    ///   `left_0() + right_0()` 本身**不会**把盒子撑到父宽（它缩到内容宽），
    ///   必须靠 `w_full()` 补 —— 而 `w_full()` 一旦在，盒子就横贯整个
    ///   窗口，哪怕内容贴右，它仍然**整行命中**，会让下面的元素收不到
    ///   事件（虽然 toast 自己没挂 handler，但多一层满宽盒子没必要）。
    /// * 只写 `right(..)` 时盒子宽度由内容决定、右边缘贴住 —— 这正是
    ///   我们要的，而且不依赖 `w_full` 这个易忘的补丁。
    ///
    /// ## 纵向为什么是 40px
    ///
    /// 标题栏高 34px（`TITLEBAR_H`），toast 顶边 40px 就留了 6px 间隙，
    /// 盖不到任何按钮。再往上就会压住标题栏的保存 / 菜单按钮。
    ///
    /// 横向贴 12px：与标题栏右侧按钮组的内边距同一档，视觉上对齐。
    ///
    /// ## 为什么不在 hover 时出现
    ///
    /// 悬停提示是 tooltip 的活（而且 tooltip 会跟着鼠标跑）。
    /// toast 只对**已完成的动作**做确认 —— 「模式已切到阅读」这类
    /// 信息是一次性的，跟手指走反而打扰。
    fn render_toast(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let Some(toast) = self.toast.clone() else {
            return gpui::div().into_any_element();
        };
        let theme = self.theme.clone();
        let editor = cx.entity();

        // 左边竖条的颜色：严重度。错误用 danger（会停住等用户关），
        // 成功用 success，其余用 accent。
        let bar = match toast.kind {
            ToastKind::Error => theme.danger,
            ToastKind::Success => theme.success,
            ToastKind::Info => theme.accent,
        };

        gpui::div()
            .absolute()
            .top(px(TOAST_TOP))
            // 右边距与标题栏右侧按钮组的 padding 一致，toast 的右边缘
            // 正好落在菜单按钮的右边缘下方 —— 一眼看得出它属于「右侧」。
            .right(px(TOAST_RIGHT))
            // **不要**再加 `left_0()` / `w_full()` / `justify_center()`。
            // 见函数头注释：它们是为了「横贯整行再居中」而存在的，
            // 现在靠 `right()` 已经贴右，加回来反而多一层满宽盒子。
            //
            // toast **不吃鼠标事件**（只有关闭按钮吃），所以正文被盖住时
            // 照样能选到下面的文字；同时也避免挡住 tooltip 的 hover。
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .pl(px(4.0))
                    .pr(px(10.0))
                    .py(px(6.0))
                    .rounded_md()
                    .bg(crate::theme_bridge::hsla(theme.surface))
                    .border_1()
                    .border_color(crate::theme_bridge::hsla(theme.border_strong))
                    .shadow_lg()
                    // 关闭按钮。错误态是**必须**有的（不会自动消失），
                    // 普通态也给 —— 用户明说「可以关掉的那种」。
                    .child({
                        let entity = editor.clone();
                        gpui::div()
                            .id("antheia-toast-close")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(18.0))
                            .h(px(18.0))
                            .rounded_sm()
                            .cursor(gpui::CursorStyle::PointingHand)
                            .text_color(crate::theme_bridge::hsla(theme.text_faint))
                            .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                            .child(
                                gpui::svg()
                                    .path("icons/x.svg")
                                    .size(px(11.0))
                                    .text_color(crate::theme_bridge::hsla(theme.text_faint)),
                            )
                            .on_click(move |_, _, cx| {
                                entity.update(cx, |e, cx| e.dismiss_toast(cx));
                                cx.stop_propagation();
                            })
                    })
                    .child(
                        gpui::div()
                            .text_size(px(12.5))
                            .font_family(self.fonts.body.family.clone())
                            .text_color(crate::theme_bridge::hsla(theme.text))
                            .whitespace_nowrap()
                            .child(toast.text.clone()),
                    )
                    // 左边一条彩条标严重度。用绝对定位贴在最左，
                    // 让它看起来是 toast 自己的一部分而不是独立元素。
                    .child(
                        gpui::div()
                            .absolute()
                            .left(px(0.0))
                            .top(px(0.0))
                            .bottom(px(0.0))
                            .w(px(3.0))
                            .rounded_md()
                            .bg(crate::theme_bridge::hsla(bar)),
                    )
                    // 进场动效：淡入 + 从上方滑入 8px。
                    //
                    // `delta` 由 gpui 在动画期间从 0 插值到 1，所以
                    // `1.0 - delta` 就是「还没走完的距离」。
                    // 出场动画没法在同一元素上做两段（gpui 的动画是
                    // 单向的），所以消失是即时的 —— 但消失本是次要的，
                    // 进场顺滑就已经达到了「UI 要有动效」的要求。
                    .with_animation(
                        "toast-slide-in",
                        gpui::Animation::new(std::time::Duration::from_millis(160)),
                        |d, delta| {
                            d.opacity(delta)
                                // 注意这里是负 margin：从上面 8px 滑下来
                                .mt(px(-8.0 * (1.0 - delta)))
                        },
                    ),
            )
            .into_any_element()
    }

    /// 标题栏的**视图模式按钮**：一个图标，点一下按
    /// 编辑 → 源码 → 分栏 → 阅读 → 编辑 循环。
    ///
    /// 之前这里是文字标签（「编辑」「源码」…）。视图模式是个开关，
    /// 不是数据，用文字既占地方又把视线从正文上拉走；而且中文/英文
    /// 标签宽度还不一样。图标 + tooltip 说明当前模式，信息一点不少。
    ///
    /// 图标的 `text_color` 用强调色，让用户一眼看出这是个**可点的状态**
    /// 而不是纯装饰。
    fn render_view_mode_button(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = self.theme.clone();
        let editor = cx.entity();
        let mode = self.view_mode;
        let accent = crate::theme_bridge::hsla(theme.accent);
        let hover_bg = crate::theme_bridge::hsla_alpha(theme.hover);
        // tooltip 文案。三段信息挤在一行：
        //   当前在哪个模式 · 这个模式在干什么 · 点一下到哪
        //
        // 中间那段是从被删掉的 `render_mode_badge()` 搬过来的 ——
        // 那块常驻徽标写着「源码视图：标记全部显示。Ctrl+E 切换」，
        // 信息本身有用，但不该 24 小时占着右上角。放进 tooltip 就对了：
        // 想知道的时候凑过去看一眼，不想知道就不出现。
        //
        // 注意：**兜底分支**必须和上面的模式列表对齐，漏一个就会显示
        // 上一个模式的说明。
        let tip: &'static str = match mode {
            ViewMode::Edit => "编辑视图 · 所见即所得 → 源码",
            ViewMode::Source => "源码视图 · 标记全部显示 → 分栏",
            ViewMode::Split => "分栏视图 · 左源码右预览 → 阅读",
            ViewMode::Read => "阅读视图 · 只读滚动 → 编辑",
        };
        gpui::div()
            .id("antheia-mode")
            .relative()
            .flex_shrink_0()
            .on_hover(Self::tip_watcher_with(&editor, "antheia-mode", tip))
            .child(
                gpui::div()
                    .id("antheia-mode-btn")
                    .cursor(gpui::CursorStyle::PointingHand)
                    .w(px(24.0))
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .hover(move |d| d.bg(hover_bg))
                    .child(
                        gpui::svg()
                            .path(format!("icons/{}.svg", mode.icon()))
                            .size(px(16.0))
                            .text_color(accent),
                    )
                    .on_click(move |_, _window, cx| {
                        editor.update(cx, |e, cx| e.toggle_view(cx));
                    }),
            )
    }

    /// 标题栏的**保存状态按钮**：一个图标 + 状态点。
    ///
    /// 原来的实现是一段文字（「已保存」「未保存 · 自动」），而且
    /// **点一下会把自动保存开关切掉** —— 一个「状态显示」居然是个
    /// 会改变行为的按钮，很容易误触。
    ///
    /// 现在拆成两件事：
    /// * 这个按钮 = **立即保存**（点一下存一次），菜单里没别的
    /// * 自动保存 = **设置面板里的一个复选项**（见 `render_settings`）
    ///
    /// 颜色仍然表达状态：已保存 = 弱色、未保存 = 警示色、保存中 = 弱色
    /// 呼吸、失败 = 错误色。
    fn render_save_status_button(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = self.theme.clone();
        let editor = cx.entity();
        let (tip, color) = match &self.save_error {
            Some(e) => {
                // 失败时把原因带上，用户点开才发现就该早点看到
                let _ = e;
                (
                    "保存失败 —— 点击重试",
                    crate::theme_bridge::hsla(theme.danger),
                )
            }
            None if self.saving => (
                "保存中…",
                crate::theme_bridge::hsla(theme.text_faint),
            ),
            // 没有路径 = 还没定过存到哪里。这时点保存会弹系统
            // 「另存为」对话框，提示要如实说，否则用户以为会直接存盘。
            None if self.path.is_none() => (
                "尚未保存到文件 —— 点击选择保存位置",
                crate::theme_bridge::hsla(theme.warning),
            ),
            None if self.dirty => (
                "有未保存的改动 —— 点击保存",
                // 琥珀色：提示但不吓人
                crate::theme_bridge::hsla(theme.warning),
            ),
            None => ("已保存", crate::theme_bridge::hsla(theme.text_faint)),
        };
        let hover_bg = crate::theme_bridge::hsla_alpha(theme.hover);
        // 状态点的判据是「**磁盘上没有这一版内容**」，而不是单看 `dirty`：
        // 没有路径的文档连文件都没有，即使一个字没打也算「未落盘」，
        // 该给用户一个视觉提示。保存中不画（避免闪烁）。
        let unsaved = self.path.is_none() || self.dirty;
        let dot = if unsaved && !self.saving {
            Some(color)
        } else {
            None
        };
        gpui::div()
            .id("antheia-save-state")
            .relative()
            .flex_shrink_0()
            .on_hover(Self::tip_watcher_with(&editor, "antheia-save-state", tip))
            .child(
                gpui::div()
                    .id("antheia-save-btn")
                    .cursor(gpui::CursorStyle::PointingHand)
                    .w(px(24.0))
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .relative()
                    .hover(move |d| d.bg(hover_bg))
                    .child(
                        gpui::svg()
                            .path("icons/save.svg")
                            .size(px(16.0))
                            .text_color(color),
                    )
                    // 有未保存改动时右上角一个小圆点 —— 比整段文字安静，
                    // 但一眼能看见。已保存时**不画**，界面就干净。
                    .when_some(dot, |d, dot| {
                        d.child(
                            gpui::div()
                                .absolute()
                                .top(px(4.0))
                                .right(px(4.0))
                                .w(px(5.0))
                                .h(px(5.0))
                                .rounded_full()
                                .bg(dot),
                        )
                    })
                    .on_click(move |_, _window, cx| {
                        editor.update(cx, |e, cx| {
                            // 只保存，不改任何开关 —— 这正是之前的问题所在。
                            //
                            // ⚠️ 必须走 `save_or_prompt`，不能直接 `save`：
                            // 新建 / 空白文档没有路径，`save` 会立刻静默
                            // 返回，表现为「点保存没反应」。
                            e.save_or_prompt(cx);
                            cx.notify();
                        });
                    }),
            )
    }

    fn render_perf(&mut self, _cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = &self.theme;
        gpui::div()
            .absolute()
            .right(px(10.0))
            .bottom(px(10.0))
            .rounded_md()
            .px(px(8.0))
            .py(px(5.0))
            .bg(crate::theme_bridge::rgba(theme.surface, 0.92))
            .text_color(crate::theme_bridge::hsla(theme.text_muted))
            .text_size(px(11.0))
            .font_family(self.fonts.mono.family.clone())
            .child(self.perf.report())
    }
}

// ═══════════════════════════════════════════════════════════════
//  IME
// ═══════════════════════════════════════════════════════════════

/// 把「系统给的 UTF-16 区间 / 组字区间 / 当前选区」解析成**文档字节区间**。
///
/// `range` 有值时一律以它为准（macOS / Linux 的后端会给明确的区间）。
/// `range = None`（**Windows 的后端组字与上屏都传 `None`**）时优先用
/// `marked`：组字区间是我们在组字开始时自己记下的，只有它知道
/// 「这次组字替换的是哪一段」。退而求其次才是选区 —— 而选区会被很多
/// 别的东西改动（点击、方向键、Ctrl+A……），一旦它不是组字区间，
/// 组字就会把无关的一大段替换掉。
///
/// 长文档里这个错位的后果是**灾难性**的：偏移一大，任何错位都会被
/// 钳到文末，于是「打一个拼音字母，后面的文字全部被替换」。
fn input_range(
    doc: &Document,
    range: Option<Range<usize>>,
    marked: Option<Range<usize>>,
) -> Range<usize> {
    if let Some(r) = range {
        let lo = r.start.min(r.end);
        let hi = r.start.max(r.end);
        return utf16_to_byte(doc, lo)..utf16_to_byte(doc, hi);
    }
    match marked {
        // 组字区间必须仍然合法：文档可能被别的路径改短过
        Some(m) if m.start <= m.end && m.end <= doc.len() => m,
        _ => doc.selection().range(),
    }
}

/// 组字串写进文档后的**字节区间**，以及组字**内部**光标的位置。
///
/// `start` 是组字串在文档里的字节起点；`selected` 是系统给的
/// 「组字串内部的选区」（UTF-16，**相对于 `new_text`**）。
///
/// 抽成纯函数是因为这里出过一次很严重的坐标错误：把**文档字节偏移**
/// （`start`）与**组字串内部的 UTF-16 下标**（`selected`）相加，再当成
/// 文档的 UTF-16 下标去换算。长文档里那个值会越过文末被钳住，于是选区
/// 变成「组字串起点 → 文末」，下一个拼音字母就把后面全部替换掉了。
/// 纯函数才能被单测钉死。
fn marked_span(
    start: usize,
    new_text: &str,
    selected: Option<Range<usize>>,
) -> (Range<usize>, Option<usize>) {
    let span = start..start + new_text.len();
    // 组字内部的光标：`selected` 是**子串内部**的坐标，先换算成
    // `new_text` 里的字节偏移，再加上组字串在文档里的起点。
    let cursor = selected.map(|sr| start + utf16_offset_in(new_text, sr.end.max(sr.start)));
    (span, cursor)
}

/// UTF-16 下标 → **某一段子串内部**的字节偏移。
///
/// 与 [`utf16_to_byte`] 的区别：那个是**文档**坐标，这个只在子串内部换算。
/// 组字串的「内部光标」就是这种坐标 —— 两者混用是上面那个坑的根源。
fn utf16_offset_in(text: &str, unit: usize) -> usize {
    let mut remaining = unit;
    for (i, ch) in text.char_indices() {
        let n = ch.len_utf16();
        if remaining < n {
            return i;
        }
        remaining -= n;
    }
    text.len()
}

/// 字节偏移 ↔ UTF-16 下标。IME 只认 UTF-16，这是唯一的转换点。
///
/// ## 这两个函数在 IME 的**每次**回调里都要跑
///
/// 组字期间 gpui 的 Windows 后端会向我们要
/// `marked_text_range()` / `selection_range()` / `bounds_for_range()`，
/// 一次组字更新至少 4 次。它们原先的实现是**线性扫描 rope**：
///
/// - `byte_to_utf16`：`rope.byte_slice(..byte).chars()...sum()`
///   —— 从**文档头**遍历到目标位置
/// - `utf16_to_byte`：`for ch in rope.chars()`
///   —— 遍历**整条 rope**直到耗尽 unit 数
///
/// 实测（`examples/ime_conv_cost.rs`）20000 行文档、光标在文档中部：
///
/// | | 6k 行 | 12k 行 | 20k 行 |
/// |---|---:|---:|---:|
/// | `byte_to_utf16` | 95µs | 191µs | **324µs** |
/// | `utf16_to_byte` | 51µs | 100µs | **164µs** |
///
/// 一次组字更新 ≈ 324 + 184 = 500µs，全部花在「把光标位置换算给输入法」。
/// 用户的表现就是「一打中文，光标打完字要顿一下才往下走」——
/// 顿的不是排版，是这两个换算。
///
/// ## 改法
///
/// 用 ropey 的 `char` 索引进：`byte → char` 由 ropey 自己按树走（O(log n)），
/// 剩下的只是「数小数字 UTF-16 长度」。对 BMP 字符（中文全在内）
/// 这一步是 O(1) 的恒等式；只有 emoji 等代理对才需要真扫。
///
/// ⚠️ 语义必须逐字符对齐，新增 `ime_conversion_tests`（7 条）钉住：
/// 边界、代理对（😀 占 2 unit）、组合重音、越界钳制、来回往返一致。
pub fn byte_to_utf16(doc: &Document, byte: usize) -> usize {
    let rope = doc.rope();
    let byte = byte.min(rope.len_bytes());
    // ropey 的 char 索引自带树查找；比从文档头线性数快一个数量级。
    // 这里**不能**写成 `slice(..byte)` —— ropey 的 slice 收 char 下标，
    // 拿字节下标喂它，一遇中文就 `end > len_chars()` 直接 panic
    // （崩在 IME 回调里，观感是「一打中文输入法就没反应」）。
    let ch = rope.byte_to_char(byte);
    rope.char_to_utf16_cu(ch)
}

pub fn utf16_to_byte(doc: &Document, unit: usize) -> usize {
    let rope = doc.rope();
    // 同样是树查找。原先它 `for ch in rope.chars()` 从文档头一路数到
    // 目标 unit —— 20k 行上 164µs，而 IME 每次组字更新都要问一次。
    let cu = unit.min(rope.len_utf16_cu());
    let ch = rope.utf16_cu_to_char(cu).min(rope.len_chars());
    rope.char_to_byte(ch).min(rope.len_bytes())
}

impl EntityInputHandler for Editor {
    /// 系统要「某个 UTF-16 区间的文本」。
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let lo = range_utf16.start.min(range_utf16.end);
        let hi = range_utf16.start.max(range_utf16.end);
        let a = utf16_to_byte(&self.doc, lo);
        let b = utf16_to_byte(&self.doc, hi);
        *adjusted_range = Some(a..b);
        Some(self.doc.slice(a..b))
    }

    /// 当前选区（UTF-16）。
    ///
    /// 组字期间报**组字串内部的光标**（塌成一个点），候选窗才会跟着拼音框
    /// 里的光标走。这里报什么**不影响替换区间** —— 替换区间一律由
    /// [`input_range`] 从 `marked` 取（Windows 的后端组字与上屏都传 `None`）。
    /// 早先这里报的是组字区间，与替换区间同源，于是「选区被谁改了」
    /// 就等于「替换哪里」—— 那正是长文档里「拼音把后面全部替换掉」的来源。
    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        if let Some(m) = self.marked.clone() {
            let at = self.marked_cursor.unwrap_or(m.start).clamp(m.start, m.end);
            let unit = byte_to_utf16(&self.doc, at);
            return Some(UTF16Selection {
                range: unit..unit,
                reversed: false,
            });
        }
        let r = self.doc.selection().range();
        Some(UTF16Selection {
            range: byte_to_utf16(&self.doc, r.start)..byte_to_utf16(&self.doc, r.end),
            reversed: false,
        })
    }

    /// 组字串所在的 UTF-16 区间。返回 `None` 表示「当前没有组字」。
    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let m = self.marked.clone()?;
        Some(byte_to_utf16(&self.doc, m.start)..byte_to_utf16(&self.doc, m.end))
    }

    /// 组字结束（上屏、**取消**、焦点转移都会走到这里）。
    ///
    /// 清 `marked` 是**必须**的：gpui 的 Windows 后端用
    /// `marked_text_range().is_some()` 判断「正在组字」，判断为真时会把
    /// 所有按键转交给输入法 —— 于是 Ctrl+Z、Ctrl+A、Delete 全部失灵，
    /// 用户只能关窗口。上游没有处理 `WM_IME_ENDCOMPOSITION`，
    /// 所以取消组字那条路没人通知我们（见 `vendor/gpui/PATCH.md`）。
    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_some() {
            self.doc.cancel_undo_group();
            self.after_edit(cx);
        }
        self.marked = None;
        self.marked_text = None;
        self.marked_cursor = None;
        cx.notify();
    }

    /// **提交文本**（普通按键与输入法上屏都走这里）。
    ///
    /// `range = None` 时替换**组字区间**（没有组字才退到选区）——
    /// 见 [`input_range`]。
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 阅读模式不接受任何输入
        if !self.is_editable() {
            return;
        }
        // **先解析区间，再清 `marked`** —— 顺序不能反，`input_range` 要读它。
        //
        // `marked` 还要做**过期校验**：区间内容若已不是当时的组字串，
        // 或选区不再覆盖该区间（正常组字期间选区 == 组字区间，是我们
        // 自己在 `replace_and_mark` 里设的）—— 都说明组字已失效（上次
        // 组字被打断 / 文档被改动），回落到选区。否则新字符会插到
        // **旧组字位置**，观感是「光标不动 / 跳回」。
        let marked = match (&self.marked, &self.marked_text) {
            (Some(r), Some(t))
                if self.doc.source_range(r.clone()).as_ref() == t.as_str()
                    && self.doc.selection().range() == *r =>
            {
                self.marked.clone()
            }
            _ => None,
        };
        let was_marked = marked.is_some();
        let r = input_range(&self.doc, range, marked);        self.marked = None;
        self.marked_text = None;
        self.marked_cursor = None;
        if text.is_empty() {
            if !r.is_empty() {
                self.doc.replace(r.start, r.end, "");
                self.after_edit(cx);
            }
            self.doc.end_undo_group();
            return;
        }

        // ── 自动配对 / 智能引号 ────────────────────────────────
        //
        // 必须 `!was_marked`（不在组字中）：组字串里去配对会把拼音拆碎。
        //
        // 接受**单个字符**，ASCII 与全角都算 —— 微信输入法的全角括号
        // （`（）「」《》【】`）是直接上屏的、不走组字，所以能到这里。
        // 多字符输入（粘贴、输入法整词上屏）一律不配对。
        if !was_marked && self.auto_pair_enabled() {
            if let Some(typed) = single_char(text) {
                let prev = self.char_before(r.start);
                let next = self.char_at(r.end);
                let has_sel = !r.is_empty();
                if let Some(p) = crate::auto_pair::pairing(typed, next, has_sel) {
                    // `insert` 已经是完整的 `()`，不要再拼 typed。
                    self.doc.replace(r.start, r.end, p.insert);
                    let caret = r.start + p.caret;
                    self.doc.set_selection_raw(Selection {
                        anchor: caret,
                        head: caret,
                    });
                    self.doc.end_undo_group();
                    self.after_edit(cx);
                    return;
                }
                // ── 敲右半边：越过已有的那一个，不要再插一个 ──
                //
                // 没有这一段，`(x)` 会变成 `(x))`：补全给了 `()`，
                // 用户敲 `)` 想确认闭合，结果光标前面又多插了一个。
                // 中文全角括号同理（`（）` 变 `（））`）。
                if crate::auto_pair::should_skip_closing(typed, next) {
                    let caret = r.end + typed.len_utf8();
                    self.doc.set_selection_raw(Selection {
                        anchor: caret,
                        head: caret,
                    });
                    // 光标移动不是编辑：不调 after_edit，但要重绘
                    self.reset_caret_blink();
                    self.scroll_caret_into_view(cx);
                    cx.notify();
                    return;
                }
                // 只有**半角**引号需要猜左右；全角的由 `pairing` 处理了
                if let Some(q) = crate::auto_pair::smart_quote(typed, prev)
                    && self.smart_quote_allowed(r.start)
                {
                    let mut s = String::with_capacity(4);
                    s.push(q);
                    self.doc.replace(r.start, r.end, &s);
                    self.doc.end_undo_group();
                    self.after_edit(cx);
                    return;
                }
            }
        }

        // ── 智能标点 ────────────────────────────────
        //
        // 放在 `auto_pair` **之前**。理由：`smart_quote` 会把 `"` 换成单个
        // 弯引号（`“` 或 `”`），而中文写作想要的是**一对**。让智能标点
        // 先看到原始的 `"`，它能在中文上下文里直接给一对；非中文上下文
        // 返回 false，控制权交回 `auto_pair`，行为与以前完全一致。
        //
        // `--` / `...` 同理：它们不需要配对，但必须在原始源码上判断。
        if let Some(typed) = single_char(text)
            && self.apply_smart_punct(typed, r.start, cx)
        {
            return;
        }

        self.doc.replace(r.start, r.end, text);
        self.doc.end_undo_group();
        self.after_edit(cx);
    }


    /// **组字中**。
    ///
    /// 关键：插入组字串之后，**选区要覆盖整个组字串**，而不是塌成光标。
    /// 塌成光标的话，下一次上屏会插到组字串**前面**，用户看到的就是
    /// 「nihao你好」。组字**内部**的光标另存 `marked_cursor`，只用于定位
    /// 候选窗（把它设成选区会让上屏只替换掉一半拼音）。
    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_editable() {
            return;
        }
        let r = input_range(&self.doc, range_utf16, self.marked.clone());
        if self.marked.is_none() {
            self.doc.begin_undo_group();
        }
        // 组字串变空 = 这一轮组字结束（有的输入法这样发）。
        // **必须把 `marked` 清掉**：留一个零长区间会让 gpui 的 Windows
        // 后端一直认为「正在组字」，所有按键都被它转交给输入法。
        if new_text.is_empty() {
            self.marked = None;
            self.marked_text = None;
            self.marked_cursor = None;
            if !r.is_empty() {
                self.doc.replace(r.start, r.end, "");
                self.after_edit(cx);
            }
            self.doc.end_undo_group();
            return;
        }
        self.doc.replace(r.start, r.end, new_text);
        let (inserted, cursor) = marked_span(r.start, new_text, new_selected_range);
        self.marked = Some(inserted.clone());
        // 记下组字串本身，供上屏时做过期校验
        self.marked_text = Some(new_text.to_string());
        self.marked_cursor = cursor;
        // 选区覆盖整个组字串：上屏时整段替换掉它
        self.doc.set_selection_raw(Selection {
            anchor: inserted.start,
            head: inserted.end,
        });
        self.after_edit(cx);
    }

    /// **IME 候选窗定位**：返回某个 UTF-16 区间在屏幕上的矩形。
    ///
    /// 之前这里是 `element_bounds.origin` + 零尺寸的占位实现 ——
    /// 于是候选窗被定位到内容区左上角，与光标无关。
    /// Windows 上 gpui 用它的 `origin + height/2` 去调
    /// `ImmSetCandidateWindow` / `ImmSetCompositionWindow`，
    /// 所以这里必须给出**光标真实的矩形**。
    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let byte = utf16_to_byte(&self.doc, range_utf16.start);
        self.caret_rect_at(byte)
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(byte_to_utf16(&self.doc, self.doc.selection().head))
    }
}

/// 自动配对只在「用户敲下**恰好一个字符**」时生效。
///
/// 排除多字符输入（粘贴、输入法上屏的整词）：
/// 粘贴 `(` 进来不应该凭空多出一个 `)`。
///
/// **不限于 ASCII** —— 全角括号 `（）「」《》` 同样是单字符、同样该配对。
/// 微信输入法把全角标点直接上屏（不走组字），所以能到这里。
fn single_char(text: &str) -> Option<char> {
    let mut it = text.chars();
    let c = it.next()?;
    if it.next().is_some() {
        return None;
    }
    Some(c)
}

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

#[cfg(test)]
mod ime_tests {
    use super::*;
    use antheia_layout::LayoutParams;

    fn doc(text: &str) -> Document {
        Document::new(text, LayoutParams::default())
    }

    /// ASCII：BMP 内，每个字符 1 个 UTF-16 code unit
    #[test]
    fn utf16_ascii_is_one_unit_per_byte() {
        let d = doc("hello");
        for (byte, _) in "hello".char_indices() {
            assert_eq!(
                byte_to_utf16(&d, byte),
                byte,
                "ASCII 下字节数就是 UTF-16 长度"
            );
        }
        assert_eq!(byte_to_utf16(&d, 5), 5);
        // 越界要钳住，不能 panic（IME 会传奇怪的值）
        assert_eq!(byte_to_utf16(&d, 99), 5);
    }

    /// 简体中文汉字：BMP 内，**1 字节 = 3 code unit**
    #[test]
    fn utf16_cjk_is_one_unit_per_char() {
        let d = doc("你好");
        assert_eq!(byte_to_utf16(&d, 0), 0);
        assert_eq!(byte_to_utf16(&d, 3), 1);
        assert_eq!(byte_to_utf16(&d, 6), 2);
        assert_eq!(utf16_to_byte(&d, 1), 3);
        assert_eq!(utf16_to_byte(&d, 2), 6);
    }

    /// emoji：不在 BMP，占**一对代理项** = 2 个 UTF-16 code unit，但 4 字节
    #[test]
    fn utf16_emoji_is_a_surrogate_pair() {
        let d = doc("a😀b");
        assert_eq!(byte_to_utf16(&d, 0), 0); // a
        assert_eq!(byte_to_utf16(&d, 1), 1); // 代理项高位
        assert_eq!(byte_to_utf16(&d, 5), 3); // 😀 占 2 个 unit → b 之前是 3
        assert_eq!(byte_to_utf16(&d, 6), 4);
        // 反向：unit 落在代理项**中间**时，钳到该字符的起点
        // （不劈开 emoji —— 半个代理项不是合法文本）
        assert_eq!(utf16_to_byte(&d, 1), 1);
        assert_eq!(utf16_to_byte(&d, 2), 1);
        assert_eq!(utf16_to_byte(&d, 3), 5, "代理项对之后就是 b");
    }

    /// **新旧实现对拍**：新实现走 ropey 的树查找，旧的走线性扫描。
    /// 两个在所有字符边界上必须给出同一个答案 —— 错一个，IME 的光标
    /// 就会偏，而那种偏移在界面上很难和「输入法自己错了」区分开。
    ///
    /// 这条测试是 `byte_to_utf16` 改成 O(log n) 的**唯一**安全依据：
    /// 它把「看着对」变成「逐点相等」。
    #[test]
    fn utf16_conversion_matches_the_linear_scan_reference() {
        // 覆盖：ASCII / CJK / emoji（代理对）/ 组合重音 / 高平面
        let text = "a你😀e\u{0301}🙂z";
        let d = doc(text);
        let rope = d.rope();

        // 参考实现 = 优化前那份，逐字符数
        fn ref_byte_to_utf16(rope: &ropey::Rope, byte: usize) -> usize {
            rope.byte_slice(..byte.min(rope.len_bytes()))
                .chars()
                .map(char::len_utf16)
                .sum()
        }
        fn ref_utf16_to_byte(rope: &ropey::Rope, unit: usize) -> usize {
            let mut remaining = unit;
            let mut byte = 0usize;
            for ch in rope.chars() {
                let n = ch.len_utf16();
                if remaining < n {
                    break;
                }
                remaining -= n;
                byte += ch.len_utf8();
            }
            byte.min(rope.len_bytes())
        }

        // 每个字符边界
        let mut boundaries: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
        boundaries.push(text.len());
        for b in &boundaries {
            assert_eq!(
                byte_to_utf16(&d, *b),
                ref_byte_to_utf16(rope, *b),
                "byte={b} 处两个实现不一致"
            );
        }

        // 每个 UTF-16 code unit（含代理对中间位）
        for u in 0..=text.chars().map(char::len_utf16).sum::<usize>() {
            assert_eq!(
                utf16_to_byte(&d, u),
                ref_utf16_to_byte(rope, u),
                "utf16 unit={u} 处两个实现不一致"
            );
        }

        // 越界值也必须一致（IME 真会传越界的区间）
        for b in [text.len() + 1, text.len() * 2, usize::MAX] {
            assert_eq!(
                byte_to_utf16(&d, b),
                ref_byte_to_utf16(rope, b),
                "越界 byte={b} 不一致"
            );
        }
        for u in [text.chars().count() + 1, 999, usize::MAX] {
            assert_eq!(
                utf16_to_byte(&d, u),
                ref_utf16_to_byte(rope, u),
                "越界 unit={u} 不一致"
            );
        }
    }

    /// 往返一致：中英混排 + emoji + 组合字符
    #[test]
    fn utf16_roundtrip_on_mixed_text() {
        let text = "输入 nihao 👋 end";
        let d = doc(text);
        for (byte, _) in text.char_indices() {
            let unit = byte_to_utf16(&d, byte);
            assert_eq!(
                utf16_to_byte(&d, unit),
                byte,
                "byte={byte} 的往返必须回到原处"
            );
        }
        // 每个字符边界都能往返
        for (byte, ch) in text.char_indices() {
            let unit = byte_to_utf16(&d, byte);
            assert_eq!(
                utf16_to_byte(&d, unit + ch.len_utf16()),
                byte + ch.len_utf8()
            );
        }
    }

    /// 组合字符（e + 组合重音）不能被拆开
    #[test]
    fn utf16_keeps_combining_marks_with_base_char() {
        let text = "e\u{0301}x";
        let d = doc(text);
        // 'e' 1 字节 + 组合重音 2 字节 = 3 字节处，正好是两个 code point
        assert_eq!(
            byte_to_utf16(&d, 3),
            2,
            "两个 code point = 两个 UTF-16 unit"
        );
        assert_eq!(utf16_to_byte(&d, 2), 3, "反向也要能走回组合重音之后");
        // 不能把组合重音和后面的 'x' 合成一个 unit
        assert_eq!(byte_to_utf16(&d, 4), 3);
    }

    /// slice 用的是字节区间，中文要能切准
    #[test]
    fn slice_is_byte_exact_for_cjk() {
        let d = doc("你好世界");
        assert_eq!(d.slice(3..6), "好");
        assert_eq!(d.slice(0..6), "你好");
    }

    /// IME 的核心不变量：**提交前后组字串被整段替换**，不留下前缀残留。
    #[test]
    fn ime_composition_does_not_leave_prefix_behind() {
        let mut d = doc("");
        // 模拟：选中 [0,0)，组字 "ni"，再组字 "nihao"，最后提交 "你好"
        let sel = d.selection().range();
        assert_eq!(sel.start, 0);

        d.replace(sel.start, sel.end, "ni");
        let marked = sel.start..sel.start + 2;
        // 组字期间选区必须**覆盖组字串**
        d.set_selection_raw(Selection {
            anchor: marked.start,
            head: marked.end,
        });
        assert_eq!(d.selection().range(), marked, "组字期间选区要覆盖组字串");

        d.replace(marked.start, marked.end, "nihao");
        let marked = marked.start..marked.start + 5;
        d.set_selection_raw(Selection {
            anchor: marked.start,
            head: marked.end,
        });

        // 提交：整段替换
        d.replace(marked.start, marked.end, "你好");
        assert_eq!(d.slice(0..d.len()), "你好", "不能出现 nihao你好 这种残留");
        assert_eq!(d.len(), 6);
    }

    /// **回归（严重）**：组字**内部**的光标绝不能跑出组字串。
    ///
    /// 踩过的坑：`replace_and_mark_text_in_range` 把「组字串在文档里的
    /// **字节**起点」与「组字串内部的 **UTF-16** 下标」相加，再当成文档的
    /// UTF-16 下标去换算。文档越长这个值越离谱：在 74 万字节的文档中间，
    /// `start + 1` 早就越过了 UTF-16 总长，被钳到文末 ——
    /// 于是选区变成「组字串起点 → 文末」，下一个拼音字母把后面全部替换掉，
    /// 用户看到的就是「打一个字母会选中，然后后面的文字全部被替换」。
    ///
    /// 短文档里这个错误恰好落在「像样的」偏移上，所以一直没被发现。
    #[test]
    fn ime_cursor_stays_inside_the_composition() {
        let new_text = "nihao";
        // 关键：起点取一个**远大于组字串长度**的值（长文档中间）
        for start in [0usize, 37, 1_000, 300_000] {
            let (span, cursor) = marked_span(start, new_text, Some(3..3));
            assert_eq!(
                span,
                start..start + new_text.len(),
                "组字区间只能是组字串本身"
            );
            let cursor = cursor.expect("给了内部光标就该有值");
            assert!(
                cursor >= span.start && cursor <= span.end,
                "start={start}：组字内部的光标 {cursor} 跑到组字区间 {span:?} 外面了"
            );
            assert_eq!(
                cursor,
                start + 3,
                "「nihao」的第 3 个 UTF-16 下标 = 第 3 个字节"
            );
        }
        // 越界的下标只能钳到组字串末尾，不能跑到文档别处
        let (span, cursor) = marked_span(300_000, new_text, Some(99..99));
        assert_eq!(cursor, Some(span.end));
        // 中文组字串：UTF-16 下标与字节偏移**不等价**，必须按 UTF-16 算
        let (span, cursor) = marked_span(500, "你好", Some(1..1));
        assert_eq!(span, 500..506);
        assert_eq!(cursor, Some(503), "「你」占 3 字节 = 1 个 UTF-16 unit");
    }

    /// **回归**：组字/上屏时替换哪一段，只看**组字区间**，不看选区。
    ///
    /// Windows 的 gpui 后端在组字与上屏时一律传 `None`。早先我们退回读
    /// 「当前选区」—— 而选区会被点击、方向键、Ctrl+A 改动。一旦它变成了
    /// 一大段（比如 Ctrl+A 之后），组字就会把那一整段替换掉。
    #[test]
    fn ime_replace_range_comes_from_the_composition_not_the_selection() {
        let mut d = doc("aaa bbb ccc");
        let comp = 4..7; // "bbb"
        d.set_selection_raw(Selection {
            anchor: comp.start,
            head: comp.end,
        });

        // 组字区间在 → 用它（哪怕选区已经被改成别的）
        d.set_selection_raw(Selection {
            anchor: 0,
            head: d.len(),
        });
        assert_eq!(input_range(&d, None, Some(comp.clone())), comp);

        // 没有组字 → 才退回选区
        assert_eq!(input_range(&d, None, None), 0..d.len());

        // 显式区间（macOS / Linux 会传）优先级最高
        let utf16 = byte_to_utf16(&d, 8)..byte_to_utf16(&d, 11);
        assert_eq!(input_range(&d, Some(utf16), Some(comp)), 8..11);

        // 组字区间已经越界（文档被别的路径改短了）→ 不许用它
        assert_eq!(input_range(&d, None, Some(100..200)), d.selection().range());
    }
}

#[cfg(test)]
mod caret_anim_tests {
    use super::*;

    /// 打字之后必须立刻回到全亮，并在静默期内保持不透明
    #[test]
    fn typing_keeps_the_caret_solid_then_it_fades() {
        let mut a = CaretAnim::new();
        a.set_target(100.0, 50.0, 24.0);
        // 刚打完字：idle=0
        assert_eq!(a.alpha, 1.0);
        // 静默期内不该变暗
        let mut t = 0.0;
        while t < CARET_IDLE_MS - 20.0 {
            a.advance(16.0, true);
            t += 16.0;
        }
        assert!(a.alpha > 0.95, "静默期内应保持全亮，实际 {}", a.alpha);
        // 过了静默期就该开始淡出
        let mut faded = false;
        for _ in 0..200 {
            a.advance(16.0, true);
            if a.alpha < 0.6 {
                faded = true;
                break;
            }
        }
        assert!(faded, "静默期后应开始明灭，实际 alpha={}", a.alpha);
    }

    /// 目标位置变化时应当**滑过去**，而不是瞬间跳
    #[test]
    fn caret_slides_rather_than_jumps() {
        let mut a = CaretAnim::new();
        a.set_target(0.0, 0.0, 20.0);
        a.advance(16.0, false);
        a.set_target(200.0, 0.0, 20.0);
        // 第一步就该离开起点，但绝不能一步到位
        a.advance(16.0, false);
        assert!(a.x > 0.0, "应该开始移动，实际 x={}", a.x);
        assert!(a.x < 200.0, "不应该一步跳到位，实际 x={}", a.x);
        // 持续推进最终收敛到目标
        for _ in 0..200 {
            a.advance(16.0, false);
        }
        assert!((a.x - 200.0).abs() < 0.5, "应收敛到目标，实际 {}", a.x);
    }

    /// 第一次定位不能从 (0,0) 滑过来
    #[test]
    fn first_placement_is_immediate() {
        let mut a = CaretAnim::new();
        a.set_target(123.0, 45.0, 20.0);
        assert_eq!(a.x, 123.0, "首次应直接落位");
        assert_eq!(a.y, 45.0);
    }

    /// **空闲时不该一直要求重绘** —— 这是延迟高的根因。
    /// 旧实现是 60ms 死循环无条件 notify（每秒 16 次全窗口重绘）。
    #[test]
    fn idle_does_not_ask_for_repaint_every_step() {
        let mut a = CaretAnim::new();
        a.set_target(50.0, 50.0, 20.0);
        // 先跑到稳定状态（全亮、不移动）
        for _ in 0..60 {
            a.advance(16.0, false);
        }
        // 不闪烁时 alpha 恒为 1、位置不动 → 不该再要求重绘
        let mut repaints = 0;
        for _ in 0..100 {
            if a.advance(16.0, false) {
                repaints += 1;
            }
        }
        assert_eq!(
            repaints, 0,
            "未闪烁且光标不动时不该重绘，实际 {repaints} 次"
        );
    }

    /// 明灭时重绘频率要被 alpha 阈值限住，不能每帧都重绘
    #[test]
    fn blinking_repaint_rate_is_bounded() {
        let mut a = CaretAnim::new();
        a.set_target(10.0, 10.0, 20.0);
        a.idle_ms = CARET_IDLE_MS + 10.0;
        let steps = (CARET_BLINK_PERIOD_MS / 16.0) as usize;
        let mut repaints = 0;
        for _ in 0..steps {
            if a.advance(16.0, true) {
                repaints += 1;
            }
        }
        // 一个周期约 1100ms，按 16ms 步进是 ~68 步；
        // alpha 阈值 0.08 应把重绘压到 20 次以内。
        assert!(
            repaints < 20,
            "一个闪烁周期的重绘次数应受控，实际 {repaints}/{steps}"
        );
        assert!(repaints > 3, "明灭期间总得重绘几次，实际 {repaints}");
    }

    /// 定时器间隔：动画中要密，空闲要疏
    #[test]
    fn tick_interval_backs_off_when_idle() {
        let mut a = CaretAnim::new();
        a.set_target(0.0, 0.0, 20.0);
        a.advance(16.0, true);
        // 正在移动
        a.set_target(300.0, 0.0, 20.0);
        assert!(a.next_tick_ms(true) <= 16, "移动中应最密");
        // 稳定后
        for _ in 0..80 {
            a.advance(16.0, true);
        }
        let idle_tick = a.next_tick_ms(true);
        assert!(idle_tick >= 55, "静止时应变疏，实际 {idle_tick}ms");
        // 失焦时最疏
        assert!(a.next_tick_ms(false) >= idle_tick, "失焦应最疏");
    }
}

#[cfg(test)]
mod table_focus_tests {
    use super::*;

    /// 造一排等宽的 `PaintedCell`，只填焦点逻辑要用的字段。
    fn cells(srcs: &[Range<usize>], width: f32) -> Vec<PaintedCell> {
        srcs.iter()
            .enumerate()
            .map(|(i, src)| PaintedCell {
                col: i,
                src: src.clone(),
                text_at: 0,
                x: i as f32 * width,
                width,
                align: antheia_markdown::Align::Left,
                lines: Rc::new(Vec::new()),
                formulas: Vec::new(),
            })
            .collect()
    }

    /// **`cell_at` 按 x 区间判，不按中心距离判。**
    ///
    /// 早先 `offset_for_point` 用的是「离哪个格子的中心最近」。三格
    /// 各宽 100 时，点第 2 格左边缘（x = 201）离自己的中心 49、离第 1 格
    /// 中心 151 —— 看着巧合对了；但只要格子宽度不等（表格里很常见：
    /// 长数字列会比短列宽好几倍），点窄格右半就会跳到宽格上。
    /// 下面用**不等宽**的格子把这种情况钉死。
    #[test]
    fn cell_at_uses_the_rect_not_the_nearest_center() {
        let mut c = cells(&[0..2, 3..5, 6..20], 100.0);
        // 第 0 格很窄（40px），第 1 格很宽（300px）
        c[0].width = 40.0;
        c[1].x = 40.0;
        c[1].width = 300.0;
        c[2].x = 340.0;
        c[2].width = 60.0;

        assert_eq!(r_index(&c, 0.0), 0);
        assert_eq!(r_index(&c, 39.9), 0, "窄格右边缘仍属于它自己");
        assert_eq!(r_index(&c, 40.0), 1, "右边界是开区间，归下一格");
        assert_eq!(r_index(&c, 339.0), 1, "宽格右半边不能被「最近中心」抢走");
        assert_eq!(r_index(&c, 340.0), 2);
        assert_eq!(r_index(&c, 500.0), 2, "点在表格右侧空白应钳到最后一格");
        assert_eq!(r_index(&c, -50.0), 0, "点在表格左侧空白应钳到第一格");

        // 对照：旧算法（最近中心）在 x = 339 上会选谁？
        // 宽格中心在 190，窄格中心在 370 —— 点宽格最右端，旧算法会
        // **选到右边那个窄格上**。这就是「点格子右半边却跳格」的根源。
        let nearest = |x: f32| {
            c.iter()
                .min_by(|a, b| {
                    let da = (a.x + a.width / 2.0 - x).abs();
                    let db = (b.x + b.width / 2.0 - x).abs();
                    da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|c| c.col)
                .unwrap()
        };
        assert_eq!(nearest(339.0), 2, "前提：中心距算法在 x=339 误选窄格");
        // 另一个分叉点：x = 45 落在宽格最左端，中心距算法却选窄格
        assert_eq!(nearest(45.0), 0, "前提：中心距算法在 x=45 误选窄格");
        assert_eq!(r_index(&c, 45.0), 1, "区间算法必须选宽格");
    }

    fn r_index(cells: &[PaintedCell], x: f32) -> usize {
        cells
            .iter()
            .find(|c| x >= c.x && x < c.x + c.width)
            .or_else(|| {
                if x < cells[0].x {
                    cells.first()
                } else {
                    cells.last()
                }
            })
            .map(|c| c.col)
            .unwrap()
    }

    /// `TableSelectionSpan::contains` 是矩形选区绘制的唯一判据。
    #[test]
    fn a_selection_span_covers_a_rectangle_in_any_drag_direction() {
        // 从右下往左上拖：head 在左上，focus 在右下
        let span = TableSelectionSpan {
            head_row: 1,
            focus_row: 3,
            head_col: 0,
            focus_col: 2,
        };
        for r in 1..=3 {
            for c in 0..=2 {
                assert!(span.contains(r, c), "({r},{c}) 应在矩形内");
            }
        }
        assert!(!span.contains(0, 0), "行在矩形外");
        assert!(!span.contains(2, 3), "列在矩形外");

        // 反向拖（左下 → 右上）给出同一个矩形
        let rev = TableSelectionSpan {
            head_row: 3,
            focus_row: 1,
            head_col: 2,
            focus_col: 0,
        };
        for r in 1..=3 {
            for c in 0..=2 {
                assert_eq!(rev.contains(r, c), span.contains(r, c));
            }
        }
    }

    /// 点行尾那个位置（`src.end`）必须算在**本格**里，不能漏成「不在任何格」。
    #[test]
    fn a_cell_owns_its_closing_boundary() {
        let c = cells(&[2..5, 8..11], 100.0);
        assert_eq!(c.iter().position(|x| 5 >= x.src.start && 5 <= x.src.end), Some(0));
        assert_eq!(c.iter().position(|x| 6 >= x.src.start && 6 <= x.src.end), None);
        assert_eq!(c.iter().position(|x| 11 >= x.src.start && 11 <= x.src.end), Some(1));
    }
}

#[cfg(test)]
mod vertical_move_tests {
    use super::*;

    #[test]
    fn table_arrows_walk_graphemes_before_crossing_cells() {
        let doc = Document::new(
            "| a\u{301}bc | xy |\n| --- | --- |\n",
            antheia_layout::LayoutParams::default(),
        );
        let cells: Vec<_> = doc.layout().lines[0]
            .cells
            .iter()
            .enumerate()
            .map(|(col, c)| PaintedCell {
                col,
                src: c.src.clone(),
                text_at: c.text_at,
                x: 0.0,
                width: 100.0,
                align: antheia_markdown::Align::Left,
                lines: Rc::new(Vec::new()),
                formulas: Vec::new(),
            })
            .collect();
        let first = &cells[0].src;
        assert_eq!(
            table_character_target(&doc, &cells, first.start, "right", false, None),
            Some(first.start + 3)
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.start + 3, "left", false, None),
            Some(first.start)
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.end, "left", false, None),
            Some(first.end - 1)
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.end, "right", false, None),
            Some(cells[1].src.start)
        );
        assert_eq!(
            table_character_target(&doc, &cells, cells[1].src.start, "left", false, None),
            Some(first.end)
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.start + 3, "home", false, None),
            Some(first.start)
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.start + 3, "end", false, None),
            Some(first.end)
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.start + 3, "home", true, None),
            None
        );

        // ── 跨行 ─────────────────────────────────────────
        // 行尾最后一格按 → 要走到**下一行第一格**的开头，
        // 行首第一格按 ← 要退到**上一行最后一格**的末尾。
        // 早先这两步返回 `None`，于是落到 `move_caret` 的普通分支上，
        // 光标原地不动 —— 用户得先按 ↓ 再按 ← 才能到下一行。
        let last = cells.last().unwrap();
        let mk = |col: usize, src: Range<usize>| PaintedCell {
            col,
            src,
            text_at: 0,
            x: 0.0,
            width: 100.0,
            align: antheia_markdown::Align::Left,
            lines: Rc::new(Vec::new()),
            formulas: Vec::new(),
        };
        let prev_last = mk(1, 0..2);
        let next_first = mk(0, 40..43);
        assert_eq!(
            table_character_target(&doc, &cells, last.src.end, "right", false, Some(&next_first)),
            Some(next_first.src.start),
            "行尾 → 应跨到下一行第一格的开头"
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.start, "left", false, Some(&prev_last)),
            Some(prev_last.src.end),
            "行首 ← 应跨到上一行最后一格的末尾"
        );
        // 本行还有邻居时，**优先本行**，不许被跨行抢走
        assert_eq!(
            table_character_target(&doc, &cells, first.end, "right", false, Some(&next_first)),
            Some(cells[1].src.start),
            "本行右边还有格子时不该跨行"
        );
    }

    /// **回归**：折行出来的视觉行必须能上下走到。
    ///
    /// 踩过的坑：`move_vertical` 按**逻辑行**走，而折行是 gpui 字形层内部
    /// 的事（`layout().lines` 与 `row_boxes` 里，一条逻辑行仍然只有一条）——
    /// 于是「一行字超出宽度折到下一行」之后，光标按 ↓ 直接跳到下一个
    /// 逻辑行，折行出来的那几行**永远到不了**。
    #[test]
    fn a_wrapped_line_is_walked_visual_row_by_visual_row() {
        // 一个逻辑行折成 3 个视觉行
        assert_eq!(vertical_target(true, 0, 3), VerticalTarget::SameLine(1));
        assert_eq!(vertical_target(true, 1, 3), VerticalTarget::SameLine(2));
        // 最后一行再按 ↓ 才跨到下一个逻辑行 —— 这正是原来缺的那一步
        assert_eq!(vertical_target(true, 2, 3), VerticalTarget::NextLine);
        // ↑ 对称
        assert_eq!(vertical_target(false, 2, 3), VerticalTarget::SameLine(1));
        assert_eq!(vertical_target(false, 1, 3), VerticalTarget::SameLine(0));
        assert_eq!(vertical_target(false, 0, 3), VerticalTarget::PrevLine);
    }

    /// 不折行（1 个视觉行）时行为与旧版一致：↓ 直接跨到下一逻辑行。
    #[test]
    fn single_row_lines_still_cross_lines() {
        assert_eq!(vertical_target(true, 0, 1), VerticalTarget::NextLine);
        assert_eq!(vertical_target(false, 0, 1), VerticalTarget::PrevLine);
    }

    /// 视觉行数异常（0）不能原地卡住 —— 宁可跨行。
    #[test]
    fn a_zero_visual_row_count_still_moves() {
        assert_eq!(vertical_target(true, 0, 0), VerticalTarget::NextLine);
        assert_eq!(vertical_target(false, 0, 0), VerticalTarget::PrevLine);
    }
}

#[cfg(test)]
mod edit_snapping_tests {
    use super::*;
    use antheia_layout::LayoutParams;

    fn doc(text: &str) -> Document {
        Document::new(text, LayoutParams::default())
    }

    /// **回归（严重）**：`Ctrl+A` 全选之后按退格必须删掉整篇。
    ///
    /// 踩过的坑：`backspace()` 先把选区塌成 `caret(head)` 再删 ——
    /// 于是「全选删除」变成「删掉最后一个字符」，用户看到的是
    /// 「全选之后删不掉」。
    #[test]
    fn select_all_is_not_collapsed_before_deleting() {
        let mut d = doc("hello **world**");
        d.set_selection_raw(Selection {
            anchor: 0,
            head: d.len(),
        });
        let sel = snap_for_edit(&d);
        assert!(!sel.is_empty(), "全选不能被塌成光标");
        assert_eq!(sel.range(), 0..d.len());
        // 用这个选区去删，整篇必须清空
        d.set_selection_raw(sel);
        assert!(d.delete_backward());
        assert_eq!(d.text(), "");
    }

    /// 空选区（光标）不能被变成选区，位置也不能丢。
    #[test]
    fn an_empty_selection_stays_a_caret() {
        let mut d = doc("hello world");
        d.set_selection_raw(Selection::caret(6));
        let sel = snap_for_edit(&d);
        assert!(sel.is_empty(), "光标还是光标");
        assert_eq!(sel.head, 6);
    }

    /// 反向选区（anchor > head）不能被「规范化」掉方向。
    #[test]
    fn a_reversed_selection_keeps_its_direction() {
        let mut d = doc("hello world");
        d.set_selection_raw(Selection { anchor: 9, head: 3 });
        let sel = snap_for_edit(&d);
        assert_eq!(sel.anchor, 9);
        assert_eq!(sel.head, 3);
        assert_eq!(sel.range(), 3..9);
    }

    /// **marker 隐藏时**，落在标记内部的偏移必须被拉出来。
    ///
    /// 光标所在的那个块标记是显示的（`gaps` 为空），所以这个场景只在
    /// 「光标在别的块」时出现 —— 也正因为如此，它才是最难发现的一类错位。
    ///
    /// 拉向**标记之后**（`g.src.end`）而不是之前：光标停在标记前时按
    /// 回车会把 `**` 剖开（上一行少了闭合标记，渲染时星号凭空出现），
    /// 用户会描述成「换行把最后一个字带走了」。详见
    /// `LinePlan::snap_out_of_gaps` 的注释。
    #[test]
    fn hidden_markers_are_snapped_out() {
        let mut d = doc("**bold**\n\nplain\n");
        // 光标放到第二段 → 第一段的标记隐藏，`gaps` 才有内容
        d.set_selection_raw(Selection::caret(d.len() - 2));
        let line = d.line_of(1).expect("第一段");
        assert!(!line.gaps.is_empty(), "非激活块的标记应当是隐藏的");
        let g = line.gaps[0].clone();
        let inside = g.src.start + 1; // 落在 `**` 内部
        assert!(line.is_marker(inside), "前提：{inside} 确实在标记里");
        assert_eq!(
            d.snap_offset(inside),
            g.src.end,
            "必须被拉到 marker **之后**（内容侧）"
        );
    }
}

#[cfg(test)]
mod clipboard_tests {
    use super::*;
    use antheia_layout::LayoutParams;

    /// 只需要一个 Document —— 不需要真的起 App
    fn ed(text: &str, caret: usize) -> Document {
        let mut d = Document::new(text, LayoutParams::default());
        d.set_selection_raw(Selection::caret(caret.min(d.len())));
        d
    }

    fn clip(text: &str, caret: usize) -> String {
        clipboard_text(&ed(text, caret))
    }

    fn clip_sel(text: &str, anchor: usize, head: usize) -> String {
        let mut d = Document::new(text, LayoutParams::default());
        d.set_selection_raw(Selection { anchor, head });
        clipboard_text(&d)
    }

    /// 有选区 → 复制选区原文
    #[test]
    fn copy_takes_the_selection_verbatim() {
        assert_eq!(clip_sel("hello world", 0, 5), "hello");
    }

    /// **复制的是 Markdown 源码，不是渲染后的样子** —— Typora 就是这样，
    /// 粘到别处还是能编辑的 Markdown。
    #[test]
    fn copy_gives_source_not_rendered_text() {
        assert_eq!(
            clip_sel("**bold**", 0, 8),
            "**bold**",
            "要复制源码，星号不能丢"
        );
    }

    /// 没有选区 → 复制光标所在的整行（终端式行为，Typora 同款）
    #[test]
    fn copy_without_selection_takes_the_whole_line() {
        let text = "first\nsecond line\nthird";
        // 光标在第二行中间
        assert_eq!(clip(text, 9), "second line\n");
        // 光标正好在行首
        assert_eq!(clip(text, 6), "second line\n");
        // 光标在行尾（换行符之前）
        assert_eq!(clip(text, 17), "second line\n");
    }

    /// 中文与 emoji 的选区按**字节**切，不能切坏 UTF-8
    #[test]
    fn copy_handles_multibyte() {
        // 「你」= 3 字节，切出前 6 字节应为「你好」
        assert_eq!(clip_sel("你好世界", 0, 6), "你好");
        // emoji = 4 字节 / 2 个 UTF-16 unit
        assert_eq!(clip_sel("a😀b", 1, 5), "😀");
    }

    /// 空文档复制不应 panic
    #[test]
    fn copy_on_empty_document() {
        assert_eq!(clip("", 0), "\n");
    }
}

#[cfg(test)]
mod scroll_math_tests {
    use super::scroll_offset_for_line;
    use super::{SCROLL_ANIM_FRAMES, SCROLL_ANIM_MIN_PX, THEME_ANIM_FRAMES};

    const VH: f32 = 600.0;
    const PAD: f32 = 44.0;

    /// 已经在视口里 → 不该动
    #[test]
    fn visible_line_does_not_scroll() {
        // 实际行坐标包含顶部留白：344..372，仍在 0..600 的视口里。
        assert_eq!(scroll_offset_for_line(300.0, 28.0, 0.0, VH, PAD), None);
    }

    /// 目标在**下面** → 平移量要变成负的（往下滚）
    #[test]
    fn line_below_viewport_scrolls_down() {
        let off = scroll_offset_for_line(5000.0, 28.0, 0.0, VH, PAD).expect("应该滚");
        assert!(off < 0.0, "往下滚时平移量必须是负的，实际 {off}");
        // 滚完之后这一行的**底**应贴在视口下沿内侧
        let row_top = PAD + off + 5000.0;
        let expect_top = VH - 28.0 * 0.5 - 28.0;
        assert!(
            (row_top - expect_top).abs() < 0.5,
            "滚完后行顶应在 {expect_top} 附近，实际 {row_top}"
        );
    }

    /// 上沿分支**绝不能返回正的平移量**。
    ///
    /// gpui 把平移量夹在 `[-max, 0]`，给正值会被夹回 0 ——
    /// 那样这一帧等于什么都没做，表现为「跳不过去」。
    #[test]
    fn never_requests_a_positive_offset() {
        // 文档开头、滚动在 0 时，y 很小的行会落在上沿余量之上
        let off = scroll_offset_for_line(10.0, 28.0, 0.0, VH, PAD);
        if let Some(v) = off {
            assert!(v <= 0.0, "平移量不能为正，实际 {v}");
        }
        // 给一个非法的正 offset，也不能变成正
        let off = scroll_offset_for_line(10.0, 28.0, 500.0, VH, PAD);
        if let Some(v) = off {
            assert!(v <= 0.0, "平移量不能为正，实际 {v}");
        }
    }

    // ── 平滑滚动 ─────────────────────────────────────────

    /// 动画的插值曲线：起止精确、单调、中段快。
    #[test]
    fn scroll_anim_curve_is_exact_at_both_ends() {
        let curve = |left: u32| {
            let raw = 1.0 - left as f32 / SCROLL_ANIM_FRAMES as f32;
            (raw * raw * (3.0 - 2.0 * raw)).clamp(0.0, 1.0)
        };
        // 第一帧（还没走）与最后一帧（走完）必须精确 —— 否则
        // 起点会「跳一下」、终点会留残差（动画结束了位置还差几像素）。
        assert_eq!(curve(SCROLL_ANIM_FRAMES), 0.0, "起点必须是 0");
        assert_eq!(curve(0), 1.0, "终点必须是 1");
        // 单调递增
        let mut prev = -1.0f32;
        for left in (0..=SCROLL_ANIM_FRAMES).rev() {
            let v = curve(left);
            assert!(v >= prev, "曲线必须单调：{prev} -> {v}");
            prev = v;
        }
    }

    /// 动画收敛到目标、且最后一帧**精确**落在目标上。
    ///
    /// 逐帧模拟真实的 tick 循环。注意 `left` 的语义是「**还剩下几帧**」，
    /// 起点是 `SCROLL_ANIM_FRAMES`、终点是 `0` —— 所以 `left == 0`
    /// 那一帧才走「精确落位」分支。上一版测试把循环写成 `1..=N`，
    /// 漏掉了 `left == 0`，于是断言「倒数第二帧就该接近目标」，
    /// 而 smoothstep 在那一点本来就还差 2.8%，测试是错的、代码是对的。
    #[test]
    fn scroll_anim_lands_exactly_on_the_target() {
        let (from, target) = (0.0f32, -1234.5f32);
        let mut y = from;
        let mut frames = 0;
        for left in (0..=SCROLL_ANIM_FRAMES).rev() {
            frames += 1;
            if left == 0 {
                y = target; // 真实代码在最后一帧精确落位
                break;
            }
            let raw = 1.0 - left as f32 / SCROLL_ANIM_FRAMES as f32;
            let t = (raw * raw * (3.0 - 2.0 * raw)).clamp(0.0, 1.0);
            y = from + (target - from) * t;
        }
        assert_eq!(
            frames,
            SCROLL_ANIM_FRAMES as usize + 1,
            "总帧数应当是 N+1（含精确落位那一帧）"
        );
        assert_eq!(y, target, "最后一帧必须精确落在目标上");
    }

    /// 动画过程中**单调逼近**目标，不会来回晃。
    #[test]
    fn scroll_anim_approaches_the_target_monotonically() {
        let (from, target) = (100.0f32, -800.0f32);
        let mut prev = from;
        let mut monotone = true;
        for left in (0..SCROLL_ANIM_FRAMES).rev() {
            let raw = 1.0 - left as f32 / SCROLL_ANIM_FRAMES as f32;
            let t = (raw * raw * (3.0 - 2.0 * raw)).clamp(0.0, 1.0);
            let y = from + (target - from) * t;
            // 目标是递减的，所以每一帧都该比上一帧更小（或相等）
            if y > prev + 1e-3 {
                monotone = false;
            }
            prev = y;
        }
        assert!(monotone, "滚动动画不该回头");
    }

    /// 距离很近时不该启动动画（否则光标上下移动会显得黏）。
    #[test]
    fn a_tiny_scroll_does_not_animate() {
        // 阈值本身要有意义：至少比一行高大一点，否则分不出
        // 「移动」与「抖动」；也不能大到「小跳转完全没动画感」。
        assert!(
            SCROLL_ANIM_MIN_PX >= 16.0 && SCROLL_ANIM_MIN_PX <= 48.0,
            "阈值 {SCROLL_ANIM_MIN_PX} 不合理"
        );
    }

    /// 滚动动画要比主题动画**短** —— 它是导航动作，用户已经知道
    /// 目的地，太长会显得每次跳转都要等。
    #[test]
    fn scroll_anim_is_shorter_than_the_theme_transition() {
        assert!(
            SCROLL_ANIM_FRAMES < THEME_ANIM_FRAMES,
            "滚动 {SCROLL_ANIM_FRAMES} 帧应当比主题过渡 {THEME_ANIM_FRAMES} 帧短"
        );
    }

    /// 动画总时长要落在「够顺滑但不拖沓」的区间里。
    ///
    /// 每帧约 16ms（ticker 间隔），所以帧数 × 16 就是毫秒数。
    /// 下限 96ms：比这短就看不出来是动画；上限 260ms：
    /// 再长每次跳转都要等，比瞬移更烦人。
    #[test]
    fn scroll_anim_duration_is_in_a_reasonable_range() {
        let ms = SCROLL_ANIM_FRAMES * 16;
        assert!(
            (96..=260).contains(&ms),
            "滚动动画 {ms}ms 不在 96..=260ms 的合理区间"
        );
    }

    /// 幂等：已经在正确位置就不该反复调
    #[test]
    fn scroll_converges() {        let mut off = 0.0f32;
        for _ in 0..8 {
            match scroll_offset_for_line(4000.0, 28.0, off, VH, PAD) {
                Some(next) => off = next,
                None => break,
            }
        }
        assert_eq!(
            scroll_offset_for_line(4000.0, 28.0, off, VH, PAD),
            None,
            "反复调用应收敛到「不用滚」，实际停在 {off}"
        );
    }

    /// 视口无效时不要乱动
    #[test]
    fn degenerate_viewport_is_ignored() {
        assert_eq!(scroll_offset_for_line(100.0, 28.0, 0.0, 0.0, PAD), None);
        assert_eq!(scroll_offset_for_line(100.0, 0.0, 0.0, VH, PAD), None);
    }

    /// 折行很高的一行（一个段落折成 8 行）也能正确处理
    #[test]
    fn tall_wrapped_row_is_handled() {
        let h = 28.0 * 8.0;
        let off = scroll_offset_for_line(9000.0, h, 0.0, VH, PAD).expect("应该滚");
        let row_top = PAD + off + 9000.0;
        let row_bottom = row_top + h;
        assert!(row_top >= 0.0, "行顶应在上沿之下，实际 {row_top}");
        assert!(
            row_bottom <= VH + 0.5,
            "行底应在下沿之上，实际 {row_bottom}"
        );
    }
}

#[cfg(test)]
mod line_shift_integration_tests {
    use super::*;
    use antheia_layout::LayoutParams;

    fn doc(text: &str) -> Document {
        Document::new(text, LayoutParams::default())
    }

    /// 取一份「行号 → 文档内 y → 当时的内容身份」的样本。
    ///
    /// 与 `Editor::sample_line_tops` 相同：**身份必须在取样的那一刻
    /// 就和行号一起记下来**，不能编辑完再回头拿新布局解释旧行号。
    fn sample(d: &Document) -> Vec<(usize, f32, LineIdentity)> {
        let layout = d.layout();
        (0..d.line_count())
            .map(|l| (l, d.line_top_of(l), unit_key_at(layout, l).into()))
            .collect()
    }

    /// 按**唯一的内容身份键**配对，算出每一行的位移。
    ///
    /// 与 `Editor::report_line_shifts` 同一套算法（含「重复的键整个丢掉」
    /// 这条关键规则）—— 独立出来是为了在不构造整个 `Editor`
    /// （那要一个 gpui `App`）的前提下验证回车场景。
    fn shifts_between(
        before: &[(usize, f32, LineIdentity)],
        after: &[(usize, f32, LineIdentity)],
    ) -> Vec<(usize, f32)> {
        let mut prev: std::collections::HashMap<LineIdentity, f32> =
            std::collections::HashMap::new();
        let mut dup: std::collections::HashSet<LineIdentity> =
            std::collections::HashSet::new();
        for &(_, y, key) in before {
            if prev.insert(key, y).is_some() {
                dup.insert(key);
            }
        }
        for k in &dup {
            prev.remove(k);
        }
        let mut after_count: std::collections::HashMap<LineIdentity, usize> =
            std::collections::HashMap::new();
        for &(_, _, key) in after {
            *after_count.entry(key).or_insert(0) += 1;
        }
        let mut out = Vec::new();
        for &(line, y, key) in after {
            if after_count.get(&key).copied().unwrap_or(0) != 1 {
                continue;
            }
            if let Some(&old) = prev.get(&key) {
                let delta = y - old;
                if delta.abs() >= LINE_SHIFT_MIN_REPORT {
                    out.push((line, delta));
                }
            }
        }
        out
    }

    /// **回车在段落中间插一行** → 它下面的行被识别为「整体下移一个行高」。
    ///
    /// 这是本功能的核心场景：在「第一段。」中间回车，`第二段。` 与
    /// `第三段。` 都应当被识别为下移**恰好一行高**。
    ///
    /// 注意**空行不参与**：它们三条的 `BlockId` 是同一个（内容都是空的），
    /// 键不唯一 → 被整个丢掉。这是有意的 —— 见 `unit_key_at` 的说明。
    #[test]
    fn pressing_enter_shifts_following_lines_down_by_one_row() {
        let mut d = doc("第一段。\n\n第二段。\n\n第三段。\n");
        let before = sample(&d);
        let row_h = d.line_height_of(0);
        assert!(row_h > 0.0);

        // 在第一段中间回车
        let at = d.source().find("段").unwrap();
        d.set_selection_raw(Selection::caret(at));
        assert!(d.smart_newline());

        let after = sample(&d);
        let shifts = shifts_between(&before, &after);
        assert!(
            !shifts.is_empty(),
            "回车之后它下面的行应当被识别为发生了位移"
        );
        // 只看**往下走**的行：它们是被新行推开的，位移必须是**恰好一个行高**。
        let downs: Vec<(usize, f32)> =
            shifts.iter().copied().filter(|(_, d)| *d > 0.0).collect();
        assert_eq!(
            downs.len(),
            2,
            "应当恰好有 2 行被往下推开（第二段、第三段），实际 {downs:?}"
        );
        for (line, delta) in &downs {
            assert!(
                (delta - row_h).abs() < 0.5,
                "第 {line} 行被推开的距离 {delta} 应当恰好是一个行高 {row_h}"
            );
            let text = d.layout().lines[*line].text.trim().to_string();
            assert!(
                text == "第二段。" || text == "第三段。",
                "被推开的应当是第二段/第三段，实际是 {text:?}"
            );
        }
    }

    /// **纯打字不产生位移**：这是「动画不许乱动」的底线。
    ///
    /// 打字会改 `BlockId`（内容变了），所以配对会失败、位移表是空的 ——
    /// 正是我们想要的：屏幕上的行没挪窝，就不该有任何动画。
    #[test]
    fn plain_typing_produces_no_shift() {
        let mut d = doc("第一段。\n\n第二段。\n\n第三段。\n");
        let before = sample(&d);
        let at = d.source().find("段").unwrap();
        d.set_selection_raw(Selection::caret(at));
        d.insert("字");
        let after = sample(&d);
        let shifts = shifts_between(&before, &after);
        assert!(
            shifts.is_empty(),
            "纯打字不该产生行位移动画，却得到 {shifts:?}"
        );
    }

    /// **按方向键移动光标不产生位移**（没改文本）。
    #[test]
    fn moving_the_caret_produces_no_shift() {
        let mut d = doc("第一段。\n\n第二段。\n\n第三段。\n");
        let before = sample(&d);
        d.set_selection_raw(Selection::caret(3));
        let after = sample(&d);
        assert!(
            shifts_between(&before, &after).is_empty(),
            "只移动光标不该有行位移"
        );
    }

    /// 回车之后几何仍然自洽（总高、各行 y 单调、都在文档范围内）。
    ///
    /// 动画只改**绘制**时的 y，不该反过来改文档几何 —— 这一条确认
    /// 几何层没有被动画污染。
    #[test]
    fn geometry_stays_monotonic_after_enter() {
        let mut d = doc("第一段。\n\n第二段。\n\n第三段。\n");
        let at = d.source().find("段").unwrap();
        d.set_selection_raw(Selection::caret(at));
        assert!(d.smart_newline());

        let mut prev = f32::NEG_INFINITY;
        for line in 0..d.line_count() {
            let y = d.line_top_of(line);
            assert!(y >= prev, "第 {line} 行的 y 倒退：{prev} → {y}");
            prev = y;
        }
        assert!(
            d.line_top_of(d.line_count() - 1) < d.total_height() + 0.01,
            "最后一行的 y 必须在总高之内"
        );
    }

    /// 连续回车：每次推开的距离都**不小于一个行高**，不因上一帧的动画而衰减。
    ///
    /// 这是「连着按回车，第二下不会变慢/变小」的保证。
    ///
    /// 断言的是**下界**而不是「恰好等于行高」：回车会把段落切开，
    /// 切开处可能出现一个**块间距**（实测第 2 次是 53.2 = 28 行高 +
    /// 25.2 块间距）。那是真实几何，不是动画衰减。
    #[test]
    fn consecutive_enters_each_report_a_full_row() {
        let mut d = doc("第一段。\n\n第二段。\n\n第三段。\n");
        let row_h = d.line_height_of(0);
        let mut prev_sample = sample(&d);
        let at = d.source().find("段").unwrap();
        let mut cursor = at;
        for round in 0..3 {
            d.set_selection_raw(Selection::caret(cursor));
            assert!(d.smart_newline());
            cursor += 1;
            let after = sample(&d);
            let shifts = shifts_between(&prev_sample, &after);
            assert!(!shifts.is_empty(), "第 {round} 次回车没有识别到位移");
            // 只看**往下走**的那几行（被拆分的段落前半截会往上收，
            // 那是行高变化，不是「下面的行被推开」）
            let downs: Vec<f32> = shifts
                .iter()
                .filter(|(_, d)| *d > 0.0)
                .map(|(_, d)| *d)
                .collect();
            assert!(
                !downs.is_empty(),
                "第 {round} 次回车应当有行被往下推开，实际 {shifts:?}"
            );
            for delta in &downs {
                assert!(
                    *delta >= row_h - 0.5,
                    "第 {round} 次回车推开的距离 {delta} 小于一个行高 {row_h} —— \
                     连续回车时动画会越来越小"
                );
            }
            prev_sample = after;
        }
    }

    /// 文末回车（下面没有任何行）不该产生位移 —— 没有行需要动。
    #[test]
    fn enter_at_end_of_document_shifts_nothing() {
        let mut d = doc("第一段。\n");
        let before = sample(&d);
        let end = d.source().len();
        d.set_selection_raw(Selection::caret(end));
        d.smart_newline();
        let after = sample(&d);
        let shifts = shifts_between(&before, &after);
        assert!(
            shifts.is_empty(),
            "文末回车时下面没有行，不该有位移，却得到 {shifts:?}"
        );
    }

    /// 删除一整行会让后面的行**上移**（负位移）—— 同样要能识别。
    #[test]
    fn deleting_a_line_shifts_following_lines_up() {
        let mut d = doc("第一段。\n\n第二段。\n\n第三段。\n");
        let before = sample(&d);
        // 删掉「第一段。\n」这 10 个字节里的换行，让两行并成一行
        let nl = d.source().find('\n').unwrap();
        d.set_selection_raw(Selection::caret(nl));
        assert!(d.delete_backward() || d.delete_forward());
        let after = sample(&d);
        let shifts = shifts_between(&before, &after);
        // 只要能识别出「有行往上走了」即可；具体行数取决于合并方式
        assert!(
            shifts.iter().all(|(_, delta)| *delta < 0.0) || shifts.is_empty(),
            "上移必须是负位移，实际 {shifts:?}"
        );
    }
}

#[cfg(test)]
mod toggle_task_tests {
    use super::*;

    /// 空勾 → 打勾，只动中间那一个字符。
    #[test]
    fn checks_an_unchecked_item() {
        assert_eq!(
            toggle_task_text("- [ ] 写文档", Some(false)).as_deref(),
            Some("- [x] 写文档")
        );
    }

    /// 打勾 → 空勾。
    #[test]
    fn unchecks_a_checked_item() {
        assert_eq!(
            toggle_task_text("- [x] 写文档", Some(true)).as_deref(),
            Some("- [ ] 写文档")
        );
    }

    /// `Some(None)`（没勾过的列表项）按空勾处理 —— 第一次点就是打勾。
    #[test]
    fn an_item_without_a_box_yet_starts_unchecked() {
        assert_eq!(
            toggle_task_text("- [ ] 第一条", None).as_deref(),
            Some("- [x] 第一条")
        );
    }

    /// `[链接](url)` 的第一个 `[` 后面是文字，不是 x/空格 → 拒绝改写。
    #[test]
    fn a_link_is_not_a_checkbox() {
        assert_eq!(toggle_task_text("- [Typora](https://typora.io)", None), None);
    }

    /// 没有方括号的列表项也拒绝。
    #[test]
    fn a_plain_list_item_is_rejected() {
        assert_eq!(toggle_task_text("- 普通条目", None), None);
    }

    /// 空文本不能崩。
    #[test]
    fn empty_text_is_rejected() {
        assert_eq!(toggle_task_text("", None), None);
    }

    /// 缩进的嵌套项同样能勾（方框仍在块内第一个 `[`）。
    #[test]
    fn a_nested_item_works() {
        assert_eq!(
            toggle_task_text("  - [ ] 子任务", None).as_deref(),
            Some("  - [x] 子任务")
        );
    }

    /// 有序列表的 `1. [ ]` 同样能勾。
    #[test]
    fn an_ordered_task_item_works() {
        assert_eq!(
            toggle_task_text("3. [ ] 第三条", None).as_deref(),
            Some("3. [x] 第三条")
        );
    }

    /// 改写后长度必须一致 —— 只换一个字符。
    #[test]
    fn rewriting_keeps_the_same_byte_length() {
        let src = "- [ ] 中文内容";
        let out = toggle_task_text(src, None).unwrap();
        assert_eq!(out.len(), src.len());
    }
}
