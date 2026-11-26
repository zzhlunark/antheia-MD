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
        if self.sidebar_layout_open {
            self.sidebar_w + SIDEBAR_DRAG_W
        } else {
            0.0
        }
    }

    /// 源码窗文字的起点（窗口坐标 x）。
    pub(crate) fn source_text_left(&self) -> f32 {
        self.source_pane_left() + SOURCE_PAD_X + SOURCE_GUTTER_W
    }

    pub(super) fn source_vertical_target(&self, down: bool, head: usize) -> usize {
        let rope = self.doc.rope();
        let line = rope.byte_to_line(head);
        let target = if down { line + 1 } else { line.saturating_sub(1) };
        if target >= rope.len_lines() || target == line {
            return head;
        }
        let column = rope.byte_to_char(head) - rope.line_to_char(line);
        let start = rope.line_to_byte(target);
        let end = self.doc.line_range(start).end;
        let at = rope.line_to_char(target) + column.min(rope.byte_to_char(end) - rope.line_to_char(target));
        rope.char_to_byte(at)
    }

    pub(super) fn source_caret_rect(&self, offset: usize, window: &Window) -> Bounds<Pixels> {
        let range = self.doc.line_range(offset);
        let shaped = shape_source_line(
            window,
            &self.fonts.mono,
            self.doc.source_range(range.clone()).into_owned().into(),
            crate::theme_bridge::hsla(self.theme.text),
        );
        let scroll = self.source_scroll.0.borrow().base_handle.offset();
        let line = self.doc.rope().byte_to_line(offset);
        let x = px(self.source_text_left()) + shaped.x_for_index(offset.min(range.end) - range.start);
        let y = px(self.content_top_y() + line as f32 * SOURCE_ROW_H) + scroll.y;
        Bounds::new(point(x, y), gpui::size(px(crate::doc_view::CARET_W), px(SOURCE_ROW_H)))
    }

    /// 窗口 y → 源码行号（含已滚的小数部分）。
    pub(crate) fn source_line_at_y(&self, y: f32) -> Option<usize> {
        let offset_in_list = y - self.content_top_y();
        if offset_in_list < 0.0 {
            return None;
        }
        let off = f32::from(self.source_scroll.0.borrow().base_handle.offset().y);
        let line = (((-off) + offset_in_list) / SOURCE_ROW_H).floor().max(0.0) as usize;
        Some(line.min(self.doc.rope().len_lines() - 1))
    }

    /// 窗口坐标 → 源码字节偏移。
    ///
    /// x 用 shaping 反查，y 用行高换算；两者都与绘制同源。
    pub(crate) fn source_offset_for_point(
        &self,
        pos: Point<Pixels>,
        window: &Window,
    ) -> Option<usize> {
        let line = self.source_line_at_y(f32::from(pos.y))?;
        let start = self.doc.rope().line_to_byte(line);
        let text = self.doc.source_range(self.doc.line_range(start));
        let x = f32::from(pos.x) - self.source_text_left();
        if text.is_empty() || x <= 0.0 {
            return Some(start);
        }
        let shaped = shape_source_line(
            window,
            &self.fonts.mono,
            text.into_owned().into(),
            crate::theme_bridge::hsla(self.theme.text),
        );
        let t = shaped.closest_index_for_x(px(x));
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
    pub(crate) fn scroll_source_caret_into_view(&mut self, line: usize, cx: &mut Context<Self>) {
        let off = f32::from(self.source_scroll.0.borrow().base_handle.offset().y);
        let top = ((-off) / SOURCE_ROW_H).floor().max(0.0) as usize;
        let rows = (self.viewport_height / SOURCE_ROW_H).floor().max(1.0) as usize;
        if line >= top && line < top + rows {
            return;
        }
        // 从别处跳过来时停在视口上部 1/4，下面留出上下文。
        let target = (line as f32 - rows as f32 * 0.25).max(0.0);
        let handle = self.source_scroll.0.borrow();
        let x = handle.base_handle.offset().x;
        handle
            .base_handle
            .set_offset(point(x, px(-(target * SOURCE_ROW_H))));
        cx.notify();
    }
}
