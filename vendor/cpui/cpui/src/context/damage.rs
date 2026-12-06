//! Render hints and partial redraw: finds changed areas by comparing node paint between frames.

use std::hash::{Hash, Hasher};
use std::ops::Range;

use cpui_render::{Color, Font, Rect, Renderer};

use super::{Context, exact_scale};
use crate::element::{Cmd, Content};
use crate::id::{FxHasher, Id};
use crate::layout::NONE;
use crate::style::Direction;

/// Maximum number of base rects.
const BASE_LIMIT: usize = 256;

/// About how many times more a shadow costs to draw than to copy, per pixel. On the reference
/// machine, the shadows of a 6K feed of cards draw in 6.8 ms, and its pixels copy in 0.76 ms.
const SHADOW_COST: f32 = 8.0;

/// What a node paints in a frame, compared with the next frame to find what changed.
#[derive(Clone, Copy)]
pub(super) struct Paint {
    /// Where it paints.
    ink: Rect,
    rect: Rect,
    /// Hash of what it paints, wherever it is.
    look: u64,
    /// Hash of what it paints and where.
    hash: u64,
    parent: u32,
    /// Pinned to its parent, as a scrollbar is, so it does not move with scrolled content.
    pinned: bool,
}

/// A scroll area as drawn, to find whether only its content moved since the last frame.
#[derive(Clone, Copy)]
pub(super) struct Scrolled {
    id: Id,
    /// Its node and the end of its subtree.
    nodes: (u32, u32),
    rect: Rect,
    clip: Rect,
    offset: f32,
    horizontal: bool,
    /// The look of its own node.
    look: u64,
}

/// A scroll area whose content moved by whole physical pixels since the last frame.
struct Moved {
    /// Its subtree now and in the last frame.
    now: Range<usize>,
    before: Range<usize>,
    clip: Rect,
    /// In logical pixels, and in physical ones to compare positions.
    by: (f32, f32),
    by_px: (i32, i32),
}

impl Context {
    /// Declares areas needing no background fill: large opaque canvases and base rects.
    pub(super) fn declare_hints(&mut self, renderer: &mut Renderer) {
        let n = self.tree.nodes.len();
        self.base.clear();
        self.based.clear();
        self.chain.clear();
        let mut base_area = 0.0;
        let (w, h) = renderer.logical_size();
        let window = Rect::new(0.0, 0.0, w, h);
        for i in 0..n {
            let node = &self.tree.nodes[i];
            let style = &node.style;
            let plain = style.background.is_some_and(|c| c.a >= 1.0)
                && style.radius == 0.0
                && style.border.is_none()
                && style.outset() == 0.0
                && self.opacities[i] >= 1.0;
            let parent_ok = node.parent == NONE || self.chain[node.parent as usize];
            // Overlays draw last and cannot be a base.
            let ok = parent_ok && node.float.is_none() && (style.background.is_none() || plain);
            self.chain.push(ok);
            let take = ok && plain && i != 0;
            self.based.push(take);
            if take && let Some(color) = style.background {
                // Only the visible part in scroll areas.
                let rect = node.rect.intersect(self.clips[i]).intersect(window);
                if rect.w > 0.0 && rect.h > 0.0 {
                    self.base.push((rect, color));
                    base_area += rect.w * rect.h;
                }
            }
        }
        // Too many base rects cost more than drawing them one by one.
        if self.base.len() > BASE_LIMIT {
            self.base.clear();
            self.based.iter_mut().for_each(|b| *b = false);
            base_area = 0.0;
        }

        // Faded content blends with what is under it, so it covers nothing.
        let cover = (self.opaque.iter().map(|&i| i as usize))
            .filter(|&i| self.opacities[i] >= 1.0)
            .map(|i| self.tree.nodes[i].rect.intersect(self.clips[i]).intersect(window))
            .max_by(|a, b| (a.w * a.h).total_cmp(&(b.w * b.h)));
        match cover {
            Some(rect) if rect.w * rect.h > base_area => {
                self.base.clear();
                self.based.iter_mut().for_each(|b| *b = false);
                renderer.cover_next_frame(rect);
            }
            _ => renderer.base_next_frame(&self.base),
        }
    }

