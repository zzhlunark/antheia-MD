//! 大纲：标题提取与偏移。

use super::*;

/// 大纲按文档顺序，标题文字**不含** `#`
#[test]
fn outline_lists_headings_without_markers() {
    let src = "# 一\n\n正文\n\n## 二\n\n### 三\n";
    let d = Document::new(src, LayoutParams::default());
    let items = d.outline();
    assert_eq!(
        items
            .iter()
            .map(|i| (i.level, i.title.as_str()))
            .collect::<Vec<_>>(),
        vec![(1, "一"), (2, "二"), (3, "三")]
    );
}

/// 偏移要能直接落到标题那一行 —— 大纲跳转靠它
#[test]
fn outline_offsets_point_at_the_heading() {
    let src = "para\n\n## 标题\n\ntail\n";
    let d = Document::new(src, LayoutParams::default());
    let items = d.outline();
    assert_eq!(items.len(), 1);
    let off = items[0].offset;
    assert!(
        src[off..].starts_with("## 标题"),
        "偏移 {off} 应指向标题行，实际 {:?}",
        &src[off..src.len().min(off + 8)]
    );
}

/// 没有标题时返回空，不报错
#[test]
fn outline_is_empty_without_headings() {
    let d = Document::new("只有段落\n\n和另一个\n", LayoutParams::default());
    assert!(d.outline().is_empty());
}

/// 代码块里的 `#` 不是标题，不该进大纲
#[test]
fn outline_ignores_hash_inside_code_fence() {
    let src = "# 真标题\n\n```\n# 注释\n```\n";
    let d = Document::new(src, LayoutParams::default());
    let items = d.outline();
    assert_eq!(items.len(), 1, "只应有一个标题，实际 {:?}", items);
    assert_eq!(items[0].title, "真标题");
}

/// **新旧实现对拍**：`outline()` 从「遍历排版行」改成「遍历块表」。
///
/// 两者必须给出**同一个集合**（顺序、level、offset、标题文字）。
/// 错一个，侧栏大纲就会少一项或错位，而那种偏移很难在界面上归因。
///
/// 这条测试是那次改动的安全依据：覆盖嵌套列表、代码块里的 `#`、
/// 空标题（`##` 后面什么都没有）、以及标题紧跟标题。
#[test]
fn outline_matches_the_line_scan_reference() {
    let src = "# 一\n\n正文\n\n## 二\n\n- 列表\n  # 这不是标题（在列表里）\n\n###\n\n```\n# 代码里的\n```\n\n#### 四\n\n> ## 引用里的\n";
    let d = Document::new(src, LayoutParams::default());
    let got = d.outline();

    // 参考实现 = 改动前那一版：遍历排版行
    let mut want = Vec::new();
    for line in &d.layout.lines {
        let Some(block) = d.doc.blocks.get(line.block_index) else {
            continue;
        };
        let antheia_markdown::BlockKind::Heading { level } = block.kind else {
            continue;
        };
        let raw = d.rope.byte_slice(line.src.clone()).to_string();
        let title = raw.trim_start().trim_start_matches('#').trim();
        if title.is_empty() {
            continue;
        }
        want.push(OutlineItem {
            level,
            title: title.to_string(),
            offset: line.src.start,
        });
    }

    assert_eq!(got.len(), want.len(), "标题数量不一致");
    for (i, (g, w)) in got.iter().zip(want.iter()).enumerate() {
        assert_eq!(g.level, w.level, "#{i} level");
        assert_eq!(g.title, w.title, "#{i} title");
        assert_eq!(g.offset, w.offset, "#{i} offset");
    }
}
