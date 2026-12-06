//! 表格行排版：单元格、分隔行、管道与 padding gap、坐标映射。

use super::*;

fn p() -> LayoutParams {
    LayoutParams::default()
}

const T: &str = "| 名称 | 数量 | 单价 |\n| --- | ---: | :---: |\n| 苹果 | 3 | 2.50 |\n";

/// **源码视图里表格按纯文本显示。**
///
/// 表格是唯一完全绕过 `plan.text` 的块：内容装在 `cells` 里，由渲染
/// 层按列宽重排。所以「让标记显示」对它无效 —— 早先源码视图里它照样
/// 渲染成表格，用户看到的就是「源码视图还显示渲染结果」。
#[test]
fn a_table_is_plain_text_in_the_source_view() {
    let lay = layout_document(T, &antheia_markdown::parse(T), &p(), None, true);
    let header = &lay.lines[0];
    assert!(
        header.cells.is_empty() && header.table.is_none(),
        "源码视图不该产出单元格：cells={:?} table={:?}",
        header.cells,
        header.table
    );
    assert_eq!(header.text, "| 名称 | 数量 | 单价 |", "应当原样显示竖线");
}

/// 表格行必须产出单元格，且文字是各单元格拼接（不含 `|` 与空格）
#[test]
fn table_rows_produce_cells() {
    let lay = layout_document(T, &antheia_markdown::parse(T), &p(), None, false);
    let header = lay
        .lines
        .iter()
        .find(|l| l.table.as_ref().is_some_and(|t| t.header))
        .expect("应有表头行");
    let spec = header.table.as_ref().unwrap();
    assert_eq!(header.cells.len(), 3, "表头应有 3 个单元格");
    let texts: Vec<&str> = header.cells.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts, vec!["名称", "数量", "单价"]);
    assert_eq!(header.text, "名称数量单价", "行文字就是单元格拼接");
    assert!(!spec.delimiter);
}

/// 分隔行在 WYSIWYG 里不显示，但仍要占一行给光标
#[test]
fn delimiter_row_is_hidden_but_still_present() {
    let lay = layout_document(T, &antheia_markdown::parse(T), &p(), None, false);
    let delim = lay
        .lines
        .iter()
        .find(|l| l.table.as_ref().is_some_and(|t| t.delimiter))
        .expect("分隔行不能消失，光标要能停在上面");
    assert!(delim.text.is_empty(), "分隔行不显示任何文字");
    // 表头行占 29 字节（汉字各 3 字节），分隔行从这里开始
    assert_eq!(delim.src.start, 29, "分隔行的源码区间要正确");
}

/// 单元格两侧的空格与 `|` 必须落在 gaps 里，
/// 否则光标会停到 `|` 中间，或者打字插到竖线后面
#[test]
fn pipes_and_padding_are_gaps() {
    let lay = layout_document(T, &antheia_markdown::parse(T), &p(), None, false);
    let header = lay
        .lines
        .iter()
        .find(|l| l.table.as_ref().is_some_and(|t| t.header))
        .unwrap();
    // "| 名称 | 数量 | 单价 |"
    //  0123456789...
    // "|"=0, " "=1, 名称=2..5, " "=5, "|"=6 ...
    let first = &header.cells[0];
    // 「名称」是 2 个汉字 = 6 字节，所以是 2..8
    assert_eq!(first.src, 2..8, "单元格内容区间应剥掉两侧空格");
    // 不变量：吸附之后光标**绝不能停在不显示的内容里**
    // （否则会打到一个看不见的 `|` 或空格上，光标看着像错位）
    for off in 0..=header.src.end {
        let snapped = header.snap_out_of_gaps(off);
        assert!(
            !header.is_marker(snapped),
            "偏移 {off} 吸附到 {snapped} 后仍落在隐藏内容里"
        );
    }
    // `|` 与空格确实被记成了 gap
    assert!(
        header.gaps.iter().any(|g| g.src.contains(&0)),
        "行首的 | 应是 gap"
    );
    assert!(
        header.gaps.iter().any(|g| g.src.contains(&1)),
        "竖线后的空格应是 gap"
    );
}

/// 字节映射：文本下标 ↔ 源码偏移，在表格行上也必须对得上
#[test]
fn text_index_and_src_index_agree_on_table_rows() {
    let lay = layout_document(T, &antheia_markdown::parse(T), &p(), None, false);
    let header = lay
        .lines
        .iter()
        .find(|l| l.table.as_ref().is_some_and(|t| t.header))
        .unwrap();
    for cell in &header.cells {
        for (i, _) in cell.text.char_indices() {
            let text_idx = cell.text_at + i;
            let src_off = header.src_index(text_idx);
            assert_eq!(
                header.text_index(src_off),
                text_idx,
                "表格行里 text_index/src_index 必须往返一致"
            );
        }
    }
}

/// 对齐信息要从分隔行传到每一行
#[test]
fn alignment_propagates_to_every_row() {
    let lay = layout_document(T, &antheia_markdown::parse(T), &p(), None, false);
    for l in lay.lines.iter().filter(|l| l.table.is_some()) {
        let a = &l.table.as_ref().unwrap().align;
        assert_eq!(a.len(), 3, "每行都要带 3 列对齐信息");
        assert_eq!(a[1], Align::Right, "第二列是右对齐");
        assert_eq!(a[2], Align::Center, "第三列是居中");
    }
}

/// 表格之外的行不能被误判成表格
#[test]
fn normal_lines_have_no_cells() {
    let text = "para\n\n# h\n\n- item\n";
    let lay = layout_document(text, &antheia_markdown::parse(text), &p(), None, false);
    for l in &lay.lines {
        assert!(l.cells.is_empty(), "普通行不该有单元格: {:?}", l.src);
        assert!(l.table.is_none(), "普通行不该有表格信息: {:?}", l.src);
    }
}
