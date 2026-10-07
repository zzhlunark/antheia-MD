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
}

enum FileAction {
    New,
    Open(PathBuf),
    Close(gpui::AnyWindowHandle),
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
    pub fonts: Fonts,
    pub focus: FocusHandle,
    pub scroll: ScrollHandle,
    pub sidebar_scroll: ScrollHandle,
    /// Split 视图左侧源码窗格的独立滚动位置。
    pub source_scroll: ScrollHandle,
    pub view_mode: ViewMode,
    pub path: Option<PathBuf>,
    pub encoding: antheia_io::Encoding,
    pub document_epoch: u64,
    pub search: crate::search_panel::SearchPanel,
    pub media: crate::media::MediaState,
    pub syntax: crate::syntax::SyntaxState,
    pub inline_math: crate::inline_math::InlineMathState,
    pending_file_action: Option<FileAction>,
    file_prompt: bool,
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
    /// 侧栏是否展开
    pub sidebar: bool,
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
    /// 用户偏好与最近文件，保存为轻量 JSON。
    pub settings: crate::session::Settings,
    pub external_stamp: Option<std::time::SystemTime>,
    pub external_warning: bool,
    pub recovery_available: bool,
    recovery_task: Option<gpui::Task<()>>,
    external_task: Option<gpui::Task<()>>,

    // ── 输入状态 ──────────────────────────────────────
    /// 点击拖动选择中
    dragging: bool,
    /// 光标动画状态（平滑移动 + 平滑明灭）
    pub caret_anim: CaretAnim,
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
    /// 组字串**内部**的光标（文档字节偏移，`None` = 组字串开头）。
    ///
    /// 只用来定位输入法候选窗，**不参与替换区间的计算** ——
    /// 把它设成选区的话，上屏时就只会替换掉组字串的一半，剩下的拼音留在文档里。
    marked_cursor: Option<usize>,
}

