//! 鼠标：点击定位、多击选词选段、拖选、滚轮、滚动条、表格滚动条、中键自动滚动、链接与勾选框。

use std::time::{Duration, Instant};

use antheia_engine::text::Selection;
use cpui::{Response, Ui};

use crate::editor::DocEditor;
use crate::pointer::{AutoScroll, TableDrag};
use crate::scrollbar::Bar;

/// 连击判定：间隔与位移。
const MULTI_CLICK: Duration = Duration::from_millis(500);
const MULTI_SLOP: f32 = 4.0;

/// 连击计数。
#[derive(Default, Clone, Copy)]
pub(crate) struct Clicks {
    at: Option<(Instant, f32, f32)>,
    count: u32,
}

impl Clicks {
    fn press(&mut self, x: f32, y: f32) -> u32 {
        let now = Instant::now();
        let again = self.at.is_some_and(|(t, x0, y0)| now - t < MULTI_CLICK && (x - x0).abs() < MULTI_SLOP && (y - y0).abs() < MULTI_SLOP);
        self.count = if again { self.count + 1 } else { 1 };
        self.at = Some((now, x, y));
        self.count
    }
}

impl DocEditor {
    pub(crate) fn pointer(&mut self, ui: &mut Ui<'_>, resp: &Response) {
        let notch = notch_px(ui);
        let input = ui.input();
        let Some((px, py)) = input.pointer else { return self.leave() };
        let a = self.area;
        let inside = resp.hovered();
        let (pressed, released, down) = (input.pressed, input.released, input.down);
        let (mid_press, mid_release, mid_down) = (input.middle_pressed, input.middle_released, input.middle_down);
        let (shift, ctrl) = (input.shift, input.command);
        let lines = input.scroll_notches;
        // 滚轮一格折成 40：cpui 按系统“每格滚几行”给出距离，这里换回编辑器自己的步长。
        let per = if lines { 40.0 / notch } else { 1.0 };
        let (dx, dy) = (input.scroll_x * per, input.scroll * per);
        let secondary = input.secondary;
        let (cx, cy) = (px - self.origin.0, py - self.origin.1);
        let mut dirty = false;

        // 自动滚动中：指针决定速度；任意键退出，按住中键拖动则松开即停。
        if self.auto_scroll.is_some() {
            if pressed || mid_press || secondary || (mid_release && self.auto_scroll.is_some_and(|s| s.held)) {
                self.auto_scroll = None;
            } else if let Some(s) = self.auto_scroll.as_mut() {
                s.moved(py, mid_down);
            }
            self.revision += 1;
            return;
        }
        if inside && mid_press {
            self.auto_scroll = Some(AutoScroll::new(px, py));
            self.revision += 1;
            return;
        }
        if inside && secondary {
            self.want_focus = true;
            // 右键落在选区外：光标先移过去，菜单作用在点到的地方。
            let sel = self.engine.buffer().selection();
            if let Some(at) = self.source_at(px, py)
                && !(sel.start()..=sel.end()).contains(&at)
            {
                self.engine.set_selection(Selection::caret(at));
            }
            self.context_request = Some((px, py));
            self.revision += 1;
        }

        if pressed && inside {
            dirty = true;
            self.press(px, py, cx, cy, shift, ctrl);
        } else if down {
            dirty |= self.drag_to(px, py, cx, cy);
        } else if !down && !pressed {
            // 悬停：表格滚动条、链接提示、右缘滚动条变粗。
            let near = inside && Bar::is_near(a, px);
            let table = inside.then(|| self.engine.table_bar_at(cx, cy)).flatten().map(|b| (b.block, b.index));
            let link = inside.then(|| self.engine.laid().and_then(|l| l.link_at(cx, cy))).flatten().map(|u| (u.to_string(), px, py));
            let changed = self.table_hover != table || self.link_hover.as_ref().map(|l| &l.0) != link.as_ref().map(|l| &l.0);
            self.table_hover = table;
            self.link_hover = link;
            if self.bar.hover(near) {
                self.visual += 1;
            }
            dirty |= changed;
        }
        if released {
            dirty |= self.release();
        }
        if inside && (dx != 0.0 || dy != 0.0) {
            // 滚动不算内容变化（整块搬移）；横着滚表格才是。
            if self.wheel(cx, cy, dx, dy, lines, shift) {
                dirty = true;
            }
        }
        if dirty {
            self.revision += 1;
        }
    }

    fn leave(&mut self) {
        if self.link_hover.take().is_some() || self.table_hover.take().is_some() || self.bar.hover(false) {
            self.revision += 1;
        }
    }

