//! 高亮样式进入 run，`==` 标记不可见。

use super::*;
use antheia_markdown::parse;

/// **`==文字==` 的样式必须活着走到排版层。**
///
/// 用户报：工具栏有个高亮按钮，插进去的是 `==文字==`，但屏幕上
/// 看不出高亮。解析层有 `style.highlight`（见
/// `highlight_tests::marks_highlighted_text`），渲染层
/// `decorations_for` 也读它 —— 那断点只可能在中间的排版层。
#[test]
fn highlight_style_survives_into_run_specs() {
    let src = "前 ==重点== 后\n";
    let doc = parse(src);
    let params = LayoutParams::default();
    let layout = layout_document(src, &doc, &params, None, false);
    let hl_runs: Vec<_> = layout
        .lines
        .iter()
        .flat_map(|l| l.runs.iter())
        .filter(|r| r.style.highlight)
        .collect();
    assert_eq!(
        hl_runs.len(),
        1,
        "排版层必须有一条 run 带 highlight，实际 {:?}",
        layout
            .lines
            .iter()
            .flat_map(|l| l.runs.iter())
            .map(|r| (r.len, r.style.highlight))
            .collect::<Vec<_>>()
    );
}

/// 标记本身（`==`）不该留在可见文字里。
#[test]
fn highlight_markers_are_not_visible_text() {
    let src = "前 ==重点== 后\n";
    let doc = parse(src);
    let params = LayoutParams::default();
    let layout = layout_document(src, &doc, &params, None, false);
    let text: String = layout.lines.iter().map(|l| l.text.as_str()).collect();
    assert!(text.contains("重点"), "内容要在，实际 {text:?}");
    assert!(!text.contains("=="), "== 标记不该出现在可见文字里，实际 {text:?}");
}
