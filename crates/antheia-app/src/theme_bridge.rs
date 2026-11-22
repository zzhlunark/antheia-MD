//! 主题与字体的桥接：把框架无关的 token 翻译成 gpui 的类型。
//!
//! 这是**唯一**允许同时看见 `antheia_theme` 与 `gpui` 的地方之一
//! （另一个是 `doc_view.rs`）。其余层保持各自的纯粹。

use std::borrow::Cow;

use antheia_theme::{Rgb, Theme};
// 主题的 Rgba（带 u8 alpha）与 gpui 的 Rgba 是两个类型，名字会撞
use antheia_theme::Rgba as ThemeRgba;
use gpui::{
    Font, FontFallbacks, FontFeatures, FontId, FontStyle, FontWeight, Hsla, Rgba, SharedString,
    TextSystem,
};

/// `Rgb` → `Hsla`。
///
/// 中间必须过一层 `Rgba`：`Hsla` 只有 h/s/l/a 四个字段，直接塞 r/g/b
/// 是塞不进去的。
pub fn hsla(c: Rgb) -> Hsla {
    Hsla::from(Rgba {
        r: c.r as f32 / 255.0,
        g: c.g as f32 / 255.0,
        b: c.b as f32 / 255.0,
        a: 1.0,
    })
}

/// 主题里的 `Rgba`（u8 alpha）→ gpui `Hsla`。
/// `hsla()` 只收不透明的 `Rgb`，而 `hover` / `selection` 这类是带 alpha 的。
pub fn hsla_alpha(c: ThemeRgba) -> Hsla {
    rgba(c.rgb, c.a as f32 / 255.0)
}

pub fn rgba(c: Rgb, a: f32) -> Hsla {
    Hsla::from(Rgba {
        r: c.r as f32 / 255.0,
        g: c.g as f32 / 255.0,
        b: c.b as f32 / 255.0,
        a: a.clamp(0.0, 1.0),
    })
}

/// 全透明。注意不是「黑色透明」以外的东西 —— 画 quat 的边框色时用它。
pub fn transparent() -> Hsla {
    Hsla::transparent_black()
}

/// 主题 → tooltip 气泡三件套。
///
/// 集中在这里而不是每个调用点各写一遍：气泡的颜色必须**成套**用，
/// 单独换掉其中一个（比如只换底色不换文字）就会出现黑底黑字。
pub fn tip_colors(theme: &antheia_theme::Theme) -> crate::icons::TipColors {
    crate::icons::TipColors {
        bg: hsla(theme.tooltip_bg),
        fg: hsla(theme.tooltip_fg),
        border: hsla(theme.tooltip_border),
    }
}

pub fn load_theme(dark: bool) -> Theme {
    let mut theme = if dark {
        antheia_theme::DARK.clone()
    } else {
        antheia_theme::LIGHT.clone()
    };
    if let Ok(text) = std::fs::read_to_string(crate::session::data_dir().join("custom.toml"))
        && let Ok(overrides) = antheia_theme::ThemeOverride::parse(&text)
    {
        overrides.apply_to(&mut theme);
    }
    theme
}

// ═══════════════════════════════════════════════════════════════

/// 正文字体候选。按顺序探测，用第一个存在的。
///
/// HarmonyOS Sans SC（内嵌于 exe，见 `register_embedded_fonts`）排最前：
/// 正文与全部 UI chrome 共用 `fonts.body`，中文西文一套字形。它没装也
/// 不怕 —— 字体字节启动时注册进 DirectWrite，`all_font_names()` 里就有，
/// 探测必然命中；万一注册失败则自然落回 Inter / Segoe UI + CJK 回退。
/// 旧项目踩过「窗口默认字体不含 CJK 导致部分字号缺字」的坑，
/// 这里显式列出回退链而不是指望系统。
const BODY_CANDIDATES: &[&str] = &[
    "HarmonyOS Sans SC",
    "Inter",
    "Segoe UI",
    "SF Pro Text",
    "Noto Sans",
    "Source Han Sans SC",
    "Microsoft YaHei",
    "PingFang SC",
    "DejaVu Sans",
];

