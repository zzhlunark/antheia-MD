//! 活动块显示源码：公式块 / mermaid 块在光标所在时露出源码。

use super::*;

/// **激活的数学 / mermaid 块必须显示源码**（用户报「点进去之后
/// 没有任何代码」）：media 块激活时图不画（antheia-app media/ 的
/// `is_displayed`），源码文字就是唯一的可见内容 —— layout 必须把
/// 源码行生成出来，而不是整块 gap 成空块。
#[test]
fn active_math_and_mermaid_blocks_show_their_source() {
    let params = LayoutParams::default();
    let source = "$$
x^2 + y^2 = z^2
$$

```mermaid
flowchart LR
  A --> B
```
";
    let doc = antheia_markdown::parse(source);
    let kinds: Vec<_> = doc.blocks.iter().map(|b| format!("{:?}", b.kind)).collect();

    let math = layout_document(source, &doc, &params, Some(0), false);
    for (i, l) in math.lines.iter().enumerate() {
        println!(
            "[probe] line {i}: text={:?} runs={:?} gaps={:?} src={:?}",
            l.text,
            l.runs.iter().map(|r| (r.len, r.style.math)).collect::<Vec<_>>(),
            l.gaps,
            l.src
        );
    }
    let math_ok = math.lines.iter().any(|l| l.text.contains("x^2"));
    assert!(
        math_ok,
        "激活的数学块应显示 LaTeX 源码；块类型 {kinds:?}；各行 text：{:?}",
        math.lines.iter().map(|l| &l.text).collect::<Vec<_>>()
    );

    // mermaid 块的下标 = 第一个非数学块
    let mermaid_idx = doc
        .blocks
        .iter()
        .position(|b| !matches!(b.kind, BlockKind::MathBlock))
        .expect("文档里应有 mermaid 块");
    let mm = layout_document(source, &doc, &params, Some(mermaid_idx), false);
    let mm_ok = mm.lines.iter().any(|l| l.text.contains("flowchart"));
    assert!(
        mm_ok,
        "激活的 mermaid 块应显示源码；各行 text：{:?}",
        mm.lines.iter().map(|l| &l.text).collect::<Vec<_>>()
    );
}
