//! 连按加速：按住退格键不放时，越删越快。
//!
//! ## 问题
//!
//! 系统的自动重复是**等速**的 —— Windows 默认约 30 次/秒，按多久都是
//! 这个速度。用户按住删除键想清掉一大段时，只能看着光标一格一格挪。
//!
//! ## 第一版错在哪（重要）
//!
//! 第一版按「连按次数」跳到**离散档位**：字符 → 词 → 行 → 段。
//! 用户反馈「一下全删了」，因为：
//!
//! 1. **跳到「整行」太猛**。从「删一个词」直接跳到「删一整行」，
//!    中间没有过渡，手感就是「一下子吃掉一行」。
//! 2. **「整段」更糟**。按住 40 次（约 1.3 秒）就进入删整段模式，
//!    在长段落里等于「一下全删」。
//! 3. **档位是跳变的，不是渐进的**。用户按住时感受不到「越来越快」
//!    的连续性，只感到几次突兀的跃变。
//!
//! ## 现在怎么做
//!
//! **按按住时长线性增长「每次删几个字符」**，上界只有「一个词」那么大。
//!
//! | 按住时长 | 每次删 |
//! |---|---|
//! | 0 ~ 0.5 秒 | 1 个字符（原样） |
//! | 0.5 ~ 1.8 秒 | 线性 1 → 3 个字符 |
//! | 1.8 ~ 4.0 秒 | 线性 3 → 8 个字符 |
//! | 4.0 秒以上 | 8 个字符封顶 |
//!
//! 2026-11-06 按用户反馈调缓：原来 2 秒就冲到 12 字/次，配上系统
//! 30 次/秒的重复等于每秒删 360 字，「涨得过快」。现在到顶要 4 秒、
//! 封顶 8 字/次，前一秒多基本还是逐字符删除；想删一大段照样按住不放，
//! 只是过程看得清。封顶依旧只有几个字，不做「一键清空」的档位。
//!
//! ## 为什么按时间而不是按次数
//!
//! 系统的重复间隔是用户自己配的（Windows 里能从 250ms 调到 30ms）。
//! 按次数分级，用慢速键盘的用户会被误判成「按了很久」。按**时间**则
//! 与系统设置无关：真按了 2 秒就是 2 秒。
//!
//! ## 状态在哪
//!
//! [`BackspaceRush`] 记录「第一次按下时的时间戳」，**不需要定时器** ——
//! 系统的重复事件自己会来，我们只在事件到达时看一眼已经过了多久。
//! 松开按键（收到 `is_held == false`）就清零。

use std::time::{Duration, Instant};

/// 加速参数。抽成常量便于调手感，测试直接盯这几个数。
pub mod tune {
    use std::time::Duration;

    /// 这个时长以内完全不加速（就是普通逐字符删除）。
    ///
    /// 用户轻按、或手抖连按两下时 `is_held` 也可能为真，这段时间是
    /// 缓冲区 —— 短按永远等于「删一个字符」。
    pub const GRACE: Duration = Duration::from_millis(500);

    /// 从 `GRACE` 之后到这一刻，每次删的字数线性涨到 `MID_STEP`。
    pub const RAMP1_END: Duration = Duration::from_millis(1800);

    /// 线性段 1 的终点值（每次删几个字符）。
    pub const MID_STEP: f32 = 3.0;

    /// 从这个时刻起进入线性段 2。
    pub const RAMP2_START: Duration = RAMP1_END;

    /// 线性段 2 到这一刻达到封顶。
    pub const RAMP2_END: Duration = Duration::from_millis(4000);

    /// 封顶：每次最多删这么多个字符。
    ///
    /// **这是最关键的参数**。第一版是「整段」（几百上千字），
    /// 才会有「一下全删」。现在封在 8 个字，大约小半行汉字 ——
    /// 想删更多就多按一会儿，删的过程是看得见的。
    pub const MAX_STEP: f32 = 8.0;
}

/// 一次退格操作的效果。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    /// 这次要删掉多少个字符。恒 ≥ 1。
    pub chars: usize,
    /// 是否处于加速区（`false` 表示就是普通的一次删除）。
    pub accelerated: bool,
}

impl Step {
    /// 普通的一次删除。
    pub const SINGLE: Step = Step {
        chars: 1,
        accelerated: false,
    };
}

/// 连按计数器。放在 `Editor` 里，每次退格键按下走一遍。
#[derive(Clone, Copy, Debug, Default)]
pub struct BackspaceRush {
    /// 这一轮「按住」开始于何时。`None` 表示没在按住。
    held_since: Option<Instant>,
}

