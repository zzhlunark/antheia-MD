//! 每帧的两半：[`DocEditor::show`] 在界面描述时处理输入、排版、滚动；[`DocEditor::paint`]
//! 在绘制时把可见块画到帧上。光标、选区和输入法候选窗读同一份排版结果。

use std::time::Duration;

use cpui::{CursorIcon, Frame, Rect, Response, Sizing, Ui};

use crate::editor::{DocEditor, MAX_COLUMN, PAD_BOTTOM_RATIO, PAD_TOP, PAD_X};
use crate::measure::CpuiMeasure;
use crate::paint::{color, paint_block};
use crate::scrollbar::Bar;

/// 光标呼吸时的重画间隔。
const BREATH_TICK: Duration = Duration::from_millis(40);

impl DocEditor {
    /// 描述编辑区：`tag` 是交给 `App::paint` 的标记。外壳在描述界面时每帧调用一次。
    ///
    /// 返回编辑区的响应；没被编辑器用掉的按键留在 `ui.input().shortcuts` 里给外壳当命令。
    pub fn show(&mut self, ui: &mut Ui<'_>, tag: u32, width: impl Into<Sizing>, height: impl Into<Sizing>) -> (Response, Vec<cpui::Shortcut>) {
        let mut area = ui.custom_area(tag, width, height).opaque();
        if !self.engine.readonly {
            area = area.ime();
        } else {
            area = area.focusable();
        }
        let declared = self.paint_key();
        let resp = area.revision(declared).response();
        if std::mem::take(&mut self.want_focus) {
            ui.focus(&resp);
        }
        self.area = resp.rect();
        if self.focused != resp.focused() {
            self.focused = resp.focused();
            self.caret.poke();
            self.revision += 1;
        }
        let mut rest = Vec::new();
        if resp.focused() && !self.modal {
            let keys: Vec<cpui::Shortcut> = ui.input().shortcuts.clone();
            let composing = !ui.input().preedit.is_empty();
            for s in keys {
                // 组字时的按键归输入法；空格和不带修饰键的字符走文字通道。
                let plain_char = matches!(s.key, cpui::KeyCode::Char(_) | cpui::KeyCode::Named(cpui::Key::Space)) && !(s.mods.ctrl || s.mods.cmd || s.mods.alt);
                if composing || plain_char {
                    continue;
                }
                if self.passes(s) || !self.on_key(s) {
                    rest.push(s);
                }
            }
            // Ctrl+V 时 cpui 把剪贴板文字当键入送来；粘贴由外壳按剪贴板内容另行处理。
            let pasting = ui.input().shortcuts.iter().any(|s| (s.mods.ctrl || s.mods.cmd) && s.key == cpui::KeyCode::Char('v'));
            if !self.engine.readonly && !pasting {
                self.take_text(ui, &resp);
            }
        } else {
            rest = ui.input().shortcuts.clone();
        }
        self.pointer(ui, &resp);
        self.layout(ui);
        if self.pump_images(ui.scale_factor()) {
            self.revision += 1;
        }
        if resp.focused()
            && let Some((x, y, h)) = self.engine.laid().and_then(|l| l.point_of(self.engine.buffer().selection().head))
        {
            let (ox, oy) = self.origin;
            ui.set_ime_caret(&resp, Rect::new(ox + x - self.area.x, oy + y - self.area.y, 2.0, h));
        }
        self.set_cursor(ui, &resp);
        if self.animating {
            ui.request_repaint();
            self.visual += 1;
        } else if self.focused && self.caret.breathing() && self.engine.buffer().selection().is_empty() {
            ui.request_repaint_after(BREATH_TICK);
            self.visual += 1;
        }
        if self.paint_key() != declared {
            ui.request_repaint();
        }
        // 只滚动了（或只有光标、滚动条在变）：整块搬移像素，只画新露出的一条与原地绘制的部分。
        if let Some((rev, scroll, area)) = self.painted
            && rev == self.revision
            && area == self.area
            && self.crop.is_none()
        {
            let dy = self.scroll_y - scroll;
            let fixed = self.fixed_rects();
            ui.custom_scrolled(&resp, dy, fixed);
        }
        (resp, rest)
    }