    /// Declares old and new paint rects of changed nodes and returns the declared area. A theme or
    /// window size change redraws everything, as does a renderer that draws the frame whole.
    pub(super) fn declare_damage(&mut self, renderer: &mut Renderer) -> f32 {
        self.paints.clear();
        for i in 0..self.tree.nodes.len() {
            let paint = self.paint(i);
            self.paints.push(paint);
        }
        self.scrolled.clear();
        for &(id, node) in &self.scrollers {
            let n = &self.tree.nodes[node as usize];
            self.scrolled.push(Scrolled {
                id,
                nodes: (node, n.end),
                rect: n.rect,
                clip: self.clips[node as usize],
                offset: n.scroll,
                horizontal: n.style.direction == Direction::Row,
                look: self.paints[node as usize].look,
            });
        }
        let (w, h) = renderer.logical_size();
        if renderer.is_invalidated() || self.painted_with != Some((self.theme, (w, h))) {
            return w * h;
        }
        if let Some(moved) = self.moved_area(renderer) {
            return self.declare_moved(renderer, &moved);
        }

        let mut area = 0.0;
        let blit = self.custom_blit(renderer, &mut area);
        let n = self.paints.len().max(self.painted.len());
        for i in 0..n {
            let (now, before) = (self.paints.get(i), self.painted.get(i));
            if let (Some(a), Some(b)) = (now, before)
                && a.hash == b.hash
            {
                continue;
            }
            if blit == Some(i) {
                continue;
            }
            // Count an unmoved rect once.
            let moved = before.filter(|b| now.is_none_or(|a| a.ink != b.ink));
            for entry in now.into_iter().chain(moved) {
                let rect = entry.ink;
                if rect.w > 0.0 && rect.h > 0.0 {
                    renderer.damage_next_frame(rect);
                    area += rect.w * rect.h;
                }
            }
        }
        if area == 0.0 {
            // Nothing changed: declare an empty area so only buffer rotation misses are redrawn.
            renderer.damage_next_frame(Rect::new(0.0, 0.0, 0.0, 0.0));
        }
        area
    }

    /// A custom area that scrolled its own content (antheia patch): copies its pixels by whole
    /// physical pixels and declares the strip that comes into view and the rects it draws in
    /// place. Returns the area's node, whose own change is then covered.
    fn custom_blit(&mut self, renderer: &mut Renderer, area: &mut f32) -> Option<usize> {
        let (id, dy, fixed) = self.custom_scroll.take()?;
        if self.top_layer > 0 || renderer.wallpaper().is_some() || !exact_scale(self.scale) {
            return None;
        }
        let node = self.widgets.iter().find(|w| w.0 == id)?.1 as usize;
        let (now, before) = (self.paints.get(node)?, self.painted.get(node)?);
        if now.rect != before.rect || now.ink != before.ink {
            return None;
        }
        let (w, h) = renderer.logical_size();
        let clip = self.clips[node].intersect(now.rect).intersect(Rect::new(0.0, 0.0, w, h));
        let px = dy * self.scale;
        if !visible(clip) || (px - px.round()).abs() > 1e-3 || dy.abs() >= clip.h * 0.8 {
            return None;
        }
        // Nothing else may be drawn over the area.
        let end = self.tree.nodes[node].end as usize;
        if (end..self.tree.nodes.len()).any(|i| visible(self.reach(i, self.text_pad(i)).intersect(clip))) {
            return None;
        }
        // Without a move only the rects drawn in place change, such as a breathing caret.
        let strip = if dy > 0.0 { Rect::new(clip.x, clip.y + clip.h - dy, clip.w, dy) } else { Rect::new(clip.x, clip.y, clip.w, -dy) };
        if dy != 0.0 {
            renderer.scroll_next_frame(clip, 0.0, -dy);
        }
        for r in std::iter::once(strip).filter(|_| dy != 0.0).chain(fixed) {
            let r = r.intersect(clip);
            if visible(r) {
                renderer.damage_next_frame(r);
                *area += r.w * r.h;
            }
        }
        Some(node)
    }

