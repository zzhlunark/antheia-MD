//! 光标的动画状态（位置平滑 + 明灭）。
//!
//! ## 为什么单独一个文件
//!
//! 它是一台状态机，且**和文档内容完全无关** —— 只关心「光标现在在哪、
//! 要去哪、该多亮」。把它和编辑逻辑放在一起，会让「空闲时不重绘」这条
//! 性能约束淹没在四千行里，很容易被后来的人无意破坏。
//!
//! ## 铁律：只有真的变了才 `notify`
//!
//! 静止时坐标与 alpha 都不变，一次重绘都不该有。早先这里是个 60ms 的
//! 死循环、每帧无条件 `notify()`，直接导致「输入延迟很高」—— 输入事件
//! 要跟每秒 16 次的全窗口重绘抢事件循环。

use super::*;

/// 光标的动画状态。
///
/// ## 为什么不是「到点把相位翻一下」
///
/// 原来是一个 60ms 的死循环，每帧无条件 `notify()` —— 也就是**每秒 16 次
/// 全窗口重绘，而且不管窗口有没有焦点、永不停下来**。这就是「延迟很高」的
/// 来源：输入事件要跟这 16 次重绘抢事件循环。
///
/// 改成：
/// - **位置**用指数平滑逼近目标（`1 - exp(-dt/τ)`），所以是「滑过去」
///   而不是「跳过去」；而且与帧率无关，掉帧也不会变慢变快。
/// - **明灭**用余弦，不是在 1 和 0 之间硬切。硬切看着就是「一闪一闪」。
/// - **只在真的变了才 notify**。静止时 alpha 与坐标都不变，
///   一次重绘都没有 —— 空闲时开销降到 0。
#[derive(Clone, Debug)]
pub struct CaretAnim {
    /// 当前（正在滑动中的）位置，窗口坐标
    pub x: f32,
    pub y: f32,
    /// 行高，用来画光标矩形
    pub h: f32,
    /// 目标位置
    pub tx: f32,
    pub ty: f32,
    /// 0..1，1 = 完全不透明
    pub alpha: f32,
    /// 距离上次操作过去了多久（ms）
    pub idle_ms: f64,
    /// 是否已经定位过一次（第一次要直接跳过去，不能从 0 滑）
    pub placed: bool,
    /// 本帧是否有可见变化 → 需要重绘
    pub dirty: bool,
    emitted: (f32, f32, f32),
}

impl Default for CaretAnim {
    fn default() -> Self {
        Self::new()
    }
}

impl CaretAnim {
    pub fn new() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            h: 20.0,
            tx: 0.0,
            ty: 0.0,
            alpha: 1.0,
            idle_ms: 0.0,
            placed: false,
            dirty: true,
            emitted: (0.0, 0.0, 1.0),
        }
    }

    /// 设定新的目标位置。真正挪动交给 `advance` 做插值。
    pub fn set_target(&mut self, x: f32, y: f32, h: f32) {
        if !self.placed {
            // 第一次直接落位，否则光标会从 (0,0) 滑过来
            self.x = x;
            self.y = y;
            self.h = h;
            self.placed = true;
            self.dirty = true;
            self.emitted = (x, y, self.alpha);
        }
        self.tx = x;
        self.ty = y;
        self.h = h;
    }

    /// 推进 `dt_ms` 毫秒。返回是否需要重绘。
    pub fn advance(&mut self, dt_ms: f64, blinking_allowed: bool) -> bool {
        self.idle_ms += dt_ms;
        let before = self.emitted;

        // ── 位置：指数平滑 ──
        if self.placed {
            // 单帧步长封顶。定时器在明灭期间睡 55ms，而目标随时可能变
            // （方向键）—— 不封顶的话那一帧 `dt=55ms`，指数平滑一步跨过
            // 73%，看起来就是「跳一下再滑」。封顶后起步永远很轻，
            // 收敛也就 4～5 帧（约 80ms）。
            // 注意 `idle_ms` 仍然用**真实** dt 累加：明灭的节奏不能跟着慢。
            let step_ms = dt_ms.min(CARET_MAX_STEP_MS);
            let k = 1.0 - (-step_ms / CARET_MOVE_TAU_MS).exp();
            self.x += (self.tx - self.x) * k as f32;
            self.y += (self.ty - self.y) * k as f32;
            if (self.tx - self.x).abs() < 0.25 {
                self.x = self.tx;
            }
            if (self.ty - self.y).abs() < 0.25 {
                self.y = self.ty;
            }
        }

        // ── 明灭：余弦，不用硬切 ──
        let want_solid = !blinking_allowed || self.idle_ms < CARET_IDLE_MS;
        let target_alpha = if want_solid {
            1.0
        } else {
            // 0..1 的余弦：一个周期里平滑地亮→暗→亮
            let phase =
                ((self.idle_ms - CARET_IDLE_MS) / CARET_BLINK_PERIOD_MS) * std::f64::consts::TAU;
            0.5 + 0.5 * phase.cos()
        };
        // alpha 也平滑逼近，避免切相位时出现台阶
        let k = (1.0 - (-dt_ms / 70.0).exp()) as f32;
        self.alpha += (target_alpha as f32 - self.alpha) * k;

        let changed = (self.x - before.0).abs() > CARET_MOVE_EPS
            || (self.y - before.1).abs() > CARET_MOVE_EPS
            || (self.alpha - before.2).abs() > CARET_ALPHA_EPS;
        self.dirty = changed;
        // 比较上次通知绘制的状态；单步变化很小时也要累积到阈值再绘制。
        if changed {
            self.emitted = (self.x, self.y, self.alpha);
        }
        changed
    }

    /// **立刻**落到目标位置，不做滑动。
    ///
    /// 只用于首次落位、换文档和大跨度跳转，普通输入保留平滑跟随。
    pub fn snap(&mut self) {
        self.x = self.tx;
        self.y = self.ty;
        self.dirty = true;
    }

    /// 距离目标有多远（px）。
    pub fn distance_to_target(&self) -> f32 {
        ((self.tx - self.x).powi(2) + (self.ty - self.y).powi(2)).sqrt()
    }

    /// 距离下一次需要推进的毫秒数。
    ///
    /// 移动动画期间要密（16ms 才跟手），静止时极稀疏（300ms 一问），
    /// 这样空闲时几乎不产生重绘。
    pub fn next_tick_ms(&self, focused: bool) -> u64 {
        if !focused {
            return 400;
        }
        if self.moving() {
            return CARET_TICK_MS;
        }
        if self.idle_ms < CARET_IDLE_MS {
            return if self.alpha < 0.99 {
                40
            } else {
                (CARET_IDLE_MS - self.idle_ms).ceil().max(1.0) as u64
            };
        }
        55 // 明灭中
    }

    pub(super) fn moving(&self) -> bool {
        (self.tx - self.x).abs() > 0.25 || (self.ty - self.y).abs() > 0.25
    }
}
