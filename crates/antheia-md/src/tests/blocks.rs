use super::*;

#[test]
fn blocks_come_out_in_order() {
    let doc = parse("# 标题\n\n第一段\n第二行\n\n---\n\n```rust title\nfn main() {}\n```\n");
    assert_eq!(doc.blocks.len(), 4);
    assert_eq!(doc.hashes.len(), 4);
    assert!(matches!(&doc.blocks[0], Block::Heading(1, h) if h.text == "标题"));
    // 段落里的软换行照原文换行。
    assert_eq!(paragraph(&doc.blocks[1]).text, "第一段\n第二行");
    assert_eq!(doc.blocks[2], Block::Rule(Some(0)));
    assert!(matches!(
        &doc.blocks[3],
        Block::Code { lang, text, .. } if lang == "rust" && text == "fn main() {}"
    ));
    // 标题里的软换行：中文之间不加空格，西文之间、中西文之间是空格。
    let doc = parse("一\n二\n===\n\none\ntwo\n中文\nthree\n---\n");
    assert!(matches!(&doc.blocks[0], Block::Heading(1, h) if h.text == "一二"));
    assert!(matches!(&doc.blocks[1], Block::Heading(2, h) if h.text == "one two 中文 three"));
}

#[test]
fn inline_styles_and_links_are_runs() {
    let doc = parse("a **b *c*** ~~d~~ `e` [f](https://x.dev)  \ng");
    let inline = paragraph(&doc.blocks[0]);
    assert_eq!(
        spans(inline),
        vec![
            ("a ", 0),
            ("b ", Style::STRONG),
            ("c", Style::STRONG | Style::EMPHASIS),
            (" ", 0),
            ("d", Style::STRIKE),
            (" ", 0),
            ("e", Style::CODE),
            (" ", 0),
            ("f", 0),
            ("\ng", 0),
        ]
    );
    assert_eq!(inline.links, ["https://x.dev"]);
    let link = inline
        .runs()
        .find(|(r, _)| &inline.text[r.clone()] == "f")
        .unwrap();
    assert_eq!(link.1.link, 1);
}

#[test]
fn lists_tasks_quotes_and_alerts_nest() {
    let doc = parse("- [x] 完成\n- 待办\n  1. 子项\n\n> [!NOTE]\n> 注意\n");
    let Block::List(None, items) = &doc.blocks[0] else {
        panic!("{:?}", doc.blocks[0]);
    };
    assert_eq!(items[0].task, Some(true));
    assert_eq!(paragraph(&items[0].blocks[0]).text, "完成");
    assert_eq!(items[1].task, None);
    assert!(matches!(&items[1].blocks[1], Block::List(Some(1), sub) if sub.len() == 1));
    let Block::Quote(Some(Alert::Note), inner) = &doc.blocks[1] else {
        panic!("{:?}", doc.blocks[1]);
    };
    assert_eq!(paragraph(&inner[0]).text, "注意");

    // 勾选框在原文中的位置相对顶层块的开头，嵌套列表中的勾选框同样如此。
    let text = "段落\n\n- [ ] 甲\n  - [x] 乙\n";
    let doc = parse(text);
    let Block::List(None, items) = &doc.blocks[1] else {
        panic!("{:?}", doc.blocks[1]);
    };
    let start = doc.ranges[1].start;
    assert_eq!(&text[start + items[0].task_source..][..3], "[ ]");
    let Block::List(None, sub) = &items[0].blocks[1] else {
        panic!("{:?}", items[0].blocks);
    };
    assert_eq!(&text[start + sub[0].task_source..][..3], "[x]");
}

#[test]
fn tables_keep_alignment_and_header() {
    let doc = parse("| a | b |\n|:-|-:|\n| 1 | **2** |\n");
    let Block::Table(aligns, rows, true) = &doc.blocks[0] else {
        panic!("{:?}", doc.blocks[0]);
    };
    assert_eq!(aligns, &[Align::Left, Align::Right]);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0][1].text, "b");
    assert_eq!(spans(&rows[1][1]), vec![("2", Style::STRONG)]);
}

