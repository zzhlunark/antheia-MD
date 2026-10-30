//! **Markdown 语法覆盖审计**（用户要求：检查是否完整支持 MD 与衍生格式）。
//!
//! 每条用例走完整链路：源码 → 解析 → 排版 → 检查可见文字与样式。
//! 判据是**用户能看到的**：标记被隐藏、内容带正确样式。只测解析层
//! 不够 —— 这次修的两个 bug（`$$` 公式、`==高亮==`）解析层都是对的，
//! 断点全在排版层。

use antheia_layout::{layout_document, LayoutParams, LinePlan};
use antheia_markdown::parse;

fn layout(src: &str) -> Vec<LinePlan> {
    let doc = parse(src);
    layout_document(src, &doc, &LayoutParams::default(), None, false)
        .lines
        .clone()
}

fn visible_text(src: &str) -> String {
    layout(src).iter().map(|l| l.text.as_str()).collect()
}

/// 断言：源码里的 `marker` 不出现在可见文字里（标记被隐藏）。
fn assert_hidden(src: &str, marker: &str, what: &str) {
    let text = visible_text(src);
    assert!(
        !text.contains(marker),
        "{what}：标记 {marker:?} 不该出现在可见文字里，实际 {text:?}"
    );
}

// ═══════════════════════════════════════════════════════════════
//  CommonMark 基础
// ═══════════════════════════════════════════════════════════════

#[test]
fn headings_hide_their_hashes() {
    for n in 1..=6 {
        let src = format!("{} 标题\n", "#".repeat(n));
        assert_hidden(&src, "#", &format!("{n} 级标题"));
        assert!(visible_text(&src).contains("标题"));
    }
}

#[test]
fn bold_italic_strike_hide_their_markers() {
    assert_hidden("**粗**\n", "**", "粗体");
    assert_hidden("*斜*\n", "*", "斜体");
    assert_hidden("~~删~~\n", "~~", "删除线");
    assert_hidden("***粗斜***\n", "***", "粗斜体");
    assert!(visible_text("**粗**\n").contains("粗"));
}

#[test]
fn inline_code_hides_backticks() {
    assert_hidden("前 `code` 后\n", "`", "行内代码");
    assert!(visible_text("前 `code` 后\n").contains("code"));
}

#[test]
fn fenced_code_keeps_content_and_hides_fences() {
    let src = "```rust\nfn main() {}\n```\n";
    assert_hidden(src, "```", "围栏代码块");
    assert!(visible_text(src).contains("fn main"));
}

#[test]
fn lists_hide_their_bullets() {
    assert_hidden("- 甲\n- 乙\n", "-", "无序列表");
    assert!(visible_text("- 甲\n").contains("甲"));
}

#[test]
fn ordered_lists_show_numbers_but_hide_the_source_marker() {
    let text = visible_text("1. 甲\n2. 乙\n");
    assert!(text.contains("甲"), "内容要在");
    // 有序列表的编号是**派生**的（渲染成 1. 2.），源码里的 "1. " 不该原样出现
    assert!(!text.contains("1. "), "源码标记不该原样显示，实际 {text:?}");
}

#[test]
fn task_lists_render_checkboxes() {
    let text = visible_text("- [ ] 未完成\n- [x] 已完成\n");
    assert!(text.contains("未完成") && text.contains("已完成"));
    assert!(!text.contains("[ ]"), "复选框标记不该原样显示，实际 {text:?}");
    assert!(!text.contains("[x]"), "[x] 不该原样显示，实际 {text:?}");
}

#[test]
fn block_quotes_hide_their_arrows() {
    assert_hidden("> 引用\n", ">", "引用");
    assert!(visible_text("> 引用\n").contains("引用"));
}

#[test]
fn thematic_break_becomes_a_rule() {
    let src = "甲\n\n---\n\n乙\n";
    let lines = layout(src);
    let has_rule = lines.iter().any(|l| {
        l.decorations
            .iter()
            .any(|d| matches!(d, antheia_layout::Decoration::HorizontalRule))
    });
    assert!(has_rule, "--- 应渲染成分隔线，而不是三个减号");
}

#[test]
fn links_hide_brackets_and_keep_text() {
    assert_hidden("[文字](https://x.com)\n", "](", "行内链接");
    assert!(visible_text("[文字](https://x.com)\n").contains("文字"));
}

#[test]
fn images_hide_their_markup() {
    let text = visible_text("![alt](pic.png)\n");
    assert!(!text.contains("!["), "图片标记不该显示，实际 {text:?}");
}

// ═══════════════════════════════════════════════════════════════
//  GFM 扩展
// ═══════════════════════════════════════════════════════════════

#[test]
fn tables_render_as_cells_not_pipes() {
    let src = "| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n";
    let lines = layout(src);
    let cell_rows: Vec<_> = lines.iter().filter(|l| l.table.is_some()).collect();
    assert!(cell_rows.len() >= 2, "表格应至少渲染出两行");
    let text: String = lines.iter().map(|l| l.text.as_str()).collect();
    assert!(!text.contains("---"), "分隔行不该显示成 ---，实际 {text:?}");
    assert!(text.contains('甲'));
}

