//! 回车（拆段 / 新空行 / 文末）不得膨胀或折叠已有折行几何。

use super::*;

/// **在折行段落内部按回车，几何不能变两次。**
///
/// 这是用户报的「文字上下跳一下再回来」的现场，也是前两条测试
/// 都覆盖不到的盲区（它们分别在**别的**段落和**文末**按回车，
/// 正好绕开了「编辑点落在折行段落内部」—— 而真实用户就是在正文
/// 中间按的）。
///
/// 机制：回车把一段折行的段落劈成两段，**这两段的折行数都变了**。
/// 而折行数只有 app 层排完字才知道，文档层在编辑那一刻不可能知道 ——
/// 所以编辑帧的几何**本来就不可能完全准确**。真正要防的是它**错得
/// 离谱**：`shift_wrap_counts` 早先会把旧块的折行数搬给新块的行，
/// 凭空多算出一整行（`233.8` 对正确的 `205.8`），几何修正时就会
/// 明显上下跳一下。
///
/// 这条测试钉住「编辑帧的总视觉行数不许超过旧值 + 新增逻辑行数」：
/// 折行数最多只是暂时不准，绝不许多出来。
#[test]
fn enter_inside_a_wrapped_paragraph_does_not_inflate_the_geometry() {
    let mut d = Document::new("甲段落。\n\n一段很长的话。\n", LayoutParams::default());
    let line = d
        .layout()
        .lines
        .iter()
        .position(|l| l.text.contains("一段很长的话"))
        .expect("段落应当在");
    let base = d.single_line_height_of(line);
    // 完全按 app 层的做法上报：这一段折成了 3 个视觉行。
    // 关键是走 `set_line_metrics_batch` 而不是 `set_visual_lines` ——
    // 真实 app 就是前者。
    assert!(d.set_line_metrics_batch(&[(line, 3, base * 3.0)]));
    let lines_before = d.line_count();
    let visual_before = d.visual_lines_total();

    // 在这一段中间按回车（把它劈成两段）
    let mid = d.source().find("很长").unwrap();
    d.set_selection_raw(Selection::caret(mid));
    d.insert("\n");

    let lines_after = d.line_count();
    let visual_after = d.visual_lines_total();
    let _delta = lines_after.saturating_sub(lines_before);
    assert_eq!(
        visual_after, visual_before,
        "把一段折行段落劈成两段，总视觉行数不变（{visual_before}），\
         编辑帧不该凭空变多：得到 {visual_after}"
    );
    assert!(
        d.wrap_state_consistent(),
        "折行数向量的长度必须跟上行数"
    );
}

/// **回车造出空行（块结构变多）时，块间距也只该多一份。**
///
/// 用户报「紧挨着按回车没问题，只要空一行就有奇怪的位移」。差别就在
/// 这里：紧挨着按回车只是把一个块劈成两个（`block_gap` 数量不变），
/// 而空一行会在中间插出一个**新的空块** —— 块数从 2 变 3，`block_gap`
/// 也跟着多一份。于是「下移了多少」不再是整行高，而是「行高 + gap」。
///
/// 只要文档层算对了，行位移动画就会按这个混合量去插值，看起来就是
/// 「奇怪的位移」。所以动画层遇到结构编辑必须直接落位（`reset_line_shift_baseline`），
/// 这条测试守的是文档层这边：块间距必须严格按块数增长。
#[test]
fn enter_that_creates_a_blank_line_adds_exactly_one_block_gap() {
    let mut d = Document::new("甲段落。\n乙段落。\n", LayoutParams::default());
    let gap = d.block_gap_for_test();
    let h_before = d.total_height();
    let blocks_before = d.block_count();
    let lines_before = d.line_count();

    // 在「甲段落。」末尾按回车，造出一个空行
    let at = d.source().find('\n').unwrap();
    d.set_selection_raw(Selection::caret(at));
    d.insert("\n");

    let h_after = d.total_height();
    let expected = h_before
        + d.single_line_height_of(0)
        + gap * (d.block_count() as f32 - blocks_before as f32);
    assert!(
        d.line_count() > lines_before,
        "前置条件：回车应当多出一行"
    );
    assert!(
        (h_after - expected).abs() < 0.5,
        "空一行只该多「一行高 + 一份块间距」：{h_before:.1} → {h_after:.1}（预期 {expected:.1}，\
         gap={gap:.1}，块 {blocks_before} → {}）",
        d.block_count()
    );
}

