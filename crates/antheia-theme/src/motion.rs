//! 动效令牌：时长 + 缓动曲线 + 一个「只在播放中要帧」的插值值。
//!
//! 全应用只从这里取时长与曲线（见 docs/DESIGN.md「动效令牌」）。本模块
//! 与框架无关：`Tween` 只回答「此刻的值」和「还在播吗」，要不要向窗口
//! 请求下一帧由调用方按 `running` 决定 —— 播完即停帧。

use std::time::{Duration, Instant};

/// 悬停底色、按钮按下、退场、光标滑动。
pub const MICRO: Duration = Duration::from_millis(90);
/// 浮层 / 菜单 / 提示进场，文件夹展开，标签进出。
pub const FAST: Duration = Duration::from_millis(140);
/// 侧栏开合、大纲与 callout 折叠。
pub const BASE: Duration = Duration::from_millis(200);
/// 视图模式切换、平滑滚动到目标。
pub const SLOW: Duration = Duration::from_millis(260);

static REDUCED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 「减少动效」：打开后进场动画近乎瞬时，光标不呼吸。
pub fn set_reduced(on: bool) {
    REDUCED.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn reduced() -> bool {
    REDUCED.load(std::sync::atomic::Ordering::Relaxed)
}

/// 光标呼吸：停下多久后开始、一呼一吸多长、最暗时的不透明度、多久不动后停在常亮（省电）。
pub const CARET_HOLD: Duration = Duration::from_millis(500);
pub const CARET_BREATH: Duration = Duration::from_millis(1000);
pub const CARET_DIM: f32 = 0.2;
pub const CARET_REST: Duration = Duration::from_secs(30);

/// 标准缓动曲线（cubic-bezier）：快起、柔停。滑块、分段选择用它。
pub const STANDARD_CURVE: [f32; 4] = [0.2, 0.0, 0.0, 1.0];

/// 提示气泡：指针在同一控件上停稳多久才出（移动即重新计时）。
pub const TIP_REST: Duration = Duration::from_millis(600);
/// 刚收起一个提示之后这么久之内换到相邻控件，新提示立刻出。
pub const TIP_WARM: Duration = Duration::from_millis(500);
/// 最后一次键盘输入之后这么久之内不出提示。
pub const TIP_TYPING_QUIET: Duration = Duration::from_millis(1000);
/// 提示淡入、淡出；淡出比淡入短。
pub const TIP_FADE_IN: Duration = FAST;
pub const TIP_FADE_OUT: Duration = MICRO;

/// 菜单里指针划过别的项多久才换二级菜单：斜着移向二级菜单时擦过下一项不算。
pub const SUBMENU_DELAY: Duration = Duration::from_millis(220);

/// 录制快捷键时占位文字一明一暗的周期。
pub const RECORD_PULSE: Duration = Duration::from_millis(1200);

/// 复制按钮点过之后显示对勾的时长。
pub const COPY_FEEDBACK: Duration = Duration::from_millis(1200);

/// 列表子项依次淡入：每项晚这么久，总延迟不超过上限。
pub const STAGGER: Duration = Duration::from_millis(16);
pub const STAGGER_MAX: Duration = Duration::from_millis(120);

/// 退场时长：进场的 2/3。
pub fn exit(enter: Duration) -> Duration {
    enter * 2 / 3
}

/// 第 `i` 项在开始 `elapsed` 后的淡入进度（缓出）：先等 [`STAGGER`] × i（封顶），再走 `each`。
pub fn staggered(elapsed: Duration, i: usize, each: Duration) -> f32 {
    let delay = STAGGER.saturating_mul(i.min(u32::MAX as usize) as u32).min(STAGGER_MAX);
    if elapsed < delay {
        return 0.0;
    }
    progress(elapsed - delay, each, ease_out_cubic)
}

/// 浮层进场的位移（px）。
pub const ENTER_SHIFT: f32 = 4.0;
/// 浮层进场的起始缩放。
pub const ENTER_SCALE: f32 = 0.98;

pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t) * (1.0 - t)
}

pub fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

pub fn ease_in_out_cubic(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

pub fn ease_out_quint(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(5)
}

/// 已过去 `elapsed`、总长 `duration` 时的进度（0..=1，已过缓动）。
pub fn progress(elapsed: Duration, duration: Duration, ease: fn(f32) -> f32) -> f32 {
    if duration.is_zero() {
        return 1.0;
    }
    ease((elapsed.as_secs_f32() / duration.as_secs_f32()).min(1.0))
}

/// 一个在两值之间插值的标量。
///
/// - `set` 换目标时从此刻的插值位置接续，不跳回起点；
/// - `snap` 立刻落到目标，之后不再要帧；
/// - `running` 为假时调用方不得再请求动画帧。
#[derive(Clone, Copy, Debug)]
pub struct Tween {
    from: f32,
    to: f32,
    start: Instant,
    duration: Duration,
    ease: fn(f32) -> f32,
}

impl Tween {
    /// 静止在 `value`。
    pub fn new(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            start: Instant::now(),
            duration: Duration::ZERO,
            ease: ease_out_cubic,
        }
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    /// 朝 `to` 播放 `duration`。目标没变时什么都不做（不重启）。
    pub fn set(&mut self, to: f32, duration: Duration, ease: fn(f32) -> f32, now: Instant) {
        if to == self.to {
            return;
        }
        self.from = self.value(now);
        self.to = to;
        self.start = now;
        self.duration = duration;
        self.ease = ease;
    }

    pub fn snap(&mut self, to: f32) {
        *self = Self::new(to);
    }

    pub fn value(&self, now: Instant) -> f32 {
        let t = progress(now.saturating_duration_since(self.start), self.duration, self.ease);
        self.from + (self.to - self.from) * t
    }

    pub fn running(&self, now: Instant) -> bool {
        self.from != self.to && now.saturating_duration_since(self.start) < self.duration
    }
}

/// 浮层此刻该怎么画。序号随每次打开 +1，进场 / 退场动画 id 带上它。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Enter(u32),
    Exit(u32),
}

