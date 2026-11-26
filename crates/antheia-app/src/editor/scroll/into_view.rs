//! 把光标 / 行 / 纵向区间滚进视口。

use super::*;

impl Editor {
    ///
    /// ## gpui 的滚动偏移是**平移量**，不是「滚了多少」
    ///
    /// `ScrollHandle::offset()` 落在 `[-max, 0]`：它就是内容盒的 y 平移。
    /// 想让内容坐标 `Y` 出现在窗口的 `target_y`，要设的是
    /// ```text
    /// offset = target_y - Y
    /// ```
    /// 把它当成正数「滚动距离」会得到方向相反的结果 ——
    /// 之前 `clamp_scroll` 用 `[0, max]` 去夹这个值，
    /// 而真实范围是 `[-max, 0]`，于是**每一个合法位置都被夹回 0**，
    /// 表现为「完全不能滚动」。
    ///
    /// 另外 gpui 自己在 `prepaint` 里已经夹过一次
    /// （`scroll_offset.y.clamp(-scroll_max, 0)`），这里不用再夹。
    pub fn scroll_caret_into_view(&mut self, cx: &mut Context<Self>) {
        // 跟随请求：几何修正落地后由 follow_caret_until_visible 复查，
        // 光标可见才清。手动滚走不会设这个旗标，不受影响。
        self.scroll_follow_pending = true;
        self.sync_media_heights();
        self.sync_collapsed_callouts();
        let head = self.doc.selection().head;
        let Some(idx) = self.doc.line_index_of(head) else {
            return;
        };
        if self.view_mode == ViewMode::Split {
            self.scroll_follow_pending = false;
            self.scroll_source_caret_into_view(idx, cx);
            return;
        }
        // 优先按**光标所在的那一个视觉行**滚动，而不是整条逻辑行。
        //
        // 折行之后，一个逻辑行可能比视口还高。`scroll_line_to` 用整段的
        // `y_of_line` + 总高度去判断「在不在视口里」，那种段落会被误判成
        // 「已经在视口里」，于是光标（在段落的第 12 个视觉行）留在屏幕外
        // —— 又变成「光标不见了」。
        //
        // 注意坐标系：`scroll_offset_for_line` 要的是**内容坐标**
        // （`doc.y_of_line` 那一套），而 `caret_pos` 给的是**窗口坐标**。
        // 所以这里只取「行内的视觉行偏移」（`p.y - y_top`），再自己加上
        // `y_of_line` —— 直接把窗口坐标喂进去会重复计入滚动量。
        //
        // ⚠️ `caret_pos` 的输入必须是**未加行过渡位移的 y_top**。
        // 这里只用到差值 `p.y - y_top`，而两者都是同一个 `y_top` 算出来的，
        // 位移会自动消掉 —— 但这依赖「两者读同一个 `box_`」这个事实。
        // 若哪天改成分别取，滚动目标就会在动画期间被推来推去。
        let (y, h) = self.caret_line_geometry().expect("光标已有布局行");
        if self.typewriter {
            // 打字机模式：光标行保持视口垂直居中，而不是「刚好看得见」。
            // gpui 会在 prepaint 里把偏移夹进合法范围，这里不用知道总高。
            let want = (y - self.viewport_height * 0.5).max(0.0);
            self.scroll
                .set_offset(point(self.scroll.offset().x, px(-want)));
            cx.notify();
            return;
        }
        self.scroll_y_into_view(y, h, cx);
    }

    pub(crate) fn caret_line_geometry(&self) -> Option<(f32, f32)> {
        let head = self.doc.selection().head;
        let idx = self.doc.line_index_of(head)?;
        let sub_off = self
            .rows
            .iter()
            .rev()
            .find(|r| r.line == idx)
            .and_then(|r| {
                let lh = px(r.box_.line_height);
                r.caret_pos(head, lh).map(|p| f32::from(p.y) - r.box_.y_top)
            })
            .unwrap_or(0.0);
        let y = self.doc.y_of_line(idx) + sub_off;
        let h = self.doc.single_line_height_of(idx);
        Some((y, h))
    }

    /// 把某个字节偏移所在的行滚进视口。
    ///
    /// ## 为什么不能用「当前画出来的行」
    ///
    /// `self.rows` 只包含**视口内**那几十行。大纲跳转到视口外的标题、
    /// 或者 `Ctrl+End` 跳到文末时，目标行根本不在里面 ——
    /// 早先的写法 `self.rows.iter().find(...)` 找不到就 `return`，
    /// 于是**跳转静默地什么都不做**。
    ///
    /// 把「内容坐标 `y`、高 `h` 的一段」滚进视口。两个滚动入口共用一份算术。
    ///
    /// 2026-10-30：**不再做平滑滚动**。用户明确要求「去掉所有的行平滑
    /// 移动，只保留光标的平滑」。滚动在视觉上就是「整屏的行一起滑」，
    /// 它和行位移平滑是同一类观感，一起删掉。
    pub(crate) fn scroll_y_into_view(&mut self, y: f32, h: f32, cx: &mut Context<Self>) {
        let verdict = scroll_offset_for_line(
            y,
            h,
            f32::from(self.scroll.offset().y),
            self.viewport_height,
            PAD_TOP,
        );
        self.trace_scroll("caret-follow", &format!("y={y:.1} h={h:.1} -> {verdict:?}"));
        let Some(new_offset) = verdict else {
            // 已经在视口里 —— 什么都不做。
            return;
        };
        self.jump_scroll_to(new_offset, cx);
    }
}