impl BackspaceRush {
    /// 记录一次退格按下，返回这一次该删多少。
    ///
    /// * `is_held` —— 平台的「这是自动重复」标志（Windows 上来自
    ///   WM_KEYDOWN 的 lParam bit 30，gpui 已解析好）。
    /// * `enabled` —— 用户是否开了这个功能。
    /// * `now` —— 当前时刻。**由调用方传入**，这样测试能精确控制
    ///   时间流逝，不用 sleep。
    ///
    /// 只有 `is_held` 才计时。用户一下一下手敲（两次之间松开了）
    /// 永远是单字符删除。
    pub fn on_delete(&mut self, is_held: bool, enabled: bool, now: Instant) -> Step {
        if !enabled {
            self.held_since = None;
            return Step::SINGLE;
        }
        if !is_held {
            // 新的一次按下：重新起算，并且这次是普通删除
            self.held_since = None;
            return Step::SINGLE;
        }
        // 按住中的重复事件
        let since = *self.held_since.get_or_insert(now);
        Step::from_hold(now.saturating_duration_since(since))
    }

    /// 松开按键 / 失去焦点时归零。
    pub fn reset(&mut self) {
        self.held_since = None;
    }

    /// 当前是否处于「按住」状态（测试与调试用）。
    pub fn is_holding(&self) -> bool {
        self.held_since.is_some()
    }
}

impl Step {
    /// 按住时长 → 删多少。阈值集中在这里，测试直接盯这张表。
    ///
    /// 分三段：
    /// 1. `[0, GRACE)` —— 不加速，返回 1
    /// 2. `[GRACE, RAMP2_END)` —— 两段折线，从 1 线性涨到 `MAX_STEP`
    /// 3. `RAMP2_END` 之后 —— 封顶在 `MAX_STEP`
    ///
    /// 用**两段**折线而不是一次线性：前半段涨得慢（精确控制还留着），
    /// 后半段涨得快（用户明显想快速删），比一条直线更符合手感。
    pub fn from_hold(held: Duration) -> Step {
        if held < tune::GRACE {
            return Step::SINGLE;
        }
        let chars = if held < tune::RAMP1_END {
            // 段 1：GRACE → RAMP1_END，1 → MID_STEP
            let t = ratio(held - tune::GRACE, tune::RAMP1_END - tune::GRACE);
            lerp(1.0, tune::MID_STEP, t)
        } else if held < tune::RAMP2_END {
            // 段 2：RAMP2_START → RAMP2_END，MID_STEP → MAX_STEP
            let t = ratio(held - tune::RAMP2_START, tune::RAMP2_END - tune::RAMP2_START);
            lerp(tune::MID_STEP, tune::MAX_STEP, t)
        } else {
            tune::MAX_STEP
        };
        // 向上取整：确保「加速了」一定能看到效果。1.2 个字符当作 2 个，
        // 否则要等到 2.0 才变，加速区的前一段会是白按。
        let chars = chars.ceil().max(1.0) as usize;
        Step {
            chars,
            accelerated: chars > 1,
        }
    }
}