#[test]
fn footnotes_render_superscript() {
    let src = "正文[^1]\n\n[^1]: 脚注内容\n";
    let text = visible_text(src);
    assert!(!text.contains("[^1]"), "脚注标记不该原样显示，实际 {text:?}");
    assert!(text.contains("脚注内容"), "脚注定义的内容要能看到");
}

/// GFM 上标/下标要求**两侧有空白或边界**（与 GitHub 一致）：
/// `词 ^上标^ 词` 识别，`x^2^` 不识别 —— 那是 GFM 规范，不是缺陷。
/// 这条测试钉住「能识别的写法标记会被隐藏」，避免以后误把标记留在屏上。
#[test]
fn superscript_and_subscript_work() {
    assert_hidden("词 ^上标^ 词\n", "^", "上标");
    assert!(visible_text("词 ^上标^ 词\n").contains("上标"));

    assert_hidden("H ~2~ O\n", "~", "下标");
    assert!(visible_text("H ~2~ O\n").contains('2'));

    // 紧贴写法**不该**被识别（GFM 规范），标记原样保留是正确的
    let tight = visible_text("x^2^\n");
    assert!(
        tight.contains("x^2^"),
        "紧贴的 ^2^ 按 GFM 规范不识别，应原样保留，实际 {tight:?}"
    );
}

// ═══════════════════════════════════════════════════════════════
//  Typora / Obsidian 衍生
// ═══════════════════════════════════════════════════════════════

/// **`==高亮==`**（Typora 1.6 / Obsidian）。
///
/// 这是用户报的第二个 bug：工具栏有高亮按钮，插进去的是 `==文字==`，
/// 但屏幕上 `==` 原样显示、看不出高亮。
#[test]
fn highlight_hides_its_double_equals() {
    assert_hidden("前 ==重点== 后\n", "==", "高亮");
    let text = visible_text("前 ==重点== 后\n");
    assert!(text.contains("重点"), "高亮内容要在，实际 {text:?}");
}

#[test]
fn highlight_carries_the_style_flag() {
    let lines = layout("前 ==重点== 后\n");
    let has_style = lines
        .iter()
        .flat_map(|l| l.runs.iter())
        .any(|r| r.style.highlight);
    assert!(has_style, "排版层必须有 run 带 highlight 样式");
}

/// **`$$...$$` 块级公式**（用户报的第一个 bug）。
#[test]
fn display_math_renders_as_a_formula() {
    let src = "前\n\n$$\nf_{2}(x) = \\sum_{i=1}^{n} \\frac{x^i}{i!}\n$$\n\n后\n";
    let lines = layout(src);
    let math_runs: Vec<_> = lines
        .iter()
        .flat_map(|l| l.runs.iter())
        .filter(|r| r.style.math)
        .collect();
    assert_eq!(math_runs.len(), 1, "整块公式应恰好是一个 math run");
    let text: String = lines
        .iter()
        .filter(|l| l.runs.iter().any(|r| r.style.math))
        .map(|l| l.text.as_str())
        .collect();
    assert!(text.contains("\\sum"), "公式内容要完整，实际 {text:?}");
    assert!(
        !text.contains("$$"),
        "$$ 围栏不该出现在可见文字里，实际 {text:?}"
    );
}

#[test]
fn inline_math_hides_dollar_signs() {
    assert_hidden("前 $x^2$ 后\n", "$", "行内公式");
}

#[test]
fn mermaid_fences_are_recognized() {
    let src = "```mermaid\ngraph TD;\nA-->B;\n```\n";
    let doc = parse(src);
    let is_mermaid = doc
        .blocks
        .iter()
        .any(|b| matches!(b.kind, antheia_markdown::BlockKind::Mermaid));
    assert!(is_mermaid, "```mermaid 应识别成 Mermaid 块");
}

#[test]
fn toc_placeholder_is_recognized() {
    let doc = parse("[toc]\n");
    let is_toc = doc
        .blocks
        .iter()
        .any(|b| matches!(b.kind, antheia_markdown::BlockKind::Toc));
    assert!(is_toc, "[toc] 应识别成目录块");
}

#[test]
fn front_matter_is_separated_from_the_body() {
    let src = "---\ntitle: 测试\n---\n\n正文\n";
    let doc = parse(src);
    let has_fm = doc
        .blocks
        .iter()
        .any(|b| matches!(b.kind, antheia_markdown::BlockKind::FrontMatter));
    assert!(has_fm, "YAML front matter 应单独成块");
    let text = visible_text(src);
    assert!(text.contains("正文"));
}

#[test]
fn callouts_are_recognized() {
    let src = "> [!NOTE]\n> 提示内容\n";
    let doc = parse(src);
    let has_callout = doc.blocks.iter().any(|b| {
        b.callout.is_some() || b.children.iter().any(|c| c.callout.is_some())
    });
    assert!(has_callout, "[!NOTE] 应识别成提示块");
}

// ═══════════════════════════════════════════════════════════════
//  组合场景
// ═══════════════════════════════════════════════════════════════

