//! 文档视图：**自绘一切**的自定义 Element。
//!
//! ## 一次 shaping，四个需求共用
//!
//! ```text
//! for 行 in 可见行:
//!     WrappedLine = shape_text(text, font_size, runs, wrap_width)   ← 唯一的排版
//!     ├─ 画字形        line.paint(origin, …)
//!     ├─ 光标 x        position_for_index(byte, line_height) → (x, y)
//!     ├─ 选区矩形      同上，取区间两端
//!     └─ 命中测试      index_for_position(point, line_height) → byte
//! ```
//!
//! 画出来的和点出来的出自同一套度量，结构上不可能不一致。
//!
//! ## 坐标系：只有一套，而且只有一处产生
//!
//! 每帧开头调一次 `antheia_doc::row_boxes()`，它把「哪些行可见」与
//! 「每行在窗口里的位置」**一次算完**，之后绘制、光标、选区、命中测试、
//! IME 候选框定位全部读同一份 [`RowBox`]。
//!
//! 之前这几件事各算各的，导致三个必现 bug：
//!
//! - 文字画在 `origin.x + left + indent_px`，光标却画在 `origin.x + left`
//!   → **列表/引用行的光标横向差一整个缩进**
//! - 「哪些行可见」用一套 y 累加、「行画在哪」用另一套（间距常量都不同）
//!   → **纵向漂移，滚得越多偏得越多**
//! - IME 候选框返回元素原点 + 零尺寸（占位没实现）
//!   → **候选窗飞到别处**

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use antheia_doc::{RowBox, row_boxes};
use antheia_layout::{Decoration, IndentMark, Layout, LinePlan, SpanKind};
use antheia_markdown::InlineStyle;
use antheia_theme::Theme;
use gpui::prelude::*;
use gpui::{
    App, Bounds, Corners, Element, ElementId, Entity, GlobalElementId, Hsla, InspectorElementId,
    LayoutId, Pixels, Point, SharedString, StrikethroughStyle, Style, TextAlign, TextRun,
    UnderlineStyle, Window, WrappedLine, point, px, size,
};

use crate::editor::{Editor, PaintedCell, PaintedRow, ViewMode};
use crate::theme_bridge::{Fonts, hsla, theme_alpha, transparent as clear};

/// 视口内边距。
pub const PAD_X: f32 = 28.0;
pub const PAD_TOP: f32 = 44.0;
/// 底部留白：光标停在最后一行时不该贴着窗口下沿。
pub const PAD_BOTTOM: f32 = 220.0;
/// 光标宽度（px）。
pub const CARET_W: f32 = 2.0;
/// 代码块底色比文字左右各多出这么多，看起来有呼吸。
pub const CODE_BG_PAD: f32 = 12.0;

/// 标题栏高度（与 `Editor::render_titlebar` 里的 `.h(px(34.0))` 保持一致）。
pub const TITLEBAR_H: f32 = 34.0;

/// 视口上下各多算几行，避免快速滚动时露白。
pub const OVERSCAN_LINES: usize = 3;

/// shape 缓存上限。5000 行的文档，滚动时同时只需要百来个行。
const SHAPE_CACHE_MAX: usize = 4096;

// ═══════════════════════════════════════════════════════════════
//  shape 缓存
// ═══════════════════════════════════════════════════════════════

/// 缓存键。**少一个字段就会在对应变化后画出旧内容**，所以逐项列全。
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ShapeKey {
    line: u32,
    /// 行文本的哈希
    text_hash: u64,
    /// 文本相同但粗体、代码、链接等样式改变时也必须重新 shaping。
    style_hash: u64,
    /// 折行宽度（按位比较）
    width: u32,
    /// 字号
    font_size: u32,
    /// 主题代号：换主题后颜色要重画
    theme_epoch: u32,
    /// 字体代号：换字体后度量要重算
    font_epoch: u32,
    /// 视图模式（源码模式不隐藏 marker）
    view_mode: u32,
    /// 子槽位：0 = 整行排版，`col + 1` = 表格第 `col` 个单元格。
    ///
    /// 必须单列一个字段。曾经用 `line + col * 0x4000_0000` 硬凑出一个
    /// 区分用的数字，那是颗雷：靠 `wrapping_add` 拼出来的值可能和别的行撞上，
    /// 一旦撞上就会拿 A 行的字形去画 B 行。
    sub: u32,
}

/// FNV-1a。够快、够散，且不引依赖。
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x1000_0000_01b3);
    }
    h
}

fn run_hash(runs: &[antheia_layout::RunSpec]) -> u64 {
    runs.iter().fold(0xcbf2_9ce4_8422_2325, |h, run| {
        let kind = match run.kind {
            SpanKind::Plain => 0,
            SpanKind::Heading(level) => 8 + level as u64,
            SpanKind::Marker => 1,
            SpanKind::Quote => 2,
            SpanKind::InlineCode => 3,
            SpanKind::Literal => 4,
            SpanKind::Html => 5,
        };
        (h ^ run.len as u64 ^ (kind << 32) ^ ((run.style.key() as u64) << 40))
            .wrapping_mul(0x1000_0000_01b3)
    })
}

#[derive(Default)]
struct ShapeCache {
    map: HashMap<ShapeKey, Rc<Vec<WrappedLine>>>,
    order: Vec<ShapeKey>,
    hits: u32,
    misses: u32,
}

impl ShapeCache {
    fn get(&mut self, key: ShapeKey) -> Option<Rc<Vec<WrappedLine>>> {
        if let Some(v) = self.map.get(&key) {
            self.hits += 1;
            return Some(v.clone());
        }
        self.misses += 1;
        None
    }

    fn put(&mut self, key: ShapeKey, value: Rc<Vec<WrappedLine>>) {
        if self.map.len() >= SHAPE_CACHE_MAX
            && !self.map.contains_key(&key)
            && !self.order.is_empty()
        {
            let old = self.order.remove(0);
            self.map.remove(&old);
        }
        self.order.push(key);
        self.map.insert(key, value);
    }

    fn hit_rate(&self) -> f32 {
        let total = self.hits + self.misses;
        if total == 0 {
            0.0
        } else {
            self.hits as f32 / total as f32
        }
    }
}

/// 一帧绘制需要的全部参数。
pub struct PaintCtx {
    pub syntax: crate::syntax::Highlights,
    pub theme: Theme,
    pub theme_epoch: u32,
    pub fonts: Fonts,
    pub view_mode: ViewMode,
}

// ═══════════════════════════════════════════════════════════════
//  Element
// ═══════════════════════════════════════════════════════════════

pub struct DocView {
    pub editor: Entity<Editor>,
}

impl DocView {
    pub fn new(editor: Entity<Editor>) -> Self {
        Self { editor }
    }
}

impl IntoElement for DocView {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for DocView {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name("antheia-doc".into()))
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        _cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let editor = self.editor.clone();
        // **不能用 `window.viewport_size().width`**：侧栏展开时内容区窄了
        // SIDEBAR_W。照窗口宽度报，折行宽度会大于实际可用宽度 ——
        // 表现是长段落右侧被截断，表格还会压到段落上面。
        let width = editor.read(_cx).content_area_width;
        let layout_id = window.request_measured_layout(
            Style::default(),
            move |_known, _available, _window, cx| {
                let e = editor.read(cx);
                let total = e.doc.total_height();
                // 文档再短也要能点到最后一行的下方
                let h = (total + PAD_TOP + PAD_BOTTOM).max(360.0);
                size(px(width), px(h))
            },
        );
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(id) = id else { return };
        let t0 = std::time::Instant::now();

