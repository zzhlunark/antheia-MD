//! 设计 token。
//!
//! 铁律：本 crate **不依赖 gpui**。颜色用自己的 `Rgb` 表达，由 app 层转成
//! `gpui::Hsla`。这样主题能被单测、能持久化、也能在非 GUI 环境里用。

use serde::{Deserialize, Serialize};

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

/// 用户主题覆盖（TOML）。每个键都是 [`Theme`] 里的颜色字段名，
/// 缺的键沿用基础主题 —— 不要求用户写全 40 个颜色。
///
/// 值支持两种写法：`"#0A84FF"` 十六进制，或 `{ r = 10, g = 132, b = 255 }`。
///
/// 设计取向：不做完整 CSS 引擎（Typora 的路线），只开放**颜色 token**。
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
    fn to_rgb(&self) -> Rgb {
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
    fn to_rgba(&self) -> Rgba {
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
fn parse_hex(s: &str) -> Result<Rgb, ()> {
    let t = s.strip_prefix('#').unwrap_or(s);
    if t.len() != 6 {
        return Err(());
    }
    let v = u32::from_str_radix(t, 16).map_err(|_| ())?;
    Ok(Rgb::new((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

fn parse_hex_rgba(s: &str) -> Result<Rgba, ()> {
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
            bg, surface, surface_alt, border, border_strong, text, text_muted,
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
        set_alpha!(selection, selection_inactive, hover);
    }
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

/// 代码块语法高亮配色。
///
/// `Copy + Eq + Hash` 不是为了好看 —— app 层要把整套颜色放进
/// `CodeKey`（`HashMap` 的键）里，这样切换亮/暗主题时同一段代码会
/// 按**新配色**重新高亮，而不是拿旧主题算出来的颜色接着用。
/// 加了 `Copy` 之后，`Theme::blend` 里原有的 `.clone()` 仍然可用（无影响）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

/// Callout（GitHub 风格 `> [!NOTE]` 提示块）的三色组合。
///
/// ## 为什么是三个颜色而不是一个
///
/// 原来 app 层用一个 `callout_color()` 同时当**标题色**和**底色**（底色再乘
/// 10% 透明度）。那个模型没法过对比度：底色是同一个颜色的淡化，标题又用
/// 那个原色 —— 两者天生挨得近，`fg/bg` 永远上不了 4.5。
///
/// 拆成三色后每一层各司其职：
///
/// | 字段 | 用在哪 | 对比度要求 |
/// |---|---|---|
/// | `bg` | 提示块底色，**不透明**（已把 ~10% 色调预算合好） | 不承重 —— 正文 `text` 压上去要 ≥ 4.5 |
/// | `bar` | 左侧 3px 竖条 + 图标 | 对页面 `bg` ≥ 3.0（WCAG 1.4.11 图形） |
/// | `fg` | 标题文字（14px 粗体） | 对 `bg` ≥ 4.5 |
///
/// `bg` 之所以做成**不透明**而不是让 app 层再乘 alpha：半透明色会让
/// 「它在什么底色之上」变得不确定，对比度就没法在单测里钉死。这里直接把
/// 「竖条色 @ 10% 叠在页面 bg 上」的合成结果存成实色，消费方直接画即可。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct CalloutColors {
    /// 提示块底色（不透明）
    pub bg: Rgb,
    /// 左侧竖条 / 图标（饱和色，承担色相识别）
    pub bar: Rgb,
    /// 标题文字（同色相但更收敛，保证在 `bg` 上过的了 AA）
    pub fg: Rgb,
}

impl CalloutColors {
    /// 三色逐通道插值，供主题切换的交叉淡入用。
    pub fn lerp(self, to: CalloutColors, t: f32) -> CalloutColors {
        CalloutColors {
            bg: self.bg.lerp(to.bg, t),
            bar: self.bar.lerp(to.bar, t),
            fg: self.fg.lerp(to.fg, t),
        }
    }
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
    /// `==高亮==` 的底色（不透明实色，文字直接压在上面）。
    ///
    /// 早先用 accent @ 0.28 透明度凑合 —— 用户报「没有渲染任何东西」：
    /// 一方面太淡，另一方面语义就不对，Typora / Obsidian 的高亮是
    /// **黄色标记笔**，不是主题强调色的淡影。做成不透明实色：
    /// 文字压在它上面的对比度可以在单测里钉死。
    pub highlight: Rgb,

    // ── 交互 ─────────────────────────────────────────────
    /// 强调色。**给非文字元素用**：选中态、图标内联色、高亮块。
    ///
    /// 暗色是 Apple `systemBlue (dark)` `#0A84FF` —— 它本身对文字太亮太扎眼，
    /// 所以正文级链接另见 [`Theme::accent_text`]。
    pub accent: Rgb,
    /// 需要当**文字**用的强调色。与 `accent` 同色相、更沉稳，
    /// 保证在 `bg` / `surface` 上都过 WCAG AA。
    pub accent_text: Rgb,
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
    /// 滚动条滑块。**单独一个 token**：它原来借 `text_muted` 配 55% 透明度，
    /// 描出来的滑块只有 3:1 出头（WCAG 1.4.11 对 UI 组件要 3:1，勉强卡线）。
    /// 给一个不透明、专门调过的值，深浅两套主题都能到 3:1 以上。
    pub scrollbar_thumb: Rgb,

    // ── 语义状态色 ───────────────────────────────────────
    // 这四个是「状态」用的，不是「强调」用的：保存失败、未保存、已保存、
    // 危险操作。原来 app 层有 4 种红的写法（0xC96A75 / 0xC94F5F / 0xE06C75 /
    // 0xE5484D），全部收归到 danger。
    //
    // 契约见 `state_colors_hit_semantic_targets`：每个状态色对页面 `bg` 与
    // `surface` 都要 ≥ 3.0（图形/图标底线），其中能达标的还要 ≥ 4.5（正文级）。
    /// 危险 / 错误（删除、保存失败）。Apple `systemRed`。
    pub danger: Rgb,
    /// 悬停态的红色**底色**（关闭按钮 hover 用）。这是背景不是前景，
    /// 所以必须在深浅两套里都跟白色文字拉开 —— `danger` 本身太亮，
    /// 当底色时白字会糊。
    pub danger_bg: Rgb,
    /// 警告 / 未保存。Apple `systemOrange`。
    pub warning: Rgb,
    /// 成功 / 已保存。Apple `systemGreen`。
    pub success: Rgb,
    /// 信息 / 恢复提示。Apple `systemBlue`。
    pub info: Rgb,

    // ── Tooltip ──────────────────────────────────────────
    /// 浮层气泡底色。
    ///
    /// ## 两套主题取值**不同**（这里改过一次）
    ///
    /// 最初两套都用深灰 `#2A2A2E`，理由是「tooltip 是浮岛，跟主题脱钩
    /// 才总是可读」。在深色下这个判断成立 —— 深灰气泡压在深色页面上
    /// 靠投影托起，是 macOS 的标准做法。
    ///
    /// 但**浅色下滑色就错了**：`#2A2A2E` 压在 `#FCFCFA` 的页面上是
    /// 14.3:1 的明暗差，一块近乎黑的方块盖在亮界面上，非常抢眼；
    /// 而且同一屏里的 toast、设置面板用的都是主题浅色 surface，
    /// 两个浮层风格打架。
    ///
    /// 现在浅色改成白底黑字，与 toast / 设置面板统一。
    /// ⚠️ 代价：浅色下**所有**浅色候选与页面的亮度差都只有
    /// 1.03~1.14:1，光靠底色根本分不开 —— 必须靠 `tooltip_border`
    /// 和投影。别把描边去掉。
    pub tooltip_bg: Rgb,
    /// 浮层气泡文字。
    pub tooltip_fg: Rgb,
    /// 浮层气泡的描边。
    ///
    /// 浅色主题下这是**唯一的边界信号**（底色与页面差 1.03:1），
    /// 深色主题下几乎看不见也没关系（那里靠投影）。所以两套都要
    /// 给一个能画出来的值，不能留透明。
    pub tooltip_border: Rgb,

    // ── Callout（`> [!NOTE]` 提示块）─────────────────────
    // 参考 GitHub Flavored Markdown 的 alert 配色 + Apple 系统色。
    pub callout_note: CalloutColors,
    pub callout_tip: CalloutColors,
    pub callout_important: CalloutColors,
    pub callout_warning: CalloutColors,
    pub callout_caution: CalloutColors,
    /// 未收录的提示块类型（`> [!FOO]`）走这一档中性灰 —— Obsidian
    /// 的行为：自定义类型照样是提示块，但不带五类的语义色相。
    pub callout_custom: CalloutColors,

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

    /// 两套主题的**线性插值**，给切换时的平滑过渡用（app 层每帧调，
    /// t 从 0 走到 1）。
    ///
    /// 颜色与标量逐字段 lerp；枚举（appearance）与字重没法插值，
    /// 在 t ≥ 0.5 时整体切到目标侧 —— 中点切换在视觉上就是
    /// 「文字同时换装」的自然节点，不会显得突兀。
    pub fn blend(&self, to: &Theme, t: f32) -> Theme {
        let t = t.clamp(0.0, 1.0);
        let late = t >= 0.5;
        let f = |a: f32, b: f32| a + (b - a) * t;
        Theme {
            name: if late { to.name } else { self.name },
            appearance: if late { to.appearance } else { self.appearance },
            bg: self.bg.lerp(to.bg, t),
            surface: self.surface.lerp(to.surface, t),
            surface_alt: self.surface_alt.lerp(to.surface_alt, t),
            border: self.border.lerp(to.border, t),
            border_strong: self.border_strong.lerp(to.border_strong, t),
            text: self.text.lerp(to.text, t),
            text_muted: self.text_muted.lerp(to.text_muted, t),
            text_faint: self.text_faint.lerp(to.text_faint, t),
            text_inactive: self.text_inactive.lerp(to.text_inactive, t),
            highlight: self.highlight.lerp(to.highlight, t),
            accent: self.accent.lerp(to.accent, t),
            accent_text: self.accent_text.lerp(to.accent_text, t),
            accent_muted: self.accent_muted.lerp(to.accent_muted, t),
            caret: self.caret.lerp(to.caret, t),
            selection: self.selection.lerp(to.selection, t),
            selection_inactive: self.selection_inactive.lerp(to.selection_inactive, t),
            hover: self.hover.lerp(to.hover, t),
            focus_ring: self.focus_ring.lerp(to.focus_ring, t),
            heading: self.heading.lerp(to.heading, t),
            quote_text: self.quote_text.lerp(to.quote_text, t),
            quote_bar: self.quote_bar.lerp(to.quote_bar, t),
            code_bg: self.code_bg.lerp(to.code_bg, t),
            code_fg: self.code_fg.lerp(to.code_fg, t),
            code_border: self.code_border.lerp(to.code_border, t),
            inline_code_bg: self.inline_code_bg.lerp(to.inline_code_bg, t),
            inline_code_fg: self.inline_code_fg.lerp(to.inline_code_fg, t),
            marker: self.marker.lerp(to.marker, t),
            link: self.link.lerp(to.link, t),
            link_hover: self.link_hover.lerp(to.link_hover, t),
            hr: self.hr.lerp(to.hr, t),
            table_border: self.table_border.lerp(to.table_border, t),
            table_header_bg: self.table_header_bg.lerp(to.table_header_bg, t),
            task_done: self.task_done.lerp(to.task_done, t),
            math_fg: self.math_fg.lerp(to.math_fg, t),
            scrollbar_thumb: self.scrollbar_thumb.lerp(to.scrollbar_thumb, t),
            danger: self.danger.lerp(to.danger, t),
            danger_bg: self.danger_bg.lerp(to.danger_bg, t),
            warning: self.warning.lerp(to.warning, t),
            success: self.success.lerp(to.success, t),
            info: self.info.lerp(to.info, t),
            tooltip_bg: self.tooltip_bg.lerp(to.tooltip_bg, t),
            tooltip_fg: self.tooltip_fg.lerp(to.tooltip_fg, t),
    tooltip_border: self.tooltip_border.lerp(to.tooltip_border, t),
            callout_note: self.callout_note.lerp(to.callout_note, t),
            callout_tip: self.callout_tip.lerp(to.callout_tip, t),
            callout_important: self.callout_important.lerp(to.callout_important, t),
            callout_warning: self.callout_warning.lerp(to.callout_warning, t),
            callout_caution: self.callout_caution.lerp(to.callout_caution, t),
            callout_custom: self.callout_custom.lerp(to.callout_custom, t),
            typography: Typography {
                body_size: f(self.typography.body_size, to.typography.body_size),
                line_height: f(self.typography.line_height, to.typography.line_height),
                measure_em: f(self.typography.measure_em, to.typography.measure_em),
                letter_spacing: f(self.typography.letter_spacing, to.typography.letter_spacing),
                code_scale: f(self.typography.code_scale, to.typography.code_scale),
                inline_code_scale: f(
                    self.typography.inline_code_scale,
                    to.typography.inline_code_scale,
                ),
                paragraph_gap: f(self.typography.paragraph_gap, to.typography.paragraph_gap),
                heading_scale: [
                    f(self.typography.heading_scale[0], to.typography.heading_scale[0]),
                    f(self.typography.heading_scale[1], to.typography.heading_scale[1]),
                    f(self.typography.heading_scale[2], to.typography.heading_scale[2]),
                    f(self.typography.heading_scale[3], to.typography.heading_scale[3]),
                    f(self.typography.heading_scale[4], to.typography.heading_scale[4]),
                    f(self.typography.heading_scale[5], to.typography.heading_scale[5]),
                ],
                heading_weight: if late {
                    to.typography.heading_weight
                } else {
                    self.typography.heading_weight
                },
            },
            spacing: Spacing {
                xs: f(self.spacing.xs, to.spacing.xs),
                sm: f(self.spacing.sm, to.spacing.sm),
                md: f(self.spacing.md, to.spacing.md),
                lg: f(self.spacing.lg, to.spacing.lg),
                xl: f(self.spacing.xl, to.spacing.xl),
            },
            syntax: SyntaxColors {
                plain: self.syntax.plain.lerp(to.syntax.plain, t),
                keyword: self.syntax.keyword.lerp(to.syntax.keyword, t),
                string: self.syntax.string.lerp(to.syntax.string, t),
                number: self.syntax.number.lerp(to.syntax.number, t),
                comment: self.syntax.comment.lerp(to.syntax.comment, t),
                function: self.syntax.function.lerp(to.syntax.function, t),
                type_name: self.syntax.type_name.lerp(to.syntax.type_name, t),
                operator: self.syntax.operator.lerp(to.syntax.operator, t),
                punctuation: self.syntax.punctuation.lerp(to.syntax.punctuation, t),
                constant: self.syntax.constant.lerp(to.syntax.constant, t),
                attribute: self.syntax.attribute.lerp(to.syntax.attribute, t),
            },
            radius_sm: f(self.radius_sm, to.radius_sm),
            radius_md: f(self.radius_md, to.radius_md),
            radius_lg: f(self.radius_lg, to.radius_lg),
        }
    }
}

/// 暗色主题。配色基准是 **Apple Human Interface Guidelines 深色模式**的
/// 系统语义色，再用 VS Code Dark+ / Zed One Dark 的中性灰把「编辑器正文
/// 底色」从纯黑抬起来。
///
/// ## 三条原则（改动这里之前请先读）
///
/// 1. **分层靠亮度差，不靠描边。** macOS 深色界面是「一层比一层亮」：
///    `secondarySystemBackground #1C1C1E` → `tertiarySystemBackground #2C2C2E`。
///    相邻两层的对比度控制在 1.09~1.22:1 —— 看得出有层次，但不抢戏。
/// 2. **正文背景不用纯黑。** 纯黑配白字是 21:1，长时间读文档就是拿手电筒
///    照眼睛。这里用 `#1C1C1E`（luminance 0.0117），正文 13.91:1 ——
///    够清楚，还不刺眼。
/// 3. **每种颜色的对比度都是量出来的，不是调出来的。** 每个色值后面标了
///    它在**真实使用处**的对比度；单测 `dark_palette_hits_apple_hig_targets`
///    会把其中最关键的几对**再算一遍**，改坏了直接红。
///
/// ## 色值来源速查
///
/// | token | 苹果系统色（dark） | 这里的值 | 说明 |
/// |---|---|---|---|
/// | systemBackground | `#000000` | 未采用 | 纯黑太硬，改用中性深灰 |
/// | secondarySystemBackground | `#1C1C1E` | `bg / surface_alt` | 正文底与悬浮层 |
/// | tertiarySystemBackground | `#2C2C2E` | `surface_alt / inline_code_bg` | 最上一层 |
/// | label | 白 100% | `#E8E8EA` 13.91:1 | 略软化，避免眩光 |
/// | secondaryLabel | 白 60% | `#ABABB0` 7.44:1 | 次要文字 |
/// | (60%~30% 之间) | — | `#8C8C91` 5.08:1 | 见下方 `text_faint` 的说明 |
/// | label 30% | 白 30% | 未直接采用 | 在 `bg` 上只有 ~3:1，做正文级文字偏弱 |
/// | separator | 白 ~10% | `#38383A` | 分隔线 |
/// | systemGray (dark) | `#48484A` | `border_strong / selection_inactive` | |
/// | systemGray2 (dark) | `#636366` | 由它调暗出 `quote_bar` | |
/// | systemBlue (dark) | `#0A84FF` | `accent / caret / selection` | |
/// | systemGreen (dark) | `#30D158` | 由它调亮出 `task_done` | |
///
/// 参考实现：VS Code Dark+（编辑器底 `#1E1E1E`）、Zed One Dark、
/// GitHub Dark（语法色）。
pub static DARK: Theme = Theme {
    name: "Antheia Dark",
    appearance: Appearance::Dark,

    // ── 表面 ─────────────────────────────────────────────
    // 基底取 macOS secondarySystemBackground (dark) #1C1C1E，而不是
    // systemBackground (dark) 的纯黑 —— 见上「原则 2」。
    // 注意 is_dark() 的阈值是 luminance < 0.35，这里 0.0117，余量充足。
    // 旧值 #16171A 带一点冷蓝，配暖色代码高亮会显得脏；#1C1C1E 只有
    // 极轻的蓝灰倾向，和 systemBlue 是同一个色系。
    bg: Rgb::hex(0x1C1C1E), // Apple secondarySystemBackground (dark)
    // 侧栏 / 标题栏 / 搜索条 / 命令面板。比 bg 亮一档：
    // surface vs bg = 1.09:1，看得见层次但不"分家"。
    surface: Rgb::hex(0x232326), // secondarySystemBackground 略抬亮（两色之间）
    // 最上一层：模式角标、表格表头、悬浮提示。正好是 Apple 的
    // tertiarySystemBackground (dark)。
    surface_alt: Rgb::hex(0x2C2C2E), // Apple tertiarySystemBackground (dark)
    // 侧栏右边线、面板描边、下拉分隔。separator 语义（白 ~10%）。
    // 对 bg 1.45:1 —— 线要「在」，但不能比内容还显眼。
    border: Rgb::hex(0x38383A), // Apple separator (dark) / fill
    // 复选框这类控件的边 — WCAG 1.4.11 要求 UI 组件边界 3:1 以上才能
    // 被"看见"；纯粹的 hairline 在深色底上太虚，这里用系统灰。
    border_strong: Rgb::hex(0x48484A), // Apple systemGray (dark)

    // ── 文字 ─────────────────────────────────────────────
    // label (dark)：白 100% 的语义，但把亮度压到 #E8E8EA。
    // 纯白 #FFFFFF 在 #1C1C1E 上是 17.4:1，是「刺眼」而不是「清楚」。
    // 正文 / bg = 13.91:1，稳稳过 AA（4.5），又离 21:1 很远。
    text: Rgb::hex(0xE8E8EA), // Apple label (dark)
    // secondaryLabel (dark)：白 60%。对 bg 7.44:1，对 surface_alt 6.09:1。
    text_muted: Rgb::hex(0xABABB0), // Apple secondaryLabel (dark)
    // ⚠️ 这个字段叫 faint，但它**不是** 30% 白那种装饰性灰 —— 读
    // `doc_view.rs:1036 / 1158 / 1473` 和 `editor.rs:4774 / 3355` 就知道，
    // 它画的是**行号**、**代码块语言标签**、**HTML 原始标记**、
    // **侧栏未选中的 tab** —— 全都是要读的文字，而且都是小字号。
    //
    // 旧值 #6B7280 对 bg 只有 3.71:1、对 sidebar 的 surface 只有 3.45:1，
    // 卡在小字 AA 线的下面，正是「暗色模式看着有点糊」的主因。
    // 现在提到 60% 与 30% 之间：对 bg 5.08:1、对 surface 4.68:1、
    // 对 code_bg 4.51:1 —— 每一处使用场景都过 AA，同时明显比
    // text_muted (#ABABB0) 弱一档，层级没有丢。
    text_faint: Rgb::hex(0x8C8C91), // Apple label 30%~secondaryLabel 60% 之间
    // 选中块里非光标文字的淡化色。语义是「退后一级、但仍属正文」，
    // 所以取 30% 白与 60% 白之间、更靠近 30% 的位置。
    // 对 bg 3.25:1：低于 AA 正文，但这里是**瞬态提示**不是正文层级，
    // 3:1 是这类"去强调"的下限，再多就暧昧了。
    text_inactive: Rgb::hex(0x6C6C70), // Apple label 33% (dark)
    // `==高亮==` 黄色标记笔。暗色压暗到浅色文字对它 ≥ 4.5。
    highlight: Rgb::hex(0x6B5B1E),

    // ── 交互 ─────────────────────────────────────────────
    // 选中的侧栏行 / 图标 / 高亮块。苹果深色模式的系统蓝，原值使用。
    // 对 bg 4.66:1 —— 当小字勉强够，所以「要当正文文字读的蓝」另有
    // accent_text / link（见下）。
    accent: Rgb::hex(0x0A84FF), // Apple systemBlue (dark)
    // 需要当**小号文字**读的强调色：正文里的链接、名字、按钮文本。
    // 系统蓝 #0A84FF 在 #1C1C1E 上是 4.66:1，卡在 4.5 的边缘；AA 要求
    // 小字不能这么赌。因此同色相上调亮度、降低饱和度一档：
    // 对 bg 5.84:1，对 surface 5.38:1 —— 正文级 AA 通过，观感仍是
    // 「系统蓝」，不会变成另一种颜色。
    // （浅色主题里 accent 直接当链接用，所以那边两个字段同值。）
    accent_text: Rgb::hex(0x4E9AF0), // systemBlue (dark) 提亮，为 AA 正文
    // 列表符号（`doc_view.rs:2024` 绘制实心圆点）。
    // 旧值 #2D4A7C 对 bg 只有 2.03:1，圆点在深色底上几乎消失 —— 列表
    // 看起来像"没了编号"。现在提到 5.11:1：它是图形不是文字，
    // 3:1 就够，给到 5:1 是为了让列表层次一眼可辨。
    accent_muted: Rgb::hex(0x3F8FE8), // systemBlue (dark) 压暗一档
    // 光标。系统蓝：与选区同色系，落点在蓝底上也能分出明暗，
    // 对 bg 4.66:1、对 surface_alt 3.82:1。
    caret: Rgb::hex(0x0A84FF), // Apple systemBlue (dark)
    // 选区底色：系统蓝 40% 叠在 bg 上 → 实际 #154678，蓝得明确。
    // 正文压上去仍有 7.88:1，选中后照常阅读。
    // 旧值是 42% 的 #2F5C9E，叠出来偏紫灰，和 systemBlue 不同源。
    selection: Rgb::hex(0x0A84FF).with_alpha(0.40), // Apple systemBlue (dark) @ 40%
    // 失焦窗口的选区：去掉色相，只剩"这里被选过"的一层灰。
    // systemGray (dark) #48484A @ 55% → 实际 #343436，正文 10.15:1。
    // 用灰色而不是淡蓝，是为了让用户一眼看出"焦点已经不在这个窗口"。
    selection_inactive: Rgb::hex(0x48484A).with_alpha(0.55), // Apple systemGray (dark) @ 55%
    // 悬停底色：白色 6%。深色模式下"提亮"比"压暗"自然 ——
    // 和 macOS 列表行悬停的观感一致。叠在 bg 上得到 #2A2A2C。
    hover: Rgb::hex(0xFFFFFF).with_alpha(0.06), // Apple quaternary fill (dark)
    // 焦点环的颜色。同系统蓝，不额外提亮：环画在 surface 上，
    // 4.19:1 对"非文字图形"（3:1 要求）余量充足。
    focus_ring: Rgb::hex(0x0A84FF), // Apple systemBlue (dark)

    // ── 排版元素 ─────────────────────────────────────────
    // 标题要比正文**更亮**才能撑住层级。#F2F2F4 对 bg 15.22:1；
    // 正文 13.91:1。差得不多，但配上字重与字号已经够读。
    heading: Rgb::hex(0xF2F2F4), // Apple label (dark) emphasized
    // 引用正文。= secondaryLabel：引用是"次一级的话"，不是"注脚"。
    quote_text: Rgb::hex(0xABABB0), // Apple secondaryLabel (dark)
    // 引用左侧竖条。由 systemGray2 (dark) #636366 压暗一档：
    // 竖条是纯装饰，但它同时给引用块定了底色（底色 = 它 @ 12% 透明度），
    // 太暗引用块就没了，太亮竖条抢正文。对 bg 2.56:1 是这条线。
    quote_bar: Rgb::hex(0x5C5C61), // Apple systemGray2 (dark) 调暗
    // 代码块底色。比 bg 亮 1.13:1，比 surface 亮 1.04:1 —— 恰好能
    // 和正文区分，又不会像一张深色卡片贴在页面上。
    code_bg: Rgb::hex(0x262629), // tertiarySystemBackground 与 bg 之间
    // 代码正文。作为"另一种正文"，AA 要求 4.5:1：这里 10.62:1。
    code_fg: Rgb::hex(0xD8D8DC), // Apple label (dark) 略降
    // 代码块描边。**这个字段目前在 app 里没有消费点**（见任务报告），
    // 先按 separator 语义给值，将来接上直接用。
    code_border: Rgb::hex(0x3A3A3C), // Apple separator (dark)
    // 行内代码底色。= tertiarySystemBackground，是"页面上最深的一层"。
    inline_code_bg: Rgb::hex(0x2C2C2E), // Apple tertiarySystemBackground (dark)
    // 行内代码文字：暖琥珀色。深色模式里暖色比冷色更"跳"，所以
    // 行内代码一眼就能从正文里认出来。对 inline_code_bg 7.64:1。
    inline_code_fg: Rgb::hex(0xE8B86D),
    // 行内标记符号（`**`、`#`、`[]()` 这些）。等宽灰色，语义是
    // "这是标记文字" —— 要弱，但 `doc_view.rs:1469` 里它是**正文级
    // 字号**渲染的，所以仍按 3:1 兜底：对 bg 3.82:1。
    marker: Rgb::hex(0x77777C), // Apple label 30% ~ 调亮
    // 正文链接。同 accent_text：必须按正文小字的 AA 判。
    link: Rgb::hex(0x4E9AF0), // systemBlue (dark) 提亮，为 AA 正文
    // 悬停链接：更亮一档，对 bg 9.14:1。"变得更亮"就是悬停的反馈本身。
    link_hover: Rgb::hex(0x8FC4FF), // Apple systemBlue (dark) 亮阶
    // 分隔线：与 separator 同值。对 bg 1.50:1 —— 纯装饰。
    hr: Rgb::hex(0x3A3A3C), // Apple separator (dark)
    // 表格格线。和 hr 同值：表格线密集，更不能重。
    table_border: Rgb::hex(0x3A3A3C), // Apple separator (dark)
    // 表头底色。= tertiarySystemBackground，让表头"浮起来"：
    // 对 bg 1.22:1。
    table_header_bg: Rgb::hex(0x2C2C2E), // Apple tertiarySystemBackground (dark)
    // 已勾选的复选框填充 + 勾。勾是**底色色**画在它上面，所以这里要
    // 选一个"当背景用"的绿：systemGreen (dark) #30D158 提亮后
    // #32D74B，对 bg 8.88:1，勾（bg 色）压上去 8.88:1 同样清楚。
    task_done: Rgb::hex(0x32D74B), // Apple systemGreen (dark)
    // 行间公式。跟随代码正文亮度 —— 公式和代码都是"嵌入的另一种内容"。
    math_fg: Rgb::hex(0xD8D8DC), // Apple label (dark) 略降
    // 滚动条滑块。**不透明**、专门调过：对 bg 3.63:1，过 WCAG 1.4.11
    // 对 UI 组件的 3:1。
    // 旧做法是 text_muted @ 55% 叠出来 ≈ #5F646B（3.06:1），卡线。
    scrollbar_thumb: Rgb::hex(0x6E6E73), // Apple systemGray (dark) 与 fill 之间

    // ── 语义状态色 ───────────────────────────────────────
    // ⚠️ 状态色是**小号正文**（保存状态那行字 11.5px），所以按 AA 4.5 判，
    // 不是按图形的 3:1。而且它画在标题栏的 surface 上、还常叠在 hover 的
    // 提亮层（白 6%）上 —— 这里按**最坏底色**（surface 叠 hover ≈ #303033）
    // 校的，所以比苹果原值略提亮。
    // Apple 的 systemRed(dark) #FF453A 在 #303033 上只有 3.86:1，不够。

    // 危险 / 错误。systemRed(dark) 提亮一档：对最坏底色 4.66、surface 5.56、bg 6.03
    danger: Rgb::hex(0xFF6961), // Apple systemRed (dark) 提亮，为小字 AA
    // 危险**底色**（关闭按钮 hover）。深色下用压暗的红，白字压上去 6.00:1
    danger_bg: Rgb::hex(0xB3353F), // Apple systemRed (dark) 压暗，作背景用
    // 警告 / 未保存。systemOrange(dark) 原值就够：最坏底色 6.40 / surface 7.62
    warning: Rgb::hex(0xFF9F0A), // Apple systemOrange (dark)
    // 成功 / 已保存。systemGreen(dark) 原值：最坏底色 6.86 / surface 8.18
    success: Rgb::hex(0x32D74B), // Apple systemGreen (dark)
    // 信息。systemBlue(dark) 原值在小字上不够（3.61），提亮一档到 4.65
    info: Rgb::hex(0x409CFF), // Apple systemBlue (dark) 提亮，为小字 AA

    // ── Tooltip ──────────────────────────────────────────
    // 两套主题刻意用同一组值。tooltip 对自身的文字是 14.29:1，与周围页面
    // 的亮度差在深色下 1.19、浅色下 13.92 —— 深色下靠 `shadow_md` 的投影
    // 而不是靠明暗把浮层托起来，这在 macOS 深色模式里也是这么做的。
    tooltip_bg: Rgb::hex(0x2A2A2E),     // 深灰浮层，靠投影从深色页面上浮起
    tooltip_fg: Rgb::hex(0xFFFFFF),     // 文字 = 纯白（14.3:1）
    tooltip_border: Rgb::hex(0x3A3A3E), // 深色下几乎看不见，主要给浅色用

    // ── Callout ──────────────────────────────────────────
    // bg 是把「竖条色 @10% 叠在 bg 上」预合成好的实色。
    // 标题 fg 与竖条 bar 分色：note/important/caution 的原色在自家底色上
    // 过不了 4.5（4.20/4.31/4.50），所以 fg 单独提亮一档。
    callout_note: CalloutColors {
        bg: Rgb::hex(0x1A2634),  // systemBlue(dark) @10% over bg
        bar: Rgb::hex(0x0A84FF), // Apple systemBlue (dark)；对页面 bg 4.66
        fg: Rgb::hex(0x79B8FF),  // systemBlue 提亮；对 bg 7.38
    },
    callout_tip: CalloutColors {
        bg: Rgb::hex(0x1E2E24),  // systemGreen(dark) @10% over bg
        bar: Rgb::hex(0x30D158), // Apple systemGreen (dark)；对页面 bg 8.42
        fg: Rgb::hex(0x30D158),  // 原色在自家底色上就有 7.06，不必提亮
    },
    callout_important: CalloutColors {
        bg: Rgb::hex(0x2C2233),  // systemPurple(dark) @10% over bg
        bar: Rgb::hex(0xBF5AF2), // Apple systemPurple (dark)；对页面 bg 4.83
        fg: Rgb::hex(0xCB7DF5),  // 原色仅 4.31，提亮一档到 5.63
    },
    callout_warning: CalloutColors {
        bg: Rgb::hex(0x33291C),  // systemOrange(dark) @10% over bg
        bar: Rgb::hex(0xFF9F0A), // Apple systemOrange (dark)；对页面 bg 8.28
        fg: Rgb::hex(0xFF9F0A),  // 原色 6.93，够
    },
    callout_caution: CalloutColors {
        bg: Rgb::hex(0x332021),  // systemRed(dark) @10% over bg
        bar: Rgb::hex(0xFF453A), // Apple systemRed (dark)；对页面 bg 4.99
        fg: Rgb::hex(0xFF453A),  // 原色 4.50，刚好卡在 AA 线上
    },
    callout_custom: CalloutColors {
        bg: Rgb::hex(0x27272A),  // systemGray(dark) @10% over bg
        bar: Rgb::hex(0x8E8E93), // Apple systemGray (dark)；对页面 bg ≈5.5
        fg: Rgb::hex(0x9E9EA5),  // 灰在自家底色上 ≈4.8，再提一档留余量
    },

    syntax: SyntaxColors {
        // 代码正文 = code_fg，保持一致
        plain: Rgb::hex(0xD8D8DC),
        // 关键字：玫瑰粉。Deep+ 的紫粉在 #1C1C1E 上偏"灰"，这个
        // 粉色在深底上更脆、更像 Xcode 暗色。对 code_bg 5.25:1。
        keyword: Rgb::hex(0xFC5FA3), // One Dark / Xcode 蓝粉系
        // 字符串：偏黄的绿，低饱和。"字符串"在绝大多数语言里最常出现，
        // 太艳会变成一片荧光。对 code_bg 9.10:1。
        string: Rgb::hex(0x9FD88A), // Deep+ 绿 (调亮)
        // 数字 / 常量：暖橙。
        number: Rgb::hex(0xE5A86C), // One Dark 橙
        // 注释：与 text_faint 同值，是"要读的次要文字"里最弱的一档，
        // 但仍按小字 AA 兜：对 code_bg 4.51:1。
        comment: Rgb::hex(0x8C8C91), // = text_faint
        // 函数名：清亮的青蓝，和 systemBlue 同一家族但不撞色。
        function: Rgb::hex(0x7FC8F8), // One Dark 青
        // 类型名：金黄。
        type_name: Rgb::hex(0xE5C07B), // One Dark 黄
        operator: Rgb::hex(0xABABB0), // = text_muted
        punctuation: Rgb::hex(0x8C8C91), // = text_faint
        constant: Rgb::hex(0xE5A86C), // One Dark 橙
        attribute: Rgb::hex(0xC0A5E8), // One Dark 紫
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
///
/// ⚠️ **这套（浅色）是用户点名说"挺好看"的，不要动。**
/// 新增的 `accent_text` / `scrollbar_thumb` 两个字段在这里取与既有字段
/// **完全相同的值**（`= accent` / `= 原滚动条合成色`），所以浅色主题
/// 一个像素都不会变 —— 这是刻意为了「改暗色不碰浅色」。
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
    // 早先 0x9398A0 在页面上只有 2.82:1 —— 行号、语言标签、侧栏
    // 未选中 tab 全是它画的 11–12px 小字，看不清（BACKLOG P3）。
    // 0x696F78 在 bg / surface / code_bg 三处底色上分别 4.93 / 4.64 /
    // 4.59:1，全部过 AA；仍明显弱于 muted（5.53），层级不乱。
    text_faint: Rgb::hex(0x696F78),
    text_inactive: Rgb::hex(0xA8ADB5),
    // 浅色：Typora 同族的黄（#FFF3A3），深字对它 12.5:1。
    highlight: Rgb::hex(0xFFF3A3),

    accent: Rgb::hex(0x2563C9),
    // 浅色的 accent 本身就以小字出现在正文里且过 AA，所以不需要
    // 单独提亮 —— 与 accent 同值，浅色主题的观感保持不变。
    accent_text: Rgb::hex(0x2563C9),
    // 早先 0xBFD3F0（很浅的蓝）做列表圆点，对页面只有 1.48:1 ——
    // 几乎看不见。0x3D74C4 是 accent 同族的弱一档，对 bg 4.55:1。
    accent_muted: Rgb::hex(0x3D74C4),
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
    // 浅色的滚动条滑块 = text_muted @ 55% 叠在 bg 上的合成色
    // （#63676E 55% over #FCFCFA ≈ #ABADB0）。原来由 app 层现算，
    // 现在收进 token。取这个值是为了**逐像素保持浅色主题不变**。
    // 早先 0xABADB0 对页面 2.19:1，低于 WCAG 1.4.11 的 3:1 图形线。
    // 0x8E9198 = 3.07:1（Apple systemGray 浅色族）。
    scrollbar_thumb: Rgb::hex(0x8E9198),

    // ── 语义状态色（浅色）───────────────────────────────
    // 浅色下状态色多是**深色字**，正好是苹果 systemRed/Orange/Green 的
    // light 变体语义（深色版给深底、给浅底的是压深版）。同样按**最坏
    // 底色**校：标题栏 surface 叠 hover（黑 5%）≈ #E9E9E6。
    // 危险 / 错误。systemRed(light) 再压深一档：最坏底色 4.83 / surface 5.37
    danger: Rgb::hex(0xCC0014), // Apple systemRed (light) 压深，为小字 AA
    // 危险**底色**。浅色下用压深红，白字 6.22:1；与周围 5.12:1 明确是块可点的底色
    danger_bg: Rgb::hex(0xA83B44), // Apple systemRed (light) 压深，作背景用
    // 警告。systemOrange 变体压深：最坏底色 4.76 / surface 5.30
    warning: Rgb::hex(0xAD4500), // Apple systemOrange (light) 压深
    // 成功。systemGreen 压深版：最坏底色 6.05 / surface 6.73
    success: Rgb::hex(0x186329), // Apple systemGreen (light) 压深
    // 信息。systemBlue 压深版：最坏底色 4.85 / surface 5.40
    info: Rgb::hex(0x0062C6), // Apple systemBlue (light) 压深

    // ── Tooltip（浅色用白底深字，见 DARK 处注释）───────
    // 白底深字，与 toast / 设置面板统一。
    // 底色与页面只差 1.03:1 —— 分不开，边界全靠下面那条描边。
    tooltip_bg: Rgb::hex(0xFFFFFF),
    tooltip_fg: Rgb::hex(0x2A2C30),     // = text，13.99:1
    tooltip_border: Rgb::hex(0xB9B9B2), // 对白底 2.1:1，是唯一的边界信号

    // ── Callout（浅色）───────────────────────────────────
    // 同 DARK 的模型：bg = 竖条色 @10% 叠在页面 bg 上的预合成实色。
    callout_note: CalloutColors {
        bg: Rgb::hex(0xE4EEF6),  // systemBlue(light) @10% over bg
        bar: Rgb::hex(0x0A6DD4), // 对页面 bg 4.92
        fg: Rgb::hex(0x0A5FB8),  // 压深；对 bg 5.34
    },
    callout_tip: CalloutColors {
        bg: Rgb::hex(0xE6EFE6),  // systemGreen(light) @10% over bg
        bar: Rgb::hex(0x1E7A36), // 对页面 bg 5.25
        fg: Rgb::hex(0x186329),  // 压深；对 bg 6.25
    },
    callout_important: CalloutColors {
        bg: Rgb::hex(0xEFE9F0),  // systemPurple(light) @10% over bg
        bar: Rgb::hex(0x7D3C98), // 对页面 bg 6.88
        fg: Rgb::hex(0x7D3C98),  // 原色 5.92，够
    },
    callout_warning: CalloutColors {
        bg: Rgb::hex(0xF5EAE1),  // systemOrange(light) @10% over bg
        bar: Rgb::hex(0xB84A00), // 对页面 bg 5.09
        fg: Rgb::hex(0xA03F00),  // 压深；对 bg 5.53
    },
    callout_caution: CalloutColors {
        bg: Rgb::hex(0xF7E6E4),  // systemRed(light) @10% over bg
        bar: Rgb::hex(0xC81E1E), // 对页面 bg 5.59
        fg: Rgb::hex(0xC81E1E),  // 原色 4.75，够
    },
    callout_custom: CalloutColors {
        bg: Rgb::hex(0xF4F4F4),  // systemGray(light) @10% over bg
        bar: Rgb::hex(0x6E6E73), // Apple systemGray（深一档）；对页面 bg ≈5.0
        fg: Rgb::hex(0x55555A),  // 压深；对 bg ≈6.3
    },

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
        // ⚠️ **必须与 DARK 完全相同**。曾经这里是 -0.005、暗色是 -0.01，
        // 结果切换主题时同一段文字的排版宽度变了 —— 整行重排，视觉上
        // 就是「切换亮/暗时文本宽度会变」。亮暗只该改颜色，不该改度量。
        // 由 `typography_is_identical_across_appearances` 钉住。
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

#[cfg(test)]
mod theme_override_tests {
    use super::*;

    #[test]
    fn hex_and_parts_both_parse() {
        let o = ThemeOverride::parse("bg = \"#1E1E2E\"
[accent]
r = 10
g = 132
b = 255
").unwrap();
        assert_eq!(o.bg.as_ref().unwrap().to_rgb(), Rgb::new(0x1E, 0x1E, 0x2E));
        assert_eq!(o.accent.as_ref().unwrap().to_rgb(), Rgb::new(10, 132, 255));
    }

    #[test]
    fn alpha_hex_parses_to_rgba() {
        let o = ThemeOverride::parse("hover = \"#80808040\"").unwrap();
        let rgba = o.hover.unwrap().to_rgba();
        assert_eq!((rgba.rgb.r, rgba.rgb.g, rgba.rgb.b, rgba.a), (0x80, 0x80, 0x80, 0x40));
    }

    #[test]
    fn apply_overrides_only_named_fields() {
        let base = DARK.clone();
        let mut t = base.clone();
        ThemeOverride::parse("bg = \"#101010\"
text = \"#EEEEEE\"")
            .unwrap()
            .apply_to(&mut t);
        assert_eq!(t.bg, Rgb::new(0x10, 0x10, 0x10));
        assert_eq!(t.text, Rgb::new(0xEE, 0xEE, 0xEE));
        // 没写的字段保持基础主题
        assert_eq!(t.surface, base.surface);
        assert_eq!(t.appearance, base.appearance);
    }

    #[test]
    fn bad_toml_is_an_error_not_a_panic() {
        assert!(ThemeOverride::parse("bg = ").is_err());
        assert!(ThemeOverride::parse("完全是垃圾内容").is_err());
        // 键名写错：未知键被忽略（serde default 行为），其余照常生效
        let o = ThemeOverride::parse("bgs = \"#101010\"
bg = \"#202020\"").unwrap();
        assert_eq!(o.bg.unwrap().to_rgb(), Rgb::new(0x20, 0x20, 0x20));
    }
}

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

    /// 切换亮/暗只该改颜色。任何排版度量不同 → 切主题时文本宽度会变。
    ///
    /// 这条是用户实实在在踩出来的：原来 DARK 的 `letter_spacing` 是 -0.01、
    /// LIGHT 是 -0.005，差 0.005em —— 16px 字号下每个字符差 0.08px，
    /// 一行 46em（≈74 个字）就差出 6px，足够把折行位置挪一格，
    /// 于是切主题时整段文字会「重新排版」。
    ///
    /// 用 `assert_eq!` 直接比较 f32：这里比较的是两个**静态常量里写死的
    /// 字面量**，不是运算结果，不存在浮点误差。意图也正是「必须逐位相同」。
    #[test]
    fn typography_is_identical_across_appearances() {
        // 文件里的实际 API 是两个静态量 `DARK` / `LIGHT`（没有 `Theme::dark()`）。
        let d = &DARK;
        let l = &LIGHT;
        assert_eq!(d.typography.body_size, l.typography.body_size);
        assert_eq!(d.typography.line_height, l.typography.line_height);
        assert_eq!(d.typography.measure_em, l.typography.measure_em);
        assert_eq!(
            d.typography.letter_spacing, l.typography.letter_spacing,
            "字间距不同会导致切主题时文本宽度变化：DARK={} LIGHT={}",
            d.typography.letter_spacing, l.typography.letter_spacing
        );
        assert_eq!(d.typography.code_scale, l.typography.code_scale);
        assert_eq!(d.typography.inline_code_scale, l.typography.inline_code_scale);
        assert_eq!(d.typography.paragraph_gap, l.typography.paragraph_gap);
        assert_eq!(d.typography.heading_scale, l.typography.heading_scale);
        assert_eq!(d.typography.heading_weight, l.typography.heading_weight);
    }
    /// 配色回归钉子（Apple HIG 深色模式 + 浅色 AA 补测）。
    ///
    /// 早先只测暗色，理由是「浅色是用户认可的基线」—— 但 text_faint
    /// 0x9398A0 对页面只有 2.82:1 的事实说明：基线也会藏着看不清的
    /// 小字。现在两套主题都跑同一组断言（文案里的 dark 前缀保留，
    /// 标记这条测试的历史出身）。
    #[test]
    fn dark_palette_hits_apple_hig_targets() {
        for t in [&DARK, &LIGHT] {
            let light = t.appearance == Appearance::Light;
            let tag = if light { "light" } else { "dark" };
            let _ = tag;
            palette_assertions(t);
        }
    }

    fn palette_assertions(t: &Theme) {
        let _ = &t.name;

        // 1. 正文背景不能是纯黑。纯黑配白字 21:1，长时间阅读刺眼 ——
        //    Apple 深色也不是 #000（systemBackground 与
        //    secondarySystemBackground 之间存在语义区分）。这里按
        //    "正文对背景 < 15:1" 约束：够清楚，但不扎眼。
        let body = t.text.contrast(t.bg);
        assert!((4.5..15.0).contains(&body), "dark: body text {:.2}:1 不在 4.5~15 之间", body);

        // 2. text_faint 不是装饰色：它画行号、代码块语言标签、HTML 标记、
        //    侧栏未选中 tab —— 全是小字正文。三处底色都要过 AA。
        for (where_, back) in [
            ("bg", t.bg),
            ("surface", t.surface),
            ("code_bg", t.code_bg),
        ] {
            let r = t.text_faint.contrast(back);
            assert!(r >= 4.5, "dark: text_faint on {} 只有 {:.2}:1", where_, r);
        }

        // 3. 层级必须单调：heading > text > muted > faint。
        //    乱序 = 用户分不清谁是标题、谁是正文、谁是注释。
        //    「强」的方向随外观反转：深色里更亮 = 更强，浅色里更暗 = 更强。
        let lum = |c: Rgb| c.luminance();
        let (stronger, weaker) = if t.bg.is_dark() {
            (true, false)
        } else {
            (false, true)
        };
        let cmp = |a: Rgb, b: Rgb, what: &str| {
            let (la, lb) = (lum(a), lum(b));
            let ok = if stronger { la > lb } else { la < lb };
            assert!(ok, "{}: {} 的强弱层级乱了（lum {:.3} vs {:.3}）", t.name, what, la, lb);
        };
        cmp(t.heading, t.text, "heading 对 text");
        cmp(t.text, t.text_muted, "text 对 muted");
        cmp(t.text_muted, t.text_faint, "muted 对 faint");

        // 4. 表面分层：surface 与 bg 必须可区分（方向随外观）。
        {
            let (ls, lb_) = (lum(t.surface), lum(t.bg));
            let ok = if stronger { ls > lb_ } else { ls < lb_ };
            assert!(ok, "{}: surface 与 bg 不该同亮（lum {:.3} vs {:.3}）", t.name, ls, lb_);
        }

        // 5. 需要当正文小字读的蓝：链接、重音文字必须过 AA。
        for (name, c) in [("link", t.link), ("accent_text", t.accent_text)] {
            let r = c.contrast(t.bg);
            assert!(r >= 4.5, "dark: {} 只有 {:.2}:1", name, r);
        }
        let r = t.accent_text.contrast(t.surface);
        assert!(r >= 4.5, "dark: accent_text 在 surface 上只有 {:.2}:1", r);

        // 6. 系统蓝本身对 bg 也要 ≥ 4.5（图标/选中行）。
        let a = t.accent.contrast(t.bg);
        assert!(a >= 4.5, "dark: accent 只有 {:.2}:1", a);

        // 7. 列表符号是一块实心图形，不是文字：按 UI 组件 3:1 判，
        //    但旧值 2.03:1 在深色底上基本看不见，这里要求 4.5。
        let b = t.accent_muted.contrast(t.bg);
        assert!(b >= 4.5, "dark: accent_muted(列表符号) 只有 {:.2}:1", b);

        // 8. 选区/搜索高亮是**叠在 bg 上的半透明色**，必须合成后再算：
        //    用户是隔着它读正文的。
        let over_bg = |c: Rgba| -> Rgb {
            let a = c.a as f32 / 255.0;
            let mix = |f: u8, b: u8| (f as f32 * a + b as f32 * (1.0 - a)).round() as u8;
            Rgb::new(
                mix(c.rgb.r, t.bg.r),
                mix(c.rgb.g, t.bg.g),
                mix(c.rgb.b, t.bg.b),
            )
        };
        for (name, sel) in [
            ("selection", t.selection),
            ("selection_inactive", t.selection_inactive),
        ] {
            let on = over_bg(sel);
            let r = t.text.contrast(on);
            assert!(r >= 4.5, "dark: 选中态之上正文 {} 只有 {:.2}:1", name, r);
        }
        // 选区必须是**看得见**的：合成后与 bg 的差异够不够大。
        let sel = over_bg(t.selection);
        let vis = sel.contrast(t.bg);
        assert!(vis >= 1.2, "dark: selection 与 bg 只差 {:.2}:1，几乎看不见", vis);

        // 9. 滚动条滑块：WCAG 1.4.11 对 UI 组件要 3:1。
        let s = t.scrollbar_thumb.contrast(t.bg);
        assert!(s >= 3.0, "dark: scrollbar_thumb 只有 {:.2}:1", s);

        // 10. 勾选标记是拿背景色画在 task_done 上的，所以两者必须分得开。
        let ck = t.bg.contrast(t.task_done);
        assert!(ck >= 3.0, "dark: 勾选标记与底色只差 {:.2}:1", ck);

        // 11. 代码/行内代码：正文级 AA。
        let cf = t.code_fg.contrast(t.code_bg);
        assert!(cf >= 4.5, "dark: code_fg on code_bg 只有 {:.2}:1", cf);
        let ic = t.inline_code_fg.contrast(t.inline_code_bg);
        assert!(ic >= 4.5, "dark: inline_code_fg on inline_code_bg 只有 {:.2}:1", ic);

        // 12. 光标在任何一层底色上都要看得见（在代码块里更是如此，
        //     曾经有过「代码块内没有光标」的 bug）。
        let caret = t.caret.contrast(t.code_bg);
        assert!(caret >= 3.0, "dark: caret 在 code_bg 上只有 {:.2}:1", caret);
    }

    /// 新增字段必须在两套主题里都有合理值，且 blend 能正确插值。
    #[test]
    fn new_semantic_tokens_are_filled_and_blend() {
        // 浅色主题的 accent_text 与 accent 同值 —— 刻意为之，
        // 这样「只改暗色」不会动到用户认可的浅色观感。
        assert_eq!(LIGHT.accent_text, LIGHT.accent, "浅色 accent_text 应与 accent 相同（保持原观感）");
        assert_ne!(DARK.accent_text, DARK.accent, "暗色的 accent_text 是提亮版，应与 accent 不同");

        // 滚动条 token 两套都不能等于各自的背景色（否则滑块隐身）。
        for t in [&DARK, &LIGHT] {
            assert_ne!(t.scrollbar_thumb, t.bg, "{}: 滑块与背景同色", t.name);
        }

        // blend 的两端必须精确落在各主题自己的值上。
        let start = DARK.blend(&LIGHT, 0.0);
        assert_eq!(start.accent_text, DARK.accent_text);
        assert_eq!(start.scrollbar_thumb, DARK.scrollbar_thumb);
        let end = DARK.blend(&LIGHT, 1.0);
        assert_eq!(end.accent_text, LIGHT.accent_text);
        assert_eq!(end.scrollbar_thumb, LIGHT.scrollbar_thumb);
    }

    /// 语义状态色的契约。
    ///
    /// 状态色是**小号正文**（保存状态那行 11.5px），不是装饰图形，所以
    /// 按 AA 4.5 判。而且它们画在标题栏上，还常叠在 hover 提亮层上 ——
    /// 所以按**最坏底色**（surface 再叠一层 hover）来校，比按裸 bg 校更严。
    #[test]
    fn state_colors_hit_semantic_targets() {
        let over = |c: Rgba, back: Rgb| -> Rgb {
            let a = c.a as f32 / 255.0;
            let mix = |f: u8, b: u8| (f as f32 * a + b as f32 * (1.0 - a)).round() as u8;
            Rgb::new(mix(c.rgb.r, back.r), mix(c.rgb.g, back.g), mix(c.rgb.b, back.b))
        };

        for t in [&DARK, &LIGHT] {
            // 最坏底色：标题栏 surface 上再叠 hover（深色是白 6%，浅色是黑 5%）
            let pill = over(t.hover, t.surface);

            for (name, c) in [
                ("danger", t.danger),
                ("warning", t.warning),
                ("success", t.success),
                ("info", t.info),
            ] {
                for (where_, back) in [("bg", t.bg), ("surface", t.surface), ("pill", pill)] {
                    let r = c.contrast(back);
                    assert!(
                        r >= 4.5,
                        "{}: {} 在最坏底色 {} 上只有 {:.2}:1（要 ≥ 4.5）",
                        t.name, name, where_, r
                    );
                }
            }

            // 状态色必须**互相可分**：四个挤成一个颜色就失去语义了。
            // 用两两之间的对比度兜底，哪怕都很亮也不能一模一样。
            let states = [t.danger, t.warning, t.success, t.info];
            for i in 0..states.len() {
                for j in (i + 1)..states.len() {
                    assert_ne!(states[i], states[j], "{}: 两个状态色完全相同", t.name);
                }
            }
        }
    }

    /// `danger_bg` 是**背景**：白字压上去要够，且它自己要和周围分得开。
    #[test]
    fn danger_background_carries_white_text() {
        let white = Rgb::hex(0xFFFFFF);
        for t in [&DARK, &LIGHT] {
            let r = white.contrast(t.danger_bg);
            assert!(r >= 4.5, "{}: 危险底色上的白字只有 {:.2}:1", t.name, r);
            let sep = t.danger_bg.contrast(t.surface);
            assert!(sep >= 1.25, "{}: 危险底色与 surface 只差 {:.2}:1", t.name, sep);
        }
    }

    /// Tooltip：文字必须清楚，且浮层要与页面分得开。
    ///
    /// ⚠️ 深色下「与页面的亮度差」故意**不要求** ≥ 3 —— tooltip 在深色
    /// 界面里本来就是靠投影（`shadow_md`）托起来的，亮度和背景接近是
    /// macOS 深色模式的标准做法。所以这里只钉「文字可读」这一条硬要求。
    ///
    /// ## 两套取值**不该相同**（这条测试改过一次）
    ///
    /// 原来这里断言 `DARK.tooltip_bg == LIGHT.tooltip_bg`，理由是
    /// 「浮层与页面层次解耦」。深色下成立；浅色下就是一块近乎黑的方块
    /// 压在亮界面上，而且同屏的 toast / 设置面板都是浅色的，风格打架。
    ///
    /// 现在改成断言**相反**的事：浅色必须是浅底、深色必须是深底。
    /// 谁要把两者统一回去，这条会红。
    #[test]
    fn tooltip_text_is_readable_in_both_appearances() {
        for t in [&DARK, &LIGHT] {
            let r = t.tooltip_fg.contrast(t.tooltip_bg);
            assert!(r >= 4.5, "{}: tooltip 文字只有 {:.2}:1", t.name, r);
        }
        // 浅色底必须亮、深色底必须暗。判据直接看亮度：
        // 浅色浮层亮度 > 0.5，深色 < 0.5。
        assert!(
            LIGHT.tooltip_bg.luminance() > 0.5,
            "浅色 tooltip 必须是浅底，当前亮度 {:.2}",
            LIGHT.tooltip_bg.luminance()
        );
        assert!(
            DARK.tooltip_bg.luminance() < 0.5,
            "深色 tooltip 必须是深底，当前亮度 {:.2}",
            DARK.tooltip_bg.luminance()
        );
        // 浅色下底色与页面分不开（1.03:1），描边是**唯一的边界信号**，
        // 必须真的能画出来。防的是「有人把描边设成透明或同色」。
        let edge = LIGHT.tooltip_border.contrast(LIGHT.tooltip_bg);
        assert!(
            edge >= 1.5,
            "浅色 tooltip 描边对底色只有 {:.2}:1，浮层会看不出边界",
            edge
        );
        // 深色下靠投影，描边弱没关系，但不能等于底色（等于没画）。
        assert_ne!(
            DARK.tooltip_border, DARK.tooltip_bg,
            "深色 tooltip 描边不能与底色同值"
        );
    }

    /// Callout 三种颜色各自的契约。
    ///
    /// 这一条是 task-3 的核心：原来 app 层用**一个**颜色同时做标题色和
    /// 底色（底色 = 它 × 10%），于是标题和底色天生挨得近，`fg/bg` 上不了
    /// 4.5 —— 那是模型问题，不是选色问题。拆成 bg/bar/fg 之后才可能过。
    #[test]
    fn callout_colors_are_readable() {
        for t in [&DARK, &LIGHT] {
            let kinds = [
                ("note", t.callout_note),
                ("tip", t.callout_tip),
                ("important", t.callout_important),
                ("warning", t.callout_warning),
                ("caution", t.callout_caution),
                ("custom", t.callout_custom),
            ];
            for (name, c) in kinds {
                // 标题（14px 粗体）压在自己的底色上
                let fg = c.fg.contrast(c.bg);
                assert!(
                    fg >= 4.5,
                    "{}: callout.{} 标题对底色只有 {:.2}:1（要 ≥ 4.5）",
                    t.name, name, fg
                );
                // 竖条/图标对页面底色（WCAG 1.4.11 图形 3:1）
                let bar = c.bar.contrast(t.bg);
                assert!(
                    bar >= 3.0,
                    "{}: callout.{} 竖条对页面只有 {:.2}:1（要 ≥ 3.0）",
                    t.name, name, bar
                );
                // 正文（theme.text）压在提示块底色上 —— 这才是用户读得最多的
                let body = t.text.contrast(c.bg);
                assert!(
                    body >= 4.5,
                    "{}: callout.{} 正文对底色只有 {:.2}:1",
                    t.name, name, body
                );
                // 底色必须和页面分得开，否则提示块等于没画
                let sep = c.bg.contrast(t.bg);
                assert!(
                    sep >= 1.05,
                    "{}: callout.{} 底色与页面只差 {:.2}:1（看不见）",
                    t.name, name, sep
                );
                // 五种提示块必须彼此可分（色相识别是 callout 的全部意义）
                for (other, oc) in kinds {
                    if other == name {
                        continue;
                    }
                    assert_ne!(c.bar, oc.bar, "{}: callout.{} 与 {} 竖条同色", t.name, name, other);
                }
            }
        }
    }

    /// 新字段都必须在 blend 两端精确落位，且中点真的在中间。
    #[test]
    fn semantic_tokens_blend() {
        let start = DARK.blend(&LIGHT, 0.0);
        assert_eq!(start.danger, DARK.danger);
        assert_eq!(start.tooltip_bg, DARK.tooltip_bg);
        assert_eq!(start.callout_note.bg, DARK.callout_note.bg);
        assert_eq!(start.callout_caution.fg, DARK.callout_caution.fg);

        let end = DARK.blend(&LIGHT, 1.0);
        assert_eq!(end.danger, LIGHT.danger);
        assert_eq!(end.callout_important.bar, LIGHT.callout_important.bar);

        // 中点既不是起点也不是终点 —— 否则过渡动画等于没做
        let mid = DARK.blend(&LIGHT, 0.5);
        assert_ne!(mid.danger, DARK.danger);
        assert_ne!(mid.danger, LIGHT.danger);
        assert_ne!(mid.callout_tip.bar, DARK.callout_tip.bar);
    }

    /// blend 的两端必须精确，中点必须真的在中间；枚举在 t≥0.5 切到目标侧。
    #[test]
    fn blend_endpoints_midpoint_and_enums() {
        let dark = &DARK;
        let light = &LIGHT;

        let start = dark.blend(light, 0.0);
        assert_eq!(start.bg, dark.bg);
        assert_eq!(start.appearance, dark.appearance);

        let end = dark.blend(light, 1.0);
        assert_eq!(end.bg, light.bg);
        assert_eq!(end.name, light.name);

        let mid = dark.blend(light, 0.5);
        assert_ne!(mid.bg, dark.bg);
        assert_ne!(mid.bg, light.bg);
        // 字号相同就保持相同，不被插值搞歪
        assert_eq!(mid.typography.body_size, light.typography.body_size);
        // appearance / 字重在 t≥0.5 切到目标侧
        assert_eq!(mid.appearance, light.appearance);
        assert_eq!(mid.typography.heading_weight, light.typography.heading_weight);
    }
}
#[cfg(test)]
mod highlight_token_tests {
    use super::*;

    /// `==高亮==` 的底色在两套主题里都要能承住正文级文字
    /// （正文色直接压在它上面，≥ 4.5）。
    #[test]
    fn highlight_bg_carries_body_text_in_both_appearances() {
        for t in [&DARK, &LIGHT] {
            let r = t.text.contrast(t.highlight);
            assert!(
                r >= 4.5,
                "{}: 正文压在高亮底色上只有 {:.2}:1",
                t.name,
                r
            );
        }
    }

    /// 高亮必须**读起来是彩色的** —— 用户报过「没有渲染任何东西」。
    ///
    /// 判据用**通道散布**（max−min）而不是亮度对比：标记笔本来就与
    /// 纸面同亮度（浅色黄 vs 近白），可见性来自色相，来自饱和度。
    /// 页面底色（近中性灰）散布 ≤ 6；高亮必须 ≥ 60 —— 黄色标记笔。
    #[test]
    fn highlight_is_saturated_enough_to_read_as_a_marker() {
        let spread = |c: Rgb| {
            let (r, g, b) = (c.r, c.g, c.b);
            r.max(g).max(b) - r.min(g).min(b)
        };
        for t in [&DARK, &LIGHT] {
            assert!(
                spread(t.highlight) >= 60,
                "{}: 高亮散布只有 {}，读起来不像标记笔",
                t.name,
                spread(t.highlight)
            );
        }
        // 页面底色本身必须接近中性（否则这条判据没意义）
        assert!(spread(LIGHT.bg) < 20 && spread(DARK.bg) < 20);
    }
}
