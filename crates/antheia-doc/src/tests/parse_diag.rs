//! 解析诊断：增量 / 全量 / 回退计数。

use super::*;

fn big_doc() -> Document {
    let mut text = String::new();
    for i in 0..4000 {
        text.push_str(&format!("第 {i} 段正文，内容若干。\n\n"));
    }
    Document::new(&text, LayoutParams::default())
}

/// 正常打字走增量：incremental 计数上涨，回退不动。
#[test]
fn typing_counts_as_incremental() {
    let mut d = big_doc();
    let before = d.parse_diag();
    d.replace(10, 10, "字");
    let after = d.parse_diag();
    assert_eq!(
        after.incremental,
        before.incremental + 1,
        "普通打字必须走增量"
    );
    assert_eq!(after.fallback_rejected, before.fallback_rejected);
    assert_eq!(after.full_no_voucher, before.full_no_voucher);
    assert!(after.hit_rate() > 0.99);
}

/// 撤销（无凭证）计为预期全量，**不算**回退。
///
/// 「全量回退」是坏消息（该查原因）；撤销走全量是设计决定。
/// 两者混在一个数里，诊断数字就没法读了。
#[test]
fn undo_counts_as_expected_full_not_fallback() {
    let mut d = big_doc();
    d.replace(10, 10, "字");
    let before = d.parse_diag();
    d.undo();
    let after = d.parse_diag();
    assert_eq!(after.full_no_voucher, before.full_no_voucher + 1);
    assert_eq!(after.fallback_rejected, before.fallback_rejected);
}

/// 命中率在「没编辑过」时是 1.0 —— 空文档没有回退可抱怨。
#[test]
fn untouched_document_reports_full_hit_rate() {
    let d = Document::new("x", LayoutParams::default());
    assert!((d.parse_diag().hit_rate() - 1.0).abs() < 1e-9);
}
