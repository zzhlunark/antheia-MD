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

    /// 翻页：PageUp / PageDown（BACKLOG U1）。
    ///
    /// 早先**整个文件都没有这两个键的分支** —— 编辑模式下按 PageDown 什么
    /// 都不发生，阅读模式下更是全废。这里按「滚大半个视口」实现，两种模式
    /// 共用：留下一小截重叠，读者才接得上上下文。
    ///
    /// 只滚视口、不动光标。翻页是「看」的动作，不是「改选区」——真要让
    /// 光标跟过去，用户会再按方向键。阅读模式下光标本来也不该乱跑。
    pub(crate) fn page_scroll(&mut self, up: bool, cx: &mut Context<Self>) {
        let vh = self.viewport_height.max(1.0);
        let step = vh * 0.9;
        let cur = f32::from(self.scroll.offset().y);
        // 内容坐标：offset 越负表示越靠下（同 `doc_view` 的约定）。
        // 往上翻 = 加上 step（回到前文），往下翻 = 减去 step。
        let target = if up { cur + step } else { cur - step };
        // 夹在合法范围内：0 是文档顶部，最负是底部
        let max_down = (self.doc.total_height() - vh).max(0.0);
        let target = target.min(0.0).max(-max_down);
        // 翻页是用户动作：正在跑的跳转动画必须停，否则动画每帧写
        // offset，会把刚翻到的位置顶回去（表现为「翻页翻不动」）。
        self.cancel_scroll_anim();
        self.scroll
            .set_offset(point(self.scroll.offset().x, px(target)));
        cx.notify();
    }

    /// 滚到某个源码偏移，并把光标放在那里。返回**实际落点**的滚动偏移
    /// （已夹在合法范围内），供大纲钉住用。
    pub fn scroll_to_offset(&mut self, offset: usize, cx: &mut Context<Self>) -> Option<f32> {
        // 任何新跳转都作废上一次大纲跳转的钉住 —— 高亮该跟着新目标走。
        self.outline_pin = None;
        let off = offset.min(self.doc.len());
        // 光标吸出块首标记（`# ` / `- `）的缺口：大纲条目的 offset 指向
        // 标题块的**起点**，落在 `#` 前面 —— 用户报「跳转后光标位置
        // 有问题」；在那里打字会把标记顶坏（`x# 标题`）。吸到正文起点，
        // 打字就是标题文字。搜索命中等文本内偏移不受影响（本来就不在
        // 缺口里）。
        let off = self.doc.snap_offset(off);
        self.doc.set_selection_raw(Selection::caret(off));
        self.reset_caret_blink();
        // 跳转（大纲、搜索命中、快速打开）停在**视口上部 1/3**，
        // 而不是「刚好可见」。
        //
        // 用户反馈：「跳转页面会把跳转那个部分的标题跳到最底下，我希望
        // 跳到中间偏上的位置」。`scroll_line_to` 的语义是「保证光标可见」，
        // 从下往上跳时目标就贴在底边 —— 读者看不到下文，还得自己再滚。
        //
        // 1/3 而不是正中间：落到正中会让「上文」和「下文」各占一半，
        // 而标题类跳转的主要意图是**读接下来的内容**，底部留得多才有用。
        let target = self.scroll_line_to_anchor(off, JUMP_ANCHOR_RATIO, cx);
        cx.notify();
        target
    }

    /// 大纲跳转：滚过去并**钉住**被点的这一节。
    ///
    /// 只在文档顶部/底部真正需要钉：那里滚不到 1/3 线，探针会落到邻节。
    /// 落点被后续滚动破坏或换了文档时，钉住自动失效（见
    /// `update_active_outline`）。
    pub(crate) fn scroll_to_outline(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(offset) = self.outline.get(index).map(|item| item.offset) else {
            return;
        };
        if let Some(target) = self.scroll_to_offset(offset, cx) {
            self.outline_pin = Some((offset, target));
        }
    }

    // ── 分栏滚动同步（BACKLOG S4）────────────────────────
    //
    // 契约：**两个窗格的视口顶部对齐同一条物理行**。右栏是主视图
    // （打字、跳转、滚轮都发生在那里），左栏跟随；用户滚左栏时右栏
    // 跟过去。两侧顶行由各自的几何现算：
    // * 右栏：`visible_range`（文档层二分，与大纲探针同一来源）；
    // * 左栏：uniform_list 上一帧画的第一个可见项。
    //
    // 防死循环：`split_sync` 记录两边上次的滚动偏移，谁偏离记录值就是谁
    // 被滚动了，另一边跟过去。顶行号只用于计算对齐目标，不参与来源判定：
    // 文档重排也会改变顶行号，但它不是用户滚动。

    /// 每帧（分栏模式）调用：按上面的契约对齐两栏。
    ///
    /// 在 render 里、源码窗元素构建**之前**调用 —— `scroll_to_item_strict`
    /// 是挂到句柄上的延迟滚动，本帧 layout 时生效。
    pub(crate) fn sync_split_scroll(&mut self) {
        let right_offset = f32::from(self.scroll.offset().y);
        let left_offset = f32::from(self.source_scroll.0.borrow().base_handle.offset().y);
        let Some((last_right, last_left)) = self.split_sync else {
            let right_top = self.right_top_line();
            let left_top = self.left_top_line();
            self.split_sync = Some((right_offset, left_offset));
            if right_top != left_top {
                self.source_scroll
                    .scroll_to_item_strict(right_top, gpui::ScrollStrategy::Top);
                let max_left = (self.doc.line_count() as f32 * SOURCE_ROW_H
                    - self.viewport_height)
                    .max(0.0);
                let left_target = -(right_top as f32 * SOURCE_ROW_H).min(max_left);
                self.split_sync = Some((right_offset, left_target));
            }
            return;
        };
        // 判断「谁被滚了」只能看滚动偏移。顶行号还会在回车、折行上报、
        // 字号变化时随几何重排而改变；拿它当用户输入会让两栏互相拉扯。
        if (right_offset - last_right).abs() > 0.01 {
            let right_top = self.right_top_line();
            self.source_scroll
                .scroll_to_item_strict(right_top, gpui::ScrollStrategy::Top);
            let max_left = (self.doc.line_count() as f32 * SOURCE_ROW_H
                - self.viewport_height)
                .max(0.0);
            let left_target = -(right_top as f32 * SOURCE_ROW_H).min(max_left);
            self.split_sync = Some((right_offset, left_target));
        } else if (left_offset - last_left).abs() > 0.01 {
            let left_top = self.left_top_line();
            let total = self.doc.layout().lines.len();
            if left_top < total {
                let right_offset = -(self.doc.y_of_line(left_top) + PAD_TOP);
                self.scroll
                    .set_offset(point(self.scroll.offset().x, px(right_offset)));
                if self.scroll_target.is_some() {
                    self.scroll_anim_last = Some(right_offset);
                }
                self.split_sync = Some((right_offset, left_offset));
            } else {
                self.split_sync = Some((right_offset, left_offset));
            }
        } else {
            self.split_sync = Some((right_offset, left_offset));
        }
    }

    /// 右栏视口顶部的物理行号（`y_of_line` 坐标系下的内容 y 反查）。
    fn right_top_line(&self) -> usize {
        let scrolled = (-f32::from(self.scroll.offset().y) - PAD_TOP).max(0.0);
        self.doc.visible_range(scrolled, self.viewport_height, 0).start
    }

    /// 左栏（源码窗）上一帧顶部的物理行号。
    ///
    /// ⚠️ 不能用 `logical_scroll_top()`：它返回的是「上一帧画出的
    /// 子项列表」里的下标，而 uniform_list 每帧只画可见的那几行，
    /// 下标与行号对不上。行是**等高**的，滚动偏移除以行高就是行号 ——
    /// 与 uniform_list 自己的 `first_visible_element_ix` 同一公式。
    fn left_top_line(&self) -> usize {
        let off = f32::from(self.source_scroll.0.borrow().base_handle.offset().y);
        ((-off) / SOURCE_ROW_H).floor().max(0.0) as usize
    }

    /// 跟随光标直到它**真的**在视口里。
    ///
    /// 单次 `scroll_caret_into_view` 用的是当帧几何；对长文档「跳到
    /// 中部」的场景，光标上方的行还没被实测修正（估算一律偏矮），
    /// 光标的绝对 y 偏小、视图会停得偏高 —— 修正落地后光标漂出视口。
    /// 这里跟随一次后**复查**：不在视口就把 `scroll_follow_pending`
    /// 留着，下一帧几何修正后继续跟，直到可见为止。
    ///
    /// 用户手动滚走**不会**置这个旗标 —— 旗标只由「光标应该被跟随」
    /// 的入口（跳转、编辑）设置，滚轮不受影响。
    pub(crate) fn follow_caret_until_visible(&mut self, cx: &mut Context<Self>) -> bool {
        self.scroll_caret_into_view(cx);
        let visible = self.caret_line_geometry().is_none_or(|(y, h)| {
            let top = -f32::from(self.scroll.offset().y);
            y + PAD_TOP >= top && y + PAD_TOP + h <= top + self.viewport_height
        });
        self.scroll_follow_pending = !visible;
        visible
    }

    /// 把某一行滚到视口的指定比例处（0.0 = 顶部，1.0 = 底部）。
    ///
    /// 与 `scroll_line_to` 的区别：那个只保证「看得见」，从哪个方向来就
    /// 贴哪条边；这个**无条件**把行放到指定高度，用于跳转类动作。
    ///
    /// 目标要按**滚动容器的内容高**夹一次（`total_height + PAD_TOP +
    /// PAD_BOTTOM`，与 `doc_view::request_layout` 同源）。不夹的话，跳到
    /// 文末时动画目标超过 gpui 的 `scroll_max`，gpui 在绘制期把偏移夹回
    /// 来，动画以为没走到而继续逼近 —— 下一帧又被判成「用户接管」，
    /// 落点变成硬跳；大纲钉住的落点也跟着对不上。
    fn scroll_line_to_anchor(
        &mut self,
        offset: usize,
        ratio: f32,
        cx: &mut Context<Self>,
    ) -> Option<f32> {
        let target = self.scroll_anchor_target(offset, ratio)?;
        // 跳转类动作走**平滑滚动**（用户明确要求保留「跳转大纲」的过渡）。
        self.animate_scroll_to(target, cx);
        Some(target)
    }

    pub(crate) fn scroll_anchor_target(&self, offset: usize, ratio: f32) -> Option<f32> {
        let idx = self.doc.line_index_of(offset)?;
        let y = self.doc.y_of_line(idx);
        let target = y - self.viewport_height * ratio.clamp(0.0, 1.0) + PAD_TOP;
        let content_h = (self.doc.total_height()
            + PAD_TOP
            + crate::doc_view::PAD_BOTTOM
            + self.scroll_extent_compensation)
            .max(360.0);
        let max_down = (content_h - self.viewport_height).max(0.0);
        Some(-target.clamp(0.0, max_down))
    }

    pub fn zoom(&mut self, delta: f32, cx: &mut Context<Self>) {
        let mut p = self.doc.params();
        let next = (p.body_size + delta).clamp(11.0, 26.0);
        p.body_size = next;
        self.theme.typography.body_size = next;
        self.theme_epoch += 1;
        self.doc.set_params(p);
        // 字号是持久化项，跟着设置面板走
        self.settings.font_size = next;
        crate::session::save(&self.settings);
        self.reset_caret_blink();
        cx.notify();
    }

    /// 字号复位（Ctrl+0 / 命令面板「字号复位」共用）。
    ///
    /// 抽出来是因为它有两处入口而持久化只有一处有过 —— 早先快捷键那条
    /// 路径不写 settings，重启字号就回退（BACKLOG P3）。复位目标与
    /// `zoom` 的持久化字段同源。
    pub fn zoom_reset(&mut self, cx: &mut Context<Self>) {
        let mut p = self.doc.params();
        p.body_size = antheia_theme::DARK.typography.body_size;
        self.theme.typography.body_size = p.body_size;
        self.theme_epoch += 1;
        self.doc.set_params(p);
        self.settings.font_size = p.body_size;
        crate::session::save(&self.settings);
        cx.notify();
    }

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
        // 分栏视图的编辑面是左栏源码窗：视口要跟着左栏走（右栏由
        // `sync_split_scroll` 在下一帧按左栏顶行对齐）。
        if self.view_mode == ViewMode::Split {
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

    fn caret_line_geometry(&self) -> Option<(f32, f32)> {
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
    /// 所以 y 一律从**文档几何**算（`doc.y_of_line`），与画没画过无关。
    pub(super) fn scroll_line_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let Some(idx) = self.doc.line_index_of(offset) else {
            return;
        };
        self.scroll_y_into_view(self.doc.y_of_line(idx), self.doc.line_height_of(idx), cx);
    }

    /// 把「内容坐标 `y`、高 `h` 的一段」滚进视口。两个滚动入口共用一份算术。
    ///
    /// 2026-10-30：**不再做平滑滚动**。用户明确要求「去掉所有的行平滑
    /// 移动，只保留光标的平滑」。滚动在视觉上就是「整屏的行一起滑」，
    /// 它和行位移平滑是同一类观感，一起删掉。
    pub(super) fn scroll_y_into_view(&mut self, y: f32, h: f32, cx: &mut Context<Self>) {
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

    /// 直接滚到目标偏移（**内容坐标**，与 `scroll.offset().y` 同号约定）。
    ///
    /// 用于**光标跟随**与用户自己滚：高频动作，任何过渡都会累积成「粘手」。
    /// 跳转类动作（大纲、搜索命中）走 [`animate_scroll_to`]。
    pub(crate) fn jump_scroll_to(&mut self, target: f32, cx: &mut Context<Self>) {
        self.cancel_scroll_anim();
        self.scroll
            .set_offset(point(self.scroll.offset().x, px(target)));
        cx.notify();
    }

    /// 平滑滚到目标偏移。**只给跳转类动作用**（大纲、搜索命中、快速打开）。
    ///
    /// ## 为什么只给跳转用
    ///
    /// 用户原话分两轮：「去掉所有的行平滑移动，只保留光标的平滑」→
    /// 「跳转大纲这个保留」。所以判据是**谁发起的**：
    ///
    /// - 光标跟随（打字、方向键）：每帧都可能发生，滑动会累积成「粘手」
    /// - 跳转（点大纲、点搜索结果）：一次性动作，滑过去才看得出「跳到哪了」
    ///
    /// ## 指数逼近，不是固定帧插值
    ///
    /// 只做一件事：每帧把**剩余距离**按固定比例吃掉一截
    /// （`current += (target - current) * k`，`k` 由时间算出来）。
    /// 目标随时可以换，当前值始终连续，永远不会「跳」；距离大时走得多、
    /// 距离小时走得少，天然是缓出曲线。
    ///
    /// 早先按帧数插值（固定 10 帧）的版本：不管距离多远都跑同样帧数，
    /// 小距离显得慢、大距离显得急，而且每帧推进量是死的，有「格子感」。
    pub(crate) fn animate_scroll_to(&mut self, target: f32, cx: &mut Context<Self>) {
        let from = f32::from(self.scroll.offset().y);
        // 已经完全一致，不必启动动画。
        if (target - from).abs() < 0.5 {
            self.cancel_scroll_anim();
            self.scroll
                .set_offset(point(self.scroll.offset().x, px(target)));
            return;
        }
        // 只改目标，**从不重启动画**。
        //
        // 用户报的「按住 ↑/↓ 滚动很怪：只滑一点点，停下来才滑到位」
        // 就是早期版本每次都把进度打回 0、重新跑满固定帧数 —— 按住方向键
        // 时每行一次事件，动画永远重启，屏幕上只蹭一点点；松手没有新事件
        // 了动画才跑完，于是「停止之后才到位」。
        if self.scroll_target.is_none() {
            self.scroll_anim_last = Some(from);
        }
        self.scroll_target = Some(target);
        self.ensure_scroll_anim(cx);
    }

    pub(crate) fn cancel_scroll_anim(&mut self) {
        self.scroll_target = None;
        self.scroll_anim_task = None;
        self.scroll_anim_last = None;
    }

    /// 每帧检查：`scroll` 被「我们之外的人」改了吗？
    ///
    /// 滚轮与拖动滚动条都由 gpui 内部改 `ScrollHandle`，项目里没有
    /// 事件入口可以挂钩。判据是**与我们上一帧写入的值比对** ——
    /// 不一致就说明是用户在滚，此时必须停动画，否则每帧的插值
    /// 都会把用户拖回原来的目标，「滚不动」。
    pub(super) fn detect_user_scroll(&mut self) {
        if self.scroll_target.is_none() {
            return;
        }
        let now = f32::from(self.scroll.offset().y);
        if let Some(written) = self.scroll_anim_last
            && (now - written).abs() > 0.5
        {
            self.cancel_scroll_anim();
            return;
        }
        self.scroll_anim_last = Some(now);
    }

    /// 排帧。**不能在 render 里 notify**（那会在绘制期自我触发）。
    pub(super) fn ensure_scroll_anim(&mut self, cx: &mut Context<Self>) {
        if self.scroll_target.is_none() || self.scroll_anim_task.is_some() {
            return;
        }
        self.scroll_anim_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(16))
                    .await;
                let done = this
                    .update(cx, |e, cx| {
                        let Some(target) = e.scroll_target else {
                            return true; // 已被取消
                        };
                        let cur = f32::from(e.scroll.offset().y);
                        let delta = target - cur;
                        // 0.5px 以内直接收口：视觉上已经到位，
                        // 再逼近下去只是几十帧的浮点噪声。
                        if delta.abs() < 0.5 {
                            e.scroll
                                .set_offset(point(e.scroll.offset().x, px(target)));
                            e.scroll_target = None;
                            e.scroll_anim_task = None;
                            e.scroll_anim_last = None;
                            cx.notify();
                            return true;
                        }
                        // 按**时间**而不是按帧算比例：掉帧时不会自动变慢。
                        let k = (1.0 - (-16.0 / SCROLL_TAU_MS as f64).exp()) as f32;
                        let next = cur + delta * k;
                        e.scroll
                            .set_offset(point(e.scroll.offset().x, px(next)));
                        // 记下本帧写入值，供 `detect_user_scroll` 识别
                        // 「用户自己滚了」并让位。
                        e.scroll_anim_last = Some(next);
                        cx.notify();
                        false
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        }));
    }

    /// 鼠标位置是否落在右侧滚动条上。
    ///
    /// gpui 的滚动条没有对外暴露命中测试，只能按几何自己判断：它贴着
    /// 滚动容器的右沿，宽度就是 `scrollbar_width`。这里用容器宽度反推。
    ///
    /// 坐标是**窗口坐标**，所以左边界要扣掉侧栏（含拖拽条）。分栏时
    /// 右半区才是正文，用 `content_area_width` 已经折半过了，一致。
    /// 内容区顶部在**窗口坐标**里的 y。
    ///
    /// 滚动条按 `top(0)` 挂在内容区里，但鼠标事件给的是窗口坐标 ——
    /// 中间隔着标题栏、标签条、横幅、查找面板和格式工具栏。少算任何
    /// 一段，滚动条拖动与分栏左栏的行点击都会整体偏那么多像素。
    ///
    /// 视口高度也用同一份高度（见 `render`），三处必须同源。
    pub(crate) fn content_top_y(&self) -> f32 {
        /// 外部修改 / 恢复横幅的固定高度。
        const BANNER_H: f32 = 28.0;
        TITLEBAR_H
            + if self.tabs.len() > 1 {
                crate::editor::tabs::TAB_BAR_H
            } else {
                0.0
            }
            + if self.external_warning { BANNER_H } else { 0.0 }
            + if self.recovery_available || self.orphan_drafts > 0 {
                BANNER_H
            } else {
                0.0
            }
            + if self.search.open { self.search.height() } else { 0.0 }
            // 第二栏（编辑工具栏）常驻：两栏分区后不再随视图模式收放
            // （见 format_bar.rs 的分区注释）。
            + self.format_bar_height()
    }

    #[inline]
    pub(crate) fn scrollbar_origin_y(&self) -> f32 {
        self.content_top_y()
    }

    pub(crate) fn is_on_scrollbar(&self, pos: gpui::Point<Pixels>) -> bool {
        if self.content_area_width <= 1.0 {
            return false;
        }
        // ⚠️ 分栏时 `content_area_width` 是**单栏**宽度（排版要折半）。
        // 滚动条贴的是整个内容区的右边 —— 按单栏宽度算，右栏几乎全部
        // 落在命中带里，点击被当成「点滚动条」直接吃掉，表现为
        // 「分栏视图点正文没反应、像是不给编辑」。
        let span = if self.view_mode == ViewMode::Split {
            self.content_area_width * 2.0
        } else {
            self.content_area_width
        };
        let x = f32::from(pos.x);
        let left = if self.sidebar {
            self.sidebar_w + SIDEBAR_DRAG_W
        } else {
            0.0
        };
        x >= left + span - SCROLLBAR_HIT_W
    }

}