#[test]
fn empty_table_cells_know_where_they_are() {
    // 引用中的表格：位置相对顶层块（引用）的起点。
    let text = "前\n\n> | a |  |\n> |---|---|\n> |  | b |\n";
    let doc = parse(text);
    let Block::Quote(_, blocks) = &doc.blocks[1] else {
        panic!("{:?}", doc.blocks[1]);
    };
    let Block::Table(_, rows, _) = &blocks[0] else {
        panic!("{:?}", blocks[0]);
    };
    let start = doc.ranges[1].start;
    // 空单元格位于左侧 `|` 之后一个空格处（规则同 `cells::cells`）。
    let at = |cell: &Inline| &text[start + cell.source - 2..start + cell.source];
    assert_eq!(at(&rows[0][1]), "| ");
    assert_eq!(at(&rows[1][0]), "| ");
    assert_eq!(text[start + rows[1][1].source..].chars().next(), Some('b'));
}

#[test]
fn images_sit_in_the_text() {
    let doc = parse("前 ![图 *一*](a.png) 后");
    let inline = paragraph(&doc.blocks[0]);
    assert_eq!(inline.text, format!("前 {IMAGE_MARK} 后"));
    assert_eq!(inline.images[0].url, "a.png");
    assert_eq!(inline.images[0].alt, "图 一");
}

#[test]
fn readme_html_becomes_headings_images_and_text() {
    let html = "<p align=\"center\">\n  <img src='logo.png' width=\"120\" alt=\"logo\">\n</p>\n\
                <h1 align=\"center\">Winc &amp; co</h1>\n<!-- 注释 -->\n";
    let doc = parse(html);
    let image = &paragraph(&doc.blocks[0]).images[0];
    assert_eq!(
        (image.url.as_str(), image.width),
        ("logo.png", Some(Length::Px(120)))
    );
    assert_eq!(image.alt, "logo");
    assert_eq!(paragraph(&doc.blocks[0]).align, Align::Center);
    assert!(
        matches!(&doc.blocks[1], Block::Heading(1, h) if h.text == "Winc & co" && h.align == Align::Center)
    );
    assert_eq!(doc.blocks.len(), 2);

    // `<div align="center">` 里面写的 Markdown 也居中，出了 `</div>` 就不再居中。
    let doc = parse("<div align=\"center\">\n\n# 标题\n\n</div>\n\n正文\n");
    assert!(matches!(&doc.blocks[0], Block::Heading(1, h) if h.align == Align::Center));
    assert_eq!(paragraph(&doc.blocks[1]).align, Align::None);

    // 行内的 `<br>` 换行，`<b>` 加粗。
    let doc = parse("一<br>二 <b>粗</b>");
    assert_eq!(
        spans(paragraph(&doc.blocks[0])),
        vec![("一\n二 ", 0), ("粗", Style::STRONG)]
    );
}

/// 没有地址的 `<a id>`、`<a name>` 是锚点：写在段落、标题中时记在其上，单独成块或所在段落
/// 没有文字时记到下一个段落或标题上；`<a id="…"/>` 不影响后面文字的样式。
#[test]
fn html_anchors_land_on_the_next_paragraph_or_heading() {
    let doc = parse(
        "<a name=\"Top\"></a>\n\n# 标题\n\n正文 <a id=\"mid\"/>**粗**\n\n<a id=\"x\"></a>\n\n| a |\n|---|\n| <a id=\"cell\"></a>b |\n\n尾\n",
    );
    assert!(matches!(&doc.blocks[0], Block::Heading(1, h) if h.ids == ["top"]));
    let body = paragraph(&doc.blocks[1]);
    assert_eq!(body.ids, ["mid"]);
    assert_eq!(spans(body), vec![("正文 ", 0), ("粗", Style::STRONG)]);
    // 表格前单独成块的锚点和单元格里的锚点都落到表格之后的段落上。
    assert_eq!(paragraph(&doc.blocks[3]).ids, ["x", "cell"]);
}

#[test]
fn footnotes_are_numbered_and_moved_to_the_end() {
    let doc = parse("甲[^b] 乙[^a]\n\n[^a]: A\n\n[^b]: B\n\n尾\n");
    let inline = paragraph(&doc.blocks[0]);
    assert_eq!(inline.text, "甲[1] 乙[2]");
    let n = doc.blocks.len();
    assert_eq!(paragraph(&doc.blocks[1]).text, "尾");
    assert_eq!(doc.blocks[n - 3], Block::Rule(None));
    assert!(
        matches!(&doc.blocks[n - 2], Block::Footnote(l, b) if l == "1" && paragraph(&b[0]).text == "B ↩")
    );
    assert!(matches!(&doc.blocks[n - 1], Block::Footnote(l, _) if l == "2"));
}