    /// 文字与输入法：组字串真的写进正文（随排版显示），上屏时替换。
    fn take_text(&mut self, ui: &mut Ui<'_>, resp: &Response) {
        let Some(ime) = ui.ime_on(resp) else { return };
        let (text, preedit, cursor) = (ime.text().to_string(), ime.preedit().to_string(), ime.preedit_cursor());
        let typing = self.typing;
        let mut changed = false;
        if !text.is_empty() {
            self.ime.commit(&mut self.engine, None, &text.replace("\r\n", "\n"), typing);
            self.preedit.clear();
            changed = true;
        }
        if preedit != self.preedit {
            if preedit.is_empty() {
                if self.ime.marked().is_some() {
                    self.ime.set_marked(&mut self.engine, None, "", None);
                    self.ime.unmark(&self.engine);
                }
            } else {
                self.ime.set_marked(&mut self.engine, None, &preedit, cursor);
            }
            self.preedit = preedit;
            changed = true;
        }
        if changed {
            self.goal_x = None;
            self.follow = true;
            self.caret.poke();
            self.revision += 1;
        }
    }

    /// 按区域宽度定版心，排版（按块复用，未变时零开销），再处理跟随光标与平滑滚动。
    fn layout(&mut self, ui: &mut Ui<'_>) {
        let a = self.area;
        let (w, h) = (a.w, a.h);
        let column = (w - 2.0 * PAD_X).clamp(200.0, MAX_COLUMN);
        let left = a.x + ((w - column) / 2.0).max(PAD_X.min(w / 2.0));
        self.key.width = column;
        self.key.base = self.base;
        let (key, theme) = (self.key, self.theme.clone());
        let mut m = CpuiMeasure { fonts: ui.font_system() };
        let height = self.engine.layout(key, &theme, &mut m).height;
        self.viewport_h = h;
        let before = self.scroll_y;
        // 视口跟随光标：光标出了视口上下各 15% 的安全区才滚，滚到恰好进入。
        let max_scroll = (height + PAD_TOP + h * PAD_BOTTOM_RATIO - h).max(0.0);
        if self.follow && h > 0.0 {
            self.follow = false;
            self.engine.reveal_caret_in_table();
            if let Some((_, y, ch)) = self.engine.caret_point() {
                let (top, bottom) = (self.scroll_y + h * 0.15, self.scroll_y + h * 0.85);
                let y = y + PAD_TOP;
                if y < top {
                    self.scroll_y = y - h * 0.15;
                } else if y + ch > bottom {
                    self.scroll_y = y + ch - h * 0.85;
                }
            }
        }
        self.animating = false;
        if let Some((goal, last, wrote)) = self.glide {
            let goal = goal.clamp(0.0, max_scroll);
            if (self.scroll_y - wrote).abs() > 0.5 {
                self.glide = None;
            } else {
                let now = std::time::Instant::now();
                let dt = now.duration_since(last).as_secs_f32().min(0.05);
                let k = 1.0 - (-dt / 0.055).exp();
                let d = goal - self.scroll_y;
                if d.abs() < 0.5 {
                    self.scroll_y = goal;
                    self.glide = None;
                } else {
                    self.scroll_y += d * k.max(0.15);
                    self.glide = Some((goal, now, self.scroll_y));
                    self.animating = true;
                }
            }
        }
        if let Some(a) = self.auto_scroll.as_mut() {
            self.glide = None;
            self.scroll_y += a.step();
            self.animating = true;
        }
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
        if let Some(g) = self.glide.as_mut() {
            g.2 = self.scroll_y;
        }
        self.bar.content = max_scroll + h;
        if self.bar.heat().1 {
            self.animating = true;
        }
        // 滚动位置落在整物理像素上，搬移像素才不会糊。
        let scale = ui.scale_factor().max(1.0);
        self.scroll_y = (self.scroll_y * scale).round() / scale;
        let _ = before;
        self.origin = (left, a.y + PAD_TOP - self.scroll_y);
        // 光标还在缓动：要下一帧。
        if let Some(t) = self.engine.laid().and_then(|l| l.point_of(self.engine.buffer().selection().head))
            && self.caret.moving(t)
        {
            self.animating = true;
        }
    }