/// 在**文末**按回车时，前面的折行数不能整体错位。
///
/// 这是上一条测试的孪生 bug：`shift_wrap_counts` 早先拿 `dirty` 当编辑点，
/// 而 `dirty` 只有增量重解析成功时才有；回车改变块结构会走全量 `parse`，
/// 于是 `dirty = None` → 编辑点被当成第 0 行 → 整份折行数**下移一行**。
/// 用户在文末按回车，全会话的折行行都错位一格再弹回来。
#[test]
fn pressing_enter_at_the_end_does_not_shift_wrap_counts() {
    let mut d = Document::new("甲段落。\n\n乙段落。\n", LayoutParams::default());
    let at_line = d
        .layout()
        .lines
        .iter()
        .position(|l| l.text.contains("乙段落"))
        .expect("乙段落应当在");
    let base = d.single_line_height_of(at_line);
    assert!(d.set_visual_lines(at_line, 3));
    let at = d.source().len();
    d.set_selection_raw(Selection::caret(at));
    d.insert("\n");

    // 「乙段落」还在原来的行号上，折行数必须还在它身上
    let idx = d
        .layout()
        .lines
        .iter()
        .position(|l| l.text.contains("乙段落"))
        .expect("乙段落应当还在");
    assert_eq!(
        idx, at_line,
        "前置条件：文末回车不该让乙段落换行（{} → {}）",
        at_line, idx
    );
    assert!(
        (d.line_height_of(idx) - base * 3.0).abs() < 0.01,
        "文末回车不该让前面的折行数错位：得到 {}（应为 {}）",
        d.line_height_of(idx),
        base * 3.0
    );
}

/// **按回车不能让别的折行段落塌成一行高。**
///
/// 插入换行后行数变了，`reindex` 早先会把整份折行数 `fill(1)` ——
/// 于是屏幕上每个折行行都塌成一行高，下一帧被折行回报顶回来。
/// 用户看到的就是「打换行会闪一下」。
///
/// 这个抖动曾经被掩盖：`set_line_metrics_batch` 把折行总高误记成
/// 「实测行高」，`reindex` 又用实测总高覆盖 `line_h`，`height_at`
/// 于是根本不看折行数。所以修掉那处误记之后，**这条测试才有意义**。
#[test]
fn pressing_enter_does_not_collapse_wrapped_lines() {
    let mut d = Document::new("甲段落。\n\n乙段落。\n\n丙段落。\n", LayoutParams::default());
    let base = d.single_line_height_of(2);
    // app 层上报：第 2 行（乙段落）折成了 3 个视觉行
    assert!(d.set_visual_lines(2, 3));
    assert!(
        (d.line_height_of(2) - base * 3.0).abs() < 0.01,
        "前置条件：折行行应当是 3 倍高"
    );

    // 在第 0 行里按回车（插入换行 → 行数 +1，编辑点在第 0 行）
    d.set_selection_raw(Selection::caret(1));
    d.insert("\n");

    // 乙段落现在整体下移一行
    let moved = d
        .layout()
        .lines
        .iter()
        .position(|l| l.text.contains("乙段落"))
        .expect("乙段落应当还在");
    assert!(
        (d.line_height_of(moved) - base * 3.0).abs() < 0.01,
        "折行数必须跟着行号平移，不能塌成一行高：得到 {}（应为 {}）",
        d.line_height_of(moved),
        base * 3.0
    );
}

/// 总高度必须把所有折行都算进去，否则滚动条范围不对
#[test]
fn total_height_accounts_for_wrapped_lines() {        let mut d = Document::new("a\nb\nc\nd\n", LayoutParams::default());
    let base = d.line_height_of(0);
    let before = d.total_height();
    d.set_visual_lines(1, 5);
    assert!(
        (d.total_height() - (before + base * 4.0)).abs() < 0.01,
        "多 4 个视觉行应该让总高多 4 倍行高: {} → {}",
        before,
        d.total_height()
    );
}

/// 改回去也要能改回来（前缀和不能越算越歪）
#[test]
fn wrapping_can_be_undone() {
    let mut d = Document::new("a\nb\nc\nd\n", LayoutParams::default());
    let orig = d.total_height();
    d.set_visual_lines(1, 4);
    assert!(d.total_height() > orig);
    d.set_visual_lines(1, 1);
    assert!(
        (d.total_height() - orig).abs() < 0.01,
        "改回 1 行后总高应回到 {}，实际 {}",
        orig,
        d.total_height()
    );
}

/// 所有行的 y 必须严格递增，不能有重叠
#[test]
fn rows_never_overlap_after_wrapping() {
    let mut d = Document::new("a\nb\nc\nd\ne\n", LayoutParams::default());
    d.set_visual_lines(0, 3);
    d.set_visual_lines(2, 2);
    for i in 1..d.layout().lines.len() {
        let prev_bottom = d.y_of_line(i - 1) + d.line_height_of(i - 1);
        assert!(
            d.y_of_line(i) >= prev_bottom - 0.01,
            "第 {i} 行 (y={:.1}) 压在了上一行底 (={:.1}) 上",
            d.y_of_line(i),
            prev_bottom
        );
    }
}
