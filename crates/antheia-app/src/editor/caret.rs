//! 光标的明灭状态。
//!
//! ## 为什么单独一个文件
//!
//! 它是一台状态机，且**和文档内容完全无关** —— 只关心「光标在哪、
//! 该多亮」。把它和编辑逻辑放在一起，会让「空闲时不重绘」这条
//! 性能约束淹没在四千行里，很容易被后来的人无意破坏。
//!
//! ## 铁律：只有真的变了才 `notify`
//!
//! 静止时坐标与 alpha 都不变，一次重绘都不该有。早先这里是个 60ms 的
//! 死循环、每帧无条件 `notify()`，直接导致「输入延迟很高」—— 输入事件
//! 要跟每秒 16 次的全窗口重绘抢事件循环。

use super::*;

/// 光标的明灭状态。
///
/// - **位置**：不做任何动画。光标永远画在本帧 `row_boxes` 推导出的真实
///   几何上（`doc_view::paint_caret` → `caret_geom`），和普通编辑器一样
///   「在哪就画在哪」。方向键短距离滑动（Glide）试过，实测并不顺滑，
///   2026-11 第二轮整体移除；更早的指数平滑存绝对窗口坐标，滚动后落到
///   行外，2026-11-06 已移除。
/// - **明灭**用余弦，不是在 1 和 0 之间硬切。任何输入、点击、移动让它
///   立刻回到常亮（`Editor::reset_caret_blink`）。
/// - **只在真的变了才 notify**。静止时 alpha 不变，一次重绘都没有。
#[derive(Clone, Debug)]
pub struct CaretAnim {
    /// 本帧光标位置（窗口坐标）。绘制不读它们；原子探针 / marker 回归
    /// 测试用它们核对「光标应当在哪」。
    pub tx: f32,
    pub ty: f32,
    /// 行高
    pub h: f32,
    /// 0..1，1 = 完全不透明
    pub alpha: f32,
    /// 距离上次操作过去了多久（ms）
    pub idle_ms: f64,
    emitted_alpha: f32,
}

impl Default for CaretAnim {
    fn default() -> Self {
        Self::new()
    }
}

impl CaretAnim {
    pub fn new() -> Self {
        Self { tx: 0.0, ty: 0.0, h: 20.0, alpha: 1.0, idle_ms: 0.0, emitted_alpha: 1.0 }
    }

    /// 记下本帧光标位置。
    pub fn set_target(&mut self, x: f32, y: f32, h: f32) {
        self.tx = x;
        self.ty = y;
        self.h = h;
    }

    /// 推进 `dt_ms` 毫秒。返回是否需要重绘。
    pub fn advance(&mut self, dt_ms: f64, blinking_allowed: bool) -> bool {
        self.idle_ms += dt_ms;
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
        // 比较上次通知绘制的状态；单步变化很小时也要累积到阈值再绘制。
        let changed = (self.alpha - self.emitted_alpha).abs() > CARET_ALPHA_EPS;
        if changed {
            self.emitted_alpha = self.alpha;
        }
        changed
    }

    /// 输入 / 点击 / 移动：立刻常亮，重新计时。
    pub fn make_solid(&mut self) {
        self.idle_ms = 0.0;
        self.alpha = 1.0;
        self.emitted_alpha = 1.0;
    }

    /// 距离下一次需要推进的毫秒数：静默期内一觉睡到开始明灭，
    /// 明灭中 55ms 一问（alpha 阈值再把真正的重绘压到十来次/周期）。
    pub fn next_tick_ms(&self) -> u64 {
        if self.idle_ms < CARET_IDLE_MS {
            return if self.alpha < 0.99 {
                40
            } else {
                (CARET_IDLE_MS - self.idle_ms).ceil().max(1.0) as u64
            };
        }
        55 // 明灭中
    }
}
