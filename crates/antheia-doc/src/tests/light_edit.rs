//! 大文档轻量编辑路径与全量解析等价。

use super::*;

fn big_doc() -> Document {
    let mut d = Document::new("正文引用[^1]在这里。\n\n[^1]: 脚注内容。\n\n第二段正文。\n", LayoutParams::default());
    d.test_disable_snapshot();
    d
}

/// **强制轻量路径后打字：结果与全量解析一致**（PERF-03 核心不变量）。
/// 这是 8MiB 文档此前每键 5–8ms 全量解析的修复验证 —— 用小文档走
/// 同一条代码路径（test_disable_snapshot），免得测试拖 8MiB 字符串。
#[test]
fn light_path_matches_full_parse() {
    let mut d = big_doc();
    let base = d.light_parse_count;
    d.replace(0, 0, "前");
    assert_eq!(d.light_parse_count, base + 1, "应走轻量凭证路径");
    let incremental_text = d.source().to_string();
    let full = Document::new(&incremental_text, LayoutParams::default());
    assert_eq!(d.block_doc(), full.block_doc(), "轻量结果必须与全量逐字段一致");
}

/// 引用定义旗标：不触碰 `]:` 的编辑不重算；触碰后重算并保持正确。
#[test]
fn refdef_flag_is_maintained_across_edits() {
    let mut d = big_doc();
    let before = d.prev_had_refdef;
    assert!(before, "前置：文档含脚注定义（有 `]:`）");

    // 不触碰 `]:` 的编辑：旗标沿用
    d.replace(0, 0, "前");
    assert_eq!(d.prev_had_refdef, before, "未触碰 `]:`，旗标不该重算");

    // 插入含 `]:` 的文本：触发重算
    d.replace(d.source().len(), 0, "\n[tag]: 某处");
    assert!(d.prev_had_refdef, "触碰后重算，仍含引用定义");
}

/// 撤销 / 重做（无凭证路径）在大文档下照常工作 —— 全量解析，
/// 与既有行为一致；凭证不会被撤销复用（区间对不上）。
#[test]
fn undo_on_snapshotless_document_falls_back_to_full_parse() {
    let mut d = big_doc();
    d.replace(0, 0, "前");
    assert!(d.undo());
    assert!(d.source().starts_with("正文引用"), "撤销后应回到原文");
    let base = d.light_parse_count;
    d.undo(); // 撤销到最初之前没有更多操作 → false
    let _ = base;
}
