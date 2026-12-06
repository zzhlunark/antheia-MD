//! HTML 粘贴转换的单元测试。

use super::*;

/// 普通段落与标题。
#[test]
fn headings_and_paragraphs() {
    let md = to_markdown("<h2>标题</h2><p>正文。</p>").unwrap();
    assert_eq!(md, "## 标题\n\n正文。");
}

/// 行内强调。
#[test]
fn inline_emphasis() {
    let md = to_markdown("<p><strong>粗</strong>和<em>斜</em></p>").unwrap();
    assert_eq!(md, "**粗**和*斜*");
}

/// 链接与图片。
#[test]
fn links_and_images() {
    let md = to_markdown(r#"<p><a href="https://a.com">点我</a></p>"#).unwrap();
    assert_eq!(md, "[点我](https://a.com)");
    let md = to_markdown(r#"<img src="x.png" alt="图">"#).unwrap();
    assert_eq!(md, "![图](x.png)");
}

/// 无序列表。
#[test]
fn unordered_list() {
    let md = to_markdown("<ul><li>甲</li><li>乙</li></ul>").unwrap();
    assert_eq!(md, "- 甲\n\n- 乙");
}

/// 表格。
#[test]
fn table() {
    let md = to_markdown(
        "<table><tr><th>列 A</th><th>列 B</th></tr>\
         <tr><td>1</td><td>2</td></tr></table>",
    )
    .unwrap();
    assert!(md.contains("| 列 A | 列 B |"), "实际:\n{md}");
    assert!(md.contains("| --- | --- |"), "要有分隔行，实际:\n{md}");
    assert!(md.contains("| 1 | 2 |"), "实际:\n{md}");
}

/// 代码块：语言从 `class="language-x"` 取。
#[test]
fn code_block_with_language() {
    let md = to_markdown(
        r#"<pre><code class="language-rust">let a = 1;
let b = 2;</code></pre>"#,
    )
    .unwrap();
    assert!(md.starts_with("```rust"), "实际:\n{md}");
    assert!(md.contains("let a = 1;"), "实际:\n{md}");
    assert!(md.trim_end().ends_with("```"), "围栏要闭合，实际:\n{md}");
}

/// HTML 实体要解码。
#[test]
fn entities_are_decoded() {
    let md = to_markdown("<p>a &amp; b</p>").unwrap();
    assert_eq!(md, "a & b");
}

/// `<script>` 整段丢弃，不留痕迹。
#[test]
fn scripts_are_dropped() {
    let md = to_markdown("<p>前</p><script>alert(1)</script><p>后</p>").unwrap();
    assert!(!md.contains("alert"), "脚本内容不能进正文:\n{md}");
    assert!(md.contains("前") && md.contains("后"));
}

/// 纯文本不会被误判。
#[test]
fn plain_text_is_not_html() {
    assert_eq!(to_markdown("就是普通文字"), None);
    assert_eq!(to_markdown("a < b 且 c > d"), None);
}

/// 单个未知标签不算 HTML —— 粘代码片段时不能被改写。
#[test]
fn a_lone_unknown_tag_is_not_converted() {
    assert_eq!(to_markdown("<T>"), None);
    assert_eq!(to_markdown("<Foo/>"), None);
    assert_eq!(looks_like_html("<T>"), false);
}

/// 只有 `<script>` 的内容转出来是空，也不该替换。
#[test]
fn converting_to_nothing_returns_none() {
    assert_eq!(to_markdown("<script>x</script>"), None);
}

/// 未知标签脱掉、文字保留。
#[test]
fn unknown_tags_are_stripped_but_text_kept() {
    let md = to_markdown("<p>正文<custom-thing>重点</custom-thing></p>").unwrap();
    assert!(md.contains("正文"), "实际:\n{md}");
    assert!(md.contains("重点"), "实际:\n{md}");
    assert!(!md.contains("custom-thing"), "标签要脱掉:\n{md}");
}