#[test]
fn unchanged_blocks_keep_their_hash() {
    let before = parse("# A\n\npara one\n\npara two\n");
    let after = parse("# A\n\npara one!\n\npara two\n");
    assert_eq!(before.hashes[0], after.hashes[0]);
    assert_ne!(before.hashes[1], after.hashes[1]);
    assert_eq!(before.hashes[2], after.hashes[2]);
}

#[test]
fn markdown_files_are_recognised_by_extension() {
    assert!(is_markdown(Path::new("README.md")));
    assert!(is_markdown(Path::new("a/b.MarkDown")));
    assert!(!is_markdown(Path::new("a.txt")));
}

#[test]
fn bare_urls_become_links() {
    let doc = parse(
        "见 https://x.dev/a_(b)。和 www.rust-lang.org, 还有 `https://code` 与 [t](https://t.co)\n",
    );
    let inline = paragraph(&doc.blocks[0]);
    assert_eq!(
        inline.links,
        [
            "https://t.co",
            "https://x.dev/a_(b)",
            "http://www.rust-lang.org"
        ]
    );
    // 写明的链接先记下，裸网址排在后面。
    let linked: Vec<&str> = inline
        .runs()
        .filter(|(_, s)| s.link != 0)
        .map(|(r, _)| &inline.text[r])
        .collect();
    assert_eq!(linked, ["https://x.dev/a_(b)", "www.rust-lang.org", "t"]);
    // 末尾的句号、没配对的括号不算；单词中间的不算；主机名不像样的不算。
    let doc = parse("(see https://a.io/x). foohttps://b.io www.nodot\n");
    assert_eq!(paragraph(&doc.blocks[0]).links, ["https://a.io/x"]);
}

/// 回归：自动链接对每个候选都从头扫到这一段文字的末尾，去末尾的 `)` 时每去一个都重数括号，
/// `(www.(www.…` 和一长串 `)` 都是平方级，数十 KB 的一段文字能让预览长时间无响应。
#[test]
fn autolinking_long_runs_stays_linear() {
    let nested = format!("{}x.com\n", "(www.".repeat(20_000));
    let doc = parse(&nested);
    assert_eq!(paragraph(&doc.blocks[0]).links, ["http://www.x.com"]);
    let closes = format!("www.a.com{}\n", ")".repeat(50_000));
    let doc = parse(&closes);
    assert_eq!(paragraph(&doc.blocks[0]).links, ["http://www.a.com"]);
}

#[test]
fn blocks_remember_their_source_lines() {
    let doc = parse("# A\n\npara\nmore\n\n- x\n- y\n\n脚注[^1]\n\n[^1]: 注\n\n尾\n");
    // 依次是标题、段落、列表、段落、尾，末尾是挪过去的分隔线和两条脚注。
    assert_eq!(doc.lines, [0, 2, 5, 8, 12, 13, 13]);
}

#[test]
fn html_blocks_may_start_with_chinese_text() {
    // HTML 块里 `<img>` 后面紧跟中文：按字节切会切在「简」的中间，解析线程 panic。
    let doc = parse(
        "<p align=\"center\"><img src=\"a.png\">简体中文 | <a href=\"en.md\">English</a></p>\n",
    );
    let inline = paragraph(&doc.blocks[0]);
    assert_eq!(inline.text, format!("{IMAGE_MARK}简体中文 | English"));
    assert_eq!(inline.links, ["en.md"]);
}

#[test]
fn emoji_shortcodes_become_emoji() {
    let doc = parse("完成 :tada: :+1: 时间 12:30:45 `:tada:` :nope:\n");
    assert_eq!(
        paragraph(&doc.blocks[0]).text,
        "完成 🎉 👍 时间 12:30:45 :tada: :nope:"
    );
    // 样式段跟着挪：行内代码仍是原文的 6 个字符。
    let inline = paragraph(&doc.blocks[0]);
    let code: Vec<_> = spans(inline)
        .into_iter()
        .filter(|(_, f)| *f == Style::CODE)
        .collect();
    assert_eq!(code, [(":tada:", Style::CODE)]);
}

