//! 设计 token。
//!
//! 铁律：本 crate **不依赖 gpui**。颜色用自己的 `Rgb` 表达，由 app 层转成
//! `gpui::Hsla`。这样主题能被单测、能持久化、也能在非 GUI 环境里用。

use serde::{Deserialize, Serialize};

/// 与框架无关的颜色。刻意不做 alpha —— 需要透明度时用 [`Rgb::with_alpha`]。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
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

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Appearance {
    Dark,
    Light,
}

/// 排版比例。Typora 的字级与行距，量出来的不是猜的。
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Typography {
    /// 正文字号（px）
    pub body_size: f32,
    /// 行高倍数（乘字号）
    pub line_height: f32,
    /// 内容区行宽（em）。Typora 默认 46。
    pub measure_em: f32,
    /// 字距（em）。负值让中文与西文混排更紧实。
    pub letter_spacing: f32,
    /// 标题字号相对正文的倍数，按级别索引 0..=5
    pub heading_scale: [f32; 6],
    /// 标题字重
    pub heading_weight: [u16; 6],
    /// 段间距（em）
    pub paragraph_gap: f32,
    /// 代码块字号相对正文的倍数
    pub code_scale: f32,
    /// 行内代码字号相对正文的倍数
    pub inline_code_scale: f32,
}

impl Default for Typography {
    fn default() -> Self {
        Self {
            body_size: 16.0,
            line_height: 1.75,
            measure_em: 46.0,
            letter_spacing: -0.01,
            //        h1    h2    h3    h4   h5   h6
            heading_scale: [1.90, 1.50, 1.25, 1.10, 1.00, 0.92],
            heading_weight: [700, 700, 600, 600, 600, 600],
            paragraph_gap: 0.85,
            code_scale: 0.875,
            inline_code_scale: 0.9,
        }
    }
}

/// 间距刻度（px）。所有内边距/外边距只能取这里的值，
/// 否则「一致性」会在几十次改动后悄悄失效。
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Spacing {
    pub xs: f32,
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub xl: f32,
}

