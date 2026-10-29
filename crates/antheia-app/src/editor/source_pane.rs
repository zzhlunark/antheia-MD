//! 分栏左栏（源码窗）的命中、拖选与光标绘制。
//!
//! 左栏是 `uniform_list` 的等高空行，不能直接复用 DocView 的 `rows` ——
//! 后者的几何属于右栏的渲染结果。这里自己按「列表顶 + 滚动偏移 + 行高」
//! 找出点在哪一行，再用与画字完全相同的等宽 shaping 反查行内字节偏移，
//! 保证「点哪就是哪」，而不是像早先那样只能落到行首。

use super::*;
use antheia_doc::Selection;

/// 源码行的左内边距（与 `render` 里列表行的 `px(18.0)` 同源）。
pub(crate) const SOURCE_PAD_X: f32 = 18.0;
/// 行号栏宽度（与列表行里那个 `w(px(34.0))` 同源）。
pub(crate) const SOURCE_GUTTER_W: f32 = 34.0;
/// 源码窗字号：等宽 13px，行高是 [`SOURCE_ROW_H`]。
pub(crate) const SOURCE_FONT_SIZE: f32 = 13.0;

/// 按与列表绘制完全相同的字体、字号排一行。
///
/// `uniform_list` 里的文字也是走 `TextSystem` 排出来的，同一个
/// (文字, runs, 字号) 会命中同一个缓存 —— 这里再排一次不产生第二套度量。
pub(crate) fn shape_source_line(
    window: &Window,
    font: &gpui::Font,
    text: SharedString,
    color: gpui::Hsla,
) -> gpui::ShapedLine {
    let runs = [gpui::TextRun {
        len: text.len(),
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }];
    window
        .text_system()
        .shape_line(text, px(SOURCE_FONT_SIZE), &runs, None)
}

impl Editor {
    /// 源码窗在窗口坐标里的左边界（侧栏 + 拖拽条）。
    fn source_pane_left(&self) -> f32 {
        if self.sidebar {
            self.sidebar_w + SIDEBAR_DRAG_W
        } else {
            0.0
        }
    }

    /// 源码窗文字的起点（窗口坐标 x）。
    pub(crate) fn source_text_left(&self) -> f32 {
        self.source_pane_left() + SOURCE_PAD_X + SOURCE_GUTTER_W
    }

    /// 源码行缓存。与分栏渲染共用，按文档 `generation` 失效。
    pub(super) fn source_lines_cached(
        &mut self,
    ) -> (Rc<Vec<SharedString>>, Rc<Vec<usize>>) {
        let generation = self.doc.generation();
        if let Some((g, l, st)) = &self.source_lines
            && *g == generation
        {
            return (l.clone(), st.clone());
        }
        // 行表必须与排版行同源（含文末那条空行），否则高亮/同步会错一行。
        let layout = self.doc.layout();
        let l: Rc<Vec<SharedString>> = Rc::new(
            layout
                .lines
                .iter()
                .map(|p| {
                    SharedString::from(self.doc.source_range(p.src.clone()).into_owned())
                })
                .collect(),
        );
        let st: Rc<Vec<usize>> = Rc::new(layout.lines.iter().map(|p| p.src.start).collect());
        self.source_lines = Some((generation, l.clone(), st.clone()));
        (l, st)
    }

    /// 窗口 y → 源码行号（含已滚的小数部分）。
    pub(crate) fn source_line_at_y(&self, y: f32) -> Option<usize> {
        let (_, _, starts) = self.source_lines.as_ref()?;
        if starts.is_empty() {
            return None;
        }
        let offset_in_list = y - self.content_top_y();
        if offset_in_list < 0.0 {
            return None;
        }
        let off = f32::from(self.source_scroll.0.borrow().base_handle.offset().y);
        let line = (((-off) + offset_in_list) / SOURCE_ROW_H).floor().max(0.0) as usize;
        Some(line.min(starts.len() - 1))
    }

    /// 窗口坐标 → 源码字节偏移。
    ///
    /// x 用 shaping 反查，y 用行高换算；两者都与绘制同源。
    pub(crate) fn source_offset_for_point(
        &self,
        pos: Point<Pixels>,
        window: &Window,
    ) -> Option<usize> {
        let (_, lines, starts) = self.source_lines.as_ref()?;
        let line = self.source_line_at_y(f32::from(pos.y))?;
        let text = lines.get(line)?;
        let start = *starts.get(line)?;
        let x = f32::from(pos.x) - self.source_text_left();
        if text.is_empty() || x <= 0.0 {
            return Some(start);
        }
        let shaped = shape_source_line(
            window,
            &self.fonts.mono,
            text.clone(),
            crate::theme_bridge::hsla(self.theme.text),
        );
        let t = shaped.closest_index_for_x(px(x)).min(text.len());
        Some(start + t)
    }

    /// 左栏按下：定位光标（Shift 扩选、双击选词、三击选行），并进入拖选。
    pub(crate) fn source_click(
        &mut self,
        pos: Point<Pixels>,
        shift: bool,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(off) = self.source_offset_for_point(pos, window) else {
            return;
        };
        if shift {
            let anchor = self.doc.selection().anchor;
            self.doc
                .set_selection_raw(Selection { anchor, head: off });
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
            self.doc
                .set_selection_raw(Selection::caret(self.doc.floor_boundary(off)));
        }
        // 单击/Shift 之后鼠标还在按着 —— 后续移动由 body 层扩选。
        self.source_selecting = clicks <= 1 || shift;
        self.dragging = false;
        self.reset_caret_blink();
        self.focus.focus(window);
        cx.notify();
    }

    /// 拖选中的鼠标移动（由 body 层调用，指针离开左栏也收得到）。
    pub(crate) fn source_drag_update(
        &mut self,
        pos: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(off) = self.source_offset_for_point(pos, window) else {
            return;
        };
        let anchor = self.doc.selection().anchor;
        let off = self.doc.floor_boundary(off);
        if self.doc.selection().head != off {
            self.doc
                .set_selection_raw(Selection { anchor, head: off });
            self.reset_caret_blink();
            cx.notify();
        }
    }

    /// 把光标所在行滚进左栏视口。
    ///
    /// 分栏里打字/跳转发生在源码窗，视口就该跟着源码窗走；右栏由
    /// `sync_split_scroll` 在下一帧按「左栏顶行」跟过去。
    pub(crate) fn scroll_source_caret_into_view(&mut self, line: usize, cx: &mut Context<Self>) {
        let off = f32::from(self.source_scroll.0.borrow().base_handle.offset().y);
        let top = ((-off) / SOURCE_ROW_H).floor().max(0.0) as usize;
        let rows = (self.viewport_height / SOURCE_ROW_H).floor().max(1.0) as usize;
        if line >= top && line < top + rows {
            return;
        }
        // 从别处跳过来时停在视口上部 1/4，下面留出上下文。
        let target = (line as f32 - rows as f32 * 0.25).max(0.0);
        let mut handle = self.source_scroll.0.borrow_mut();
        let x = handle.base_handle.offset().x;
        handle
            .base_handle
            .set_offset(point(x, px(-(target * SOURCE_ROW_H))));
        cx.notify();
    }
}
