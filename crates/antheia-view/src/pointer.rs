//! 指针的两种特殊模式：拖宽表格底下的滚动条，和按中键后的自动滚动（Windows 的习惯：
//! 中键点一下进入，移动鼠标决定方向和速度，再点任意键退出；按住中键拖动则松开即停）。

use std::time::Instant;

use antheia_engine::TableBar;
use cpui::{Frame, Rect};

use crate::paint::color;
use crate::palette::Palette;

/// 正在拖动的表格滚动条：按下时的指针 x 与当时的偏移。
#[derive(Debug, Clone, Copy)]
pub struct TableDrag {
    pub bar: TableBar,
    pub x0: f32,
    pub from: f32,
}

/// 中键自动滚动。
#[derive(Debug, Clone, Copy)]
pub struct AutoScroll {
    /// 起点（窗口坐标）。
    pub origin: (f32, f32),
    /// 当前指针 y（窗口坐标）。
    pub y: f32,
    /// 中键一直按着并拖动过：松开中键就结束。
    pub held: bool,
    last: Instant,
}

/// 离起点多近不动。
const DEAD: f32 = 10.0;

impl AutoScroll {
    pub fn new(x: f32, y: f32) -> Self {
        AutoScroll { origin: (x, y), y, held: false, last: Instant::now() }
    }

    /// 指针移动。按着中键拖出一段后记为「按住模式」。
    pub fn moved(&mut self, y: f32, middle_down: bool) {
        self.y = y;
        if middle_down && (y - self.origin.1).abs() > DEAD {
            self.held = true;
        }
    }

    /// 这一帧该滚的距离：离起点越远越快，略带加速，手感接近系统。
    pub fn step(&mut self) -> f32 {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32().min(0.05);
        self.last = now;
        let d = self.y - self.origin.1;
        let over = (d.abs() - DEAD).max(0.0);
        d.signum() * over.powf(1.35) * 0.9 * dt * 60.0 / 8.0
    }

    /// 起点处的标记：一个圆，上下各一个小三角，中心一个点。
    pub fn paint(&self, frame: &mut Frame<'_>, palette: &Palette, bg: antheia_engine::typeset::Color, clip: Rect) {
        let (x, y) = self.origin;
        let r = 13.0;
        frame.rect_clipped(Rect::new(x - r, y - r, r * 2.0, r * 2.0), r, color(bg.alpha(0.92)), clip);
        frame.stroke(&[cpui::Stroke::Circle(x, y, r - 0.5)], 1.0, color(palette.scrollbar.alpha(0.8)), clip);
        let ink = color(palette.scrollbar.alpha(0.95));
        frame.rect_clipped(Rect::new(x - 1.5, y - 1.5, 3.0, 3.0), 1.5, ink, clip);
        for up in [true, false] {
            let (tip, base) = if up { (y - 8.0, y - 4.0) } else { (y + 8.0, y + 4.0) };
            frame.polygon(&[(x, tip), (x + 3.5, base), (x - 3.5, base)], ink, clip);
        }
    }
}
