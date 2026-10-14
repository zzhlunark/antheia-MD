//! 行的**位置过渡动画**：回车插入新行、方向键移动光标导致行换位时，
//! 让行「滑」到新位置，而不是啪一下跳过去。
//!
//! ## 为什么不是「给整篇文档算一个偏移」
//!
//! 回车在段落中间插入一行时，**改动点以上的行完全没动**，只有它下面的
//! 行整体下移一行。整篇一起动看起来就像「整个屏幕抖了一下」——
//! 那比不做动画还糟。所以这里按**行**记录各自的目标位置，
//! 只有真的位移过的行才动。
//!
//! ## 为什么用「位移量」而不是「记录上一帧每个行的 y」
//!
//! 行是**没有稳定身份**的：插入一行之后，原来第 5 行的内容变成了第 6 行，
//! `line` 下标已经指向别的文字了。拿下标去查「它上一帧在哪」会把
//! 不同内容的行配成一对，得到一堆毫无意义的位移。
//!
//! 所以这里反过来做：**由调用方告诉本模块「这一行这次被整体移动了
//! 多少像素」**（几何层本来就知道 —— 插入一行就是给它下面所有行
//! 加一个行高），本模块负责把这个突变**平滑掉**。
//!
//! 具体做法是维护一张 `line → 尚未追平的残余位移` 的表：
//! - 调用方报「第 i 行这次下移了 `d` 像素」→ 记 `residual[i] -= d`
//!   （即「它现在显示的位置比它应该在的位置高 `d`」，要慢慢沉下去）
//! - 每帧把 `residual` 按指数衰减推向 0，并返回当前所有非零残余
//! - 绘制时把 `y_top` 加上这个残余
//!
//! 于是「下移一行」在视觉上表现为：行从原位置**滑**到新位置。
//! 衰减到阈值以下就归零并停止请求重绘 —— 静止时开销是 0。
//!
//! ## 与 `CaretAnim` 的关系
//!
//! 两者是同一套思路（指数平滑、改目标而不是改插值、只在变了才重绘），
//! 但管的东西不同：`CaretAnim` 管光标那**一个**点的位置，
//! `LineShift` 管**若干行**各自的纵向位移。光标的位置由几何层
//! （`caret_pos`）算出来，而几何层读的是已经加上残余的 `y_top`，
//! 所以光标会**跟着它所在的那一行一起滑**，不需要额外接线。

use std::collections::HashMap;

/// 位置过渡的时间常数（毫秒）**默认值**。
///
/// 比光标的 20ms 略大一点：光标是「一个点」，跟得紧才跟手；
/// 行是「一整段文字在动」，太快会显得像跳、看不出是在滑。
/// 32ms 时 95% 到位约 96ms —— 一帧 16ms 下大约 6 帧走完，
/// 用户感知是「轻轻让开」，而不是「等它滑完」。
///
/// 这是一个**手感偏好**，所以用户可以改（设置面板里三档 + 关闭）。
pub const LINE_SHIFT_TAU_MS_DEFAULT: f32 = 32.0;

/// 时间常数的下界（毫秒）。低于这个值就当**关闭动画**处理。
///
/// 不取「无限接近 0」是因为指数平滑在 tau 极小时会在一帧内跨完，
/// 那等于没动画却还留着残余表和定时器 —— 不如干脆不做。
const LINE_SHIFT_TAU_MIN: f32 = 1.0;

/// 单帧步长上限（毫秒）。
///
/// 与 `CaretAnim` 同样的理由：定时器可能睡过头，一次 `dt` 很大时
/// 指数平滑会一步跨过大部分距离，看起来是「先跳一下再微调」。
/// 封顶之后起步永远很轻。
const LINE_SHIFT_MAX_STEP_MS: f64 = 16.0;

/// 残余位移小于这个值（px）就算追平了。
const LINE_SHIFT_EPS: f32 = 0.35;

/// 单次位移超过这个值（px）就**不做动画**，直接落位。
///
/// 大跨度位移（比如按 Ctrl+Home、跳到大纲的某一节、换文档）
/// 如果也插值，屏幕上会出现一段「文字飞过去」—— 那不是「不突兀」，
/// 那是眼花。这类跳转的正确表现就是立刻到位。
const LINE_SHIFT_MAX_ANIMATED: f32 = 120.0;

/// 一张表最多同时跟踪多少行。
///
/// 只有**视口内**的行会被上报（见 `doc_view` 的调用点），
/// 所以正常规模是几十行。上限只是防御性的：万一调用方改成全文档上报，
/// 也不至于让这张表随着文档长度无限增长（那是内存回归）。
const LINE_SHIFT_MAX_ENTRIES: usize = 512;

