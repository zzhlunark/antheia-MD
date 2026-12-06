use super::*;

/// 第 `block` 个顶层块的行内文字 `inline` 中，`shown` 第一次出现处在原文中的字节偏移。
fn source_of(doc: &Markdown, block: usize, inline: &Inline, shown: &str) -> usize {
    let at = inline.text.find(shown).expect("文字中没有");
    doc.ranges[block].start + inline.source_of(at).expect("没有对照")
}

#[test]
fn inline_text_maps_back_to_the_source() {
    let cases = [
        // 跳过样式标记、链接地址和转义；中文之间的软换行不生成空格，其后的文字仍能对应到原文。
        ("# 标题\n\n第一段 **粗体** 文字", 1, "文字"),
        ("第一段\n第二行", 0, "第二行"),
        ("> 引用\n> 第二行", 0, "第二行"),
        ("[链接](https://example.com/a) 之后", 0, "之后"),
        ("a\\*b* 星号之后", 0, "星号之后"),
        ("前 :tada: 后", 0, "后"),
        ("`code` 与 $x^2$ 之后", 0, "之后"),
        ("前面\n\n- 一\n- 二\n  续行", 1, "续行"),
    ];
    for (text, block, shown) in cases {
        let doc = parse(text);
        let inline = match &doc.blocks[block] {
            Block::Paragraph(inline) | Block::Heading(_, inline) => inline,
            Block::Quote(_, blocks) => paragraph(&blocks[0]),
            Block::List(_, items) => paragraph(items.last().unwrap().blocks.last().unwrap()),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            source_of(&doc, block, inline, shown),
            text.find(shown).unwrap(),
            "{text}"
        );
    }
}

#[test]
fn code_lines_map_back_to_the_source() {
    let text = "段落\n\n> ```rust\n> let a = 1;\n> let b = 2;\n> ```\n";
    let doc = parse(text);
    let Block::Quote(_, blocks) = &doc.blocks[1] else {
        panic!("{:?}", doc.blocks);
    };
    let Block::Code {
        text: code, map, ..
    } = &blocks[0]
    else {
        panic!("{blocks:?}");
    };
    let at = code.find("let b").unwrap();
    let source = doc.ranges[1].start + map.source(at).unwrap();
    assert_eq!(source, text.find("let b").unwrap());
}

#[test]
fn unchanged_list_items_keep_their_hash_when_an_earlier_item_grows() {
    // 排版缓存按行内文字的哈希取用：前面一项变长后，后面一项的哈希不变，只是原文位置挪了。
    let item = |doc: &Markdown, i: usize| match &doc.blocks[0] {
        Block::List(_, items) => paragraph(&items[i].blocks[0]).clone(),
        other => panic!("{other:?}"),
    };
    let hash = |inline: &Inline| {
        let mut hasher = DefaultHasher::new();
        inline.hash(&mut hasher);
        hasher.finish()
    };
    let (a, b) = (parse("- 一\n- 二\n"), parse("- 一一一\n- 二\n"));
    assert_eq!(hash(&item(&a, 1)), hash(&item(&b, 1)));
    assert_eq!(item(&b, 1).source, item(&a, 1).source + "一一".len());
    // 只改了列表记号：内容不变，块的哈希仍然要变，原文位置才跟得上。
    assert_ne!(parse("- 一\n").hashes, parse("*  一\n").hashes);
}

#[test]
fn block_ranges_cover_their_own_source() {
    let text = "> 引用\n\n---\n\n段落[^1]\n\n[^1]: 脚注\n";
    let doc = parse(text);
    let shown: Vec<&str> = doc
        .ranges
        .iter()
        .map(|r| text[r.clone()].trim_end())
        .collect();
    // 引用、分隔线、段落、脚注前自动加的分隔线（原文末尾的空范围）、脚注。
    assert_eq!(shown, ["> 引用", "---", "段落[^1]", "", "[^1]: 脚注"]);
}

