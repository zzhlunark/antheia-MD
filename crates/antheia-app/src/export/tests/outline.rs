//! PDF 书签（outline）与 CJK 字形 / 折行。

use super::*;

// ── PDF 书签 ─────────────────────────────────────────

#[test]
fn utf16be_hex_has_the_bom_and_correct_code_units() {
    // BOM 必须在最前面 —— 少了它阅读器会把中文按 PDFDocEncoding 解成乱码
    assert_eq!(utf16be_hex("A"), "feff0041");
    assert_eq!(utf16be_hex("中"), "feff4e2d");
    // 增补平面（emoji）要出代理对，不能只出 16 位
    assert_eq!(utf16be_hex("😀"), "feffd83dde00");
    assert_eq!(utf16be_hex(""), "feff");
}

#[cfg(windows)]
#[test]
fn pdf_outline_lists_headings_and_closes() {
    let Some(font) = find_cjk_font() else {
        return;
    };
    let src = "# 第一章\n\n正文一。\n\n## 第一节\n\n正文二。\n\n# 第二章\n\n正文三。\n";
    let doc = parse(src);
    let bytes = pdf_cjk(
        src,
        &doc,
        "书签测试",
        &antheia_theme::LIGHT.clone(),
        font,
        std::path::Path::new("."),
        &PdfChrome::default(),
    );
    let text = String::from_utf8_lossy(&bytes);

    // ① 大纲根与项都要在
    assert!(text.contains("/Type /Outlines"), "应有大纲根");
    assert!(text.contains("/Outlines "), "Catalog 应引用大纲");
    // ② 三个标题 → 三个项
    let items = text.matches("/Title <").count();
    assert_eq!(items, 3, "应有 3 个书签，实际 {items}");
    // ③ 标题文字用 UTF-16BE + BOM（中文才不乱码）
    assert_eq!(
        text.matches("/Title <feff").count(),
        3,
        "每个书签都应是 UTF-16BE 带 BOM"
    );
    assert!(
        text.contains("/Title <feff7b2c4e007ae0>"),
        "「第一章」应是 feff7b2c4e007ae0"
    );
    // ④ 目标指向页面、且是 /XYZ
    assert_eq!(text.matches("/Dest [").count(), 3, "每个书签要有目标");
    assert!(text.contains("/XYZ"), "目标应是 /XYZ");
    // ⑤ 链表的首尾与前后指针
    assert!(text.contains("/First ") && text.contains("/Last "), "根要有 First/Last");
    assert_eq!(text.matches("/Prev ").count(), 2, "3 项应有 2 个 Prev");
    assert_eq!(text.matches("/Next ").count(), 2, "3 项应有 2 个 Next");
    // ⑥ 结构完整
    assert!(bytes.starts_with(b"%PDF-1.4"));
    assert!(bytes.windows(6).any(|w| w == b"%%EOF\n"));
}

/// 书签对象编号必须与 `/Outlines` / `/Dest` 里的引用对得上。
#[cfg(windows)]
#[test]
fn pdf_outline_objects_are_numbered_as_referenced() {
    let Some(font) = find_cjk_font() else {
        return;
    };
    let src = "# 甲\n\n### 乙\n\n## 丙\n\n正文。\n";
    let doc = parse(src);
    let bytes = pdf_cjk(src, &doc, "t", &antheia_theme::LIGHT.clone(), font, std::path::Path::new("."), &PdfChrome::default());
    let text = String::from_utf8_lossy(&bytes);

    // 取 xref 的对象总数，并逐个校验「条目 i 指向 `<i> 0 obj`」——
    // 与图片那轮加的测试同一个思路：索引与内容必须一致。
    //
    // ⚠️ 必须用**字节**切片，不能用 `String` 的下标：
    // PDF 里内嵌了原始字体字节（非 UTF-8），`from_utf8_lossy` 会把
    // 非法字节换成 U+FFFD（3 字节），于是字符下标与真实字节偏移
    // 全部错位。上面那些 `contains` 断言不受影响，但按下标取
    // xref 表就会 panic 或读到垃圾。
    let needle = b"xref\n0 ";
    let at = bytes
        .windows(needle.len())
        .position(|w| w == needle)
        .expect("应有 xref");
    let after = at + needle.len();
    let nl = bytes[after..].iter().position(|&b| b == b'\n').unwrap();
    let count: usize = std::str::from_utf8(&bytes[after..after + nl])
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let entries_at = after + nl + 1;
    for i in 1..count {
        // 每条 20 字节：`0000000015 00000 n \n`
        let e = entries_at + i * 20;
        let entry = std::str::from_utf8(&bytes[e..e + 18]).unwrap();
        let num: usize = entry[..10].trim().parse().unwrap();
        assert_eq!(&entry[17..18], "n", "条目 {i} 应是使用中对象");
        let want = format!("{i} 0 obj");
        assert_eq!(
            &bytes[num..num + want.len()],
            want.as_bytes(),
            "xref 条目 {i} 指向 {num}，那里不是对象头"
        );
    }
    // 大纲里的每个 N 0 R 引用都必须落在合法对象号范围内
    for cap in text.split(" 0 R") {
        if let Some(tail) = cap.rsplit(|c: char| !c.is_ascii_digit()).next()
            && !tail.is_empty()
        {
            let n: usize = tail.parse().unwrap();
            assert!(n >= 1 && n < count, "对象引用 {n} 超出范围 1..{count}");
        }
    }
}

#[test]
fn pdf_has_no_outline_when_there_are_no_headings() {
    // 没有标题就不该出现空大纲根（有些阅读器会抱怨）
    let src = "只有正文，没有标题。\n";
    let bytes = text_pdf(src, "t");
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains("/Outlines"), "无标题时不该有大纲");
}

#[test]
fn pdf_wraps_cjk_by_char_and_latin_by_word() {
    let b = PdfBuilder::for_wrapping("汉".chars().map(|c| (c, 1.0)).collect());
    let lines = b.wrap("汉汉汉 aaa bbb", 1.0, 5.0);
    assert_eq!(lines[0], "汉汉汉", "{lines:?}");
    assert!(lines.len() >= 2, "{lines:?}");
}

#[cfg(windows)]
#[test]
fn pdf_cjk_export_embeds_font_and_finishes() {
    // 只有系统里真有 simhei/Deng 之一时才做内容断言
    let Some(font) = find_cjk_font() else {
        return;
    };
    let src = "# 标题一\n\n中文正文，mixed with English。**加粗** 与 `代码`。\n\n- 列表一\n- 列表二\n";
    let doc = parse(src);
    let bytes = pdf_cjk(
        src,
        &doc,
        "中文标题",
        &antheia_theme::LIGHT.clone(),
        font,
        std::path::Path::new("."),
        &PdfChrome::default(),
    );
    assert!(bytes.starts_with(b"%PDF-1.4"));
    assert!(bytes.windows(6).any(|w| w == b"%%EOF\n"));
    // 字体应被整个内嵌（simhei ≈ 9MB）
    assert!(bytes.len() > 100_000, "字体应被内嵌: {}", bytes.len());
}
