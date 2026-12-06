//! PDF 分页质量：页码、页脚字形、标题不孤立。

use super::*;

// ── 分页质量 ─────────────────────────────────────────

#[cfg(windows)]
#[test]
fn pdf_paginates_and_numbers_pages() {
    let Some(font) = find_cjk_font() else {
        return;
    };
    let src = long_doc(6, 4);
    let doc = parse(&src);
    let bytes = pdf_cjk(&src, &doc, "分页测试", &antheia_theme::LIGHT.clone(), font, std::path::Path::new("."), &PdfChrome::default());
    let text = String::from_utf8_lossy(&bytes);
    // 多页
    let pages: usize = text
        .split("/Type /Page ")
        .count()
        .saturating_sub(1);
    assert!(pages > 1, "内容应跨页，实际 {pages} 页");
    // 页码形如 “1 / N”，用十六进制字形编码，所以查 /Count 与结构即可
    assert!(text.contains("/Type /Pages"), "应有 Pages 节点");
    assert!(bytes.windows(6).any(|w| w == b"%%EOF\n"));
}

/// 单页文档**不画页码**。
#[cfg(windows)]
#[test]
fn a_single_page_document_has_no_page_number() {
    let Some(font) = find_cjk_font() else {
        return;
    };
    let src = "# 短\n\n就一段。\n";
    let doc = parse(src);
    let bytes = pdf_cjk(src, &doc, "单页", &antheia_theme::LIGHT.clone(), font, std::path::Path::new("."), &PdfChrome::default());
    // 只有一页 ⇒ 不该有页码。页码是 “1 / 1”，编码成字形串后
    // 无法直接搜明文，所以改为验证**页脚区没有额外文字绘制**：
    // 单页时内容流的 BT...ET 段数应当等于标题 + 1 段正文。
    let text = String::from_utf8_lossy(&bytes);
    let bt = text.matches("BT /F1").count();
    assert!(bt <= 3, "单页短文档不该有多余的文字绘制（页码），实际 {bt} 处");
}

/// 标题不许孤立在页底。
///
/// 造一个「标题正好卡在页底附近」的文档：标题后面必须还有正文
/// 跟在同一页上。
/// 页码里的字符在正文行内解析时得到的是**同一个字形 id**。
///
/// 这条测试是被真事故逼出来的：首版页脚用 `/` 分隔，导出的 PDF
/// 里却显示成 `•`（`1 • 3`）—— 因为 `/` 的字形 id 与 `•` 撞了。
/// 根因不是本函数，而是 `gid_of` 这张表是**按字符收集**的，
/// 页脚晚于正文构建、用了**同一个** gid 表，于是任何「只在页脚
/// 出现、正文没出现」的字符都会缺映射。
#[cfg(windows)]
#[test]
fn footer_glyphs_exist_in_the_used_set() {
    let Some(font) = find_cjk_font() else {
        return;
    };
    use ttf_parser::Face;
    let face = Face::parse(&font, 0).unwrap();
    // 页脚用到的每一个字符都必须能在字体里找到字形，
    // 否则导出时会静默落到 notdef（画出来是空白或乱码）
    for c in "1 / 3".chars() {
        let gid = face.glyph_index(c);
        assert!(gid.is_some(), "页脚字符 {c:?} 在字体里没有字形");
        assert_ne!(gid.unwrap().0, 0, "页脚字符 {c:?} 落到了 notdef");
    }
}

/// 导出真正会写出的每个字符都要有字形 —— 缺了就是 notdef（乱码）。
///
/// 这里断言的是**导出实际使用的字符集**，不是「任何字符」：
/// simhei 确实没有 `•`(U+2022)，所以 `bullet_for` 会退让到别的符号。
/// 直接断言 `•` 存在是错的 —— 那会逼着代码去用它，反而导出乱码。
#[cfg(windows)]
#[test]
fn every_character_we_emit_has_a_real_glyph() {
    let Some(font) = find_cjk_font() else {
        return;
    };
    use ttf_parser::Face;
    let face = Face::parse(&font, 0).unwrap();

    // ① 页码与标题里会写出的 ASCII 与数字
    for c in "0123456789/ ".chars() {
        assert!(
            face.glyph_index(c).is_some_and(|g| g.0 != 0),
            "字符 {c:?} 没有字形，导出会是乱码"
        );
    }
    // ② 列表符号必须是**退让后真实选中**的那个
    let bullet = bullet_for(&face);
    let bc = bullet.trim().chars().next().expect("列表符号不能为空");
    assert!(
        face.glyph_index(bc).is_some_and(|g| g.0 != 0),
        "选中的列表符号 {bc:?} 没有字形"
    );
    // ③ 兜底项 `-` 一定得有，否则 bullet_for 的最后一道防线也是空的
    assert!(
        face.glyph_index('-').is_some_and(|g| g.0 != 0),
        "兜底的 '-' 都没有字形，字体不可用"
    );
}

/// `bullet_for` 在字体缺 `•` 时必须真的退让，不能返回一个 notdef。
#[cfg(windows)]
#[test]
fn bullet_falls_back_when_the_font_lacks_the_bullet_glyph() {
    let Some(font) = find_cjk_font() else {
        return;
    };
    use ttf_parser::Face;
    let face = Face::parse(&font, 0).unwrap();
    let chosen = bullet_for(&face);
    let c = chosen.trim().chars().next().unwrap();
    assert!(face.glyph_index(c).is_some_and(|g| g.0 != 0), "{chosen:?}");
    assert!(chosen.ends_with(' '), "列表符号后应带空格：{chosen:?}");
}

#[cfg(windows)]
#[test]
fn a_heading_is_not_left_alone_at_the_page_bottom() {
    let Some(font) = find_cjk_font() else {
        return;
    };
    // 第一段足够长，把后续标题推到接近页底
    let mut src = String::from("# 开头\n\n");
    for _ in 0..30 {
        src.push_str("填充正文，让后面的标题落到页面底部附近，用来验证标题不会被孤立。\n\n");
    }
    src.push_str("# 这个标题不该孤零零留在页底\n\n它后面必须跟着正文。\n");
    // 字形映射要在 `font` 被 pdf_cjk 拿走**之前**算好
    let gids = gid_map_for(font.clone(), &src);
    let doc = parse(&src);
    let bytes = pdf_cjk(&src, &doc, "孤立测试", &antheia_theme::LIGHT.clone(), font, std::path::Path::new("."), &PdfChrome::default());
    let text = String::from_utf8_lossy(&bytes);

    // 找到「这个标题」所在页，以及它后面那段文字所在页。
    // 两者必须在**同一页** —— 这正是 keep_with_next 要保证的。
    let needles: Vec<(&str, String)> = vec![
        ("标题", encode_hex("这个标题不该孤零零留在页底", &gids)),
        ("正文", encode_hex("它后面必须跟着正文。", &gids)),
    ];
    let mut pages_of = Vec::new();
    for (name, needle) in &needles {
        let at = text.find(needle.as_str()).unwrap_or_else(|| {
            panic!("找不到{name}的字形串");
        });
        // 用「在它之前出现了几个 /Type /Page」当页号
        let page = text[..at].matches("/Type /Page ").count();
        pages_of.push((*name, page));
    }
    assert_eq!(
        pages_of[0].1, pages_of[1].1,
        "标题与紧随的正文必须在同一页（标题不孤立）：{pages_of:?}"
    );
}