#[test]
fn leaves_cover_each_editable_block() {
    let text = "# 标题\n\n段落一\n续行\n\n- 一\n- 二\n  - 三\n\n```\ncode\n```\n\n| a |\n|---|\n| b |\n\n---\n\n<div>\nhtml\n</div>\n";
    let doc = parse(text);
    let shown: Vec<&str> = doc
        .leaves
        .iter()
        .map(|l| text[l.range.clone()].trim_end())
        .collect();
    assert_eq!(
        shown,
        [
            "# 标题",
            "段落一\n续行",
            "一",
            "二",
            "三",
            "```\ncode\n```",
            "| a |\n|---|\n| b |",
            "---",
            "<div>\nhtml\n</div>",
        ]
    );
    assert_eq!(doc.len, text.len());
}

#[test]
fn deep_containers_are_flattened() {
    fn depth(blocks: &[Block]) -> usize {
        let inner = |b: &Block| match b {
            Block::Quote(_, blocks)
            | Block::Footnote(_, blocks)
            | Block::Details { blocks, .. } => 1 + depth(blocks),
            Block::List(_, items) => 1 + items.iter().map(|i| depth(&i.blocks)).max().unwrap_or(0),
            _ => 0,
        };
        blocks.iter().map(inner).max().unwrap_or(0)
    }
    // 回归：两万层 `>`、数百层缩进的列表、两万层 HTML 的 `<blockquote>`，在收缩容量、
    // 调整原文位置、比较和释放时使后台线程（2 MB）栈溢出。超过上限的部分不再嵌套，文字仍然保留。
    let lists: String = (0..300)
        .map(|i| format!("{}- x{i}\n", "  ".repeat(i)))
        .collect();
    for text in [
        format!("{} deep\n", ">".repeat(20_000)),
        lists,
        format!("{}\n\ndeep\n", "<blockquote>".repeat(20_000)),
    ] {
        let (depth, same) = std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(move || {
                let doc = parse(&text);
                (depth(&doc.blocks), doc.blocks.clone() == doc.blocks)
            })
            .unwrap()
            .join()
            .unwrap();
        assert!(depth <= MAX_NESTING && same, "{depth}");
    }
    let doc = parse(&format!("{} deep\n", ">".repeat(200)));
    let mut blocks = &doc.blocks;
    while let [Block::Quote(_, inner)] = blocks.as_slice() {
        blocks = inner;
    }
    assert_eq!(paragraph(&blocks[0]).text, "deep");
}

#[test]
fn toc_marker_becomes_a_nested_list_of_heading_links() {
    let md = parse("# 概述\n\n[TOC]\n\n## 安装 winc\n\n### 下载\n\n## 使用\n\n正文\n");
    let Block::List(None, items) = &md.blocks[1] else {
        panic!("[TOC] 没有换成目录：{:?}", md.blocks[1]);
    };
    // 「概述」一项，其下是「安装 winc」（含「下载」）和「使用」。
    assert_eq!(items.len(), 1);
    let link = |item: &Item| paragraph(&item.blocks[0]).links.clone();
    assert_eq!(link(&items[0]), ["#概述"]);
    let Block::List(None, children) = &items[0].blocks[1] else {
        panic!("没有子项");
    };
    assert_eq!(children.len(), 2);
    assert_eq!(link(&children[0]), ["#安装-winc"]);
    assert_eq!(link(&children[1]), ["#使用"]);
    let Block::List(None, grand) = &children[0].blocks[1] else {
        panic!("没有第三级");
    };
    assert_eq!(link(&grand[0]), ["#下载"]);

    // 没有标题时保留原文，不分大小写的 `[[toc]]` 同样识别。
    let none = parse("[TOC]\n\n正文\n");
    assert_eq!(paragraph(&none.blocks[0]).text, "[TOC]");
    let wiki = parse("# 标题\n\n[[toc]]\n");
    assert!(matches!(&wiki.blocks[1], Block::List(None, _)));
}