/// 内置示例文档。没传文件参数时显示它，省得对着空白页不知道能做什么。
const SAMPLE: &str = "# Antheia\n\n花一般轻的 Markdown 编辑器。**加粗**、`行内代码`、[链接](https://example.com)\n\n- 列表项一\n- 列表项二\n  - 嵌套项，缩进要跟着走\n\n1. 有序列表\n2. 第二条\n\n> 引用块：左侧有一条竖线\n\n```rust\nfn main() { println!(\"hi\"); }\n```\n\n| 列 A | 列 B |\n|---|---|\n| 1 | 2 |\n\n---\n\n最后一段。试着点一下标题、删一个字、或者在粗体里打字。\n";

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
        } else if e.show_perf {
            eprintln!(
                "[antheia] 内置示例：排版 {}µs, {} 行, {} 块",
                e.doc.stats().layout_us,
                e.doc.stats().lines,
                e.doc.stats().blocks,
            );
        }
        e
    }

    pub fn new(cx: &mut Context<Self>) -> Self {
        let theme = antheia_theme::DARK.clone();
        let fonts = Fonts::resolve(cx.text_system());
        let params = layout_params(&theme, 700.0);
        let doc = Document::new(SAMPLE, params);
        let search = crate::search_panel::SearchPanel::new(cx);
        cx.observe(&search.query, |e, _, cx| e.refresh_search(cx))
            .detach();
        let mut editor = Self {
            doc,
            theme,
            theme_epoch: 1,
            fonts,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            sidebar_scroll: ScrollHandle::new(),
            source_scroll: ScrollHandle::new(),
            view_mode: ViewMode::Edit,
            path: None,
            encoding: antheia_io::Encoding::Utf8,
            document_epoch: 0,
            search,
            media: crate::media::MediaState::default(),
            syntax: crate::syntax::SyntaxState::default(),
            inline_math: crate::inline_math::InlineMathState::default(),
            pending_file_action: None,
            file_prompt: false,
            dirty: false,
            since_edit_ms: 0,
            autosave: true,
            save_error: None,
            saving: false,
            autosave_task: None,
            perf: Perf::default(),
            show_perf: std::env::var("ANTHEIA_PERF").is_ok(),
            rows: Vec::new(),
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
            sidebar_tab: SidebarTab::Outline,
            files: Vec::new(),
            outline: Vec::new(),
            active_outline: None,
            collapsed_outline: HashSet::new(),
            collapsed_callouts: HashSet::new(),
            blink_task: None,
            blink_last: std::time::Instant::now(),
            table_cols: std::collections::HashMap::new(),
            table_resize: None,
            settings: crate::session::load(),
            external_stamp: None,
            external_warning: false,
            recovery_available: crate::session::read_recovery().is_some(),
            recovery_task: None,
            external_task: None,
            dragging: false,
            caret_anim: CaretAnim::new(),
            caret_snap_pending: false,
            focused: false,
            drag_anchor: 0,
            marked: None,
            marked_cursor: None,
        };
        editor.schedule_syntax(cx);
        editor.autosave = editor.settings.autosave;
        editor.sidebar = editor.settings.sidebar;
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
        self.blink_task = None;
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
        if self.blink_task.is_some() {
            return;
        }
        let wait = self.caret_anim.next_tick_ms(true);
        self.blink_task = Some(cx.spawn(async move |this, cx| {
            gpui::Timer::after(std::time::Duration::from_millis(wait)).await;
            this.update(cx, |e, cx| {
                e.blink_task = None;
                let now = std::time::Instant::now();
                let dt = now.duration_since(e.blink_last).as_secs_f64() * 1000.0;
                e.blink_last = now;
                if e.caret_anim.advance(dt, e.focused) {
                    cx.notify();
                }
                e.ensure_blink_timer(cx);
            })
            .ok();
        }));
    }

    pub(crate) fn wake_caret_animation(&mut self, cx: &mut Context<Self>) {
        self.blink_task = None;
        self.blink_last = std::time::Instant::now();
        self.ensure_blink_timer(cx);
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
        self.refresh_search(cx);
        self.schedule_syntax(cx);
        // 源码修改会生成新的 BlockId；旧表格列宽既不会再命中，
        // 也不应无限累积在会话里。修改后重新按内容自适应。
        self.table_cols.clear();
        self.ensure_recovery_task(cx);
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
        self.theme = match self.theme.appearance {
            Appearance::Dark => antheia_theme::LIGHT.clone(),
            Appearance::Light => antheia_theme::DARK.clone(),
        };
        self.theme_epoch += 1;
        self.schedule_syntax(cx);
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
        self.reset_caret_blink();
        cx.notify();
    }

    /// 重建侧栏需要的数据：同目录的 md 文件 + 本文档大纲。
    ///
    /// 大纲跟着文档走，每次内容变化后刷新；文件列表只在打开文件时刷新。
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

    fn choose_file(&mut self, cx: &mut Context<Self>) {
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

    fn save_as(&mut self, cx: &mut Context<Self>) {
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

    fn request_file_action(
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
                        if e.path.is_none() {
                            e.save_as(cx);
                        } else {
                            e.save(cx);
                        }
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

    fn install_document(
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
        self.refresh_sidebar();
        self.marked = None;
        self.marked_cursor = None;
        self.table_cols.clear();
        self.rows.clear();
        self.save_error = None;
        self.autosave_task = None;
        self.search.revision = u64::MAX;
        self.refresh_search(cx);
        self.schedule_syntax(cx);
        self.reset_caret_blink();
        self.ensure_external_watch(cx);
        cx.notify();
    }

    fn ensure_external_watch(&mut self, cx: &mut Context<Self>) {
        if self.external_task.is_some() { return; }
        self.external_task = Some(cx.spawn(async move |this, cx| {
            gpui::Timer::after(std::time::Duration::from_secs(2)).await;
            this.update(cx, |e, cx| {
                e.external_task = None;
                if let Some(path) = e.path.clone() {
                    if let Ok(stamp) = std::fs::metadata(&path).and_then(|m| m.modified()) {
                        if e.external_stamp.is_some_and(|old| stamp > old) {
                            if e.dirty { e.external_warning = true; cx.notify(); }
                            else { e.open_path(path, cx); return; }
                        }
                    }
                }
                e.ensure_external_watch(cx);
            }).ok();
        }));
    }

    fn export_file(&mut self, pdf: bool, cx: &mut Context<Self>) {
        if self.file_prompt { return; }
        self.file_prompt = true;
        let epoch = self.document_epoch;
        let dir = self.path.as_ref().and_then(|p| p.parent()).unwrap_or(std::path::Path::new("."));
        let stem = self.path.as_ref().and_then(|p| p.file_stem()).and_then(|s| s.to_str()).unwrap_or("untitled");
        let ext = if pdf { "pdf" } else { "html" };
        let name = format!("{stem}.{ext}");
        let dialog = cx.prompt_for_new_path(dir, Some(&name));
        let source = self.doc.text();
        cx.spawn(async move |this, cx| {
            let result = dialog.await;
            this.update(cx, |e, cx| {
                e.file_prompt = false;
                if e.document_epoch != epoch { return; }
                let Ok(Ok(Some(path))) = result else { return; };
                let data = if pdf { crate::export::text_pdf(&source, &name) } else { crate::export::markdown_to_html(&source, &name).into_bytes() };
                let task = cx.background_executor().spawn(async move { std::fs::write(path, data).map_err(|e| e.to_string()) });
                cx.spawn(async move |this, cx| {
                    if let Err(err) = task.await { this.update(cx, |e, cx| { e.save_error = Some(format!("导出失败：{err}")); cx.notify(); }).ok(); }
                }).detach();
            }).ok();
        }).detach();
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
                    // 存失败必须让用户看见 —— 静默失败等于丢数据
                    Err(err) => {
                        e.save_error = Some(format!("{err}"));
                        e.pending_file_action = None;
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 编辑触发单次防抖；没有改动时不保留轮询任务。
    fn ensure_autosave_timer(&mut self, cx: &mut Context<Self>) {
        self.autosave_task = None;
        if !self.autosave || !self.dirty || self.path.is_none() {
            return;
        }
        self.autosave_task = Some(cx.spawn(async move |this, cx| {
            gpui::Timer::after(std::time::Duration::from_millis(AUTOSAVE_DELAY_MS)).await;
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
        self.scroll_line_to(off, cx);
        cx.notify();
    }

    pub fn zoom(&mut self, delta: f32, cx: &mut Context<Self>) {
        let mut p = self.doc.params();
        let next = (p.body_size + delta).clamp(11.0, 26.0);
        p.body_size = next;
        self.theme.typography.body_size = next;
        self.theme_epoch += 1;
        self.doc.set_params(p);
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

        // 表格行：先按 x 落到某一列，再在该列内部反查
        if row.is_table() {
            let fx = f32::from(pos.x);
            let Some(cell) = row.cells.iter().min_by(|a, b| {
                let da = (a.x + a.width / 2.0 - fx).abs();
                let db = (b.x + b.width / 2.0 - fx).abs();
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            }) else {
                return row.box_.src_end;
            };
            // 单元格文字有自己的左边界（对齐余量 + `CELL_PAD_X`），
            // 必须减掉它，否则点出来的位置和画出来的字差一个常量。
            let local_x = px(fx - cell.text_x());
            let Some(line) = cell.lines.first() else {
                return cell.src.start;
            };
            let t = match line.index_for_position(point(local_x, local_y), lh) {
                Ok(i) => i,
                Err(i) => i.min(line.len()),
            };
            return plan.src_index((cell.text_at + t).min(plan.text_len()));
        }

        let local_x = f32::from(pos.x) - row.box_.text_left;

        // 找出落在哪个**视觉行**（一条源码行折行后可能是好几行）
        for (vi, line) in row.lines.iter().enumerate() {
            let top = lh * vi as f32;
            if local_y >= top && local_y < top + lh {
                let t = match line.index_for_position(point(px(local_x), local_y - top), lh) {
                    Ok(i) => i,
                    // Err(usize) 是「越界但给出应钳到的位置」
                    Err(i) => i.min(line.len()),
                };
                return plan.src_index(t.min(plan.text_len()));
            }
        }
        row.box_.src_end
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
        if shift {
            let sel = self.doc.selection();
            self.doc.set_selection_raw(Selection {
                anchor: sel.anchor,
                head: off,
            });
        } else if clicks >= 2 {
            let range = if clicks == 2 {
                self.doc.word_at(off)
            } else {
                self.doc.line_range(off)
            };
            self.doc.set_selection_raw(Selection {
                anchor: range.start,
                head: range.end,
            });
        } else {
            self.doc.set_selection_raw(Selection::caret(off));
        }
        self.sync_media_heights();
        self.sync_collapsed_callouts();
        self.drag_anchor = self.doc.selection().anchor;
        self.dragging = clicks < 2;
        self.reset_caret_blink();
        cx.notify();
    }

    pub fn handle_drag(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        let off = self.offset_for_point(pos);
        self.doc.set_selection_raw(Selection {
            anchor: self.drag_anchor,
            head: off,
        });
        cx.notify();
    }

    pub fn handle_release(&mut self) {
        self.dragging = false;
    }

    /// 光标所在的 (行下标, 单元格下标)
    fn table_cursor(&self) -> Option<(usize, usize)> {
        let head = self.doc.selection().head;
        let (ri, row) =
            self.rows.iter().enumerate().find(|(_, r)| {
                r.is_table() && head >= r.box_.src_start && head <= r.box_.src_end
            })?;
        let ci = row
            .cells
            .iter()
            .position(|c| head >= c.src.start && head <= c.src.end)?;
        Some((ri, ci))
    }

    /// 当前所在单元格（用于高亮）
    pub fn active_cell(&self) -> Option<(usize, usize)> {
        let (ri, ci) = self.table_cursor()?;
        Some((self.rows[ri].line, ci))
    }

    /// 表格里在单元格之间跳转。
    ///
    /// - `backward` = Shift+Tab，退到上一个单元格；到行首则跳到上一行末格
    /// - 正向到行尾则跳到下一行首格
    /// - 不在表格里 → 返回 `false`，交给调用方决定（普通文本里 Tab 插空格）
    ///
    /// 落点选「单元格内容末尾」而不是单元格 src 末尾：
    /// 末尾是 `|` 与空格，属于隐藏内容，光标停在那儿会看着像跑出格子。
    fn move_to_adjacent_cell(&mut self, backward: bool, cx: &mut Context<Self>) -> bool {
        if self.view_mode == ViewMode::Source {
            return false;
        }
        let revision = self.doc.revision();
        if !self.doc.table_tab(backward) {
            return false;
        }
        if revision != self.doc.revision() {
            self.after_edit(cx);
            return true;
        }
        self.scroll_caret_into_view(cx);
        cx.notify();
        true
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
        self.scroll
            .set_offset(point(self.scroll.offset().x, px(new_offset)));
        cx.notify();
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
        let Some(text) = item.text() else { return };
        if text.is_empty() {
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
        let global = match key {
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
                if self.path.is_none() {
                    self.save_as(cx);
                } else {
                    self.save(cx);
                }
                true
            }
            "e" if ctrl && shift => { self.export_file(false, cx); true }
            "p" if ctrl && shift => { self.export_file(true, cx); true }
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
            "backspace" => self.backspace(cx),
            "delete" => self.delete_forward(cx),
            "enter" => {
                if self.view_mode != ViewMode::Source
                    && !ctrl
                    && !shift
                    && self.doc.table_position().is_some()
                {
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
            "tab" => {
                // 表格里 Tab 跳到下一个单元格（Typora 的行为），
                // 在表格里插两个空格只会把竖线推歪。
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
                if self.doc.toggle_inline(marker) {
                    self.after_edit(cx);
                }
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
        if let Some(row) = self
            .rows
            .iter()
            .find(|r| r.is_table() && head >= r.box_.src_start && head <= r.box_.src_end)
        {
            if shift || sel.is_empty() || matches!(dir, "home" | "end") {
                if let Some(at) = table_character_target(&self.doc, &row.cells, head, dir, ctrl) {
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
            let Some(cell) = next.cells.iter().min_by(|a, b| {
                let distance = |c: &PaintedCell| {
                    (c.x - goal_x)
                        .max(0.0)
                        .max((goal_x - c.x - c.width).max(0.0))
                };
                distance(a).total_cmp(&distance(b))
            }) else {
                return head;
            };
            let Some(line) = cell.lines.first() else {
                return cell.src.start;
            };
            let idx = visual_index_at(line, px(goal_x - cell.text_x()), px(0.0), nlh);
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
fn table_character_target(
    doc: &Document,
    cells: &[PaintedCell],
    head: usize,
    dir: &str,
    ctrl: bool,
) -> Option<usize> {
    let index = cells
        .iter()
        .position(|c| c.src.contains(&head) || head == c.src.end)?;
    let cell = &cells[index];
    match dir {
        "home" if !ctrl => Some(cell.src.start),
        "end" if !ctrl => Some(cell.src.end),
        "left" if head == cell.src.start => cells.get(index.checked_sub(1)?).map(|c| c.src.end),
        "right" if head == cell.src.end => cells.get(index + 1).map(|c| c.src.start),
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

fn prev_char(doc: &Document, offset: usize) -> usize {
    doc.previous_grapheme(offset)
}

fn next_char(doc: &Document, offset: usize) -> usize {
    doc.next_grapheme(offset)
}

// ═══════════════════════════════════════════════════════════════
//  Render
// ═══════════════════════════════════════════════════════════════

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

/// 停止输入多久后自动保存（ms）。
pub const AUTOSAVE_DELAY_MS: u64 = 1200;

/// 侧栏宽度。`render_sidebar` 与折行宽度的扣减必须用同一个值。
pub const SIDEBAR_W: f32 = 216.0;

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

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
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

        // 失焦 = 组字一定已经结束（系统会自己收掉组字状态，但 gpui 的
        // Windows 后端不一定转达过来）。不在这里清掉 `marked`，
        // 窗口就可能在重新获得焦点后一直被认为「正在组字」——
        // 那时**所有按键都会被转交给输入法**，Ctrl+Z / Ctrl+A / Delete
        // 全部失灵。宁可多清一次。
        let now_focused = self.focus.is_focused(window);
        if self.focused && !now_focused {
            self.doc.end_undo_group();
            self.marked = None;
            self.marked_cursor = None;
        }
        if self.focused != now_focused {
            self.reset_caret_blink();
        }
        self.focused = now_focused;
        self.ensure_blink_timer(cx);

        // 内容区宽度 = 窗口宽 - 侧栏宽。
        //
        // 之前一律用 `window.viewport_size().width`，侧栏展开后就比
        // 实际可用宽度大 216px：长段落右侧被截断，表格压到段落上。
        let sidebar_w = if self.sidebar { SIDEBAR_W } else { 0.0 };
        let split_scale = if self.view_mode == ViewMode::Split { 0.5 } else { 1.0 };
        let area_w = ((f32::from(window.viewport_size().width) - sidebar_w) * split_scale).max(240.0);
        self.content_area_width = area_w;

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
        self.viewport_height = (f32::from(window.viewport_size().height)
            - TITLEBAR_H
            - if self.view_mode == ViewMode::Edit && self.doc.table_position().is_some() {
                32.0
            } else {
                0.0
            }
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
        self.request_visible_media(&owners, cx);
        self.sync_media_heights();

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
            .on_key_down(cx.listener(|e, ev, window, cx| {
                e.handle_key(ev, window, cx);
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
                        .bg(crate::theme_bridge::hsla(antheia_theme::Rgb::hex(0x5B3E24)))
                        .text_color(crate::theme_bridge::hsla(antheia_theme::Rgb::hex(0xF1C27D)))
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
                d.child(
                    gpui::div()
                        .id("antheia-recovery")
                        .h(px(28.0))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .bg(crate::theme_bridge::hsla(antheia_theme::Rgb::hex(0x294D63)))
                        .text_color(crate::theme_bridge::hsla(antheia_theme::Rgb::hex(0xB7E3FF)))
                        .text_size(px(12.0))
                        .child("检测到上次异常退出的恢复内容，点击恢复")
                        .on_click(move |_, _window, cx| editor.update(cx, |e, cx| e.restore_recovery(cx))),
                )
            })
            .when(self.search.open, |d| d.child(self.render_search(cx)))
            .when(
                self.view_mode == ViewMode::Edit && self.doc.table_position().is_some(),
                |d| d.child(self.render_table_tools(cx)),
            )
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
                            .on_mouse_move({
                                let editor = editor.clone();
                                move |ev: &MouseMoveEvent, window, cx| {
                                    editor.update(cx, |e, cx| {
                                        if e.table_resize.is_some() {
                                            window.set_window_cursor_style(gpui::CursorStyle::ResizeColumn);
                                            e.update_table_resize(ev.position, cx);
                                        } else if e.table_resize_hit(ev.position).is_some() {
                                            window.set_window_cursor_style(gpui::CursorStyle::ResizeColumn);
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
                                // 分栏源码窗不能为百 MB 文档再复制一份全文；大文档只展示
                                // 当前视口附近的源码摘要，编辑仍由左侧主视图负责。
                                let source = if self.doc.len() > 512 * 1024 {
                                    "大文档已启用低内存分栏模式，源码窗只显示当前文档摘要。".to_string()
                                } else {
                                    self.doc.source().to_string()
                                };
                                d.child(
                                    gpui::div()
                                        .id("antheia-split-source")
                                        .w(gpui::relative(0.5))
                                        .h_full()
                                        .overflow_y_scroll()
                                        .overflow_x_scroll()
                                        .scrollbar_width(px(8.0))
                                        .track_scroll(&self.source_scroll)
                                        .p(px(18.0))
                                        .bg(crate::theme_bridge::hsla(theme.surface))
                                        .text_color(crate::theme_bridge::hsla(theme.text_muted))
                                        .text_size(px(13.0))
                                        .font_family(self.fonts.mono.family.clone())
                                        .child(source),
                                )
                                .child(
                                    gpui::div()
                                        .id("antheia-split-rendered")
                                        .w(gpui::relative(0.5))
                                        .h_full()
                                        .overflow_y_scroll()
                                        .overflow_x_scroll()
                                        .scrollbar_width(px(8.0))
                                        .track_scroll(&self.scroll)
                                        .child(DocView::new(editor.clone())),
                                )
                            })
                            .when(view_mode != ViewMode::Split, |d| {
                                d.child(DocView::new(editor.clone()))
                            }),
                    )
                    .child(self.render_scrollbar(cx)),
            )
            .when(self.show_perf, |d| d.child(self.render_perf(cx)))
            .when(view_mode != ViewMode::Edit, |d| {
                d.child(self.render_mode_badge(cx))
            });

        body
    }

}

impl Editor {
    /// 无框窗口下不依赖系统主题滚动条。GPUI 负责滚轮与滚动范围，
    /// 这里补一个始终可见的细滚动条，避免 Windows 自动隐藏策略让用户
    /// 误以为文档没有滚动区域。
    fn render_scrollbar(&self, _cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let bounds = self.scroll.bounds();
        // `ScrollHandle::bounds()` 属于上一轮布局，首帧经常还是 0；编辑器
        // 在渲染前已经算好了真实视口高度，直接使用它才能让滚动条从首帧
        // 就有可见轨道。
        let viewport = self.viewport_height.max(f32::from(bounds.size.height)).max(1.0);
        let max_scroll = f32::from(self.scroll.max_offset().height).abs();
        let track = viewport.max(1.0);
        let thumb = (track * (viewport / (viewport + max_scroll).max(1.0)))
            .clamp(24.0, track);
        let travel = (track - thumb).max(0.0);
        let progress = if max_scroll > 0.0 {
            (-f32::from(self.scroll.offset().y) / max_scroll).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let top = travel * progress;
        let scroll = self.scroll.clone();
        let theme = self.theme.clone();
        gpui::div()
            .id("antheia-scrollbar-overlay")
            .absolute()
            .top(px(0.0))
            .right(px(1.0))
            .w(px(10.0))
            .h(px(track))
            .when(max_scroll > 0.0, |d| {
                d.child(
                    gpui::div()
                        .id("antheia-scrollbar-thumb")
                        .absolute()
                        .top(px(top))
                        .left(px(1.5))
                        .w(px(7.0))
                        .h(px(thumb))
                        .rounded_full()
                        .bg(crate::theme_bridge::rgba(theme.text_muted, 0.55))
                        .on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, _window, _cx| {
                            let y = f32::from(event.position.y) - f32::from(bounds.origin.y);
                            let target = ((y - thumb * 0.5) / travel.max(1.0)).clamp(0.0, 1.0);
                            scroll.set_offset(point(scroll.offset().x, px(-target * max_scroll)));
                        }),
                )
            })
    }

    fn render_titlebar(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = &self.theme;
        let name = self
            .path
            .as_ref()
            .map(|p| {
                p.file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default()
            })
            .unwrap_or_else(|| "未命名".to_string());
        let mode = match self.view_mode {
            ViewMode::Edit => "编辑",
            ViewMode::Source => "源码",
            ViewMode::Split => "分栏",
            ViewMode::Read => "阅读",
        };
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
            .child(
                gpui::div()
                    .text_color(crate::theme_bridge::hsla(theme.text_muted))
                    .text_size(px(12.5))
                    .font_family(self.fonts.body.family.clone())
                    .child(name),
            )
            // 中间空白区负责拖动无边框窗口；按钮本身仍由 GPUI 事件接管，
            // 这样关闭操作会经过脏文档确认，而不会绕过编辑器的保存流程。
            .child(
                gpui::div()
                    .flex_1()
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            // 保存状态。自动保存没有反馈的话，用户不知道到底存没存。
            .child({
                let editor = cx.entity();
                let autosave = self.autosave;
                let (label, color) = match &self.save_error {
                    Some(_) => ("保存失败", antheia_theme::Rgb::hex(0xE06C75)),
                    None if self.saving => ("保存中…", antheia_theme::Rgb::hex(0x6B7A8F)),
                    None if self.dirty => ("未保存", antheia_theme::Rgb::hex(0xD19A66)),
                    None => ("已保存", antheia_theme::Rgb::hex(0x6B7A8F)),
                };
                gpui::div()
                    .id("antheia-save-state")
                    .cursor(gpui::CursorStyle::PointingHand)
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded_sm()
                    .text_color(crate::theme_bridge::hsla(color))
                    .text_size(px(11.5))
                    .font_family(self.fonts.body.family.clone())
                    .child(format!("{label}{}", if autosave { " · 自动" } else { "" }))
                    .on_click(move |_, _w, cx| {
                        editor.update(cx, |e, cx| {
                            // 点一下立刻存，同时把自动保存开关切掉
                            e.autosave = !e.autosave;
                            e.settings.autosave = e.autosave;
                            crate::session::save(&e.settings);
                            e.ensure_autosave_timer(cx);
                            if e.autosave {
                                e.save(cx);
                            }
                            cx.notify();
                        });
                    })
            })
            .child(
                // 视图切换。之前这是个**纯文本标签**，点了没反应 ——
                // 因为 view_mode 根本没传到排版层，切了也不会有变化。
                gpui::div()
                    .id("antheia-mode")
                    .cursor(gpui::CursorStyle::PointingHand)
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded_sm()
                    .text_color(crate::theme_bridge::hsla(theme.accent))
                    .text_size(px(12.0))
                    .font_family(self.fonts.body.family.clone())
                    .child(mode)
                    .on_click(move |_, _window, cx| {
                        editor.update(cx, |e, cx| e.toggle_view(cx));
                    }),
            )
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
                    .hover(|d| d.bg(crate::theme_bridge::hsla(antheia_theme::Rgb::hex(0xC94F5F))))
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

    /// 左侧栏：大纲 / 文件。Ctrl+\` 切换。
    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = self.theme.clone();
        let editor = cx.entity();
        let tab = self.sidebar_tab;

        // overflow_y_scroll 需要先有 id（gpui 里是 Stateful 元素）
        let mut body = gpui::div()
            .id("antheia-sidebar-body")
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.sidebar_scroll)
            .py(px(6.0))
            .px(px(6.0));

        if tab == SidebarTab::Outline {
            if self.outline.is_empty() {
                body = body.child(
                    gpui::div()
                        .px(px(8.0))
                        .py(px(10.0))
                        .text_color(crate::theme_bridge::hsla(theme.text_faint))
                        .text_size(px(12.0))
                        .font_family(self.fonts.body.family.clone())
                        .child("本文档没有标题"),
                );
            }
            // 「当前这一节」的高亮下标：由 `doc_view` 每帧按视口顶部算出来。
            let active = self.active_outline;
            if let Some(active) = active.and_then(|i| self.visible_outline_row(i)) {
                // 侧栏跟随当前章节，点击大纲/滚动正文后高亮项不会跑出侧栏视口。
                self.sidebar_scroll.scroll_to_item(active);
            }
            for (k, item) in self.outline.clone().into_iter().enumerate() {
                if self.outline_item_hidden(k) {
                    continue;
                }
                let editor = editor.clone();
                let offset = item.offset;
                let is_active = active == Some(k);
                let has_children = self.outline.get(k + 1).is_some_and(|next| next.level > item.level);
                let is_collapsed = self.collapsed_outline.contains(&k);
                let collapse_editor = editor.clone();
                // 按层级缩进，最多缩 5 级，再深也只差这么点
                let indent = ((item.level as f32) - 1.0).min(5.0) * 12.0;
                let size = match item.level {
                    1 => 13.0,
                    2 => 12.5,
                    _ => 12.0,
                };
                let row = gpui::div()
                    .id(SharedString::from(format!("outline-{offset}")))
                    .cursor(gpui::CursorStyle::PointingHand)
                    .px(px(6.0))
                    .py(px(3.0))
                    .pl(px(6.0 + indent))
                    .rounded_sm()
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
                    .font_family(self.fonts.body.family.clone())
                    .flex()
                    .items_center()
                    .child(if has_children {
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
                    })
                    .child(gpui::div().flex_1().child(item.title))
                    .on_click(move |_, _w, cx| {
                        editor.update(cx, |e, cx| e.scroll_to_offset(offset, cx));
                    });
                // 两条分支的元素类型不同（`with_animation` 会把元素包一层，
                // 而那一层不实现 `ParentElement`），所以先把标题与点击挂完，
                // 再各自 `into_any_element()` 收口，由外面统一挂进 body。
                let row: gpui::AnyElement = if is_active {
                    // 高亮**淡入**，不硬切。
                    //
                    // 动画 id 带上下标：高亮移到别处时新的一行拿到全新的
                    // 元素状态，动画从头播一遍；停在原地时状态不变，
                    // `with_animation` 播完就不再请求下一帧 —— 不会每帧空转。
                    let hover = theme.hover;
                    let accent = theme.accent;
                    row.with_animation(
                        ("outline-hl", k as u32),
                        Animation::new(std::time::Duration::from_millis(150))
                            .with_easing(gpui::ease_out_quint()),
                        move |d, delta| {
                            d.bg(crate::theme_bridge::rgba(
                                hover.rgb,
                                hover.a as f32 / 255.0 * delta,
                            ))
                            .border_color(crate::theme_bridge::rgba(accent, delta))
                        },
                    )
                    .into_any_element()
                } else {
                    row.into_any_element()
                };
                body = body.child(row);
            }
        } else {
            if self.files.is_empty() {
                body = body.child(
                    gpui::div()
                        .px(px(8.0))
                        .py(px(10.0))
                        .text_color(crate::theme_bridge::hsla(theme.text_faint))
                        .text_size(px(12.0))
                        .font_family(self.fonts.body.family.clone())
                        .child("同目录下没有 Markdown 文件"),
                );
            }
            let current = self.path.clone();
            for path in self.files.clone() {
                let editor = editor.clone();
                let is_cur = current.as_deref() == Some(path.as_path());
                let label = path
                    .file_name()
                    .map(|f| f.to_string_lossy().to_string())
                    .unwrap_or_default();
                body = body.child(
                    gpui::div()
                        .id(SharedString::from(format!("file-{}", label.clone())))
                        .cursor(gpui::CursorStyle::PointingHand)
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded_sm()
                        .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                        .text_color(crate::theme_bridge::hsla(if is_cur {
                            theme.accent
                        } else {
                            theme.text_muted
                        }))
                        .text_size(px(12.0))
                        .font_family(self.fonts.body.family.clone())
                        .child(label)
                        .on_click(move |_, window, cx| {
                            editor.update(cx, |e, cx| {
                                e.request_file_action(FileAction::Open(path.clone()), window, cx)
                            });
                        }),
                );
            }
        }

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
            ));

        let _ = &fonts;
        gpui::div()
            .w(px(SIDEBAR_W))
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
            .child(body)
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

    fn render_mode_badge(&mut self, _cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = &self.theme;
        let hint = match self.view_mode {
            ViewMode::Source => "源码视图：标记全部显示。Ctrl+E 切换",
            ViewMode::Split => "分栏视图",
            ViewMode::Read => "阅读视图：滚动查看",
            ViewMode::Edit => "",
        };
        if hint.is_empty() {
            return gpui::div();
        }
        gpui::div()
            .absolute()
            .right(px(12.0))
            .top(px(8.0))
            .rounded_md()
            .px(px(10.0))
            .py(px(5.0))
            .bg(crate::theme_bridge::rgba(theme.surface_alt, 0.94))
            .text_color(crate::theme_bridge::hsla(theme.text_muted))
            .text_size(px(11.5))
            .font_family(self.fonts.body.family.clone())
            .child(hint)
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
pub fn byte_to_utf16(doc: &Document, byte: usize) -> usize {
    let rope = doc.rope();
    let byte = byte.min(rope.len_bytes());
    // UTF-16 长度：不在 BMP 的字符（emoji 等）占 2 个 code unit，
    // 其余占 1 个。BMP 内的中文汉字正好是 1 个 —— 所以这一层对
    // 中英混排是完全精确的，IME 不会偏。
    // **必须用 byte_slice**：ropey 的 `slice()` 收的是**字符**下标，不是字节下标。
    // 写成 `slice(..byte)` 时 ASCII 恰好正确（1 字节 = 1 字符），
    // 一遇到中文就 `end > len_chars()` 直接 panic —— 崩在 IME 回调里，
    // 表现就是「一打中文输入法就没反应」。
    rope.byte_slice(..byte).chars().map(char::len_utf16).sum()
}

pub fn utf16_to_byte(doc: &Document, unit: usize) -> usize {
    let rope = doc.rope();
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
        let r = input_range(&self.doc, range, self.marked.clone());
        self.marked = None;
        self.marked_cursor = None;
        if text.is_empty() {
            if !r.is_empty() {
                self.doc.replace(r.start, r.end, "");
                self.after_edit(cx);
            }
            self.doc.end_undo_group();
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

/// 某个字节偏移处的光标矩形（窗口坐标）。候选窗定位与滚动跟随都用它。
impl Editor {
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
            table_character_target(&doc, &cells, first.start, "right", false),
            Some(first.start + 3)
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.start + 3, "left", false),
            Some(first.start)
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.end, "left", false),
            Some(first.end - 1)
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.end, "right", false),
            Some(cells[1].src.start)
        );
        assert_eq!(
            table_character_target(&doc, &cells, cells[1].src.start, "left", false),
            Some(first.end)
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.start + 3, "home", false),
            Some(first.start)
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.start + 3, "end", false),
            Some(first.end)
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.start + 3, "home", true),
            None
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
        assert_eq!(d.snap_offset(inside), g.src.start, "必须被拉出 marker");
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

    /// 幂等：已经在正确位置就不该反复调
    #[test]
    fn scroll_converges() {
        let mut off = 0.0f32;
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
