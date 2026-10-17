//! 连按加速：按住删除键不放时，越删越快。
//!
//! ## 问题
//!
//! 系统的自动重复（key repeat）是**等速**的 —— Windows 默认约 30 次/秒，
//! 按多久都是这个速度。用户按住删除键想清掉一大段时，只能看着光标
//! 一格一格挪，很急人。
//!
//! ## 做法
//!
//! 系统的重复事件本身不用改，我们改**每次事件删多少**：按住不放的
//! 重复次数越多，一次删掉的字符/单词越多。
//!
//! | 阶段 | 触发条件（连续重复次数） | 一次删多少 |
//! |---|---|---|
//! | 精确 | 0 ~ 9 | 1 个字符（正常删除） |
//! | 加速 | 10 ~ 19 | 1 个词 |
//! | 快速 | 20 ~ 39 | 一整行 |
//! | 冲刺 | 40+ | 一整段 |
//!
//! 头 10 次保持原样是关键：用户只是手抖多按了两下，不该突然吃掉一个
//! 单词。10 次约等于按住 0.3 秒，正好是「确实想多删」的门槛。
//!
//! ## 为什么按次数而不是按时间
//!
//! 系统的重复间隔是用户自己配的（Windows 里能从 250ms 调到 30ms）。
//! 按**次数**分级，重键盘慢的用户也删得动，而不会因为间隔长就永远
//! 到不了加速档。
//!
//! ## 状态在哪
//!
//! [`BackspaceRush`] 只是两个字段，放在 `Editor` 里。它**不需要**
//! 定时器：系统的事件自己会来，我们只在事件到达时看一眼计数。
//! 这也意味着松开按键后无需任何清理 —— 只要收到一次 `is_held == false`
//! 的按下就归零。

/// 一次删除动作的粒度。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Granularity {
    /// 一个字符（正常删除）
    Char,
    /// 一个词
    Word,
    /// 一整行（不含行尾换行）
    Line,
    /// 一整段（到下一个空行为止）
    Paragraph,
}

impl Granularity {
    /// 「一次删多少」的说明，供设置面板与帮助文案使用。
    pub fn label(self) -> &'static str {
        match self {
            Granularity::Char => "字符",
            Granularity::Word => "词",
            Granularity::Line => "行",
            Granularity::Paragraph => "段",
        }
    }
}

/// 连按计数器。放在 `Editor` 里，每次删除键按下走一遍。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BackspaceRush {
    /// 连续重复次数。松开按键时归零。
    streak: u32,
}

impl BackspaceRush {
    /// 记录一次按下，返回**这一次**该用什么粒度删。
    ///
    /// * `is_held` —— 平台的「这是自动重复」标志（Windows 上来自
    ///   WM_KEYDOWN 的 lParam bit 30，gpui 已解析好）。
    /// * `enabled` —— 用户是否开了这个功能。关掉时永远返回 `Char`，
    ///   但**仍然计数**，这样刚打开就能立刻接上进度 —— 不，恰恰相反：
    ///   关着的时候不该累计，否则用户打开开关的瞬间就处于冲刺档。
    ///   所以关着时直接把计数清掉。
    ///
    /// 关键：**只有 `is_held` 才累计**。用户一下一下手敲删除键（两次
    /// 之间松开了）永远是 `Char`，不会被误加速。
    pub fn on_delete(&mut self, is_held: bool, enabled: bool) -> Granularity {
        if !enabled {
            self.streak = 0;
            return Granularity::Char;
        }
        if !is_held {
            // 这是「新的一次按下」，不是自动重复
            self.streak = 0;
            return Granularity::Char;
        }
        self.streak = self.streak.saturating_add(1);
        Granularity::from_streak(self.streak)
    }

    /// 当前连按了多少次（测试与调试用）。
    pub fn streak(&self) -> u32 {
        self.streak
    }

    /// 松开按键 / 失去焦点时归零。
    pub fn reset(&mut self) {
        self.streak = 0;
    }
}