/// 只有记号的列表项里有一个空段落，位于记号之后，是一个叶子块：可编辑的预览中光标停在这里。
#[test]
fn empty_list_items_hold_an_empty_paragraph() {
    let source = "1. 一\n2. \n3. 三\n";
    let doc = parse(source);
    let Block::List(Some(1), items) = &doc.blocks[0] else {
        panic!("{:?}", doc.blocks[0]);
    };
    let empty = paragraph(&items[1].blocks[0]);
    assert!(empty.text.is_empty());
    let at = source.find("2. ").unwrap() + 3;
    assert_eq!(empty.source_of(0), Some(at));
    assert!(doc.leaves.iter().any(|l| l.range == (at..at) && l.prose));
    // 分隔线记下在原文中的起点。
    let doc = parse("段落\n\n1. 甲\n2. ---\n");
    let Block::List(Some(1), items) = &doc.blocks[1] else {
        panic!("{:?}", doc.blocks[1]);
    };
    assert_eq!(items[1].blocks[0], Block::Rule(Some("1. 甲\n2. ".len())));
}

#[test]
fn block_markers_need_a_space_to_take_effect() {
    // 只有记号、后面没有空格：按文字显示，不成为列表项、标题、引用。
    for text in ["-", "1.", "#", "##", ">"] {
        let doc = parse(text);
        let block = match &doc.blocks[0] {
            Block::List(_, items) => {
                assert!(items[0].bare, "{text}");
                &items[0].blocks[0]
            }
            block => block,
        };
        assert_eq!(paragraph(block).text, text);
        assert_eq!(doc.leaves[0].range, 0..text.len(), "{text}");
    }
    // 输入空格之后生效。
    assert!(matches!(&parse("- ").blocks[0], Block::List(None, items) if !items[0].bare));
    assert!(matches!(&parse("# ").blocks[0], Block::Heading(1, _)));
    assert!(matches!(&parse("> ").blocks[0], Block::Quote(..)));
    // 有内容的项不受影响。
    assert!(matches!(&parse("- 甲\n- 乙").blocks[0], Block::List(None, items) if !items[1].bare));
}

#[test]
fn a_task_box_without_text_is_already_a_task_item() {
    for (text, checked) in [("- [ ]", false), ("- [ ] ", false), ("1. [x]", true)] {
        let doc = parse(text);
        let Block::List(_, items) = &doc.blocks[0] else {
            panic!("{text}");
        };
        assert_eq!(items[0].task, Some(checked), "{text}");
        assert_eq!(items[0].task_source, text.find('[').unwrap(), "{text}");
        assert!(paragraph(&items[0].blocks[0]).text.is_empty(), "{text}");
    }
}

#[test]
fn double_equals_highlight_text() {
    let text = "前面 ==高亮== 后面";
    let doc = parse(text);
    let inline = paragraph(&doc.blocks[0]);
    // 两个 `==` 不显示，中间的文字有底色。
    assert_eq!(inline.text, "前面 高亮 后面");
    assert_eq!(
        spans(inline),
        vec![("前面 ", 0), ("高亮", Style::MARK), (" 后面", 0)]
    );
    // 去掉标记之后，文字仍对应回原文。
    assert_eq!(
        source_of(&doc, 0, inline, "后面"),
        text.find("后面").unwrap()
    );
    assert_eq!(
        source_of(&doc, 0, inline, "高亮"),
        text.find("高亮").unwrap()
    );
}

#[test]
fn highlight_needs_a_well_formed_pair() {
    // 只有一个标记、中间是空白、或者标记连成三个 `=` 时都是普通文字。
    for text in ["a ==b", "a == b ==", "a == == b", "a === b"] {
        let doc = parse(text);
        let inline = paragraph(&doc.blocks[0]);
        assert!(inline.text.contains("=="), "{text}");
        assert!(
            inline.runs().all(|(_, style)| !style.has(Style::MARK)),
            "{text}"
        );
    }
    // 相邻的两段各算一段。
    let doc = parse("==一== 和 ==二==");
    let inline = paragraph(&doc.blocks[0]);
    assert_eq!(
        spans(inline),
        vec![("一", Style::MARK), (" 和 ", 0), ("二", Style::MARK)]
    );
    // 高亮可以跨行。
    let doc = parse("==跨\n行==");
    assert_eq!(
        spans(paragraph(&doc.blocks[0])),
        vec![("跨\n行", Style::MARK)]
    );
    let doc = parse("==跨  \n行==");
    assert_eq!(
        spans(paragraph(&doc.blocks[0])),
        vec![("跨\n行", Style::MARK)]
    );
    // 标记里面可以再套别的样式。
    let doc = parse("==**粗**文==");
    assert_eq!(
        spans(paragraph(&doc.blocks[0])),
        vec![("粗", Style::MARK | Style::STRONG), ("文", Style::MARK)]
    );
}