/// 行的位置过渡状态。
#[derive(Clone, Debug)]
pub struct LineShift {
    /// `line 下标 → 还需要补上的纵向位移`（px）。
    ///
    /// 正数 = 这一行当前画得**偏低**，要往上走；负数 = 偏低反过来。
    /// 之所以存「残余」而不是「当前位移」，是因为它天然收敛到 0 ——
    /// 追平的行可以整条删掉，静止时表是空的。
    residual: HashMap<usize, f32>,
    /// 时间常数（毫秒）。来自设置，`0` 表示**关闭动画**。
    tau_ms: f32,
}

impl Default for LineShift {
    fn default() -> Self {
        Self {
            residual: HashMap::new(),
            tau_ms: LINE_SHIFT_TAU_MS_DEFAULT,
        }
    }
}

impl LineShift {
    pub fn new() -> Self {
        Self::default()
    }

    /// 设置时间常数（毫秒）。`0` 或更小 = 关闭动画。
    ///
    /// 关闭时会把已有残余**立刻清掉**：否则用户一关动画，屏幕上
    /// 那几行会停在滑到一半的位置上，直到下次编辑才回正 ——
    /// 那看起来像是「关掉动画之后排版坏了」。
    pub fn set_tau_ms(&mut self, tau_ms: f32) {
        let t = if tau_ms.is_finite() { tau_ms.max(0.0) } else { 0.0 };
        if t < LINE_SHIFT_TAU_MIN {
            self.residual.clear();
        }
        self.tau_ms = t;
    }

    /// 动画是否处于**启用**状态。
    pub fn enabled(&self) -> bool {
        self.tau_ms >= LINE_SHIFT_TAU_MIN
    }

    /// 是否还有行在动。
    pub fn is_active(&self) -> bool {
        !self.residual.is_empty()
    }

    /// 有没有任何一行需要重绘。
    pub fn is_empty(&self) -> bool {
        self.residual.is_empty()
    }

    /// 这一行当前需要额外加上多少像素（没有就是 0）。
    #[inline]
    pub fn offset_of(&self, line: usize) -> f32 {
        self.residual.get(&line).copied().unwrap_or(0.0)
    }

    /// 报告「这些行这次被整体移动了 `delta` 像素」。
    ///
    /// `delta` 是**新位置减旧位置**：正数表示行往下走了（回车在它上面插了一行）。
    /// 收到之后这一行会从「旧位置」开始，慢慢滑到新位置。
    ///
    /// 调用方只应上报**视口内**且**同属一次编辑**的连续行 ——
    /// 见 `doc_view` 里那一处调用。
    pub fn report_shift(&mut self, lines: impl IntoIterator<Item = usize>, delta: f32) {
        // 关闭动画时什么都不做：调用方不必知道设置，几何照旧落位。
        if !self.enabled() {
            return;
        }
        // 位移太小不值得动（亚像素），太大不该动（那是跳转）。
        // 两者都直接落位：把可能存在的残余清掉，保证状态干净。
        if delta.abs() < LINE_SHIFT_EPS || delta.abs() > LINE_SHIFT_MAX_ANIMATED {
            for line in lines {
                self.residual.remove(&line);
            }
            return;
        }
        for line in lines {
            // 已经有残余就**叠加**：连续两次回车时，第二次是在
            // 第一次还没追平时又挪了一格，两个位移要加起来，
            // 否则第一段的位移会被丢弃、那一行会瞬移。
            let slot = self.residual.entry(line).or_insert(0.0);
            *slot -= delta;
            if slot.abs() < LINE_SHIFT_EPS {
                // 正负抵消（比如下移一格又上移一格）→ 不用动
                self.residual.remove(&line);
            }
        }
        self.enforce_cap();
    }

    /// 推进 `dt_ms` 毫秒。返回是否有任何一行的位置发生了变化。
    pub fn advance(&mut self, dt_ms: f64) -> bool {
        if self.residual.is_empty() {
            return false;
        }
        let step_ms = dt_ms.max(0.0).min(LINE_SHIFT_MAX_STEP_MS);
        let tau = self.tau_ms.max(LINE_SHIFT_TAU_MIN) as f64;
        let k = (1.0 - (-step_ms / tau).exp()) as f32;
        let mut changed = false;
        self.residual.retain(|_, r| {
            // 残余是在**收敛到 0**：每一步都往 0 靠 `k` 的比例
            *r *= 1.0 - k;
            if r.abs() < LINE_SHIFT_EPS {
                // 追平了 —— 归零并移除，于是 is_active 变假、停止排帧
                return false;
            }
            changed = true;
            true
        });
        changed
    }

    /// 立刻全部落位（换文档、跳转、退出动画时用）。
    pub fn snap(&mut self) {
        self.residual.clear();
    }

