//! 目录：HTML 目录生成与 `[toc]` 目录块。

use super::*;

// ── 目录（TOC）────────────────────────────────────────

#[test]
fn html_toc_is_skipped_for_short_documents() {
    let src = "# 只有一个标题\n\n正文\n";
    let doc = parse(src);
    let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), std::path::Path::new("."));
    assert!(!html.contains("class=\"toc\""), "一个标题不该出目录：{html}");
}

#[test]
fn html_toc_links_to_every_heading_and_nests_correctly() {
    let src = "# 一\n\n## 一甲\n\n### 一甲子\n\n## 一乙\n\n# 二\n\n## 二甲\n\n正文\n";
    let doc = parse(src);
    let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), std::path::Path::new("."));

    // ① 目录存在（6 个标题 >= 阈值 3）
    let toc_at = html.find("class=\"toc\"").expect("应当生成目录");
    let toc_end = html[toc_at..].find("</nav>").expect("目录要闭合") + toc_at;
    let toc = &html[toc_at..toc_end];

    // ② 每个标题都在目录里，且 href 指向的锚点真的存在
    for t in ["一", "一甲", "一甲子", "一乙", "二", "二甲"] {
        assert!(toc.contains(&format!(">{t}</a>")), "目录缺少「{t}」：{toc}");
    }
    let anchors: Vec<&str> = html
        .match_indices("id=\"h")
        .map(|(i, _)| {
            let rest = &html[i + 4..]; // 跳过 `id="`，保留 h0 这样的完整 id
            &rest[..rest.find('"').unwrap()]
        })
        .collect();
    assert_eq!(anchors.len(), 6, "应有 6 个标题锚点：{anchors:?}");
    for a in &anchors {
        assert!(
            toc.contains(&format!("href=\"#{a}\"")),
            "目录里应有指向 #{a} 的链接：{toc}"
        );
    }

    // ③ 嵌套结构必须闭合：<ul> 与 </ul> 数量相等
    assert_eq!(
        toc.matches("<ul>").count(),
        toc.matches("</ul>").count(),
        "目录的 <ul> 必须闭合：{toc}"
    );
    assert_eq!(
        toc.matches("<li>").count(),
        6,
        "每个标题一个 li：{toc}"
    );
    // ④ 深层标题确实嵌在里层（至少有两层 ul）
    assert!(toc.matches("<ul>").count() >= 3, "应有嵌套层：{toc}");

    // ⑤ 目录排在正文之前
    assert!(toc_at < html.find("<h1").unwrap(), "目录应在正文之前");
}

/// 标题级别**跳号**（`#` 直接跟 `###`）时不能生成不闭合的标签。
#[test]
fn html_toc_survives_skipped_heading_levels() {
    // 1 → 3 → 1 → 5 → 2：全是跳号
    let src = "# 甲\n\n### 丙\n\n# 乙\n\n##### 戊\n\n## 己\n\n尾\n";
    let doc = parse(src);
    let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), std::path::Path::new("."));
    let toc_at = html.find("class=\"toc\"").expect("应当生成目录");
    let toc_end = html[toc_at..].find("</nav>").unwrap() + toc_at;
    let toc = &html[toc_at..toc_end];
    assert_eq!(
        toc.matches("<ul>").count(),
        toc.matches("</ul>").count(),
        "跳号时也必须闭合：{toc}"
    );
    assert_eq!(toc.matches("<li>").count(), 5, "{toc}");
    // 反证：这个样本确实是跳号的（级别差不为 1 的相邻对存在）
    assert!(toc.contains("戊") && toc.contains("丙"));
}

#[test]
fn html_toc_strips_inline_markup_from_heading_text() {
    let src = "# **粗** 与 `码`\n\n## 二\n\n### 三\n\n正文\n";
    let doc = parse(src);
    let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), std::path::Path::new("."));
    let toc_at = html.find("class=\"toc\"").unwrap();
    let toc_end = html[toc_at..].find("</nav>").unwrap() + toc_at;
    let toc = &html[toc_at..toc_end];
    // 目录里应当是纯文字，不带 ** 和 `
    assert!(toc.contains("粗 与 码") || toc.contains("粗"), "目录标题应是纯文本：{toc}");
    assert!(!toc.contains("**"), "不该把 ** 带进目录：{toc}");
    assert!(!toc.contains('`'), "不该把 ` 带进目录：{toc}");
}

