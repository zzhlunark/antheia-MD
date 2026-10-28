//! 主题与字体的桥接：把框架无关的 token 翻译成 gpui 的类型。
//!
//! 这是**唯一**允许同时看见 `antheia_theme` 与 `gpui` 的地方之一
//! （另一个是 `doc_view.rs`）。其余层保持各自的纯粹。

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
/// 中文优先：正文西文部分用 Inter / Segoe UI，中日韩靠 fallbacks 里的
/// CJK 字体兜住。旧项目踩过「窗口默认字体不含 CJK 导致部分字号缺字」的坑，
/// 这里显式列出回退链而不是指望系统。
const BODY_CANDIDATES: &[&str] = &[
    "Inter",
    "Segoe UI",
    "SF Pro Text",
    "Noto Sans",
    "Source Han Sans SC",
    "Microsoft YaHei",
    "PingFang SC",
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

/// 中日韩回退链。顺序即优先级。
const CJK_FALLBACKS: &[&str] = &[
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

        let body = |w, s| mk(&body_family, w, s);
        let mono = |w| mk(&mono_family, w, FontStyle::Normal);
        // 标记一律等宽：marker 的字面宽度必须与它在源码里的宽度一致，
        // 否则块激活时整行会「跳一下」。
        let marker = mk(&mono_family, FontWeight::NORMAL, FontStyle::Normal);

        Fonts {
            body: body(FontWeight::NORMAL, FontStyle::Normal),
            body_bold: body(FontWeight::BOLD, FontStyle::Normal),
            body_italic: body(FontWeight::NORMAL, FontStyle::Italic),
            body_bold_italic: body(FontWeight::BOLD, FontStyle::Italic),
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
