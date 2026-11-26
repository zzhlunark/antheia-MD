//! 行号栏：行号 shaping 与绘制。

use super::*;

/// 行号栏的字号。比正文小一号 —— 行号是**参照物**，不该跟正文抢注意力。
pub(crate) const GUTTER_FONT_SIZE: f32 = 11.5;

/// 画行号栏。
/// 行号对应的是**逻辑行**（源码里的第几行），不是折行后的视觉行。
/// 这正是编辑器里行号该有的语义（Typora / VS Code 都如此）。
/// 所以这里遍历 `rows`（每项一个逻辑行），而不是遍历折行。
/// `rows` 只含**视口内**（含 overscan）的行。直接 `enumerate()` 会让
/// 第一行永远显示 1 —— 滚到文档中间就成了「1,2,3…」这种假行号。
/// 必须用 `row.box_.line`（它在整篇 `Layout` 里的真实下标）+ 1。
pub(crate) fn paint_line_numbers(
    rows: &[PaintedRow],
    total_lines: usize,
    ctx: &PaintCtx,
    window: &mut Window,
    cx: &mut App,
) {
    if rows.is_empty() {
        return;
    }
    // 行号栏的右边界 = 正文左边距往左 `GUTTER_GAP`。
    //
    // ⚠️ **不能用 `text_left`**：它含**本行的缩进**（列表、引用、代码块
    // 每行不同，见 `RowBox::indent_px`）。拿它当基准的话，行号栏会随
    // 「视口第一行是不是缩进行」整体左右跳 —— 滚一下列表编号就飘。
    //
    // 正确的基准是**内容区的左基准**：`text_left - indent_px` 把它还原成
    // 「没有缩进时文字在哪」。这个值对每一行都相同，所以行号栏稳定。
    let base_left = rows[0].box_.text_left - rows[0].box_.indent_px;
    let right_edge = base_left - GUTTER_GAP;
    let color = hsla(ctx.theme.text_faint);

    for row in rows {
        // 折行产生的续行不编号（见函数注释）
        if row.box_.height == 0.0 {
            continue;
        }
        let n = row.box_.line + 1;
        if n > total_lines {
            continue;
        }
        let label = n.to_string();
        let shaped = gutter_number(&label, color, ctx, window);
        let Some(first) = shaped.first() else {
            continue;
        };
        let w = f32::from(first.width());
        // ── 垂直位置 ──────────────────────────────────
        //
        // ⚠️ **必须和正文用同一个 y，并且传同一个 `lh`**。
        //
        // 这里错过一次：原来算的是 `y_top + (lh - 字号) * 0.5`，
        // 那是拿「字号」当「文字实际高度」使 —— 而文字高度是
        // `ascent + descent`，通常**大于**字号（尤其 CJK 字体）。
        // 结果行号被顶上去了几像素，和它标的那一行对不齐。
        //
        // 正确做法是交给 gpui：`WrappedLine::paint` 自己会把文字在
        // 传入的 `line_height` 里垂直居中。所以只要「和正文一样传
        // `y_top`（不是 `y_top + 手工偏移`）、一样传单行高 `lh`」，
        // 行号与正文就落在同一条基线上 —— 不需要自己算基线，
        // 也就不会算错。
        //
        // 注意是 `box_.line_height`（单行高）而不是 `box_.height`：
        // 后者是折行后的总高，拿它去居中会让行号掉到段落中间。
        let lh = row.box_.line_height;
        let y = row.box_.y_top;
        let x = right_edge - w;
        let _ = first.paint(
            point(px(x), px(y)),
            px(lh),
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        );
    }
}

/// 量一个行号字符串（带一档小缓存）。
/// 键就是那个数字本身，`GUTTER_CACHE_SLOTS` 个容量足够覆盖一屏。
pub(crate) fn gutter_number(
    label: &str,
    color: Hsla,
    ctx: &PaintCtx,
    window: &mut Window,
) -> Rc<Vec<WrappedLine>> {
    thread_local! {
                static CACHE: std::cell::RefCell<std::collections::HashMap<(String, u32, u32), Rc<Vec<WrappedLine>>>> =
            std::cell::RefCell::new(std::collections::HashMap::new());
    }
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let key = (label.to_string(), ctx.theme_epoch, ctx.fonts.epoch);
        if let Some(hit) = c.get(&key) {
            return hit.clone();
        }
        // 无上界会随文档长度缓慢增长（每次滚动到新的位数就多一项）。
        // 超过就整体清掉 —— 重建一屏行号只要几十次排版，比一直涨着好。
        if c.len() > 64 {
            c.clear();
        }
        let run = TextRun {
            len: label.len(),
            font: ctx.fonts.body.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window
            .text_system()
            .shape_text(
                SharedString::from(label.to_string()),
                px(GUTTER_FONT_SIZE),
                &[run],
                None,
                Some(1),
            )
            .unwrap_or_default();
        let lines = Rc::new(shaped.into_vec());
        c.insert(key, lines.clone());
        lines
    })
}