    /// 鼠标形状：勾选框、按住 Ctrl 时的链接是手形，其余是文字光标。
    fn set_cursor(&self, ui: &mut Ui<'_>, resp: &Response) {
        let Some((px, py)) = ui.pointer().filter(|_| resp.hovered() || self.drag_anchor.is_some()) else { return };
        let (x, y) = (px - self.origin.0, py - self.origin.1);
        let ctrl = ui.input().command;
        let hand = self.engine.laid().is_some_and(|l| l.check_at(x, y).is_some() || ctrl && l.link_at(x, y).is_some());
        let on_bar = Bar::is_near(self.area, px) && Bar::thumb(self.area, self.scroll_y, self.bar.content).is_some()
            || self.bar.drag.is_some()
            || self.table_drag.is_some()
            || self.table_hover.is_some();
        let icon = if self.auto_scroll.is_some() {
            CursorIcon::ResizeVertical
        } else if on_bar {
            CursorIcon::Default
        } else if hand {
            CursorIcon::Pointer
        } else {
            CursorIcon::Text
        };
        ui.set_cursor(icon);
    }

    /// 画编辑区：底色 → 选区 → 可见块 → 光标 → 滚动条。`rect` 是 `App::paint` 给的区域。
    pub fn paint(&mut self, frame: &mut Frame<'_>, rect: Rect) {
        frame.rect(rect, color(self.theme.surface));
        let clip = rect;
        let Some(laid) = self.engine.laid() else { return };
        let (ox, oy) = self.origin;
        let (vy0, vy1) = (self.scroll_y - PAD_TOP, self.scroll_y - PAD_TOP + rect.h);
        let sel = self.engine.buffer().selection();
        for (x, y, w, h) in laid.selection_rects(sel.start(), sel.end()) {
            frame.rect_clipped(Rect::new(ox + x, oy + y, w, h), 3.0, color(self.palette.selection), clip);
        }
        if let Some((i, rows)) = self.engine.doomed_rows()
            && let (Some((_, block)), Some(top)) = (laid.blocks.get(i), laid.tops.get(i))
        {
            crate::paint::doomed_rows(frame, block, rows, (ox, oy + top), color(self.palette.doomed), clip);
        }
        let window_src = laid.source_window(vy0, vy1);
        for r in self.highlights.iter().filter(|r| r.end >= window_src.start && r.start <= window_src.end) {
            for (x, y, w, h) in laid.selection_rects(r.start, r.end) {
                frame.rect_clipped(Rect::new(ox + x, oy + y, w, h), 2.0, color(self.palette.find), clip);
            }
        }
        // 组字中的文字：底部 1.5px 下划线，提示尚未上屏。
        if let Some(m) = self.ime.marked() {
            for (x, y, w, h) in laid.selection_rects(m.start, m.end) {
                frame.rect_clipped(Rect::new(ox + x, oy + y + h - 2.0, w, 1.5), 0.0, color(self.palette.preedit), clip);
            }
        }
        let first = laid.block_at(vy0);
        let mut items = Vec::new();
        let muted = self.theme.muted;
        let failed = |p: &std::path::Path| self.engine.image_failed(p);
        for i in first..laid.blocks.len() {
            let top = laid.tops[i];
            if top > vy1 {
                break;
            }
            let block = &laid.blocks[i].1;
            block.visible(vy0 - top, vy1 - top, &mut items);
            let at = (ox, oy + top);
            if block.scrolls.is_empty() {
                paint_block(frame, &self.images, &failed, &self.palette, block, &items, at, muted, clip);
            } else {
                // 宽表格：滚动区里的项裁在显示范围内，底下画一条细滚动条。
                let (inside, outside): (Vec<u32>, Vec<u32>) = items.iter().partition(|&&i| block.scroller_of(i as usize).is_some());
                paint_block(frame, &self.images, &failed, &self.palette, block, &outside, at, muted, clip);
                for (k, s) in block.scrolls.iter().enumerate() {
                    let mine: Vec<u32> = inside.iter().copied().filter(|&i| block.scroller_of(i as usize) == Some(k)).collect();
                    let r = Rect::new(ox + s.rect.x, oy + top + s.rect.y, s.rect.w, s.rect.h);
                    let inner = r.intersect(clip);
                    paint_block(frame, &self.images, &failed, &self.palette, block, &mine, at, muted, inner);
                    let hot = self.table_hover == Some((i, k)) || self.table_drag.is_some_and(|d| d.bar.block == i && d.bar.index == k);
                    crate::scrollbar::paint_horizontal(frame, r, clip, s.offset, s.max(), s.content, hot, &self.palette);
                }
            }
        }
        self.paint_crop(frame, clip);
        // 光标：2px、强调色、圆头；缓动追上目标，停下后呼吸；有选区或在组字时不画。
        if self.focused
            && !self.covered
            && sel.is_empty()
            && self.ime.marked().is_none()
            && let Some(target) = laid.point_of(sel.head)
        {
            let ((x, y, h), moving) = self.caret.step(target);
            let alpha = if moving { 1.0 } else { self.caret.alpha() };
            let c = self.palette.caret;
            let r = Rect::new(ox + x - 1.0, oy + y, 2.0, h);
            frame.rect_clipped(r, 1.0, color(c.alpha(c.a * alpha)), clip);
            self.caret_drawn = Some(r);
        } else {
            self.caret_drawn = None;
        }
        self.painted = Some((self.revision, self.scroll_y, rect));
        self.bar.paint(frame, rect, self.scroll_y, self.bar.content, &self.palette);
        if let Some(a) = self.auto_scroll {
            a.paint(frame, &self.palette, self.theme.surface, clip);
        }
    }