/// 斜体候选。HarmonyOS Sans **没有斜体面**，而 gpui 的 DirectWrite 层
/// 不做合成斜体 —— `*强调*` 若沿用正文字族会被渲染成直立，斜体功能
/// 就没了。所以斜体 span（`body_italic` / `body_bold_italic`）单独走
/// 这条链，取第一个有真斜体面的族名；其中的中文落进 CJK 回退链
/// （头部同为 HarmonyOS），与今天「雅黑无斜体 → 直立」的行为一致。
const ITALIC_CANDIDATES: &[&str] = &[
    "Inter",
    "Segoe UI",
    "SF Pro Text",
    "Noto Sans",
    "DejaVu Sans",
];

/// 等宽候选。
///
/// **Cascadia Mono 排在 Cascadia Code 前面**：Code 开启编程连字，
/// `->` 会合成一个字形，源码视图里会让列对不齐。等宽字体的粗体字面宽度
/// 不变，这一点对 WYSIWYG 覆盖层至关重要（旧项目「硬伤 2」）。
const MONO_CANDIDATES: &[&str] = &[
    "Sarasa Mono SC",
    "Cascadia Mono",
    "Cascadia Code",
    "JetBrains Mono",
    "SF Mono",
    "Consolas",
    "DejaVu Sans Mono",
    "Noto Sans Mono",
    "Sarasa Mono",
    "Menlo",
    "monospace",
];

/// 中日韩回退链。顺序即优先级。HarmonyOS Sans SC 排最前（内嵌、恒可用）：
/// 正文字族或斜体族不含 CJK 字形时（例如斜体走 Segoe UI），中文沿用
/// HarmonyOS 的字形，避免同一行里鸿蒙与雅黑混排。
const CJK_FALLBACKS: &[&str] = &[
    "HarmonyOS Sans SC",
    "Microsoft YaHei",
    "Noto Sans CJK SC",
    "Noto Sans SC",
    "Source Han Sans SC",
    "PingFang SC",
    "Sarasa Sans SC",
    "WenQuanYi Micro Hei",
    "SimHei",
];

/// 已经解析好的字体。启动时算一次，之后只读。
#[derive(Clone)]
pub struct Fonts {
    pub body: Font,
    pub body_bold: Font,
    pub body_italic: Font,
    pub body_bold_italic: Font,
    pub mono: Font,
    pub mono_bold: Font,
    pub marker: Font,
    /// 字体变化时自增。进 shape 缓存键 —— 换字号后旧缓存全部作废。
    pub epoch: u32,
}