    /// 距离下一次推进最多等多久（ms）。
    ///
    /// 有行在动就密一点（16ms，跟手）；没在动就让它一直睡着 ——
    /// 返回一个很大的值，调用方据此**不再排帧**。
    pub fn next_tick_ms(&self) -> u64 {
        if self.residual.is_empty() { 1_000 } else { 16 }
    }

    /// 表太大时丢掉位移最小的一半。
    ///
    /// 防御性上限：正常只跟踪视口内几十行，走到这里说明调用方
    /// 上报的规模不对。丢最小的那些是为了「宁可少动几行，
    /// 也不要让这张表随文档变长」—— 动画是锦上添花，内存不是。
    fn enforce_cap(&mut self) {
        if self.residual.len() <= LINE_SHIFT_MAX_ENTRIES {
            return;
        }
        let mut mags: Vec<(usize, f32)> =
            self.residual.iter().map(|(&l, &r)| (l, r.abs())).collect();
        // 小的排前面
        mags.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        let drop_n = self.residual.len() - LINE_SHIFT_MAX_ENTRIES / 2;
        for (line, _) in mags.into_iter().take(drop_n) {
            self.residual.remove(&line);
        }
    }

    /// 当前跟踪的行数（测试与诊断用）。
    #[doc(hidden)]
    pub fn tracked_lines(&self) -> usize {
        self.residual.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 上报位移后，那一行**立刻**画在旧位置（整段位移都还是残余）。
    #[test]
    fn a_reported_shift_starts_fully_displaced() {
        let mut s = LineShift::new();
        s.report_shift([5], 20.0);
        assert!((s.offset_of(5) + 20.0).abs() < 0.01, "应当先画在旧位置（-20）");
        assert!(s.is_active());
        // 没上报过的行不受影响
        assert_eq!(s.offset_of(4), 0.0);
    }

    /// 推进之后残余单调收敛到 0，并且最终**自动停止**（表清空）。
    ///
    /// 「最终停下来」是硬要求：停不下来就等于一个常驻定时器，
    /// 那正是 CONVENTIONS.md §2 明令禁止的「永远在跑的动画」。
    #[test]
    fn the_shift_converges_and_then_stops() {
        let mut s = LineShift::new();
        s.report_shift([3], 24.0);
        let mut prev = s.offset_of(3).abs();
        let mut frames = 0;
        while s.is_active() {
            s.advance(16.0);
            let now = s.offset_of(3).abs();
            assert!(now <= prev + 0.001, "残余必须单调收敛：{prev} → {now}");
            prev = now;
            frames += 1;
            assert!(frames < 100, "应当在 100 帧内停住，实际用了 {frames}");
        }
        assert_eq!(s.tracked_lines(), 0, "追平后必须把条目删掉");
        assert!(!s.is_active());
        // 约 6 帧（≈96ms）—— 与注释里写的一致
        assert!((4..=12).contains(&frames), "收敛帧数不合理：{frames}");
    }

    /// 位移太小时不动（亚像素；直接落位，不产生残余）。
    #[test]
    fn a_tiny_shift_does_not_animate() {
        let mut s = LineShift::new();
        s.report_shift([1], 0.1);
        assert!(!s.is_active(), "亚像素位移不该触发动画");
    }

    /// 位移太大时直接落位 —— 跳转类操作「飞过去」比不做动画更糟。
    #[test]
    fn a_huge_shift_snaps_instead_of_flying() {
        let mut s = LineShift::new();
        s.report_shift([7], 500.0);
        assert!(!s.is_active(), "大跨度跳转必须直接落位");
        assert_eq!(s.offset_of(7), 0.0);
    }

    /// 大跨度上报还会**清掉**已有的残余 —— 否则跳转后残留的几像素
    /// 会让文字落在一个偏掉的位置上。
    #[test]
    fn a_huge_shift_clears_existing_residual() {
        let mut s = LineShift::new();
        s.report_shift([7], 20.0);
        assert!(s.is_active());
        s.report_shift([7], 500.0);
        assert!(!s.is_active(), "跳转必须把残余清干净");
    }

    /// 连续两次回车：位移**叠加**，不能丢掉第一段。
    #[test]
    fn consecutive_shifts_accumulate() {
        let mut s = LineShift::new();
        s.report_shift([9], 20.0);
        s.advance(16.0); // 追平一部分
        let mid = s.offset_of(9);
        assert!(mid < 0.0 && mid > -20.0, "应当在收敛途中：{mid}");
        s.report_shift([9], 20.0);
        let after = s.offset_of(9);
        assert!(
            after < mid,
            "第二次位移必须叠加上去（更负），实际 {after} vs {mid}"
        );
    }

    /// 下移一格又上移一格 → 互相抵消，不该留下动画。
    #[test]
    fn opposite_shifts_cancel_out() {
        let mut s = LineShift::new();
        s.report_shift([2], 20.0);
        s.report_shift([2], -20.0);
        assert!(!s.is_active(), "一上一下应当抵消");
    }

    /// `snap()` 立刻清空。
    #[test]
    fn snap_clears_everything() {
        let mut s = LineShift::new();
        s.report_shift([1, 2, 3], 18.0);
        assert_eq!(s.tracked_lines(), 3);
        s.snap();
        assert!(!s.is_active());
        assert_eq!(s.tracked_lines(), 0);
    }

    /// 空闲时**不排帧**：没在动就必须返回一个很大的 tick 间隔，
    /// 让调用方彻底停下来（空闲开销 0）。
    #[test]
    fn idle_asks_for_no_more_frames() {
        let s = LineShift::new();
        assert!(s.next_tick_ms() >= 1000, "空闲时不该继续排帧");
        let mut s2 = LineShift::new();
        s2.report_shift([1], 20.0);
        assert_eq!(s2.next_tick_ms(), 16, "动的时候要密");
    }

    /// 表有上限 —— 动画不许变成随文档长度增长的内存。
    #[test]
    fn the_tracking_table_is_bounded() {
        let mut s = LineShift::new();
        for line in 0..5000 {
            s.report_shift([line], 10.0);
        }
        assert!(
            s.tracked_lines() <= LINE_SHIFT_MAX_ENTRIES,
            "跟踪的行数必须封顶，实际 {}",
            s.tracked_lines()
        );
    }

    // ── 时长可调 / 可关闭 ───────────────────────────────

    /// 默认就是文档里写的那个 32ms。
    #[test]
    fn the_default_tau_matches_the_documented_value() {
        assert_eq!(LineShift::new().tau_ms, LINE_SHIFT_TAU_MS_DEFAULT);
        assert_eq!(LINE_SHIFT_TAU_MS_DEFAULT, 32.0);
    }

    /// `tau = 0` 表示**关闭动画**：上报不产生任何残余。
    #[test]
    fn zero_tau_disables_the_animation() {
        let mut s = LineShift::new();
        s.set_tau_ms(0.0);
        assert!(!s.enabled());
        s.report_shift([1, 2, 3], 28.0);
        assert!(!s.is_active(), "关掉之后不许还有动画");
        assert_eq!(s.offset_of(1), 0.0, "关掉之后位移必须恒为 0");
    }

    /// 关掉时要把**已经在动**的残余立刻清掉。
    ///
    /// 否则用户一关动画，那几行就停在滑到一半的位置上，直到下次编辑
    /// 才回正 —— 看起来像是「关掉动画之后排版坏了」。
    #[test]
    fn disabling_the_animation_clears_residual_in_flight() {
        let mut s = LineShift::new();
        s.report_shift([5], 28.0);
        s.advance(8.0); // 滑到一半
        assert!(s.is_active());
        assert_ne!(s.offset_of(5), 0.0, "此刻应当还没归位");

        s.set_tau_ms(0.0);
        assert!(!s.is_active(), "关闭时必须立刻归位");
        assert_eq!(s.offset_of(5), 0.0, "关闭后不许停在半路");
        assert!(
            s.next_tick_ms() >= 1000,
            "关闭后不该再要求排帧"
        );
    }

    /// 时长越大，同一帧走过的比例越小（滑得越慢）。
    ///
    /// ⚠️ 残余存的是「**还差多少才归位**」，所以它在收敛途中是**负数**：
    /// 走得越少 = 离 0 越远 = **更负**。别把方向写反了。
    #[test]
    fn a_larger_tau_moves_more_slowly() {
        // 返回「已经走掉的比例」：1 - |残余| / 初始位移
        let progress = |tau: f32| {
            let mut s = LineShift::new();
            s.set_tau_ms(tau);
            s.report_shift([1], 28.0);
            s.advance(16.0);
            1.0 - s.offset_of(1).abs() / 28.0
        };
        let fast = progress(20.0);
        let slow = progress(56.0);
        assert!(
            slow < fast,
            "tau 越大同一帧走得越少：slow={slow} 应当 < fast={fast}"
        );
        // 两者都应当还没走完
        assert!(fast < 1.0 && slow < 1.0, "一帧不该直接走完");
        assert!(fast > 0.0 && slow > 0.0, "一帧总该走一点");
    }

    /// 非有限值不能污染状态（NaN 会让所有比较恒为 false，
    /// 动画就永远追不平、定时器永不停止）。
    #[test]
    fn a_non_finite_tau_is_rejected() {
        let mut s = LineShift::new();
        s.set_tau_ms(f32::NAN);
        assert!(!s.enabled(), "NaN 应当按关闭处理，而不是留着跑");
        s.set_tau_ms(f32::INFINITY);
        assert!(s.tau_ms.is_finite(), "tau 必须始终是有限值");
    }
}
