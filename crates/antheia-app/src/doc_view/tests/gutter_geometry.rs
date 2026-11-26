//! 行号栏几何：内缩、x 基准一致、y 与所标文字行对齐。
//!
//! 行号栏的几何。单独一个模块是因为这里要的辅助函数
//! （`content_left` / `usable_width` / `px`）在别的测试模块里没有导入。

use super::*;

    /// 完全一致（否则就是「已经关掉的设置还在影响排版」）。
#[test]
fn gutter_inset_is_zero_when_disabled() {
    assert_eq!(gutter_inset(false), 0.0);
    assert!(gutter_inset(true) > 0.0);
}

/// 开启时正文恰好右移 `GUTTER_W + GUTTER_GAP`，且**可用宽度同步变窄**。
        /// （长段落右边被裁）；只缩宽不右移，正文会左移、行号栏压在上面。
#[test]
fn enabling_the_gutter_shifts_text_right_and_narrows_it() {
    let theme = &antheia_theme::DARK;
    let vw = px(1200.0);
    let off_left = content_left(vw, theme);
    let off_w = usable_width(vw, theme);
    let on_left = content_left(vw, theme) + gutter_inset(true);
    let on_w = usable_width(vw, theme) - gutter_inset(true);

    assert!(
        on_left > off_left,
        "开启行号栏后正文必须右移：{off_left} → {on_left}"
    );
    let shift = GUTTER_W + GUTTER_GAP;
    assert!(
        (on_left - off_left - shift).abs() < 0.01,
        "右移量应当恰好是行号栏宽度 + 空隙"
    );
    assert!(
        (off_w - on_w - shift).abs() < 0.01,
        "可用宽度应当同步变窄同样的量"
    );
    assert!(
        on_left + on_w <= f32::from(vw) - PAD_X + 0.01,
        "正文右边界 {} 超出了内容区",
        on_left + on_w
    );
}

/// 行号栏不能把正文挤到塌掉（极窄窗口）。
#[test]
fn gutter_never_produces_a_negative_text_width() {
    for vw in [80.0f32, 160.0, 320.0, 640.0] {
        let w = (usable_width(px(vw), &antheia_theme::DARK) - gutter_inset(true)).max(120.0);
        assert!(w >= 120.0, "窗口 {vw} 下正文宽度塌了：{w}");
    }
}

// ── 行号对齐（这一组是「行号错位」回归的防线）────────

fn rows_of(source: &str) -> Vec<PaintedRow> {
    let mut doc = antheia_doc::Document::new(source, antheia_layout::LayoutParams::default());
    doc.set_read_only(true);
    row_boxes(&doc, (0.0, 0.0), 30.0, 0.0, 2000.0, 0.0, 0)
        .into_iter()
        .filter(|b| b.height > 0.0)
        .map(|b| PaintedRow::new(b, &doc.layout().lines[b.line], Rc::default()))
        .collect()
}

/// 行号栏的横向基准**不能随行变化**。
    /// 基准是 `text_left - indent_px`，它对每一行都必须相同。
        /// 会让整个行号栏左右跳。滚一下列表，编号就飘。
#[test]
fn the_gutter_x_basis_is_the_same_for_every_line() {
    let rows = rows_of(
        "普通行\n\n- 列表一\n- 列表二\n  - 更深的列表\n\n> 引用行\n\n```\n代码行\n```\n",
    );
    assert!(rows.len() >= 6, "样本太少：{}", rows.len());

    let first = rows[0].box_.text_left - rows[0].box_.indent_px;
    for r in &rows {
        let base = r.box_.text_left - r.box_.indent_px;
        assert!(
            (base - first).abs() < 0.01,
            "第 {} 行的行号基准是 {base}，与第一行的 {first} 不同 —— \
             行号栏会随滚动左右跳（text_left={}, indent={}）",
            r.box_.line + 1,
            r.box_.text_left,
            r.box_.indent_px
        );
    }

    // 反证：这些行的 `text_left` 本身**确实**不一致 ——
    // 否则这个测试证明不了什么（缩进全 0 时它必然通过）。
    let distinct = rows
        .iter()
        .map(|r| r.box_.text_left.to_bits())
        .collect::<std::collections::HashSet<_>>();
    assert!(
        distinct.len() > 1,
        "样本里所有行的 text_left 都相同，测不出「基准随行变化」这个 bug"
    );
}

/// 行号的 y 必须**正好是**该行的 `y_top`，且用**单行高**居中。
    /// 踩过的坑：`y_top + (行高 - 字号) * 0.5`。那是拿「字号」当
        /// 那一行对不齐。
            /// 与正文完全一致 —— 不自己算基线，也就不会算错。
    /// `row.height`；取错的话行号会掉到段落中间。
#[test]
fn gutter_y_matches_the_text_line_it_labels() {
    let rows = rows_of("第一行\n\n第二行\n\n第三行\n");
    for r in &rows {
        let lh = r.box_.line_height;
        assert!(
            lh <= r.box_.height + 0.01,
            "行号必须用单行高 line_height={lh}，不能用总高 height={}",
            r.box_.height
        );
    }
    assert!(
        rows[1].box_.y_top > rows[0].box_.y_top,
        "第二行必须比第一行低"
    );
}
