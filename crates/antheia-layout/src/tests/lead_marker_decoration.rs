//! 行首标记：光标行露源码、其余行画装饰，标题数字不误判为列表。

use super::*;

fn p() -> LayoutParams {
    LayoutParams::default()
}

/// 嵌套标记（`> - x`）在光标行上：两个标记都露源码，且都不画装饰。
///
/// 这是最容易出错的一格 —— 循环里每一个标记各自决定露不露，
/// 若只处理了第一个，屏幕上就是「`>` 露着 + 圆点还在」的重叠。
#[test]
fn nested_markers_all_become_source_on_the_caret_line() {
    let src = "> - 引用列表\n";
    let lay = layout_document(src, &antheia_markdown::parse(src), &p(), Some(0), false);
    let l = &lay.lines[0];
    assert_eq!(l.text, "> - 引用列表", "两个标记都该露源码");
    assert!(l.indents.is_empty(), "都露源码了就不该再画装饰：{:?}", l.indents);
}

/// 非光标行上：标记都收起来，装饰都在。
#[test]
fn nested_markers_all_become_decorations_off_the_caret_line() {
    let src = "> - 甲\n> - 乙\n";
    let lay = layout_document(src, &antheia_markdown::parse(src), &p(), None, false);
    let l = &lay.lines[0];
    assert_eq!(l.text, "甲", "非光标行只有内容");
    assert!(l.indents.contains(&IndentMark::QuoteBar), "引用竖线要在");
    assert!(l.indents.contains(&IndentMark::Bullet), "圆点要在：{:?}", l.indents);
}

/// 有序列表的序号装饰只在非光标行，光标行露 `1.` 源码。
#[test]
fn ordered_list_shows_number_source_on_the_caret_line() {
    let src = "1. 甲\n2. 乙\n";
    let doc = antheia_markdown::parse(src);
    let on = layout_document(src, &doc, &p(), Some(0), false);
    assert_eq!(on.lines[0].text, "1. 甲");
    assert!(on.lines[0].indents.is_empty(), "不该再画 `1.` 装饰");

    let off = layout_document(src, &doc, &p(), None, false);
    assert_eq!(off.lines[0].text, "甲");
    assert!(
        matches!(off.lines[0].indents.first(), Some(IndentMark::Ordered { .. })),
        "非光标行要有序号装饰：{:?}",
        off.lines[0].indents
    );
}

/// **标题正文里以序号开头的文字不能被当成列表标记。**
///
/// `## 7. 类似这种结构` 是极常见的写法（手写章节编号）。早先行首
/// 标记是一个 `loop`，剥掉 `## ` 之后还会接着剥 `7. `，于是：
///
/// ```text
/// 源码 `## 7. abc`（9 字节）→ 显示 `## 7. 7. abc`（12 字节）
/// ```
///
/// 多出来的 3 个字节是 `IndentMark::Ordered` **插入**的编号，源码里
/// 没有对应位置。`LinePlan::text_index` 只能删、不能插，行尾那 3 个
/// 字符就永远映射不出来 —— 用户报的「`## 7.` 这种结构最后一个字选
/// 不中」正是这个。
///
/// 判据：`text.len()` 必须和 `task` 无关地等于 `src.len()` 减去被
/// 隐藏的字节数。这里直接钉住「显示出来的文字里只有一个编号」。
#[test]
fn a_heading_starting_with_a_number_is_not_a_list() {
    let src = "## 7. abc\n";
    let doc = antheia_markdown::parse(src);

    // 标记藏起来时，显示的就该是标题正文，只藏掉 `## `
    let off = layout_document_with_caret(src, &doc, &p(), None, false, None);
    assert_eq!(off.lines[0].text, "7. abc", "只该藏掉 `## `");
    assert!(
        !off.lines[0]
            .indents
            .iter()
            .any(|m| matches!(m, IndentMark::Ordered { .. })),
        "标题正文里的 `7.` 不是列表项，不该画编号：{:?}",
        off.lines[0].indents
    );

    // 标记露源码时也一样，`7.` 只出现一次
    let on = layout_document(src, &doc, &p(), Some(0), false);
    assert_eq!(on.lines[0].text, "## 7. abc", "不该重复出第二个 `7.`");
}

/// 标题显示出来的文字长度必须与源码区间对得上 —— 这是选区/光标
/// 能映射到位的前提。
#[test]
fn heading_text_never_exceeds_its_source_range() {
    for src in [
        "## 7. abc\n",
        "## 7. 类似这种结构的话\n",
        "### 12. 第三节\n",
        "# 1. 一级\n",
    ] {
        let doc = antheia_markdown::parse(src);
        for caret in [Some(0), Some(3), None] {
            let lay = layout_document(src, &doc, &p(), caret, false);
            let l = &lay.lines[0];
            let visible: usize = l.src.len() - l.gaps.iter().map(|g| g.src.len()).sum::<usize>();
            assert_eq!(
                l.text.len(),
                visible,
                "光标 {caret:?} 时文字长度对不上：src={:?} text={:?} gaps={:?}",
                l.src,
                l.text,
                l.gaps
            );
        }
    }
}