#[test]
fn highlight_skips_code_and_escaped_marks() {
    // 行内代码里的 `==` 是文字。
    let doc = parse("`==x==`");
    let inline = paragraph(&doc.blocks[0]);
    assert_eq!(inline.text, "==x==");
    assert_eq!(spans(inline), vec![("==x==", Style::CODE)]);
    // 转义的 `\==` 是文字，不成对。
    let doc = parse("a \\==b\\==");
    let inline = paragraph(&doc.blocks[0]);
    assert_eq!(inline.text, "a ==b==");
    assert!(inline.runs().all(|(_, style)| !style.has(Style::MARK)));
    // 转义的标记不参与配对：其前后的标记仍然成对。
    let doc = parse("==a\\==b==");
    assert_eq!(
        spans(paragraph(&doc.blocks[0])),
        vec![("a==b", Style::MARK)]
    );
    // 两个反斜杠是转义的反斜杠，其后的 `==` 仍是标记。
    let doc = parse("\\\\==a==");
    assert_eq!(
        spans(paragraph(&doc.blocks[0])),
        vec![("\\", 0), ("a", Style::MARK)]
    );
}

#[test]
fn highlight_leaves_addresses_shown_as_link_text_alone() {
    // 自动识别的网址和尖括号中的网址：显示的文字就是地址，其中的 `==` 不是标记。
    for text in ["https://e.com/?q==x==y", "<https://e.com/?q==x==y>"] {
        let doc = parse(text);
        let inline = paragraph(&doc.blocks[0]);
        assert_eq!(inline.text, "https://e.com/?q==x==y", "{text}");
        assert_eq!(inline.links, ["https://e.com/?q==x==y"], "{text}");
        assert!(
            inline.runs().all(|(_, style)| !style.has(Style::MARK)),
            "{text}"
        );
    }
    // 链接文字不是地址时仍然高亮，网址之外的文字不受影响。
    let doc = parse("[==a==](https://e.com) 与 ==b== https://e.com/?q==x==y");
    let inline = paragraph(&doc.blocks[0]);
    assert_eq!(inline.text, "a 与 b https://e.com/?q==x==y");
    let marked: Vec<&str> = (inline.runs())
        .filter(|(_, style)| style.has(Style::MARK))
        .map(|(range, _)| &inline.text[range])
        .collect();
    assert_eq!(marked, ["a", "b"]);
}

#[test]
fn html_blocks_holding_only_a_line_break_are_dropped() {
    let doc = parse(
        "<details open>\n<summary>桌面</summary>\n<br>\n<p align=\"center\">\n  <img src=\"a.png\" alt=\"A\">\n</p>\n</details>\n",
    );
    let Block::Details { blocks, .. } = &doc.blocks[0] else {
        panic!("{:?}", doc.blocks[0]);
    };
    assert_eq!(blocks.len(), 1);
    assert_eq!(paragraph(&blocks[0]).images.len(), 1);
    assert!(parse("<p>\n<br>\n</p>\n").blocks.is_empty());
    assert!(parse("<div>  <br>  </div>\n").blocks.is_empty());
}

#[test]
fn headings_fold_down_to_the_next_heading_of_their_level() {
    let doc = parse("# 甲\n\n一\n\n## 乙\n\n二\n\n## 乙\n\n# 丙\n\n三[^a]\n\n[^a]: 注\n");
    let sections = doc.sections();
    let ends: Vec<_> = (sections.iter())
        .map(|s| s.as_ref().map(|s| (s.key.as_str(), s.end)))
        .collect();
    // 第二个「乙」下面没有内容；「丙」一节到脚注之前为止。
    assert_eq!(
        ends,
        [
            Some(("甲", 5)),
            None,
            Some(("乙", 4)),
            None,
            None,
            Some(("丙", 7)),
            None,
            None,
            None
        ]
    );
}