impl Default for Spacing {
    fn default() -> Self {
        Self { xs: 4.0, sm: 8.0, md: 14.0, lg: 22.0, xl: 36.0 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SyntaxColors {
    pub plain: Rgb,
    pub keyword: Rgb,
    pub string: Rgb,
    pub number: Rgb,
    pub comment: Rgb,
    pub function: Rgb,
    pub type_name: Rgb,
    pub operator: Rgb,
    pub punctuation: Rgb,
    pub constant: Rgb,
    pub attribute: Rgb,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Theme {
    pub name: &'static str,
    pub appearance: Appearance,

    // ── 表面 ─────────────────────────────────────────────
    pub bg: Rgb,
    /// 侧栏/工具条等「略高一层」的表面
    pub surface: Rgb,
    /// 代码块 / 引用块的底色
    pub surface_alt: Rgb,
    pub border: Rgb,
    pub border_strong: Rgb,

    // ── 文字 ─────────────────────────────────────────────
    pub text: Rgb,
    pub text_muted: Rgb,
    pub text_faint: Rgb,
    /// 选中块时，块内非光标文字的颜色
    pub text_inactive: Rgb,

    // ── 交互 ─────────────────────────────────────────────
    pub accent: Rgb,
    pub accent_muted: Rgb,
    pub caret: Rgb,
    pub selection: Rgba,
    pub selection_inactive: Rgba,
    pub hover: Rgba,
    pub focus_ring: Rgb,

    // ── 排版元素 ─────────────────────────────────────────
    pub heading: Rgb,
    pub quote_text: Rgb,
    pub quote_bar: Rgb,
    pub code_bg: Rgb,
    pub code_fg: Rgb,
    pub code_border: Rgb,
    pub inline_code_bg: Rgb,
    pub inline_code_fg: Rgb,
    pub marker: Rgb,
    pub link: Rgb,
    pub link_hover: Rgb,
    pub hr: Rgb,
    pub table_border: Rgb,
    pub table_header_bg: Rgb,
    pub task_done: Rgb,
    pub math_fg: Rgb,

    // ── 合成 ─────────────────────────────────────────────
    pub typography: Typography,
    pub spacing: Spacing,
    pub syntax: SyntaxColors,

    /// 圆角刻度
    pub radius_sm: f32,
    pub radius_md: f32,
    pub radius_lg: f32,
}

impl Theme {
    /// 暗色为默认 —— Typora 也是这样，长时间写文档更省眼。
    pub fn default_theme() -> &'static Theme {
        &DARK
    }

    pub fn by_appearance(a: Appearance) -> &'static Theme {
        match a {
            Appearance::Dark => &DARK,
            Appearance::Light => &LIGHT,
        }
    }

    pub fn other_appearance(&self) -> Appearance {
        match self.appearance {
            Appearance::Dark => Appearance::Light,
            Appearance::Light => Appearance::Dark,
        }
    }
}

/// 与 GitHub Dark 同源、但把饱和度压下去一档 —— 纯黑背景上的高饱和色很吵。
pub static DARK: Theme = Theme {
    name: "Antheia Dark",
    appearance: Appearance::Dark,

    bg: Rgb::hex(0x16171A),
    surface: Rgb::hex(0x1C1E22),
    surface_alt: Rgb::hex(0x212429),
    border: Rgb::hex(0x2B2E35),
    border_strong: Rgb::hex(0x3A3E47),

    text: Rgb::hex(0xDDE1E6),
    text_muted: Rgb::hex(0x9AA3AE),
    text_faint: Rgb::hex(0x6B7280),
    text_inactive: Rgb::hex(0x6E7681),

    accent: Rgb::hex(0x6EA8FE),
    accent_muted: Rgb::hex(0x2D4A7C),
    caret: Rgb::hex(0xE6EDF3),
    selection: Rgb::hex(0x2F5C9E).with_alpha(0.42),
    selection_inactive: Rgb::hex(0x3A3F4A).with_alpha(0.35),
    hover: Rgb::hex(0xFFFFFF).with_alpha(0.06),
    focus_ring: Rgb::hex(0x4A7FD4),

    heading: Rgb::hex(0xF0F3F6),
    quote_text: Rgb::hex(0xA8B0BA),
    quote_bar: Rgb::hex(0x4A5568),
    code_bg: Rgb::hex(0x1B1D21),
    code_fg: Rgb::hex(0xD4D8DE),
    code_border: Rgb::hex(0x2A2D33),
    inline_code_bg: Rgb::hex(0x262A31),
    inline_code_fg: Rgb::hex(0xE8B86D),
    marker: Rgb::hex(0x7D8590),
    link: Rgb::hex(0x6EA8FE),
    link_hover: Rgb::hex(0x9CC4FF),
    hr: Rgb::hex(0x33373F),
    table_border: Rgb::hex(0x32363E),
    table_header_bg: Rgb::hex(0x1F2227),
    task_done: Rgb::hex(0x5BA85F),
    math_fg: Rgb::hex(0xDCE6F0),

    syntax: SyntaxColors {
        plain: Rgb::hex(0xD4D8DE),
        keyword: Rgb::hex(0xD98BCE),
        string: Rgb::hex(0x9ECB95),
        number: Rgb::hex(0xE5A86C),
        comment: Rgb::hex(0x6B7280),
        function: Rgb::hex(0x7FC7E8),
        type_name: Rgb::hex(0xE5C07B),
        operator: Rgb::hex(0x9AA3AE),
        punctuation: Rgb::hex(0x8B939E),
        constant: Rgb::hex(0xE5A86C),
        attribute: Rgb::hex(0xC0A5E8),
    },

    typography: Typography {
        body_size: 16.0,
        line_height: 1.75,
        measure_em: 46.0,
        letter_spacing: -0.01,
        heading_scale: [1.90, 1.50, 1.25, 1.10, 1.00, 0.92],
        heading_weight: [700, 700, 600, 600, 600, 600],
        paragraph_gap: 0.85,
        code_scale: 0.875,
        inline_code_scale: 0.9,
    },
    spacing: Spacing { xs: 4.0, sm: 8.0, md: 14.0, lg: 22.0, xl: 36.0 },

    radius_sm: 4.0,
    radius_md: 8.0,
    radius_lg: 12.0,
};

/// 纸感白，不是纯白 —— 纯白背景在长时间阅读下刺眼且显得廉价。
pub static LIGHT: Theme = Theme {
    name: "Antheia Light",
    appearance: Appearance::Light,

    bg: Rgb::hex(0xFCFCFA),
    surface: Rgb::hex(0xF5F5F2),
    surface_alt: Rgb::hex(0xF0F0EC),
    border: Rgb::hex(0xE2E2DD),
    border_strong: Rgb::hex(0xCFCFC8),

    text: Rgb::hex(0x2A2C30),
    text_muted: Rgb::hex(0x63676E),
    text_faint: Rgb::hex(0x9398A0),
    text_inactive: Rgb::hex(0xA8ADB5),

    accent: Rgb::hex(0x2563C9),
    accent_muted: Rgb::hex(0xBFD3F0),
    caret: Rgb::hex(0x1F2226),
    selection: Rgb::hex(0xA9C8EE).with_alpha(0.45),
    selection_inactive: Rgb::hex(0xD8D8D2).with_alpha(0.5),
    hover: Rgb::hex(0x000000).with_alpha(0.05),
    focus_ring: Rgb::hex(0x7FA8E0),

    heading: Rgb::hex(0x14161A),
    quote_text: Rgb::hex(0x5C6169),
    quote_bar: Rgb::hex(0xC4C8CF),
    code_bg: Rgb::hex(0xF4F4F0),
    code_fg: Rgb::hex(0x33363B),
    code_border: Rgb::hex(0xE4E4DF),
    inline_code_bg: Rgb::hex(0xEEEEEA),
    inline_code_fg: Rgb::hex(0xA03C22),
    marker: Rgb::hex(0xA9AEB6),
    link: Rgb::hex(0x2563C9),
    link_hover: Rgb::hex(0x1B4A9C),
    hr: Rgb::hex(0xDEDED8),
    table_border: Rgb::hex(0xDDDDD6),
    table_header_bg: Rgb::hex(0xF3F3EF),
    task_done: Rgb::hex(0x3D8B40),
    math_fg: Rgb::hex(0x1F2933),

    syntax: SyntaxColors {
        plain: Rgb::hex(0x33363B),
        keyword: Rgb::hex(0xA03E9A),
        string: Rgb::hex(0x2E7D32),
        number: Rgb::hex(0xB45309),
        // 0x9398A0 在代码块底色上只有 2.63:1，读不清。
        // 加深到 0x848A93（3.15:1）后既明显弱于正文（#33363B），
        // 又仍然可读 —— 注释要「弱」但不能「看不清」。
        comment: Rgb::hex(0x848A93),
        function: Rgb::hex(0x1B6FA8),
        type_name: Rgb::hex(0x8A6D1F),
        operator: Rgb::hex(0x63676E),
        punctuation: Rgb::hex(0x6B7078),
        constant: Rgb::hex(0xB45309),
        attribute: Rgb::hex(0x6B4FBF),
    },

    typography: Typography {
        body_size: 16.0,
        line_height: 1.75,
        measure_em: 46.0,
        letter_spacing: -0.005,
        heading_scale: [1.90, 1.50, 1.25, 1.10, 1.00, 0.92],
        heading_weight: [700, 700, 600, 600, 600, 600],
        paragraph_gap: 0.85,
        code_scale: 0.875,
        inline_code_scale: 0.9,
    },
    spacing: Spacing { xs: 4.0, sm: 8.0, md: 14.0, lg: 22.0, xl: 36.0 },

    radius_sm: 4.0,
    radius_md: 8.0,
    radius_lg: 12.0,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_roundtrips() {
        assert_eq!(Rgb::hex(0x1E1E1E), Rgb::new(0x1E, 0x1E, 0x1E));
        assert_eq!(Rgb::hex(0x000000), Rgb::new(0, 0, 0));
        assert_eq!(Rgb::hex(0xFFFFFF), Rgb::new(255, 255, 255));
    }

    #[test]
    fn lerp_hits_both_endpoints() {
        let a = Rgb::hex(0x000000);
        let b = Rgb::hex(0xFFFFFF);
        assert_eq!(a.lerp(b, 0.0), a);
        assert_eq!(a.lerp(b, 1.0), b);
        // 中点应当落在通道中值上
        let mid = a.lerp(b, 0.5);
        assert!(mid.r > 126 && mid.r < 130, "got {:?}", mid);
    }

    #[test]
    fn lerp_is_clamped_not_wrapped() {
        let a = Rgb::hex(0x000000);
        let b = Rgb::hex(0xFFFFFF);
        // 主题切换的动画曲线可能短暂越界，必须夹住而不是回绕
        assert_eq!(a.lerp(b, -1.0), a);
        assert_eq!(a.lerp(b, 2.0), b);
    }

    #[test]
    fn dark_theme_is_dark_and_light_is_light() {
        assert!(DARK.bg.is_dark(), "dark bg should read as dark");
        assert!(!LIGHT.bg.is_dark(), "light bg should read as light");
    }

    #[test]
    fn body_text_meets_wcag_aa_against_its_background() {
        // 4.5:1 是 WCAG AA 对正文的硬要求。两套主题都必须过 ——
        // 「换了主题突然看不清」这种事不能等用户报上来。
        for t in [&DARK, &LIGHT] {
            let r = t.text.contrast(t.bg);
            assert!(r >= 4.5, "{}: body text contrast only {:.2}:1", t.name, r);
        }
    }

    #[test]
    fn secondary_text_stays_readable() {
        // 次要文字（引用、脚注、marker）可以弱，但不该弱到读不清。
        for t in [&DARK, &LIGHT] {
            let r = t.text_muted.contrast(t.bg);
            assert!(r >= 4.5, "{}: muted text contrast only {:.2}:1", t.name, r);
            let q = t.quote_text.contrast(t.bg);
            assert!(q >= 4.0, "{}: quote text contrast only {:.2}:1", t.name, q);
        }
    }

    #[test]
    fn syntax_colors_are_distinguishable_from_the_code_background() {
        // 代码块底色与普通底色不同，高亮色必须在**代码块底色**上够亮。
        for t in [&DARK, &LIGHT] {
            let sc = &t.syntax;
            for (name, c) in [
                ("keyword", sc.keyword),
                ("string", sc.string),
                ("number", sc.number),
                ("comment", sc.comment),
                ("function", sc.function),
                ("type_name", sc.type_name),
            ] {
                let r = c.contrast(t.code_bg);
                assert!(r >= 3.0, "{}: syntax.{} contrast {:.2}:1 on code_bg", t.name, name, r);
            }
        }
    }

    #[test]
    fn accent_and_caret_stand_out_from_the_background() {
        // 光标看不见等于没法编辑；链接看不清等于功能不可用。
        for t in [&DARK, &LIGHT] {
            assert!(t.caret.contrast(t.bg) >= 3.0, "{}: caret too faint", t.name);
            assert!(t.link.contrast(t.bg) >= 4.0, "{}: link too faint", t.name);
        }
    }

    #[test]
    fn heading_scale_is_monotonically_non_increasing() {
        // 标题必须一级比一级小。乱序会让目录看起来像坏了。
        for t in [&DARK, &LIGHT] {
            let s = t.typography.heading_scale;
            for i in 1..6 {
                assert!(s[i] <= s[i - 1], "{}: h{} >= h{}", t.name, i + 1, i);
            }
            assert!(s[0] > 1.0, "{}: h1 should exceed body size", t.name);
            assert!(s[5] < 1.0, "{}: h6 should be under body size", t.name);
        }
    }

    #[test]
    fn code_scale_is_smaller_than_body() {
        for t in [&DARK, &LIGHT] {
            assert!(t.typography.code_scale < 1.0);
            assert!(t.typography.inline_code_scale < 1.0);
        }
    }
}
