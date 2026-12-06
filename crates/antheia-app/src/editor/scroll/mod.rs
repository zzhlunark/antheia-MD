//! 滚动：把光标/行/偏移带进视口。
//!
//! ## 为什么这一组值得独立
//!
//! 滚动是本项目里**唯一一个会被「用户」和「程序」同时驱动的状态**。
//! 程序想滚到光标处，用户想滚到别处 —— 两者的取舍规则（什么时候
//! 主动滚、滚到视口哪个位置、夹到哪个范围）集中在这里。
//!
//! ## 2026-10-30：平滑滚动的范围被收窄（不是全部删除）
//!
//! 用户第一轮说「去掉所有的行平滑移动，只保留光标的平滑」，第二轮补充
//! 「跳转大纲这个保留」。最终口径按**滚动是谁发起的**分两类：
//!
//! | 场景 | 行为 | 理由 |
//! |---|---|---|
//! | 光标跟随（打字、方向键、点击落位） | **直接落位** | 高频，任何拖尾都累积成"粘手" |
//! | 用户自己滚（滚轮、滚动条、中键拖） | 直接跟随 | 那是用户在动，不需要阻尼 |
//! | **跳转类**（大纲、搜索命中、快速打开、Ctrl+End） | **平滑滚动** | 一次性动作，滑过去才看得出"我跳到哪了" |
//!
//! 所以 `jump_scroll_to`（直接落位）与 `animate_scroll_to`（平滑）
//! 并存，各自服务上面两类。行位移平滑（`LineShift`）**彻底删除** ——
//! 那是另一类东西，用户没有要求保留它。
//!
//! ## 滚动数学
//!
//! 偏移→行、行→偏移的换算在 `util::scroll_offset_for_line`，是纯函数，
//! 有独立的测试。这里只负责「什么时候滚、滚到哪、要不要动画」。

use super::*;

mod anim;
mod into_view;
mod jump;

impl Editor {
    /// 滚动溯源（`ANTHEIA_SCROLL_TRACE=1` 开启，见 `scroll_trace` 字段）。
    pub(crate) fn trace_scroll(&self, tag: &str, detail: &str) {
        if !self.scroll_trace {
            return;
        }
        let line = format!(
            "SCROLL t={} win={} {tag} scroll={:.1} origin={:.1} vh={:.1} top={:.1} total={:.1} rev={} {detail}",
            crate::chrono_like_now(),
            self.recovery_slot,
            f32::from(self.scroll.offset().y),
            f32::from(self.content_origin.y),
            self.viewport_height,
            self.content_top_y(),
            self.doc.total_height(),
            self.doc.revision(),
        );
        eprintln!("{line}");
        crate::session::append_debug_log(&line);
    }

    pub(crate) fn preserve_view_after_source_edit(&mut self) {
        if self.view_mode == ViewMode::Split {
            self.trace_scroll("preserve-skip-split", "");
            return;
        }
        let Some(edit) = self.doc.last_source_edit() else {
            self.trace_scroll("preserve-no-edit", "");
            return;
        };
        let old_offset = f32::from(self.scroll.offset().y);
        let viewport_origin = f32::from(self.content_origin.y) - old_offset;
        let viewport_top = viewport_origin + PAD_TOP;
        let viewport_bottom = viewport_origin + self.viewport_height;

        let head = self.doc.selection().head;
        let row_at_start = self.rows.iter().find(|row| row.plan.src.start == edit.start);
        let row_at_start = row_at_start.or_else(|| {
            self.rows.iter().find(|row| {
                edit.start >= row.plan.src.start && edit.start <= row.plan.src.end
            })
        });
        let row_at_old_end = self
            .rows
            .iter()
            .find(|row| row.plan.src.start == edit.old_end)
            .or_else(|| {
                self.rows.iter().find(|row| {
                    edit.old_end >= row.plan.src.start && edit.old_end <= row.plan.src.end
                })
            });
        let line = self.doc.line_index_of(edit.start);
        let removes_line_break = edit.old_end > edit.start
            && line.is_some_and(|line| row_at_old_end.is_some_and(|row| row.line != line));
        let inserts_line_break = self.doc.source_range(edit.start..edit.new_end).contains('\n');

        if inserts_line_break || removes_line_break {
            let visible = row_at_start.is_some_and(|row| {
                row.box_.height > 0.0
                    && row.box_.y_bottom() > viewport_top
                    && row.box_.y_top < viewport_bottom
            });
            if let (Some(row), Some(line)) = (row_at_start, line)
                && visible
            {
                let new_y = f32::from(self.content_origin.y) + PAD_TOP + self.doc.y_of_line(line);
                self.trace_scroll(
                    "preserve-linebreak",
                    &format!(
                        "edit=({}..{}->{}) row_y={:.1} new_y={:.1}",
                        edit.start, edit.old_end, edit.new_end, row.box_.y_top, new_y
                    ),
                );
                self.set_scroll_offset_for_edit(old_offset + row.box_.y_top - new_y);
            } else {
                self.trace_scroll(
                    "preserve-linebreak-skip",
                    &format!(
                        "visible={visible} row_found={} line_found={}",
                        row_at_start.is_some(),
                        line.is_some()
                    ),
                );
            }
            return;
        }

        let caret_anchor = if let Some(row) = row_at_start {
            Some((row, edit.start))
        } else if head == edit.start && edit.old_end > edit.start {
            row_at_old_end.map(|row| (row, edit.old_end))
        } else {
            self.rows
                .iter()
                .find(|row| edit.start >= row.plan.src.start && edit.start <= row.plan.src.end)
                .map(|row| (row, edit.start))
        };
        if (head == edit.start || head == edit.new_end)
            && let Some((row, old_caret_offset)) = caret_anchor
            && row.box_.height > 0.0
            && row.box_.y_bottom() > viewport_top
            && row.box_.y_top < viewport_bottom
            && let Some(old_caret) = row.caret_pos(old_caret_offset, px(row.box_.line_height))
            && let Some(line) = self.doc.line_index_of(head)
        {
            let sub_y = f32::from(old_caret.y) - row.box_.y_top;
            let new_y = f32::from(self.content_origin.y)
                + PAD_TOP
                + self.doc.y_of_line(line)
                + sub_y;
            self.set_scroll_offset_for_edit(old_offset + f32::from(old_caret.y) - new_y);
            return;
        }

        let anchor = self.rows.iter().find(|row| {
            let src = &row.plan.src;
            !src.is_empty()
                && row.box_.height > 0.0
                && row.box_.y_bottom() > viewport_top
                && row.box_.y_top < viewport_bottom
                && (src.end <= edit.start || src.start >= edit.old_end)
        });
        let Some(anchor) = anchor else {
            self.trace_scroll("preserve-anchor-none", "");
            return;
        };
        let source_offset = if anchor.plan.src.start >= edit.old_end {
            anchor.plan.src.start - edit.old_end + edit.new_end
        } else {
            anchor.plan.src.start
        };
        let Some(line) = self.doc.line_index_of(source_offset) else {
            self.trace_scroll("preserve-anchor-no-line", "");
            return;
        };
        let new_y = f32::from(self.content_origin.y) + PAD_TOP + self.doc.y_of_line(line);
        let next_offset = old_offset + anchor.box_.y_top - new_y;
        self.trace_scroll(
            "preserve-anchor",
            &format!("anchor_y={:.1} new_y={:.1}", anchor.box_.y_top, new_y),
        );
        self.set_scroll_offset_for_edit(next_offset);
    }