/// 一条文档里混着全部语法，不能互相干扰、不能 panic。
#[test]
fn a_document_using_every_syntax_renders_cleanly() {
    let src = concat!(
        "---\n",
        "title: 全语法\n",
        "---\n",
        "\n",
        "# 标题\n\n",
        "**粗** *斜* ~~删~~ `代码` ==高亮== $x^2$ x^2^ H~2~O\n\n",
        "> 引用\n",
        "> [!TIP]\n",
        "> 提示\n\n",
        "- 甲\n- [ ] 任务\n- [x] 完成\n\n",
        "1. 一\n2. 二\n\n",
        "```rust\nfn main() {}\n```\n\n",
        "```mermaid\ngraph TD;\nA-->B;\n```\n\n",
        "$$\nE = mc^2\n$$\n\n",
        "| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n\n",
        "[链接](https://x.com) ![图](p.png)\n\n",
        "脚注[^a]\n\n",
        "[^a]: 内容\n\n",
        "[toc]\n\n",
        "---\n\n",
        "结尾。\n",
    );
    let lines = layout(src);
    assert!(!lines.is_empty(), "必须排出内容");
    let text: String = lines.iter().map(|l| l.text.as_str()).collect();
    for marker in ["**", "~~", "==", "$$"] {
        assert!(
            !text.contains(marker),
            "组合文档里 {marker:?} 不该原样显示，实际 {text:?}"
        );
    }
    assert!(text.contains("结尾"));
}

/// 调试：`$$` 块紧跟 Mermaid 时还能不能出公式。
#[test]
fn math_after_mermaid_still_renders() {
    let src = "```mermaid\ngraph TD;\nA-->B;\n```\n\n$$\nE = mc^2\n$$\n\n结尾。\n";
    let lines = layout(src);
    let text: String = lines.iter().map(|l| l.text.as_str()).collect();
    let math_count = lines
        .iter()
        .flat_map(|l| l.runs.iter())
        .filter(|r| r.style.math)
        .count();
    assert_eq!(math_count, 1, "应有一个 math run，实际文字 {text:?}");
    assert!(!text.contains("$$"), "$$ 不该显示，实际 {text:?}");
}

/// 二分定位：组合文档里到底是哪一块把 `$$` 挤坏了。
#[test]
fn bisect_what_breaks_display_math() {
    let variants: [(&str, &str); 4] = [
        ("仅公式", "$$\nE = mc^2\n$$\n"),
        ("前置 toc", "[toc]\n\n$$\nE = mc^2\n$$\n"),
        ("前置 front matter", "---\nt: x\n---\n\n$$\nE = mc^2\n$$\n"),
        ("前置脚注", "脚注[^a]\n\n[^a]: 内容\n\n$$\nE = mc^2\n$$\n"),
    ];
    for (label, src) in variants {
        let lines = layout(src);
        let text: String = lines.iter().map(|l| l.text.as_str()).collect();
        let math_count = lines
            .iter()
            .flat_map(|l| l.runs.iter())
            .filter(|r| r.style.math)
            .count();
        eprintln!("[{label}] math_runs={math_count} text={text:?}");
        assert_eq!(math_count, 1, "[{label}] 应有 1 个 math run，文字 {text:?}");
    }
}

/// 完整组合文档里的公式：**前面紧挨着别的块也必须出块**。
///
/// 这条是回归：早先 `in_paragraph_extra` 只在 `TagEnd::Paragraph` 里清，
/// 而标题 / 列表 / 代码块 / mermaid 的结束都不走那个分支。于是
/// `# 标题` → `$$...$$` 这条最常见的顺序会让公式退化成普通段落，
/// `$$` 原样显示。症状是「有时能显示有时不能」—— 取决于公式前一个块
/// 是不是段落。
#[test]
fn full_combo_display_math() {
    let src = concat!(
        "---\ntitle: 全语法\n---\n\n",
        "# 标题\n\n",
        "**粗** *斜* ~~删~~ `代码` ==高亮== $x^2$ x^2^ H~2~O\n\n",
        "> 引用\n> [!TIP]\n> 提示\n\n",
        "- 甲\n- [ ] 任务\n- [x] 完成\n\n",
        "1. 一\n2. 二\n\n",
        "```rust\nfn main() {}\n```\n\n",
        "```mermaid\ngraph TD;\nA-->B;\n```\n\n",
        "$$\nE = mc^2\n$$\n\n",
        "| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n\n",
        "[链接](https://x.com) ![图](p.png)\n\n",
        "脚注[^a]\n\n[^a]: 内容\n\n",
        "[toc]\n\n---\n\n结尾。\n",
    );
    let lines = layout(src);
    let text: String = lines.iter().map(|l| l.text.as_str()).collect();
    // 块级公式必须成块（行内 `$x^2$` 也会带 math 样式，用长度区分：
    // `E = mc^2` 比 `x^2` 长，而且块级公式的 run 覆盖整块 literal）
    let has_math_block = lines
        .iter()
        .flat_map(|l| l.runs.iter())
        .any(|r| r.style.math && r.len > 3);
    assert!(has_math_block, "块级公式没成块，文字 {text:?}");
    assert!(!text.contains("$$"), "$$ 不该显示，文字 {text:?}");
}
