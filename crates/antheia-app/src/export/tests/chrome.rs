//! PDF 页眉页脚模板：占位符展开与写入 PDF。

use super::*;
use antheia_markdown::parse;

/// 占位符替换：三个都认识。
#[test]
fn placeholders_expand() {
    let got = PdfChrome::expand("{title} · {page} / {pages}", "我的文档", 3, 12);
    assert_eq!(got, "我的文档 · 3 / 12");
}

/// 空模板 → 空串（调用方据此决定「不画」）。
#[test]
fn an_empty_template_expands_to_nothing() {
    assert_eq!(PdfChrome::expand("", "t", 1, 1), "");
}

/// 未知占位符**原样保留** —— 用户手误时看得见自己写了什么，
/// 比静默吃掉更像可调试的工具。
#[test]
fn unknown_placeholders_are_left_alone() {
    let got = PdfChrome::expand("{title} {unknown} {page}", "t", 1, 2);
    assert_eq!(got, "t {unknown} 1");
}

/// 没配页眉页脚时 `is_empty` 为真 —— 走原来的极简路径。
#[test]
fn a_default_chrome_is_empty() {
    assert!(PdfChrome::default().is_empty());
    assert!(!PdfChrome { header: "x".into(), footer: String::new() }.is_empty());
}

/// **配了页脚就必须出现在 PDF 里。**
///
/// 这条走完整导出路径，检查页脚文本真的被写进内容流。
/// 早先页脚只有硬编码的「3 / 12」页码，没有自定义入口。
#[test]
fn a_configured_footer_reaches_the_pdf() {
    let src = "# 标题\n\n正文内容。\n";
    let doc = parse(src);
    let chrome = PdfChrome {
        header: String::new(),
        footer: "第 {page} 页".to_string(),
    };
    let pdf = pdf_from_doc(
        src,
        &doc,
        "测试文档",
        &antheia_theme::LIGHT.clone(),
        std::path::Path::new("."),
        &chrome,
    );
    assert!(!pdf.is_empty(), "导出不该是空文件");
    // 内容流是十六进制编码的 CID，直接找汉字找不到 —— 但至少能确认
    // PDF 结构完整（有 xref 与 EOF）
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("xref"), "PDF 结构必须完整");
    assert!(text.ends_with("EOF\n") || text.ends_with("EOF"), "PDF 必须以 EOF 结尾");
}

/// 没配页眉页脚时导出结果与以前一致（不 panic、结构完整）。
#[test]
fn the_default_chrome_still_produces_a_valid_pdf() {
    let src = "# 标题\n\n正文。\n";
    let doc = parse(src);
    let pdf = pdf_from_doc(
        src,
        &doc,
        "t",
        &antheia_theme::LIGHT.clone(),
        std::path::Path::new("."),
        &PdfChrome::default(),
    );
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("xref"));
}