        let (ctx, focus) = {
            let e = self.editor.read(cx);
            (
                PaintCtx {
                    syntax: e.syntax.lines.clone(),
                    theme: e.theme.clone(),
                    theme_epoch: e.theme_epoch,
                    fonts: e.fonts.clone(),
                    view_mode: e.view_mode,
                },
                e.focus.clone(),
            )
        };

        // IME / 系统输入通道。必须在 paint 里挂上，且要求有焦点。
        // **Windows 上没有这一步，键盘输入与中文输入法全都收不到**
        // （WM_CHAR 会被 `with_input_handler` 直接丢掉）。
        window.handle_input(
            &focus,
            crate::ime::element_input_handler(bounds, self.editor.clone()),
            cx,
        );

        let viewport_w = f32::from(bounds.size.width);
        // 注意：不能用 bounds.size.height —— 滚动容器里它是**内容**高度。
        // Editor::render 每帧把真实视口高度写进 editor.viewport_height。
        let viewport_h = self.editor.read(cx).viewport_height.max(1.0);
        let content_w = usable_width(px(viewport_w), &ctx.theme);
        let left = content_left(px(viewport_w), &ctx.theme);

        // ── 几何一次算全 ──────────────────────────────
        let boxes = {
            let e = self.editor.read(cx);
            // **符号**：gpui 的 offset 是内容盒的平移量，范围 `[-max, 0]`
            // （见 div.rs 的 `scroll_offset.y.clamp(-scroll_max, 0)`），
            // 也就是 offset 越负 = 滚得越下。而 `row_boxes` 要的是
            // 「从文首往下滚了多少」这个**正数距离**，所以要取负。
            //
            // 这个符号搞反过一次：`visible_range` 收到负的 top，
            // 会从第 0 行开始算，而行又被画在屏幕外 —— 整屏空白。
            let scroll_y = scroll_distance(f32::from(e.scroll.offset().y));
            row_boxes(
                &e.doc,
                (f32::from(bounds.origin.x), f32::from(bounds.origin.y)),
                left,
                scroll_y,
                viewport_h,
                PAD_TOP,
                OVERSCAN_LINES,
            )
        };

        let cache = window.with_element_state(id, |state: Option<Rc<RefCell<ShapeCache>>>, _| {
            let s = state.unwrap_or_default();
            (s.clone(), s)
        });
        let mut cache = cache.borrow_mut();

        let mut rows: Vec<PaintedRow> = Vec::new();

        // ── 阶段 1：排版 → 装饰 → 选区 ──────────────────
        // 持有 `read` 借用，但这一阶段只需要 `&mut Window`（不需要
        // `&mut App`），所以不会和阶段 2 抢 `cx`。
        //
        // 顺序是硬要求：**块底色在选区之下，光标在一切之上。**
        let mut col_cache = self
            .editor
            .update(cx, |e, _| std::mem::take(&mut e.table_cols));
        // 每行折成了几个视觉行（阶段 1 收集，阶段 2 之后写回文档）
        let mut wrap_report: Vec<(usize, usize)> = Vec::new();
        // 光标所在的单元格：(行号, 列号)，用来高亮
        let mut active_cell: Option<(usize, usize)> = None;
        {
            let e = self.editor.read(cx);
            let layout = e.doc.layout();
            for b in &boxes {
                if b.height == 0.0 {
                    continue;
                }
                let Some(plan) = layout.lines.get(b.line) else {
                    continue;
                };
                let lines = shape_line(&mut cache, plan, b.line, &ctx, content_w, window);
                rows.push(PaintedRow::new(*b, plan, lines));
                if let Some(Decoration::CodeLanguage(lang)) = plan
                    .decorations
                    .iter()
                    .find(|d| matches!(d, Decoration::CodeLanguage(_)))
                {
                    rows.last_mut().unwrap().language = Some(shape_language(
                        &mut cache,
                        lang,
                        &ctx,
                        b.content_width,
                        window,
                    ));
                }
            }
            let generation = e.doc.generation();
            // 折行数只有 app 层用 gpui 排完字才知道，这里收集起来
            wrap_report.clear();
            for row in &rows {
                wrap_report.push((row.line, row.visual_lines()));
            }
            layout_table_cells(
                &mut cache,
                layout,
                &mut rows,
                &ctx,
                window,
                &mut col_cache,
                generation,
            );
            active_cell = e.active_cell();
            for row in &rows {
                if e.media
                    .is_displayed(row.plan.block_index, e.doc.active_block(), e.view_mode)
                {
                    continue;
                }
                paint_row_decorations(row, &ctx, window);
            }
            if e.search.open && e.search.revision == e.doc.revision() {
                if let (Some(first), Some(last)) = (rows.first(), rows.last()) {
                    let hits = &e.search.matches;
                    let lo = hits.partition_point(|r| r.end < first.box_.src_start);
                    let hi = hits.partition_point(|r| r.start <= last.box_.src_end);
                    let mut color = crate::theme_bridge::hsla(ctx.theme.accent);
                    color.a = 0.20;
                    for hit in &hits[lo..hi] {
                        paint_range(hit.clone(), layout, &rows, color, window);
                    }
                }
            }
            paint_selection(&e.doc, layout, &rows, &ctx, window);
        }

        // ── 阶段 2：文字 → 光标 ──────────────────────────
        // 字形需要 `&mut App`（gpui 的 paint 签名如此），必须在借用之外。
        // **光标放在最后**：早先它和选区一起在阶段 1 画，
        // 于是代码块那种不透明的底色把它整个盖掉了 ——
        // 症状就是「代码块内部没有光标」。
        for row in &rows {
            let e = self.editor.read(cx);
            if e.media
                .is_displayed(row.plan.block_index, e.doc.active_block(), e.view_mode)
            {
                if let Some(bitmap) = e.media.bitmap(row.plan.block_index) {
                    let scale = (row.box_.content_width / bitmap.width).min(1.0);
                    let width = bitmap.width * scale;
                    let bounds = Bounds::new(
                        point(
                            px(row.box_.text_left + (row.box_.content_width - width) * 0.5),
                            px(row.box_.y_top + 8.0),
                        ),
                        size(px(width), px(bitmap.height * scale)),
                    );
                    window
                        .paint_image(
                            bounds,
                            Corners::all(px(0.0)),
                            bitmap.image.clone(),
                            0,
                            false,
                        )
                        .ok();
                }
                continue;
            }
            let origin = point(px(row.box_.text_left), px(row.box_.y_top));
            if row.is_table() {
                paint_table_row(row, &ctx, active_cell, window, cx);
            } else {
                paint_row_text(row, &ctx, origin, window, cx);
            }
        }
        // 阅读模式不画光标
        if self.editor.read(cx).is_editable() {
            let e = self.editor.read(cx);
            paint_caret(&e.doc, &rows, &e.caret_anim, &ctx, window);
        }

