//! 公式块整体排成一个公式。

use super::*;
use antheia_markdown::{parse, BlockKind};

fn math_block_lines(src: &str) -> Vec<LinePlan> {
    let doc = parse(src);
    let math_blocks: Vec<usize> = doc
        .blocks
        .iter()
        .enumerate()
        .filter(|(_, b)| matches!(b.kind, BlockKind::MathBlock))
        .map(|(i, _)| i)
        .collect();
    assert!(!math_blocks.is_empty(), "样例里应有 MathBlock");
    let params = LayoutParams::default();
    let layout = layout_document(src, &doc, &params, None, false);
    layout
        .lines
        .iter()
        .filter(|l| math_blocks.contains(&l.block_index))
        .cloned()
        .collect()
}

/// **多行公式整块只渲染一次**，且内容行不带任何文字。
///
/// 用户报的原话：「这种多行公式，现在不显示了」。根因是 MathBlock 走
/// `is_literal` 分支，内容行只被推成普通等宽文字 —— app 层找公式的
/// 判据是「run 带 `style.math`」，于是一块公式从来没被渲染过。
///
/// 为什么不能「每行都标 math」：物理行一条条排，每行各标一次会让
/// 一块三行公式被渲染成三个独立图片（`\frac` 的分子分母被切开、
/// `\sum` 的上下限丢掉）。公式必须整块交给 ratex。
#[test]
fn a_multiline_math_block_is_laid_out_as_one_formula() {
    let src = r"前

$$
f_{2}(x) = \sum_{i=1}^{n} \frac{x^i}{i!}
$$

后
";
    let lines = math_block_lines(src);
    assert!(lines.len() >= 3, "公式块至少 3 个物理行（含两个 $$），实际 {}", lines.len());

    // 第一个内容行：整块公式都在这一个 run 里
    let first_content = lines
        .iter()
        .find(|l| !l.text.is_empty())
        .expect("必须有一个内容行承载公式");
    let math_runs: Vec<_> = first_content
        .runs
        .iter()
        .filter(|r| r.style.math)
        .collect();
    assert_eq!(math_runs.len(), 1, "整块公式应恰好是一个 math run");
    assert!(
        first_content.text.contains(r"\sum") && first_content.text.contains(r"\frac"),
        r"公式内容必须完整（含 \sum 和 \frac），实际 {:?}",
        first_content.text
    );
    assert!(
        first_content.text.contains('!'),
        "结尾的 i! 不能被截掉，实际 {:?}",
        first_content.text
    );

    // 其余内容行必须是空的（不能各自再渲染一次）
    let with_math: Vec<_> = lines
        .iter()
        .filter(|l| l.runs.iter().any(|r| r.style.math))
        .collect();
    assert_eq!(
        with_math.len(),
        1,
        "只有一行能带 math 样式，否则一块公式会被渲染成多张图"
    );
}

/// 单行写法 `$$ ... $$` 同样要出公式。
#[test]
fn a_single_line_math_block_also_carries_the_formula() {
    let src = "$$\nE = mc^2\n$$\n";
    let lines = math_block_lines(src);
    let with_math: Vec<_> = lines
        .iter()
        .filter(|l| l.runs.iter().any(|r| r.style.math))
        .collect();
    assert_eq!(with_math.len(), 1, "应恰好一行带公式");
    assert!(with_math[0].text.contains("mc^2"));
}
