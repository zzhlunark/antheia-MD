//! 与框架无关的颜色：`Rgb` / `Rgba`、插值、相对亮度与对比度。

use super::*;

/// 与框架无关的颜色。刻意不做 alpha —— 需要透明度时用 [`Rgb::with_alpha`]。
///
/// `Hash` 是必需的：`SyntaxColors`（进而整个代码块高亮缓存键）要能进
/// `HashMap`。`Eq`/`PartialEq` 本来就有，`Hash` 只是补上第三块拼图。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// 十六进制字面量，`0x1E1E1E`。
    pub const fn hex(v: u32) -> Self {
        Self::new((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }

    pub const fn with_alpha(self, a: f32) -> Rgba {
        Rgba {
            rgb: self,
            a: (a.clamp(0.0, 1.0) * 255.0).round() as u8,
        }
    }

    /// 线性插值，用于主题切换的交叉淡入。
    pub fn lerp(self, to: Rgb, t: f32) -> Rgb {
        let t = t.clamp(0.0, 1.0);
        let f = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Rgb::new(f(self.r, to.r), f(self.g, to.g), f(self.b, to.b))
    }

    /// 相对亮度（sRGB → 线性 → Y'）。用于自动决定前景/背景取黑取白。
    pub fn luminance(self) -> f32 {
        let f = |c: u8| {
            let c = c as f32 / 255.0;
            if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(self.r) + 0.7152 * f(self.g) + 0.0722 * f(self.b)
    }

    pub fn is_dark(self) -> bool {
        self.luminance() < 0.35
    }

    /// WCAG 2.1 对比度。
    ///
    /// 1.0 = 完全无对比，21.0 = 黑白。
    pub fn contrast(self, other: Rgb) -> f32 {
        let a = self.luminance();
        let b = other.luminance();
        let (hi, lo) = if a > b { (a, b) } else { (b, a) };
        (hi + 0.05) / (lo + 0.05)
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Rgba {
    pub rgb: Rgb,
    pub a: u8,
}

impl Rgba {
    pub fn lerp(self, to: Rgba, t: f32) -> Rgba {
        let rgb = self.rgb.lerp(to.rgb, t);
        let a = (self.a as f32 + (to.a as f32 - self.a as f32) * t.clamp(0.0, 1.0)).round() as u8;
        Rgba { rgb, a }
    }
}
