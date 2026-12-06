//! 排版用的基础类型与字形测量接口。
//!
//! 排版不依赖任何渲染器：字宽、字体度量通过 [`Measure`] 向调用方询问（应用层用 GPUI 的文字
//! 系统实现），产出的 [`crate::Item`] 由调用方绘制。类型的定义与语义沿用 Winc 的 `winc-render`
//! （https://github.com/DEEIX-AI/Winc，Apache-2.0 License），以便排版算法原样移植。

/// 颜色，非预乘的 sRGB 分量，范围 0–1。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    /// 红。
    pub r: f32,
    /// 绿。
    pub g: f32,
    /// 蓝。
    pub b: f32,
    /// 不透明度。
    pub a: f32,
}

impl Color {
    /// 用 `0xRRGGBB` 创建不透明颜色。
    pub const fn hex(rgb: u32) -> Color {
        Color {
            r: ((rgb >> 16) & 0xff) as f32 / 255.0,
            g: ((rgb >> 8) & 0xff) as f32 / 255.0,
            b: (rgb & 0xff) as f32 / 255.0,
            a: 1.0,
        }
    }

    /// 分量不变、不透明度为 `a` 的颜色。
    pub const fn alpha(self, a: f32) -> Color {
        Color { a, ..self }
    }
}

/// 矩形，逻辑像素。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    /// 左。
    pub x: f32,
    /// 上。
    pub y: f32,
    /// 宽。
    pub w: f32,
    /// 高。
    pub h: f32,
}

impl Rect {
    /// 用左上角和尺寸创建。
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    /// 右边界。
    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    /// 下边界。
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    /// 是否包含点 `(x, y)`。
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }

    /// 与 `other` 的交集（无交集时宽高为 0）。
    pub fn intersect(&self, other: Rect) -> Rect {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let (r, b) = (self.right().min(other.right()), self.bottom().min(other.bottom()));
        Rect::new(x, y, (r - x).max(0.0), (b - y).max(0.0))
    }

    /// 四边各向内收 `dx`、`dy`。
    pub fn inset(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, (self.w - 2.0 * dx).max(0.0), (self.h - 2.0 * dy).max(0.0))
    }
}

/// 描边的基本形状，坐标是逻辑像素。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stroke {
    /// 从 `(x0, y0)` 到 `(x1, y1)` 的线段。
    Line(f32, f32, f32, f32),
    /// 圆心 `(x, y)`、半径 `r` 的圆周。
    Circle(f32, f32, f32),
    /// 圆心 `(x, y)`、半径 `r`、从角度 `from` 到 `to`（弧度）的圆弧；0 指向右侧，y 向下。
    Arc(f32, f32, f32, f32, f32),
}

/// 排版用到的字体种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontKind {
    /// 等宽字体（代码）。
    Mono,
    /// 界面字体。
    Ui,
    /// 等宽字体的斜体。
    MonoItalic,
    /// 数学字体。
    Math,
    /// 终端字体（排版中不用）。
    Terminal,
    /// 终端斜体（同上）。
    TerminalItalic,
    /// 正文字体。
    Prose,
}

/// 模拟的粗体与斜体：后备字体（如中文）同样能加粗、倾斜。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Faux {
    /// 加粗。
    pub bold: bool,
    /// 倾斜。
    pub italic: bool,
}

/// 字体度量，逻辑像素。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Metrics {
    /// 基线以上（正数）。
    pub ascent: f32,
    /// 基线以下（正数）。
    pub descent: f32,
    /// 等宽一格的宽度（字符 `0` 的前进宽度）。
    pub cell: f32,
    /// 小写 `x` 的高度。
    pub x_height: f32,
    /// 大写字母高度。
    pub cap_height: f32,
}

/// 字形测量：排版唯一需要向渲染器询问的东西。
///
/// 实现必须是确定的（同样的参数同样的结果），排版缓存依赖这一点。
pub trait Measure {
    /// 字体 `kind` 在字号 `size` 下的度量。
    fn metrics(&self, kind: FontKind, size: f32) -> Metrics;

    /// 一段文字按 `faux` 绘制时的宽度。
    fn measure_faux(&mut self, kind: FontKind, faux: Faux, size: f32, text: &str) -> f32;

    /// 一段文字的宽度。
    fn measure(&mut self, kind: FontKind, size: f32, text: &str) -> f32 {
        self.measure_faux(kind, Faux::default(), size, text)
    }

    /// 字符 `c` 的前进宽度。
    fn advance_faux(&mut self, kind: FontKind, faux: Faux, size: f32, c: char) -> f32;

    /// 各字符的前进宽度，每个字符一项；emoji 序列的宽度记在第一个字符上，其余为 0。
    fn advances_faux(&mut self, kind: FontKind, faux: Faux, size: f32, chars: &[char]) -> Vec<f32> {
        chars.iter().map(|&c| self.advance_faux(kind, faux, size, c)).collect()
    }

    /// 字符 `c` 的墨迹在基线上、下的高度（正数）；没有墨迹（空白）时为 `None`。公式排版用。
    fn ink(&mut self, kind: FontKind, faux: Faux, size: f32, c: char) -> Option<(f32, f32)>;
}

/// 沿矩形描一圈、圆角半径为 `r` 的外框（四条边与四段圆弧）。
pub fn rounded_outline(x: f32, y: f32, w: f32, h: f32, r: f32) -> [Stroke; 8] {
    use std::f32::consts::{FRAC_PI_2, PI};
    let (right, bottom) = (x + w, y + h);
    [
        Stroke::Line(x + r, y, right - r, y),
        Stroke::Arc(right - r, y + r, r, -FRAC_PI_2, 0.0),
        Stroke::Line(right, y + r, right, bottom - r),
        Stroke::Arc(right - r, bottom - r, r, 0.0, FRAC_PI_2),
        Stroke::Line(right - r, bottom, x + r, bottom),
        Stroke::Arc(x + r, bottom - r, r, FRAC_PI_2, PI),
        Stroke::Line(x, bottom - r, x, y + r),
        Stroke::Arc(x + r, y + r, r, -PI, -FRAC_PI_2),
    ]
}