        // `ANTHEIA_DUMP_GEOM=1`：把本帧的滚动位置与实际算出来的行区间写进 stderr。
        // 用来核对「应该看见的行」和「真的画了的行」是否一致。
        {
            let e = self.editor.read(cx);
            if std::env::var_os("ANTHEIA_DUMP_GEOM").is_some() && e.perf.frames % 30 == 0 {
                let first = rows.first();
                let last = rows.last();
                eprintln!(
                    "[geom] offset={:.1} dist={:.1} vh={:.1} rows={} span={}..={}",
                    f32::from(e.scroll.offset().y),
                    (-f32::from(e.scroll.offset().y)).max(0.0),
                    e.viewport_height,
                    rows.len(),
                    first.map(|r| r.box_.line).unwrap_or(0),
                    last.map(|r| r.box_.line).unwrap_or(0),
                );
            }
        }

        let hit_rate = cache.hit_rate();
        let total_lines = { self.editor.read(cx).doc.layout().lines.len() };
        let visible = rows.len();
        let paint_us = t0.elapsed().as_micros();
        let origin_pt = point(bounds.origin.x, bounds.origin.y);
        let viewport = bounds.size;

        self.editor.update(cx, |e, cx| {
            // 光标动画的目标位置：每次重绘都按**当前**几何重算。
            // 真正的滑动由定时器插值完成，这里只给目标。
            {
                let caret = e.doc.selection().head;
                if let Some(row) = caret_row(&rows, caret)
                    && let Some(p) = row.caret_pos(caret, px(row.box_.line_height))
                {
                    // 目标按**最新几何**重算，由 `CaretAnim` 的插值去追 ——
                    // 打字也不例外（见 docs/CONVENTIONS.md §2「改目标而不是改插值」）。
                    let changed = (e.caret_anim.tx - f32::from(p.x)).abs() > 0.25
                        || (e.caret_anim.ty - f32::from(p.y)).abs() > 0.25;
                    e.caret_anim
                        .set_target(f32::from(p.x), f32::from(p.y), row.box_.line_height);
                    if changed {
                        e.wake_caret_animation(cx);
                    }
                    if e.caret_snap_pending {
                        // 换文档（打开文件）才直接落位：旧坐标在新文档里没有意义。
                        e.caret_anim.snap();
                        e.caret_snap_pending = false;
                    } else if e.caret_anim.distance_to_target() > 220.0 {
                        // 跳得太远就别滑了 —— 滑过半屏既难看又慢
                        e.caret_anim.snap();
                    }
                }
            }
            e.table_cols = col_cache;
            // ── 大纲高亮：当前是哪一节 ────────────────────────
            //
            // 判据是**视口最上面那条行**落在哪一节，而不是光标在哪一节。
            // 光标判据看起来更自然，但「滚到别处看」时光标常常在屏幕外，
            // 高亮就会停在一个看不见的地方 —— 那比不高亮还费解。
            // 而打字时 `scroll_caret_into_view` 已经让视口跟着光标走，
            // 于是这一条判据自然就把光标所在的那一节选出来了。
            //
            // 只在侧栏开着且正看大纲时算：其余时候没人看得到。
            if e.sidebar
                && e.sidebar_tab == crate::editor::SidebarTab::Outline
                && !e.outline.is_empty()
            {
                let top = scroll_distance(f32::from(e.scroll.offset().y)) - PAD_TOP;
                // 视口顶部所在的逻辑行（`visible_range` 是二分的）
                let first = e
                    .doc
                    .visible_range(top.max(0.0), e.viewport_height, 0)
                    .start;
                let top_off = e
                    .doc
                    .layout()
                    .lines
                    .get(first)
                    .map(|l| l.src.start)
                    .unwrap_or(0);
                // 大纲按 offset 升序，所以「最后一个 offset <= top_off 的标题」
                // 就是当前这一节的标题。二分，不是线性扫描。
                let k = e.outline.partition_point(|it| it.offset <= top_off);
                e.active_outline = if k == 0 { None } else { Some(k - 1) };
            }
            e.content_origin = origin_pt;
            e.viewport = viewport;
            e.content_left = left;
            e.content_width = content_w;
            e.rows = rows;
            e.perf.frame_us = paint_us;
            e.perf.shape_cache_hit_rate = hit_rate;
            e.perf.visible_lines = visible;
            e.perf.total_lines = total_lines;
            e.perf.frames += 1;
        });
        // **回报每行折成了几个视觉行**。
        //
        // 排版层只排版、不测量宽度，算不出折行数；这个信息只有 app 层
        // 用 gpui 排完字才知道。不回报的话几何层按 1 行算高度，
        // **折行的段落会盖住它后面的行** —— 用户看到的是「文字被吞」。
        //
        // 写回会改行高、进而改可见区间，所以变了要重画一帧；
        // 没变则不 notify，否则每帧自我触发、永远停不下来。
        // 批量回报：逐行调会把「从这一行到文末」的前缀和重算几十遍
        let wrap_changed = self
            .editor
            .update(cx, |e, _| e.doc.set_visual_lines_batch(&wrap_report));
        if wrap_changed {
            self.editor.update(cx, |_, cx| cx.notify());
        }

        // 性能探针。`ANTHEIA_PERF=1` 输出机器可读的一行一帧，
        // 交给 `scripts/bench.sh` 统计分位数 —— 界面上那个角标读不出数字。
        //
        // 输出必须**逐帧**且**格式固定**，否则统计脚本没法用。
        {
            let e = self.editor.read(cx);
            if e.show_perf {
                eprintln!(
                    "PERF frame={} paint_us={} layout_us={} parse_us={} plan_us={} reindex_us={} visible={} total={} shaped={} cache_pct={:.1} offset={:.1}",
                    e.perf.frames,
                    e.perf.frame_us,
                    e.perf.layout_us,
                    e.perf.parse_us,
                    e.perf.plan_us,
                    e.perf.reindex_us,
                    e.perf.visible_lines,
                    e.perf.total_lines,
                    e.perf.shaped_lines,
                    e.perf.shape_cache_hit_rate * 100.0,
                    -f32::from(e.scroll.offset().y),
                );
            }
        }
    }
}

// ─────────────────────────────────────────────────────────────
//  折行宽度
// ─────────────────────────────────────────────────────────────

/// 视口宽度减去左右留白，并按主题行宽（46em）封顶。
pub fn usable_width(viewport_w: Pixels, theme: &Theme) -> f32 {
    let measure = theme.typography.measure_em * theme.typography.body_size;
    let avail = f32::from(viewport_w) - PAD_X * 2.0;
    let w = avail.min(measure.max(280.0));
    w.max(200.0)
}

/// 内容区左边距（居中后）。
pub fn content_left(viewport_w: Pixels, theme: &Theme) -> f32 {
    let avail = f32::from(viewport_w) - PAD_X * 2.0;
    let w = usable_width(viewport_w, theme);
    PAD_X + (avail - w).max(0.0) / 2.0
}

// ─────────────────────────────────────────────────────────────
//  shaping
// ─────────────────────────────────────────────────────────────

