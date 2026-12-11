//! 侧栏文件夹的展开 / 收起：箭头转 90°，子项高度裁切着展开，子项依次淡入（间隔有上限）；
//! 收起时一起淡出，用进场的 2/3 时长。

use antheia_theme::motion::{self as m, FAST, STAGGER_MAX};
use cpui::{Color, Ui};

/// 文件夹此刻的开合进度。
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fold {
    /// 线性时间轴 0..=1。
    lin: f32,
    open: bool,
}

impl Fold {
    pub(crate) fn new(lin: f32, open: bool) -> Self {
        Self { lin: lin.clamp(0.0, 1.0), open }
    }

    /// 展开时间轴的总长：最后一项的延迟加一段淡入。
    fn total() -> std::time::Duration {
        FAST + STAGGER_MAX
    }

    /// 子项区域的高度比例（缓出），箭头也按它转。
    pub(crate) fn height(&self) -> f32 {
        if self.open {
            m::progress(Self::total().mul_f32(self.lin), FAST, m::ease_out_cubic)
        } else {
            m::ease_out_cubic(self.lin)
        }
    }

    /// 第 `i` 个子项的不透明度。
    pub(crate) fn alpha(&self, i: usize) -> f32 {
        if self.open { m::staggered(Self::total().mul_f32(self.lin), i, FAST) } else { self.lin }
    }

    pub(crate) fn shown(&self) -> bool {
        self.height() > 0.001
    }

    pub(crate) fn settled(&self) -> bool {
        self.lin == if self.open { 1.0 } else { 0.0 }
    }
}

/// 这一帧的开合进度；减少动效时直接到位。
pub(crate) fn fold(ui: &mut Ui<'_>, key: impl std::hash::Hash, open: bool) -> Fold {
    let d = if open { Fold::total() } else { m::exit(FAST) };
    let secs = if m::reduced() { 0.0 } else { d.as_secs_f32() };
    let lin = ui.animate_with(("fold", key), if open { 1.0 } else { 0.0 }, cpui::Motion::new(secs).linear());
    Fold::new(lin, open)
}

/// 折叠箭头：朝右的「>」，`turn` 为 1 时转到朝下。
pub(crate) fn chevron(ui: &mut Ui<'_>, size: f32, turn: f32, color: Color) {
    let a = turn.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
    let (s, c) = a.sin_cos();
    let mid = size / 2.0;
    let u = size / 12.0;
    let at = move |x: f32, y: f32| (mid + (x * c - y * s) * u, mid + (x * s + y * c) * u);
    let _ = ui.canvas(size, size).paint(move |p| {
        let (a, b, d) = (at(-1.5, -3.5), at(2.0, 0.0), at(-1.5, 3.5));
        p.line(a, b, 1.4, color);
        p.line(b, d, 1.4, color);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_staggers_children_and_lands() {
        let half = Fold::new(0.4, true);
        assert!(half.alpha(0) > half.alpha(3), "前面的先出");
        assert!(half.alpha(100) >= half.alpha(1000) && half.alpha(1000) == half.alpha(100), "延迟有上限");
        let done = Fold::new(1.0, true);
        assert_eq!(done.height(), 1.0);
        assert_eq!(done.alpha(50), 1.0);
        assert!(done.settled());
    }

    #[test]
    fn closing_fades_together_and_hides() {
        let mid = Fold::new(0.5, false);
        assert_eq!(mid.alpha(0), mid.alpha(9));
        let gone = Fold::new(0.0, false);
        assert!(!gone.shown());
        assert!(gone.settled());
    }
}