    fn set_scroll_offset_for_edit(&mut self, offset: f32) {
        self.scroll
            .set_offset(point(self.scroll.offset().x, px(offset)));
        let content_h = (self.doc.total_height() + PAD_TOP + crate::doc_view::PAD_BOTTOM)
            .max(360.0);
        let max_down = (content_h - self.viewport_height).max(0.0);
        self.scroll_extent_compensation = (-offset - max_down).max(0.0);
        self.trace_scroll(
            "preserve-set",
            &format!(
                "to={offset:.1} max_down={max_down:.1} comp={:.1}",
                self.scroll_extent_compensation
            ),
        );
    }

    /// 视角锚点行（STABILITY R3）：光标行在视口内就锚它，否则锚视口里
    /// **第一条顶边在视口内**的行（顶边被裁掉的大图不当锚：它自己长高时
    /// 顶边不动，下面的内容却被推走）。
    pub(crate) fn view_anchor_line(&self) -> Option<usize> {
        let top = (-f32::from(self.scroll.offset().y) - PAD_TOP).max(0.0);
        let bottom = top + self.viewport_height;
        if let Some(l) = self.doc.line_index_of(self.doc.selection().head) {
            let y = self.doc.y_of_line(l);
            if y + self.doc.line_height_of(l) > top && y < bottom {
                return Some(l);
            }
        }
        let range = self.doc.visible_range(top, self.viewport_height, 0);
        range
            .clone()
            .find(|&l| self.doc.y_of_line(l) >= top)
            .or(Some(range.start).filter(|_| !range.is_empty()))
    }

    /// 在**不改文本**的几何变化前后钉住锚点行：`f` 里改选区 / 媒体高度，
    /// 锚点行的 y 差补进滚动偏移，屏幕上那一行纹丝不动。
    ///
    /// 只用于「行号不变」的变化（选区切换、媒体高度、折叠）—— 文本编辑
    /// 会让行号整体平移，那条路走 `preserve_view_after_source_edit`。
    pub(crate) fn with_view_anchor(&mut self, anchor: Option<usize>, f: impl FnOnce(&mut Self)) {
        let before = anchor.map(|l| (l, self.doc.y_of_line(l)));
        f(self);
        if let Some((l, y0)) = before {
            let delta = self.doc.y_of_line(l) - y0;
            if delta.abs() > 0.01 {
                let cur = f32::from(self.scroll.offset().y);
                self.scroll
                    .set_offset(point(self.scroll.offset().x, px(cur - delta)));
                self.trace_scroll("view-anchor", &format!("delta={delta:.1} line={l}"));
            }
        }
    }

    /// 渲染前的媒体高度同步（异步解码完成、窗口宽度变化后）—— 带锚定。
    ///
    /// 早先 `render` 里直接 `sync_media_heights()`：图片 / 公式在后台渲染
    /// 完成、高度从占位变成真实值的那一帧，视口上方或光标上方的内容一
    /// 变高，正在看的那一行就被推走（用户报「屏幕突然跳一下」）。
    pub(crate) fn sync_media_heights_anchored(&mut self) {
        let anchor = self.view_anchor_line();
        self.with_view_anchor(anchor, |e| e.sync_media_heights());
    }
}