    /// 交给 cpui 的绘制版本：内容、滚动位置、原地绘制的部分，任何一个变了都要重画。
    fn paint_key(&self) -> u64 {
        self.revision.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ u64::from(self.scroll_y.to_bits()).rotate_left(20) ^ self.visual.rotate_left(44)
    }

    /// 原地绘制、不随正文移动的部分：右缘滚动条、光标（上次画的位置与这次的目标）、自动滚动标记。
    fn fixed_rects(&self) -> Vec<Rect> {
        let a = self.area;
        let mut v = vec![Rect::new(a.x + a.w - 16.0, a.y, 16.0, a.h)];
        let grow = |r: Rect| Rect::new(r.x - 2.0, r.y - 2.0, r.w + 4.0, r.h + 4.0);
        if let Some(r) = self.caret_drawn {
            v.push(grow(r));
        }
        if let Some((x, y, h)) = self.engine.laid().and_then(|l| l.point_of(self.engine.buffer().selection().head)) {
            let (ox, oy) = self.origin;
            let now = Rect::new(ox + x - 1.0, oy + y, 2.0, h);
            // 缓动途中光标在上次与目标之间：把两处连成一块。
            let r = match self.caret_drawn {
                Some(d) => {
                    let (x0, y0) = (d.x.min(now.x), d.y.min(now.y));
                    Rect::new(x0, y0, (d.x + d.w).max(now.x + now.w) - x0, (d.y + d.h).max(now.y + now.h) - y0)
                }
                None => now,
            };
            v.push(grow(r));
        }
        if let Some(s) = self.auto_scroll {
            v.push(Rect::new(s.origin.0 - 16.0, s.origin.1 - 16.0, 32.0, 32.0));
        }
        v
    }
}

impl DocEditor {
    /// `s` 是否在交给外壳的组合键里（字母不分大小写，macOS 区分 Cmd 与 Ctrl）。
    fn passes(&self, s: cpui::Shortcut) -> bool {
        let norm = |mut s: cpui::Shortcut| {
            if let cpui::KeyCode::Char(c) = s.key {
                s.key = cpui::KeyCode::Char(c.to_ascii_lowercase());
            }
            if !cfg!(target_os = "macos") {
                s.mods.ctrl |= s.mods.cmd;
                s.mods.cmd = false;
            }
            s
        };
        let s = norm(s);
        self.passthrough.iter().any(|&p| norm(p) == s)
    }
}
