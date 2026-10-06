//! 编辑器视图：持有文档、接收输入、把绘制委托给 [`DocView`]。
//!
//! 这一层只做「意图」：把按键与鼠标事件翻译成对 [`Document`] 的操作。
//! 它**不碰任何几何** —— 坐标换算全部通过上一帧绘制留下的 `rows` 反查，
//! 而那些几何直接来自 gpui 的排版结果。

use std::path::PathBuf;
use std::ops::Range;
use std::rc::Rc;

use antheia_doc::{Document, OutlineItem, RowBox, Selection};
use antheia_theme::{Appearance, Theme};
use gpui::prelude::*;
use gpui::{
    Bounds, Context, Entity, EntityInputHandler, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollHandle, SharedString,
    UTF16Selection, Window, WrappedLine, point, px,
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
}

/// 侧栏显示什么。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarTab {
    Outline,
    Files,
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
    /// 单元格不折行，所以至多一行
    pub lines: Rc<Vec<WrappedLine>>,
}

impl PaintedRow {
    pub fn new(box_: RowBox, plan: &antheia_layout::LinePlan, lines: Rc<Vec<WrappedLine>>) -> Self {
        Self {
            line: box_.line,
            box_,
            plan: plan.clone(),
            lines,
            cells: Vec::new(),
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
        self.cells.iter().find(|c| offset >= c.src.start && offset <= c.src.end).or_else(|| {
            self.cells.iter().min_by_key(|c| {
                c.src.start.abs_diff(offset).min(c.src.end.abs_diff(offset))
            })
        })
    }

    /// 某个字节偏移在屏幕上的 x。表格行走单元格坐标。
    pub fn caret_x(&self, offset: usize, line_height: Pixels) -> Option<Pixels> {
        if self.is_table() {
            let cell = self.cell_for_offset(offset)?;
            let t = self.plan.text_index(offset).saturating_sub(cell.text_at);
            let t = t.min(cell.lines.first().map(|l| l.len()).unwrap_or(0));
            let inner = cell.lines.first()?.position_for_index(t, line_height)?;
            return Some(px(cell.x) + inner.x);
        }
        let plan = &self.plan;
        let line = self.lines.first()?;
        let t = plan.text_index(offset);
        let pos = line.position_for_index(t, line_height)?;
        Some(px(self.box_.text_left) + pos.x)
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
    pub view_mode: ViewMode,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    /// 距上次编辑过去了多久（ms）—— 自动保存的静默计时
    pub since_edit_ms: u64,
    /// 自动保存是否开启（先开着，但要有可见开关）
    pub autosave: bool,
    /// 上次保存是否失败，标题栏要显示出来
    pub save_error: Option<String>,
    /// 自动保存定时器是否已启动
    autosave_started: bool,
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
    blink_started: bool,
    /// 侧栏是否展开
    pub sidebar: bool,
    /// 侧栏当前显示哪一栏
    pub sidebar_tab: SidebarTab,
    /// 同目录下的 markdown 文件
    pub files: Vec<PathBuf>,
    /// 当前文档的大纲（标题列表）
    pub outline: Vec<OutlineItem>,
    /// 表格列宽缓存：`块下标 → (排版代数, 列宽)`
    ///
    /// 列宽要跨整张表统一量，不看全表就会在滚动时跳动；但每帧重量一遍
    /// 又太浪费，所以按**排版代数**缓存 —— 只有文档真的重排过才重算。
    pub table_cols: std::collections::HashMap<usize, (u64, Vec<f32>)>,

    // ── 输入状态 ──────────────────────────────────────
    /// 点击拖动选择中
    dragging: bool,
    /// 光标动画状态（平滑移动 + 平滑明灭）
    pub caret_anim: CaretAnim,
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
        Self {
            doc,
            theme,
            theme_epoch: 1,
            fonts,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            view_mode: ViewMode::Edit,
            path: None,
            dirty: false,
            since_edit_ms: 0,
            autosave: true,
            save_error: None,
            autosave_started: false,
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
            blink_started: false,
            table_cols: std::collections::HashMap::new(),
            dragging: false,
            caret_anim: CaretAnim::new(),
            focused: false,
            drag_anchor: 0,
            marked: None,
        }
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
        self.caret_anim.idle_ms = 0.0;
        self.caret_anim.alpha = 1.0;
    }

    /// 启动光标动画定时器。只启动一次。
    ///
    /// 关键点：
    /// - **间隔自适应**：移动时 16ms，明灭时 55ms，空闲 300ms。
    /// - **只在状态真的变了才 notify**：静止时一次重绘都没有。
    ///   之前是 60ms 死循环无条件重绘，空闲也在满负荷跑，这才是延迟的来源。
    fn ensure_blink_timer(&mut self, cx: &mut Context<Self>) {
        if self.blink_started {
            return;
        }
        self.blink_started = true;
        let editor = cx.entity();
        cx.spawn(async move |_this, cx| {
            let mut last = std::time::Instant::now();
            loop {
                let wait = editor
                    .update(cx, |e, _| e.caret_anim.next_tick_ms(e.focused).min(400))
                    .unwrap_or(400);
                gpui::Timer::after(std::time::Duration::from_millis(wait)).await;
                let now = std::time::Instant::now();
                let dt = now.duration_since(last).as_secs_f64() * 1000.0;
                last = now;
                // 实体被释放就退出，别留下野循环
                let ok = editor
                    .update(cx, |e, cx| {
                        let blinking = e.focused && !e.doc.selection().is_empty();
                        let _ = blinking;
                        let changed = e.caret_anim.advance(dt, e.focused);
                        if changed {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !ok {
                    break;
                }
            }
        })
        .detach();
    }

    fn after_edit(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
        // 打字/粘贴/删除后光标**直接跳**到新位置，不做滑动。
        // 滑动动画留给「点一下跳很远」这类操作 —— 那个滑一下好看，
        // 而每敲一个字都滑一下只会变成跳闪。
        self.caret_anim.snap();
        // 重新开始自动保存的静默计时：连续打字时不该每敲一个字写一次盘
        self.since_edit_ms = 0;
        self.ensure_autosave_timer(cx);
        // 大纲跟着内容走 —— 但**只在侧栏开着的时候**算。
        // `outline()` 要遍历全部排版行，20000 行的文档每个按键都白跑一遍
        // 是纯粹的浪费（侧栏收起来时没人看得到）。
        if self.sidebar {
            self.outline = self.doc.outline();
        }
        self.caret_anim.idle_ms = 0.0;
        self.perf.layout_us = self.doc.stats().layout_us;
        cx.notify();
    }

    pub fn insert_text(&mut self, s: &str, cx: &mut Context<Self>) {
        if s.is_empty() {
            return;
        }
        // 插入位置必须先离开 marker，否则会插到 `**` 中间
        let head = self.doc.snap_offset(self.doc.selection().head);
        self.doc.set_selection_raw(Selection::caret(head));
        self.doc.insert(s);
        self.after_edit(cx);
    }

    pub fn backspace(&mut self, cx: &mut Context<Self>) {
        let head = self.doc.snap_offset(self.doc.selection().head);
        self.doc.set_selection_raw(Selection::caret(head));
        self.doc.delete_backward();
        self.after_edit(cx);
    }

    pub fn delete_forward(&mut self, cx: &mut Context<Self>) {
        let head = self.doc.snap_offset(self.doc.selection().head);
        self.doc.set_selection_raw(Selection::caret(head));
        self.doc.delete_forward();
        self.after_edit(cx);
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
        cx.notify();
    }

    pub fn toggle_view(&mut self, cx: &mut Context<Self>) {
        // Edit ⇄ Source ⇄ Read 三态循环（Split 还没做，先跳过）
        let next = match self.view_mode {
            ViewMode::Edit => ViewMode::Source,
            ViewMode::Source => ViewMode::Read,
            _ => ViewMode::Edit,
        };
        self.set_view(next, cx);
    }

    /// 保留旧的四态循环（Split / Read 还没实现，先不接 UI）
    #[allow(dead_code)]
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
        self.after_edit(cx);
    }

    /// 重建侧栏需要的数据：同目录的 md 文件 + 本文档大纲。
    ///
    /// 大纲跟着文档走，每次内容变化后刷新；文件列表只在打开文件时刷新。
    pub fn refresh_sidebar(&mut self) {
        self.outline = self.doc.outline();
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

    /// 打开另一个文件。
    pub fn open_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        match antheia_io::read_text(&path) {
            Ok((text, _enc)) => {
                self.doc = antheia_doc::Document::new(&text, self.doc.params());
                self.doc.set_selection_raw(antheia_doc::Selection::caret(0));
                self.path = Some(path);
                self.dirty = false;
                // 换了文件，滚动位置与旧文档的行不再对应
                self.scroll.set_offset(gpui::point(px(0.0), px(0.0)));
                self.refresh_sidebar();
                self.after_edit(cx);
            }
            Err(err) => {
                eprintln!("[antheia] 打开 {} 失败: {err}", path.display());
            }
        }
    }

    /// 存盘。返回是否成功。
    ///
    /// 用 `write_atomic`（先写临时文件再 rename），免得写到一半崩了
    /// 把原文件弄成半截的。
    pub fn save(&mut self) -> bool {
        let Some(path) = self.path.clone() else {
            // 没有文件路径（示例文档）就不存
            return false;
        };
        let text = self.doc.text();
        match antheia_io::write_atomic(&path, &text) {
            Ok(()) => {
                self.dirty = false;
                self.save_error = None;
                self.since_edit_ms = 0;
                true
            }
            Err(err) => {
                // 存失败必须让用户看见 —— 静默失败等于丢数据
                self.save_error = Some(format!("{err}"));
                false
            }
        }
    }

    /// 自动保存定时器。
    ///
    /// 每 500ms 醒一次：距上次编辑超过 `AUTOSAVE_DELAY_MS` 且有改动就写盘。
    /// 醒来的频率与是否写盘是两件事 —— 就算没到时间也只占一次极短的
    /// 检查，代价可以忽略；而如果按「到点才醒」的方式排程，
    /// 每次打字都要重排一个定时器，比这里更麻烦也更容易漏。
    fn ensure_autosave_timer(&mut self, cx: &mut Context<Self>) {
        if self.autosave_started {
            return;
        }
        self.autosave_started = true;
        let editor = cx.entity();
        cx.spawn(async move |_this, cx| {
            loop {
                gpui::Timer::after(std::time::Duration::from_millis(500)).await;
                // 需要重绘（保存状态变了）时才 notify
                let needs_notify = editor
                    .update(cx, |e, cx| {
                        e.since_edit_ms += 500;
                        let was_dirty = e.dirty;
                        if e.autosave && e.dirty && e.since_edit_ms >= AUTOSAVE_DELAY_MS {
                            e.save();
                        }
                        let changed = was_dirty != e.dirty || e.save_error.is_some();
                        if changed {
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !needs_notify {
                    break; // 实体被释放了
                }
            }
        })
        .detach();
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
        self.after_edit(cx);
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
        let Some(row) = self.rows.iter().rev().find(|r| r.box_.contains_y(y)) else {
            // 点在所有行之下（含末尾留白）→ 文档末尾
            return self.doc.len();
        };
        let Some(plan) = self.doc.layout().lines.get(row.line) else {
            return 0;
        };
        let lh = px(row.box_.line_height);
        let local_y = px(y - row.box_.y_top);

        // 表格行：先按 x 落到某一列，再在该列内部反查
        if row.is_table() {
            let fx = f32::from(pos.x);
            let Some(cell) = row
                .cells
                .iter()
                .min_by(|a, b| {
                    let da = (a.x + a.width / 2.0 - fx).abs();
                    let db = (b.x + b.width / 2.0 - fx).abs();
                    da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                })
            else {
                return row.box_.src_end;
            };
            let local_x = px(fx - cell.x);
            let Some(line) = cell.lines.first() else { return cell.src.start };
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

    /// 屏幕坐标 → 源码偏移（点击）。
    pub fn handle_click(&mut self, pos: Point<Pixels>, shift: bool, cx: &mut Context<Self>) {
        let off = self.offset_for_point(pos);
        if shift {
            let sel = self.doc.selection();
            self.doc.set_selection_raw(Selection { anchor: sel.anchor, head: off });
        } else {
            self.doc.set_selection_raw(Selection::caret(off));
        }
        self.drag_anchor = off;
        self.dragging = true;
        self.caret_anim.idle_ms = 0.0;
        cx.notify();
    }

    pub fn handle_drag(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        let off = self.offset_for_point(pos);
        self.doc.set_selection_raw(Selection { anchor: self.drag_anchor, head: off });
        cx.notify();
    }

    pub fn handle_release(&mut self) {
        self.dragging = false;
    }

    /// 光标当前在不在表格行里
    pub fn in_table(&self) -> bool {
        let head = self.doc.selection().head;
        self.rows
            .iter()
            .any(|r| r.is_table() && head >= r.box_.src_start && head <= r.box_.src_end)
    }

    /// 表格里左右键：在**同一行**的相邻单元格之间跳。
    ///
    /// 到头之后返回 `false`，交给 `move_caret` 做普通的按字符移动 ——
    /// 这样「在最后一格再按右键」会走到该格末尾，而不是卡住不动。
    fn move_table_cell(&mut self, forward: bool, shift: bool, cx: &mut Context<Self>) -> bool {
        let Some((row_idx, cur)) = self.table_cursor() else {
            return false;
        };
        let row = &self.rows[row_idx];
        let target = if forward {
            if cur + 1 < row.cells.len() { cur + 1 } else { return false }
        } else if cur > 0 {
            cur - 1
        } else {
            return false;
        };
        let cell = &row.cells[target];
        // 进去落在格子的开头，出来落在开头 —— 连续按可以一路扫过整行
        let at = cell.src.start;
        if shift {
            let sel = self.doc.selection();
            self.doc
                .set_selection_raw(Selection { anchor: sel.anchor, head: at });
        } else {
            self.doc.set_selection_raw(Selection::caret(at));
        }
        self.reset_caret_blink();
        self.caret_anim.snap();
        self.scroll_line_to(at, cx);
        cx.notify();
        true
    }

    /// 表格里上下键：跳到上/下一行的**同一列**。
    /// 列数不同就落到那一行的最后一格。
    fn move_table_row(&mut self, forward: bool, shift: bool, cx: &mut Context<Self>) -> bool {
        let Some((row_idx, cur)) = self.table_cursor() else {
            return false;
        };
        let block = self.rows[row_idx].plan.block_index;
        let mut order: Vec<usize> = self
            .rows
            .iter()
            .filter(|r| r.is_table() && r.plan.block_index == block)
            .map(|r| r.line)
            .collect();
        order.sort_unstable();
        let Some(pos) = order.iter().position(|l| *l == self.rows[row_idx].line) else {
            return false;
        };
        let next = if forward {
            order.get(pos + 1).copied()
        } else if pos > 0 {
            order.get(pos - 1).copied()
        } else {
            None
        };
        let Some(next) = next else { return false };
        let Some(row) = self.rows.iter().find(|r| r.line == next) else {
            return false;
        };
        let Some(cell) = row.cells.get(cur).or_else(|| row.cells.last()) else {
            return false;
        };
        let at = cell.src.start;
        if shift {
            let sel = self.doc.selection();
            self.doc
                .set_selection_raw(Selection { anchor: sel.anchor, head: at });
        } else {
            self.doc.set_selection_raw(Selection::caret(at));
        }
        self.reset_caret_blink();
        self.caret_anim.snap();
        self.scroll_line_to(at, cx);
        cx.notify();
        true
    }

    /// 光标所在的 (行下标, 单元格下标)
    fn table_cursor(&self) -> Option<(usize, usize)> {
        let head = self.doc.selection().head;
        let (ri, row) = self.rows.iter().enumerate().find(|(_, r)| {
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
        let head = self.doc.selection().head;
        // 找到光标所在（或紧邻）的表格行
        let Some(row) = self
            .rows
            .iter()
            .find(|r| r.is_table() && head >= r.box_.src_start && head <= r.box_.src_end)
        else {
            return false;
        };
        let cur = match row
            .cells
            .iter()
            .position(|c| head >= c.src.start && head <= c.src.end)
        {
            Some(i) => i,
            None => return false,
        };
        // 找出表格里全部数据行（按行号排序），以便跨行跳
        let table_rows: Vec<usize> = self
            .rows
            .iter()
            .filter(|r| r.is_table() && r.plan.block_index == row.plan.block_index)
            .map(|r| r.line)
            .collect();
        let Some(pos_in_table) = table_rows.iter().position(|l| *l == row.line) else {
            return false;
        };
        let (target_line, target_col) = if !backward {
            if cur + 1 < row.cells.len() {
                (row.line, cur + 1)
            } else if let Some(next) = table_rows.get(pos_in_table + 1) {
                (*next, 0)
            } else {
                return true; // 已经是最后一个单元格
            }
        } else if cur > 0 {
            (row.line, cur - 1)
        } else if let Some(prev) = pos_in_table.checked_sub(1).and_then(|p| table_rows.get(p)) {
            let prev_row = self.rows.iter().find(|r| r.line == *prev);
            match prev_row {
                Some(pr) if !pr.cells.is_empty() => (*prev, pr.cells.len() - 1),
                _ => return true,
            }
        } else {
            return true
        };

        let Some(trow) = self.rows.iter().find(|r| r.line == target_line) else {
            return true;
        };
        let Some(cell) = trow.cells.get(target_col) else {
            return true;
        };
        let end = cell.src.end;
        self.doc.set_selection_raw(Selection::caret(end));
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
        let head = self.doc.selection().head;
        self.scroll_line_to(head, cx);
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
        let Some(new_offset) = scroll_offset_for_line(
            self.doc.y_of_line(idx),
            self.doc.line_height_of(idx),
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
        if sel.is_empty() {
            return;
        }
        self.doc.replace(sel.start(), sel.end(), "");
        self.after_edit(cx);
    }

    pub fn do_paste(&mut self, _: &Paste, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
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

    pub fn handle_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        // 阅读模式：只放行复制类的动作（走的 action 系统，不经这里），
        // 其它按键一律不处理，交给浏览器式的滚动等默认行为。
        if !self.is_editable() {
            return false;
        }
        self.reset_caret_blink();
        let m = ev.keystroke.modifiers;
        let ctrl = m.control;
        let shift = m.shift;
        let key = ev.keystroke.key.as_str();
        let mut handled = true;

        match key {
            // 表格里左右键在**单元格之间**跳（Typora 的行为），
            // 到本行首/末格之后再按才变成普通的按字符移动。
            "left" | "right" if self.in_table() => {
                if !self.move_table_cell(key == "right", shift, cx) {
                    self.move_caret(key, shift, ctrl, cx);
                }
            }
            "left" | "right" | "up" | "down" | "home" | "end" => {
                self.move_caret(key, shift, ctrl, cx);
            }
            "backspace" => self.backspace(cx),
            "delete" => self.delete_forward(cx),
            "enter" => {
                self.insert_text("\n", cx);
            }
            "up" | "down" if self.in_table() => {
                if !self.move_table_row(key == "down", shift, cx) {
                    self.move_caret(key, shift, ctrl, cx);
                }
            }
            "tab" => {
                // 表格里 Tab 跳到下一个单元格（Typora 的行为），
                // 在表格里插两个空格只会把竖线推歪。
                if !self.move_to_adjacent_cell(shift, cx) {
                    self.insert_text("  ", cx);
                }
            }
            "escape" => {
                self.doc.set_selection_raw(Selection::caret(self.doc.selection().head));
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
                self.after_edit(cx);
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
            "s" if ctrl => {
                self.save();
                cx.notify();
            }
            "s" if ctrl && shift => self.autosave = !self.autosave,
            "z" if ctrl && shift => self.redo(cx),
            "z" if ctrl => self.undo(cx),
            "y" if ctrl => self.redo(cx),
            "a" if ctrl => {
                self.doc.set_selection_raw(Selection { anchor: 0, head: self.doc.len() });
                cx.notify();
            }
            _ => handled = false,
        }
        handled
    }

    fn move_caret(&mut self, dir: &str, shift: bool, ctrl: bool, cx: &mut Context<Self>) {
        self.reset_caret_blink();
        let sel = self.doc.selection();
        let head = sel.head;
        let target = match dir {
            "left" => {
                if !shift && !sel.is_empty() {
                    sel.start()
                } else {
                    // 一步跳过整个 marker：snap 之后自然实现
                    self.doc.snap_offset(prev_char(&self.doc, head))
                }
            }
            "right" => {
                if !shift && !sel.is_empty() {
                    sel.end()
                } else {
                    next_char(&self.doc, head)
                }
            }
            "up" | "down" => self.move_vertical(dir, head, cx),
            "home" => self.doc.line_of(head).map(|p| p.src.start).unwrap_or(head),
            "end" => self.doc.line_of(head).map(|p| p.src.end).unwrap_or(head),
            _ => head,
        };
        let _ = ctrl;
        let next = if shift {
            Selection { anchor: sel.anchor, head: target }
        } else {
            Selection::caret(target)
        };
        self.doc.set_selection_raw(next);
        self.caret_anim.idle_ms = 0.0;
        self.scroll_caret_into_view(cx);
        cx.notify();
    }

    /// 上下移动。跨逻辑行时按**屏幕行**走，而不是源码行 ——
    /// 否则在折行段落里按 ↓ 会一次跳过好几行。
    fn move_vertical(&mut self, dir: &str, head: usize, _cx: &mut Context<Self>) -> usize {
        let plan = match self.doc.line_of(head) {
            Some(p) => p,
            None => return head,
        };
        let row_index = self.doc.layout().line_at(head).unwrap_or(0);
        let row = self.rows.iter().find(|r| r.line == row_index);
        // 记住当前视觉行内的横向位置，跨行时恢复
        let goal = head;
        let next_row = if dir == "up" {
            row_index.checked_sub(1)
        } else {
            self.doc.layout().lines.get(row_index + 1).map(|_| row_index + 1)
        };
        let Some(ni) = next_row else { return head };
        let Some(next_plan) = self.doc.layout().lines.get(ni) else { return head };
        // 用列偏移近似：换成「距行首的字节数」按比例映射到新行
        let col = head.saturating_sub(plan.src.start);
        let target = (next_plan.src.start + col).min(next_plan.src.end);
        let _ = (row, goal);
        // 不能落在 marker 里
        next_plan.snap_out_of_gaps(target)
    }
}

fn prev_char(doc: &Document, offset: usize) -> usize {
    if offset == 0 {
        return 0;
    }
    let rope = doc.rope();
    let ci = rope.byte_to_char(offset);
    if ci == 0 { return 0 }
    rope.char_to_byte(ci - 1)
}

fn next_char(doc: &Document, offset: usize) -> usize {
    if offset >= doc.len() {
        return doc.len();
    }
    let rope = doc.rope();
    let ci = rope.byte_to_char(offset);
    rope.char_to_byte(ci + 1)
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
    let want_top = pad_top + margin;
    let want_bottom = pad_top + vh - margin;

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
    let head = sel.head.min(doc.len());
    let start = doc.slice(0..head).rfind('\n').map(|i| i + 1).unwrap_or(0);
    let rest = doc.slice(head..doc.len());
    let end = head + rest.find('\n').unwrap_or(rest.len());
    let mut line = doc.slice(start..end);
    // 带上行尾换行，粘到别处不会和下一行粘成一坨（终端的惯例）
    if !line.ends_with('\n') {
        line.push('\n');
    }
    line
}

// ═══════════════════════════════════════════════════════════════
//  光标动画
// ═══════════════════════════════════════════════════════════════

/// 打字/移动光标之后，等这么久才开始明灭。
/// 停止输入多久后自动保存（ms）。
pub const AUTOSAVE_DELAY_MS: u64 = 1200;

/// 侧栏宽度。`render_sidebar` 与折行宽度的扣减必须用同一个值。
pub const SIDEBAR_W: f32 = 216.0;
pub const CARET_IDLE_MS: f64 = 420.0;
/// 明灭一个完整周期。
pub const CARET_BLINK_PERIOD_MS: f64 = 1100.0;
/// 位置平滑的时间常数（毫秒）。越小越跟手，越大越「飘」。
const CARET_MOVE_TAU_MS: f64 = 42.0;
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
        }
        self.tx = x;
        self.ty = y;
        self.h = h;
    }

    /// 推进 `dt_ms` 毫秒。返回是否需要重绘。
    pub fn advance(&mut self, dt_ms: f64, blinking_allowed: bool) -> bool {
        self.idle_ms += dt_ms;
        let before = (self.x, self.y, self.alpha);

        // ── 位置：指数平滑 ──
        if self.placed {
            let k = 1.0 - (-dt_ms / CARET_MOVE_TAU_MS).exp();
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
            let phase = (self.idle_ms / CARET_BLINK_PERIOD_MS) * std::f64::consts::TAU;
            0.5 + 0.5 * phase.cos()
        };
        // alpha 也平滑逼近，避免切相位时出现台阶
        let k = (1.0 - (-dt_ms / 70.0).exp()) as f32;
        self.alpha += (target_alpha as f32 - self.alpha) * k;

        let changed = (self.x - before.0).abs() > CARET_MOVE_EPS
            || (self.y - before.1).abs() > CARET_MOVE_EPS
            || (self.alpha - before.2).abs() > CARET_ALPHA_EPS;
        self.dirty = changed;
        changed
    }

    /// **立刻**落到目标位置，不做滑动。
    ///
    /// 打字时必须这样：滑动的时间常数是 42ms，一个按键要好几帧才收敛，
    /// 而每次收敛都要重画整篇可见内容 —— 10 个按键就是 ~100 帧。
    /// 用户看到的就是「大幅度的跳闪」。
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
            return 16;
        }
        if self.idle_ms < CARET_IDLE_MS {
            return 40; // 静默期结束前，光标要从暗恢复到亮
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
            if !self.focus.is_focused(window) {
                window.activate_window();
                self.focus.focus(window);
            }
        }

        self.focused = self.focus.is_focused(window);
        self.ensure_blink_timer(cx);

        let editor = cx.entity();
        let theme = &self.theme;
        let view_mode = self.view_mode;

        // 内容区宽度 = 窗口宽 - 侧栏宽。
        //
        // 之前一律用 `window.viewport_size().width`，侧栏展开后就比
        // 实际可用宽度大 216px：长段落右侧被截断，表格压到段落上。
        let sidebar_w = if self.sidebar { SIDEBAR_W } else { 0.0 };
        let area_w = (f32::from(window.viewport_size().width) - sidebar_w).max(240.0);
        self.content_area_width = area_w;

        // 内容区宽度变了要同步给排版，否则折行位置会错
        let want = usable_width(px(area_w), theme);
        if (want - self.content_width).abs() > 0.5 {
            self.content_width = want;
            let mut p = self.doc.params();
            p.content_width = want;
            self.doc.set_params(p);
        }

        // **真正的视口高度**：滚动容器里子元素的 bounds.size.height 是
        // 「整篇文档那么高」，拿它当视口会让 visible_range 一次返回所有行
        // （大文档直接卡死），也会让 scroll_caret_into_view 永远不滚动。
        self.viewport_height =
            (f32::from(window.viewport_size().height) - TITLEBAR_H).max(1.0);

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
            self.scroll.set_offset(point(self.scroll.offset().x, px(target)));
        }

        let body = gpui::div()
            .size_full()
            .bg(crate::theme_bridge::hsla(theme.bg))
            .flex()
            .flex_col()
            .child(self.render_titlebar(cx))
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
                    .overflow_hidden()
                    .when(self.sidebar, |d| d.child(self.render_sidebar(cx)))
                    .child(
                        gpui::div()
                    .id("antheia-content")
                    .min_h_0()
                    .flex_1()
                    .relative()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .focusable()
                    .track_focus(&self.focus)
                    .on_mouse_down(MouseButton::Left, {
                        let editor = editor.clone();
                        move |ev: &MouseDownEvent, window, cx| {
                            editor.update(cx, |e, cx| {
                                window.activate_window();
                                e.focus.focus(window);
                                e.handle_click(ev.position, ev.modifiers.shift, cx);
                            });
                        }
                    })
                    .on_mouse_move({
                        let editor = editor.clone();
                        move |ev: &MouseMoveEvent, _window, cx| {
                            editor.update(cx, |e, cx| {
                                if e.dragging {
                                    e.handle_drag(ev.position, cx);
                                }
                            });
                        }
                    })
                    .on_mouse_up(MouseButton::Left, {
                        let editor = editor.clone();
                        move |_: &MouseUpEvent, _window, cx| {
                            editor.update(cx, |e, _| e.handle_release());
                        }
                    })
                    .on_key_down({
                        let editor = editor.clone();
                        move |ev: &KeyDownEvent, _window, cx| {
                            editor.update(cx, |e, cx| e.handle_key(ev, cx));
                        }
                    })
                    // 复制/剪切/粘贴走 action，不在 handle_key 里手写快捷键
                    .on_action(cx.listener(Self::do_copy))
                    .on_action(cx.listener(Self::do_cut))
                    .on_action(cx.listener(Self::do_paste))
                    .child(DocView::new(editor.clone())),
                    ),
            )
            .when(self.show_perf, |d| d.child(self.render_perf(cx)))
            .when(view_mode != ViewMode::Edit, |d| d.child(self.render_mode_badge(cx)));

        body
    }
}

impl Editor {
    fn render_titlebar(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = &self.theme;
        let name = self
            .path
            .as_ref()
            .map(|p| p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default())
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
            .child(
                {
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
                        .child("☰")
                        .text_size(px(14.0))
                        .on_click(move |_, _w, cx| {
                            editor.update(cx, |e, cx| {
                                e.sidebar = !e.sidebar;
                                if e.sidebar {
                                    e.refresh_sidebar();
                                }
                                cx.notify();
                            });
                        })
                },
            )
            .child(
                gpui::div()
                    .text_color(crate::theme_bridge::hsla(theme.text_muted))
                    .text_size(px(12.5))
                    .font_family(self.fonts.body.family.clone())
                    .child(name),
            )
            .child(gpui::div().flex_1())
            // 保存状态。自动保存没有反馈的话，用户不知道到底存没存。
            .child(
                {
                    let editor = cx.entity();
                    let autosave = self.autosave;
                    let (label, color) = match &self.save_error {
                        Some(_) => ("保存失败", antheia_theme::Rgb::hex(0xE06C75)),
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
                        .child(format!(
                            "{label}{}",
                            if autosave { " · 自动" } else { "" }
                        ))
                        .on_click(move |_, _w, cx| {
                            editor.update(cx, |e, cx| {
                                // 点一下立刻存，同时把自动保存开关切掉
                                e.autosave = !e.autosave;
                                if e.autosave {
                                    e.save();
                                }
                                cx.notify();
                            });
                        })
                },
            )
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
            for item in self.outline.clone() {
                let editor = editor.clone();
                let offset = item.offset;
                // 按层级缩进，最多缩 5 级，再深也只差这么点
                let indent = ((item.level as f32) - 1.0).min(5.0) * 12.0;
                let size = match item.level {
                    1 => 13.0,
                    2 => 12.5,
                    _ => 12.0,
                };
                body = body.child(
                    gpui::div()
                        .id(SharedString::from(format!("outline-{offset}")))
                        .cursor(gpui::CursorStyle::PointingHand)
                        .px(px(6.0))
                        .py(px(3.0))
                        .pl(px(6.0 + indent))
                        .rounded_sm()
                        .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                        .text_color(crate::theme_bridge::hsla(if item.level <= 2 {
                            theme.text
                        } else {
                            theme.text_muted
                        }))
                        .text_size(px(size))
                        .font_family(self.fonts.body.family.clone())
                        .child(item.title)
                        .on_click(move |_, _w, cx| {
                            editor.update(cx, |e, cx| e.scroll_to_offset(offset, cx));
                        }),
                );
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
                        .on_click(move |_, _w, cx| {
                            editor.update(cx, |e, cx| e.open_path(path.clone(), cx));
                        }),
                );
            }
        }

        // 顶部的两个 tab
        let mk_tab = |label: &'static str, want: SidebarTab, cur: SidebarTab, editor: Entity<Editor>, theme: &Theme| {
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
            .child(mk_tab("大纲", SidebarTab::Outline, tab, editor.clone(), &theme))
            .child(mk_tab("文件", SidebarTab::Files, tab, editor.clone(), &theme));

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
    /// 组字期间 `marked` 有值时**必须报组字区间**，而不是光标位置 ——
    /// 系统据此判断「这次组字替换的是哪一段」，也是候选窗定位的基准。
    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let r = self.marked.clone().unwrap_or_else(|| self.doc.selection().range());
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

    /// 组字结束。系统会把当前组字串清掉。
    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    /// **提交文本**（普通按键与输入法上屏都走这里）。
    ///
    /// `range = None` 表示「替换当前选区」。组字提交时，选区正好覆盖组字串
    /// （见 `replace_and_mark_text_in_range`），所以这里替换得刚刚好。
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
        self.marked = None;
        let r = match range {
            Some(r) => {
                let lo = r.start.min(r.end);
                let hi = r.start.max(r.end);
                utf16_to_byte(&self.doc, lo)..utf16_to_byte(&self.doc, hi)
            }
            None => self.doc.selection().range(),
        };
        if text.is_empty() {
            if !r.is_empty() {
                self.doc.replace(r.start, r.end, "");
                self.after_edit(cx);
            }
            return;
        }
        self.doc.replace(r.start, r.end, text);
        self.after_edit(cx);
    }

    /// **组字中**。`range = None` 表示替换当前选区。
    ///
    /// 关键：插入组字串之后，**选区要覆盖整个组字串**，而不是塌成光标。
    /// 塌成光标的话，下一次 `replace_text_in_range`（提交最终串）会插到
    /// 组字串**前面**，用户看到的就是「nihao你好」。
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
        let r = match range_utf16 {
            Some(r) => {
                let lo = r.start.min(r.end);
                let hi = r.start.max(r.end);
                utf16_to_byte(&self.doc, lo)..utf16_to_byte(&self.doc, hi)
            }
            None => self.doc.selection().range(),
        };
        let start = r.start;
        self.doc.replace(start, r.end, new_text);

        // 组字串在文档里的位置
        let inserted = start..start + new_text.len();
        self.marked = Some(inserted.clone());
        // 选区覆盖整个组字串：下一次提交会整段替换掉它
        self.doc.set_selection_raw(Selection { anchor: inserted.start, head: inserted.end });

        // 组字内部的光标位置（拼音框里的光标）
        if let Some(sr) = new_selected_range {
            let head = utf16_to_byte(&self.doc, inserted.start + sr.start);
            self.doc.set_selection_raw(Selection { anchor: inserted.start, head: head.max(inserted.start) });
        }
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
            .find(|r| offset >= r.box_.src_start && offset <= r.box_.src_end)?;
        let lh = px(row.box_.line_height);
        let x = row.caret_x(offset, lh)?;
        Some(Bounds::new(
            point(x, px(row.box_.y_top)),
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
            assert_eq!(byte_to_utf16(&d, byte), byte, "ASCII 下字节数就是 UTF-16 长度");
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
            assert_eq!(utf16_to_byte(&d, unit), byte, "byte={byte} 的往返必须回到原处");
        }
        // 每个字符边界都能往返
        for (byte, ch) in text.char_indices() {
            let unit = byte_to_utf16(&d, byte);
            assert_eq!(utf16_to_byte(&d, unit + ch.len_utf16()), byte + ch.len_utf8());
        }
    }

    /// 组合字符（e + 组合重音）不能被拆开
    #[test]
    fn utf16_keeps_combining_marks_with_base_char() {
        let text = "e\u{0301}x";
        let d = doc(text);
        // 'e' 1 字节 + 组合重音 2 字节 = 3 字节处，正好是两个 code point
        assert_eq!(byte_to_utf16(&d, 3), 2, "两个 code point = 两个 UTF-16 unit");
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
        d.set_selection_raw(Selection { anchor: marked.start, head: marked.end });
        assert_eq!(d.selection().range(), marked, "组字期间选区要覆盖组字串");

        d.replace(marked.start, marked.end, "nihao");
        let marked = marked.start..marked.start + 5;
        d.set_selection_raw(Selection { anchor: marked.start, head: marked.end });

        // 提交：整段替换
        d.replace(marked.start, marked.end, "你好");
        assert_eq!(d.slice(0..d.len()), "你好", "不能出现 nihao你好 这种残留");
        assert_eq!(d.len(), 6);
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
        assert_eq!(repaints, 0, "未闪烁且光标不动时不该重绘，实际 {repaints} 次");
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
            a.idle_ms += 16.0;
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
        assert_eq!(clip_sel("**bold**", 0, 8), "**bold**", "要复制源码，星号不能丢");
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
        // 内容顶在窗口 0，y=300 的行落在 300..328，在 44..644 之间
        assert_eq!(scroll_offset_for_line(300.0, 28.0, 0.0, VH, PAD), None);
    }

    /// 目标在**下面** → 平移量要变成负的（往下滚）
    #[test]
    fn line_below_viewport_scrolls_down() {
        let off = scroll_offset_for_line(5000.0, 28.0, 0.0, VH, PAD).expect("应该滚");
        assert!(off < 0.0, "往下滚时平移量必须是负的，实际 {off}");
        // 滚完之后这一行的**底**应贴在视口下沿内侧
        let row_top = off + 5000.0;
        let expect_top = PAD + VH - 28.0 * 0.5 - 28.0;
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
        let row_top = off + 9000.0;
        let row_bottom = row_top + h;
        assert!(row_top >= PAD, "行顶应在上沿之下，实际 {row_top}");
        assert!(
            row_bottom <= PAD + VH + 0.5,
            "行底应在下沿之上，实际 {row_bottom}"
        );
    }
}
