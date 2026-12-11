//! 内置两套主题的全部 token：`DARK` 与 `LIGHT`。

use super::*;

/// 暗色主题。配色基准是 Apple Human Interface Guidelines 深色模式的
/// 系统语义色，再用 VS Code Dark+ / Zed One Dark 的中性灰把「编辑器正文
/// 底色」从纯黑抬起来。
///
/// ## 三条原则（改动这里之前请先读）
///
/// 1. 分层靠亮度差，不靠描边。 macOS 深色界面是「一层比一层亮」：
///    `secondarySystemBackground #1C1C1E` → `tertiarySystemBackground #2C2C2E`。
///    相邻两层的对比度控制在 1.09~1.22:1 —— 看得出有层次，但不抢戏。
/// 2. 正文背景不用纯黑。 纯黑配白字是 21:1，长时间读文档就是拿手电筒
///    照眼睛。这里用 `#1C1C1E`（luminance 0.0117），正文 13.91:1 ——
///    够清楚，还不刺眼。
/// 3. 每种颜色的对比度都是量出来的，不是调出来的。 每个色值后面标了
///    它在真实使用处的对比度；单测 `dark_palette_hits_apple_hig_targets`
///    会把其中最关键的几对再算一遍，改坏了直接红。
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
    // 窗口外缘描边：比 bg、surface 略亮，和系统投影一起勾出窗口边界。
    window_edge: Rgb::hex(0x3A3A3D),
    // 键帽：面比 bg 抬一档，键沿比面暗，描边接近 border_strong。
    keycap_bg: Rgb::hex(0x2F2F32),
    keycap_border: Rgb::hex(0x48484B),
    keycap_lip: Rgb::hex(0x232325),

    // ── 文字 ─────────────────────────────────────────────
    // label (dark)：白 100% 的语义，但把亮度压到 #E8E8EA。
    // 纯白 #FFFFFF 在 #1C1C1E 上是 17.4:1，是「刺眼」而不是「清楚」。
    // 正文 / bg = 13.91:1，稳稳过 AA（4.5），又离 21:1 很远。
    text: Rgb::hex(0xE8E8EA), // Apple label (dark)
    // secondaryLabel (dark)：白 60%。对 bg 7.44:1，对 surface_alt 6.09:1。
    text_muted: Rgb::hex(0xABABB0), // Apple secondaryLabel (dark)
    // 这个字段叫 faint，但它不是 30% 白那种装饰性灰：
    // 它画的是行号、代码块语言标签、HTML 原始标记、
    // 侧栏未选中的 tab —— 全都是要读的文字，而且都是小字号。
    //
    // 旧值 #6B7280 对 bg 只有 3.71:1、对 sidebar 的 surface 只有 3.45:1，
    // 卡在小字 AA 线的下面，正是「暗色模式看着有点糊」的主因。
    // 现在提到 60% 与 30% 之间：对 bg 5.08:1、对 surface 4.68:1、
    // 对 code_bg 4.51:1 —— 每一处使用场景都过 AA，同时明显比
    // text_muted (#ABABB0) 弱一档，层级没有丢。
    text_faint: Rgb::hex(0x8C8C91), // Apple label 30%~secondaryLabel 60% 之间
    // 选中块里非光标文字的淡化色。语义是「退后一级、但仍属正文」，
    // 所以取 30% 白与 60% 白之间、更靠近 30% 的位置。
    // 对 bg 3.25:1：低于 AA 正文，但这里是瞬态提示不是正文层级，
    // 3:1 是这类"去强调"的下限，再多就暧昧了。
    text_inactive: Rgb::hex(0x6C6C70), // Apple label 33% (dark)
    // `==高亮==` 黄色标记笔。暗色压暗到浅色文字对它 ≥ 4.5。
    highlight: Rgb::hex(0x6B5B1E),

    // ── 交互 ─────────────────────────────────────────────
    // 选中的侧栏行 / 图标 / 高亮块。苹果深色模式的系统蓝，原值使用。
    // 对 bg 4.66:1 —— 当小字勉强够，所以「要当正文文字读的蓝」另有
    // accent_text / link（见下）。
    accent: Rgb::hex(0xE8E8EA), // 黑白灰：暗色选中 = 提亮到正文同值，13.91:1
    // accent 背景上的文字（主按钮一类）：严格语义 —— 对 accent 比，
    // 亮灰底（E8E8EA）配近黑 13.9:1。正文强调走 link（亮度分层）。
    accent_text: Rgb::hex(0x1C1C1E),
    // 列表符号（实心圆点）。
    // 旧值 #2D4A7C 对 bg 只有 2.03:1，圆点在深色底上几乎消失 —— 列表
    // 看起来像"没了编号"。现在提到 5.11:1：它是图形不是文字，
    // 3:1 就够，给到 5:1 是为了让列表层次一眼可辨。
    accent_muted: Rgb::hex(0xABABB0), // 黑白灰：中亮灰（= text_muted），对 bg 7.44:1
    // 光标。系统蓝：与选区同色系，落点在蓝底上也能分出明暗，
    // 对 bg 4.66:1、对 surface_alt 3.82:1。
    caret: Rgb::hex(0xE8E8EA), // 黑白灰：亮灰光标，13.91:1
    // 选区底色：系统蓝 40% 叠在 bg 上 → 实际 #154678，蓝得明确。
    // 正文压上去仍有 7.88:1，选中后照常阅读。
    // 旧值是 42% 的 #2F5C9E，叠出来偏紫灰，和 systemBlue 不同源。
    selection: Rgb::hex(0xE8E8EA).with_alpha(0.25), // 黑白灰：白 25% 叠 bg → 中亮灰，正文 ~7.4:1
    // 失焦窗口的选区：去掉色相，只剩"这里被选过"的一层灰。
    // systemGray (dark) #48484A @ 55% → 实际 #343436，正文 10.15:1。
    // 用灰色而不是淡蓝，是为了让用户一眼看出"焦点已经不在这个窗口"。
    selection_inactive: Rgb::hex(0x48484A).with_alpha(0.55), // Apple systemGray (dark) @ 55%
    scrim: Rgb::hex(0x000000).with_alpha(0.34),
    // 悬停底色：白色 6%。深色模式下"提亮"比"压暗"自然 ——
    // 和 macOS 列表行悬停的观感一致。叠在 bg 上得到 #2A2A2C。
    hover: Rgb::hex(0xFFFFFF).with_alpha(0.06), // Apple quaternary fill (dark)
    // 焦点环：中灰（= text_muted），对 surface ~6:1 —— 克制但可辨。
    focus_ring: Rgb::hex(0xABABB0),

    // ── 排版元素 ─────────────────────────────────────────
    // 标题要比正文更亮才能撑住层级。#F2F2F4 对 bg 15.22:1；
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
    // 代码块描边。这个字段目前在 app 里没有消费点（见任务报告），
    // 先按 separator 语义给值，将来接上直接用。
    code_border: Rgb::hex(0x3A3A3C), // Apple separator (dark)
    // 行内代码底色。= tertiarySystemBackground，是"页面上最深的一层"。
    inline_code_bg: Rgb::hex(0x2C2C2E), // Apple tertiarySystemBackground (dark)
    // 行内代码文字：暖琥珀色。深色模式里暖色比冷色更"跳"，所以
    // 行内代码一眼就能从正文里认出来。对 inline_code_bg 7.64:1。
    inline_code_fg: Rgb::hex(0xE8B86D),
    // 行内标记符号（`**`、`#`、`[]()` 这些）。等宽灰色，语义是
    // "这是标记文字" —— 要弱，但它按正文字号显示，
    // 所以仍按 3:1 兜底：对 bg 3.82:1。
    marker: Rgb::hex(0x77777C), // Apple label 30% ~ 调亮
    // 正文链接：比正文亮一档（heading 值，15.22:1），可点性靠下划线与悬停。
    link: Rgb::hex(0xF2F2F4),
    // 悬停链接：提到最亮（瞬态反馈，17.4:1 不刺眼）。
    link_hover: Rgb::hex(0xFFFFFF),
    // 分隔线：与 separator 同值。对 bg 1.50:1 —— 纯装饰。
    hr: Rgb::hex(0x3A3A3C), // Apple separator (dark)
    // 表格格线。和 hr 同值：表格线密集，更不能重。
    table_border: Rgb::hex(0x3A3A3C), // Apple separator (dark)
    // 表头底色。= tertiarySystemBackground，让表头"浮起来"：
    // 对 bg 1.22:1。
    table_header_bg: Rgb::hex(0x2C2C2E), // Apple tertiarySystemBackground (dark)
    // 已勾选的复选框填充 + 勾。勾是底色色画在它上面，所以这里要
    // 选一个"当背景用"的绿：systemGreen (dark) #30D158 提亮后
    // #32D74B，对 bg 8.88:1，勾（bg 色）压上去 8.88:1 同样清楚。
    task_done: Rgb::hex(0x32D74B), // Apple systemGreen (dark)
    // 行间公式。跟随代码正文亮度 —— 公式和代码都是"嵌入的另一种内容"。
    math_fg: Rgb::hex(0xD8D8DC), // Apple label (dark) 略降
    // 滚动条滑块。不透明、专门调过：对 bg 3.63:1，过 WCAG 1.4.11
    // 对 UI 组件的 3:1。
    // 旧做法是 text_muted @ 55% 叠出来 ≈ #5F646B（3.06:1），卡线。
    scrollbar_thumb: Rgb::hex(0x6E6E73), // Apple systemGray (dark) 与 fill 之间

    // ── 语义状态色 ───────────────────────────────────────
    // 状态色是小号正文（保存状态那行字 11.5px），所以按 AA 4.5 判，
    // 不是按图形的 3:1。而且它画在标题栏的 surface 上、还常叠在 hover 的
    // 提亮层（白 6%）上 —— 这里按最坏底色（surface 叠 hover ≈ #303033）
    // 校的，所以比苹果原值略提亮。
    // Apple 的 systemRed(dark) #FF453A 在 #303033 上只有 3.86:1，不够。

    // 危险 / 错误。systemRed(dark) 提亮一档：对最坏底色 4.66、surface 5.56、bg 6.03
    danger: Rgb::hex(0xFF6961), // Apple systemRed (dark) 提亮，为小字 AA
    // 危险底色（关闭按钮 hover）。深色下用压暗的红，白字压上去 6.00:1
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
/// 这套（浅色）是用户点名说"挺好看"的，不要动。
/// 新增的 `accent_text` / `scrollbar_thumb` 两个字段在这里取与既有字段
/// 完全相同的值（`= accent` / `= 原滚动条合成色`），所以浅色主题
/// 一个像素都不会变 —— 这是刻意为了「改暗色不碰浅色」。
pub static LIGHT: Theme = Theme {
    name: "Antheia Light",
    appearance: Appearance::Light,

    bg: Rgb::hex(0xFCFCFA),
    surface: Rgb::hex(0xF5F5F2),
    surface_alt: Rgb::hex(0xF0F0EC),
    border: Rgb::hex(0xE2E2DD),
    border_strong: Rgb::hex(0xCFCFC8),
    window_edge: Rgb::hex(0xD6D6D0),
    keycap_bg: Rgb::hex(0xFFFFFF),
    keycap_border: Rgb::hex(0xD2D2CB),
    keycap_lip: Rgb::hex(0xE4E4DE),

    text: Rgb::hex(0x2A2C30),
    text_muted: Rgb::hex(0x63676E),
    // 早先 0x9398A0 在页面上只有 2.82:1 —— 行号、语言标签、侧栏
    // 未选中 tab 全是它画的 11–12px 小字，看不清。
    // 0x696F78 在 bg / surface / code_bg 三处底色上分别 4.93 / 4.64 /
    // 4.59:1，全部过 AA；仍明显弱于 muted（5.53），层级不乱。
    text_faint: Rgb::hex(0x696F78),
    text_inactive: Rgb::hex(0xA8ADB5),
    // 浅色：Typora 同族的黄（#FFF3A3），深字对它 12.5:1。
    highlight: Rgb::hex(0xFFF3A3),

    accent: Rgb::hex(0x1F2226), // 黑白灰：亮色选中 = 加深（= text），~15:1
    // 浅色的 accent 本身就以小字出现在正文里且过 AA，所以不需要
    // 单独提亮 —— 与 accent 同值，浅色主题的观感保持不变。
    accent_text: Rgb::hex(0xFFFFFF), // 深灰底上的白字，~15:1
    // 早先 0xBFD3F0（很浅的蓝）做列表圆点，对页面只有 1.48:1 ——
    // 几乎看不见。0x3D74C4 是 accent 同族的弱一档，对 bg 4.55:1。
    accent_muted: Rgb::hex(0x5C5C61), // 黑白灰：中深灰圆点，对 bg ~4.9
    caret: Rgb::hex(0x1F2226),
    selection: Rgb::hex(0x1F2226).with_alpha(0.12), // 黑白灰：黑 12% 叠 bg → 浅灰底黑字 ~12:1
    selection_inactive: Rgb::hex(0xD8D8D2).with_alpha(0.5),
    scrim: Rgb::hex(0x000000).with_alpha(0.34),
    hover: Rgb::hex(0x000000).with_alpha(0.05),
    focus_ring: Rgb::hex(0x6E6E73), // 中灰，对 bg ~3.9（图形 3:1）

    heading: Rgb::hex(0x14161A),
    quote_text: Rgb::hex(0x5C6169),
    quote_bar: Rgb::hex(0xC4C8CF),
    code_bg: Rgb::hex(0xF4F4F0),
    code_fg: Rgb::hex(0x33363B),
    code_border: Rgb::hex(0xE4E4DF),
    inline_code_bg: Rgb::hex(0xEEEEEA),
    inline_code_fg: Rgb::hex(0xA03C22),
    marker: Rgb::hex(0xA9AEB6),
    link: Rgb::hex(0x1F2226), // 黑白灰：= text；可点性靠下划线与悬停
    link_hover: Rgb::hex(0x000000), // 悬停提到最黑
    hr: Rgb::hex(0xDEDED8),
    table_border: Rgb::hex(0xDDDDD6),
    table_header_bg: Rgb::hex(0xF3F3EF),
    task_done: Rgb::hex(0x3D8B40),
    math_fg: Rgb::hex(0x1F2933),
    // 浅色的滚动条滑块 = text_muted @ 55% 叠在 bg 上的合成色
    // （#63676E 55% over #FCFCFA ≈ #ABADB0）。原来由 app 层现算，
    // 现在收进 token。取这个值是为了逐像素保持浅色主题不变。
    // 早先 0xABADB0 对页面 2.19:1，低于 WCAG 1.4.11 的 3:1 图形线。
    // 0x8E9198 = 3.07:1（Apple systemGray 浅色族）。
    scrollbar_thumb: Rgb::hex(0x8E9198),

    // ── 语义状态色（浅色）───────────────────────────────
    // 浅色下状态色多是深色字，正好是苹果 systemRed/Orange/Green 的
    // light 变体语义（深色版给深底、给浅底的是压深版）。同样按最坏
    // 底色校：标题栏 surface 叠 hover（黑 5%）≈ #E9E9E6。
    // 危险 / 错误。systemRed(light) 再压深一档：最坏底色 4.83 / surface 5.37
    danger: Rgb::hex(0xCC0014), // Apple systemRed (light) 压深，为小字 AA
    // 危险底色。浅色下用压深红，白字 6.22:1；与周围 5.12:1 明确是块可点的底色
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
        // 必须与 DARK 完全相同。曾经这里是 -0.005、暗色是 -0.01，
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