impl Fonts {
    /// 探测并解析字体。
    ///
    /// **必须探测，不能硬编码。** `TextSystem::resolve_font` 在字体找不到时
    /// 直接 panic（不是返回错误），所以不能靠「填一个大概率存在的名字」。
    pub fn resolve(ts: &TextSystem, preferred_family: Option<&str>) -> Fonts {
        let available = ts.all_font_names();
        let has = |name: &str| {
            // fontconfig 报的族名大小写不固定，做一次不敏感匹配
            available.iter().any(|a| a.eq_ignore_ascii_case(name))
        };

        let pick = |candidates: &[&str]| -> String {
            for c in candidates {
                if has(c) {
                    return (*c).to_string();
                }
            }
            // 一个都没命中：交给 GPUI 自己的 fallback 栈
            ".SystemUIFont".to_string()
        };

        let cjk: Vec<String> = CJK_FALLBACKS.iter().filter(|f| has(f)).map(|f| f.to_string()).collect();
        let fallbacks = FontFallbacks::from_fonts(cjk);

        let body_family = preferred_family
            .map(str::trim)
            .filter(|name| !name.is_empty() && has(name))
            .map(str::to_string)
            .unwrap_or_else(|| pick(BODY_CANDIDATES));
        let mono_family = pick(MONO_CANDIDATES);
        // 斜体族独立于正文族：正文字族有真斜体面（Inter/Segoe UI 等）就直接
        // 用它，否则走斜体候选链 —— HarmonyOS Sans SC 没有斜体面，直接沿用
        // 会把 `*强调*` 渲染成直立（见 `ITALIC_CANDIDATES` 的注释）。
        let italic_family = if ITALIC_CANDIDATES.contains(&body_family.as_str()) {
            body_family.clone()
        } else {
            pick(ITALIC_CANDIDATES)
        };

        // `SharedString` 内部是 `ArcCow<'static, str>`，从 `&str` 构造
        // 会要求 'static，局部 `String` 借来的 `&str` 活不出去 ——
        // 所以必须先复制成拥有型。
        let mk = |family: &str, weight: FontWeight, style: FontStyle| Font {
            family: SharedString::from(family.to_string()),
            features: FontFeatures::default(),
            fallbacks: Some(fallbacks.clone()),
            weight,
            style,
        };

        let mono = |w| mk(&mono_family, w, FontStyle::Normal);
        // 标记一律等宽：marker 的字面宽度必须与它在源码里的宽度一致，
        // 否则块激活时整行会「跳一下」。
        let marker = mk(&mono_family, FontWeight::NORMAL, FontStyle::Normal);

        Fonts {
            body: mk(&body_family, FontWeight::NORMAL, FontStyle::Normal),
            body_bold: mk(&body_family, FontWeight::BOLD, FontStyle::Normal),
            body_italic: mk(&italic_family, FontWeight::NORMAL, FontStyle::Italic),
            body_bold_italic: mk(&italic_family, FontWeight::BOLD, FontStyle::Italic),
            mono: mono(FontWeight::NORMAL),
            mono_bold: mono(FontWeight::BOLD),
            marker,
            epoch: 0,
        }
    }

    pub fn id(&self, ts: &TextSystem, f: &Font) -> FontId {
        ts.resolve_font(f)
    }
}

/// 把内嵌的 HarmonyOS Sans SC（Regular + Bold）注册进 gpui 文本系统。
///
/// **必须在任何 `Fonts::resolve` 之前调用**：DirectWrite 按族名找字，
/// `resolve_font` 找不到族名会 panic；注册之后内存字体文件进入自定义
/// 集合，`all_font_names()` 会包含它，`has("HarmonyOS Sans SC")` 自然
/// 命中 —— 用户没装这个字体也照常生效（离线可用，不做运行时下载）。
/// 注册失败不致命：候选链落回系统字体，行为与旧版一致。
pub fn register_embedded_fonts(cx: &mut gpui::App) {
    let result = cx.text_system().add_fonts(vec![
        Cow::Borrowed(
            include_bytes!("../assets/fonts/HarmonyOS_Sans_SC_Regular.ttf") as &'static [u8],
        ),
        Cow::Borrowed(
            include_bytes!("../assets/fonts/HarmonyOS_Sans_SC_Bold.ttf") as &'static [u8],
        ),
    ]);
    if let Err(err) = result {
        eprintln!("内嵌 HarmonyOS Sans SC 注册失败（落回系统字体）：{err}");
    }
}

/// 把主题的排版比例转成布局参数。
pub fn layout_params(theme: &Theme, content_width: f32) -> antheia_layout::LayoutParams {
    let ty = &theme.typography;
    antheia_layout::LayoutParams {
        content_width,
        body_size: ty.body_size,
        line_height: ty.line_height,
        // cosmic-text 的 ascent/descent 比例。1.0 略偏大，
        // 0.78/0.22 是多数西文 + CJK 混排下比较稳的取值。
        ascent_ratio: 0.78,
        descent_ratio: 0.22,
        heading_scale: ty.heading_scale,
        code_scale: ty.code_scale,
        inline_code_scale: ty.inline_code_scale,
        list_indent: 22.0 * (ty.body_size / 16.0).max(0.75),
        quote_indent: 20.0 * (ty.body_size / 16.0).max(0.75),
        radius: theme.radius_md,
    }
}