    fn press(&mut self, px: f32, py: f32, cx: f32, cy: f32, shift: bool, ctrl: bool) {
        // 滚动条：按在滑块上开始拖，按在轨道上跳过去。
        if Bar::is_near(self.area, px)
            && let Some((top, len)) = Bar::thumb(self.area, self.scroll_y, self.bar.content)
        {
            if !(top..top + len).contains(&py) {
                self.scroll_y += (py - (top + len / 2.0)) * Bar::drag_ratio(self.area, self.bar.content);
            }
            self.glide = None;
            self.bar.drag = Some((py, self.scroll_y));
            return;
        }
        // 宽表格底下的滚动条：按在滑块上拖，按在轨道上先跳过去再拖。
        if let Some(mut bar) = self.engine.table_bar_at(cx, cy) {
            let (left, len) = bar.thumb();
            if !(left..left + len).contains(&cx) {
                let to = bar.offset + (cx - (left + len / 2.0)) * bar.ratio();
                self.engine.set_table_offset(bar.block, bar.index, to);
                bar.offset = to.clamp(0.0, bar.max);
            }
            self.table_drag = Some(TableDrag { bar, x0: cx, from: bar.offset });
            return;
        }
        self.want_focus = true;
        self.ime.forget();
        if self.crop_down(cx, cy) {
            return;
        }
        if let Some(laid) = self.engine.laid() {
            if ctrl && let Some(url) = laid.link_at(cx, cy) {
                self.link_request = Some(url.to_string());
                return;
            }
            if let Some(src) = laid.check_at(cx, cy) {
                // 勾选不动光标、不滚动。
                self.engine.toggle_task(src);
                return;
            }
        }
        let Some(at) = self.source_at(px, py) else { return };
        match self.clicks.press(px, py) {
            2 => {
                self.engine.select_word(at);
                self.drag_anchor = None;
                return self.touched(false);
            }
            n if n >= 3 => {
                self.engine.select_paragraph(at);
                self.drag_anchor = None;
                return self.touched(false);
            }
            _ => {}
        }
        let at = if shift { at } else { self.past_heading_marks(at) };
        let sel = self.engine.buffer().selection();
        let anchor = if shift { sel.anchor } else { at };
        self.engine.set_selection(Selection::new(anchor, at));
        self.drag_anchor = Some(anchor);
        self.drag_from = ((px, py), false);
        self.engine.dragging = true;
        self.goal_x = None;
        self.caret.poke();
    }

    fn drag_to(&mut self, px: f32, py: f32, cx: f32, cy: f32) -> bool {
        if let Some((y0, from)) = self.bar.drag {
            self.scroll_y = from + (py - y0) * Bar::drag_ratio(self.area, self.bar.content);
            self.visual += 1;
            return false;
        }
        if let Some(d) = self.table_drag {
            self.engine.set_table_offset(d.bar.block, d.bar.index, d.from + (cx - d.x0) * d.bar.ratio());
            return true;
        }
        if self.crop_move(cx, cy) {
            return true;
        }
        let ((x0, y0), moved) = self.drag_from;
        if !moved {
            if (px - x0).hypot(py - y0) < 4.0 {
                return false;
            }
            self.drag_from.1 = true;
        }
        let (Some(anchor), Some(at)) = (self.drag_anchor, self.source_at(px, py)) else { return false };
        self.engine.set_selection(Selection::new(anchor, at));
        // 拖出视口上下沿：跟着滚，选区能一直延伸。
        let (top, bottom) = (self.area.y, self.area.y + self.area.h);
        if py < top {
            self.scroll_y = (self.scroll_y - (top - py).min(60.0)).max(0.0);
            self.animating = true;
        } else if py > bottom {
            self.scroll_y += (py - bottom).min(60.0);
            self.animating = true;
        }
        true
    }

    fn release(&mut self) -> bool {
        let mut dirty = self.table_drag.take().is_some();
        self.drag_anchor = None;
        dirty |= self.bar.drag.take().is_some();
        dirty |= std::mem::take(&mut self.engine.dragging);
        dirty |= self.crop_up();
        dirty
    }

    /// 滚轮；滚动了宽表格（内容变了）时返回 `true`。
    fn wheel(&mut self, cx: f32, cy: f32, dx: f32, dy: f32, lines: bool, shift: bool) -> bool {
        self.link_hover = None;
        // 横向滑动或按住 Shift 滚轮：先给指针下的宽表格。
        if dx != 0.0 && (shift || dx.abs() > dy.abs()) && self.engine.scroll_table(cx, cy, dx) {
            return true;
        }
        if dy == 0.0 {
            return false;
        }
        // 鼠标滚轮按格跳，平滑地滑过去；触控板本来就是逐像素的，直接跟手。
        let step = if lines { dy / 40.0 * self.base * 1.6 * 3.0 } else { dy };
        if lines && !antheia_theme::motion::reduced() {
            let goal = self.glide.map_or(self.scroll_y, |g| g.0) + step;
            let last = self.glide.map_or(std::time::Instant::now(), |g| g.1);
            self.glide = Some((goal, last, self.scroll_y));
        } else {
            self.glide = None;
            self.scroll_y += step;
        }
        false
    }

    /// 点在标题的 `#` 标记上：光标放到标题文字开头。
    fn past_heading_marks(&self, at: usize) -> usize {
        if !self.engine.live {
            return at;
        }
        let b = self.engine.buffer();
        let line = b.line_range(b.line_of(at));
        let text = b.slice(line.clone()).into_owned();
        let body = text.trim_start_matches(' ');
        let hashes = body.bytes().take_while(|&b| b == b'#').count();
        if !(1..=6).contains(&hashes) || !body[hashes..].starts_with(' ') {
            return at;
        }
        let marks = line.start + text.len() - body.len() + hashes + 1;
        if at < marks { marks.min(line.end) } else { at }
    }

    /// 窗口坐标处的原文位置。
    pub(crate) fn source_at(&self, px: f32, py: f32) -> Option<usize> {
        let (ox, oy) = self.origin;
        // 落在露出的标记中间（两个 `*` 之间）时靠到近的一边。
        let at = self.engine.laid()?.hit(px - ox, py - oy)?.source?;
        Some(self.engine.snap_caret(at))
    }
}

/// cpui 里滚轮一格（系统默认 3 行）的逻辑像素：界面正文行高的 3 倍，与 cpui 的算法一致。
fn notch_px(ui: &Ui<'_>) -> f32 {
    let size = ui.theme().font_size;
    let m = ui.font_system().metrics(cpui::Font::ui(size));
    3.0 * (size * 1.5).max((m.ascent + m.descent).ceil()).round()
}
