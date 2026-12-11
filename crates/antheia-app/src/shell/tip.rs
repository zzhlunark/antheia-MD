//! 自研的提示气泡：指针在同一控件上停稳 [`TIP_REST`] 才淡入；按下即收，指针离开再进来前不再出。
//! 刚收起一个提示后 [`TIP_WARM`] 内换到相邻控件，新提示立刻出。菜单、弹层打开时，拖动中，
//! 以及刚打过字（[`TIP_TYPING_QUIET`] 内）都不出。
//!
//! 控件在描述时用 [`tip`] 报告「指针正停在我身上」，一帧结束时 [`panel`] 统一画出来，
//! 所以同一时刻只有一个气泡。时机判断在纯状态机 [`Tips`] 里，便于测试。

use std::cell::RefCell;
use std::time::{Duration, Instant};

use antheia_theme::Theme;
use antheia_theme::motion::{self, TIP_FADE_IN, TIP_FADE_OUT, TIP_REST, TIP_TYPING_QUIET, TIP_WARM};
use cpui::{Place, Rect, Response, Ui};

use super::look::rgb;

/// 一帧观察到的输入。
pub(crate) struct Sense<K> {
    pub now: Instant,
    /// 指针停在哪个控件上（登记了提示的）。
    pub hover: Option<K>,
    pub pointer: Option<(f32, f32)>,
    /// 这一帧有按下（鼠标或快捷键）。
    pub press: bool,
    /// 菜单、弹层打开或正在拖动。
    pub blocked: bool,
    /// 这一帧有键盘输入。
    pub typed: bool,
}

/// 提示的时机状态。`K` 标识一个控件上的提示。
pub(crate) struct Tips<K> {
    over: Option<K>,
    rest: Instant,
    pointer: Option<(f32, f32)>,
    shown: Option<(K, Instant)>,
    fading: Option<(K, Instant)>,
    closed_at: Option<Instant>,
    muted: Option<K>,
    typed_at: Option<Instant>,
}

impl<K: Clone + PartialEq> Tips<K> {
    pub(crate) fn new(now: Instant) -> Self {
        Self { over: None, rest: now, pointer: None, shown: None, fading: None, closed_at: None, muted: None, typed_at: None }
    }

    /// 正在显示的提示与它出现的时刻（用来淡入）。
    pub(crate) fn shown(&self) -> Option<&(K, Instant)> {
        self.shown.as_ref()
    }

    /// 正在淡出的提示与它收起的时刻。
    pub(crate) fn fading(&self) -> Option<&(K, Instant)> {
        self.fading.as_ref()
    }

    fn close(&mut self, now: Instant, warm: bool) {
        if let Some((k, _)) = self.shown.take() {
            self.fading = Some((k, now));
            if warm {
                self.closed_at = Some(now);
            }
        }
    }

    fn open(&mut self, key: K, now: Instant) {
        self.fading = None;
        self.shown = Some((key, now));
    }

    /// 推进一帧；返回之后最晚何时要再看一次（等停稳、等打字静下来、播淡出）。
    pub(crate) fn step(&mut self, s: Sense<K>) -> Option<Instant> {
        let now = s.now;
        if s.typed {
            self.typed_at = Some(now);
        }
        let typing = self.typed_at.is_some_and(|t| now.saturating_duration_since(t) < TIP_TYPING_QUIET);
        if s.hover != self.over {
            // 换了控件或离开：亮着的收起并开始预热窗口。
            self.close(now, true);
            self.over = s.hover.clone();
            self.rest = now;
            self.muted = None;
            let warm = self.closed_at.is_some_and(|t| now.saturating_duration_since(t) < TIP_WARM);
            if warm && !s.blocked && !typing && let Some(k) = s.hover.clone() {
                self.open(k, now);
            }
        } else if s.pointer != self.pointer && self.shown.is_none() {
            // 同一控件上还在移动：重新计时。
            self.rest = now;
        }
        self.pointer = s.pointer;
        if s.press && self.over.is_some() {
            // 按下：立刻收，不留残影，离开前不再出。
            self.muted = self.over.clone();
            self.shown = None;
            self.fading = None;
        }
        if s.blocked {
            self.close(now, false);
            self.rest = now;
        } else if typing {
            self.close(now, false);
        }
        let mut wake = None;
        if self.shown.is_none()
            && !s.blocked
            && let Some(k) = self.over.clone()
            && self.muted.as_ref() != Some(&k)
        {
            let ready = (self.rest + TIP_REST).max(self.typed_at.map_or(now, |t| t + TIP_TYPING_QUIET));
            if now >= ready {
                self.open(k, now);
            } else {
                wake = Some(ready);
            }
        }
        if let Some((_, at)) = &self.fading {
            let end = *at + TIP_FADE_OUT;
            if now >= end {
                self.fading = None;
            } else {
                wake = Some(wake.map_or(end, |w: Instant| w.min(end)));
            }
        }
        wake
    }
}

