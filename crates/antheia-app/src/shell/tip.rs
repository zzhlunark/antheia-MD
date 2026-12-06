//! 自研的提示气泡：指针停稳一会儿后在控件下方淡入上浮；移开即收。刚看过一个提示，
//! 滑到相邻按钮时新提示立刻出（不再等），跟手。
//!
//! 控件在描述时用 [`tip`] 报告「指针正停在我身上」，一帧结束时 [`panel`] 统一画出来，
//! 所以同一时刻只有一个气泡，也不会被别的浮层盖住。

use std::cell::RefCell;
use std::time::{Duration, Instant};

use antheia_theme::Theme;
use antheia_theme::motion::{TIP_DELAY, TIP_WARM};
use cpui::{Place, Rect, Response, Ui};

use super::look::rgb;

#[derive(Clone)]
struct Tip {
    text: String,
    rect: Rect,
    since: Instant,
}

thread_local! {
    /// 这一帧报告的候选、正在显示的那个、上一个提示收起的时刻。
    static NOW: RefCell<Option<(String, Rect)>> = const { RefCell::new(None) };
    static SHOWN: RefCell<Option<Tip>> = const { RefCell::new(None) };
    static LAST: RefCell<Option<Instant>> = const { RefCell::new(None) };
}

/// 控件 `r` 被悬停时登记提示文字。
pub(crate) fn tip(r: &Response, text: &str) {
    if r.hovered() && !text.is_empty() {
        NOW.with(|n| *n.borrow_mut() = Some((text.to_string(), r.rect())));
    }
}

/// 一帧的最后：画当前的提示气泡。
pub(crate) fn panel(ui: &mut Ui<'_>, t: &Theme) {
    let now = NOW.with(|n| n.borrow_mut().take());
    // 按下任何键或鼠标：提示收起，直到指针换到别的控件。
    let pressed = ui.input().pressed || !ui.input().shortcuts.is_empty();
    let shown = SHOWN.with(|s| {
        let mut s = s.borrow_mut();
        let visible = |tip: &Tip| tip.since.elapsed() >= TIP_DELAY;
        match (&*s, now) {
            (Some(old), Some((text, rect))) if old.text == text && old.rect == rect => {}
            (old, Some((text, rect))) => {
                // 刚有提示亮着（或刚收起）：新的直接出，不再等。
                let warm = old.as_ref().is_some_and(visible) || LAST.with(|l| l.borrow().is_some_and(|t| t.elapsed() < TIP_WARM));
                let since = if warm { Instant::now() - TIP_DELAY } else { Instant::now() };
                *s = Some(Tip { text, rect, since });
            }
            (old, None) => {
                if old.as_ref().is_some_and(visible) {
                    LAST.with(|l| *l.borrow_mut() = Some(Instant::now()));
                }
                *s = None;
            }
        }
        if pressed && let Some(tip) = s.as_mut() {
            tip.since = Instant::now() + Duration::from_secs(3600);
        }
        s.clone()
    });
    let Some(tip) = shown else { return };
    let waited = tip.since.elapsed();
    if waited < TIP_DELAY {
        ui.repaint_after(TIP_DELAY - waited);
        return;
    }
    let k = super::controls::appear(ui, ("tip", tip.text.clone(), tip.rect.x as i32, tip.rect.y as i32));
    let (ww, wh) = ui.window_size();
    let width = (tip.text.chars().map(|c| if c.is_ascii() { 6.6 } else { 12.0 }).sum::<f32>() + 14.0).min(320.0);
    let x = (tip.rect.x + tip.rect.w / 2.0 - width / 2.0).clamp(6.0, (ww - width - 6.0).max(6.0));
    let below = tip.rect.y + tip.rect.h + 5.0;
    let y = if below + 26.0 > wh { tip.rect.y - 27.0 } else { below };
    // 跟着主题：浅色主题白底细边深字，深色主题反过来。
    ui.overlay(Place::At(x, y + 2.0 * (1.0 - k)))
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
