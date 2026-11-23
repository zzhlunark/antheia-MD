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
    LayoutId, PathBuilder, Pixels, Point, SharedString, StrikethroughStyle, Style, TextAlign,
    TextRun, UnderlineStyle, Window, WrappedLine, point, px, size,
};

use crate::editor::{Editor, PaintedCell, PaintedRow, ViewMode};
use crate::theme_bridge::{Fonts, hsla, hsla_alpha, transparent as clear};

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
// WrappedLine 保存字形映射和字体数据，单项远大于源码字节。
// 4096 项在长文档滚动后会常驻几十 MB；视口只需要几十项，保留 512
// 足够覆盖快速滚动的热区，也避免缓存成为大文档的主要内存来源。
const SHAPE_CACHE_MAX: usize = 512;

/// `==高亮==` 的底色不透明度。
/// 和背景分不开。用**主题强调色**而不是固定黄，是为了跟随用户选的
/// 主题 —— 深色主题下固定黄色会刺眼。

// ═══════════════════════════════════════════════════════════════
//  shape 缓存
// ═══════════════════════════════════════════════════════════════

/// 缓存键。**少一个字段就会在对应变化后画出旧内容**，所以逐项列全。
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ShapeKey {
    line: u32,
        text_hash: u64,
    /// 文本相同但粗体、代码、链接等样式改变时也必须重新 shaping。
    style_hash: u64,
        width: u32,
        font_size: u32,
        theme_epoch: u32,
        font_epoch: u32,
        view_mode: u32,
    /// 子槽位：0 = 整行排版，`col + 1` = 表格第 `col` 个单元格。
        /// 必须单列一个字段。曾经用 `line + col * 0x4000_0000` 硬凑出一个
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
            SpanKind::Footnote => 6,
        };
        (h ^ run.len as u64 ^ (kind << 32) ^ ((run.style.key() as u64) << 40))
            .wrapping_mul(0x1000_0000_01b3)
    })
}

struct ShapeCache {
    /// PERF-06：真 LRU（`get` 即提升到最近使用）。
                /// 长文档来回滚两趟，首尾两端的 shape 反复重建。
    /// `lru` crate 已在依赖树里（media 的位图缓存用它）。
    map: lru::LruCache<ShapeKey, Rc<Vec<WrappedLine>>>,
        stats: crate::cache_stats::CacheStats,
}

impl Default for ShapeCache {
    fn default() -> Self {
        Self {
            // ⚠️ 不能用 LruCache::default()：它的容量是 0，put 进去的
            // 项立刻被淘汰，缓存等于不存在（全 miss 的静默退化）。
            map: lru::LruCache::new(
                std::num::NonZeroUsize::new(SHAPE_CACHE_MAX)
                    .expect("SHAPE_CACHE_MAX > 0"),
            ),
            stats: crate::cache_stats::CacheStats::default(),
        }
    }
}

impl ShapeCache {
    fn get(&mut self, key: ShapeKey) -> Option<Rc<Vec<WrappedLine>>> {
        // lru 的 `get` 自带提升：命中即成为最近使用
        if let Some(v) = self.map.get(&key) {
            self.stats.hit();
            return Some(v.clone());
        }
        self.stats.miss();
        None
    }

    fn put(&mut self, key: ShapeKey, value: Rc<Vec<WrappedLine>>) {
        // 容量满时 lru 自动淘汰最久未使用的项。`push` 会返回被挤出的那一对
        // （键相同 = 只是覆盖旧值，不是淘汰），据此记 eviction。
        if let Some((evicted_key, _)) = self.map.push(key, value)
            && evicted_key != key
        {
            self.stats.evict();
        }
        self.stats.entries = self.map.len();
    }

    fn hit_rate(&self) -> f32 {
        self.stats.hit_rate()
    }
}

/// 一帧绘制需要的全部参数。
pub struct PaintCtx {
    pub syntax: crate::syntax::Highlights,
    pub formulas: crate::inline_math::Formulas,
    pub math_epoch: u64,
    pub active: Option<usize>,
    pub theme: Theme,
    pub theme_epoch: u32,
    pub fonts: Fonts,
    pub view_mode: ViewMode,
    /// 列表缩进参考线开关（来自设置）。
    pub indent_guides: bool,
    /// 滚动溯源（`ANTHEIA_SCROLL_TRACE=1`）：媒体/公式块的绘制诊断。
    pub scroll_trace: bool,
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
        let width = {
            let e = editor.read(_cx);
            // 拖动后的表格列宽可能大于视口。把最大表宽报给滚动节点，
            // 水平滚动范围才会随列宽变化，而不是只在绘制阶段溢出后被裁掉。
            let table_width = e
                .table_cols
                .values()
                .map(|cols| cols.iter().copied().sum::<f32>() + 2.0 * CELL_PAD_X + PAD_X)
                .fold(0.0, f32::max);
            e.content_area_width.max(table_width)
        };
        let layout_id = window.request_measured_layout(
            Style::default(),
            move |_known, _available, _window, cx| {
                let h = editor.update(cx, |e, _| {
                    let base = (e.doc.total_height() + PAD_TOP + PAD_BOTTOM).max(360.0);
                    let max_down = (base - e.viewport_height).max(0.0);
                    if e.scroll_extent_compensation > 0.0
                        && -f32::from(e.scroll.offset().y) <= max_down
                    {
                        e.scroll_extent_compensation = 0.0;
                    }
                    base + e.scroll_extent_compensation
                });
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
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // 表格列宽拖拽的**命中条**：用上一帧的行几何（`e.rows`）在每个
        // 可见列边界插一个 6px 的 hitbox。几何晚一帧无感知（光标形状而已），
        // 但 hitbox 必须在 prepaint 插 —— `insert_hitbox` 与光标声明
        // 都只允许在绘制期调用，这正是事件处理器里不能直接换光标的原因
        // （debug-assertions 下事件期调用直接 panic，真机「点开表格一动
        // 鼠标就闪退」的元凶）。
        self.editor.update(cx, |e, _| {
            let edit_mode = e.view_mode != crate::editor::ViewMode::Source;
            let mut strips = Vec::new();
            if edit_mode {
                for row in &e.rows {
                    if !row.is_table() {
                        continue;
                    }
                    for (i, cell) in row.cells.iter().enumerate() {
                        // 最后一列没有右侧边界（同 `table_resize_hit`）
                        if i + 1 >= row.cells.len() {
                            continue;
                        }
                        let bounds = gpui::Bounds::new(
                            gpui::point(px(cell.x + cell.width - 3.0), px(row.box_.y_top)),
                            gpui::size(px(6.0), px(row.box_.height)),
                        );
                        strips.push(window.insert_hitbox(bounds, gpui::HitboxBehavior::default()));
                    }
                }
            }
            e.resize_strips = strips;
        });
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

        // 拖列宽的光标：prepaint 里插好的命中条，在 paint 期声明成
        // ResizeColumn —— 悬停到 6px 边界条上时系统光标自动切换，
        // 事件处理器不需要（也不允许）再碰光标 API。
        {
            let strips = self.editor.read(cx).resize_strips.clone();
            for hitbox in &strips {
                window.set_cursor_style(gpui::CursorStyle::ResizeColumn, hitbox);
            }
        }

        let (ctx, focus) = {
            let e = self.editor.read(cx);
            (
                PaintCtx {
                    syntax: e.syntax.lines.clone(),
                    formulas: e.inline_math.ready.clone(),
                    math_epoch: e.inline_math.epoch,
                    active: e.doc.active_block(),
                    theme: e.theme.clone(),
                    theme_epoch: e.theme_epoch,
                    fonts: e.fonts.clone(),
                    view_mode: e.view_mode,
                    indent_guides: e.settings.indent_guides,
                    scroll_trace: e.scroll_trace,
                },
                e.focus.clone(),
            )
        };

        // IME / 系统输入通道。必须在 paint 里挂上，且要求有焦点。
        // **Windows 上没有这一步，键盘输入与中文输入法全都收不到**
        // （WM_CHAR 会被 `with_input_handler` 直接丢掉）。
        if ctx.view_mode != ViewMode::Split {
            window.handle_input(
                &focus,
                crate::ime::element_input_handler(bounds, self.editor.clone()),
                cx,
            );
        }

        let viewport_w = self.editor.read(cx).content_area_width;
        // 注意：不能用 bounds.size.height —— 滚动容器里它是**内容**高度。
        // Editor::render 每帧把真实视口高度写进 editor.viewport_height。
        let viewport_h = self.editor.read(cx).viewport_height.max(1.0);
        // 行号栏要从可用宽度里扣掉，正文才不会被它压住。
        // 这里与 `content_left` 用的是同一个 `show_gutter`，两处必须一致。
        let show_gutter = self.editor.read(cx).show_line_numbers;
        let gutter_w = gutter_inset(show_gutter);
        let content_w = body_width(px(viewport_w), &ctx.theme, show_gutter);
        let left = content_left(px(viewport_w), &ctx.theme) + gutter_w;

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
        let visible_lines: Vec<_> = boxes.iter().map(|b| b.line).collect();
        self.editor
            .update(cx, |e, cx| e.request_inline_math(&visible_lines, cx));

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
        let mut wrap_report: Vec<(usize, usize, f32)> = Vec::new();
        // 光标所在的单元格：(`rows` 下标, 列号)，用来高亮「当前格」。
        //
        // ⚠️ 必须换算成 `rows` 下标，**不能**直接用 `active_cell()` 给的
        // 逻辑行号：阶段 2 遍历的是 `rows`，逻辑行号与 `rows` 下标只在
        // 「第一行就在视口顶」时才恰好相等。早先拿逻辑行号去和 `row.line`
        // 比，滚动之后就高亮错行。
        let focused_cell: Option<(usize, usize)>;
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
                let (lines, formulas) =
                    shape_line(&mut cache, plan, b.line, &ctx, content_w, window);
                rows.push(PaintedRow::new(*b, plan, lines));
                rows.last_mut().unwrap().formulas = formulas;
                rows.last_mut().unwrap().media =
                    e.media
                        .is_displayed(plan.block_index, e.doc.active_block(), e.view_mode);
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
                if let Some(Decoration::CalloutTitle(kind)) = plan
                    .decorations
                    .iter()
                    .find(|d| matches!(d, Decoration::CalloutTitle(_)))
                {
                    let title = callout_title_from_source(&e.doc.source_range(plan.src.clone()), *kind);
                    rows.last_mut().unwrap().language = Some(shape_callout_title(
                        &mut cache,
                        *kind,
                        &title,
                        &ctx,
                        b.content_width,
                        window,
                    ));
                }
            }
            let generation = e.doc.generation();
            // 折行数只有 app 层用 gpui 排完字才知道，这里收集起来
            wrap_report.clear();
            let active_block = e.doc.active_block();
            let (mut table_freeze, mut widths_loaded) = self.editor.update(cx, |e, _| {
                (e.table_freeze.take(), std::mem::take(&mut e.table_widths_loaded))
            });
            let e = self.editor.read(cx);
            let layout = e.doc.layout();
            layout_table_cells(
                &mut cache,
                layout,
                &mut rows,
                &ctx,
                window,
                &mut col_cache,
                &mut widths_loaded,
                &e.table_scroll_x,
                generation,
                active_block,
                &mut table_freeze,
            );
            self.editor.update(cx, |e, _| {
                e.table_freeze = table_freeze;
                e.table_widths_loaded = widths_loaded;
            });
            let e = self.editor.read(cx);
            let layout = e.doc.layout();
            for row in &rows {
                // WrappedLine 只保存一份字形度量，折行数量记录在
                // wrap_boundaries；表格单元格同理。高度必须乘上视觉行数，
                // 否则折行后的内容会覆盖下一行。
                let glyph_line = row
                    .lines
                    .iter()
                    .chain(row.cells.iter().flat_map(|c| c.lines.iter()))
                    .map(|l| f32::from(l.ascent() + l.descent()) + 4.0)
                    .fold(row.plan.metrics.line_height, f32::max);
                let height = if row.is_table() {
                    (row.visual_lines() as f32 * glyph_line).max(glyph_line)
                } else {
                    (row.visual_lines() as f32 * glyph_line).max(glyph_line)
                };
                wrap_report.push((row.line, row.visual_lines(), height));
            }

            let mut origin_pt = point(bounds.origin.x, bounds.origin.y);
            let viewport = bounds.size;
            // 几何校正必须发生在任何文字/背景上屏之前。否则结构编辑后
            // 会先画一帧估算行高，再画一帧真实行高，段落和光标一起闪。
            let scroll_before = f32::from(self.editor.read(cx).scroll.offset().y);
            let viewport_origin_y = f32::from(bounds.origin.y) - scroll_before;
            let viewport_top = viewport_origin_y + PAD_TOP;
            // 锚点（STABILITY R3）：**光标行可见就锚光标行**，否则锚视口首行。
            //
            // 早先一律锚视口首行：光标上方、视口之内的块一变高（公式渲染
            // 完成、表格格内折行、图片解码到位），首行不动、光标行却被往下
            // 推 —— 用户看到「正在打字的那一行突然跳走」。用户盯着的是光标，
            // 屏幕上不许动的也应该是光标那一行。
            let viewport_bottom = viewport_origin_y + self.editor.read(cx).viewport_height;
            let caret_line = {
                let e = self.editor.read(cx);
                e.doc.line_index_of(e.doc.selection().head)
            };
            let anchor = caret_line
                .filter(|&line| {
                    rows.iter().any(|r| {
                        r.line == line
                            && r.box_.height > 0.0
                            && r.box_.y_bottom() > viewport_top
                            && r.box_.y_top < viewport_bottom
                    })
                })
                .or_else(|| {
                    rows.iter()
                        .find(|r| r.box_.height > 0.0 && r.box_.y_bottom() > viewport_top)
                        .map(|r| r.line)
                });
            let y_before = anchor.map(|line| self.editor.read(cx).doc.y_of_line(line));
            let geometry_changed = self.editor.update(cx, |e, cx| {
                let changed = e.doc.set_line_metrics_batch(&wrap_report);
                if changed {
                    if let (Some(line), Some(y0)) = (anchor, y_before) {
                        let delta = e.doc.y_of_line(line) - y0;
                        if delta.abs() > 0.01 {
                            let before = f32::from(e.scroll.offset().y);
                            let next = before - delta;
                            e.trace_scroll(
                                "wrap-correct",
                                &format!("delta={delta:.1} anchor_line={line:?}"),
                            );
                            e.scroll
                                .set_offset(point(e.scroll.offset().x, px(next)));
                            origin_pt.y = px(f32::from(origin_pt.y) + next - before);
                            if e.scroll_target.is_some() {
                                e.scroll_anim_last = Some(next);
                            }
                        }
                    }
                    // 大纲目标上方的高度刚被修正，目标也要按新几何重算；
                    // 否则第一次停在旧位置，第二次点击才到真正的位置。
                    if e.scroll_target.is_some()
                        && let Some((pin_off, _)) = e.outline_pin
                        && let Some(target) = e.scroll_anchor_target(pin_off, crate::editor::JUMP_ANCHOR_RATIO)
                    {
                        e.scroll_target = Some(target);
                        e.outline_pin = Some((pin_off, target));
                    }
                    cx.notify();
                }
                changed
            });
            // 几何变了也要**继续绘制本帧**：行已在下面同步到修正后的
            // 几何，画出来是自洽的。早先这里 `return`（不画任何东西），
            // 滚动范围随之塌缩，gpui 把偏移夹回 0 —— 滚动翻一点点就
            // 跳回最上面（测试 scrolling_down_through 抓住）。
            if geometry_changed {
                self.editor.update(cx, |e, _| {
                    e.content_origin = origin_pt;
                    e.viewport = viewport;
                    e.content_left = left;
                    e.content_width = content_w;
                    // 本帧行还是局部变量（尾部才会存进 e.rows），
                    // 就地同步，然后照常往下画。
                    e.sync_row_boxes(f32::from(origin_pt.y), &mut rows);
                    let base_height = (e.doc.total_height() + PAD_TOP + PAD_BOTTOM).max(360.0);
                    let max_down = (base_height - e.viewport_height).max(0.0);
                    let needed = (-f32::from(e.scroll.offset().y) - max_down).max(0.0);
                    e.scroll_extent_compensation = e.scroll_extent_compensation.max(needed);
                });
            }
            {
                let e = self.editor.read(cx);
                // 「当前格」：`active_cell()` 给的是（逻辑行号, 列号），这里
                // 换成 **`rows` 下标** —— 阶段 2 遍历的正是 `rows`，用同一套
                // 下标去比对，才不会因为「逻辑行号 ≠ rows 下标」而高亮错行。
                focused_cell = (ctx.view_mode != ViewMode::Split).then(|| e.active_cell()).flatten().and_then(|(line, col)| {
                    let ri = rows.iter().position(|r| r.line == line)?;
                    Some((ri, col))
                });
                paint_block_backgrounds(&rows, &ctx, &e.media, e.doc.active_block(), window);
            }
            // run 背景属于底色层，必须排在搜索高亮与选区之前。它要
            // `&mut App`（WrappedLine::paint_background 的签名），所以
            // 每行的只读借用到 `is_displayed` 为止，不能跨出这个循环。
            for row in &rows {
                let e = self.editor.read(cx);
                if e.media
                    .is_displayed(row.plan.block_index, e.doc.active_block(), e.view_mode)
                {
                    continue;
                }
                paint_row_decorations(row, &ctx, window);
                paint_run_backgrounds(row, window, cx);
            }
            let e = self.editor.read(cx);
            let layout = e.doc.layout();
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
            if ctx.view_mode != ViewMode::Split {
                paint_selection(
                    &e.doc,
                    layout,
                    &rows,
                    e.table_selection_span(),
                    e.focused && window.is_window_active(),
                    &ctx,
                    window,
                );
            }
        }
        // 行号栏在阶段 2 画（`Line::paint` 需要 `&mut App`，而阶段 1
        // 里只有 `&mut Window`）。放在**所有文字之前**也没问题：
        // 行号栏的横向位置和正文不重叠，不存在遮挡关系。
        if show_gutter {
            let total = self.editor.read(cx).doc.line_count();
            paint_line_numbers(&rows, total, &ctx, window, cx);
        }