    /// The one scroll area whose content alone moved since the last frame, by whole physical
    /// pixels, if copying its pixels is right and pays: nothing is drawn over it, nothing but
    /// plain backgrounds behind it, and shadows cover enough of it to cost more to draw again than
    /// to copy. Other content draws faster than its pixels are copied.
    fn moved_area(&self, renderer: &Renderer) -> Option<Moved> {
        if self.top_layer > 0 || renderer.wallpaper().is_some() || !exact_scale(self.scale) {
            return None;
        }
        let mut scrolled = self.scrolled.iter().filter_map(|now| {
            let before = self.scrolled_before.iter().find(|before| before.id == now.id)?;
            (now.offset != before.offset).then_some((now, before))
        });
        let (now, before) = scrolled.next()?;
        let same = |s: &Scrolled| (s.rect, s.clip, s.horizontal, s.look);
        if scrolled.next().is_some() || same(now) != same(before) {
            return None;
        }
        let (start, end) = (now.nodes.0 as usize, now.nodes.1 as usize);
        let style = &self.tree.nodes[start].style;
        // Its own background and edges stay in place.
        let plain = matches!(self.elements[start], Content::Box)
            && style.radius == 0.0
            && style.border.is_none()
            && style.outset() == 0.0
            && self.opacities[start] >= 1.0;
        let (w, h) = renderer.logical_size();
        let clip = now.clip.intersect(Rect::new(0.0, 0.0, w, h));
        let delta = before.offset - now.offset;
        let px = delta * self.scale;
        if !plain || !visible(clip) || px.round() == 0.0 || (px - px.round()).abs() > 1e-3 {
            return None;
        }
        let covers = |i: usize| visible(self.reach(i, self.text_pad(i)).intersect(clip));
        if (end..self.tree.nodes.len()).any(covers) {
            return None;
        }
        if !style.background.is_some_and(|c| c.a >= 1.0) {
            let behind = |k: usize| {
                let node = &self.tree.nodes[k];
                let r = node.rect;
                let around = r.x <= clip.x
                    && r.y <= clip.y
                    && r.right() >= clip.right()
                    && r.bottom() >= clip.bottom();
                around
                    && matches!(self.elements[k], Content::Box)
                    && node.style.radius == 0.0
                    && node.style.border.is_none()
                    && node.style.outset() == 0.0
            };
            if (0..start).any(|k| covers(k) && !behind(k)) {
                return None;
            }
        }
        let area = |r: Rect| r.w * r.h;
        let shadowed: f32 = (start + 1..end)
            .filter(|&i| self.tree.nodes[i].style.shadow.is_some())
            .map(|i| area(self.reach(i, 0.0).intersect(clip)))
            .sum();
        if shadowed * SHADOW_COST < area(clip) {
            return None;
        }
        let (by, by_px) = if now.horizontal {
            ((delta, 0.0), (px.round() as i32, 0))
        } else {
            ((0.0, delta), (0, px.round() as i32))
        };
        let before = before.nodes.0 as usize..before.nodes.1 as usize;
        Some(Moved {
            now: start..end,
            before,
            clip,
            by,
            by_px,
        })
    }

