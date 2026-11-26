//! HTML 导出：提示块 / 表格 / 任务、行内格式、嵌套列表、base64 与 data URI 图片。

use super::*;

#[test]
fn html_exports_callouts_tables_and_tasks() {
    let src =
        "> [!NOTE] 自定义标题\n> 正文一\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n- [x] 完成\n- [ ] 待办\n";
    let doc = parse(src);
    let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), std::path::Path::new("."));
    assert!(html.contains("callout-note"), "{html}");
    assert!(html.contains("自定义标题"), "{html}");
    // 标题不能在正文里再重复出现一次
    assert_eq!(html.matches("自定义标题").count(), 1, "{html}");
    assert!(html.contains("<table>"), "{html}");
    assert!(html.contains("checked"), "{html}");
}

#[test]
fn html_exports_inline_formatting_and_links() {
    let src = "**粗** *斜* ~~删~~ `码` [链](https://e.com) $a^2$\n";
    let doc = parse(src);
    let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), std::path::Path::new("."));
    assert!(html.contains("<strong>"), "{html}");
    assert!(html.contains("<em>"), "{html}");
    assert!(html.contains("<del>"), "{html}");
    assert!(html.contains("<code>"), "{html}");
    assert!(html.contains("href=\"https://e.com\""), "{html}");
    // 公式要么出 SVG，要么退回文本 —— 不能丢
    assert!(html.contains("inline-math") || html.contains("a^2"), "{html}");
}

#[test]
fn html_nested_list_nests_lists() {
    let src = "- a\n  - b\n- c\n";
    let doc = parse(src);
    let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), std::path::Path::new("."));
    assert!(html.contains("<ul><li>"), "{html}");
    assert!(html.matches("</ul>").count() >= 2, "{html}");
}

// ── base64 / data URI ────────────────────────────────

#[test]
fn base64_matches_the_rfc4648_test_vectors() {
    // RFC 4648 §10 的官方测试向量 —— 自己写的实现必须过这些
    assert_eq!(base64(b""), "");
    assert_eq!(base64(b"f"), "Zg==");
    assert_eq!(base64(b"fo"), "Zm8=");
    assert_eq!(base64(b"foo"), "Zm9v");
    assert_eq!(base64(b"foob"), "Zm9vYg==");
    assert_eq!(base64(b"fooba"), "Zm9vYmE=");
    assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    // 覆盖到 +/ 两个字符（不止字母数字）
    assert_eq!(base64(&[0xFB, 0xFF, 0xBF]), "+/+/");
    assert_eq!(base64(&[0x00, 0x00, 0x00]), "AAAA");
}

#[test]
fn data_uri_uses_the_right_mime_and_rejects_non_images() {
    assert!(data_uri("a.png", b"x").unwrap().starts_with("data:image/png;base64,"));
    // 后缀大小写不敏感
    assert!(data_uri("A.JPEG", b"x").unwrap().starts_with("data:image/jpeg;base64,"));
    assert!(data_uri("a.svg", b"x").unwrap().starts_with("data:image/svg+xml;base64,"));
    // 非图片不内嵌（几 MB 的 PDF 变 data URI 没意义）
    assert!(data_uri("a.pdf", b"x").is_none());
    assert!(data_uri("noext", b"x").is_none());
}

#[test]
fn html_embeds_local_images_as_data_uris() {
    let dir = std::env::temp_dir().join(format!("antheia-htmlimg-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    write_test_png(&dir, "p.png", 8, 8);

    let src = "![说明](p.png)\n";
    let doc = parse(src);
    let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), &dir);
    // ① 必须内嵌成 data URI —— 这样 .html 单独发出去图也不会裂
    assert!(
        html.contains("src=\"data:image/png;base64,"),
        "本地图片应内嵌为 data URI"
    );
    // ② 不该再有指向磁盘的相对路径
    assert!(!html.contains("src=\"p.png\""), "不该保留相对路径");
    // ③ alt 要留着
    assert!(html.contains("alt=\"说明\""), "{html}");

    // ④ 远程图片保持原样（那些地址本来就可用，且不需要读盘）
    let src2 = "![远端](https://e.com/a.png)\n";
    let doc2 = parse(src2);
    let html2 = html_from_doc(&doc2, src2, "t", &antheia_theme::LIGHT.clone(), &dir);
    assert!(html2.contains("src=\"https://e.com/a.png\""), "远程地址应原样保留");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn html_falls_back_to_the_original_path_when_the_image_is_missing() {
    let dir = std::env::temp_dir().join(format!("antheia-htmlmiss-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "![没](gone.png)\n";
    let doc = parse(src);
    let html = html_from_doc(&doc, src, "t", &antheia_theme::LIGHT.clone(), &dir);
    // 读不到就退回原路径（HTML 可能正好写在文档旁边，相对路径还是对的）
    assert!(html.contains("src=\"gone.png\""), "应退回原路径而不是丢掉：{html}");
    let _ = std::fs::remove_dir_all(&dir);
}
