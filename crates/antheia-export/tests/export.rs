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
    for want in [
        "<h1 id=",
        "<strong>粗体</strong>",
        "<a href=\"https://example.com\">",
        "class=\"alert note\"",
        "text-align:right",
        "type=\"checkbox\" disabled checked",
        "data-lang=\"rust\"",
        "<svg",
    ] {
        assert!(h.contains(want), "缺少 {want}\n{h}");
    }
}

#[test]
fn pdf_is_well_formed() {
    let long: String = (0..80)
        .map(|i| format!("## 第 {i} 节\n\n{}\n\n", "很长的一段正文。".repeat(30)))
        .collect();
    let p = antheia_export::pdf(
        &format!("{DOC}\n{long}"),
        "测试",
        &theme(),
        None,
        &Default::default(),
        None,
    );
    assert!(p.starts_with(b"%PDF-1."));
    assert!(p.ends_with(b"%%EOF\n"));
    std::fs::write(std::env::temp_dir().join("antheia-export-test.pdf"), &p).unwrap();
}

#[test]
fn pdf_embeds_a_linux_font_that_covers_chinese_text() {
    #[cfg(target_os = "linux")]
    {
        let pdf = antheia_export::pdf(
            "中文标题\n\n正文。",
            "中文导出",
            &theme(),
            None,
            &Default::default(),
            None,
        );
        let has = |required: &[u8]| pdf.windows(required.len()).any(|chunk| chunk == required);
        assert!(
            has(b"/FontFile2") && has(b"/CIDFontType2")
                || has(b"/FontFile3") && has(b"/CIDFontType0")
        );
        for required in [
            b"/ToUnicode".as_slice(),
            b"/W [".as_slice(),
            b"beginbfchar".as_slice(),
        ] {
            assert!(pdf.windows(required.len()).any(|chunk| chunk == required));
        }
    }
}

#[test]
fn pdf_with_cff_collection_preserves_chinese_and_all_pages() {
    let Some(path) = std::env::var_os("ANTHEIA_TEST_CFF_FONT") else {
        return;
    };
    let font = std::fs::read(path).unwrap();
    // The public API accepts font bytes and selects face 0 from a collection.
    let face = ttf_parser::Face::parse(&font, 0).unwrap();
    let cff = face.tables().cff.unwrap();
    let source: String = (0..80)
        .map(|i| format!("## 中文第 {i} 节\n\n段落测试。\n\n"))
        .collect();
    let pdf = antheia_export::pdf(
        &source,
        "中文导出",
        &theme(),
        None,
        &Default::default(),
        Some(&font),
    );
    let has = |required: &[u8]| pdf.windows(required.len()).any(|chunk| chunk == required);
    for required in [
        b"/FontFile3".as_slice(),
        b"/CIDFontType0".as_slice(),
        b"/Subtype /CIDFontType0C".as_slice(),
    ] {
        assert!(has(required));
    }
    assert!(!has(b"/CIDToGIDMap"));
    for character in "中文段落测试。".chars() {
        let gid = face.glyph_index(character).unwrap();
        let cid = cff.glyph_cid(gid).unwrap();
        let mapping = format!("<{cid:04x}> <{:04x}>", character as u32);
        assert!(has(mapping.as_bytes()));
    }
    let count = pdf
        .windows(b"/Type /Page ".len())
        .filter(|chunk| *chunk == b"/Type /Page ")
        .count();
    assert!(count >= 3, "long document was truncated to {count} page(s)");
    if let Some(path) = std::env::var_os("ANTHEIA_TEST_CFF_OUTPUT") {
        std::fs::write(path, &pdf).unwrap();
    }
}
