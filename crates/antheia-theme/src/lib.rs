//! 设计 token。
//!
//! 颜色使用可序列化的 `Rgb` / `Rgba`，由应用与视图层转换为绘制类型。
//! 主题数据可独立测试，依赖边界由 `scripts/check-boundaries.sh` 检查。

pub mod motion;

use serde::{Deserialize, Serialize};

mod blend;
mod color;
mod palettes;
mod user_override;
pub use color::*;
pub use palettes::*;
pub use user_override::*;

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
/// 按新配色重新高亮，而不是拿旧主题算出来的颜色接着用。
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
/// 原来 app 层用一个 `callout_color()` 同时当标题色和底色（底色再乘
/// 10% 透明度）。那个模型没法过对比度：底色是同一个颜色的淡化，标题又用
/// 那个原色 —— 两者天生挨得近，`fg/bg` 永远上不了 4.5。
///
/// 拆成三色后每一层各司其职：
///
/// | 字段 | 用在哪 | 对比度要求 |
/// |---|---|---|
/// | `bg` | 提示块底色，不透明（已把 ~10% 色调预算合好） | 不承重 —— 正文 `text` 压上去要 ≥ 4.5 |
/// | `bar` | 左侧 3px 竖条 + 图标 | 对页面 `bg` ≥ 3.0（WCAG 1.4.11 图形） |
/// | `fg` | 标题文字（14px 粗体） | 对 `bg` ≥ 4.5 |
///
/// `bg` 之所以做成不透明而不是让 app 层再乘 alpha：半透明色会让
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
    /// 无边框窗口一圈 1px 描边：浅色比 `bg` 略暗，深色比 `bg` 略亮。
    pub window_edge: Rgb,
    /// 快捷键键帽：面、描边、底部 2px 的「键沿」（比面暗一档）。
    pub keycap_bg: Rgb,
    pub keycap_border: Rgb,
    pub keycap_lip: Rgb,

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
    /// 黄色标记笔，不是主题强调色的淡影。做成不透明实色：
    /// 文字压在它上面的对比度可以在单测里钉死。
    pub highlight: Rgb,

    // ── 交互 ─────────────────────────────────────────────
    /// 强调色。给非文字元素用：选中态、图标内联色、高亮块。
    ///
    /// 暗色是 Apple `systemBlue (dark)` `#0A84FF` —— 它本身对文字太亮太扎眼，
    /// 所以正文级链接另见 [`Theme::accent_text`]。
    pub accent: Rgb,
    /// 需要当文字用的强调色。与 `accent` 同色相、更沉稳，
    /// 保证在 `bg` / `surface` 上都过 WCAG AA。
    pub accent_text: Rgb,
    pub accent_muted: Rgb,
    pub caret: Rgb,
    pub selection: Rgba,
    pub selection_inactive: Rgba,
    pub hover: Rgba,
    /// 模态浮层（命令面板、设置）背后的压暗。深浅两套都是中性黑 ——
    /// 用 `bg` 压在浅色主题下只会把正文洗白，看不出模态感。
    pub scrim: Rgba,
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
    /// 滚动条滑块。单独一个 token：它原来借 `text_muted` 配 55% 透明度，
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
    /// 悬停态的红色底色（关闭按钮 hover 用）。这是背景不是前景，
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
    /// ## 两套主题取值不同（这里改过一次）
    ///
    /// 最初两套都用深灰 `#2A2A2E`，理由是「tooltip 是浮岛，跟主题脱钩
    /// 才总是可读」。在深色下这个判断成立 —— 深灰气泡压在深色页面上
    /// 靠投影托起，是 macOS 的标准做法。
    ///
    /// 但浅色下滑色就错了：`#2A2A2E` 压在 `#FCFCFA` 的页面上是
    /// 14.3:1 的明暗差，一块近乎黑的方块盖在亮界面上，非常抢眼；
    /// 而且同一屏里的 toast、设置面板用的都是主题浅色 surface，
    /// 两个浮层风格打架。
    ///
    /// 现在浅色改成白底黑字，与 toast / 设置面板统一。
    /// 代价：浅色下所有浅色候选与页面的亮度差都只有
    /// 1.03~1.14:1，光靠底色根本分不开 —— 必须靠 `tooltip_border`
    /// 和投影。别把描边去掉。
    pub tooltip_bg: Rgb,
    /// 浮层气泡文字。
    pub tooltip_fg: Rgb,
    /// 浮层气泡的描边。
    ///
    /// 浅色主题下这是唯一的边界信号（底色与页面差 1.03:1），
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

#[cfg(test)]
mod tests;