/// 排一行。**只需要 `&Window`** —— `TextSystem::shape_text` 是 `&self`，
/// 所以它能在持有 `Entity::read` 借用的情况下跑。
fn shape_line(
    cache: &mut ShapeCache,
    plan: &LinePlan,
    _line_index: usize,
    ctx: &PaintCtx,
    content_w: f32,
    window: &Window,
) -> Rc<Vec<WrappedLine>> {
    let content_w = content_w.min(plan.content_width);
    let key = ShapeKey {
        // 字形只依赖文字、样式和宽度；前面的文字增删不能令代码行失效。
        line: 0,
        text_hash: fnv1a(plan.text.as_bytes()),
        style_hash: run_hash(&plan.runs) ^ highlight_hash(plan, ctx),
        width: content_w.to_bits(),
        font_size: plan.metrics.font_size.to_bits(),
        theme_epoch: ctx.theme_epoch,
        font_epoch: ctx.fonts.epoch,
        view_mode: ctx.view_mode as u32,
        sub: 0,
    };
    if let Some(v) = cache.get(key) {
        return v;
    }
    let runs = build_runs(plan, ctx);
    let shaped = window
        .text_system()
        .shape_text(
            SharedString::from(plan.text.clone()),
            px(plan.metrics.font_size),
            &runs,
            Some(px(content_w)),
            None,
        )
        .unwrap_or_default();
    let rc = Rc::new(shaped.into_vec());
    cache.put(key, rc.clone());
    rc
}

fn highlight_hash(plan: &LinePlan, ctx: &PaintCtx) -> u64 {
    let Some(highlights) = ctx.syntax.get(&plan.src.start) else {
        return 0;
    };
    if highlights.iter().map(|h| h.len).sum::<usize>() != plan.text.len() {
        return 0;
    }
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    highlights.hash(&mut hash);
    hash.finish()
}

