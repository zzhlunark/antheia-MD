//! 按目标滚动：翻页、滚到偏移 / 大纲项、光标跟随复查、锚点换算与缩放。

use super::*;

impl Editor {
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
        if self.view_mode == ViewMode::Split {
            let handle = &self.source_scroll.0.borrow().base_handle;
            let offset = handle.offset();
            let max = (self.doc.rope().len_lines() as f32 * SOURCE_ROW_H - vh).max(0.0);
            let target = (f32::from(offset.y) + if up { step } else { -step }).clamp(-max, 0.0);
            handle.set_offset(point(offset.x, px(target)));
            cx.notify();
            return;
        }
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
        if self.view_mode == ViewMode::Split {
            self.scroll_caret_into_view(cx);
            cx.notify();
            return None;
        }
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
        if self.view_mode == ViewMode::Split {
            return true;
        }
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
}