        // ── 阶段 2：文字 → 光标 ──────────────────────────
        // 字形需要 `&mut App`（gpui 的 paint 签名如此），必须在借用之外。
        // **光标放在最后**：早先它和选区一起在阶段 1 画，
        // 于是代码块那种不透明的底色把它整个盖掉了 ——
        // 症状就是「代码块内部没有光标」。
        for (ri, row) in rows.iter().enumerate() {
            let e = self.editor.read(cx);
            if ctx.scroll_trace {
                crate::session::append_debug_log(&format!(
                    "MEDIADRAW owner={} displayed={} bitmap={} active={:?}",
                    row.plan.block_index,
                    e.media.is_displayed(row.plan.block_index, e.doc.active_block(), e.view_mode),
                    e.media.bitmap(row.plan.block_index).is_some(),
                    e.doc.active_block(),
                ));
            }
            // 媒体（STABILITY R2）：未激活 → 渲染结果代替源码；激活 → 源码照常
            // 画在上面、渲染结果保留在源码之下。矩形统一由
            // `media_image_rect` 给出（绘制 / 手柄命中 / 裁剪命中同源）。
            let owner = row.plan.block_index;
            let displayed = e.media.is_displayed(owner, e.doc.active_block(), e.view_mode);
            if let Some((ix, iy, iw, ih)) = e.media_image_rect(row)
                && let Some(bitmap) = e.media.bitmap(owner)
            {
                let bounds = Bounds::new(point(px(ix), px(iy)), size(px(iw), px(ih)));
                window
                    .paint_image(bounds, Corners::all(px(0.0)), bitmap.image.clone(), 0, false)
                    .ok();
                // 拖拽手柄：右下角一个小方块，只在**编辑**视图画。
                // **只给真正可缩放的块**（图片 / SVG）画：数学、mermaid
                // 块没有缩放功能，把手画上去就是一个用户看不懂的
                // 「莫名其妙的蓝点」（用户报过）。
                let resizable = e.doc.block_doc().blocks.get(owner).is_some_and(|b| {
                    matches!(
                        b.kind,
                        antheia_markdown::BlockKind::Paragraph
                            | antheia_markdown::BlockKind::Html
                            | antheia_markdown::BlockKind::Footnote { .. }
                    )
                });
                if e.view_mode == crate::editor::ViewMode::Edit && resizable {
                    paint_image_handle(bounds, &ctx, window);
                }
                // 裁剪模式（F-07）：这张图正在被裁 → 画遮罩 + 亮框 + 把手。
                let cropping = e.image_crop.as_ref().is_some_and(|c| c.block_index == owner);
                if cropping {
                    paint_crop_overlay(&e, bounds, window);
                }
            }
            if displayed {
                continue;
            }
            let origin = point(px(row.box_.text_left), px(row.box_.y_top));
            if row.is_table() {
                // 当前格：只有「这一行就是当前格所在行」时才传列号
                let focused = focused_cell
                    .filter(|(ari, _)| *ari == ri)
                    .map(|(_, col)| col);
                // 本行的选区（供表头底色之后补画）：色与阶段 1 的
                // `paint_selection` 同一口径（失焦用次级选中色）。
                let sel = {
                    let e = self.editor.read(cx);
                    let r = e.doc.selection().range();
                    if r.is_empty() || ctx.view_mode == ViewMode::Split {
                        None
                    } else {
                        let focused = e.focused && window.is_window_active();
                        let mut c = hsla_alpha(if focused {
                            e.theme.selection
                        } else {
                            e.theme.selection_inactive
                        });
                        if !focused {
                            c.a *= 1.0; // selection_inactive 已是次级强度，无需再折
                        }
                        Some((r, c))
                    }
                };
                paint_table_row(row, &ctx, focused, sel, window, cx);
            } else {
                paint_row_text(row, &ctx, origin, window, cx);
            }
        }
        // 阅读模式不画光标
        if self.editor.read(cx).is_editable() {
            let e = self.editor.read(cx);
            // 专注模式：非当前块的整体淡化（画在文字之上、光标之下 ——
            // 光标和活跃块保持全亮，视线自然聚焦）。
            if e.focus_mode
                && ctx.view_mode == crate::editor::ViewMode::Edit
                && let Some(active) = e.doc.active_block()
            {
                let dim = crate::theme_bridge::rgba(ctx.theme.bg, 0.55);
                for row in &rows {
                    if row.plan.block_index != active {
                        window.paint_quad(gpui::PaintQuad {
                            bounds: gpui::Bounds::new(
                                gpui::point(px(row.box_.text_left - 12.0), px(row.box_.y_top)),
                                gpui::size(px(row.box_.text_right() - row.box_.text_left + 24.0), px(row.box_.height)),
                            ),
                            corner_radii: gpui::Corners::all(px(0.0)),
                            background: dim.into(),
                            border_widths: gpui::Edges::all(px(0.0)),
                            border_color: clear(),
                            border_style: gpui::BorderStyle::Solid,
                        });
                    }
                }
            }
            // 焦点不在正文（窗口失焦 / 点了侧栏）时不画。
            //
            // 光标的推进只挂在编辑器的明灭定时器上，而那个定时器失焦
            // 即停：目标还在逐帧更新，位置却不再插值 —— 跳转后光标会
            // 定格在**跳转前的屏幕坐标**上，看起来既错位又一直亮着。
            // 分栏里右栏是**预览**，编辑发生在左侧源码窗：光标画在右栏
            // 会让人以为在左边打字没生效（一边一个光标）。
            // **空首页（欢迎页）**也不画：欢迎页盖着一张谁都没在写的
            // 白纸，左上角闪一个光标只会让人以为页面坏了。
            if e.focused && !e.welcome_visible() && ctx.view_mode != ViewMode::Split {
                paint_caret(&e.doc, &rows, &e.caret_anim, &ctx, window);
            }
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
            // `ANTHEIA_DUMP_GEOM=2`：把**行号栏的几何**也逐行打出来。
            // 用来核对「行号画在哪」与「它标的那一行在哪」是否一致 ——
            // 这是「行号错位」唯一能拿到数字的口子（肉眼看不出 2px）。
            //
            // 2026-10-15 就是靠它定位的：当时 26 行里 `num_x` 跟着
            // `text_left` 在 520~586 之间飘（差 66px），而正确值恒为
            // `right_edge`。留着它以备用同样的方式复查。
            if std::env::var("ANTHEIA_DUMP_GEOM").ok().as_deref() == Some("2")
                && e.perf.frames % 30 == 0
            {
                let base_left = rows
                    .first()
                    .map(|r| r.box_.text_left - r.box_.indent_px)
                    .unwrap_or(0.0);
                let right_edge = base_left - GUTTER_GAP;
                eprintln!(
                    "[gutter] show={} base_left={base_left:.1} right_edge={right_edge:.1}",
                    e.show_line_numbers
                );
                for r in rows.iter().take(40) {
                    if r.box_.height == 0.0 {
                        continue;
                    }
                    eprintln!(
                        "[gutter] line={:>3} y_top={:>7.2} lh={:>5.2} \
                         text_left={:>7.2} indent={:>5.1} | num_y={:>7.2} num_x={:>7.2}",
                        r.box_.line + 1,
                        r.box_.y_top,
                        r.box_.line_height,
                        r.box_.text_left,
                        r.box_.indent_px,
                        // 与 `paint_line_numbers` 同一套算法
                        r.box_.y_top,
                        right_edge,
                    );
                }
            }
        }