#[test]
fn sup_sub_and_picture_come_from_html() {
    let doc = parse("H<sub>2</sub>O 和 x<sup>2</sup>\n");
    assert_eq!(
        spans(paragraph(&doc.blocks[0])),
        vec![
            ("H", 0),
            ("2", Style::SUB),
            ("O 和 x", 0),
            ("2", Style::SUP)
        ]
    );
    let doc = parse(
        "<picture>\n  <source media=\"(prefers-color-scheme: dark)\" srcset=\"dark.png\">\n  \
         <source media=\"(prefers-color-scheme: light)\" srcset=\"light.png 1x, light@2x.png 2x\">\n  \
         <img alt=\"logo\" src=\"fallback.png\">\n</picture>\n",
    );
    let image = &paragraph(&doc.blocks[0]).images[0];
    assert_eq!(image.url, "light.png");
    assert_eq!(image.dark.as_deref(), Some("dark.png"));
}

#[test]
fn front_matter_is_a_table_when_flat() {
    let doc = parse("---\ntitle: \"Hello\"\ntags: [a, b]\n---\n\n正文\n");
    let Block::Table(_, rows, _) = &doc.blocks[0] else {
        panic!("{:?}", doc.blocks[0]);
    };
    let texts = |row: &Vec<Inline>| row.iter().map(|c| c.text.clone()).collect::<Vec<_>>();
    assert_eq!(texts(&rows[0]), ["title", "tags"]);
    assert_eq!(texts(&rows[1]), ["Hello", "[a, b]"]);
    // 有嵌套的仍然是代码块。
    let doc = parse("---\nauthor:\n  name: x\n---\n");
    assert!(matches!(&doc.blocks[0], Block::Code { lang, .. } if lang == "yaml"));
}

#[test]
fn details_collapse_their_markdown() {
    let doc = parse(
        "<details open>\n<summary>点开看 <b>更多</b></summary>\n\n- 一\n- 二\n\n</details>\n\n<details><summary>x</summary>\n\n正文\n</details>\n\n尾\n",
    );
    let Block::Details {
        open,
        summary,
        blocks,
    } = &doc.blocks[0]
    else {
        panic!("{:?}", doc.blocks[0]);
    };
    assert!(*open);
    assert_eq!(summary.text, "点开看 更多");
    assert!(matches!(&blocks[0], Block::List(None, items) if items.len() == 2));
    assert!(matches!(&doc.blocks[1], Block::Details { open: false, .. }));
    assert_eq!(paragraph(&doc.blocks[2]).text, "尾");
    assert_eq!(doc.lines.len(), 3);
}

#[test]
fn footnotes_link_both_ways() {
    let doc = parse("正文[^a]。\n\n[^a]: 说明\n");
    let body = paragraph(&doc.blocks[0]);
    assert_eq!(body.text, "正文[1]。");
    assert_eq!(body.links, ["#fn-1"]);
    let Block::Footnote(number, blocks) = &doc.blocks[2] else {
        panic!("{:?}", doc.blocks);
    };
    assert_eq!(number, "1");
    let note = paragraph(&blocks[0]);
    assert_eq!(note.text, "说明 ↩");
    assert_eq!(note.links, ["#fnref-1"]);
    // 悬停在编号上时提示的文字：不带跳回正文的 ↩。
    assert_eq!(doc.footnote_text("1").as_deref(), Some("说明"));
    assert_eq!(doc.footnote_text("2"), None);
}