/// `d / total`。两个调用点的 `total` 都是常量、且调用时 `d < total`，
/// 结果天然在 0..=1。
fn ratio(d: Duration, total: Duration) -> f32 {
    d.as_secs_f32() / total.as_secs_f32()
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    // ── 按住时长 → 每次删多少 ──────────────────────────────

    #[test]
    fn short_hold_is_plain_single_char_delete() {
        // 关键回归：轻按、手抖按两下，都必须是「删一个字符」。
        for d in [0, 100, 300, 499] {
            let step = Step::from_hold(ms(d));
            assert_eq!(step.chars, 1, "按住 {d}ms 不该加速");
            assert!(!step.accelerated);
        }
    }

    #[test]
    fn speed_grows_smoothly_not_in_jumps() {
        // 第一版的 bug：跳到「整行」「整段」。现在必须**渐增**，
        // 相邻采样点之间最多涨 2 个字符。
        let mut prev = 1usize;
        let mut d = 500u64;
        while d <= 4500 {
            let step = Step::from_hold(ms(d));
            assert!(
                step.chars >= prev,
                "按住更久反而删得更少（{d}ms: {} < {prev}）",
                step.chars
            );
            assert!(
                step.chars <= prev + 2,
                "按住 {d}ms 时一次删 {} 个，比上一次（{prev}）涨得太多 —— \
                 这就是第一版「一下全删」的手感",
                step.chars
            );
            prev = step.chars;
            d += 100;
        }
    }

    #[test]
    fn never_deletes_more_than_a_partial_line() {
        // 最关键的约束：无论按多久，**一次** 最多只删 MAX_STEP 个字符。
        // 第一版会删整段，用户反馈「一下全删了」。
        for d in [4000, 5000, 60_000, 3_600_000] {
            let step = Step::from_hold(ms(d));
            assert!(
                step.chars <= tune::MAX_STEP as usize,
                "按住 {d}ms 时一次删了 {} 个字符，超过封顶 {}",
                step.chars,
                tune::MAX_STEP
            );
        }
    }

    #[test]
    fn ramps_through_the_expected_values() {
        // 0.5s 刚过：仍是 1（向上取整前 < 2）
        assert_eq!(Step::from_hold(ms(500)).chars, 1);
        // 1.0s：段 1 前段，约 1.8 → 取整 2
        assert_eq!(Step::from_hold(ms(1000)).chars, 2);
        // 1.8s：段 1 终点 = 3
        assert_eq!(Step::from_hold(ms(1800)).chars, 3);
        // 2.9s：段 2 中点，约 (3+8)/2 = 5.5 → 取整 6
        assert_eq!(Step::from_hold(ms(2900)).chars, 6);
        // 4.0s 及以后：封顶 8
        assert_eq!(Step::from_hold(ms(4000)).chars, 8);
        assert_eq!(Step::from_hold(ms(10_000)).chars, 8);
    }

    #[test]
    fn accelerated_flag_tracks_whether_it_actually_sped_up() {
        assert!(!Step::from_hold(ms(100)).accelerated);
        assert!(Step::from_hold(ms(1000)).accelerated);
    }

    // ── 状态机 ──────────────────────────────────────────────

    #[test]
    fn a_single_tap_is_never_accelerated() {
        let t0 = Instant::now();
        let mut r = BackspaceRush::default();
        let step = r.on_delete(false, true, t0);
        assert_eq!(step, Step::SINGLE);
        assert!(!r.is_holding(), "轻按之后不该处于按住状态");
    }

    #[test]
    fn holding_grows_the_step_over_time() {
        let t0 = Instant::now();
        let mut r = BackspaceRush::default();
        // 第一次重复事件：起算
        assert_eq!(r.on_delete(true, true, t0).chars, 1);
        // 0.2s 后：仍在缓冲期
        assert_eq!(r.on_delete(true, true, t0 + ms(200)).chars, 1);
        // 1s 后：刚开始加速，只删 2 个
        assert_eq!(r.on_delete(true, true, t0 + ms(1000)).chars, 2);
        // 2s 后：仍在缓坡上，远没到顶
        assert_eq!(r.on_delete(true, true, t0 + ms(2000)).chars, 4);
        // 4s 后：封顶 8
        assert_eq!(r.on_delete(true, true, t0 + ms(4000)).chars, 8);
    }

    #[test]
    fn releasing_resets_the_timer() {
        let t0 = Instant::now();
        let mut r = BackspaceRush::default();
        r.on_delete(true, true, t0);
        assert!(
            r.on_delete(true, true, t0 + ms(3000)).accelerated,
            "按住 3 秒应当已经加速"
        );
        // 松开：下一次 is_held=false 的按下
        assert_eq!(r.on_delete(false, true, t0 + ms(3100)), Step::SINGLE);
        assert!(!r.is_holding());
        // 重新按住要从头计时
        assert_eq!(r.on_delete(true, true, t0 + ms(3200)).chars, 1);
    }

    #[test]
    fn re_holding_starts_a_new_ramp() {
        // 按住 → 松开 → 立刻又按住。第二次不该继承第一次的进度。
        let t0 = Instant::now();
        let mut r = BackspaceRush::default();
        for i in 0..20 {
            r.on_delete(true, true, t0 + ms(i * 100));
        }
        r.on_delete(false, true, t0 + ms(2100));
        assert_eq!(
            r.on_delete(true, true, t0 + ms(2150)).chars,
            1,
            "重新按住必须从 1 开始，不能接着上一次的档位"
        );
    }

    #[test]
    fn disabled_never_accelerates() {
        let t0 = Instant::now();
        let mut r = BackspaceRush::default();
        for i in 0..100 {
            assert_eq!(
                r.on_delete(true, false, t0 + ms(i * 100)),
                Step::SINGLE,
                "关掉加速后按多久都只能删一个字符"
            );
        }
        assert!(!r.is_holding(), "关着的时候不该记状态");
    }

    #[test]
    fn enabling_mid_hold_starts_from_scratch() {
        let t0 = Instant::now();
        let mut r = BackspaceRush::default();
        // 关着按住很久
        for i in 0..50 {
            r.on_delete(true, false, t0 + ms(i * 100));
        }
        // 打开开关：应当从 1 开始，不是立刻封顶
        assert_eq!(r.on_delete(true, true, t0 + ms(5000)).chars, 1);
    }

    #[test]
    fn reset_clears_state() {
        let t0 = Instant::now();
        let mut r = BackspaceRush::default();
        r.on_delete(true, true, t0);
        assert!(r.is_holding());
        r.reset();
        assert!(!r.is_holding());
    }
}
