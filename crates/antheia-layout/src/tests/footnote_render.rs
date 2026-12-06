//! 脚注引用只显示编号，光标处露出标记。

use super::*;

/// 正文里的 `[^1]`：光标不在该行时，`[^` 与 `]` 必须藏起来，
/// 只留 `1`。这是脚注在屏幕上的最终形态。
#[test]
fn the_reference_shows_only_the_number() {
    // ⚠️ 必须带 `[^1]: ...` 定义块：pulldown 只在文档里能配对上时
    // 才把 `[^1]` 认成脚注引用，否则它只是一串普通 Text ——
    // 第一条探测忘了这一点，白查了半个钟头。
    let source = "正文有一个脚注[^1]在这里。\n\n[^1]: 这是脚注内容。\n";
    let doc = antheia_markdown::parse(source);
    let layout = layout_document(source, &doc, &LayoutParams::default(), None, false);
    let joined: String = layout.lines.iter().map(|l| l.text.as_str()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
    assert_eq!(joined, "正文有一个脚注1在这里。\n这是脚注内容。", "实际「{joined}」");
    // 藏起来的区间要记在 gaps 里（光标定位靠它）
    assert!(
        layout
            .lines
            .iter()
            .flat_map(|l| l.gaps.iter())
            .count()
            >= 2,
        "两侧标记要各记一条 gap"
    );
}

/// 光标就在脚注那一行时，标记要露出来（否则没法编辑）。
/// 这是本项目「光标在才露」的一致行为。
#[test]
fn the_caret_reveals_the_markers() {
    let source = "脚注[^1]处。\n\n[^1]: 内容。\n";
    let doc = antheia_markdown::parse(source);
    // ⚠️ `layout_document` 的第四个参数是 **active_block**（块下标），
    // 不是光标偏移。「光标在才露」在本项目里表达为「这个块是不是
    // 正在编辑的块」——光标所在的块就是 active_block。
    let active = doc.blocks.iter().position(|b| !b.inlines.is_empty());
    let layout = layout_document(source, &doc, &LayoutParams::default(), active, false);
    let joined: String = layout.lines.iter().map(|l| l.text.as_str()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
    assert_eq!(joined, "脚注[^1]处。\n内容。", "实际「{joined}」");
}

/// `]` 只能被脚注样式吃掉。独立的一个 `]` 不能少字。
#[test]
fn a_lone_bracket_is_not_swallowed() {
    let source = "数组元素 a[0] 和 b[^1]。\n\n[^1]: 内容。\n";
    let doc = antheia_markdown::parse(source);
    let layout = layout_document(source, &doc, &LayoutParams::default(), None, false);
    let joined: String = layout.lines.iter().map(|l| l.text.as_str()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
    assert_eq!(joined, "数组元素 a[0] 和 b1。\n内容。", "实际「{joined}」");
}
