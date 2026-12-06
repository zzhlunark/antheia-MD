//! 光标：移动时缓动追上目标（跨行大跳直接到位）；停下后像呼吸一样渐暗渐亮，不做硬闪。
//!
//! 停了很久之后定在常亮，不再占用重绘。

use std::time::{Duration, Instant};

/// 移动动画时长：动效令牌 MICRO。
const MOVE: Duration = antheia_theme::motion::MICRO;
use antheia_theme::motion::{CARET_BREATH, CARET_DIM, CARET_HOLD, CARET_REST};

/// 光标点：x、行框上缘、行高（内容坐标）。
pub type Pt = (f32, f32, f32);

/// 光标动画状态。
pub struct CaretAnim {
    shown: Pt,
    from: Pt,
    target: Option<Pt>,
    start: Instant,
    last_poke: Instant,
}

impl Default for CaretAnim {
    fn default() -> Self {
        let now = Instant::now();
        CaretAnim { shown: (0.0, 0.0, 0.0), from: (0.0, 0.0, 0.0), target: None, start: now, last_poke: now }
    }
}

impl CaretAnim {
    /// 有输入或移动：光标保持常亮。
    pub fn poke(&mut self) {
        self.last_poke = Instant::now();
    }

    /// 此刻的不透明度：刚动过为 1，之后按余弦在 1 与 `CARET_DIM` 之间往复，从亮处开始。
    pub fn alpha(&self) -> f32 {
        let idle = self.last_poke.elapsed();
        if idle < CARET_HOLD || idle >= CARET_REST || antheia_theme::motion::reduced() {
            return 1.0;
        }
        let t = (idle - CARET_HOLD).as_secs_f32() / CARET_BREATH.as_secs_f32();
        let wave = 0.5 + 0.5 * (t * std::f32::consts::TAU).cos();
        CARET_DIM + (1.0 - CARET_DIM) * wave
    }

    /// 是否在呼吸（需要定时重绘）。
    pub fn breathing(&self) -> bool {
        let idle = self.last_poke.elapsed();
        idle >= CARET_HOLD && idle < CARET_REST && !antheia_theme::motion::reduced()
    }

    /// 朝 `target` 是否还在缓动（目标变了，或上一段还没走完）。
    pub fn moving(&self, target: Pt) -> bool {
        self.target.is_some_and(|t| t != target) || self.start.elapsed() < MOVE
    }

    /// 朝 `target` 走一帧，返回要画的位置和是否还在动。
    pub fn step(&mut self, target: Pt) -> (Pt, bool) {
        let now = Instant::now();
        match self.target {
            None => {
                self.shown = target;
                self.target = Some(target);
                return (target, false);
            }
            Some(t) if t != target => {
                // 跨越超过三行的跳转（翻页、点击远处）直接到位：缓动会拖出一道残影。
                let far = (target.1 - t.1).abs() > target.2.max(1.0) * 3.0;
                self.from = if far { target } else { self.shown };
                self.target = Some(target);
                self.start = now;
            }
            _ => {}
        }
        let k = (now.duration_since(self.start).as_secs_f32() / MOVE.as_secs_f32()).min(1.0);
        let e = antheia_theme::motion::ease_out_cubic(k);
        let lerp = |a: f32, b: f32| a + (b - a) * e;
        self.shown = (lerp(self.from.0, target.0), lerp(self.from.1, target.1), lerp(self.from.2, target.2));
        (self.shown, k < 1.0)
    }
}
