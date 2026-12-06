//! 滚动动画（跳转与过渡、用户滚动侦测）与滚动区几何（正文顶、滚动条命中）。

use super::*;

impl Editor {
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
    pub(crate) fn detect_user_scroll(&mut self) {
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
    pub(crate) fn ensure_scroll_anim(&mut self, cx: &mut Context<Self>) {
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
        /// 外部修改横幅的固定高度。
        const BANNER_H: f32 = 28.0;
        TITLEBAR_H
            + if self.tabs.len() > 1 {
                crate::editor::tabs::TAB_BAR_H
            } else {
                0.0
            }
            + if self.external_warning { BANNER_H } else { 0.0 }
            + if self.recovery_prompt_visible() {
                super::recovery_prompt::RECOVERY_SLOT_H
            } else {
                0.0
            }
            + if self.search.open { self.search.height() } else { 0.0 }
            // 第二栏（编辑工具栏）常驻：两栏分区后不再随视图模式收放
            // （见 format_bar/bar.rs 的分区注释）。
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
        let left = if self.sidebar_layout_open {
            self.sidebar_w + SIDEBAR_DRAG_W
        } else {
            0.0
        };
        x >= left + span - SCROLLBAR_HIT_W
    }

}