    /// Declares the move of `moved` and what changed around it and within it, and returns the
    /// declared area.
    fn declare_moved(&self, renderer: &mut Renderer, moved: &Moved) -> f32 {
        let Moved {
            now,
            before,
            clip,
            by,
            by_px,
        } = moved;
        renderer.scroll_next_frame(*clip, by.0, by.1);
        // What comes into view.
        let mut area = by.0.abs() * clip.h + by.1.abs() * clip.w;
        let mut add = |rect: Rect| {
            if visible(rect) {
                renderer.damage_next_frame(rect);
                area += rect.w * rect.h;
            }
        };

        // Outside the area, nodes pair up by index, from the start and from the end.
        let mut outside = |a: Option<&Paint>, b: Option<&Paint>| match (a, b) {
            (Some(a), Some(b)) if a.hash == b.hash => {}
            (a, b) => a.into_iter().chain(b).for_each(|p| add(p.ink)),
        };
        for i in 0..now.start.max(before.start) {
            let a = (i < now.start).then(|| &self.paints[i]);
            outside(a, (i < before.start).then(|| &self.painted[i]));
        }
        let tails = (self.paints.len() - now.end, self.painted.len() - before.end);
        for k in 0..tails.0.max(tails.1) {
            let a = (k < tails.0).then(|| &self.paints[now.end + k]);
            outside(a, (k < tails.1).then(|| &self.painted[before.end + k]));
        }

        // Inside, a virtual list or a tree may add and drop rows at the ends, which shifts the
        // indices of all others: find the shift from a few nodes in view.
        let inner = (now.start + 1..now.end, before.start + 1..before.end);
        let scale = self.scale;
        let shifted = |old: f32, new: f32, by: i32| {
            (old * scale).round() as i32 + by == (new * scale).round() as i32
        };
        let pinned = |p: &Paint, area: usize| p.pinned && p.parent as usize == area;
        let moved_along = |i: usize, j: usize| {
            let (a, b) = (&self.paints[i], &self.painted[j]);
            let (r, o) = (a.rect, b.rect);
            !pinned(a, now.start)
                && !pinned(b, before.start)
                && a.look == b.look
                && shifted(o.x, r.x, by_px.0)
                && shifted(o.right(), r.right(), by_px.0)
                && shifted(o.y, r.y, by_px.1)
                && shifted(o.bottom(), r.bottom(), by_px.1)
                && shifted(o.y + o.h / 2.0, r.y + r.h / 2.0, by_px.1)
        };
        let pair =
            |i: usize, shift: isize| i.checked_add_signed(shift).filter(|j| inner.1.contains(j));
        let probes = [1, 2, 3].into_iter().filter_map(|quarter| {
            let from = inner.0.start + inner.0.len() * quarter / 4;
            (from..inner.0.end).find(|&i| {
                let p = &self.paints[i];
                visible(p.ink) && !pinned(p, now.start)
            })
        });
        let same = before.start as isize - now.start as isize;
        let shift = if probes.clone().any(|i| pair(i, same).is_some_and(|j| moved_along(i, j))) {
            same
        } else {
            probes
                .clone()
                .find_map(|i| {
                    let j = inner.1.clone().find(|&j| moved_along(i, j))?;
                    Some(j as isize - i as isize)
                })
                .unwrap_or(same)
        };
        let moved_ink = |p: &Paint| {
            let r = p.ink;
            Rect::new(r.x + by.0, r.y + by.1, r.w, r.h).intersect(*clip)
        };
        for i in inner.0.clone() {
            match pair(i, shift) {
                Some(j) if moved_along(i, j) => {}
                Some(j) => {
                    add(self.paints[i].ink);
                    add(moved_ink(&self.painted[j]));
                }
                None => add(self.paints[i].ink),
            }
        }
        for j in inner.1.clone() {
            let i = j.checked_add_signed(-shift);
            if i.is_none_or(|i| !inner.0.contains(&i)) {
                add(moved_ink(&self.painted[j]));
            }
        }
        area
    }

    /// Antialiasing reaches 2 pixels past text; other content stays within its rect.
    fn text_pad(&self, i: usize) -> f32 {
        match self.elements[i] {
            Content::Text { .. } | Content::Rich { .. } | Content::Input { .. } => 2.0,
            _ => 0.0,
        }
    }

