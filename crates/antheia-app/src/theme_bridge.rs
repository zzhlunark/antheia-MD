//! 主题与字体：读取用户的主题覆盖；字体都用本机的，设置里从本机字体中选。

use std::sync::OnceLock;

use antheia_theme::Theme;
use antheia_view::Fonts;

use crate::session::Settings;

pub fn load_theme(dark: bool) -> Theme {
    let mut theme = if dark { antheia_theme::DARK.clone() } else { antheia_theme::LIGHT.clone() };
    if let Ok(text) = std::fs::read_to_string(crate::session::data_dir().join("custom.toml"))
        && let Ok(overrides) = antheia_theme::ThemeOverride::parse(&text)
    {
        overrides.apply_to(&mut theme);
    }
    theme
}

/// 正文、代码、公式、界面字体：用户选的在前，其后是各平台常见的本机字体。
pub(crate) fn fonts(settings: &Settings) -> Fonts {
    let chain = |pick: &str, defaults: &[&str]| {
        let picked = Some(pick.trim()).filter(|p| !p.is_empty()).map(String::from);
        picked.into_iter().chain(defaults.iter().map(|d| d.to_string())).collect()
    };
    const SANS: &[&str] = &["Segoe UI", "Microsoft YaHei UI", "PingFang SC", "Noto Sans CJK SC", "Noto Sans", "DejaVu Sans"];
    Fonts {
        prose: chain(&settings.font_family, SANS),
        mono: chain(&settings.mono_font, &["Cascadia Mono", "Consolas", "JetBrains Mono", "Menlo", "DejaVu Sans Mono"]),
        math: chain("", &["Cambria Math", "STIX Two Math", "Latin Modern Math"]),
        ui: chain(&settings.ui_font, SANS),
    }
}

/// 本机字体的名字：全部，和其中的等宽字体。读字体文件较慢，第一次要时在后台读，读好之前为 `None`。
pub(crate) fn installed() -> Option<&'static (Vec<String>, Vec<String>)> {
    static LIST: OnceLock<(Vec<String>, Vec<String>)> = OnceLock::new();
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        std::thread::spawn(|| {
            let all = cpui_render::installed_fonts();
            let names = |mono: bool| all.iter().filter(|f| !mono || f.monospaced).map(|f| f.name.clone()).collect();
            let _ = LIST.set((names(false), names(true)));
        });
    });
    LIST.get()
}