#[test]
fn html_toc_escapes_heading_text() {        // 标题里带 HTML 特殊字符时必须转义，否则会注入
    let src = "# a < b & c\n\n## 二\n\n### 三\n\n正文\n";
    let doc = parse(src);
    let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), std::path::Path::new("."));
    let toc_at = html.find("class=\"toc\"").unwrap();
    let toc_end = html[toc_at..].find("</nav>").unwrap() + toc_at;
    let toc = &html[toc_at..toc_end];
    assert!(toc.contains("&lt;") && toc.contains("&amp;"), "应转义：{toc}");
    assert!(!toc.contains(" a < b"), "不该有裸的 < ：{toc}");
}

// ── `[toc]` 目录块 ────────────────────────────────────

/// 文档里写了 `[toc]`：目录出现在**它所在的位置**，而不是文首。
#[test]
fn toc_block_places_the_outline_where_it_is_written() {
    let src = "# 甲\n\n正文一\n\n[toc]\n\n## 乙\n\n正文二\n\n## 丙\n\n正文三\n";
    let doc = parse(src);
    let html = html_from_doc(
        &doc,
        src,
        "t",
        &antheia_theme::LIGHT.clone(),
        std::path::Path::new("."),
    );
    let nav = html.find("<nav class=\"toc\">").expect("应当有目录");
    // 目录在「正文一」之后、「正文二」之前
    let b1 = html.find("正文一").expect("正文一");
    let b2 = html.find("正文二").expect("正文二");
    assert!(b1 < nav, "目录必须在正文一之后");
    assert!(nav < b2, "目录必须在正文二之前");
}

/// **有 `[toc]` 时不再自动前置一份** —— 否则一篇文章两个目录。
#[test]
fn a_toc_block_does_not_produce_a_second_leading_outline() {
    let src = "# 甲\n\n[toc]\n\n## 乙\n\n## 丙\n";
    let doc = parse(src);
    let html = html_from_doc(
        &doc,
        src,
        "t",
        &antheia_theme::LIGHT.clone(),
        std::path::Path::new("."),
    );
    assert_eq!(
        html.matches("<nav class=\"toc\">").count(),
        1,
        "只能有一份目录：{html}"
    );
}

/// 没有 `[toc]` 的老文档：行为和以前一样（文首自动目录）。
#[test]
fn documents_without_a_toc_block_still_get_the_leading_outline() {
    let src = "# 一\n\n## 二甲\n\n### 三甲\n\n正文\n";
    let doc = parse(src);
    let html = html_from_doc(
        &doc,
        src,
        "t",
        &antheia_theme::LIGHT.clone(),
        std::path::Path::new("."),
    );
    let nav = html.find("<nav class=\"toc\">").expect("应当自动生成目录");
    let body = html.find("# 一").or_else(|| html.find("<h1")).expect("标题");
    assert!(nav < body, "自动目录仍在正文之前");
}

/// 标题不足 3 个时 `[toc]` 留一行提示，不留白。
#[test]
fn a_toc_block_with_too_few_headings_says_so() {
    let src = "# 只有一个\n\n[toc]\n\n正文\n";
    let doc = parse(src);
    let html = html_from_doc(
        &doc,
        src,
        "t",
        &antheia_theme::LIGHT.clone(),
        std::path::Path::new("."),
    );
    assert!(html.contains("toc-empty"), "应当有提示：{html}");
}

/// **`[toc]` 五个字符不能当正文漏出来**。
#[test]
fn the_raw_toc_marker_never_leaks_into_the_output() {
    let src = "# 甲\n\n[toc]\n\n## 乙\n\n## 丙\n";
    let doc = parse(src);
    let html = html_from_doc(
        &doc,
        src,
        "t",
        &antheia_theme::LIGHT.clone(),
        std::path::Path::new("."),
    );
    assert!(!html.contains("[toc]"), "源码标记不该出现在导出结果里：{html}");
}
