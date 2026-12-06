//! 编辑后选区吸附到字符边界的单元测试。

use super::*;
use antheia_layout::LayoutParams;

fn doc(text: &str) -> Document {
    Document::new(text, LayoutParams::default())
}

/// **回归（严重）**：`Ctrl+A` 全选之后按退格必须删掉整篇。
///
/// 踩过的坑：`backspace()` 先把选区塌成 `caret(head)` 再删 ——
/// 于是「全选删除」变成「删掉最后一个字符」，用户看到的是
/// 「全选之后删不掉」。
#[test]
fn select_all_is_not_collapsed_before_deleting() {
    let mut d = doc("hello **world**");
    d.set_selection_raw(Selection {
        anchor: 0,
        head: d.len(),
    });
    let sel = snap_for_edit(&d);
    assert!(!sel.is_empty(), "全选不能被塌成光标");
    assert_eq!(sel.range(), 0..d.len());
    // 用这个选区去删，整篇必须清空
    d.set_selection_raw(sel);
    assert!(d.delete_backward());
    assert_eq!(d.text(), "");
}

/// 空选区（光标）不能被变成选区，位置也不能丢。
#[test]
fn an_empty_selection_stays_a_caret() {
    let mut d = doc("hello world");
    d.set_selection_raw(Selection::caret(6));
    let sel = snap_for_edit(&d);
    assert!(sel.is_empty(), "光标还是光标");
    assert_eq!(sel.head, 6);
}

/// 反向选区（anchor > head）不能被「规范化」掉方向。
#[test]
fn a_reversed_selection_keeps_its_direction() {
    let mut d = doc("hello world");
    d.set_selection_raw(Selection { anchor: 9, head: 3 });
    let sel = snap_for_edit(&d);
    assert_eq!(sel.anchor, 9);
    assert_eq!(sel.head, 3);
    assert_eq!(sel.range(), 3..9);
}

/// **marker 隐藏时**，落在标记内部的偏移必须被拉出来。
///
/// 光标所在的那个块标记是显示的（`gaps` 为空），所以这个场景只在
/// 「光标在别的块」时出现 —— 也正因为如此，它才是最难发现的一类错位。
///
/// 拉向**标记之后**（`g.src.end`）而不是之前：光标停在标记前时按
/// 回车会把 `**` 剖开（上一行少了闭合标记，渲染时星号凭空出现），
/// 用户会描述成「换行把最后一个字带走了」。详见
/// `LinePlan::snap_out_of_gaps` 的注释。
#[test]
fn hidden_markers_are_snapped_out() {
    let mut d = doc("**bold**\n\nplain\n");
    // 光标放到第二段 → 第一段的标记隐藏，`gaps` 才有内容
    d.set_selection_raw(Selection::caret(d.len() - 2));
    let line = d.line_of(1).expect("第一段");
    assert!(!line.gaps.is_empty(), "非激活块的标记应当是隐藏的");
    let g = line.gaps[0].clone();
    let inside = g.src.start + 1; // 落在 `**` 内部
    assert!(line.is_marker(inside), "前提：{inside} 确实在标记里");
    assert_eq!(
        d.snap_offset(inside),
        g.src.end,
        "必须被拉到 marker **之后**（内容侧）"
    );
}