#[test]
fn html_tables_lists_and_pre_become_blocks() {
    let doc = parse(
        "<table>\n<tr><th>名字</th><th align=\"right\">数量</th></tr>\n<tr><td>苹果</td><td>3</td></tr>\n<tr><td>梨\n<td><b>5</b></td>\n</table>\n\n<ul>\n<li>一</li>\n<li>二\n<ol start=\"3\"><li>三</li></ol>\n</li>\n</ul>\n\n<blockquote>引用</blockquote>\n<hr>\n<pre lang=\"x\"><code class=\"language-rust\">fn a() {\n    1 &lt; 2\n}\n</code></pre>\n\n尾\n",
    );
    let Block::Table(aligns, rows, true) = &doc.blocks[0] else {
        panic!("{:?}", doc.blocks[0]);
    };
    assert_eq!(aligns, &[Align::None, Align::Right]);
    let texts: Vec<Vec<&str>> = rows
        .iter()
        .map(|r| r.iter().map(|c| c.text.as_str()).collect())
        .collect();
    assert_eq!(texts, [["名字", "数量"], ["苹果", "3"], ["梨", "5"]]);
    let Block::List(None, items) = &doc.blocks[1] else {
        panic!("{:?}", doc.blocks[1]);
    };
    assert_eq!(items.len(), 2);
    assert_eq!(paragraph(&items[1].blocks[0]).text, "二");
    assert!(matches!(&items[1].blocks[1], Block::List(Some(3), inner) if inner.len() == 1));
    assert!(matches!(&doc.blocks[2], Block::Quote(None, b) if paragraph(&b[0]).text == "引用"));
    assert_eq!(doc.blocks[3], Block::Rule(None));
    assert!(matches!(
        &doc.blocks[4],
        Block::Code { lang, text, .. } if lang == "rust" && text == "fn a() {\n    1 < 2\n}"
    ));
    assert_eq!(paragraph(&doc.blocks[5]).text, "尾");
    // 没有 `<th>` 的表格没有表头；单元格里空一行写的 Markdown 接在单元格里。
    let doc = parse("<table><tr><td>\n\n**粗**\n\n</td><td>b</td></tr></table>\n");
    let Block::Table(_, rows, false) = &doc.blocks[0] else {
        panic!("{:?}", doc.blocks);
    };
    assert_eq!(rows[0][0].text, "粗");
    assert_eq!(doc.blocks.len(), 1);
}

#[test]
fn html_images_keep_percent_widths() {
    let doc = parse(
        "<p align=\"center\">\n  <img src=\"a.png\" width=\"49.45%\" />\n  <img src=\"b.png\" width=\"120px\" />\n  <img src=\"c.png\" width=\"x\" />\n</p>\n\n<u>下</u> <mark>亮</mark> <small>小</small>\n",
    );
    let inline = paragraph(&doc.blocks[0]);
    assert_eq!(inline.align, Align::Center);
    let widths: Vec<_> = inline.images.iter().map(|i| i.width).collect();
    assert_eq!(
        widths,
        [Some(Length::Percent(4945)), Some(Length::Px(120)), None]
    );
    let styles = spans(paragraph(&doc.blocks[1]));
    assert!(styles.contains(&("下", Style::UNDERLINE)));
    assert!(styles.contains(&("亮", Style::MARK)));
    assert!(styles.contains(&("小", Style::SMALL)));
}


#[test]
fn backslash_escapes_collapse_like_commonmark() {
    let md = crate::parse(r"\\ \` \* \_ { } \[ \] ( ) \# + - . ! \| \>");
    let crate::Block::Paragraph(inline) = &md.blocks[0] else { panic!("{:?}", md.blocks) };
    assert_eq!(inline.text, r"\ ` * _ { } [ ] ( ) # + - . ! | >");
}

#[test]
fn pandoc_attributes_are_hidden() {
    let md = crate::parse("[邮件](mailto:a@b.c){.uri} 与 `<b>`{=html}粗`</b>`{=html}字");
    let crate::Block::Paragraph(inline) = &md.blocks[0] else { panic!("{:?}", md.blocks) };
    assert_eq!(inline.text, "邮件 与 粗字");
    let bold: String = inline.runs().filter(|(_, s)| s.has(crate::Style::STRONG)).map(|(r, _)| inline.text[r].to_owned()).collect();
    assert_eq!(bold, "粗");
}

#[test]
fn pandoc_escaped_alert_is_an_alert() {
    let md = crate::parse("> \\[!NOTE\\] 这是提示块。");
    assert!(matches!(md.blocks[0], crate::Block::Quote(Some(crate::Alert::Note), _)), "{:?}", md.blocks);
}

#[test]
fn cjk_punctuation_bold() {
    let md = crate::parse("**粗体：**说明，\\*\\*不是\\*\\*，`**代码**`");
    let crate::Block::Paragraph(inline) = &md.blocks[0] else { panic!() };
    assert_eq!(inline.text, "粗体：说明，**不是**，**代码**");
    let bold: String = inline.runs().filter(|(_, s)| s.has(crate::Style::STRONG)).map(|(r, _)| inline.text[r].to_owned()).collect();
    assert_eq!(bold, "粗体：");
}

#[test]
fn lowercase_alert_marker() {
    let md = crate::parse("> [!tip] 小写也算\n");
    assert!(matches!(&md.blocks[0], crate::Block::Quote(Some(crate::Alert::Tip), _)), "{:?}", md.blocks);
}