    /// Where node `i` paints, within its clip: its rect or all its lines, its shadow and ring,
    /// and `pad` pixels more.
    fn reach(&self, i: usize, pad: f32) -> Rect {
        let node = &self.tree.nodes[i];
        let mut out = node.style.outset() + pad;
        let mut r = node.rect;
        // Squeezed text still draws all lines: size by content.
        if let Content::Text { .. } | Content::Rich { .. } = self.elements[i] {
            (r.w, r.h) = (r.w.max(node.content.0), r.h.max(node.content.1));
        }
        out += self.elements[i].overflow();
        // The focus ring of a link inside text reaches past it.
        if let Content::Rich { .. } = self.elements[i] {
            out += crate::style::FOCUS_RING + crate::rich::RING_GAP;
        }
        let reach = Rect::new(r.x - out, r.y - out, r.w + 2.0 * out, r.h + 2.0 * out);
        let reach = reach.intersect(self.clips[i]);
        if visible(reach) {
            reach
        } else {
            Rect::new(0.0, 0.0, 0.0, 0.0)
        }
    }

    /// What node `i` paints.
    fn paint(&self, i: usize) -> Paint {
        let node = &self.tree.nodes[i];
        let style = &node.style;
        // Shadows and focus rings draw outside; 2 more pixels cover text antialiasing.
        let ink = self.reach(i, 2.0);
        let mut h = FxHasher(0);
        for v in [node.rect.w, node.rect.h, style.radius] {
            v.to_bits().hash(&mut h);
        }
        for e in [
            style.padding.left,
            style.padding.top,
            style.padding.right,
            style.padding.bottom,
        ] {
            e.to_bits().hash(&mut h);
        }
        hash_color(style.background, &mut h);
        for (width, color) in [style.border, style.ring].into_iter().flatten() {
            width.to_bits().hash(&mut h);
            hash_color(Some(color), &mut h);
        }
        if let Some(s) = style.shadow {
            (s.blur.to_bits(), s.offset.to_bits()).hash(&mut h);
            hash_color(Some(s.color), &mut h);
        }
        self.opacities[i].to_bits().hash(&mut h);
        self.based.get(i).hash(&mut h);
        // A change of the app's theme redraws everything; a scoped one counts per node.
        self.scoped_ink(i).hash(&mut h);
        let text = |r: &std::ops::Range<u32>| &self.strings[r.start as usize..r.end as usize];
        match &self.elements[i] {
            Content::Box => 0u8.hash(&mut h),
            Content::Text {
                text: t,
                font,
                color,
                lines,
                ellipsis,
                metrics,
                align,
                selection,
                ..
            } => {
                1u8.hash(&mut h);
                selection.hash(&mut h);
                text(t).hash(&mut h);
                hash_font(*font, &mut h);
                metrics.hash(&mut h);
                (ellipsis, *align as u8).hash(&mut h);
                for &(a, b) in &self.lines[lines.start as usize..lines.end as usize] {
                    (a - t.start, b - t.start).hash(&mut h);
                }
                hash_color(Some(*color), &mut h);
            }
            Content::Switch { on, hover, press } => {
                (6u8, on.to_bits(), hover.to_bits(), press.to_bits()).hash(&mut h);
            }
            Content::Input {
                text: t,
                preedit,
                preedit_cursor,
                caret,
                selection,
                lines,
                caret_at,
                scroll,
                advance,
                placeholder,
                focused,
                size,
            } => {
                2u8.hash(&mut h);
                (
                    text(t),
                    text(preedit),
                    preedit_cursor,
                    caret,
                    selection.clone(),
                )
                    .hash(&mut h);
                for &(a, b) in &self.input_lines[lines.start as usize..lines.end as usize] {
                    (a - t.start, b - t.start).hash(&mut h);
                }
                let floats = [caret_at.0, caret_at.1, scroll.0, scroll.1, *advance, *size];
                floats.map(f32::to_bits).hash(&mut h);
                (placeholder, focused).hash(&mut h);
            }
            Content::Check {
                checked,
                mixed,
                hover,
            } => {
                (3u8, checked.to_bits(), mixed.to_bits(), hover.to_bits()).hash(&mut h);
            }
            Content::Radio { on, hover } => (8u8, on.to_bits(), hover.to_bits()).hash(&mut h),
            Content::Drawing { cmds, .. } => {
                5u8.hash(&mut h);
                for cmd in &self.cmds[cmds.start as usize..cmds.end as usize] {
                    hash_cmd(cmd, &self.strings, &mut h);
                }
            }
            Content::Rich {
                text: t,
                font,
                color,
                runs,
                pieces,
                ellipsis,
                metrics,
                align,
                selection,
                ..
            } => {
                9u8.hash(&mut h);
                (text(t), selection, *align as u8).hash(&mut h);
                hash_font(*font, &mut h);
                metrics.hash(&mut h);
                hash_color(Some(*color), &mut h);
                ellipsis.map(f32::to_bits).hash(&mut h);
                for run in &self.runs[runs.start as usize..runs.end as usize] {
                    let look = &run.look;
                    (run.text.0 - t.start, run.text.1 - t.start).hash(&mut h);
                    hash_font(look.font, &mut h);
                    hash_color(Some(look.color), &mut h);
                    hash_color(look.background, &mut h);
                    let sizes = [look.pad, look.radius, look.underline, run.ring];
                    sizes.map(f32::to_bits).hash(&mut h);
                    look.line_through.hash(&mut h);
                }
                for p in &self.pieces[pieces.start as usize..pieces.end as usize] {
                    (p.text.0 - t.start, p.text.1 - t.start, p.row, p.rtl).hash(&mut h);
                    [p.x, p.w, p.pads.0, p.pads.1].map(f32::to_bits).hash(&mut h);
                }
            }
            Content::Image(bitmap) => (7u8, bitmap.key(), bitmap.size()).hash(&mut h),
            Content::Custom { key, revision } => {
                (4u8, key).hash(&mut h);
                revision.unwrap_or(self.frames).hash(&mut h);
                revision.is_some().hash(&mut h);
            }
        }
        let look = h.finish();
        for v in [ink.x, ink.y, ink.w, ink.h, node.rect.x, node.rect.y] {
            v.to_bits().hash(&mut h);
        }
        Paint {
            ink,
            rect: node.rect,
            look,
            hash: h.finish(),
            parent: node.parent,
            pinned: node.pin.is_some(),
        }
    }
}