fn shape_language(
    cache: &mut ShapeCache,
    lang: &str,
    ctx: &PaintCtx,
    width: f32,
    window: &Window,
) -> Rc<Vec<WrappedLine>> {
    let key = ShapeKey {
        line: 0,
        text_hash: fnv1a(lang.as_bytes()),
        style_hash: 0,
        width: width.to_bits(),
        font_size: 12.0f32.to_bits(),
        theme_epoch: ctx.theme_epoch,
        font_epoch: ctx.fonts.epoch,
        view_mode: ctx.view_mode as u32,
        sub: u32::MAX,
    };
    if let Some(lines) = cache.get(key) {
        return lines;
    }
    let run = TextRun {
        len: lang.len(),
        font: ctx.fonts.mono.clone(),
        color: hsla(ctx.theme.text_faint),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window
        .text_system()
        .shape_text(
            SharedString::from(lang.to_string()),
            px(12.0),
            &[run],
            Some(px(width.max(1.0))),
            Some(1),
        )
        .unwrap_or_default();
    let lines = Rc::new(shaped.into_vec());
    cache.put(key, lines.clone());
    lines
}

/// 把排版计划翻成 gpui 的 `TextRun`。
fn build_runs(plan: &LinePlan, ctx: &PaintCtx) -> Vec<TextRun> {
    if let Some(highlights) = ctx.syntax.get(&plan.src.start)
        && highlights.iter().map(|h| h.len).sum::<usize>() == plan.text.len()
    {
        return highlights
            .iter()
            .map(|h| {
                let style = InlineStyle {
                    code: true,
                    bold: h.bold,
                    italic: h.italic,
                    ..InlineStyle::NONE
                };
                TextRun {
                    len: h.len,
                    font: font_for(SpanKind::Literal, style, &ctx.fonts),
                    color: gpui::rgb(
                        ((h.color[0] as u32) << 16)
                            | ((h.color[1] as u32) << 8)
                            | h.color[2] as u32,
                    )
                    .into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }
            })
            .collect();
    }
    let mut runs = Vec::with_capacity(plan.runs.len());
    for spec in &plan.runs {
        if spec.len == 0 {
            continue;
        }
        let font = font_for(spec.kind, spec.style, &ctx.fonts);
        let color = color_for(spec.kind, &ctx.theme);
        let (bg, underline, strike) = decorations_for(spec, &ctx.theme);
        runs.push(TextRun {
            len: spec.len,
            font,
            color,
            background_color: bg,
            underline,
            strikethrough: strike,
        });
    }
    runs
}

fn font_for(kind: SpanKind, style: InlineStyle, fonts: &Fonts) -> gpui::Font {
    // 行内代码与 marker 永远等宽
    let base = match kind {
        SpanKind::InlineCode | SpanKind::Marker | SpanKind::Literal => &fonts.mono,
        _ if style.code => &fonts.mono,
        _ => &fonts.body,
    };
    if base.family == fonts.mono.family {
        return if style.bold {
            fonts.mono_bold.clone()
        } else {
            base.clone()
        };
    }
    match (style.bold, style.italic) {
        (true, true) => fonts.body_bold_italic.clone(),
        (true, false) => fonts.body_bold.clone(),
        (false, true) => fonts.body_italic.clone(),
        (false, false) => base.clone(),
    }
}

fn color_for(kind: SpanKind, theme: &Theme) -> Hsla {
    match kind {
        SpanKind::Plain => hsla(theme.text),
        SpanKind::Heading(_) => hsla(theme.heading),
        // marker 用等宽的灰色：一眼能看出「这是标记」
        SpanKind::Marker => hsla(theme.marker),
        SpanKind::Quote => hsla(theme.quote_text),
        SpanKind::InlineCode => hsla(theme.inline_code_fg),
        SpanKind::Literal => hsla(theme.code_fg),
        SpanKind::Html => hsla(theme.text_faint),
    }
}

type RunDecorations = (
    Option<Hsla>,
    Option<UnderlineStyle>,
    Option<StrikethroughStyle>,
);

fn decorations_for(spec: &antheia_layout::RunSpec, theme: &Theme) -> RunDecorations {
    let bg = match spec.kind {
        SpanKind::InlineCode => Some(hsla(theme.inline_code_bg)),
        _ => None,
    };
    let strike = spec.style.strike.then(|| StrikethroughStyle {
        color: Some(hsla(theme.text_faint)),
        thickness: px(1.0),
    });
    let underline = spec.style.link.then(|| UnderlineStyle {
        color: Some(hsla(theme.link)),
        thickness: px(1.0),
        wavy: false,
    });
    (bg, underline, strike)
}

/// **gpui 的滚动偏移 → 距文首的距离。**
///
/// ## 这里踩过两次坑，务必看清
///
/// gpui 的 `ScrollHandle::offset()` 不是「往下滚了多少」，而是
/// **内容盒的 y 平移量**，取值范围 `[-max, 0]`（gpui 在 `prepaint`
/// 里自己夹：`scroll_offset.y.clamp(-scroll_max, px(0.))`）。
/// offset 越负 = 滚得越下。
///
/// 而 `row_boxes` / `visible_range` 要的是**正数距离**。两者差一个负号，
/// 搞反的后果不是「差几像素」，而是：
/// - 传负值 → `visible_range` 从第 0 行开始算，行又画在屏幕外 → **整屏空白**
/// - 用 `[0, max]` 去夹真实范围 `[-max, 0]` → **每个合法位置都被夹回 0，
///   完全不能滚动**
///
/// 括号也不能省：写成 `-x.max(0.0)` 会被解析成 `-(x.max(0.0))`，
/// 负偏移先取 max 变成 0，再取负还是 0 —— 等于什么都没做。
pub fn scroll_distance(offset_y: f32) -> f32 {
    (-offset_y).max(0.0)
}

/// 单元格左右各留的内边距。
///
/// `pub(crate)` 是给 `PaintedCell::text_x` 用的 —— 那里是「单元格文字
/// 左边界」的**唯一**来源，绘制与光标都必须读它。
pub(crate) const CELL_PAD_X: f32 = 10.0;
/// 一列最少有多宽。
const CELL_MIN_W: f32 = 56.0;
/// 量列宽时最多看多少行。
///
/// 列宽要跨整张表统一，所以理论上要量所有行；但一张两千行的表
/// 在首帧会把两千个单元格全部排版一遍，界面直接卡住。
/// 超过上限就只量前 `MAX` 行 —— 列宽略窄一点，但首屏立刻能出来。
const MAX_MEASURE_ROWS: usize = 300;

/// 给表格行算好每个单元格的横坐标与排版结果。
///
/// 列宽必须**整张表统一**：先把该块所有行的单元格都量一遍自然宽度，
/// 同一列取最宽的那格，再据此定列宽。只量当前可见行会让滚动时列宽跳动。
fn layout_table_cells(
    cache: &mut ShapeCache,
    layout: &Layout,
    rows: &mut [PaintedRow],
    ctx: &PaintCtx,
    window: &Window,
    col_cache: &mut HashMap<usize, (u64, Vec<f32>)>,
    generation: u64,
) {
    // 列宽按**排版代数**缓存：只有文档真的重排过才重量。
    // 不缓存的话每帧都要遍历整张表的所有行，长文档里很贵；
    // 而明灭光标本来就要每秒重绘十来次，这笔开销是白烧的。
    // 缓存只在块离开视口时才清理，避免无限增长。
    col_cache.retain(|_, (g, _)| *g == generation);
    for row in rows.iter_mut() {
        let Some(spec) = row.plan.table.clone() else {
            continue;
        };
        if spec.delimiter || row.plan.cells.is_empty() {
            continue;
        }
        let block = row.plan.block_index;
        if !matches!(col_cache.get(&block), Some((g, _)) if *g == generation) {
            let w = measure_columns(cache, layout, block, ctx, window);
            col_cache.insert(block, (generation, w));
        }
        let cols = &col_cache.get(&block).expect("刚插入过").1;
        let mut x = row.box_.text_left;
        let mut painted = Vec::with_capacity(row.plan.cells.len());
        for (i, cell) in row.plan.cells.iter().enumerate() {
            let w = cols.get(i).copied().unwrap_or(CELL_MIN_W);
            let align = spec
                .align
                .get(i)
                .copied()
                .unwrap_or(antheia_markdown::Align::None);
            let lines = shape_cell(cache, cell, row.line, i, ctx, window);
            painted.push(PaintedCell {
                col: i,
                src: cell.src.clone(),
                x,
                width: w,
                align,
                text_at: cell.text_at,
                lines,
            });
            x += w;
        }
        row.cells = painted;
    }
}

/// 量出某张表每一列的自然宽度。
///
/// 要把**不在视口内**的行也量进来：表格可能很长，只量可见行的话，
/// 滚到下面时列宽会突然变一次。
fn measure_columns(
    cache: &mut ShapeCache,
    layout: &Layout,
    block: usize,
    ctx: &PaintCtx,
    window: &Window,
) -> Vec<f32> {
    let mut out: Vec<f32> = Vec::new();
    let mut measured = 0usize;
    for (li, plan) in layout.lines.iter().enumerate() {
        if plan.block_index != block || plan.table.as_ref().is_some_and(|t| t.delimiter) {
            continue;
        }
        if measured >= MAX_MEASURE_ROWS {
            break;
        }
        measured += 1;
        for (i, cell) in plan.cells.iter().enumerate() {
            let lines = shape_cell(cache, cell, li, i, ctx, window);
            let natural = lines
                .iter()
                .map(|l| f32::from(l.width()))
                .fold(0.0f32, f32::max);
            let w = natural + CELL_PAD_X * 2.0;
            if out.len() <= i {
                out.resize(i + 1, 0.0);
            }
            out[i] = out[i].max(w);
        }
    }
    for w in out.iter_mut() {
        *w = w.max(CELL_MIN_W);
    }
    out
}

/// 单元格排版。单元格不折行，所以只按自然宽度排。
fn shape_cell(
    cache: &mut ShapeCache,
    cell: &antheia_layout::CellPlan,
    line: usize,
    col: usize,
    ctx: &PaintCtx,
    window: &Window,
) -> Rc<Vec<WrappedLine>> {
    let key = ShapeKey {
        line: line as u32,
        text_hash: fnv1a(cell.text.as_bytes()),
        style_hash: run_hash(&cell.runs),
        width: 0,
        font_size: 0,
        theme_epoch: ctx.theme_epoch,
        font_epoch: ctx.fonts.epoch,
        view_mode: ctx.view_mode as u32,
        sub: col as u32 + 1,
    };
    if let Some(v) = cache.get(key) {
        return v;
    }
    let runs = build_cell_runs(cell, ctx);
    let font_size = ctx.theme.typography.body_size * 0.94;
    let shaped = window
        .text_system()
        .shape_text(
            SharedString::from(cell.text.clone()),
            px(font_size),
            &runs,
            None,
            None,
        )
        .unwrap_or_default();
    let rc = Rc::new(shaped.into_vec());
    cache.put(key, rc.clone());
    rc
}

fn build_cell_runs(cell: &antheia_layout::CellPlan, ctx: &PaintCtx) -> Vec<TextRun> {
    let mut runs = Vec::with_capacity(cell.runs.len());
    for spec in &cell.runs {
        if spec.len == 0 {
            continue;
        }
        let font = font_for(spec.kind, spec.style, &ctx.fonts);
        let color = color_for(spec.kind, &ctx.theme);
        let (bg, underline, strike) = decorations_for(spec, &ctx.theme);
        runs.push(TextRun {
            len: spec.len,
            font,
            color,
            background_color: bg,
            underline,
            strikethrough: strike,
        });
    }
    runs
}

/// 行装饰（块底色、表格边框）。**只需要 `&mut Window`。**
///
/// 要与文字分开画，因为绘制顺序必须是
/// ```text
/// 块底色 → 选区 → 文字 → 光标
/// ```
/// 早先光标是和选区一起在第一阶段画的，块底色在第二阶段画 ——
/// 于是**代码块会把光标整个盖掉**（底色不透明，颜色还比正文浅，
/// 光标在那儿根本看不出来）。这正是「代码块内部没有光标」的原因。
fn paint_row_decorations(row: &PaintedRow, ctx: &PaintCtx, window: &mut Window) {
    let plan = &row.plan;
    let lh = px(row.box_.line_height);
    // 表格的边框/表头底色与单元格文字要按行交替画，
    // 所以留给 `paint_table_row` 一次性处理。
    if row.is_table() {
        return;
    }
    let origin = point(px(row.box_.text_left), px(row.box_.y_top));

    // 被隐藏的行（代码围栏、分隔线……）不画块底色，
    // 否则代码块顶部会多出一条空白的色带。
    // 「隐藏」= 文字为空**且**整行都被 gap 掉了；
    // 代码块里真正的空行没有 gap，仍要保留底色。
    // 「隐藏行」= 整行都被 gap 掉了（代码围栏、`---` 在非激活块里…）。
    // 这类行**只跳过底色**，不能跳过横线 ——
    // `---` 的 `text` 本来就是空的，早先连横线一起跳掉，
    // 于是分隔线在文档里根本不显示。
    let line_is_hidden = plan.text.is_empty() && !plan.gaps.is_empty();

    for deco in &plan.decorations {
        match deco {
            Decoration::CodeLanguage(_) => {}
            Decoration::HorizontalRule => {
                let y = origin.y + lh / 2.0;
                window.paint_quad(gpui::PaintQuad {
                    bounds: Bounds::new(
                        point(origin.x, y),
                        size(px(row.box_.content_width), px(1.0)),
                    ),
                    corner_radii: Corners::all(px(0.0)),
                    background: hsla(ctx.theme.hr).into(),
                    border_widths: gpui::Edges::all(px(0.0)),
                    border_color: clear(),
                    border_style: gpui::BorderStyle::Solid,
                });
            }
            Decoration::BlockBackground { radius } => {
                if line_is_hidden {
                    continue;
                }
                let total_h = row.box_.height;
                // 底色要盖住左侧缩进与留白
                let left = origin.x - px(row.box_.indent_px + CODE_BG_PAD);
                window.paint_quad(gpui::PaintQuad {
                    bounds: Bounds::new(
                        point(left, origin.y),
                        size(
                            px(row.box_.indent_px + row.box_.content_width + CODE_BG_PAD * 2.0),
                            px(total_h),
                        ),
                    ),
                    corner_radii: Corners::all(px(*radius)),
                    background: hsla(ctx.theme.code_bg).into(),
                    border_widths: gpui::Edges::all(px(0.0)),
                    border_color: clear(),
                    border_style: gpui::BorderStyle::Solid,
                });
            }
            Decoration::MathBackground => {
                if line_is_hidden {
                    continue;
                }
                // 数学块：**居中** + 一层很淡的底，和代码块区分开。
                //
                // 说清楚：这里**没有真的排版公式**，只是把 LaTeX 源码
                // 居中显示出来而已。真正的公式排版需要接一个
                // LaTeX 排版库（见 README 的已知限制）。
                let total_h = row.box_.height;
                window.paint_quad(gpui::PaintQuad {
                    bounds: Bounds::new(
                        point(px(row.box_.text_left), px(row.box_.y_top)),
                        size(px(row.box_.content_width), px(total_h)),
                    ),
                    corner_radii: Corners::all(px(ctx.theme.radius_md)),
                    background: gpui::Hsla {
                        h: 0.0,
                        s: 0.0,
                        l: 0.5,
                        a: 0.10,
                    }
                    .into(),
                    border_widths: gpui::Edges::all(px(0.0)),
                    border_color: clear(),
                    border_style: gpui::BorderStyle::Solid,
                });
            }
        }
    }
}

/// 行文字：标记 + 字形。需要 `&mut App`（gpui 的 paint 签名如此）。
fn paint_row_text(
    row: &PaintedRow,
    ctx: &PaintCtx,
    origin: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    // **单行**高度，不是 `box_.height`（那是折行后的总高）。
    // 传给 gpui 的 `line_height` 是「一个视觉行有多高」，
    // 传总高的话折行的几行会按总高拉开，直接跑到别的行的位置上。
    let lh = px(row.box_.line_height);
    if let Some(language) = &row.language
        && let Some(line) = language.first()
    {
        let x = row.box_.text_left + (row.box_.content_width - f32::from(line.width())).max(0.0);
        let _ = line.paint(
            point(px(x), origin.y),
            lh,
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }
    paint_indents(&row.plan, row.box_, ctx, origin, window, cx);
    let mut x = origin.x;
    // 数学块居中
    if matches!(
        row.plan.decorations.first(),
        Some(Decoration::MathBackground)
    ) && let Some(line) = row.lines.first()
    {
        let slack = (row.box_.content_width - f32::from(line.width())).max(0.0);
        x = px(row.box_.text_left + slack / 2.0);
    }
    // 一个 WrappedLine 里装着所有折行的视觉行，paint 一次画完
    if let Some(line) = row.lines.first() {
        let _ = line.paint(point(x, origin.y), lh, TextAlign::Left, None, window, cx);
    }
}

/// 表格行：装饰与文字一起画（表格的边框/表头底色与单元格文字
/// 必须按行交替，否则相邻两行的边框会盖住上一行的文字）。
fn paint_table_row(
    row: &PaintedRow,
    ctx: &PaintCtx,
    active_cell: Option<(usize, usize)>,
    window: &mut Window,
    cx: &mut App,
) {
    let lh = px(row.box_.line_height);
    let spec = row.plan.table.as_ref().expect("由调用方保证");
    let total_w: f32 = row.cells.iter().map(|c| c.width).sum();
    let left = row.box_.text_left;
    let total_h = row.box_.height;
    if spec.header {
        window.paint_quad(gpui::PaintQuad {
            bounds: Bounds::new(
                point(px(left), px(row.box_.y_top)),
                size(px(total_w), px(total_h)),
            ),
            corner_radii: Corners::all(px(ctx.theme.radius_sm)),
            background: hsla(ctx.theme.table_header_bg).into(),
            border_widths: gpui::Edges::all(px(0.0)),
            border_color: clear(),
            border_style: gpui::BorderStyle::Solid,
        });
    }
    for cell in &row.cells {
        // 当前正在编辑的格子：淡强调底色，让用户知道光标在哪一格
        if active_cell == Some((row.line, cell.col)) {
            window.paint_quad(gpui::PaintQuad {
                bounds: Bounds::new(
                    point(px(cell.x), px(row.box_.y_top)),
                    size(px(cell.width), px(row.box_.height)),
                ),
                corner_radii: Corners::all(px(2.0)),
                background: gpui::Hsla {
                    h: 0.0,
                    s: 0.0,
                    l: 0.5,
                    a: 0.18,
                }
                .into(),
                border_widths: gpui::Edges::all(px(0.0)),
                border_color: clear(),
                border_style: gpui::BorderStyle::Solid,
            });
        }
        let Some(line) = cell.lines.first() else {
            continue;
        };
        // 文字左边界只有 `text_x` 一个来源 —— 光标与命中测试读的是同一个值。
        let x = cell.text_x();
        let _ = line.paint(
            point(px(x), px(row.box_.y_top)),
            lh,
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }
    let draw_rule = |window: &mut Window, y: f32, color: Hsla, thickness: f32| {
        window.paint_quad(gpui::PaintQuad {
            bounds: Bounds::new(point(px(left), px(y)), size(px(total_w), px(thickness))),
            corner_radii: Corners::all(px(0.0)),
            background: color.into(),
            border_widths: gpui::Edges::all(px(0.0)),
            border_color: clear(),
            border_style: gpui::BorderStyle::Solid,
        });
    };
    if spec.row_index == 0 {
        draw_rule(
            window,
            row.box_.y_top - 1.0,
            hsla(ctx.theme.table_border),
            1.5,
        );
    }
    if spec.header {
        draw_rule(
            window,
            row.box_.y_top + total_h,
            hsla(ctx.theme.table_border),
            1.0,
        );
    }
    if spec.row_index + 1 >= spec.total_rows {
        draw_rule(
            window,
            row.box_.y_top + total_h,
            hsla(ctx.theme.table_border),
            1.5,
        );
    }
}

fn paint_indents(
    plan: &LinePlan,
    box_: RowBox,
    ctx: &PaintCtx,
    origin: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    if plan.indents.is_empty() {
        return;
    }
    let lh = px(box_.height);
    let fs = plan.metrics.font_size;
    // 行首标记从**文字左边界**往左排开（文字已经在 box_.text_left，
    // 那里已经含了本行的缩进，所以每个标记再往左让出自身宽度）
    let mut x = f32::from(origin.x);
    let mid_y = origin.y + lh / 2.0;

    for mark in &plan.indents {
        match mark {
            IndentMark::QuoteBar => {
                let bar_x = x - 12.0;
                window.paint_quad(gpui::PaintQuad {
                    bounds: Bounds::new(
                        point(px(bar_x), origin.y + lh * 0.18),
                        size(px(3.0), lh * 0.64),
                    ),
                    corner_radii: Corners::all(px(1.5)),
                    background: hsla(ctx.theme.quote_bar).into(),
                    border_widths: gpui::Edges::all(px(0.0)),
                    border_color: clear(),
                    border_style: gpui::BorderStyle::Solid,
                });
            }
            IndentMark::Bullet => {
                let d = (fs * 0.30).max(3.0);
                let cx0 = x - 11.0 - d / 2.0;
                let cy0 = f32::from(mid_y) - d / 2.0 - fs * 0.08;
                window.paint_quad(gpui::PaintQuad {
                    bounds: Bounds::new(point(px(cx0), px(cy0)), size(px(d), px(d))),
                    corner_radii: Corners::all(px(d / 2.0)),
                    background: hsla(ctx.theme.accent_muted).into(),
                    border_widths: gpui::Edges::all(px(0.0)),
                    border_color: clear(),
                    border_style: gpui::BorderStyle::Solid,
                });
            }
            IndentMark::Ordered { text } => {
                let w = fs * text.chars().count() as f32 * 0.60;
                paint_small_text(
                    text,
                    point(px(x - 6.0 - w), px(x - 6.0 - w)),
                    mid_y,
                    fs * 0.86,
                    hsla(ctx.theme.text_muted),
                    &ctx.fonts.mono,
                    window,
                    cx,
                );
            }
            IndentMark::Checkbox { checked } => {
                let d = (fs * 0.78).max(9.0);
                let bx = x - 6.0 - d;
                let by = f32::from(mid_y) - d * 0.62;
                let bounds = Bounds::new(point(px(bx), px(by)), size(px(d), px(d)));
                window.paint_quad(gpui::PaintQuad {
                    bounds,
                    corner_radii: Corners::all(px(3.0)),
                    background: if *checked {
                        hsla(ctx.theme.task_done).into()
                    } else {
                        clear().into()
                    },
                    border_widths: gpui::Edges::all(if *checked { px(0.0) } else { px(1.2) }),
                    border_color: if *checked {
                        clear()
                    } else {
                        hsla(ctx.theme.border_strong)
                    },
                    border_style: gpui::BorderStyle::Solid,
                });
                if *checked {
                    let c = hsla(ctx.theme.bg);
                    let t = px(1.6);
                    let bx0 = f32::from(bx);
                    let by0 = f32::from(by);
                    window.paint_quad(gpui::PaintQuad {
                        bounds: Bounds::new(
                            point(px(bx0 + d * 0.24), px(by0 + d * 0.52)),
                            size(px(d * 0.26), t),
                        ),
                        corner_radii: Corners::all(t / 2.0),
                        background: c.into(),
                        border_widths: gpui::Edges::all(px(0.0)),
                        border_color: clear(),
                        border_style: gpui::BorderStyle::Solid,
                    });
                    window.paint_quad(gpui::PaintQuad {
                        bounds: Bounds::new(
                            point(px(bx0 + d * 0.42), px(by0 + d * 0.68)),
                            size(px(d * 0.42), t),
                        ),
                        corner_radii: Corners::all(t / 2.0),
                        background: c.into(),
                        border_widths: gpui::Edges::all(px(0.0)),
                        border_color: clear(),
                        border_style: gpui::BorderStyle::Solid,
                    });
                }
            }
            IndentMark::HeadingMark(_) => {}
        }
    }
}

/// 画一小段短文本（列表编号）。走 gpui 自己的 shaping，字体度量与正文一致。
#[allow(clippy::too_many_arguments)]
fn paint_small_text(
    text: &str,
    origin: Point<Pixels>,
    center_y: Pixels,
    font_size: f32,
    color: Hsla,
    font: &gpui::Font,
    window: &mut Window,
    cx: &mut App,
) {
    let ts = window.text_system();
    let font_id = ts.resolve_font(font);
    let size_px = px(font_size);
    let line_height = size_px * 1.25;
    // 垂直居中：用真实 ascent/descent，而不是猜一个比例
    let ascent = ts.ascent(font_id, size_px);
    let descent = ts.descent(font_id, size_px);
    let top = center_y - (ascent + descent) / 2.0;

    let runs = vec![TextRun {
        len: text.len(),
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }];
    let Ok(lines) = ts.shape_text(
        SharedString::from(text.to_string()),
        size_px,
        &runs,
        None,
        None,
    ) else {
        return;
    };
    for line in lines.iter() {
        let _ = line.paint(
            point(origin.x, top),
            line_height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }
}

// ─────────────────────────────────────────────────────────────
//  选区与光标
// ─────────────────────────────────────────────────────────────

/// 选区。画在**块底色之上、文字之下**。
fn paint_selection(
    doc: &antheia_doc::Document,
    layout: &Layout,
    rows: &[PaintedRow],
    ctx: &PaintCtx,
    window: &mut Window,
) {
    if rows.is_empty() {
        return;
    }
    let color = theme_alpha(&ctx.theme, ctx.theme.selection);
    paint_range(doc.selection().range(), layout, rows, color, window);
}

fn paint_range(
    range: std::ops::Range<usize>,
    layout: &Layout,
    rows: &[PaintedRow],
    color: Hsla,
    window: &mut Window,
) {
    if range.is_empty() {
        return;
    }
    let s = range.start;
    let e = range.end;

    for row in rows {
        let Some(plan) = layout.lines.get(row.line) else {
            continue;
        };
        let row_start = row.box_.src_start;
        let row_end = row.box_.src_end;
        if e <= row_start || s > row_end {
            continue;
        }
        let from_t = plan.text_index(s.max(row_start));
        let to_t = plan.text_index(e.min(row_end));
        let lh = px(row.box_.line_height);

        // 表格行必须**按单元格**画选区。
        // 行 `text` 是各单元格文字的拼接，用它算出来的是一条
        // 从行首拉到行尾的长条 —— 视觉上完全不对，
        // 而且竖线两侧的空白也被算进选区里。
        if row.is_table() {
            for cell in &row.cells {
                if e <= cell.src.start || s >= cell.src.end {
                    continue;
                }
                let Some(line) = cell.lines.first() else {
                    continue;
                };
                // `plan.text_index` 给的是**整行 `text`**（各单元格文字拼接）
                // 里的下标，而 `cell.lines` 是按 `cell.text` 排的字 —— 所以
                // 要**减**掉本格的起点才是格内下标。写成加号就成了「多算一倍
                // 偏移」，选区会整段右移（和 `caret_x` 的写法正好相反）。
                let c_from = plan
                    .text_index(s.max(cell.src.start))
                    .saturating_sub(cell.text_at);
                let c_to = plan
                    .text_index(e.min(cell.src.end))
                    .saturating_sub(cell.text_at);
                let Some(x0) = line.position_for_index(c_from, lh) else {
                    continue;
                };
                let Some(x1) = line.position_for_index(c_to, lh) else {
                    continue;
                };
                let left = px(cell.text_x());
                window.paint_quad(gpui::PaintQuad {
                    bounds: Bounds::new(
                        point(left + x0.x, px(row.box_.y_top)),
                        size(x1.x - x0.x, lh),
                    ),
                    corner_radii: Corners::all(px(0.0)),
                    background: color.into(),
                    border_widths: gpui::Edges::all(px(0.0)),
                    border_color: clear(),
                    border_style: gpui::BorderStyle::Solid,
                });
            }
            continue;
        }

        // **逐个视觉行**画。一个逻辑行折成 N 行时，`row.lines` 仍然只有
        // 1 条（gpui 把折行藏在 `WrappedLine` 的 `wrap_boundaries` 里），
        // 按 `lines.len()` 循环只会画第一行 —— 折行后的选区整段缺失，
        // 看起来像「选了但没高亮」。
        let Some(line) = row.lines.first() else {
            continue;
        };
        for vi in 0..row.visual_lines() {
            let y = px(row.box_.y_top) + lh * vi as f32;
            let (x0, x1) = span_for_visual_line(
                line,
                from_t,
                to_t,
                lh,
                vi,
                row.box_.text_left,
                row.box_.text_right(),
            );
            if x1 <= x0 {
                continue;
            }
            window.paint_quad(gpui::PaintQuad {
                bounds: Bounds::new(point(x0, y), size(x1 - x0, lh)),
                corner_radii: Corners::all(px(0.0)),
                background: color.into(),
                border_widths: gpui::Edges::all(px(0.0)),
                border_color: clear(),
                border_style: gpui::BorderStyle::Solid,
            });
        }
    }
}

/// 光标。画在**所有东西之上**。
/// 找光标所在的那一行。
///
/// **从后往前**找：光标正好落在两行交界（`caret == 上一行.src_end ==
/// 下一行.src_start`）时，正向 `find` 会返回上一行，于是刚敲下回车时光标
/// 被画在上一行的行尾 —— 视觉上就是「光标停在错的地方」。
/// 从后往前则优先取下一行，也就是用户真正的落点。
fn caret_row<'a>(rows: &'a [PaintedRow], caret: usize) -> Option<&'a PaintedRow> {
    rows.iter()
        .rev()
        .find(|r| caret >= r.box_.src_start && caret <= r.box_.src_end)
}

fn paint_caret(
    doc: &antheia_doc::Document,
    rows: &[PaintedRow],
    anim: &crate::editor::CaretAnim,
    ctx: &PaintCtx,
    window: &mut Window,
) {
    if rows.is_empty() {
        return;
    }
    let alpha = anim.alpha;
    if alpha <= 0.01 {
        return;
    }
    let caret = doc.selection().head;
    // 光标只画在它自己那一行上（首帧 `rows` 还没有光标行时跳过）
    let Some(row) = caret_row(rows, caret) else {
        return;
    };
    let lh = px(row.box_.line_height);
    // 动画坐标优先；还没定位过（首帧）时退回直接算。
    // `caret_x` 按行类型分派：表格行走单元格坐标，
    // 普通行走「这一行自己的 text_left + 行内 x」——
    // 少了 +text_left 这一步，列表/引用行的光标会横向偏一整个缩进。
    let (x, y) = if anim.placed {
        (px(anim.x), px(anim.y))
    } else {
        // `caret_pos` 的 y 含折行偏移：折成 N 行的段落里，光标必须画在
        // 它**自己**那一行上，而不是段落顶部。
        match row.caret_pos(caret, lh) {
            Some(p) => (p.x, p.y),
            None => return,
        }
    };
    // Hsla 的 alpha 要**乘**进去，不能直接覆盖主题里那个值
    let base = hsla(ctx.theme.caret);
    let faded = gpui::Hsla {
        h: base.h,
        s: base.s,
        l: base.l,
        a: base.a * alpha,
    };
    window.paint_quad(gpui::PaintQuad {
        bounds: Bounds::new(point(x, y), size(px(CARET_W), lh)),
        corner_radii: Corners::all(px(1.0)),
        background: faded.into(),
        border_widths: gpui::Edges::all(px(0.0)),
        border_color: clear(),
        border_style: gpui::BorderStyle::Solid,
    });
}

/// 求选区在某个视觉行上的横向区间（窗口坐标）。
///
/// 返回 `(起 x, 止 x)`；`None` 表示该端点不在这一视觉行上，
/// 由调用方决定是「到行尾」还是「从行首」。
fn span_for_visual_line(
    line: &WrappedLine,
    from_t: usize,
    to_t: usize,
    line_height: Pixels,
    vi: usize,
    text_left: f32,
    text_right: f32,
) -> (Pixels, Pixels) {
    let lh = f32::from(line_height);
    let vis_y = vi as f32 * lh;
    let on_this_line = |idx: usize| -> Option<f32> {
        let p = line.position_for_index(idx, line_height)?;
        if (f32::from(p.y) - vis_y).abs() <= 0.5 {
            Some(f32::from(p.x))
        } else {
            None
        }
    };
    let left = px(text_left);
    let right = px(text_right);
    match (on_this_line(from_t), on_this_line(to_t)) {
        (Some(a), Some(b)) => (left + px(a), left + px(b)),
        (Some(a), None) => (left + px(a), right),
        (None, Some(b)) => (left, left + px(b)),
        // 两端都不在这一行 → 整行选中
        (None, None) => (left, right),
    }
}

#[cfg(test)]
mod scroll_sign_tests {
    use super::scroll_distance;

    /// gpui 的 offset 是 `[-max, 0]` 的**平移量**，
    /// `row_boxes` 要的是**非负距离**。这个转换错了两次，钉死它。
    #[test]
    fn gpui_offset_to_distance_flips_sign() {
        assert_eq!(scroll_distance(0.0), 0.0, "文首");
        assert_eq!(scroll_distance(-100.0), 100.0, "往下滚 100");
        assert_eq!(scroll_distance(-2340.0), 2340.0, "往下滚 2340");
        // 越界值要夹成 0 而不是负数：负的 top 会让 visible_range 从第 0 行起算
        assert_eq!(scroll_distance(78.0), 0.0);
        assert_eq!(scroll_distance(9999.0), 0.0);
    }

    /// 绝不能写成 `-(x.max(0.0))` —— 那样恒等于 0。
    #[test]
    fn not_the_wrong_parenthesization() {
        let wrong = |x: f32| -x.max(0.0);
        assert_eq!(wrong(-100.0), 0.0, "这正是当初把滚动弄没的那个写法");
        assert_eq!(scroll_distance(-100.0), 100.0);
    }
}
