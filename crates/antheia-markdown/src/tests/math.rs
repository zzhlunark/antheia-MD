//! 公式块与行内公式的解析。

use super::*;

/// `$$...$$` 必须成为 MathBlock —— 以前它是 Paragraph，
/// 于是 `$$` 原样显示在屏幕上。
#[test]
fn display_math_becomes_a_math_block() {
    let src = "before\n\n$$\nE = mc^2\n$$\n\nafter\n";
    let d = parse(src);
    let math: Vec<_> = d
        .blocks
        .iter()
        .filter(|b| matches!(b.kind, BlockKind::MathBlock))
        .collect();
    assert_eq!(
        math.len(),
        1,
        "应恰好有一个数学块，实际 {:?}",
        d.blocks.iter().map(|b| &b.kind).collect::<Vec<_>>()
    );
    assert!(
        math[0].literal.contains("E = mc^2"),
        "公式内容应进 literal，实际 {:?}",
        math[0].literal
    );
    // 定界符不该留在 literal 里
    assert!(
        !math[0].literal.contains("$$"),
        "literal 里不该还有 $$，实际 {:?}",
        math[0].literal
    );
}

/// 公式里混了普通文本时**不要**升级 —— 否则普通内容会被吞进 literal
#[test]
fn math_mixed_with_text_stays_a_paragraph() {
    for src in ["文字 $$x$$ 还有文字\n", "文字 $$x$$\n"] {
        let d = parse(src);
        let para = d
            .blocks
            .iter()
            .find(|b| matches!(b.kind, BlockKind::Paragraph))
            .expect("混排不该升级成数学块");
        assert!(
            para.inlines
                .iter()
                .any(|span| src[span.src.clone()].contains("文字")),
            "公式前的正文不能丢"
        );
    }
}

/// 行内公式仍然是行内的，且去掉 `$`
#[test]
fn inline_math_keeps_the_dollars_out_of_the_text() {
    let src = "值 $a^2+b^2$ 结束\n";
    let d = parse(src);
    let para = d
        .blocks
        .iter()
        .find(|b| !b.inlines.is_empty())
        .expect("应有段落");
    let text: String = para.inlines.iter().map(|s| &src[s.src.clone()]).collect();
    assert!(!text.contains('$'), "行内公式的 $ 应被去掉，实际 {text:?}");
    assert!(para.inlines.iter().any(|s| s.style.math), "应带 math 样式");
}
