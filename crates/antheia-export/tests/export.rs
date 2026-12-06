use antheia_engine::Theme;
use antheia_engine::typeset::Color;
use std::sync::Arc;

fn theme() -> Theme {
    Theme {
        text: Color::hex(0x1f2328),
        muted: Color::hex(0x59636e),
        accent: Color::hex(0x0969da),
        surface: Color::hex(0xffffff),
        dark: false,
        token: Arc::new(|_| Color::hex(0x1f2328)),
    }
}

const DOC: &str = "# 标题\n\n正文 **粗体** 和 [链接](https://example.com)，公式 $x^2$。\n\n> [!NOTE]\n> 提示\n\n| a | b |\n|:-|-:|\n| 1 | 2 |\n\n- [x] 完成\n- 普通\n\n```rust\nfn main() {}\n```\n\n$$\n\\frac{1}{2}\n$$\n";

#[test]
fn html_keeps_structure() {
    let h = antheia_export::html(DOC, "测试", &theme(), None);
    for want in ["<h1 id=", "<strong>粗体</strong>", "<a href=\"https://example.com\">", "class=\"alert note\"", "text-align:right", "type=\"checkbox\" disabled checked", "data-lang=\"rust\"", "<svg"] {
        assert!(h.contains(want), "缺少 {want}\n{h}");
    }
}

#[test]
fn pdf_is_well_formed() {
    let long: String = (0..80).map(|i| format!("## 第 {i} 节\n\n{}\n\n", "很长的一段正文。".repeat(30))).collect();
    let p = antheia_export::pdf(&format!("{DOC}\n{long}"), "测试", &theme(), None, &Default::default(), None);
    assert!(p.starts_with(b"%PDF-1."));
    assert!(p.ends_with(b"%%EOF\n"));
    std::fs::write(std::env::temp_dir().join("antheia-export-test.pdf"), &p).unwrap();
}
