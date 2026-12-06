//! 代码块与 run：围栏隐藏、代码行源码区间、run 覆盖全文；末尾空引用行的归属与缩进。

use super::*;

// ══════════════════════════════════════ 代码块 ══════════════════════════════

#[test]
fn fenced_code_lines_have_real_source_ranges() {
    // 围栏行也要有真实 src —— 用户经常去改 ```rust 里的语言名
    let src = "```rust\nfn main() {}\n```\n";
    let doc = antheia_markdown::parse(src);
    let lay = layout_document(src, &doc, &params(), None, false);
    // 4 = 三个围栏行 + 末尾空行
    assert_eq!(lay.lines.len(), 4, "got {}", lay.lines.len());
    for l in &lay.lines {
        assert!(src.get(l.src.clone()).is_some(), "bad range {:?}", l.src);
    }
    assert!(
        lay.lines[1].text.contains("fn main"),
        "got {:?}",
        lay.lines[1].text
    );
    // 围栏行未激活时是空的
    assert_eq!(lay.lines[0].text, "");
    assert_eq!(lay.lines[2].text, "");
}

#[test]
fn code_block_lines_keep_their_exact_content() {
    let src = "```\n  缩进保留\n\ttab 保留\n```\n";
    let doc = antheia_markdown::parse(src);
    let lay = layout_document(src, &doc, &params(), None, false);
    assert_eq!(lay.lines[1].text, "  缩进保留");
    assert_eq!(lay.lines[2].text, "\ttab 保留");
}

#[test]
fn code_line_text_matches_its_source_slice() {
    // 不变量：字面量行的 text 必须逐字节等于 src 的对应切片
    let src = "```py\nif x:\n    pass\n```\n";
    let doc = antheia_markdown::parse(src);
    let lay = layout_document(src, &doc, &params(), None, false);
    for l in &lay.lines {
        if l.text.is_empty() {
            continue;
        }
        assert_eq!(
            &src[l.src.start..l.src.end],
            l.text,
            "mismatch at {:?}",
            l.src
        );
    }
}

// ══════════════════════════════════════ runs 不变量 ══════════════════════════════

#[test]
fn runs_always_cover_the_whole_text() {
    // gpui 那边少一段不会报错，只会安静地少画几个字节 —— 必须在自测里堵住
    for src in [
        "# 标题\n",
        "普通\n",
        "- **粗** 项\n",
        "> `code` 引用\n",
        "a [l](u) b ~~s~~ c\n",
        "![img](p.png)\n",
        "中文**加粗**中文*斜体*中文\n",
        "\n",
        "   \n",
        "**\n",
        "*\n",
        "~~\n",
        "`\n",
        "$$\n",
    ] {
        let doc = antheia_markdown::parse(src);
        let lay = layout_document(src, &doc, &params(), None, false);
        for l in &lay.lines {
            let covered: usize = l.runs.iter().map(|r| r.len).sum();
            assert_eq!(covered, l.text.len(), "src={:?} runs={:?}", src, l.runs);
        }
    }
}

#[test]
fn no_empty_runs_are_emitted() {
    // 空 run 会让 gpui 的 shape 走一遍无意义的循环
    let src = "- **a** b\n";
    let doc = antheia_markdown::parse(src);
    let lay = layout_document(src, &doc, &params(), None, false);
    for l in &lay.lines {
        for r in &l.runs {
            assert!(r.len > 0, "empty run in {:?}", l.runs);
        }
    }
}

/// 代码围栏在 WYSIWYG 里必须隐藏（否则屏幕上冒出 ```rust）。
///
/// 曾经怀疑过围栏没隐藏、其实不是：那一行是空的，块底色还在，
/// 于是顶部多出一条空白色带，看着像没藏住。真正的判据是
/// 「隐藏的行整行都是 gap」。
#[test]
fn code_fences_are_hidden_and_marked_as_hidden() {
    let text = "para\n\n```rust\nfn main() {}\n```\n\ntail\n";
    let p = LayoutParams::default();
    let blocks = antheia_markdown::parse(text);
    let lay = layout_document(text, &blocks, &p, None, false);

    let fences: Vec<&LinePlan> = lay
        .lines
        .iter()
        .filter(|l| {
            l.gaps
                .iter()
                .any(|g| g.src.start == l.src.start && g.src.end == l.src.end)
        })
        .collect();
    assert_eq!(fences.len(), 2, "两行围栏都应被整行 gap 掉");
    for f in &fences {
        assert!(f.text.is_empty(), "围栏行不应有可见文字: {:?}", f.text);
        assert!(
            f.gaps
                .iter()
                .any(|g| g.src.start == f.src.start && g.src.end == f.src.end),
            "整行都应是 gap，绘制层才能判定它被隐藏"
        );
    }
    assert!(
        fences[0]
            .decorations
            .contains(&Decoration::CodeLanguage("rust".into()))
    );
    assert!(
        !fences[1]
            .decorations
            .iter()
            .any(|d| matches!(d, Decoration::CodeLanguage(_)))
    );
    let source_mode = layout_document(text, &blocks, &p, None, true);
    assert!(source_mode.lines.iter().all(|l| {
        !l.decorations
            .iter()
            .any(|d| matches!(d, Decoration::CodeLanguage(_)))
    }));
    // 代码内容行不受影响
    let body = lay
        .lines
        .iter()
        .find(|l| l.text == "fn main() {}")
        .expect("代码行");
    assert!(body.gaps.is_empty(), "代码内容行不该有 gap");
    assert!(matches!(
        body.decorations[0],
        Decoration::BlockBackground { .. }
    ));
}

#[test]
fn mermaid_tilde_fences_are_hidden() {
    let text = "~~~mermaid\ngraph TD;\n~~~\n";
    let doc = antheia_markdown::parse(text);
    let lay = layout_document(text, &doc, &LayoutParams::default(), None, false);
    for line in [&lay.lines[0], &lay.lines[2]] {
        assert!(line.text.is_empty(), "波浪围栏不应显示: {:?}", line.text);
        assert!(line.gaps.iter().any(|gap| gap.src == line.src));
    }
}

#[test]
fn trailing_empty_quotes_keep_their_owner_and_indent() {
    for source in ["> text\n>", "> text\n> ", "> > text\n> > "] {
        let doc = antheia_markdown::parse(source);
        let layout = layout_document(source, &doc, &LayoutParams::default(), None, false);
        let line = layout.lines.last().unwrap();
        assert_eq!(line.block_index, 0, "{source}: {line:?}");
        assert!(line.indent_px > 0.0);
        assert!(line.indents.contains(&IndentMark::QuoteBar));
        assert!(line.text.is_empty());
    }
}