/// 气泡内容：文字与所属控件的位置。
#[derive(Clone, PartialEq)]
struct Key {
    text: String,
    rect: Rect,
}

thread_local! {
    /// 这一帧报告的候选与时机状态。
    static NOW: RefCell<Option<Key>> = const { RefCell::new(None) };
    static STATE: RefCell<Option<Tips<Key>>> = const { RefCell::new(None) };
}

/// 控件 `r` 被悬停时登记提示文字。
pub(crate) fn tip(r: &Response, text: &str) {
    if r.hovered() && !text.is_empty() {
        NOW.with(|n| *n.borrow_mut() = Some(Key { text: text.to_string(), rect: r.rect() }));
    }
}

/// 淡入、淡出的时长；减少动效时为零。
fn fade(d: Duration) -> Duration {
    if motion::reduced() { Duration::ZERO } else { d }
}

/// 一帧的最后：画当前的提示气泡。`blocked` 为菜单、弹层打开中。
pub(crate) fn panel(ui: &mut Ui<'_>, t: &Theme, blocked: bool) {
    let now = Instant::now();
    let input = ui.input();
    let sense = Sense {
        now,
        hover: NOW.with(|n| n.borrow_mut().take()),
        pointer: input.pointer,
        press: input.pressed || input.secondary || input.middle_pressed || !input.shortcuts.is_empty(),
        blocked: blocked || input.down || input.middle_down,
        typed: !input.text.is_empty() || !input.preedit.is_empty() || !input.keys.is_empty(),
    };
    let (bubble, wake) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let tips = s.get_or_insert_with(|| Tips::new(now));
        let wake = tips.step(sense);
        let bubble = match (tips.shown(), tips.fading()) {
            (Some((k, at)), _) => Some((k.clone(), motion::progress(now - *at, fade(TIP_FADE_IN), motion::ease_out_cubic))),
            (None, Some((k, at))) => Some((k.clone(), 1.0 - motion::progress(now - *at, fade(TIP_FADE_OUT), motion::ease_out))),
            _ => None,
        };
        let fading_in = tips.shown().is_some_and(|(_, at)| now - *at < fade(TIP_FADE_IN));
        (bubble, if fading_in { Some(now) } else { wake })
    });
    if let Some(at) = wake {
        ui.request_repaint_after(at.saturating_duration_since(now));
    }
    let Some((tip, k)) = bubble else { return };
    let (ww, wh) = ui.window_size();
    let width = (tip.text.chars().map(|c| if c.is_ascii() { 6.6 } else { 12.0 }).sum::<f32>() + 14.0).min(320.0);
    let x = (tip.rect.x + tip.rect.w / 2.0 - width / 2.0).clamp(6.0, (ww - width - 6.0).max(6.0));
    let below = tip.rect.y + tip.rect.h + 5.0;
    let y = if below + 26.0 > wh { tip.rect.y - 27.0 } else { below };
    // 跟着主题：浅色主题白底细边深字，深色主题反过来。
    ui.overlay(Place::At(x, y + motion::ENTER_SHIFT * 0.5 * (1.0 - k)))
        .w(width)
        .px(7)
        .py(3)
        .rounded(5)
        .bg(rgb(t.tooltip_bg))
        .border(1, rgb(t.tooltip_border))
        .shadow_md()
        .opacity(k)
        .children(|ui| {
            ui.text(&tip.text).text_size(12).text_color(rgb(t.tooltip_fg)).text_align(cpui::Align::Center).w_fill();
        });
}

#[cfg(test)]
#[path = "tip_tests.rs"]
mod tests;