fn visible(rect: Rect) -> bool {
    rect.w > 0.0 && rect.h > 0.0
}

fn hash_color(color: Option<Color>, h: &mut FxHasher) {
    match color {
        Some(c) => [c.r, c.g, c.b, c.a].map(f32::to_bits).hash(h),
        None => 0u8.hash(h),
    }
}

fn hash_cmd(cmd: &Cmd, strings: &str, h: &mut FxHasher) {
    let bits = |v: &[f32], h: &mut FxHasher| v.iter().for_each(|f| f.to_bits().hash(h));
    match *cmd {
        Cmd::Rect {
            rect,
            color,
            radius,
        } => {
            0u8.hash(h);
            bits(&[rect.x, rect.y, rect.w, rect.h, radius], h);
            hash_color(Some(color), h);
        }
        Cmd::Line {
            from,
            to,
            width,
            color,
        } => {
            1u8.hash(h);
            bits(&[from.0, from.1, to.0, to.1, width], h);
            hash_color(Some(color), h);
        }
        Cmd::Circle {
            center,
            radius,
            width,
            color,
        } => {
            2u8.hash(h);
            bits(&[center.0, center.1, radius, width], h);
            hash_color(Some(color), h);
        }
        Cmd::Text {
            at,
            text,
            font,
            color,
        } => {
            3u8.hash(h);
            bits(&[at.0, at.1], h);
            hash_font(font, h);
            strings[text.0 as usize..text.1 as usize].hash(h);
            hash_color(Some(color), h);
        }
        Cmd::Icon { name, rect, color } => {
            4u8.hash(h);
            name.hash(h);
            bits(&[rect.x, rect.y, rect.w, rect.h], h);
            hash_color(Some(color), h);
        }
    }
}

fn hash_font(font: Font, h: &mut impl Hasher) {
    (font.kind, font.size.to_bits(), font.weight, font.italic).hash(h);
}
