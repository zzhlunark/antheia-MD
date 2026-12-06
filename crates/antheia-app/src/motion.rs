//! 动效：令牌与曲线在 `antheia_theme::motion`，这里只是接到 gpui 上。
//!
//! 两种用法，播完都停帧：
//! - 一次性进场 / 退场：`with_animation(id, motion::enter(), …)`。gpui 的
//!   `AnimationElement` 播完不再 `request_animation_frame`；换 id 即重播。
//! - 可中途反向的值（侧栏宽度、文件夹展开高度）：存一个 [`Tween`]，渲染时用
//!   [`sample`] 取值 —— 只有还在播时才向窗口要下一帧。

use std::time::{Duration, Instant};

pub use antheia_theme::motion::*;
use gpui::{Animation, Window};

pub fn animation(duration: Duration, ease: fn(f32) -> f32) -> Animation {
    Animation::new(duration).with_easing(ease)
}

/// 浮层 / 菜单 / 提示进场：`fast`，缓出。
pub fn enter() -> Animation {
    animation(FAST, ease_out_cubic)
}

/// 退场：`micro`（比进场快约 30%）。
pub fn exit() -> Animation {
    animation(MICRO, ease_out)
}

/// 取 `tween` 此刻的值；还在播就请求下一帧，播完不再要帧。
pub fn sample(tween: &Tween, window: &mut Window) -> f32 {
    let now = Instant::now();
    if tween.running(now) {
        window.request_animation_frame();
    }
    tween.value(now)
}

/// 浮层这一帧的阶段；退场残影还在播就要下一帧。
pub fn presence(p: &mut Presence, open: bool, window: &mut Window) -> Option<Phase> {
    let phase = p.step(open, Instant::now());
    if matches!(phase, Some(Phase::Exit(_))) {
        window.request_animation_frame();
    }
    phase
}

/// 浮层面板的标准进出：进场 `fast` 淡入 + 上滑 [`ENTER_SHIFT`]，退场
/// `micro` 淡出 + 回落一半位移。`id` 只给前缀，序号由阶段带上。
pub fn panel<E: gpui::Styled + gpui::IntoElement + 'static>(
    el: E,
    id: &'static str,
    phase: Phase,
) -> gpui::AnimationElement<E> {
    use gpui::{AnimationExt, px};
    match phase {
        Phase::Enter(seq) => el.with_animation((id, seq as usize), enter(), |d, t| {
            d.opacity(t).mt(px(ENTER_SHIFT * (1.0 - t)))
        }),
        Phase::Exit(seq) => el.with_animation((id, seq as usize + (1 << 30)), exit(), |d, t| {
            d.opacity(1.0 - t).mt(px(ENTER_SHIFT * 0.5 * t))
        }),
    }
}

/// 遮罩：进场 `fast` 淡入，退场 `micro` 淡出。
pub fn mask<E: gpui::Styled + gpui::IntoElement + 'static>(
    el: E,
    id: &'static str,
    phase: Phase,
) -> gpui::AnimationElement<E> {
    use gpui::AnimationExt;
    match phase {
        Phase::Enter(seq) => el.with_animation((id, seq as usize), enter(), |d, t| d.opacity(t)),
        Phase::Exit(seq) => {
            el.with_animation((id, seq as usize + (1 << 30)), exit(), |d, t| d.opacity(1.0 - t))
        }
    }
}
