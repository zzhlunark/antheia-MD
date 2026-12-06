//! 颜色运算与可读性：十六进制、插值、WCAG 对比度、字号层级。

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