/// 浮层的开合：关掉之后再画 [`MICRO`] 的退场残影，播完不再出现。
///
/// 每帧调一次 [`Presence::step`]，传入浮层逻辑上开没开。逻辑状态照旧
/// 立刻关（键盘、焦点不等动画），残影只是绘制。
#[derive(Clone, Copy, Debug, Default)]
pub struct Presence {
    was_open: bool,
    seq: u32,
    left_at: Option<Instant>,
}

impl Presence {
    pub fn step(&mut self, open: bool, now: Instant) -> Option<Phase> {
        if open && !self.was_open {
            self.seq += 1;
            self.left_at = None;
        }
        if !open && self.was_open {
            self.left_at = Some(now);
        }
        self.was_open = open;
        if open {
            return Some(Phase::Enter(self.seq));
        }
        match self.left_at {
            Some(t) if now.saturating_duration_since(t) < MICRO => Some(Phase::Exit(self.seq)),
            _ => {
                self.left_at = None;
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_hit_endpoints_and_stay_monotonic() {
        for ease in [ease_out, ease_out_cubic, ease_in_out_cubic, ease_out_quint] {
            assert_eq!(ease(0.0), 0.0);
            assert!((ease(1.0) - 1.0).abs() < 1e-6);
            let mut last = 0.0;
            for i in 1..=20 {
                let v = ease(i as f32 / 20.0);
                assert!(v >= last);
                last = v;
            }
        }
    }

    #[test]
    fn tween_finishes_and_stops_requesting_frames() {
        let t0 = Instant::now();
        let mut tw = Tween::new(0.0);
        assert!(!tw.running(t0));
        tw.set(100.0, FAST, ease_out_cubic, t0);
        assert!(tw.running(t0 + FAST / 2));
        let mid = tw.value(t0 + FAST / 2);
        assert!(mid > 50.0 && mid < 100.0, "ease-out 过半程: {mid}");
        assert!(!tw.running(t0 + FAST));
        assert_eq!(tw.value(t0 + FAST * 3), 100.0);
    }

    #[test]
    fn tween_retarget_continues_from_current_value() {
        let t0 = Instant::now();
        let mut tw = Tween::new(0.0);
        tw.set(100.0, BASE, ease_out_cubic, t0);
        let t1 = t0 + BASE / 2;
        let here = tw.value(t1);
        tw.set(0.0, BASE, ease_out_cubic, t1);
        assert_eq!(tw.value(t1), here);
        // 同一目标再设一次不重启。
        tw.set(0.0, BASE, ease_out_cubic, t1 + MICRO);
        assert!(!tw.running(t1 + BASE));
    }

    #[test]
    fn tween_snap_lands_immediately() {
        let t0 = Instant::now();
        let mut tw = Tween::new(0.0);
        tw.set(1.0, SLOW, ease_out_quint, t0);
        tw.snap(1.0);
        assert!(!tw.running(t0));
        assert_eq!(tw.value(t0), 1.0);
    }

    #[test]
    fn exit_is_two_thirds_and_stagger_is_capped() {
        assert_eq!(exit(FAST), Duration::from_millis(93) + Duration::from_nanos(333_333));
        assert!(exit(BASE) < BASE);
        assert_eq!(staggered(Duration::ZERO, 0, FAST), 0.0);
        assert_eq!(staggered(STAGGER * 2, 3, FAST), 0.0, "还没轮到");
        assert_eq!(staggered(STAGGER_MAX + FAST, 10_000, FAST), 1.0, "延迟封顶，最后一项按时到位");
        assert!(staggered(FAST / 2, 0, FAST) > staggered(FAST / 2, 2, FAST));
    }

    #[test]
    fn presence_plays_exit_once_then_disappears() {
        let t0 = Instant::now();
        let mut p = Presence::default();
        assert_eq!(p.step(false, t0), None);
        assert_eq!(p.step(true, t0), Some(Phase::Enter(1)));
        assert_eq!(p.step(true, t0 + BASE), Some(Phase::Enter(1)));
        assert_eq!(p.step(false, t0 + BASE), Some(Phase::Exit(1)));
        assert_eq!(p.step(false, t0 + BASE + MICRO / 2), Some(Phase::Exit(1)));
        assert_eq!(p.step(false, t0 + BASE + MICRO), None);
        assert_eq!(p.step(false, t0 + SLOW * 4), None);
        // 退场中重开：从头进场，序号换新。
        p.step(false, t0);
        assert_eq!(p.step(true, t0), Some(Phase::Enter(2)));
    }
}