#[test]
fn image_sizes_written_by_other_editors_are_read() {
    let image = |text: &str| paragraph(&parse(text).blocks[0]).images[0].clone();
    // 替代文字末尾的 `|宽` 或 `|宽x高`。
    let a = image("![说明|300](a.png)");
    assert_eq!(
        (a.alt.as_str(), a.width, a.height),
        ("说明", Some(Length::Px(300)), None)
    );
    let b = image("![|120x80](a.png)");
    assert_eq!((b.width, b.height), (Some(Length::Px(120)), Some(80)));
    // 竖线后不是数字时保留在替代文字中。
    assert_eq!(image("![a|b](a.png)").alt, "a|b");
    // `style` 中的缩放比例和宽高优先于属性。
    let c = image("<img src=\"a.png\" style=\"zoom: 50%\">");
    assert_eq!(c.zoom, Some(50));
    let d = image("<img src=\"a.png\" width=\"100\" style=\"width: 70%; height: 40px\">");
    assert_eq!((d.width, d.height), (Some(Length::Percent(7000)), Some(40)));
    // 写明的宽高不超过上限：数值取自文档，显示时按它分配像素。
    let e = image("<img src=\"a.png\" width=\"1e9\" height=\"4000000000\">");
    assert_eq!((e.width, e.height), (Some(Length::Px(16384)), Some(16384)));
    let f = image("<img src=\"a.png\" style=\"height: 99999999999px\">");
    assert_eq!(f.height, Some(16384));
    let g = image("![|99999999x99999999](a.png)");
    assert_eq!((g.width, g.height), (Some(Length::Px(16384)), Some(16384)));
}

/// 维基链接是地址以 [`syntax::WIKI`] 开头的链接，显示 `|` 之后的文字，没有时显示名字。
#[test]
fn wikilinks_are_links_to_a_name() {
    let parsed = parse("见 [[winc]] 和 [[notes/a.csv#表|数据]]。`[[代码]]`\n");
    let inline = paragraph(&parsed.blocks[0]);
    assert_eq!(inline.text, "见 winc 和 数据。[[代码]]");
    let wiki = |name: &str| format!("{}{name}", syntax::WIKI);
    assert_eq!(inline.links, [wiki("winc"), wiki("notes/a.csv#表")]);
}

#[test]
fn extra_blank_lines_become_empty_paragraphs() {
    let text = "\n\n甲\n\n乙\n\n\n\n丙\n";
    let md = parse(text).with_blank_lines(text);
    let empty: Vec<usize> = (md.blocks.iter().zip(&md.lines))
        .filter(|(b, _)| matches!(b, Block::Paragraph(i) if i.text.is_empty()))
        .map(|(_, &l)| l)
        .collect();
    // 文首的两个空行，「乙」之后第一个空行以外的两个；文末的换行不算。
    assert_eq!(empty, [0, 1, 6, 7]);
    assert!(md.lines.is_sorted());
    assert!(md.leaves.is_sorted_by_key(|l| l.range.start));
    let slot = &md.ranges[md.lines.iter().position(|&l| l == 6).unwrap()];
    assert!(slot.is_empty() && text[slot.start..].starts_with("\n\n丙"));
    // 列表之后的空行同样计算，块之间只有一个空行时不变。
    let text = "- 甲\n\n\n乙\n\n丙\n\n";
    let md = parse(text).with_blank_lines(text);
    assert_eq!(md.blocks.len(), 5);
}


/// 0.13.4 里一串空别名的 wikilink（`[[a|]]`）会让事件数成倍爆炸，编辑器卡死。
#[test]
fn empty_wikilink_aliases_stay_linear() {
    let line = "[[a|]]".repeat(40);
    let start = std::time::Instant::now();
    let _ = crate::parse(&format!("{line}\n\n{line}"));
    assert!(start.elapsed() < std::time::Duration::from_millis(200), "{:?}", start.elapsed());
    let events = pulldown_cmark::Parser::new_ext(&line, crate::syntax::options()).count();
    assert!(events < 1000, "{events} 个事件");
}
