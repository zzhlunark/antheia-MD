//! 编辑视图 / 源码视图的标记显示切换。

use super::*;

/// 编辑视图：**只有光标所在的那个块**露出标记（Typora 的行为）
#[test]
fn edit_view_shows_markers_only_for_the_active_block() {
    let src = "# 一\n\n# 二\n";
    let mut d = Document::new(src, LayoutParams::default());
    d.set_selection_raw(Selection::caret(1)); // 在第一个块里
    let a = d
        .layout()
        .lines
        .iter()
        .find(|l| l.text.contains('一'))
        .unwrap();
    let b = d
        .layout()
        .lines
        .iter()
        .find(|l| l.text.contains('二'))
        .unwrap();
    assert_eq!(a.text, "# 一", "激活块要显示标记");
    assert_eq!(b.text, "二", "非激活块要隐藏标记");
}

/// 源码视图：**全部**块都显示标记
#[test]
fn source_view_shows_every_marker() {
    let text = "# 一\n\n# 二\n\n- 甲\n\n- 乙\n";
    let mut d = Document::with_markers(text, LayoutParams::default(), true);
    d.set_selection_raw(Selection::caret(1));
    for needle in ['一', '二', '甲', '乙'] {
        let l = d
            .layout()
            .lines
            .iter()
            .find(|l| l.text.contains(needle))
            .unwrap_or_else(|| panic!("找不到 {needle}"));
        assert!(
            l.text.starts_with('#') || l.text.starts_with("- "),
            "源码视图下 {needle:?} 那行应带标记，实际 {:?}",
            l.text
        );
    }
}

/// 源码视图下**即使光标移动**，非激活块的标记也要在。
///
/// 这条是我修「光标行无条件露标记」时**引入又修掉**的回归：
/// 三个路径里有一处写成「非光标行一律 `Hidden`」，忘了 `show_all_markers`
/// 时 `unit_mode` 可能还是 `Hidden`（那个单元压根不在 active 块里），
/// 于是光标一移动，源码视图里的 `#`、`-` 就成片消失。
#[test]
fn source_view_keeps_markers_after_the_caret_moves() {
    let text = "# 一\n\n# 二\n\n- 甲\n\n- 乙\n";
    let mut d = Document::with_markers(text, LayoutParams::default(), true);
    // 从末尾开始，逐级往上移动 —— 每一帧都要是源码视图
    for at in [d.len(), text.find('乙').unwrap(), text.find('二').unwrap(), 1] {
        d.set_selection_raw(Selection::caret(at));
        d.rebuild_markers();
        for needle in ['一', '二', '甲', '乙'] {
            let l = d
                .layout()
                .lines
                .iter()
                .find(|l| l.text.contains(needle))
                .unwrap_or_else(|| panic!("找不到 {needle}"));
            assert!(
                l.text.starts_with('#') || l.text.starts_with("- "),
                "at={at} 源码视图下 {needle:?} 那行应带标记，实际 {:?}",
                l.text
            );
        }
    }
}

/// 切换是**双向**的：切回编辑视图要立刻把标记藏回去
#[test]
fn toggling_back_hides_markers_again() {
    let src = "# 一\n\n# 二\n";
    let mut d = Document::new(src, LayoutParams::default());
    d.set_selection_raw(Selection::caret(1));
    d.set_show_all_markers(true);
    assert_eq!(
        d.layout()
            .lines
            .iter()
            .find(|l| l.text.contains('二'))
            .unwrap()
            .text,
        "# 二"
    );
    d.set_show_all_markers(false);
    assert_eq!(
        d.layout()
            .lines
            .iter()
            .find(|l| l.text.contains('二'))
            .unwrap()
            .text,
        "二",
        "切回编辑视图后非激活块必须重新隐藏标记"
    );
}

/// 行数不变 —— 切视图不该影响光标能停的地方
#[test]
fn toggling_keeps_line_count() {
    let src = "# 一\n\n- 甲\n\n> 乙\n";
    let mut d = Document::new(src, LayoutParams::default());
    let before = d.layout().lines.len();
    d.set_show_all_markers(true);
    assert_eq!(d.layout().lines.len(), before);
}

/// 围栏行在源码视图下也要显示
#[test]
fn source_view_shows_code_fences() {
    let text = "para\n\n```rust\nfn f() {}\n```\n";
    let mut d = Document::with_markers(text, LayoutParams::default(), true);
    d.set_selection_raw(Selection::caret(1)); // 光标在段落，代码块未激活
    let fence = d
        .layout()
        .lines
        .iter()
        .find(|l| l.src.start == 6)
        .expect("围栏行");
    assert!(
        fence.text.contains("```"),
        "源码视图下围栏要显示，实际 {:?}",
        fence.text
    );
}
