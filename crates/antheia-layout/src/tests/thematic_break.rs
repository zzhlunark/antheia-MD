//! 分隔线两种写法都画横线，激活时也画。

use super::*;

/// `---` 与 `***` 都是分隔线，都要有横线装饰。
/// 以前 `line_is_hidden` 把装饰一起跳掉了，分隔线根本不显示。
#[test]
fn both_thematic_break_forms_get_the_rule() {
    for src in ["a\n\n---\n\nb\n", "a\n\n***\n\nb\n", "a\n\n___\n\nb\n"] {
        let lay = layout_document(
            src,
            &antheia_markdown::parse(src),
            &LayoutParams::default(),
            None,
            false,
        );
        let rules = lay
            .lines
            .iter()
            .filter(|l| l.decorations.contains(&Decoration::HorizontalRule))
            .count();
        assert_eq!(rules, 1, "{src:?} 应有 1 条横线，实际 {rules}");
        // 分隔线本身不显示文字
        let br = lay
            .lines
            .iter()
            .find(|l| l.decorations.contains(&Decoration::HorizontalRule))
            .unwrap();
        assert!(
            br.text.is_empty(),
            "{src:?} 分隔线不应有可见文字，实际 {:?}",
            br.text
        );
    }
}

/// 激活块里的分隔线也要有横线（marker 可见时同样如此）
#[test]
fn rule_present_even_when_the_block_is_active() {
    let src = "---\n";
    let lay = layout_document(
        src,
        &antheia_markdown::parse(src),
        &LayoutParams::default(),
        Some(0),
        false,
    );
    assert!(
        lay.lines[0]
            .decorations
            .contains(&Decoration::HorizontalRule),
        "激活块里的分隔线也要画"
    );
}
