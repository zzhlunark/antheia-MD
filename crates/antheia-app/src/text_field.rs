use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

use gpui::{
    Bounds, Context, ElementInputHandler, EntityInputHandler, FocusHandle, Hsla, KeyDownEvent,
    MouseButton, Pixels, Point, ShapedLine, UTF16Selection, Window, canvas, div, fill, point,
    prelude::*, px, size,
};

use crate::editor::{Copy, Cut, Paste};

fn next_word(text: &str, head: usize) -> usize {
    let mut end = head;
    let mut started = false;
    for (i, part) in text[head..].split_word_bound_indices() {
        let whitespace = part.chars().all(char::is_whitespace);
        if started && !whitespace {
            break;
        }
        started |= !whitespace;
        end = head + i + part.len();
    }
    end
}

pub struct TextField {
    pub text: String,
    pub focus: FocusHandle,
    pub color: Hsla,
    pub background: Hsla,
    placeholder: &'static str,
    compact: bool,
    selection: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    layout: Option<ShapedLine>,
    bounds: Option<Bounds<Pixels>>,
    scroll_x: f32,
}

impl TextField {
    pub fn new(placeholder: &'static str, cx: &mut Context<Self>) -> Self {
        Self {
            text: String::new(),
            focus: cx.focus_handle(),
            color: gpui::white(),
            background: gpui::black(),
            placeholder,
            compact: false,
            selection: 0..0,
            reversed: false,
            marked: None,
            layout: None,
            bounds: None,
            scroll_x: 0.0,
        }
    }

    pub fn inline(cx: &mut Context<Self>) -> Self {
        Self { compact: true, ..Self::new("", cx) }
    }

    /// 切换占位文本（同一输入框在命令面板 / 文件切换器里复用）。
    pub fn set_placeholder(&mut self, p: &'static str, cx: &mut Context<Self>) {
        self.placeholder = p;
        cx.notify();
    }

    pub fn set_text(&mut self, text: String, cx: &mut Context<Self>) {
        self.selection = 0..text.len();
        self.reversed = false;
        self.text = text;
        self.marked = None;
        cx.notify();
    }

    /// 设定选区（字节区间，调用方保证落在字符边界上）。
    pub fn select(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.selection = range;
        self.reversed = false;
        cx.notify();
    }

    pub fn selection(&self) -> Range<usize> {
        self.selection.clone()
    }

    fn byte(&self, unit: usize) -> usize {
        let mut units = 0;
        for (i, c) in self.text.char_indices() {
            if units + c.len_utf16() > unit {
                return i;
            }
            units += c.len_utf16();
        }
        self.text.len()
    }
    fn unit(&self, byte: usize) -> usize {
        self.text[..byte].encode_utf16().count()
    }

    fn edit(&mut self, r: Range<usize>, text: &str, cx: &mut Context<Self>) {
        let text = text.replace(['\r', '\n'], "");
        self.text.replace_range(r.clone(), &text);
        let end = r.start + text.len();
        self.selection = end..end;
        self.reversed = false;
        cx.notify();
    }

    fn head(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }

    fn move_to(&mut self, at: usize, extend: bool) {
        let anchor = if self.reversed {
            self.selection.end
        } else {
            self.selection.start
        };
        self.selection = if extend {
            anchor.min(at)..anchor.max(at)
        } else {
            at..at
        };
        self.reversed = extend && at < anchor;
    }

