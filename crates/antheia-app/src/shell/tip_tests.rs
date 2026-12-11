use std::time::{Duration, Instant};

use antheia_theme::motion::{TIP_FADE_OUT, TIP_REST, TIP_TYPING_QUIET, TIP_WARM};

use super::{Sense, Tips};

const MS: Duration = Duration::from_millis(1);

/// 测试用的一帧：默认指针静止在 (1, 1)。
fn at(t0: Instant, ms: u64, hover: Option<u32>) -> Sense<u32> {
    Sense { now: t0 + MS * ms as u32, hover, pointer: Some((1.0, 1.0)), press: false, blocked: false, typed: false }
}

fn shown(t: &Tips<u32>) -> Option<u32> {
    t.shown().map(|(k, _)| *k)
}

#[test]
fn shows_only_after_resting_on_the_same_control() {
    let t0 = Instant::now();
    let mut t = Tips::new(t0);
    let wake = t.step(at(t0, 0, Some(1)));
    assert_eq!(wake, Some(t0 + TIP_REST));
    t.step(at(t0, 300, Some(1)));
    assert_eq!(shown(&t), None);
    t.step(at(t0, TIP_REST.as_millis() as u64, Some(1)));
    assert_eq!(shown(&t), Some(1));
}

#[test]
fn pointer_movement_restarts_the_timer() {
    let t0 = Instant::now();
    let mut t = Tips::new(t0);
    t.step(at(t0, 0, Some(1)));
    let mut moved = at(t0, 500, Some(1));
    moved.pointer = Some((5.0, 1.0));
    t.step(moved);
    let mut still = at(t0, 700, Some(1));
    still.pointer = Some((5.0, 1.0));
    t.step(still);
    assert_eq!(shown(&t), None, "移动后要重新停满");
    let mut later = at(t0, 500 + TIP_REST.as_millis() as u64, Some(1));
    later.pointer = Some((5.0, 1.0));
    t.step(later);
    assert_eq!(shown(&t), Some(1));
}

#[test]
fn press_hides_at_once_and_mutes_until_the_pointer_leaves() {
    let t0 = Instant::now();
    let mut t = Tips::new(t0);
    t.step(at(t0, 0, Some(1)));
    t.step(at(t0, 700, Some(1)));
    assert_eq!(shown(&t), Some(1));
    let mut press = at(t0, 800, Some(1));
    press.press = true;
    t.step(press);
    assert_eq!(shown(&t), None);
    assert!(t.fading().is_none(), "按下不留淡出残影");
    t.step(at(t0, 3000, Some(1)));
    assert_eq!(shown(&t), None, "没离开就不再出");
    t.step(at(t0, 3100, None));
    t.step(at(t0, 3200, Some(1)));
    t.step(at(t0, 3200 + TIP_REST.as_millis() as u64, Some(1)));
    assert_eq!(shown(&t), Some(1), "离开再进来后照常");
}

#[test]
fn adjacent_control_within_warm_window_shows_at_once() {
    let t0 = Instant::now();
    let mut t = Tips::new(t0);
    t.step(at(t0, 0, Some(1)));
    t.step(at(t0, 700, Some(1)));
    // 直接滑到相邻控件。
    t.step(at(t0, 720, Some(2)));
    assert_eq!(shown(&t), Some(2));
    // 先离开，预热窗口内进入另一个。
    t.step(at(t0, 800, None));
    assert_eq!(shown(&t), None);
    assert!(t.fading().is_some(), "离开时淡出");
    t.step(at(t0, 800 + TIP_WARM.as_millis() as u64 - 10, Some(3)));
    assert_eq!(shown(&t), Some(3));
    // 预热窗口过了就要重新停稳。
    t.step(at(t0, 2000, None));
    t.step(at(t0, 2000 + TIP_WARM.as_millis() as u64 + 10, Some(4)));
    assert_eq!(shown(&t), None);
}

#[test]
fn fade_out_ends_after_its_duration() {
    let t0 = Instant::now();
    let mut t = Tips::new(t0);
    t.step(at(t0, 0, Some(1)));
    t.step(at(t0, 700, Some(1)));
    let wake = t.step(at(t0, 800, None));
    assert_eq!(wake, Some(t0 + MS * 800 + TIP_FADE_OUT));
    t.step(at(t0, 800 + TIP_FADE_OUT.as_millis() as u64, None));
    assert!(t.fading().is_none());
}

#[test]
fn never_shows_while_blocked_and_rests_again_afterwards() {
    let t0 = Instant::now();
    let mut t = Tips::new(t0);
    let mut b = at(t0, 0, Some(1));
    b.blocked = true;
    t.step(b);
    let mut b = at(t0, 1000, Some(1));
    b.blocked = true;
    t.step(b);
    assert_eq!(shown(&t), None);
    t.step(at(t0, 1100, Some(1)));
    assert_eq!(shown(&t), None, "解除后要重新停稳");
    t.step(at(t0, 1000 + TIP_REST.as_millis() as u64, Some(1)));
    assert_eq!(shown(&t), Some(1));
    // 亮着时打开菜单：收起。
    let mut b = at(t0, 2000, Some(1));
    b.blocked = true;
    t.step(b);
    assert_eq!(shown(&t), None);
}

#[test]
fn typing_suppresses_until_quiet() {
    let t0 = Instant::now();
    let mut t = Tips::new(t0);
    let mut k = at(t0, 0, Some(1));
    k.typed = true;
    t.step(k);
    let wake = t.step(at(t0, 700, Some(1)));
    assert_eq!(shown(&t), None);
    assert_eq!(wake, Some(t0 + TIP_TYPING_QUIET));
    t.step(at(t0, TIP_TYPING_QUIET.as_millis() as u64, Some(1)));
    assert_eq!(shown(&t), Some(1));
    // 亮着时打字：收起。
    let mut k = at(t0, 1500, Some(1));
    k.typed = true;
    t.step(k);
    assert_eq!(shown(&t), None);
}
