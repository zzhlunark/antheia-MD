//! Touch gestures: finger events become taps, drag scrolls and long presses.

use std::time::Duration;

use crate::context::Context;
use crate::input::Input;
use crate::platform::Instant;

/// Movement in logical pixels beyond which a tap becomes a drag scroll.
const DRAG_SLOP: f32 = 8.0;

/// A press held this long is a secondary press, and its release is not a click.
const LONG_PRESS: Duration = Duration::from_millis(500);

/// How long a finger rests without moving before the widget under it looks pressed, and how long
/// a widget looks pressed after a tap. The press itself arrives when the finger lifts as a tap.
const TAP_TIME: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy)]
struct Finger {
    id: u64,
    start: (f32, f32),
    last: (f32, f32),
    since: Instant,
    dragging: bool,
    /// On a widget that handles drags: press arrives on touch down, with no scrolling or long
    /// press.
    grabbed: bool,
    /// Long press fired.
    held: bool,
    /// Touch down stopped an active fling: lifting without dragging is not a tap.
    caught: bool,
    /// The widget under it looks pressed.
    shown: bool,
}

/// Only the first finger is tracked.
#[derive(Debug, Default)]
pub(super) struct Touch {
    finger: Option<Finger>,
    /// Until when a tapped widget looks pressed.
    tapped: Option<Instant>,
}

impl Touch {
    pub(super) fn start(&mut self, id: u64, at: (f32, f32), now: Instant, ctx: &mut Context) {
        if self.finger.is_some() {
            return;
        }
        if self.tapped.take().is_some() {
            ctx.touched = None;
        }
        ctx.input.pointer = Some(at);
        let grabbed = ctx.pointer_grabbed();
        let caught = ctx.catch_fling();
        let input = &mut ctx.input;
        input.down = true;
        // Drag-grabbing widgets (sliders, scrollbar thumbs, selection handles) receive the press
        // on touch down; other widgets receive it on lift once a tap is distinguished from a
        // scroll drag or long press, so scrolling from an input never focuses it.
        if grabbed {
            input.pressed = true;
        }
        self.finger = Some(Finger {
            id,
            start: at,
            last: at,
            since: now,
            dragging: false,
            grabbed,
            held: false,
            caught,
            shown: false,
        });
    }

    /// Beyond [`DRAG_SLOP`] the press is cancelled and movement scrolls.
    pub(super) fn moved(&mut self, id: u64, at: (f32, f32), input: &mut Input) {
        let Some(finger) = self.finger.as_mut().filter(|f| f.id == id) else {
            return;
        };
        let travelled = (at.0 - finger.start.0).hypot(at.1 - finger.start.1);
        if !finger.dragging && !finger.grabbed && !finger.held && travelled > DRAG_SLOP {
            finger.dragging = true;
            input.cancel = true;
        }
        // A grabbed widget dragged past the slop is no longer a caught tap: its lift is not cancelled.
        if finger.grabbed && travelled > DRAG_SLOP {
            finger.caught = false;
        }
        if finger.dragging {
            input.scroll_x += finger.last.0 - at.0;
            input.scroll += finger.last.1 - at.1;
            input.touch_scroll = true;
        }
        finger.last = at;
        input.pointer = Some(at);
    }

    /// Handles lift and cancel. Returns whether this was the tracked finger.
    pub(super) fn end(
        &mut self,
        id: u64,
        at: (f32, f32),
        cancelled: bool,
        now: Instant,
        ctx: &mut Context,
    ) -> bool {
        let Some(finger) = self.finger.filter(|f| f.id == id) else {
            return false;
        };
        let tap = !(cancelled || finger.dragging || finger.held || finger.caught);
        if tap && !finger.grabbed {
            (ctx.input.pressed, ctx.touched) = (true, ctx.hot);
            self.tapped = Some(now + TAP_TIME);
        }
        let input = &mut ctx.input;
        input.cancel |= !tap;
        (input.pointer, input.released, input.down) = (Some(at), true, false);
        self.finger = None;
        true
    }

    /// Shows a resting finger's widget pressed, fires a long press, and ends the pressed look of
    /// a tap, when due. Returns whether to draw a frame, and when to check again, if at all.
    pub(super) fn poll(&mut self, now: Instant, ctx: &mut Context) -> (bool, Option<Instant>) {
        let (mut changed, mut next) = (false, None);
        let mut at = |time: Instant| next = Some(next.map_or(time, |t: Instant| t.min(time)));
        if let Some(until) = self.tapped {
            if now < until {
                at(until);
            } else {
                (self.tapped, ctx.touched, changed) = (None, None, true);
            }
        }
        let Some(finger) = self.finger.as_mut() else {
            return (changed, next);
        };
        if finger.dragging || finger.grabbed || finger.held || finger.caught {
            return (changed, next);
        }
        let rested = finger.since + TAP_TIME;
        if !finger.shown && now < rested {
            at(rested);
        } else if !finger.shown {
            (finger.shown, ctx.touched, changed) = (true, ctx.hot, true);
        }
        let due = finger.since + LONG_PRESS;
        if now < due {
            at(due);
        } else {
            finger.held = true;
            (ctx.input.secondary, ctx.input.cancel, changed) = (true, true, true);
        }
        (changed, next)
    }
}

#[cfg(test)]
mod tests;
