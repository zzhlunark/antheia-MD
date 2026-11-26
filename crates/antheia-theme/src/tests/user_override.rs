//! 用户主题覆盖：十六进制与分量两种写法、带透明度颜色、只覆盖指定字段、坏 TOML 报错不 panic。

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
