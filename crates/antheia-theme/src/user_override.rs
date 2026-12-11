//! 用户主题覆盖（TOML）：颜色值两种写法的解析，以及把覆盖应用到基础主题。

use super::*;

/// 用户主题覆盖（TOML）。每个键都是 [`Theme`] 里的颜色字段名，
/// 缺的键沿用基础主题 —— 不要求用户写全 40 个颜色。
///
/// 值支持两种写法：`"#0A84FF"` 十六进制，或 `{ r = 10, g = 132, b = 255 }`。
///
/// 设计取向：不做完整 CSS 引擎（Typora 的路线），只开放颜色 token。
/// 好处是覆盖天然通过主题的 WCAG 测试管线之外 free 一致、拼装不可能
/// 写出「半套主题」；代价是表达力有限 —— 用户要改布局/字体得等
/// 一等支持，而那正是 CSS 注入最难维护的部分。
/// 主题覆盖文件里的颜色值。统一支持 `"#RRGGBB"` 十六进制字符串，
/// 或 `{ r = 10, g = 132, b = 255 }` 结构（两种都常见，别逼用户二选一
/// 去查文档）。
#[derive(Debug, serde::Deserialize)]
#[serde(untagged)]
pub enum ColorSpec {
    Hex(String),
    Parts { r: u8, g: u8, b: u8 },
}

impl ColorSpec {
    pub(crate) fn to_rgb(&self) -> Rgb {
        match self {
            ColorSpec::Hex(s) => parse_hex(s).unwrap_or(Rgb::new(255, 0, 255)),
            ColorSpec::Parts { r, g, b } => Rgb::new(*r, *g, *b),
        }
    }
}

/// 带透明度的版本：十六进制支持 `#RRGGBBAA`。
#[derive(Debug, serde::Deserialize)]
#[serde(untagged)]
pub enum AlphaColorSpec {
    Hex(String),
    Parts { r: u8, g: u8, b: u8, a: u8 },
}

impl AlphaColorSpec {
    pub(crate) fn to_rgba(&self) -> Rgba {
        match self {
            AlphaColorSpec::Hex(s) => parse_hex_rgba(s).unwrap_or(Rgba {
                rgb: Rgb::new(255, 0, 255),
                a: 255,
            }),
            AlphaColorSpec::Parts { r, g, b, a } => Rgba {
                rgb: Rgb::new(*r, *g, *b),
                a: *a,
            },
        }
    }
}

/// 解析 `#RRGGBB`（`#` 可省）。写错返回品红 —— 「错误要看得见」，
/// 静默黑/白会让用户以为是主题本来就长这样。
pub(crate) fn parse_hex(s: &str) -> Result<Rgb, ()> {
    let t = s.strip_prefix('#').unwrap_or(s);
    if t.len() != 6 {
        return Err(());
    }
    let v = u32::from_str_radix(t, 16).map_err(|_| ())?;
    Ok(Rgb::new((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

pub(crate) fn parse_hex_rgba(s: &str) -> Result<Rgba, ()> {
    let t = s.strip_prefix('#').unwrap_or(s);
    if t.len() == 8 {
        let v = u32::from_str_radix(t, 16).map_err(|_| ())?;
        return Ok(Rgba {
            rgb: Rgb::new((v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8),
            a: v as u8,
        });
    }
    let rgb = parse_hex(s)?;
    Ok(Rgba { rgb, a: 255 })
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct ThemeOverride {
    pub bg: Option<ColorSpec>,
    pub surface: Option<ColorSpec>,
    pub surface_alt: Option<ColorSpec>,
    pub border: Option<ColorSpec>,
    pub border_strong: Option<ColorSpec>,
    pub window_edge: Option<ColorSpec>,
    pub keycap_bg: Option<ColorSpec>,
    pub keycap_border: Option<ColorSpec>,
    pub keycap_lip: Option<ColorSpec>,
    pub text: Option<ColorSpec>,
    pub text_muted: Option<ColorSpec>,
    pub text_faint: Option<ColorSpec>,
    pub text_inactive: Option<ColorSpec>,
    pub highlight: Option<ColorSpec>,
    pub accent: Option<ColorSpec>,
    pub accent_text: Option<ColorSpec>,
    pub accent_muted: Option<ColorSpec>,
    pub caret: Option<ColorSpec>,
    pub selection: Option<AlphaColorSpec>,
    pub selection_inactive: Option<AlphaColorSpec>,
    pub hover: Option<AlphaColorSpec>,
    pub scrim: Option<AlphaColorSpec>,
    pub focus_ring: Option<ColorSpec>,
    pub heading: Option<ColorSpec>,
    pub quote_text: Option<ColorSpec>,
    pub quote_bar: Option<ColorSpec>,
    pub code_bg: Option<ColorSpec>,
    pub code_fg: Option<ColorSpec>,
    pub code_border: Option<ColorSpec>,
    pub inline_code_bg: Option<ColorSpec>,
    pub inline_code_fg: Option<ColorSpec>,
    pub marker: Option<ColorSpec>,
    pub link: Option<ColorSpec>,
    pub link_hover: Option<ColorSpec>,
    pub hr: Option<ColorSpec>,
    pub table_border: Option<ColorSpec>,
    pub table_header_bg: Option<ColorSpec>,
    pub task_done: Option<ColorSpec>,
    pub math_fg: Option<ColorSpec>,
    pub scrollbar_thumb: Option<ColorSpec>,
    pub danger: Option<ColorSpec>,
    pub danger_bg: Option<ColorSpec>,
    pub warning: Option<ColorSpec>,
    pub success: Option<ColorSpec>,
    pub info: Option<ColorSpec>,
    pub tooltip_bg: Option<ColorSpec>,
    pub tooltip_fg: Option<ColorSpec>,
    pub tooltip_border: Option<ColorSpec>,
}

impl ThemeOverride {
    /// 从 TOML 文本解析覆盖。语法或值类型错误时返回 Err，调用方保留基础主题。
    pub fn parse(toml_text: &str) -> Result<Self, String> {
        toml::from_str(toml_text).map_err(|e| e.to_string())
    }

    /// 把非 None 的键覆盖到 `theme` 上。
    pub fn apply_to(&self, theme: &mut Theme) {
        macro_rules! set {
            ($($field:ident),* $(,)?) => {
                $(if let Some(v) = &self.$field {
                    theme.$field = v.to_rgb();
                })*
            };
        }
        set!(
            bg, surface, surface_alt, border, border_strong, window_edge, keycap_bg, keycap_border, keycap_lip, text, text_muted,
            text_faint, text_inactive, highlight, accent, accent_text, accent_muted,
            caret, focus_ring, heading, quote_text, quote_bar, code_bg,
            code_fg, code_border, inline_code_bg, inline_code_fg, marker,
            link, link_hover, hr, table_border, table_header_bg, task_done,
            math_fg, scrollbar_thumb, danger, danger_bg, warning, success,
            info, tooltip_bg, tooltip_fg, tooltip_border,
        );
        macro_rules! set_alpha {
            ($($field:ident),* $(,)?) => {
                $(if let Some(v) = &self.$field {
                    theme.$field = v.to_rgba();
                })*
            };
        }
        set_alpha!(selection, selection_inactive, hover, scrim);
    }
}