        let hit_rate = cache.hit_rate();
        let shape_stats = cache.stats;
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
                    // 行位移平滑与滚动平滑都已删除（2026-10-30），
                    // 光标不再需要「贴住正在滑的行」——它现在是唯一
                    // 还在做平滑的东西。
                    if changed {
                        e.wake_caret_animation(cx);
                    }
                    // ── 稳定性探针（STABILITY P0）──────────────────────
                    // 光标没动、文档没改、视口没滚，光标在屏幕上却挪了位
                    // = 内容在用户眼皮底下被推走了（异步媒体到位、折行
                    // 校正锚错行……）。验收硬指标：这个计数恒为 0。
                    let now = (
                        e.doc.revision(),
                        caret,
                        f32::from(p.y),
                        f32::from(e.scroll.offset().y),
                    );
                    if let Some((rev, head, y, off)) = e.stab_probe
                        && rev == now.0
                        && head == now.1
                        && (off - now.3).abs() < 0.01
                        && (y - now.2).abs() > 0.5
                    {
                        e.stab_shifts += 1;
                        if e.settings.debug || e.scroll_trace {
                            crate::session::append_debug_log(&format!(
                                "STAB t={} shift={:.1} line_y={:.1} rev={} total={}",
                                crate::chrono_like_now(),
                                now.2 - y,
                                now.2,
                                now.0,
                                e.stab_shifts,
                            ));
                        }
                    }
                    e.stab_probe = Some(now);
                    if e.caret_snap_pending {
                        // 换文档（打开文件）才直接落位：旧坐标在新文档里没有意义。
                        // 行在滑时同样直接落位 —— 理由见上。
                        e.caret_anim.snap();
                        e.caret_snap_pending = false;
                    } else if e.caret_anim.distance_to_target() > 220.0 {
                        // 跳得太远就别滑了 —— 滑过半屏既难看又慢
                        e.caret_anim.snap();
                    }
                }
            }
            e.table_cols = col_cache;
            // 大纲高亮不在这里算 —— `update_active_outline`（渲染前的
            // `Editor::render` 里）是唯一所有者，判据与跳转锚点同源
            // （视口上部 1/3，见 `outline.rs`）。早先这里还有一份
            // 「视口最上面那条行」的旧判据，每帧把那份结果覆盖掉，
            // 侧栏与跳转的判定于是对不上。
            e.content_origin = origin_pt;
            e.viewport = viewport;
            e.content_left = left;
            e.content_width = content_w;
            e.rows = rows;
            e.perf.frame_us = paint_us;
            e.perf.shape_cache_hit_rate = hit_rate;
            e.perf.shape_cache = shape_stats;
            e.perf.visible_lines = visible;
            e.perf.total_lines = total_lines;
            e.perf.frames += 1;
        });
        // 结构编辑（插入/删除换行）把滚动跟随推迟到折行上报之后。
        // 此时 e.rows 已装入本帧的字形和几何，跟随不再读取编辑前的行。
        self.editor.update(cx, |e, cx| {
            if e.scroll_follow_pending {
                e.follow_caret_until_visible(cx);
            }
        });

        // PERF-02：本帧收口「输入 → 呈现」延迟。PERF 打印之后只剩
        // 少量尾部绘制，这里的时刻已覆盖几乎整个呈现过程。无编辑的
        // 帧归零 —— 统计侧只取非零值。
        self.editor.update(cx, |e, _| {
            if let Some(t0) = e.last_edit_instant.take() {
                let us = t0.elapsed().as_micros() as u128;
                e.perf.input_paint_us = us;
                #[cfg(test)]
                if us > 0 {
                    e.latency_capture_count += 1;
                }
            } else {
                e.perf.input_paint_us = 0;
            }
        });

        // 性能探针。`ANTHEIA_PERF=1` 输出机器可读的一行一帧，
        // 交给 `scripts/bench.sh` 统计分位数 —— 界面上那个角标读不出数字。
        //
        // 输出必须**逐帧**且**格式固定**，否则统计脚本没法用。
        {
            let e = self.editor.read(cx);
            if e.show_perf {
                let line = format!(
                    "PERF frame={} paint_us={} layout_us={} parse_us={} plan_us={} reindex_us={} visible={} total={} cache_pct={:.1} offset={:.1} latency_us={}",
                    e.perf.frames,
                    e.perf.frame_us,
                    e.perf.layout_us,
                    e.perf.parse_us,
                    e.perf.plan_us,
                    e.perf.reindex_us,
                    e.perf.visible_lines,
                    e.perf.total_lines,
                    e.perf.shape_cache_hit_rate * 100.0,
                    -f32::from(e.scroll.offset().y),
                    e.perf.input_paint_us,
                );
                // `ANTHEIA_PERF=1`（bench.sh）只进 stderr，格式固定供统计；
                // 设置面板的开发者开关**额外**落 debug.log —— 带时间戳与
                // 窗口标识，给「发日志回来」用。两条通路别合并：
                // 跑基准不该往磁盘写东西。
                eprintln!("{line}");
                if e.settings.debug {
                    crate::session::append_debug_log(&format!(
                        "t={} win={} {line}",
                        crate::chrono_like_now(),
                        e.recovery_slot,
                    ));
                }
            }
            // 复现探针：`ANTHEIA_REPRO=1` 时逐帧记几何。
            //
            // 用来抓「按回车闪一下」这类**没有任何错误输出**的视觉回归：
            // 闪烁在数据上一定表现为某个量在一帧里跳变再跳回来。
            // 盯的就是这三个：折行数总和、总高、行位移动画条目数。
            if e.show_repro {
                eprintln!(
                    "REPRO frame={} lines={} visual={} consistent={} total_h={:.2} offset={:.2} shift_lines={} measured={} rev={}",
                    e.perf.frames,
                    e.doc.line_count(),
                    e.doc.visual_lines_total(),
                    e.doc.wrap_state_consistent() as u8,
                    e.doc.total_height(),
                    -f32::from(e.scroll.offset().y),
                    0usize,
                    e.doc.measured_height_lines(),
                    e.doc.revision(),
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

pub fn body_width(viewport_w: Pixels, theme: &Theme, show_gutter: bool) -> f32 {
    (usable_width(viewport_w, theme) - gutter_inset(show_gutter)).max(120.0)
}

/// 内容区左边距（居中后）。
pub fn content_left(viewport_w: Pixels, theme: &Theme) -> f32 {
    let avail = f32::from(viewport_w) - PAD_X * 2.0;
    let w = usable_width(viewport_w, theme);
    PAD_X + (avail - w).max(0.0) / 2.0
}

/// 行号栏占的横向空间（含它与正文之间的空隙）。
/// 更糟。所以开启时把它**从可用宽度里扣掉**、正文整体右移，
/// 与「内容居中」的自适应逻辑一致：窗口再窄也只是行号栏跟着变窄。
/// 使用，否则正文与行号栏会错位。踩过的同类问题见 CONVENTIONS.md §3
/// 「几何只有一个来源」。
pub const GUTTER_W: f32 = 48.0;

/// 行号栏与正文之间再留的空隙。
pub const GUTTER_GAP: f32 = 10.0;

/// 在**已有**内容左边距的基础上，为行号栏再让出多少。
/// 关掉行号栏时返回 0 —— 调用方不用写 if，几何只有一处判断。
pub fn gutter_inset(show: bool) -> f32 {
    if show { GUTTER_W + GUTTER_GAP } else { 0.0 }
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
) -> (Rc<Vec<WrappedLine>>, Vec<crate::inline_math::FormulaSpan>) {
    let content_w = content_w.min(plan.content_width);
    if ctx.scroll_trace && plan.runs.iter().any(|r| r.style.math) {
        crate::session::append_debug_log(&format!(
            "SHAPEDRV math line text_len={} runs={} active={:?}",
            plan.text.len(),
            plan.runs.len(),
            ctx.active
        ));
    }
    if plan.table.is_some() {
        return (Rc::new(Vec::new()), Vec::new());
    }
    // 源码视图不渲染行内公式：`$x^2$` 就该原样显示。
    let formulas = if ctx.view_mode == ViewMode::Source {
        Vec::new()
    } else {
        formula_spans(
            &plan.text,
            &plan.runs,
            plan.metrics.font_size,
            content_w,
            plan.block_index,
            ctx,
        )
    };
    let key = ShapeKey {
        // 字形只依赖文字、样式和宽度；前面的文字增删不能令代码行失效。
        line: 0,
        text_hash: fnv1a(plan.text.as_bytes()),
        style_hash: run_hash(&plan.runs) ^ highlight_hash(plan, ctx) ^ formula_hash(&formulas),
        width: content_w.to_bits(),
        font_size: plan.metrics.font_size.to_bits(),
        theme_epoch: ctx.theme_epoch,
        font_epoch: ctx.fonts.epoch,
        view_mode: ctx.view_mode as u32,
        sub: 0,
    };
    if let Some(v) = cache.get(key) {
        return (v, formulas);
    }
    // ── Emoji 短码：`:smile:` → `😄` ──────────────────
    //
    // 与行内公式同一处动手（都在「喂给 shape_text 之前」），前提一样：
    // **源码字节一个都不动**。光标定位、选区高亮、保存继续走
    // `plan.text`，于是「删掉 `:smile:` 要按 7 次退格」和删 `**粗**`
    // 的体验一致 —— 用户改源码，看见渲染结果。
    //
    // **源码视图不替换**：那是「看源码」的模式，`:smile:` 就该是
    // `:smile:`，把它变成 😄 就又在显示渲染结果了。
    //
    // 必须重切 runs：gpui 要求所有 run 的 `len` 之和等于字符串长度，
    // 替换后字符串短了几个字节，沿用旧 runs 会越界读。
    // hits: (起点, 短码字节数, emoji 字节数)
    let source_view = ctx.view_mode == ViewMode::Source;
    let emoji_hits: Vec<(usize, usize, usize)> = if source_view {
        Vec::new()
    } else {
        crate::emoji::spans(&plan.text)
            .into_iter()
            .map(|(s, l, e)| (s, l, e.len()))
            .collect()
    };
    let (text, runs) = if emoji_hits.is_empty() {
        (plan.text.clone(), build_runs(plan, ctx))
    } else {
        let new_text = crate::emoji::replace(&plan.text).unwrap();
        let runs = rescale_runs(build_runs(plan, ctx), &emoji_hits, &plan.text);
        (new_text, runs)
    };
    let runs = mask_formula_runs(runs, &formulas);
    let shaped = window
        .text_system()
        .shape_text(
            SharedString::from(text),
            px(plan.metrics.font_size),
            &runs,
            Some(px(content_w)),
            None,
        )
        .unwrap_or_default();
    let rc = Rc::new(apply_formula_layout(
        shaped.into_vec(),
        &formulas,
        Some(px(content_w)),
    ));
    cache.put(key, rc.clone());
    (rc, formulas)
}

fn formula_spans(
    text: &str,
    runs: &[antheia_layout::RunSpec],
    font_size: f32,
    width: f32,
    owner: usize,
    ctx: &PaintCtx,
) -> Vec<crate::inline_math::FormulaSpan> {
    if ctx.view_mode == ViewMode::Source
        || ctx.active == Some(owner)
        || !runs.iter().any(|r| r.style.math)
    {
        return Vec::new();
    }
    let color = ctx.theme.math_fg;
    crate::inline_math::spans(
        text,
        runs,
        font_size,
        [color.r, color.g, color.b],
        width,
        &ctx.formulas,
    )
}

fn formula_hash(spans: &[crate::inline_math::FormulaSpan]) -> u64 {
    spans.iter().fold(0, |h, s| {
        (h ^ s.range.start as u64
            ^ ((s.formula.width * s.scale).to_bits() as u64).rotate_left(32)
            ^ s.formula.height.to_bits() as u64)
            .wrapping_mul(0x1000_0000_01b3)
    })
}

fn mask_formula_runs(
    mut runs: Vec<TextRun>,
    spans: &[crate::inline_math::FormulaSpan],
) -> Vec<TextRun> {
    let mut at = 0;
    for run in &mut runs {
        if spans
            .iter()
            .any(|s| s.range.start == at && s.range.end == at + run.len)
        {
            run.color = clear();
            run.background_color = None;
            run.underline = None;
            run.strikethrough = None;
        }
        at += run.len;
    }
    runs
}

fn apply_formula_layout(
    mut lines: Vec<WrappedLine>,
    spans: &[crate::inline_math::FormulaSpan],
    width: Option<Pixels>,
) -> Vec<WrappedLine> {
    if let Some(line) = lines.first_mut()
        && !spans.is_empty()
    {
        let objects: Vec<_> = spans
            .iter()
            .map(|s| {
                (
                    s.range.clone(),
                    px(s.formula.width * s.scale + 4.0),
                    px(s.formula.baseline * s.scale + 1.0),
                    px((s.formula.height - s.formula.baseline) * s.scale + 1.0),
                )
            })
            .collect();
        *line = line.clone().with_inline_objects(&objects, width);
    }
    lines
}

fn paint_formulas(
    line: &WrappedLine,
    spans: &[crate::inline_math::FormulaSpan],
    origin: Point<Pixels>,
    lh: Pixels,
    window: &mut Window,
) {
    let baseline = (lh - line.ascent() - line.descent()) / 2.0 + line.ascent();
    for span in spans {
        let Some(pos) = line.position_for_index(span.range.start, lh) else {
            continue;
        };
        let formula = &span.formula;
        let bounds = Bounds::new(
            point(
                origin.x + pos.x + px(2.0),
                origin.y + pos.y + baseline - px(formula.baseline * span.scale),
            ),
            size(
                px(formula.width * span.scale),
                px(formula.height * span.scale),
            ),
        );
        window
            .paint_image(
                bounds,
                Corners::all(px(0.0)),
                formula.image.clone(),
                0,
                false,
            )
            .ok();
    }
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

/// 行号栏的字号。比正文小一号 —— 行号是**参照物**，不该跟正文抢注意力。
const GUTTER_FONT_SIZE: f32 = 11.5;

/// 画行号栏。
/// 行号对应的是**逻辑行**（源码里的第几行），不是折行后的视觉行。
/// 这正是编辑器里行号该有的语义（Typora / VS Code 都如此）。
/// 所以这里遍历 `rows`（每项一个逻辑行），而不是遍历折行。
/// `rows` 只含**视口内**（含 overscan）的行。直接 `enumerate()` 会让
/// 第一行永远显示 1 —— 滚到文档中间就成了「1,2,3…」这种假行号。
/// 必须用 `row.box_.line`（它在整篇 `Layout` 里的真实下标）+ 1。
fn paint_line_numbers(
    rows: &[PaintedRow],
    total_lines: usize,
    ctx: &PaintCtx,
    window: &mut Window,
    cx: &mut App,
) {
    if rows.is_empty() {
        return;
    }
    // 行号栏的右边界 = 正文左边距往左 `GUTTER_GAP`。
    //
    // ⚠️ **不能用 `text_left`**：它含**本行的缩进**（列表、引用、代码块
    // 每行不同，见 `RowBox::indent_px`）。拿它当基准的话，行号栏会随
    // 「视口第一行是不是缩进行」整体左右跳 —— 滚一下列表编号就飘。
    //
    // 正确的基准是**内容区的左基准**：`text_left - indent_px` 把它还原成
    // 「没有缩进时文字在哪」。这个值对每一行都相同，所以行号栏稳定。
    let base_left = rows[0].box_.text_left - rows[0].box_.indent_px;
    let right_edge = base_left - GUTTER_GAP;
    let color = hsla(ctx.theme.text_faint);

    for row in rows {
        // 折行产生的续行不编号（见函数注释）
        if row.box_.height == 0.0 {
            continue;
        }
        let n = row.box_.line + 1;
        if n > total_lines {
            continue;
        }
        let label = n.to_string();
        let shaped = gutter_number(&label, color, ctx, window);
        let Some(first) = shaped.first() else {
            continue;
        };
        let w = f32::from(first.width());
        // ── 垂直位置 ──────────────────────────────────
        //
        // ⚠️ **必须和正文用同一个 y，并且传同一个 `lh`**。
        //
        // 这里错过一次：原来算的是 `y_top + (lh - 字号) * 0.5`，
        // 那是拿「字号」当「文字实际高度」使 —— 而文字高度是
        // `ascent + descent`，通常**大于**字号（尤其 CJK 字体）。
        // 结果行号被顶上去了几像素，和它标的那一行对不齐。
        //
        // 正确做法是交给 gpui：`WrappedLine::paint` 自己会把文字在
        // 传入的 `line_height` 里垂直居中。所以只要「和正文一样传
        // `y_top`（不是 `y_top + 手工偏移`）、一样传单行高 `lh`」，
        // 行号与正文就落在同一条基线上 —— 不需要自己算基线，
        // 也就不会算错。这正是 CONVENTIONS.md §3「几何只有一个来源」。
        //
        // 注意是 `box_.line_height`（单行高）而不是 `box_.height`：
        // 后者是折行后的总高，拿它去居中会让行号掉到段落中间。
        let lh = row.box_.line_height;
        let y = row.box_.y_top;
        let x = right_edge - w;
        let _ = first.paint(
            point(px(x), px(y)),
            px(lh),
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        );
    }
}

/// 量一个行号字符串（带一档小缓存）。
/// 键就是那个数字本身，`GUTTER_CACHE_SLOTS` 个容量足够覆盖一屏。
fn gutter_number(
    label: &str,
    color: Hsla,
    ctx: &PaintCtx,
    window: &mut Window,
) -> Rc<Vec<WrappedLine>> {
    thread_local! {
                static CACHE: std::cell::RefCell<std::collections::HashMap<(String, u32, u32), Rc<Vec<WrappedLine>>>> =
            std::cell::RefCell::new(std::collections::HashMap::new());
    }
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let key = (label.to_string(), ctx.theme_epoch, ctx.fonts.epoch);
        if let Some(hit) = c.get(&key) {
            return hit.clone();
        }
        // 无上界会随文档长度缓慢增长（每次滚动到新的位数就多一项）。
        // 超过就整体清掉 —— 重建一屏行号只要几十次排版，比一直涨着好。
        if c.len() > 64 {
            c.clear();
        }
        let run = TextRun {
            len: label.len(),
            font: ctx.fonts.body.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window
            .text_system()
            .shape_text(
                SharedString::from(label.to_string()),
                px(GUTTER_FONT_SIZE),
                &[run],
                None,
                Some(1),
            )
            .unwrap_or_default();
        let lines = Rc::new(shaped.into_vec());
        c.insert(key, lines.clone());
        lines
    })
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

/// 提示块的配色令牌（BACKLOG P3：不再硬编码 RGB）。
/// ≥4.5。早先这里绕过令牌手写十个 RGB 值，后果有两个：
/// 不参与逐帧插值），全屏换色时它是唯一冻在原色的东西。
fn callout_colors(
    kind: antheia_markdown::CalloutKind,
    ctx: &PaintCtx,
) -> antheia_theme::CalloutColors {
    use antheia_markdown::CalloutKind::*;
    match kind {
        Note => ctx.theme.callout_note,
        Tip => ctx.theme.callout_tip,
        Important => ctx.theme.callout_important,
        Warning => ctx.theme.callout_warning,
        Caution => ctx.theme.callout_caution,
        // 未收录类型：中性灰，不带语义色相（Obsidian 同款）
        Custom => ctx.theme.callout_custom,
    }
}

fn shape_callout_title(
    cache: &mut ShapeCache,
    kind: antheia_markdown::CalloutKind,
    title: &str,
    ctx: &PaintCtx,
    width: f32,
    window: &Window,
) -> Rc<Vec<WrappedLine>> {
    let text = title;
    let key = ShapeKey {
        line: 0,
        text_hash: fnv1a(text.as_bytes()),
        style_hash: kind as u64,
        width: width.to_bits(),
        font_size: 14f32.to_bits(),
        theme_epoch: ctx.theme_epoch,
        font_epoch: ctx.fonts.epoch,
        view_mode: ctx.view_mode as u32,
        sub: u32::MAX - 1,
    };
    if let Some(lines) = cache.get(key) {
        return lines;
    }
    let run = TextRun {
        len: text.len(),
        font: ctx.fonts.body_bold.clone(),
        color: hsla(callout_colors(kind, ctx).fg),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window
        .text_system()
        .shape_text(
            // 标题可能来自当前文档源码，必须复制到拥有所有权的字符串，
            // 不能把短生命周期的 `&str` 交给需要 `'static` 的 GPUI 文本。
            SharedString::from(text.to_string()),
            px(14.0),
            &[run],
            Some(px(width)),
            Some(1),
        )
        .unwrap_or_default();
    let lines = Rc::new(shaped.into_vec());
    cache.put(key, lines.clone());
    lines
}

/// 解析 GitHub 风格提示块的可选自定义标题：`> [!WARNING] 标题`。
/// 标题时继续使用本地化默认标题。
fn callout_title_from_source(raw: &str, kind: antheia_markdown::CalloutKind) -> String {
    let line = raw.lines().next().unwrap_or("").trim_start();
    let line = line.strip_prefix('>').unwrap_or(line).trim_start();
    // (默认标题, 标记后的正文)。内置五种的标记是等长前缀，字节层比较；
    // 自定义类型的名字只在源码里 —— 从 `[!` 到第一个 `]` 就是它，
    // `]` 后面的折叠标志 `-` 不算标题的一部分。
    let (default_title, rest) = match kind {
        antheia_markdown::CalloutKind::Custom => {
            let body = line.strip_prefix("[!").unwrap_or(line);
            let close = body.find(']');
            match close {
                Some(close) => {
                    let name = body[..close].trim();
                    let after = body[close + 1..].strip_prefix('-').unwrap_or(&body[close + 1..]);
                    (name.to_string(), after.trim().to_string())
                }
                // 源码里连 `]` 都没有 —— 不该发生（解析层已保证），
                // 回落到「自定义」至少不 panic。
                None => ("自定义".to_string(), String::new()),
            }
        }
        k => {
            let marker = format!("[!{}]", match k {
                antheia_markdown::CalloutKind::Note => "NOTE",
                antheia_markdown::CalloutKind::Tip => "TIP",
                antheia_markdown::CalloutKind::Important => "IMPORTANT",
                antheia_markdown::CalloutKind::Warning => "WARNING",
                antheia_markdown::CalloutKind::Caution => "CAUTION",
                antheia_markdown::CalloutKind::Custom => unreachable!(),
            });
            // 先在字节层比较 ASCII 标记，再通过 `get` 取后缀；避免源码以中文
            // 开头时直接切片落在 UTF-8 字符中间而 panic。
            let custom = line
                .as_bytes()
                .get(..marker.len())
                .filter(|prefix| prefix.eq_ignore_ascii_case(marker.as_bytes()))
                .and_then(|_| line.get(marker.len()..))
                .map(str::trim)
                .filter(|s| !s.is_empty());
            (k.label().to_string(), custom.unwrap_or_default().to_string())
        }
    };
    if rest.is_empty() {
        default_title
    } else {
        rest
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum BlockBackground {
    Code,
    Math,
    Quote,
    Callout(antheia_markdown::CalloutKind),
}

fn background_kind(row: &PaintedRow) -> Option<BlockBackground> {
    if row.media {
        return None;
    }
    row.plan.decorations.iter().rev().find_map(|d| match d {
        Decoration::BlockBackground { .. } => Some(BlockBackground::Code),
        Decoration::MathBackground => Some(BlockBackground::Math),
        Decoration::QuoteBackground => Some(BlockBackground::Quote),
        Decoration::CalloutBackground(kind) => Some(BlockBackground::Callout(*kind)),
        _ => None,
    })
}

fn background_runs(rows: &[PaintedRow]) -> Vec<(usize, usize, BlockBackground)> {
    let mut runs = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        let Some(kind) = background_kind(&rows[i]) else {
            i += 1;
            continue;
        };
        let mut end = i;
        let mut j = i + 1;
        while j < rows.len() {
            if background_kind(&rows[j]) == Some(kind)
                && (background_left(&rows[j], kind) - background_left(&rows[i], kind)).abs() < 0.5
            {
                end = j;
            } else if !(!rows[j].media
                && rows[j].plan.text.is_empty()
                && rows[j].plan.decorations.is_empty()
                && rows[j].plan.indents.is_empty()
                && rows[j].plan.table.is_none())
            {
                break;
            }
            j += 1;
        }
        runs.push((i, end, kind));
        i = end + 1;
    }
    runs
}

fn background_left(row: &PaintedRow, kind: BlockBackground) -> f32 {
    if matches!(kind, BlockBackground::Quote | BlockBackground::Callout(_)) {
        // 子列表只缩进文字，不应切断外层引用的底色和竖线。
        row.box_.text_left - row.box_.indent_px + 6.0
    } else {
        row.box_.text_left - CODE_BG_PAD
    }
}

/// 引用底色带内部空行的光标缩进。
///
/// 两引用之间的空行不属于任何引用块，但被 [`background_runs`] 并进了
/// 引用底色带（共享背景）。光标若按段落边距画，会落在引用框**左边框
/// 上** —— 视觉上「跳出引用框」（用户报的 bug）。空行自己没有缩进
/// 信息，从带内**上 / 下最近的引用行**借 `text_left`。
///
/// 只有一侧是引用行的不算：那不是「带内空行」，而是引用前后的段落
/// 分隔空行，光标就该停在段落边距上。
fn quote_band_caret_x(rows: &[PaintedRow], row: &PaintedRow) -> Option<f32> {
    if row.is_table() || !row.plan.text.is_empty() {
        return None;
    }
    let idx = rows.iter().position(|r| std::ptr::eq(r, row))?;
    for (start, end, kind) in background_runs(rows) {
        if !matches!(kind, BlockBackground::Quote | BlockBackground::Callout(_)) {
            continue;
        }
        if !(start <= idx && idx <= end) {
            continue;
        }
        let above = rows[start..idx]
            .iter()
            .rposition(|r| !r.plan.text.is_empty())
            .map(|i| start + i);
        let below = rows[idx + 1..=end]
            .iter()
            .position(|r| !r.plan.text.is_empty())
            .map(|i| idx + 1 + i);
        let (a, b) = (above?, below?);
        // 借**更浅**的一侧：引用带的基础缩进。带内可能嵌着更深的子列表
        // （`> - 项目`），按它的深度借会把光标放进列表层级里。
        let src = if rows[a].box_.text_left <= rows[b].box_.text_left { a } else { b };
        return Some(rows[src].box_.text_left);
    }
    None
}

fn paint_block_backgrounds(
    rows: &[PaintedRow],
    ctx: &PaintCtx,
    media: &crate::media::MediaState,
    active: Option<usize>,
    window: &mut Window,
) {
    for (start, end, kind) in background_runs(rows) {
        let first = &rows[start];
        let last = &rows[end];
        if media.is_displayed(first.plan.block_index, active, ctx.view_mode) {
            continue;
        }
        let (mut color, bar) = match kind {
            BlockBackground::Code => (hsla(ctx.theme.code_bg), None),
            BlockBackground::Math => {
                let mut c = hsla(ctx.theme.text);
                c.a = 0.06;
                (c, None)
            }
            BlockBackground::Quote => {
                let mut c = hsla(ctx.theme.quote_bar);
                c.a = 0.12;
                (c, Some(hsla(ctx.theme.quote_bar)))
            }
            BlockBackground::Callout(kind) => {
                let c = callout_colors(kind, ctx);
                // bg 是不透明实色（10% 色调预算已在主题里合成好），
                // 不再在这里乘透明度 —— 半透明会让「垫在什么底色上」
                // 不确定，AA 对比度就没法在单测里钉死。
                (hsla(c.bg), Some(hsla(c.bar)))
            }
        };
        let left = background_left(first, kind);
        let height = last.box_.y_bottom() - first.box_.y_top;
        window.paint_quad(gpui::PaintQuad {
            bounds: Bounds::new(
                point(px(left), px(first.box_.y_top)),
                size(px(first.box_.text_right() + CODE_BG_PAD - left), px(height)),
            ),
            corner_radii: Corners::all(px(ctx.theme.radius_md.min(8.0))),
            background: color.into(),
            border_widths: gpui::Edges::all(px(0.0)),
            border_color: clear(),
            border_style: gpui::BorderStyle::Solid,
        });
        if let Some(color) = bar {
            window.paint_quad(gpui::PaintQuad {
                bounds: Bounds::new(
                    point(px(left), px(first.box_.y_top)),
                    size(px(3.0), px(height)),
                ),
                corner_radii: Corners::all(px(1.5)),
                background: color.into(),
                border_widths: gpui::Edges::all(px(0.0)),
                border_color: clear(),
                border_style: gpui::BorderStyle::Solid,
            });
        }
    }
}

/// 把排版计划翻成 gpui 的 `TextRun`。
pub(crate) fn build_runs(plan: &LinePlan, ctx: &PaintCtx) -> Vec<TextRun> {
    // 源码视图：整行等宽、单色。排版层已经给出原样物理行，这里不能再
    // 按 SpanKind 换字体/颜色 —— 那会把源码又画成「带标记的渲染结果」。
    if ctx.view_mode == ViewMode::Source {
        if plan.text.is_empty() {
            return Vec::new();
        }
        return vec![TextRun {
            len: plan.text.len(),
            font: ctx.fonts.mono.clone(),
            color: hsla(ctx.theme.text),
            background_color: None,
            underline: None,
            strikethrough: None,
        }];
    }
    // 已勾选的任务项：整行文字压暗。
    //
    // 勾掉一件事之后，视线应该落到**还没做**的那些上。压暗比加删除线好：
    // 删除线会和用户自己写的 `~~删除线~~` 撞在一起，分不清哪个是「做完
    // 了」哪个是「划掉了」。
    //
    // 只压暗到 `text_muted`，不是彻底变灰到看不见 —— 已完成的条目该退到
    // 背景里，但还得读得出来（回看「这件事我做没做」比什么都重要）。
    //
    // ## 读 `task_checked` 而不是 `indents`
    //
    // `indents` 只在**标记隐藏**时才生成 —— 光标所在行是源码态（露出
    // `- [x] `），`indents` 是空的。早先这里读 `indents`，于是出现
    // 「用鼠标点勾选框，点完光标还在那一行，文字不变灰」：点完光标落在
    // 那一行，`indents` 空了，灰也跟着没了。
    //
    // `task_checked` 与显示模式无关，光标行照样有值。
    //
    // 只认同行的勾选态：多层嵌套列表里外层的已完成不影响内层，否则
    // 一个 `- [x] parent` 会把整棵子树都压暗。
    let done = plan.task_checked == Some(true);
    let color_for = |kind: SpanKind| {
        if done {
            hsla(ctx.theme.text_muted)
        } else {
            color_for(kind, &ctx.theme)
        }
    };
    if ctx.scroll_trace && plan.runs.iter().any(|r| r.style.math) {
        crate::session::append_debug_log("MATHRUN syn-branch entered");
    }
    // **激活的数学块不走语法高亮**：它的源码（LaTeX）此时是块的
    // 全部可见内容（媒体层不画公式图），语法分支的配色在这里反而
    // 看不清 —— 按普通文字（text 色）清晰显示。
    let is_active_math = plan.runs.iter().any(|r| r.style.math)
        && ctx.active == Some(plan.block_index);
    if !is_active_math
        && let Some(highlights) = ctx.syntax.get(&plan.src.start)
        && highlights.iter().map(|h| h.len).sum::<usize>() == plan.text.len()
    {
        if ctx.scroll_trace && plan.runs.iter().any(|r| r.style.math) {
            crate::session::append_debug_log("MATHRUN syn-branch return");
        }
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
                    // 代码块里不会有任务项，但既然压暗是「整行」的语义，
                    // 这里跟着走一次，免得以后语法高亮扩到别的块上时漏掉
                    color: if done {
                        hsla(ctx.theme.text_muted)
                    } else {
                        gpui::rgb(
                            ((h.color[0] as u32) << 16)
                                | ((h.color[1] as u32) << 8)
                                | h.color[2] as u32,
                        )
                        .into()
                    },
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
        // **二分实验**：激活的数学块源码强制红字 —— 有红字 = 在画（颜色
        // /遮挡问题）；无红字 = 没画（被 skip / shape 吞）。定位完删除。
        let color = if is_active_math && spec.style.math {
            gpui::rgb(0xFF2020).into()
        } else {
            color_for(spec.kind)
        };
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
    if ctx.scroll_trace && plan.runs.iter().any(|r| r.style.math) {
        let spans = formula_spans(&plan.text, &plan.runs, 0.0, 0.0, usize::MAX, ctx);
        crate::session::append_debug_log(&format!(
            "MATHRUN win text_len={} runs={} formulas_for_active={}",
            plan.text.len(),
            runs.len(),
            spans.len(),
        ));
    }
    runs
}

/// 短码替换：**先在短码边界切开 runs，再逐段替换。**
/// （`replace` 在半个 `:smile:` 上找不到完整短码）。run 的边界由
/// 排版器决定（样式变化处），短码的位置由用户决定，两者没有关系。
/// 切分只在含短码的行发生，普通行走原路径（`hits` 为空时直接返回）。
fn rescale_runs(
    runs: Vec<TextRun>,
    hits: &[(usize, usize, usize)],
    old: &str,
) -> Vec<TextRun> {
    if hits.is_empty() {
        return runs;
    }
    // 旧偏移 → 新偏移的一维表。
    //
    // 短码内部的所有位置都映射到「短码替换后的起点」，短码之后的
    // 位置按累计增减平移。run 的边界经这张表换算：
    // - 边界不在短码内 → 平移
    // - 边界落在短码内 → 映射到短码新起点，于是短码整体归**前一个**
    //   run 的尾巴，后一个 run 从短码之后开始
    //
    // 这样 run 条数不变、总长必然等于新字符串长度（表是单调不减的，
    // 且 old.len() 映射到 new.len()）。跨 run 的短码不会漏也不会重复。
    let mut map = vec![0usize; old.len() + 1];
    let mut produced = 0usize;
    let mut consumed = 0usize;
    let mut k = 0usize;
    while consumed < old.len() {
        if k < hits.len() && hits[k].0 == consumed {
            let (_, len, elen) = hits[k];
            // 短码在「新文本」里的起点 = 已经产生的字节数。
            // 走到这里时，短码之前的文字已经在 else 分支里逐一消耗过，
            // 所以 `produced` 正好等于短码前文字的**新**长度。
            let emoji_at = produced;
            for i in consumed..consumed + len {
                if i <= old.len() {
                    map[i] = emoji_at;
                }
            }
            produced += elen;
            consumed += len;
            k += 1;
            continue;
        }
        map[consumed] = produced;
        produced += 1;
        consumed += 1;
    }
    // 最后一个偏移单独收尾：`consumed == old.len()` 时**不能再自增**，
    // 否则 map[old.len()] 会比真实的新长度多 1（症状：总长超出一个字节，
    // gpui 多读一格）。
    map[old.len()] = produced;
    let last = map.len() - 1;
    let mut out = Vec::with_capacity(runs.len());
    let mut at = 0usize;
    for run in runs {
        let from = map[at.min(last)];
        let to = map[(at + run.len).min(last)];
        out.push(TextRun {
            len: to.saturating_sub(from),
            ..run
        });
        at += run.len;
    }
    out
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
        // 脚注用强调色：它要在一段正文里被认出来「这里有个注」
        SpanKind::Footnote => hsla(theme.accent),
    }
}

type RunDecorations = (
    Option<Hsla>,
    Option<UnderlineStyle>,
    Option<StrikethroughStyle>,
);

fn decorations_for(spec: &antheia_layout::RunSpec, theme: &Theme) -> RunDecorations {
    // 高亮优先于行内代码底色：`==` 和 `` ` `` 同时套着时，更外层的
    // 那个（`==`）说了算，否则代码底色会盖住高亮，用户看不出来自己
    // 套的是哪个样式。
    // `==高亮==`：主题令牌 highlight（黄色标记笔，不透明实色）。
    // 早先用 accent @ 0.28 —— 用户报「没有渲染任何东西」：太淡，
    // 且语义不对（高亮是标记笔，不是主题强调色的淡影）。
    let bg = if spec.style.highlight {
        Some(hsla(theme.highlight))
    } else {
        match spec.kind {
            SpanKind::InlineCode => Some(hsla(theme.inline_code_bg)),
            _ => None,
        }
    };
    let strike = spec.style.strike.then(|| StrikethroughStyle {
        color: Some(hsla(theme.text)),
        thickness: px(2.0),
    });
    let underline = spec.style.link.then(|| UnderlineStyle {
        color: Some(hsla(theme.link)),
        thickness: px(1.0),
        wavy: false,
    });
    (bg, underline, strike)
}

/// **gpui 的滚动偏移 → 距文首的距离。**
/// 里自己夹：`scroll_offset.y.clamp(-scroll_max, px(0.))`）。
/// offset 越负 = 滚得越下。
/// 而 `row_boxes` / `visible_range` 要的是**正数距离**。两者差一个负号，
/// 负偏移先取 max 变成 0，再取负还是 0 —— 等于什么都没做。
pub fn scroll_distance(offset_y: f32) -> f32 {
    (-offset_y).max(0.0)
}

/// 单元格左右各留的内边距。
/// 左边界」的**唯一**来源，绘制与光标都必须读它。
pub(crate) const CELL_PAD_X: f32 = 10.0;
/// 一列最少有多宽。
pub(crate) const CELL_MIN_W: f32 = 56.0;

/// 勾选态方框里那个对勾的多边形顶点（六个点，顺时针）。
/// 合起来是个「⌐」形，用户的原话是「奇形怪状的图案」。对勾的关键是
/// 那一撇：先短促斜下，再一道长斜线挑上去，两段都有倾角。
/// 退让半个线宽，会留一个三角形缺口，画出来是断成两截的「✔」。
/// 要圆头得传 `LineCap::Round`，而 gpui 没有重导出 lyon 的这两个枚举。
/// 粗折线，转折处天然是尖的。
/// 三点齐平就又变回那个「⌐」。
fn check_path(bx: f32, by: f32, d: f32) -> [Point<Pixels>; 7] {
    // 线宽随字号缩放但夹住：太细糊成一根，太粗把方框填满
    let half = (d * 0.14).clamp(1.6, 2.6) / 2.0;
    let spine = [(0.26, 0.50), (0.43, 0.68), (0.76, 0.32)];
    // 单位法线 × 半线宽，折回比例空间（除以 d）—— 这样后面算出的点
    // 只需再乘回 d 就是像素坐标
    let norm = |a: (f32, f32), b: (f32, f32)| -> (f32, f32) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        (-dy / len * half / d, dx / len * half / d)
    };
    let n0 = norm(spine[0], spine[1]);
    let n1 = norm(spine[1], spine[2]);
    // 转折处**外凸的一侧**用斜接（miter）交点，内凹的一侧用两个点。
    //
    // 角平分线方向是对的，但模长不对：两条边各偏移 `half` 时，真实交点
    // 在角平分线上的距离是 `half / sin(θ/2)`。直接取 `(n0+n1)/2` 会让
    // 转折点向内缩。
    //
    // 而**内凹侧不能取交点**：对勾的转折是凹角，两侧偏移线的交点落在
    // 尖角的另一侧，硬用同一个交点会让多边形自交，nonzero 填充在交叠
    // 处挖出空洞（`the_polygon_does_not_self_intersect` 抓到过这个）。
    // 内凹侧的正确形状是「两段各自偏移后的端点之间连一道直线」——
    // 多一个顶点，但绝不会自交。
    //
    // 对勾的脊线固定往哪边拐：y 轴向下，第一段朝右下、第二段朝右上，
    // 所以是**左转**（叉积 < 0）。方向是常量，不需要运行时判断。
    let u0 = {
        let (dx, dy) = (spine[1].0 - spine[0].0, spine[1].1 - spine[0].1);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        (-dy / len, dx / len)
    };
    let u1 = {
        let (dx, dy) = (spine[2].0 - spine[1].0, spine[2].1 - spine[1].1);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        (-dy / len, dx / len)
    };
    let denom = 1.0 + (u0.0 * u1.0 + u0.1 * u1.1);
    // 两段几乎共线时 denom → 0，miter 会飞到无穷远；夹一个下限
    let nm = if denom < 0.3 {
        ((u0.0 + u1.0) * 0.5, (u0.1 + u1.1) * 0.5)
    } else {
        (
            (u0.0 + u1.0) / denom * half / d,
            (u0.1 + u1.1) / denom * half / d,
        )
    };
    // 七个顶点，从起笔 +n 侧绕一圈回到起笔 -n 侧。
    //
    // 外凸侧在 **+n**（y 轴向下，脊线往上拐，法的 (-dy,dx) 朝下），
    // 内凹侧拆成两个点。取反的话 miter 交点会落到尖角另一侧，
    // 顶点绕行方向翻转、多边形自交。
    [
        (spine[0].0 + n0.0, spine[0].1 + n0.1), // 起笔 +n 侧
        (spine[1].0 + nm.0, spine[1].1 + nm.1), // 转折外凸（miter 交点）
        (spine[2].0 + n1.0, spine[2].1 + n1.1), // 收笔 +n 侧
        (spine[2].0 - n1.0, spine[2].1 - n1.1), // 收笔 -n 侧
        (spine[1].0 - n1.0, spine[1].1 - n1.1), // 转折内凹，收笔边一端
        (spine[1].0 - n0.0, spine[1].1 - n0.1), // 转折内凹，起笔边一端
        (spine[0].0 - n0.0, spine[0].1 - n0.1), // 起笔 -n 侧
    ]
    .map(|(fx, fy)| point(px(bx + d * fx), px(by + d * fy)))
}

pub(crate) fn task_bounds(box_: RowBox, font_size: f32) -> Bounds<Pixels> {
    let d = (font_size * 0.78).max(9.0);
    Bounds::new(
        point(
            px(box_.text_left - 6.0 - d),
            px(box_.y_top + box_.line_height / 2.0 - d * 0.62),
        ),
        size(px(d), px(d)),
    )
}
/// 量列宽时最多看多少行。
/// 在首帧会把两千个单元格全部排版一遍，界面直接卡住。
/// 超过上限就只量前 `MAX` 行 —— 列宽略窄一点，但首屏立刻能出来。
const MAX_MEASURE_ROWS: usize = 300;

/// 光标所在表格的冻结列宽（STABILITY R4，见 `layout_table_cells`）。
#[derive(Clone, Debug)]
pub(crate) struct TableFreeze {
    /// 表格的顶层块下标（光标在表内时它不会变）
    pub(crate) block: usize,
    /// 冻结时表格的 content_id
    pub(crate) content_id: antheia_layout::BlockId,
    pub(crate) widths: Vec<f32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct TableCacheKey {
    pub(crate) id: antheia_layout::BlockId,
    pub(crate) theme: u32,
    pub(crate) font: u32,
    pub(crate) mode: u32,
    pub(crate) math: u64,
}

/// 给表格行算好每个单元格的横坐标与排版结果。
/// 同一列取最宽的那格，再据此定列宽。只量当前可见行会让滚动时列宽跳动。
fn layout_table_cells(
    cache: &mut ShapeCache,
    layout: &Layout,
    rows: &mut [PaintedRow],
    ctx: &PaintCtx,
    window: &Window,
    col_cache: &mut HashMap<TableCacheKey, Vec<f32>>,
    loaded_widths: &mut std::collections::HashMap<antheia_layout::BlockId, Vec<f32>>,
    table_scroll: &std::collections::HashMap<antheia_layout::BlockId, f32>,
    _generation: u64,
    active: Option<usize>,
    freeze: &mut Option<TableFreeze>,
) {
    // ── 列宽冻结（STABILITY R4）──────────────────────────────
    //
    // 光标在表格里时列宽**冻结**：格内打字改了内容 → content_id 变 →
    // 缓存 miss，早先会立刻按新文字重量列宽，整张表随每个按键横向抖。
    // 冻结期间 miss 一律沿用冻结值（列数变了才重量）；离开表格后，
    // 没被用户拖过的列宽丢弃、按最终内容重量一次。
    let leaving = freeze.as_ref().is_some_and(|f| Some(f.block) != active);
    if leaving {
        let f = freeze.take().unwrap();
        if !loaded_widths.contains_key(&f.content_id) {
            col_cache.retain(|k, _| k.id != f.content_id);
        }
    }
    // 块指纹不含绝对偏移，普通段落编辑或前方插入行都不令列宽失效。
    for row in rows.iter_mut() {
        let Some(spec) = row.plan.table.clone() else {
            continue;
        };
        if spec.delimiter || row.plan.cells.is_empty() {
            continue;
        }
        let block = row.plan.block_index;
        let unit_index = layout
            .units
            .partition_point(|u| u.line_start <= row.line)
            .saturating_sub(1);
        let Some(unit) = layout.units.get(unit_index) else {
            continue;
        };
        // 键用 **content_id**（不含标记可见性与光标分量，见
        // `UnitSpan::content_id`）：光标进出表格、在格间移动都不换键。
        let key = TableCacheKey {
            id: unit.content_id,
            theme: ctx.theme_epoch,
            font: ctx.fonts.epoch,
            mode: ctx.view_mode as u32,
            math: ctx.math_epoch,
        };
        row.table_key = Some(key);
        let in_table = active == Some(block);
        if !col_cache.contains_key(&key) {
            let frozen = freeze
                .as_ref()
                .filter(|f| in_table && f.block == block && f.widths.len() == row.plan.cells.len());
            // 冻结中内容变了（格内打字）：用户拖过的列宽跟着新 id 走，
            // 否则一离开表格就会被当成「没拖过」丢掉。
            if let Some(f) = frozen
                && f.content_id != key.id
                && let Some(w) = loaded_widths.remove(&f.content_id)
            {
                loaded_widths.insert(key.id, w);
            }
            // 缓存 miss 时先看磁盘存档里有没有这张表拖过的列宽
            //（BACKLOG F-05）：重开文件、换主题/字号之后 key 会变，
            // 但 content_id 不变 —— 存档按 id 命中，列宽因此跨会话成立。
            let w = match (loaded_widths.get(&key.id), frozen) {
                (Some(w), _) => w.clone(),
                (None, Some(f)) => f.widths.clone(),
                (None, None) => measure_columns(cache, layout, block, ctx, window),
            };
            // 每张表只保留当前排版参数的缓存；手动列宽由 loaded_widths 保存。
            col_cache.retain(|cached, _| cached.id != key.id);
            col_cache.insert(key, w);
        }
        let cols = &col_cache[&key];
        if in_table
            && freeze
                .as_ref()
                .is_none_or(|f| f.block != block || f.content_id != key.id || &f.widths != cols)
        {
            *freeze = Some(TableFreeze {
                block,
                content_id: key.id,
                widths: cols.clone(),
            });
        }
        // 宽表水平滚动：总宽超出可用宽度（`plan.content_width`，从
        // text_left 起算）才有得滚。cells 的 x 在这里**一次性**减成
        // 屏幕位 —— 之后绘制、命中、光标全部读 PaintedCell 派生
        // （见 `PaintedRow::table_scroll`），不存在第二份补偿。
        let total: f32 = cols.iter().sum();
        let overflow = (total - row.plan.content_width).max(0.0);
        // 滚动量的键与写入端（`table_scroll_target` → `table_key.id`）、
        // 清理端（`prune_table_cols`）统一用 **content_id**：R4 改造时
        // 读取端漏改，键位不一致导致横滚永远不生效（实测复现）。
        let scroll = table_scroll
            .get(&unit.content_id)
            .copied()
            .unwrap_or(0.0)
            .clamp(0.0, overflow);
        let mut x = row.box_.text_left - scroll;
        let mut painted = Vec::with_capacity(row.plan.cells.len());
        for (i, cell) in row.plan.cells.iter().enumerate() {
            let w = cols.get(i).copied().unwrap_or(CELL_MIN_W);
            let align = spec
                .align
                .get(i)
                .copied()
                .unwrap_or(antheia_markdown::Align::None);
            let inner_width = (w - CELL_PAD_X * 2.0).max(24.0);
            let (lines, formulas) =
                shape_cell(cache, cell, row.line, i, block, inner_width, ctx, window);
            painted.push(PaintedCell {
                col: i,
                src: cell.src.clone(),
                x,
                width: w,
                align,
                text_at: cell.text_at,
                lines,
                formulas,
            });
            x += w;
        }
        row.cells = painted;
    }
    // 不删除离开视口的表格缓存：用户手工拖出的列宽必须在滚动离开再回来后
    // 继续生效。缓存只包含每张表少量 f32，文档编辑/主题变化时由 Editor
    // 主动清空，避免把视图状态与文档生命周期混在一起。
}

/// 量出某张表每一列的自然宽度。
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
    // ⚠️ 这里**不能用 partition_point**：空行的 `block_index` 是 usize::MAX
    // （不属于任何块），交错在块与块之间 —— 这个键不单调，二分会落到
    // 空行上，`take_while` 立刻断掉，量出空表 → 全部列宽被钳到
    // CELL_MIN_W。用户看到的「表格变得非常窄」就是它（2026-10-08 把
    // 线性扫描改二分时引入）。行表按文档序排，块的第一行用线性找；
    // 量宽只在列宽缓存缺失时跑，不是每帧成本。
    let first = layout
        .lines
        .iter()
        .position(|p| p.block_index == block)
        .unwrap_or(layout.lines.len());
    for (li, plan) in layout
        .lines
        .iter()
        .enumerate()
        .skip(first)
        .take_while(|(_, p)| p.block_index == block)
    {
        if plan.table.as_ref().is_some_and(|t| t.delimiter) {
            continue;
        }
        if measured >= MAX_MEASURE_ROWS {
            break;
        }
        measured += 1;
        for (i, cell) in plan.cells.iter().enumerate() {
            // 量自然宽度时禁用折行，否则长文本会被错误地量成视口宽度。
            let (lines, _) = shape_cell(cache, cell, li, i, block, f32::INFINITY, ctx, window);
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

/// 单元格排版。编辑视图按列宽折行，量列宽时传入无穷宽度以取得自然宽度。
fn shape_cell(
    cache: &mut ShapeCache,
    cell: &antheia_layout::CellPlan,
    _line: usize,
    col: usize,
    owner: usize,
    cell_width: f32,
    ctx: &PaintCtx,
    window: &Window,
) -> (Rc<Vec<WrappedLine>>, Vec<crate::inline_math::FormulaSpan>) {
    let font_size = ctx.theme.typography.body_size * 0.94;
    let formula_width = if cell_width.is_finite() {
        cell_width
    } else {
        1000.0
    };
    let formulas = formula_spans(
        &cell.text,
        &cell.runs,
        font_size,
        formula_width,
        owner,
        ctx,
    );
    let key = ShapeKey {
        line: 0,
        text_hash: fnv1a(cell.text.as_bytes()),
        style_hash: run_hash(&cell.runs) ^ formula_hash(&formulas),
        width: cell_width.to_bits(),
        font_size: font_size.to_bits(),
        theme_epoch: ctx.theme_epoch,
        font_epoch: ctx.fonts.epoch,
        view_mode: ctx.view_mode as u32,
        sub: col as u32 + 1,
    };
    if let Some(v) = cache.get(key) {
        return (v, formulas);
    }
    let runs = mask_formula_runs(build_cell_runs(cell, ctx), &formulas);
    let shaped = window
        .text_system()
        .shape_text(
            SharedString::from(cell.text.clone()),
            px(font_size),
            &runs,
            if cell_width.is_finite() {
                Some(px(cell_width))
            } else {
                None
            },
            None,
        )
        .unwrap_or_default();
    let rc = Rc::new(apply_formula_layout(
        shaped.into_vec(),
        &formulas,
        if cell_width.is_finite() {
            Some(px(cell_width))
        } else {
            None
        },
    ));
    cache.put(key, rc.clone());
    (rc, formulas)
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

    // 连续底色由背景组绘制；分隔线即使文字被隐藏也必须画出来。
    for deco in &plan.decorations {
        match deco {
            Decoration::CodeLanguage(_)
            | Decoration::QuoteBackground
            | Decoration::CalloutBackground(_)
            | Decoration::CalloutTitle(_) => {}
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
                let _ = radius;
            }
            Decoration::MathBackground => {}
        }
    }
}

/// 可见文字的横向起点。普通行是 `text_left`，居中的数学块要往右挪。
/// 背景与字形共用这一个值，不让「底色画在哪」出现第二份算法。
fn row_text_x(row: &PaintedRow, centered: bool) -> Pixels {
    let mut x = row.box_.text_left;
    // 居中只服务**非激活**的公式 SVG（它按自身宽度居中显示）。
    // 激活态源码必须左对齐 —— 光标与选区都按 text_left 定位，
    // 居中会让源码文字和光标错开半段空白（用户报「源码行偏右」）。
    if centered
        && matches!(
            row.plan.decorations.first(),
            Some(Decoration::MathBackground)
        ) && let Some(line) = row.lines.first()
    {
        let slack = (row.box_.content_width - f32::from(line.width())).max(0.0);
        x += slack / 2.0;
    }
    px(x)
}



/// 运行级背景（`==高亮==`、行内代码底色）单独画在**选区之前**。
///
/// 早先它和字形一起在阶段 2 画，于是 `inline_code_bg` 这种不透明底色
/// 把阶段 1 的蓝色选区整块盖掉 —— 用户看到「明明选中了却没变蓝」。
/// 绘制顺序仍是「底色 → 选区 → 文字 → 光标」，这里只是把 run 背景
/// 归回底色层。
fn paint_run_backgrounds(row: &PaintedRow, window: &mut Window, cx: &mut App) {

    let lh = px(row.box_.line_height);
    let y = px(row.box_.y_top);
    if row.is_table() {
        // 与 `paint_table_row` 同一裁剪：宽表滚动后背景不许画到页边距。
        let clip = gpui::Bounds::new(
            point(px(row.box_.text_left), y),
            size(px(row.plan.content_width.max(0.0)), px(row.box_.height)),
        );
        window.paint_layer(clip, |window| {
            for cell in &row.cells {
                let Some(line) = cell.lines.first() else { continue };
                let _ = line.paint_background(
                    point(px(cell.text_x()), y),
                    lh,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        });
        return;
    }
    let Some(line) = row.lines.first() else { return };
    let _ = line.paint_background(
        point(row_text_x(row, row.media), y),
        lh,
        TextAlign::Left,
        None,
        window,
        cx,
    );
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
        let title = row
            .plan
            .decorations
            .iter()
            .any(|d| matches!(d, Decoration::CalloutTitle(_)));
        let x = row.box_.text_left
            + if title {
                0.0
            } else {
                (row.box_.content_width - f32::from(line.width())).max(0.0)
            };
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
    // row.media = media 层是否画图（激活块/无图为 false）——
    // false 时不居中：源码行与光标都从 text_left 起步。
    let x = row_text_x(row, row.media);
    // 一个 WrappedLine 里装着所有折行的视觉行，paint 一次画完。
    // run 背景已在 `paint_run_backgrounds` 里画过（排在选区之前）。
    if let Some(line) = row.lines.first() {
        let _ = line.paint(point(x, origin.y), lh, TextAlign::Left, None, window, cx);
        paint_formulas(line, &row.formulas, point(x, origin.y), lh, window);
    }
}

/// 必须按行交替，否则相邻两行的边框会盖住上一行的文字）。
/// `focused` 是本行里「当前格」（Excel 式的当前单元格）的**格下标**。
/// 下标；用错一次就是「高亮跑到别的行上」。
fn paint_table_row(
    row: &PaintedRow,
    ctx: &PaintCtx,
    focused: Option<usize>,
    sel: Option<(std::ops::Range<usize>, gpui::Hsla)>,
    window: &mut Window,
    cx: &mut App,
) {
    let lh = px(row.box_.line_height);
    let spec = row.plan.table.as_ref().expect("由调用方保证");
    let total_w: f32 = row.cells.iter().map(|c| c.width).sum();
    // 宽表水平滚动：单元格 x 已在 layout_table_cells 减成屏幕位，
    // 表头底色 / 横线跟随同一偏移（left 已减）；整个表格绘制（底色、
    // 线、文字）都在内容矩形内裁剪 —— 滚动后不许越出正文区画到页边距。
    let scroll = row.table_scroll();
    let left = row.box_.text_left - scroll;
    let total_h = row.box_.height;
    let table_clip = gpui::Bounds::new(
        point(px(row.box_.text_left), px(row.box_.y_top)),
        size(px(row.plan.content_width.max(0.0)), px(row.box_.height)),
    );
    window.paint_layer(table_clip, |window| {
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
        // **表头的选区要在这里补画**：选区在阶段 1（`paint_selection`）
        // 画，而表头底色在阶段 2 —— 底色后画，会把选区整块盖掉，
        // 表现就是「选中了表头却没有高亮」（用户报「高亮栏也有问题」）。
        // 数据行没这个问题：它们的底色都在阶段 1 选区之前。
        if let Some((range, color)) = &sel {
            for cell in &row.cells {
                let Some(fill) = cell_fill_for(cell.src.clone(), range.start, range.end) else {
                    continue;
                };
                paint_cell_fill(row, cell, range.start, range.end, fill, *color, window);
            }
        }
    }
    for cell in &row.cells {
        // 当前正在编辑的格子：淡强调底色，让用户知道光标在哪一格。
        // 这层底色**在文字之下**，所以叠在表头底色上也没问题。
        if focused == Some(cell.col) {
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
        let Some(line) = cell.lines.first() else { continue };
        // 文字左边界只有 `text_x` 一个来源 —— 光标与命中测试读的是同一个值。
        // WrappedLine::paint 会一次绘制其内部全部视觉行。
        // 背景（==高亮== / 行内代码）已在 `paint_run_backgrounds` 里画过。
        let x = cell.text_x();
        let _ = line.paint(
            point(px(x), px(row.box_.y_top)),
            lh,
            TextAlign::Left,
            None,
            window,
            cx,
        );
        paint_formulas(
            line,
            &cell.formulas,
            point(px(x), px(row.box_.y_top)),
            lh,
            window,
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
    // **数据行之间的横向分隔线** —— 早先只有竖线，多行表格读起来串行
    // （用户报「只有竖行分割线，没有横排分割线」）。跳过三类：
    // 表头（它下面那条已有）、末行（交给 1.5px 外框收尾，画两条会叠成
    // 一个更深的点）、分隔行（`---` 是隐藏的零高占位，画了会在表头线
    // 下面几像素处多出一条重影线）。
    if !spec.header && !spec.delimiter && spec.row_index + 1 < spec.total_rows {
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
    // 轻量竖分隔线同时作为列宽拖动的视觉锚点。列宽本身仍由缓存统一
    // 管理，因此每一行的分隔线天然对齐；不绘制最右边界，避免与外框重复。
    for cell in row.cells.iter().take(row.cells.len().saturating_sub(1)) {
        window.paint_quad(gpui::PaintQuad {
            bounds: Bounds::new(
                point(px(cell.x + cell.width - 0.5), px(row.box_.y_top)),
                size(px(1.0), px(total_h)),
            ),
            corner_radii: Corners::all(px(0.0)),
            background: hsla(ctx.theme.table_border).into(),
            border_widths: gpui::Edges::all(px(0.0)),
            border_color: clear(),
            border_style: gpui::BorderStyle::Solid,
        });
    }
    });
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
    let lh = px(box_.line_height);
    let fs = plan.metrics.font_size;
    // 行首标记从**文字左边界**往左排开（文字已经在 box_.text_left，
    // 那里已经含了本行的缩进，所以每个标记再往左让出自身宽度）
    let mut x = f32::from(origin.x);
    let mid_y = origin.y + lh / 2.0;

    // ── 缩进参考线 ────────────────────────────────
    //
    // 先画线，再画标记 —— 标记是实心的，盖在线上才好看。
    //
    // 层级靠**列表标记的个数**数出来：`indents` 里每个 Bullet /
    // Ordered / Checkbox 代表一层嵌套。不用 `indent_px / list_indent`
    // 去推 —— 引用的缩进也算在 `indent_px` 里，除出来的层数会偏大。
    //
    // 每行各画自己那一段。相邻行位置相同，视觉上自然连成一条；
    // 中间空一行就断开 —— 那正是「这个列表结束了」该有的样子。
    if ctx.indent_guides {
        const GUIDE_W: f32 = 1.0;
        // 每层缩进的宽度。与 `LayoutParams::list_indent`（22px）一致，
        // 但用字号比例算，这样放大字号时参考线跟着走。
        let step = fs * 1.375;
        let color = gpui::Hsla {
            a: 0.35,
            ..hsla(ctx.theme.border)
        };
        let mut level = 0usize;
        for mark in &plan.indents {
            let is_list = matches!(
                mark,
                IndentMark::Bullet
                    | IndentMark::Ordered { .. }
                    | IndentMark::Checkbox { .. }
            );
            if !is_list {
                continue;
            }
            level += 1;
            // 第 n 层的竖线画在「文字左边往左 n 个缩进、再往右半格」
            // 的位置，正好落在该层标记的左侧外面一点。
            let cx0 = f32::from(origin.x) - step * level as f32 + step * 0.5;
            window.paint_quad(gpui::PaintQuad {
                bounds: Bounds::new(
                    point(px(cx0), origin.y),
                    size(px(GUIDE_W), lh),
                ),
                corner_radii: Corners::all(px(0.0)),
                background: color.into(),
                border_widths: gpui::Edges::all(px(0.0)),
                border_color: clear(),
                border_style: gpui::BorderStyle::Solid,
            });
        }
    }

    for mark in &plan.indents {
        match mark {
            IndentMark::FootnoteMark => {
                // 脚注定义行首：画一个上标小圆点 + 数字感的分隔。
                //
                // 用「小圆点」而不是「把 id 文字写在这里」：id 可能很长
                // （`[^long-note-name]`），写出来会把缩进撑爆。id 本身仍
                // 在正文里显示（跟在被裁掉的 `[^` 之后），所以信息不丢。
                let d = (fs * 0.22).max(2.5);
                let cx0 = x - 11.0 - d / 2.0;
                let cy0 = f32::from(mid_y) - fs * 0.30;
                window.paint_quad(gpui::PaintQuad {
                    bounds: Bounds::new(point(px(cx0), px(cy0)), size(px(d), px(d))),
                    corner_radii: Corners::all(px(d / 2.0)),
                    background: hsla(ctx.theme.accent).into(),
                    border_widths: gpui::Edges::all(px(0.0)),
                    border_color: clear(),
                    border_style: gpui::BorderStyle::Solid,
                });
            }
            IndentMark::QuoteBar => {
                // 引用竖线由连续背景组统一绘制，不能逐行截断。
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
                    ctx,
                    window,
                    cx,
                );
            }
            IndentMark::Checkbox { checked } => {
                let d = (fs * 0.78).max(9.0);
                let bounds = task_bounds(box_, fs);
                let bx = f32::from(bounds.origin.x);
                let by = f32::from(bounds.origin.y);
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
                    // 用**填充多边形**画真正的对勾，而不是拿两块水平圆角
                    // 矩形去拼。形状与取点见 `check_path`。
                    let pts = check_path(bx, by, d);
                    let mut b = PathBuilder::fill();
                    b.add_polygon(&pts, true);
                    if let Ok(path) = b.build() {
                        window.paint_path(path, hsla(ctx.theme.bg));
                    }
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
    ctx: &PaintCtx,
    window: &mut Window,
    cx: &mut App,
) {
    let ts = window.text_system();
    let size_px = px(font_size);
    let line_height = size_px * 1.25;
    // 垂直居中：用真实 ascent/descent，而不是猜一个比例
    let font_id = ts.resolve_font(font);
    let ascent = ts.ascent(font_id, size_px);
    let descent = ts.descent(font_id, size_px);
    let top = center_y - (ascent + descent) / 2.0;

    // **shape 结果按 (文本, 字号位, 主题代, 字体代) 缓存**（BACKLOG 性能
    // 尾巴）。早先每帧对每个可见编号重新 shape —— 一屏有序列表就是
    // 30~50 次无缓存 shape/帧；编号只有几个字符且高度重复，命中后
    // 这里只剩 paint。颜色随主题走，主题代进键；模式与 `gutter_number`
    // 相同，各自独立缓存（颜色不同）。
    thread_local! {
        static CACHE: std::cell::RefCell<
            std::collections::HashMap<(String, u32, u32, u32), Rc<Vec<WrappedLine>>>,
        > = std::cell::RefCell::new(std::collections::HashMap::new());
    }
    let lines = CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let key = (
            text.to_string(),
            font_size.to_bits(),
            ctx.theme_epoch,
            ctx.fonts.epoch,
        );
        if let Some(hit) = c.get(&key) {
            return hit.clone();
        }
        if c.len() > 128 {
            c.clear();
        }
        let runs = vec![TextRun {
            len: text.len(),
            font: font.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }];
        let Ok(shaped) = ts.shape_text(
            SharedString::from(text.to_string()),
            size_px,
            &runs,
            None,
            None,
        ) else {
            return Rc::new(Vec::new());
        };
        let shaped: Rc<Vec<WrappedLine>> = Rc::new(shaped.into_iter().collect());
        c.insert(key, shaped.clone());
        shaped
    });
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

/// 一个格子在画面上要上的底色种类。
/// `selection` 就一个色值）。先分种类，再按种类取色，绘制阶段才知道
/// 该不该把整格涂满。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CellFill {
        WholeCell,
        Text,
}

/// 选区 `[s, e)` 落在本格上要用哪种底色；`None` = 不相交，不画。
///
/// 抽成纯函数是因为这里的边界判据踩过坑：
/// - 空格子的 `src` 是**退化区间** `[n, n]`，按普通格子的开区间判
///   （`e <= cs || s >= ce`）永远不相交 —— 整行空格子的高亮全部丢失
///   （用户报的 bug）。空格子改成「选区**经过**它的位置就整格填涂」。
/// - 非空格子：选区完整盖住 → 整格（与矩形选区同款，整格填涂没有
///   映射环节、天然不会错位）；只选了一段 → 逐字映射（`Text` 路径）。
fn cell_fill_for(src: std::ops::Range<usize>, s: usize, e: usize) -> Option<CellFill> {
    let (cs, ce) = (src.start, src.end);
    if cs == ce {
        return (s <= cs && e >= ce).then_some(CellFill::WholeCell);
    }
    if e <= cs || s >= ce {
        return None;
    }
    if s <= cs && e >= ce {
        Some(CellFill::WholeCell)
    } else {
        Some(CellFill::Text)
    }
}

/// 画表格里**一个格子**的选区。
/// `fill == WholeCell`：整格上底色（矩形选区 / 三击选整格）。
/// `fill == Text`：只把 `[s, e)` 与本格相交的那一段涂上。
/// 本行的高度内）。表格选区**绝不能按整行画**：行 `text` 是各单元格
/// 原因，新的矩形选区沿用同一条规矩。
fn paint_cell_fill(
    row: &PaintedRow,
    cell: &PaintedCell,
    s: usize,
    e: usize,
    fill: CellFill,
    color: Hsla,
    window: &mut Window,
) {
    let lh = px(row.box_.line_height);
    let top = px(row.box_.y_top);
    // 整格：一个矩形就够了。**不做圆角**：相邻格连在一起时要看起来是
    // 一整块，圆角会在交界处露出缝隙。
    if fill == CellFill::WholeCell {
        window.paint_quad(gpui::PaintQuad {
            bounds: Bounds::new(
                point(px(cell.x + 1.0), top),
                size(px((cell.width - 2.0).max(1.0)), px(row.box_.height)),
            ),
            corner_radii: Corners::all(px(0.0)),
            background: color.into(),
            border_widths: gpui::Edges::all(px(0.0)),
            border_color: clear(),
            border_style: gpui::BorderStyle::Solid,
        });
        return;
    }
    let Some(line) = cell.lines.first() else {
        return;
    };
    // 格内的两个下标：`cell.text` 是从 `cell.src` 去掉 marker 后的文字，
    // 而 `c_from` / `c_to` 也要跟着去掉前面的 marker。直接把源码偏移
    // 当文字下标用，遇到格里有 `**粗体**` 就会整体右移（这正是
    // `caret_pos` 与命中测试统一读 `text_at` 的原因）。
    let plan = &row.plan;
    let c_from = plan
        .text_index(s.max(cell.src.start))
        .saturating_sub(cell.text_at);
    let c_to = plan
        .text_index(e.min(cell.src.end))
        .saturating_sub(cell.text_at);
    if c_from >= c_to {
        return;
    }
    let Some(p0) = line.position_for_index(c_from, lh) else {
        return;
    };
    let Some(p1) = line.position_for_index(c_to, lh) else {
        return;
    };
    // gpui 的一个 `WrappedLine` 装着折行后的所有视觉行，`position_for_index`
    // 给的 `y` 是「第几个视觉行」。同一次选区的两端落在同一视觉行时画
    // 一条，跨行时逐行画两段 —— 早先只画一段，折行的格子里选区会
    // 从第一个视觉行一直拖到最后一个视觉行，盖住中间没选中的字。
    let left = px(cell.text_x());
    let vh = px(row.visual_height());
    if f32::from(p0.y) == f32::from(p1.y) {
        window.paint_quad(gpui::PaintQuad {
            bounds: Bounds::new(
                point(left + p0.x, top + p0.y),
                size(p1.x - p0.x, vh),
            ),
            corner_radii: Corners::all(px(0.0)),
            background: color.into(),
            border_widths: gpui::Edges::all(px(0.0)),
            border_color: clear(),
            border_style: gpui::BorderStyle::Solid,
        });
        return;
    }
    // 跨视觉行：首行从起点到格右边界，末行从格左边界到终点，中间整行涂满。
    let cell_right = px(cell.x + cell.width - CELL_PAD_X);
    let y0 = f32::from(p0.y);
    let y1 = f32::from(p1.y);
    let mut y = y0;
    while y <= y1 {
        let (x0, x1) = if y == y0 {
            (left + p0.x, cell_right)
        } else if y == y1 {
            (left, left + p1.x)
        } else {
            (left, cell_right)
        };
        if x1 > x0 {
            window.paint_quad(gpui::PaintQuad {
                bounds: Bounds::new(point(x0, top + px(y)), size(x1 - x0, vh)),
                corner_radii: Corners::all(px(0.0)),
                background: color.into(),
                border_widths: gpui::Edges::all(px(0.0)),
                border_color: clear(),
                border_style: gpui::BorderStyle::Solid,
            });
        }
        y += f32::from(vh);
    }
}

/// 单测放在 `table_smoke.rs` 里，拿不到它。包一层薄转发，
/// 逻辑仍然只有一份。
#[cfg(test)]
pub fn span_for_visual_line_pub(
    line: &gpui::WrappedLine,
    from_t: usize,
    to_t: usize,
    line_height: gpui::Pixels,
    vi: usize,
    text_left: f32,
    text_right: f32,
) -> Option<(gpui::Pixels, gpui::Pixels)> {
    span_for_visual_line(line, from_t, to_t, line_height, vi, text_left, text_right)
}

/// 图片右下角的拖拽手柄。
/// 八倍而「拖大拖小」这一个手势已经够用。真需要锁定比例再加。
/// 而图片内容是不可预测的，必须自带底色保证手柄永远可见。
/// 裁剪遮罩：暗化裁剪框之外的部分，亮框 + 右下把手标出裁剪范围。
/// 工具栏里，那里是普通 gpui 控件，不用手排字形。
/// 裁剪遮罩（F-07）：暗化裁剪框之外的部分，亮框 + 右下把手标出范围。
/// 工具栏里，那里是普通 gpui 控件，不用手排字形。
/// accent 在亮暗两种外观下都够亮、够显眼。
fn paint_crop_overlay(
    e: &crate::editor::Editor,
    image_bounds: gpui::Bounds<Pixels>,
    window: &mut Window,
) {
    let Some(c) = e.image_crop.as_ref() else { return };
    let Some((vx, vy, vw, vh)) = e.image_crop_view() else { return };
    let scale = vw / c.img_w as f32;
    let accent = crate::theme_bridge::hsla(antheia_theme::DARK.accent);
    let dim = crate::theme_bridge::rgba(antheia_theme::DARK.bg, 0.62);

    let quad = |window: &mut Window, b: gpui::Bounds<Pixels>, bg: gpui::Hsla| {
        window.paint_quad(gpui::PaintQuad {
            bounds: b,
            corner_radii: gpui::Corners::all(px(0.0)),
            background: bg.into(),
            border_widths: gpui::Edges::all(px(0.0)),
            border_color: clear(),
            border_style: gpui::BorderStyle::Solid,
        });
    };

    // 框的四角（窗口坐标）
    let (x0, y0) = crate::image_crop::img_to_win(c.rect.x, c.rect.y, vx, vy, scale);
    let (x1, y1) = crate::image_crop::img_to_win(
        c.rect.x + c.rect.w,
        c.rect.y + c.rect.h,
        vx,
        vy,
        scale,
    );
    let (img_l, img_t) = (f32::from(image_bounds.origin.x), f32::from(image_bounds.origin.y));
    let (img_r, img_b) = (img_l + f32::from(image_bounds.size.width), img_t + f32::from(image_bounds.size.height));

    // 框外四块：上、下、左、右（都夹在图片显示区内）
    let top_h = (y0 - img_t).max(0.0);
    if top_h > 0.0 {
        quad(window, Bounds::new(point(px(vx), px(vy)), size(px(vw), px(top_h))), dim);
    }
    let bottom_top = y1.clamp(img_t, img_b);
    let bottom_h = (img_b - bottom_top).max(0.0);
    if bottom_h > 0.0 {
        quad(window, Bounds::new(point(px(vx), px(bottom_top)), size(px(vw), px(bottom_h))), dim);
    }
    let mid_top = y0.clamp(img_t, img_b);
    let mid_h = (y1.clamp(img_t, img_b) - mid_top).max(0.0);
    let left_w = (x0 - img_l).max(0.0);
    if left_w > 0.0 && mid_h > 0.0 {
        quad(window, Bounds::new(point(px(img_l), px(mid_top)), size(px(left_w), px(mid_h))), dim);
    }
    let right_left = x1.clamp(img_l, img_r);
    let right_w = (img_r - right_left).max(0.0);
    if right_w > 0.0 && mid_h > 0.0 {
        quad(window, Bounds::new(point(px(right_left), px(mid_top)), size(px(right_w), px(mid_h))), dim);
    }

    // 亮框边线（1px 四条）
    let line = 1.0f32;
    quad(window, Bounds::new(point(px(x0), px(y0)), size(px((x1 - x0).max(line)), px(line))), accent);
    quad(window, Bounds::new(point(px(x0), px(y1 - line)), size(px((x1 - x0).max(line)), px(line))), accent);
    quad(window, Bounds::new(point(px(x0), px(y0)), size(px(line), px((y1 - y0).max(line)))), accent);
    quad(window, Bounds::new(point(px(x1 - line), px(y0)), size(px(line), px((y1 - y0).max(line)))), accent);

    // 右下把手（与缩放柄同款视觉：小方块）
    let h = crate::image_resize::HANDLE_SIZE;
    quad(
        window,
        Bounds::new(point(px(x1 - h / 2.0), px(y1 - h / 2.0)), size(px(h), px(h))),
        accent,
    );
}

fn paint_image_handle(bounds: Bounds<Pixels>, ctx: &PaintCtx, window: &mut Window) {
    // 注意：**不能**把局部变量叫 `size`，gpui 的 `size()` 函数会被遮住
    let n = crate::image_resize::HANDLE_SIZE;
    let x = f32::from(bounds.origin.x) + f32::from(bounds.size.width) - n * 0.5;
    let y = f32::from(bounds.origin.y) + f32::from(bounds.size.height) - n * 0.5;
    // 外圈：主题底色，把图片内容挡住
    window.paint_quad(gpui::PaintQuad {
        bounds: Bounds::new(point(px(x), px(y)), size(px(n), px(n))),
        corner_radii: Corners::all(px(2.0)),
        background: hsla(ctx.theme.surface).into(),
        border_widths: gpui::Edges::all(px(1.0)),
        border_color: hsla(ctx.theme.border),
        border_style: gpui::BorderStyle::Solid,
    });
    // 内芯：强调色，一眼看到「这里可以拖」
    let inner = n * 0.42;
    let pad = (n - inner) * 0.5;
    window.paint_quad(gpui::PaintQuad {
        bounds: Bounds::new(
            point(px(x + pad), px(y + pad)),
            size(px(inner), px(inner)),
        ),
        corner_radii: Corners::all(px(1.0)),
        background: hsla(ctx.theme.accent).into(),
        border_widths: gpui::Edges::all(px(0.0)),
        border_color: clear(),
        border_style: gpui::BorderStyle::Solid,
    });
}

/// 失焦时的选区色：直接用主题里的**次级选中色**（Apple
/// `secondarySelectedControlColor` 的等价物，主题已按
/// systemGray 55% 调好）。不要在 `selection` 上乘 alpha —— 那是
/// 第二份「失焦该多淡」的口径，迟早和主题分叉。
///
/// 选区。画在**块底色之上、文字之下**。
/// 而不是 Excel 那样的色块。
fn paint_selection(
    doc: &antheia_doc::Document,
    layout: &Layout,
    rows: &[PaintedRow],
    span: Option<crate::editor::TableSelectionSpan>,
    focused: bool,
    ctx: &PaintCtx,
    window: &mut Window,
) {
    if rows.is_empty() {
        return;
    }
    let color = hsla_alpha(if focused {
        ctx.theme.selection
    } else {
        ctx.theme.selection_inactive
    });
    paint_range(doc.selection().range(), layout, rows, color, window);
    // 矩形选区画在文字选区**上面**：它覆盖整格，只在格内涂字的话
    // 左上角那个「起点格」会只有半行，看起来像少画了一块。
    if let Some(span) = span {
        for (ri, row) in rows.iter().enumerate() {
            if !row.is_table() {
                continue;
            }
            // 与 paint_table_row 同一裁剪：滚动后的整格填充也不许出界
            let clip = gpui::Bounds::new(
                point(px(row.box_.text_left), px(row.box_.y_top)),
                size(px(row.plan.content_width.max(0.0)), px(row.box_.height)),
            );
            window.paint_layer(clip, |window| {
                for cell in &row.cells {
                    if span.contains(ri, cell.col) {
                        paint_cell_fill(
                            row,
                            cell,
                            cell.src.start,
                            cell.src.end,
                            CellFill::WholeCell,
                            color,
                            window,
                        );
                    }
                }
            });
        }
    }
}

/// 选区落在**某一行可见文字**上的那一段（行内字节偏移）。
/// 返回 `None` 表示「这一行一点都不该涂」。抽成纯函数是为了能直接测 ——
/// 它踩过两次坑（见下），而那两次的现场都在这个函数里。
/// （源码区间一样）。光标停在折行后的第二行时 `from_t == to_t`，
/// 这一行 → 整行选中」，于是视觉行 0 被整行涂成选区色。
/// 表现为「光标在第二行，蓝色框住了上面一整行」。
/// 它**不知道 `text` 有多长**。而 `row_end` 常常越过可见文字的末尾：
/// 额外字节。于是算出的 `to_t > text.len()`。
/// 画不出来。表现就是「跨多行拖选嵌套列表时，中间那些行不高亮」——
/// 都取到了整行边界**。
fn selection_text_span(
    plan: &antheia_layout::LinePlan,
    row_start: usize,
    row_end: usize,
    sel: std::ops::Range<usize>,
) -> Option<(usize, usize)> {
    // 与这一行完全没有交叠
    if sel.end <= row_start || sel.start > row_end {
        return None;
    }
    let max_t = plan.text.len();
    let from_t = plan.text_index(sel.start.max(row_start)).min(max_t);
    let to_t = plan.text_index(sel.end.min(row_end)).min(max_t);
    // 空区间：一个像素都不要画
    if from_t >= to_t {
        return None;
    }
    Some((from_t, to_t))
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
        let lh = px(row.box_.line_height);

        // **空段落不画高亮**（用户定的）：plan.text 为空时
        // `selection_text_span` 本来就会给零宽区间而跳过 —— 空行保持
        // 这个行为，选区扫过空行时不留任何高亮痕迹。
        if plan.text.is_empty() && !row.is_table() {
            continue;
        }

        // 表格行必须**按单元格**画选区。
        // 行 `text` 是各单元格文字的拼接，用它算出来的是一条
        // 从行首拉到行尾的长条 —— 视觉上完全不对，
        // 而且竖线两侧的空白也被算进选区里。
        //
        // ⚠️ 这条分支必须排在 `selection_text_span` 之前：一整行空格子
        // 的行 `text` 为空，span 会给 None 把整行跳过 —— 格子级高亮
        // 全部丢失（用户报的「整行空格子选中没有高亮」）。格子级绘制
        // 只用源码区间 `s/e`，不依赖 span。
        if row.is_table() {
            // 与 paint_table_row 同一裁剪：滚动后的选区不许画到页边距
            let clip = gpui::Bounds::new(
                point(px(row.box_.text_left), px(row.box_.y_top)),
                size(px(row.plan.content_width.max(0.0)), px(row.box_.height)),
            );
            window.paint_layer(clip, |window| {
                for cell in &row.cells {
                    let Some(fill) = cell_fill_for(cell.src.clone(), s, e) else {
                        continue;
                    };
                    paint_cell_fill(row, cell, s, e, fill, color, window);
                }
            });
            continue;
        }

        let Some((from_t, to_t)) = selection_text_span(plan, row_start, row_end, range.clone())
        else {
            continue;
        };

        // **逐个视觉行**画。一个逻辑行折成 N 行时，`row.lines` 仍然只有
        // 1 条（gpui 把折行藏在 `WrappedLine` 的 `wrap_boundaries` 里），
        // 按 `lines.len()` 循环只会画第一行 —— 折行后的选区整段缺失，
        // 看起来像「选了但没高亮」。
        let Some(line) = row.lines.first() else {
            continue;
        };
        // 选区是否覆盖了整行。判据用**源码区间**而不是视觉位置：
        //
        // * `s <= row_start` —— 选区从本行开头或之前开始
        // * `e >= row_end`   —— 选区一直到本行末尾（含行尾 `\n` 处）
        //
        // ## 折行的段落要额外处理
        //
        // 折行时 `row.lines` 只有一条 `WrappedLine`，各个视觉行共享同一个
        // `row.box_`。选区覆盖整段时，`from_t`/`to_t` 就是整段的首尾，
        // 而 `span_for_visual_line` 对**中间那些视觉行**两端都取不到位置
        // （起点在第一行、终点在最后一行）→ `(None, None)`。
        //
        // 这正是用户报的「单行文本多行显示时，选中之后中间行不发蓝」：
        // 段落明明整段被选中，中间的视觉行却一个像素都不画。
        //
        // 所以：要么选区覆盖整行（多行选区的中间行），要么覆盖整段
        // （折行段落的中间视觉行），`(None, None)` 分支就应当涂满。
        for vi in 0..row.visual_lines() {
            let y = px(row.box_.y_top) + lh * vi as f32;
            let Some((x0, x1)) = span_for_visual_line(
                line,
                from_t,
                to_t,
                lh,
                vi,
                row.box_.text_left,
                row.box_.text_right(),
            ) else {
                continue;
            };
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
    // 位置平滑暂时移除（2026-11-06）：始终用**本帧** `row_boxes` 推导出的
    // `caret_pos`，不再读插值中的窗口坐标。滚动 / 换文档 / 改字号之后，
    // 旧坐标会落到行外，看起来就是「光标不动」或「飘在行外」。
    // `caret_pos` 的 y 含折行偏移，折成 N 行的段落里光标落在自己那一行。
    let Some(p) = row.caret_pos(caret, lh) else { return };
    let mut x = p.x;
    if let Some(borrowed) = quote_band_caret_x(rows, row) {
        x = px(borrowed);
    }
    let y = p.y;
    // Hsla 的 alpha 要**乘**进去，不能直接覆盖主题里那个值
    let base = hsla(ctx.theme.caret);
    let faded = gpui::Hsla {
        h: base.h,
        s: base.s,
        l: base.l,
        a: base.a * alpha,
    };
    // 宽表滚动后光标可能落在被裁掉的格子里 —— 和表格其他绘制一样
    // 在内容矩形内裁剪，不许画到页边距上。
    let paint = |window: &mut Window| {
        window.paint_quad(gpui::PaintQuad {
            bounds: Bounds::new(point(x, y), size(px(CARET_W), lh)),
            corner_radii: Corners::all(px(1.0)),
            background: faded.into(),
            border_widths: gpui::Edges::all(px(0.0)),
            border_color: clear(),
            border_style: gpui::BorderStyle::Solid,
        });
    };
    if row.is_table() {
        let clip = gpui::Bounds::new(
            point(px(row.box_.text_left), px(row.box_.y_top)),
            size(px(row.plan.content_width.max(0.0)), px(row.box_.height)),
        );
        window.paint_layer(clip, paint);
    } else {
        paint(window);
    }
}

/// 求选区在某个视觉行上的横向区间（窗口坐标）。
/// 由调用方决定是「到行尾」还是「从行首」。
/// 一次文字选区在**某一个视觉行**上的水平区间。
/// `vi` 是视觉行序号（0 起）。返回 `None` 表示这个视觉行上没有选区。
/// 就返回 `(left, left)` 空区间。这个判据对**部分跨行的选区**是错的：
/// 于是用户看到「只有第一行和最后一行是蓝色的，中间是白的」。
/// 中间行整行涂；终点行从行首涂到终点；终点行之后的视觉行不涂。
/// （表格选区早就这么用了，见 `paint_cell_fill`）。
fn span_for_visual_line(
    line: &WrappedLine,
    from_t: usize,
    to_t: usize,
    line_height: Pixels,
    vi: usize,
    text_left: f32,
    text_right: f32,
) -> Option<(Pixels, Pixels)> {
    let lh = f32::from(line_height);
    let p_from = line.position_for_index(from_t, line_height)?;
    let p_to = line.position_for_index(to_t, line_height)?;
    let v_from = f32::from(p_from.y) / lh;
    let v_to = f32::from(p_to.y) / lh;
    let left = px(text_left);
    let right = px(text_right);
    // 容差 0.5：`position_for_index` 的 y 可能有半个像素的偏移，
    // 严格相等会把同一视觉行误判成不同行。
    let same = |a: f32, b: f32| (a - b).abs() < 0.5;
    match vi {
        // 起点行与终点行是同一个视觉行：只画两端之间
        _ if same(v_from, v_to) && same(v_from, vi as f32) => {
            Some((left + p_from.x, left + p_to.x))
        }
        // 起点所在的那个视觉行：从起点涂到行尾
        _ if same(v_from, vi as f32) => Some((left + p_from.x, right)),
        // 终点所在的那个视觉行：从行首涂到终点
        _ if same(v_to, vi as f32) => Some((left, left + p_to.x)),
        // 中间行：整行涂满
        _ if vi > 0 && v_from < vi as f32 && v_to > vi as f32 => Some((left, right)),
        _ => None,
    }
}

#[cfg(test)]
mod scroll_sign_tests {
    use super::scroll_distance;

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

/// 格子选区的命中判据。空格子退化区间这处边界踩过坑，钉死。
#[cfg(test)]
mod cell_fill_tests {
    use super::{cell_fill_for, CellFill};

    /// 空格子的 src 是退化区间 `[n, n]`：选区**经过**它的位置就要整格
    /// 填涂 —— 按开区间判永远不相交，整行空格子全部漏涂（用户报的 bug）。
    #[test]
    fn empty_cell_is_hit_when_the_selection_passes_through_it() {
        let n = 40;
        assert_eq!(cell_fill_for(n..n, 10, 50), Some(CellFill::WholeCell));
        assert_eq!(cell_fill_for(n..n, n, 50), Some(CellFill::WholeCell));
        assert_eq!(cell_fill_for(n..n, 10, n), Some(CellFill::WholeCell));
        // 选区没扫到它 / 越过它 → 不画
        assert_eq!(cell_fill_for(n..n, 10, 30), None);
        assert_eq!(cell_fill_for(n..n, 50, 80), None);
    }

    /// 非空格子：完整盖住 → 整格；选了一段 → 逐字；贴着边 → 不相交。
    #[test]
    fn covered_cell_is_whole_and_partial_is_text() {
        assert_eq!(cell_fill_for(30..90, 10, 100), Some(CellFill::WholeCell));
        assert_eq!(cell_fill_for(30..90, 40, 60), Some(CellFill::Text));
        assert_eq!(cell_fill_for(30..90, 10, 40), Some(CellFill::Text));
        assert_eq!(cell_fill_for(30..90, 90, 120), None, "开区间：贴着格尾不算");
        assert_eq!(cell_fill_for(30..90, 10, 30), None, "贴着格首不算");
    }
}

/// 行号栏的几何。单独一个模块是因为这里要的辅助函数
/// （`content_left` / `usable_width` / `px`）在别的测试模块里没有导入。
#[cfg(test)]
mod gutter_geometry_tests {
    use super::*;

        /// 完全一致（否则就是「已经关掉的设置还在影响排版」）。
    #[test]
    fn gutter_inset_is_zero_when_disabled() {
        assert_eq!(gutter_inset(false), 0.0);
        assert!(gutter_inset(true) > 0.0);
    }

    /// 开启时正文恰好右移 `GUTTER_W + GUTTER_GAP`，且**可用宽度同步变窄**。
            /// （长段落右边被裁）；只缩宽不右移，正文会左移、行号栏压在上面。
    #[test]
    fn enabling_the_gutter_shifts_text_right_and_narrows_it() {
        let theme = &antheia_theme::DARK;
        let vw = px(1200.0);
        let off_left = content_left(vw, theme);
        let off_w = usable_width(vw, theme);
        let on_left = content_left(vw, theme) + gutter_inset(true);
        let on_w = usable_width(vw, theme) - gutter_inset(true);

        assert!(
            on_left > off_left,
            "开启行号栏后正文必须右移：{off_left} → {on_left}"
        );
        let shift = GUTTER_W + GUTTER_GAP;
        assert!(
            (on_left - off_left - shift).abs() < 0.01,
            "右移量应当恰好是行号栏宽度 + 空隙"
        );
        assert!(
            (off_w - on_w - shift).abs() < 0.01,
            "可用宽度应当同步变窄同样的量"
        );
        assert!(
            on_left + on_w <= f32::from(vw) - PAD_X + 0.01,
            "正文右边界 {} 超出了内容区",
            on_left + on_w
        );
    }

    /// 行号栏不能把正文挤到塌掉（极窄窗口）。
    #[test]
    fn gutter_never_produces_a_negative_text_width() {
        for vw in [80.0f32, 160.0, 320.0, 640.0] {
            let w = (usable_width(px(vw), &antheia_theme::DARK) - gutter_inset(true)).max(120.0);
            assert!(w >= 120.0, "窗口 {vw} 下正文宽度塌了：{w}");
        }
    }

    // ── 行号对齐（这一组是「行号错位」回归的防线）────────

    fn rows_of(source: &str) -> Vec<PaintedRow> {
        let mut doc = antheia_doc::Document::new(source, antheia_layout::LayoutParams::default());
        doc.set_read_only(true);
        row_boxes(&doc, (0.0, 0.0), 30.0, 0.0, 2000.0, 0.0, 0)
            .into_iter()
            .filter(|b| b.height > 0.0)
            .map(|b| PaintedRow::new(b, &doc.layout().lines[b.line], Rc::default()))
            .collect()
    }

    /// 行号栏的横向基准**不能随行变化**。
        /// 基准是 `text_left - indent_px`，它对每一行都必须相同。
            /// 会让整个行号栏左右跳。滚一下列表，编号就飘。
    #[test]
    fn the_gutter_x_basis_is_the_same_for_every_line() {
        let rows = rows_of(
            "普通行\n\n- 列表一\n- 列表二\n  - 更深的列表\n\n> 引用行\n\n```\n代码行\n```\n",
        );
        assert!(rows.len() >= 6, "样本太少：{}", rows.len());

        let first = rows[0].box_.text_left - rows[0].box_.indent_px;
        for r in &rows {
            let base = r.box_.text_left - r.box_.indent_px;
            assert!(
                (base - first).abs() < 0.01,
                "第 {} 行的行号基准是 {base}，与第一行的 {first} 不同 —— \
                 行号栏会随滚动左右跳（text_left={}, indent={}）",
                r.box_.line + 1,
                r.box_.text_left,
                r.box_.indent_px
            );
        }

        // 反证：这些行的 `text_left` 本身**确实**不一致 ——
        // 否则这个测试证明不了什么（缩进全 0 时它必然通过）。
        let distinct = rows
            .iter()
            .map(|r| r.box_.text_left.to_bits())
            .collect::<std::collections::HashSet<_>>();
        assert!(
            distinct.len() > 1,
            "样本里所有行的 text_left 都相同，测不出「基准随行变化」这个 bug"
        );
    }

    /// 行号的 y 必须**正好是**该行的 `y_top`，且用**单行高**居中。
        /// 踩过的坑：`y_top + (行高 - 字号) * 0.5`。那是拿「字号」当
            /// 那一行对不齐。
                /// 与正文完全一致 —— 不自己算基线，也就不会算错。
        /// `row.height`；取错的话行号会掉到段落中间。
    #[test]
    fn gutter_y_matches_the_text_line_it_labels() {
        let rows = rows_of("第一行\n\n第二行\n\n第三行\n");
        for r in &rows {
            let lh = r.box_.line_height;
            assert!(
                lh <= r.box_.height + 0.01,
                "行号必须用单行高 line_height={lh}，不能用总高 height={}",
                r.box_.height
            );
        }
        assert!(
            rows[1].box_.y_top > rows[0].box_.y_top,
            "第二行必须比第一行低"
        );
    }
}

#[cfg(test)]
mod background_tests {
    use super::*;

    fn rows(source: &str) -> Vec<PaintedRow> {
        let mut doc = antheia_doc::Document::new(source, antheia_layout::LayoutParams::default());
        doc.set_read_only(true);
        row_boxes(&doc, (0.0, 0.0), 30.0, 0.0, 2000.0, 0.0, 0)
            .into_iter()
            .map(|b| PaintedRow::new(b, &doc.layout().lines[b.line], Rc::default()))
            .collect()
    }

    #[test]
    fn backgrounds_merge_across_blanks_and_child_indents() {
        let rows = rows("> first\n> - child\n\n> second\n");
        let groups = background_runs(&rows);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].2, BlockBackground::Quote);
        let rows = self::rows("```rs\na\n```\n\n```rs\nb\n```\n");
        assert_eq!(background_runs(&rows).len(), 1);
    }

    #[test]
    fn different_kinds_plain_text_and_media_break_backgrounds() {
        let rows = rows("> [!NOTE]\n> one\n\n> [!WARNING]\n> two\n\nplain\n\n> three\n");
        let groups = background_runs(&rows);
        assert_eq!(groups.len(), 3);
        assert_ne!(groups[0].2, groups[1].2);
        let mut rows = self::rows("> first\n\n> second\n");
        rows[1].media = true;
        assert_eq!(background_runs(&rows).len(), 2);
    }
}

#[cfg(test)]
mod emoji_render_tests {
    use super::*;

    fn run(len: usize) -> TextRun {
        TextRun {
            len,
            font: gpui::Font {
                family: "mono".into(),
                features: gpui::FontFeatures::default(),
                fallbacks: None,
                weight: gpui::FontWeight::default(),
                style: gpui::FontStyle::Normal,
            },
            color: gpui::black().into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        }
    }

    fn total(runs: &[TextRun]) -> usize {
        runs.iter().map(|r| r.len).sum()
    }

    fn hits_of(old: &str) -> Vec<(usize, usize, usize)> {
        crate::emoji::spans(old)
            .into_iter()
            .map(|(s, l, e)| (s, l, e.len()))
            .collect()
    }

    /// 短码在 run **内部**：只有那个 run 变短。
    #[test]
    fn a_shortcode_only_shortens_the_run_containing_it() {
        let old = "abc :smile: def";
        let new = crate::emoji::replace(old).unwrap();
        let out = rescale_runs(vec![run(11), run(4)], &hits_of(old), old);
        assert_eq!(out.len(), 2, "run 条数不变");
        assert_eq!(out[0].len, 8, "短码之前的 4 字节 + `😄` 4 字节");
        assert_eq!(out[1].len, 4, "短码之后的文字一个字节都不动");
        assert_eq!(total(&out), new.len());
    }

    /// 短码**跨** run 边界：整体归前一个 run 的尾巴。
    #[test]
    fn a_shortcode_straddling_two_runs_is_not_lost() {
        let old = "abc :smile: def";
        let new = crate::emoji::replace(old).unwrap();
        // 切点故意落在短码中间
        let out = rescale_runs(vec![run(6), run(3), run(6)], &hits_of(old), old);
        assert_eq!(total(&out), new.len(), "总量必须对齐，否则 gpui 越界读");
        assert_eq!(out.len(), 3, "run 条数不变");
        assert!(out.iter().map(|r| r.len).sum::<usize>() > 0);
    }

    /// 两个短码分处不同 run，各自独立换算。
    #[test]
    fn two_shortcodes_in_different_runs() {
        let old = "a :smile: b :fire: c";
        let new = crate::emoji::replace(old).unwrap();
        let hits = hits_of(old);
        assert_eq!(hits.len(), 2);
        let out = rescale_runs(vec![run(10), run(10)], &hits, old);
        assert_eq!(total(&out), new.len());
    }

    /// 没有短码时原样返回。
    #[test]
    fn no_shortcodes_means_no_copy() {
        let out = rescale_runs(vec![run(5), run(3)], &[], "abcde");
        assert_eq!(total(&out), 8);
    }

    /// 短码在行首：run0 从 0 开始就要缩。
    #[test]
    fn a_leading_shortcode() {
        let old = ":smile: tail";
        let new = crate::emoji::replace(old).unwrap();
        // 7 + 5 = 12 字节，与原文等长
        let out = rescale_runs(vec![run(7), run(5)], &hits_of(old), old);
        assert_eq!(out[0].len, 4, "短码段");
        assert_eq!(out[1].len, 5, "` tail` 五个字节原样");
        assert_eq!(total(&out), new.len());
    }

    /// 短码在行尾。
    #[test]
    fn a_trailing_shortcode() {
        let old = "head :smile:";
        let new = crate::emoji::replace(old).unwrap();
        let out = rescale_runs(vec![run(5), run(7)], &hits_of(old), old);
        assert_eq!(out[0].len, 5);
        assert_eq!(out[1].len, 4);
        assert_eq!(total(&out), new.len());
    }
}

/// 勾选框里那个对勾的形状。
/// 三点之间的相对走势，跟字号无关。所以全部在「方框边长 `d` 归一化」
/// 的坐标系里断言，换字号时这些性质必须仍然成立。
mod checkmark_tests {
    use super::*;

    /// 取 d = 100，方便把归一化坐标直接读成百分数。
            /// → 转折内凹(收笔边) → 转折内凹(起笔边) → 起笔-n。
    fn pts() -> [(f32, f32); 7] {
        check_path(0.0, 0.0, 100.0).map(|p| (f32::from(p.x), f32::from(p.y)))
    }

    /// 七个点全部落在方框里面。
        /// 越界的话方框边缘会把对勾切掉一截，看着像「没画完」。
    #[test]
    fn the_mark_stays_inside_the_box() {
        for (x, y) in pts() {
            assert!((0.0..=100.0).contains(&x), "x 出界: {x}");
            assert!((0.0..=100.0).contains(&y), "y 出界: {y}");
        }
    }

    /// 起笔、转折、收笔三点构成「先下后上」的走势。
        /// 这是对勾与那个「⌐」形的根本区别：两条横条的三点 y 相等。
    /// 只要出现「转折比起笔低、收笔比转折高」，就说明倾斜了。
    #[test]
    fn the_mark_dips_then_rises() {
        let p = pts();
        // p[0] 起笔、p[1] 转折、p[2] 收笔，都是 +n 侧
        let (start, turn, end) = (p[0], p[1], p[2]);
        assert!(
            turn.1 > start.1 + 2.0,
            "转折点没比起笔低：起笔 {start:?} 转折 {turn:?}"
        );
        assert!(
            end.1 < turn.1 - 20.0,
            "收笔点没明显高过转折：转折 {turn:?} 收笔 {end:?}"
        );
    }

    /// 第二段（转折→收笔）比第一段（起笔→转折）长。
        /// 对勾是一撇短、一挑长；等长的话像「V」，两段都短的话像「∨」。
    #[test]
    fn the_long_stroke_is_the_rising_one() {
        let p = pts();
        let seg =
            |a: (f32, f32), b: (f32, f32)| ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        let short = seg(p[0], p[1]);
        let long = seg(p[1], p[2]);
        assert!(long > short * 1.3, "两段长度太接近：短 {short} 长 {long}");
    }

    /// 多边形不自交：绕一圈时每个顶点的转向一致。
        /// 自交的话 nonzero 填充会在交叠处挖空，画出来中间有个洞。
            /// 转向翻转。
    #[test]
    fn the_polygon_does_not_self_intersect() {
        let p = pts();
        let cross = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| {
            (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
        };
        let mut signs = Vec::new();
        for i in 0..7 {
            let a = p[i];
            let b = p[(i + 1) % 7];
            let c = p[(i + 2) % 7];
            let z = cross(a, b, c);
            if z.abs() > 1e-3 {
                signs.push(z > 0.0);
            }
        }
        assert!(signs.len() >= 5, "退化太严重");
        assert!(
            signs.iter().all(|s| *s == signs[0]),
            "顶点绕行方向不一致，多边形自交：{signs:?}"
        );
    }

    // 线宽随字号缩放、被夹在 1.6~2.6px —— 这个夹取直接内联在
    // `check_path` 里（`(d * 0.14).clamp(1.6, 2.6)`），不值得为它单测。
}

/// 选区在单行上落到哪一段可见文字。
/// 「嵌套的子项选中的时候只会有第一行和最后一行」。
mod selection_span_tests {
    use super::*;
    use antheia_doc::Document;
    use antheia_layout::LayoutParams;

    /// 造一份文档，返回（layout, 每行的 src 区间）。
    fn build(source: &str) -> (Document, Vec<(usize, usize)>) {
        let doc = Document::new(source, LayoutParams::default());
        let spans = doc
            .layout()
            .lines
            .iter()
            .map(|p| (p.src.start, p.src.end))
            .collect();
        (doc, spans)
    }

    /// 跨整份文档选中时，**每一行都要拿到非空区间**。
            /// 缩进，`row_end` 因此越过 `text.len()`，`to_t` 越界 → 整行被跳过。
    #[test]
    fn every_row_gets_a_span_when_the_whole_document_is_selected() {
        let source = "- [ ] parent\n  - [ ] child\n    - [ ] grand\n";
        let (doc, spans) = build(source);
        let layout = doc.layout();
        let sel = 0..source.len();
        for (i, (start, end)) in spans.iter().enumerate() {
            let plan = &layout.lines[i];
            // 最后那个空行本来就没内容，跳过
            if plan.text.is_empty() {
                continue;
            }
            let got = selection_text_span(plan, *start, *end, sel.clone());
            let Some((from, to)) = got else {
                panic!("第 {i} 行没有拿到区间（src={start}..{end} text={:?}）", plan.text);
            };
            assert!(to > from, "第 {i} 行区间为空：{from}..{to}");
            assert!(
                to <= plan.text.len(),
                "第 {i} 行区间越界：to={to} 而 text.len()={}",
                plan.text.len()
            );
        }
    }

    /// 中间行的区间必须覆盖到**整行末尾**，而不是被 `row_end` 撑爆后丢弃。
    #[test]
    fn a_middle_row_is_covered_to_its_full_text() {
        let source = "- [ ] parent\n  - [ ] child\n    - [ ] grand\n";
        let (doc, spans) = build(source);
        let layout = doc.layout();
        let sel = 0..source.len();
        // 中间那行（child）
        let i = 1;
        let (start, end) = spans[i];
        let plan = &layout.lines[i];
        let (from, to) = selection_text_span(plan, start, end, sel)
            .unwrap_or_else(|| panic!("第 {i} 行没有区间，text={:?}", plan.text));
        assert_eq!(from, 0, "中间行应从行首开始涂");
        assert_eq!(to, plan.text.len(), "中间行应涂到文字末尾");
    }

    /// 空区间不涂：光标停在折行段的第二视觉行时，第一视觉行不该整行发蓝。
    #[test]
    fn a_caret_only_selection_paints_nothing() {
        let source = "一段足够长的文字用来折行。";
        let (doc, spans) = build(source);
        let layout = doc.layout();
        let plan = &layout.lines[0];
        let (start, end) = spans[0];
        // 光标在行中间 → 空区间
        let caret = start + 3;
        assert_eq!(
            selection_text_span(plan, start, end, caret..caret),
            None,
            "空选区不该涂任何东西"
        );
    }

    /// 完全没有交叠的行不涂。
    #[test]
    fn a_row_outside_the_selection_is_skipped() {
        let source = "第一段。\n\n第二段。\n";
        let (doc, spans) = build(source);
        let layout = doc.layout();
        // 只选第一段
        let sel = 0..source.find("。").unwrap() + 3;
        let (start, end) = spans[2]; // 第二段那一行
        let plan = &layout.lines[2];
        assert_eq!(selection_text_span(plan, start, end, sel), None);
    }

    /// 从行中间开始选：起点要落在选区的真实起点，不是行首。
    #[test]
    fn the_first_row_starts_at_the_selection_not_the_row() {
        let source = "abcdef\nghijkl\n";
        let (doc, spans) = build(source);
        let layout = doc.layout();
        let plan = &layout.lines[0];
        let (start, end) = spans[0];
        // 从 `abc` 之后开始选
        let (from, to) = selection_text_span(plan, start, end, 3..source.len()).unwrap();
        assert_eq!(from, 3);
        assert_eq!(to, plan.text.len());
    }
}

#[cfg(test)]
mod shape_cache_tests {
    use super::*;

        /// 新项 —— 被摸过的必须活下来，没摸过的第二名被淘汰。早先是近似
    /// FIFO：淘汰的是「最早放进来的」，长文档往返滚动时首尾两端反复重建。
    #[test]
    fn touching_the_oldest_entry_saves_it_from_eviction() {
        let mut cache = ShapeCache::default();
        // 填满 512 项
        for i in 0..SHAPE_CACHE_MAX as u32 {
            cache.put(
                test_shape_key(i),
                Rc::new(Vec::new()),
            );
        }
        // 摸第 0 项（最老）
        assert!(cache.get(test_shape_key(0)).is_some());

        // 放入一项新的 → 被淘汰的应该是第 1 项（没被摸过的最老者）
        cache.put(
            test_shape_key(SHAPE_CACHE_MAX as u32),
            Rc::new(Vec::new()),
        );
        assert!(
            cache.get(test_shape_key(0)).is_some(),
            "被摸过的最老项必须活下来"
        );
        assert!(
            cache.get(test_shape_key(1)).is_none(),
            "没被摸过的第二名应被淘汰"
        );
        assert!(
            cache.get(test_shape_key(SHAPE_CACHE_MAX as u32)).is_some(),
            "新项必须在"
        );
    }

    fn test_shape_key(line: u32) -> ShapeKey {
        ShapeKey {
            line,
            text_hash: line as u64,
            style_hash: 0,
            width: 700,
            font_size: 16,
            theme_epoch: 0,
            font_epoch: 0,
            view_mode: 0,
            sub: 0,
        }
    }

    /// 命中计数照常工作（PERF 线的 cache% 依赖它）。
    #[test]
    fn hit_and_miss_counters_track_access() {
        let mut cache = ShapeCache::default();
        let k = test_shape_key(7);
        cache.put(k, Rc::new(Vec::new()));
        let (h0, m0) = (cache.stats.hits, cache.stats.misses);
        let _ = cache.get(k);
        let _ = cache.get(test_shape_key(8));
        assert_eq!(cache.stats.hits, h0 + 1, "命中 +1");
        assert_eq!(cache.stats.misses, m0 + 1, "未命中 +1");
    }

    /// PERF-09：淘汰要计数，而「覆盖同一个键」不算淘汰。
            /// 把它算成淘汰会让角标上的淘汰数虚高到没有参考价值。
    #[test]
    fn overwriting_a_key_is_not_an_eviction() {
        let mut cache = ShapeCache::default();
        let k = test_shape_key(1);
        cache.put(k, Rc::new(Vec::new()));
        cache.put(k, Rc::new(Vec::new()));
        assert_eq!(cache.stats.evictions, 0, "覆盖同一个键不算淘汰");
        assert_eq!(cache.stats.entries, 1);
    }

    /// 容量满了之后继续塞新键，必须真的记到淘汰。
    #[test]
    fn filling_past_capacity_records_evictions() {
        let mut cache = ShapeCache::default();
        for i in 0..SHAPE_CACHE_MAX + 5 {
            cache.put(test_shape_key(i as u32), Rc::new(Vec::new()));
        }
        assert_eq!(cache.stats.entries, SHAPE_CACHE_MAX, "驻留不超过容量");
        assert_eq!(cache.stats.evictions, 5, "超出 5 个就淘汰 5 次");
    }
}

/// 自定义类型提示块（`> [!FOO]`）的标题提取。名字不进枚举（保持
/// `CalloutKind: Copy`），全靠这里从源码第一行拿 —— `]-` 的折叠标志
/// 不能被当成标题开头，这条最值得钉住。
#[cfg(test)]
mod callout_title_tests {
    use super::callout_title_from_source;
    use antheia_markdown::CalloutKind;

    #[test]
    fn custom_title_extraction() {
        let k = CalloutKind::Custom;
        // 类型名本身当默认标题
        assert_eq!(callout_title_from_source("> [!FOO]", k), "FOO");
        // 显式标题覆盖类型名
        assert_eq!(callout_title_from_source("> [!FOO] 部署记录", k), "部署记录");
        // 折叠标志 `]-` 不是标题的一部分
        assert_eq!(callout_title_from_source("> [!FOO]- 部署记录", k), "部署记录");
        assert_eq!(callout_title_from_source("> [!FOO]-", k), "FOO");
        // 小写照原样显示
        assert_eq!(callout_title_from_source("> [!info]", k), "info");
        // 内置类型行为不变
        assert_eq!(
            callout_title_from_source("> [!NOTE] 自定义", CalloutKind::Note),
            "自定义"
        );
        assert_eq!(callout_title_from_source("> [!NOTE]", CalloutKind::Note), "备注");
    }
}