impl Granularity {
    /// 连按次数 → 粒度。阈值集中在这里，测试直接盯这张表。
    pub fn from_streak(streak: u32) -> Self {
        match streak {
            0..=9 => Granularity::Char,
            10..=19 => Granularity::Word,
            20..=39 => Granularity::Line,
            _ => Granularity::Paragraph,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 模拟「按住不放」：连续 N 次 is_held=true。
    fn hold(rush: &mut BackspaceRush, n: u32, enabled: bool) -> Vec<Granularity> {
        (0..n).map(|_| rush.on_delete(true, enabled)).collect()
    }

    #[test]
    fn first_press_is_always_a_single_char() {
        let mut r = BackspaceRush::default();
        assert_eq!(r.on_delete(false, true), Granularity::Char);
    }

    #[test]
    fn a_few_taps_stay_at_char_granularity() {
        // 用户只是手抖多按了几下：前 9 次重复必须一律按字符删。
        // 这条盯住「别刚按住就吃掉一个单词」。
        let mut r = BackspaceRush::default();
        let g = hold(&mut r, 9, true);
        assert!(
            g.iter().all(|x| *x == Granularity::Char),
            "前 9 次重复应当仍是字符粒度，实际: {g:?}"
        );
    }

    #[test]
    fn granularity_climbs_through_the_stages() {
        let mut r = BackspaceRush::default();
        let g = hold(&mut r, 50, true);
        // `g[i]` 是「第 i+1 次重复」。streak 从 1 开始计，所以
        // 阈值 10 → 第 10 次重复开始进词档，即 `g[9]`。
        assert_eq!(g[0], Granularity::Char, "第 1 次重复");
        assert_eq!(g[8], Granularity::Char, "第 9 次重复仍在精确档");
        assert_eq!(g[9], Granularity::Word, "第 10 次重复进入词档");
        assert_eq!(g[18], Granularity::Word, "第 19 次");
        assert_eq!(g[19], Granularity::Line, "第 20 次进入行档");
        assert_eq!(g[38], Granularity::Line, "第 39 次");
        assert_eq!(g[39], Granularity::Paragraph, "第 40 次进入段档");
        assert_eq!(g[49], Granularity::Paragraph, "段档封顶，不再往上");
    }

    #[test]
    fn releasing_the_key_resets_the_streak() {
        let mut r = BackspaceRush::default();
        hold(&mut r, 30, true);
        assert!(r.streak() > 0);
        // 松开：再来一次 is_held=false 的按下
        assert_eq!(r.on_delete(false, true), Granularity::Char);
        assert_eq!(r.streak(), 0, "松开后计数必须归零");
        // 重新按住：又要从头爬
        assert_eq!(r.on_delete(true, true), Granularity::Char);
        assert_eq!(r.streak(), 1);
    }

    #[test]
    fn disabled_never_accelerates_and_does_not_accumulate() {
        let mut r = BackspaceRush::default();
        let g = hold(&mut r, 100, false);
        assert!(
            g.iter().all(|x| *x == Granularity::Char),
            "关掉加速后，按多久都只能按字符删"
        );
        assert_eq!(r.streak(), 0, "关着的时候不能偷偷累计");
    }

    #[test]
    fn enabling_mid_hold_starts_from_scratch() {
        // 关着按了 50 次，然后打开开关 —— 不该立刻处于冲刺档。
        let mut r = BackspaceRush::default();
        hold(&mut r, 50, false);
        assert_eq!(r.on_delete(true, true), Granularity::Char);
        assert_eq!(r.streak(), 1);
    }

    #[test]
    fn streak_thresholds_are_monotonic() {
        // 粒度只能越来越粗，不能倒退（防止以后改阈值时写错区间）
        let mut prev = 0u8;
        for s in 0..100 {
            let cur = match Granularity::from_streak(s) {
                Granularity::Char => 0,
                Granularity::Word => 1,
                Granularity::Line => 2,
                Granularity::Paragraph => 3,
            };
            assert!(cur >= prev, "连按 {s} 次时粒度倒退了");
            prev = cur;
        }
        assert_eq!(prev, 3, "应当能达到最粗的段粒度");
    }

    #[test]
    fn every_granularity_has_a_label() {
        for g in [
            Granularity::Char,
            Granularity::Word,
            Granularity::Line,
            Granularity::Paragraph,
        ] {
            assert!(!g.label().is_empty());
        }
    }
}
