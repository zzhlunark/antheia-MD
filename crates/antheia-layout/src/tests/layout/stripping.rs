//! 标记剔除与激活态：标题 / 强调 / 链接 / 列表 / 引用的 marker 不进可见文字。

use super::*;

// ══════════════════════════════════════ 标记剔除 ══════════════════════════════

#[test]
fn heading_hides_the_hashes() {
    let l = plan("# 标题\n");
    assert_eq!(l.text, "标题");
    assert_eq!(l.gaps.len(), 1);
    assert_eq!(&"# 标题\n"[l.gaps[0].src.clone()], "# ");
}

#[test]
fn bold_markers_are_stripped() {
    let l = plan("**粗**\n");
    assert_eq!(l.text, "粗");
    // 左右各一条 gap
    assert_eq!(l.gaps.len(), 2, "gaps={:?}", l.gaps);
    assert_eq!(l.gaps[0].src, 0..2);
    assert_eq!(l.gaps[1].src, 5..7);
}

#[test]
fn plain_text_survives_intact() {
    let l = plan("没有标记的一段话\n");
    assert_eq!(l.text, "没有标记的一段话");
    assert!(l.gaps.is_empty());
}

#[test]
fn mixed_inline_markers_all_stripped() {
    let l = plan("a **b** c *d* ~~e~~ `f`\n");
    assert_eq!(l.text, "a b c d e f");
}

#[test]
fn underscore_bold_also_stripped() {
    let l = plan("__粗__\n");
    assert_eq!(l.text, "粗");
}

#[test]
fn triple_emphasis_strips_all_six() {
    // pulldown-cmark 会同时报 bold 与 italic，标记是 `***`
    let l = plan("***x***\n");
    assert_eq!(l.text, "x", "gaps={:?}", l.gaps);
}

#[test]
fn inline_code_stripped_and_marked() {
    let l = plan("见 `x = 1` 段\n");
    assert_eq!(l.text, "见 x = 1 段");
    assert!(l.runs.iter().any(|r| r.kind == SpanKind::InlineCode));
}

#[test]
fn link_hides_brackets_and_url() {
    let l = plan("看 [文档](https://example.com/a(b)) 这里\n");
    assert_eq!(l.text, "看 文档 这里");
}

#[test]
fn link_with_title_stripped() {
    let l = plan("[x](y \"标题\")\n");
    assert_eq!(l.text, "x");
}

#[test]
fn unclosed_link_keeps_url_as_text() {
    // 用户正在输入时 `](` 常常没闭合。此时 URL 必须当普通文字显示，
    // 否则屏幕上会凭空少一段字符 —— 用户看着都觉得「我明明打了字」。
    let l = plan("[x](htt\n");
    assert!(l.text.contains("htt"), "got {:?}", l.text);
}

#[test]
fn image_alt_is_the_visible_text() {
    let l = plan("![替代文字](a.png)\n");
    assert_eq!(l.text, "替代文字");
}

#[test]
fn strikethrough_stripped() {
    let l = plan("~~删掉~~\n");
    assert_eq!(l.text, "删掉");
}

#[test]
fn list_bullet_is_not_in_the_text() {
    // bullet 若进文本流，光标就会停在圆点中间
    let l = plan("- 项目\n");
    assert_eq!(l.text, "项目");
    assert_eq!(l.indents, vec![IndentMark::Bullet]);
    assert!(l.indent_px > 0.0);
}

#[test]
fn ordered_list_marker_is_drawn_not_typed() {
    let l = plan("1. 第一\n");
    assert_eq!(l.text, "第一");
    assert!(
        l.indents
            .iter()
            .any(|i| matches!(i, IndentMark::Ordered { text } if text.starts_with('1'))),
        "got {:?}",
        l.indents
    );
}

#[test]
fn task_list_checkbox_is_drawn_not_typed() {
    let l = plan("- [x] 完成\n");
    assert_eq!(l.text, "完成");
    assert_eq!(l.indents, vec![IndentMark::Checkbox { checked: true }]);
}

#[test]
fn nested_list_indents_more_than_a_flat_one() {
    // 注意：缩进 2 格的 `- x`（不足 4 格）仍是**顶层**列表，
    // 真正嵌套要靠前一行建立父列表。所以这里用两行的文档来比。
    let p = params();
    let src = "- 外层\n  - 内层\n";
    let doc = antheia_markdown::parse(src);
    let lay = layout_document(src, &doc, &params(), None, false);
    // 3 = 两行 + 末尾换行之后那条空行（光标要能停在那儿）
    assert_eq!(lay.lines.len(), 3, "got {}", lay.lines.len());
    assert_eq!(lay.lines[0].indent_px, p.list_indent);
    assert_eq!(
        lay.lines[1].indent_px,
        p.list_indent * 2.0,
        "内层应缩进两级"
    );
    assert_eq!(lay.lines[1].text, "内层");
}

#[test]
fn quote_bar_indents_and_hides_gt() {
    let l = plan("> 引用\n");
    assert_eq!(l.text, "引用");
    assert_eq!(l.indents, vec![IndentMark::QuoteBar]);
}

#[test]
fn quote_containing_list_keeps_both_indents() {
    let l = plan("> - 项目\n");
    assert_eq!(l.text, "项目");
    assert!(
        l.indents.contains(&IndentMark::QuoteBar),
        "got {:?}",
        l.indents
    );
    assert!(
        l.indents.contains(&IndentMark::Bullet),
        "got {:?}",
        l.indents
    );
}

#[test]
fn thematic_break_renders_empty_with_a_rule() {
    let l = plan("---\n");
    assert_eq!(l.text, "");
    assert_eq!(l.decorations, vec![Decoration::HorizontalRule]);
}

// ══════════════════════════════════════ 激活态 ══════════════════════════════

#[test]
fn active_block_shows_its_markers() {
    let l = plan_active("# 标题\n");
    assert_eq!(l.text, "# 标题");
    assert!(l.gaps.is_empty(), "激活时不该有 gap");
}

#[test]
fn inactive_block_still_hides_markers_when_another_block_is_active() {
    let src = "# 一\n\n# 二\n";
    let doc = antheia_markdown::parse(src);
    let lay = layout_document(src, &doc, &params(), Some(0), false);
    assert!(lay.lines[0].text.starts_with('#'), "激活块应显示标记");
    let second = lay.lines.iter().find(|l| l.text.contains("二")).unwrap();
    assert_eq!(second.text, "二", "非激活块必须仍然隐藏标记");
}
