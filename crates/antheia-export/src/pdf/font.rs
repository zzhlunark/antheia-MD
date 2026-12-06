//! 找系统里能嵌进 PDF 的中文 TrueType 字体。

/// 按平台顺序找第一个可用的 TrueType 中文字体。
///
/// 只认 `.ttf`（glyf 轮廓）：CIDFontType2 的 FontFile2 要求 TrueType 字体程序，
/// CFF 轮廓（.otf、Noto CJK）走的是另一条 CIDFontType0 路线，这里不做。
/// 找不到 `.ttf` 时才退而求其次读 `.ttc`（第一层面）—— 主流阅读器对
/// FontFile2 里的 TTC 容忍度不一，但比导不出强。
pub(crate) fn find_cjk_font() -> Option<Vec<u8>> {
    // 可以用环境变量指定字体（测试、或想换一种字体导出）。
    if let Some(bytes) = std::env::var_os("ANTHEIA_PDF_FONT").and_then(|p| std::fs::read(p).ok()) {
        return Some(bytes);
    }
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if cfg!(windows) {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        let fonts = std::path::Path::new(&windir).join("Fonts");
        for name in ["simhei.ttf", "Deng.ttf", "simkai.ttf", "simfang.ttf", "msyh.ttf"] {
            candidates.push(fonts.join(name));
        }
    } else if cfg!(target_os = "macos") {
        for p in [
            "/System/Library/Fonts/Supplemental/Songti.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/Library/Fonts/Arial Unicode.ttf",
        ] {
            candidates.push(std::path::PathBuf::from(p));
        }
    } else {
        for p in [
            "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
            "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
            "/usr/share/fonts/truetype/arphic/uming.ttc",
        ] {
            candidates.push(std::path::PathBuf::from(p));
        }
    }
    let read_ttf = |p: &std::path::Path| {
        let is_ttf = p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("ttf"));
        if is_ttf {
            std::fs::read(p).ok().map(|b| (true, b))
        } else {
            std::fs::read(p).ok().map(|b| (false, b))
        }
    };
    // 先找 .ttf（规范内嵌），找不到再拿 .ttc 兜底
    let mut fallback = None;
    for p in candidates {
        if let Some((is_ttf, bytes)) = read_ttf(&p) {
            if is_ttf {
                return Some(bytes);
            }
            fallback = fallback.or(Some(bytes));
        }
    }
    fallback
}
