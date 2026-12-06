//! 光标动画（闪烁与平滑移动）的单元测试。

use super::*;

/// 打字之后必须立刻回到全亮，并在静默期内保持不透明
#[test]
fn typing_keeps_the_caret_solid_then_it_fades() {
    let mut a = CaretAnim::new();
    a.set_target(100.0, 50.0, 24.0);
    // 刚打完字：idle=0
    assert_eq!(a.alpha, 1.0);
    // 静默期内不该变暗
    let mut t = 0.0;
    while t < CARET_IDLE_MS - 20.0 {
        a.advance(16.0, true);
        t += 16.0;
    }
    assert!(a.alpha > 0.95, "静默期内应保持全亮，实际 {}", a.alpha);
    // 过了静默期就该开始淡出
    let mut faded = false;
    for _ in 0..200 {
        a.advance(16.0, true);
        if a.alpha < 0.6 {
            faded = true;
            break;
        }
    }
    assert!(faded, "静默期后应开始明灭，实际 alpha={}", a.alpha);
}

/// **空闲时不该一直要求重绘** —— 这是延迟高的根因。
/// 旧实现是 60ms 死循环无条件 notify（每秒 16 次全窗口重绘）。
#[test]
fn idle_does_not_ask_for_repaint_every_step() {
    let mut a = CaretAnim::new();
    a.set_target(50.0, 50.0, 20.0);
    // 先跑到稳定状态（全亮、不移动）
    for _ in 0..60 {
        a.advance(16.0, false);
    }
    // 不闪烁时 alpha 恒为 1、位置不动 → 不该再要求重绘
    let mut repaints = 0;
    for _ in 0..100 {
        if a.advance(16.0, false) {
            repaints += 1;
        }
    }
    assert_eq!(
        repaints, 0,
        "未闪烁且光标不动时不该重绘，实际 {repaints} 次"
    );
}

/// 明灭时重绘频率要被 alpha 阈值限住，不能每帧都重绘
#[test]
fn blinking_repaint_rate_is_bounded() {
    let mut a = CaretAnim::new();
    a.set_target(10.0, 10.0, 20.0);
    a.idle_ms = CARET_IDLE_MS + 10.0;
    let steps = (CARET_BLINK_PERIOD_MS / 16.0) as usize;
    let mut repaints = 0;
    for _ in 0..steps {
        if a.advance(16.0, true) {
            repaints += 1;
        }
    }
    // 一个周期约 1100ms，按 16ms 步进是 ~68 步；
    // alpha 阈值 0.08 应把重绘压到 20 次以内。
    assert!(
        repaints < 20,
        "一个闪烁周期的重绘次数应受控，实际 {repaints}/{steps}"
    );
    assert!(repaints > 3, "明灭期间总得重绘几次，实际 {repaints}");
}

/// 没有位置动画：空闲时定时器保持稀疏（旧实现每秒 16 次无条件重绘）。
#[test]
fn tick_interval_stays_sparse_when_idle() {
    let mut a = CaretAnim::new();
    a.set_target(300.0, 0.0, 20.0);
    for _ in 0..80 {
        a.advance(16.0, true);
    }
    let idle_tick = a.next_tick_ms();
    assert!(idle_tick >= 55, "静止时应变疏，实际 {idle_tick}ms");
}