    fn key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ctrl = ev.keystroke.modifiers.control || ev.keystroke.modifiers.platform;
        let key = ev.keystroke.key.as_str();
        let head = self.head();
        let prev = self.text[..head]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i);
        let next = head + self.text[head..].graphemes(true).next().map_or(0, str::len);
        match key {
            "a" if ctrl => {
                self.selection = 0..self.text.len();
                self.reversed = false;
            }
            "left" | "right" | "home" | "end" => {
                let shift = ev.keystroke.modifiers.shift;
                let at = match key {
                    "left" if !shift && !self.selection.is_empty() => self.selection.start,
                    "right" if !shift && !self.selection.is_empty() => self.selection.end,
                    "left" if ctrl => self.text[..head]
                        .split_word_bound_indices()
                        .rev()
                        .find(|(_, s)| !s.chars().all(char::is_whitespace))
                        .map_or(0, |(i, _)| i),
                    "right" if ctrl => next_word(&self.text, head),
                    "left" => prev,
                    "right" => next,
                    "home" => 0,
                    _ => self.text.len(),
                };
                self.move_to(at, shift);
            }
            "backspace" | "delete" => {
                let r = if !self.selection.is_empty() {
                    self.selection.clone()
                } else if key == "backspace" {
                    prev..head
                } else {
                    head..next
                };
                self.edit(r, "", cx);
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
            self.text[self.selection.clone()].to_string(),
        ));
        cx.stop_propagation();
    }
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        self.copy(&Copy, window, cx);
        self.edit(self.selection.clone(), "", cx);
    }
    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
            self.edit(self.selection.clone(), &text, cx);
        }
        cx.stop_propagation();
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let r = self.byte(r.start)..self.byte(r.end);
        *adjusted = Some(self.unit(r.start)..self.unit(r.end));
        Some(self.text[r].to_string())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.unit(self.selection.start)..self.unit(self.selection.end),
            reversed: self.reversed,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked
            .as_ref()
            .map(|r| self.unit(r.start)..self.unit(r.end))
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let r = r
            .map(|r| self.byte(r.start)..self.byte(r.end))
            .or_else(|| self.marked.take())
            .unwrap_or_else(|| self.selection.clone());
        self.marked = None;
        self.edit(r, text, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let r = r
            .map(|r| self.byte(r.start)..self.byte(r.end))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection.clone());
        let start = r.start;
        let text = text.replace(['\r', '\n'], "");
        self.edit(r, &text, cx);
        self.marked = (!text.is_empty()).then_some(start..start + text.len());
        if let Some(selected) = selected {
            let byte = |unit| {
                let mut count = 0;
                for (i, c) in text.char_indices() {
                    if count + c.len_utf16() > unit {
                        return i;
                    }
                    count += c.len_utf16();
                }
                text.len()
            };
            self.selection = start + byte(selected.start)..start + byte(selected.end);
            self.reversed = false;
        }
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let bounds = self.bounds?;
        let x = self.layout.as_ref()?.x_for_index(self.byte(r.start));
        Some(Bounds::new(
            point(bounds.left() + x - px(self.scroll_x), bounds.top()),
            size(px(1.0), bounds.size.height),
        ))
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let x = p.x - self.bounds?.left() + px(self.scroll_x);
        Some(self.unit(self.layout.as_ref()?.closest_index_for_x(x)))
    }
}

impl Render for TextField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let input = cx.entity();
        let prepaint_input = input.clone();
        let height = if self.compact { px(22.0) } else { px(28.0) };
        let text_size = if self.compact { px(12.0) } else { px(13.0) };
        let line_height = px(20.0);
        div()
            .flex_1()
            .min_w(px(if self.compact { 0.0 } else { 60.0 }))
            .h(height)
            .when(self.compact, |field| field.rounded_sm())
            .when(!self.compact, |field| field.px(px(6.0)))
            .bg(self.background)
            .text_color(self.color)
            .text_size(text_size)
            .overflow_hidden()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|e, ev: &gpui::MouseDownEvent, window, cx| {
                    e.focus.focus(window);
                    if let (Some(bounds), Some(line)) = (e.bounds, e.layout.as_ref()) {
                        let at = line
                            .closest_index_for_x(ev.position.x - bounds.left() + px(e.scroll_x));
                        e.move_to(at, ev.modifiers.shift);
                    }
                    // 输入框自己拿到了焦点就到此为止。不挡住的话，事件继续
                    // 冒泡到外层容器（侧栏会把焦点抢回列表）—— 输入框看着
                    // 被点中了，实际一个字也打不进去。
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let e = prepaint_input.read(cx);
                        let text: gpui::SharedString = if e.text.is_empty() {
                            e.placeholder.into()
                        } else {
                            e.text.clone().into()
                        };
                        let style = window.text_style();
                        let run = gpui::TextRun {
                            len: text.len(),
                            font: style.font(),
                            color: e.color,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let line = window
                            .text_system()
                            .shape_line(text, text_size, &[run], None);
                        let cursor_x = f32::from(line.x_for_index(e.head()));
                        let width = f32::from(bounds.size.width);
                        let scroll = e
                            .scroll_x
                            .min(cursor_x)
                            .max((cursor_x - width + 3.0).max(0.0));
                        (line, scroll)
                    },
                    move |bounds, (line, scroll), window, cx| {
                        let e = input.read(cx);
                        let focus = e.focus.clone();
                        let selection = e.selection.clone();
                        let color = e.color;
                        let origin = point(bounds.left() - px(scroll), bounds.center().y - line_height / 2.0);
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, input.clone()),
                            cx,
                        );
                        if focus.is_focused(window) {
                            let start = line.x_for_index(selection.start);
                            let end = line.x_for_index(selection.end);
                            let mut tint = color;
                            tint.a = 0.22;
                            if !selection.is_empty() {
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(origin.x + start, bounds.top()),
                                        size(end - start, bounds.size.height),
                                    ),
                                    tint,
                                ));
                            } else {
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(origin.x + end, origin.y),
                                        size(px(1.0), line_height),
                                    ),
                                    color,
                                ));
                            }
                        }
                        line.paint(origin, line_height, window, cx).ok();
                        input.update(cx, |e, _| {
                            e.layout = Some(line);
                            e.bounds = Some(bounds);
                            e.scroll_x = scroll;
                        });
                    },
                )
                .w_full()
                .h_full(),
            )
    }
}
