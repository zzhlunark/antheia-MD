//! 滚动：把光标/行/偏移带进视口，以及滚动动画与用户接管判定。
//!
//! ## 为什么这一组值得独立
//!
//! 滚动是本项目里**唯一一个会被「用户」和「程序」同时驱动的状态**。
//! 程序想滚到光标处，用户想滚到别处；两者打架的典型症状是「滚不动」——
//! 动画每帧把用户拖回原目标。
//!
//! `detect_user_scroll` 就是这条防线：一旦发现滚动位置不是上一帧动画写
//! 的值，立刻认定「用户接管了」，停掉动画。这段逻辑必须和动画放在一起
//! 才看得懂。
//!
//! ## 滚动数学
//!
//! 偏移→行、行→偏移的换算在 `util::scroll_offset_for_line`，是纯函数，
//! 有独立的测试。这里只负责「什么时候滚、滚到哪、要不要动画」。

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
        let cur = f32::from(self.scroll.offset().y);
        // 内容坐标：offset 越负表示越靠下（同 `doc_view` 的约定）。
        // 往上翻 = 加上 step（回到前文），往下翻 = 减去 step。
        let target = if up { cur + step } else { cur - step };
        // 夹在合法范围内：0 是文档顶部，最负是底部
        let max_down = (self.doc.total_height() - vh).max(0.0);
        let target = target.min(0.0).max(-max_down);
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
    // 防死循环：`split_sync` 记录两边上次的顶行，谁偏离记录值就是谁被
    // 用户动了，另一边跟过去、并把两个记录都对齐到新值。右→左之后
    // 左栏的顶行 == 右栏的顶行，下一帧两边的记录都相等，自然静止。

    /// 每帧（分栏模式）调用：按上面的契约对齐两栏。
    ///
    /// 在 render 里、源码窗元素构建**之前**调用 —— `scroll_to_item_strict`
    /// 是挂到句柄上的延迟滚动，本帧 layout 时生效。
    pub(crate) fn sync_split_scroll(&mut self) {
        let right_top = self.right_top_line();
        let left_top = self.left_top_line();
        let Some((last_right, last_left)) = self.split_sync else {
            self.split_sync = Some((right_top, left_top));
            return;
        };
        if right_top != last_right {
            // 右栏动了（打字跟随 / 右栏滚轮 / 跳转）→ 左栏跟过去
            self.source_scroll
                .scroll_to_item_strict(right_top, gpui::ScrollStrategy::Top);
            self.split_sync = Some((right_top, right_top));
        } else if left_top != last_left {
            // 左栏被用户滚了 → 右栏跟过去（直接落位：跟随滚动不该有
            // 动画延迟，否则两栏永远差半拍）
            let total = self.doc.layout().lines.len();
            if left_top < total {
                let y = self.doc.y_of_line(left_top);
                self.scroll
                    .set_offset(point(self.scroll.offset().x, px(-(y + PAD_TOP))));
                self.split_sync = Some((left_top, left_top));
            } else {
                // 行号超出布局（缓存未跟上）——只更新记录，下帧再对齐
                self.split_sync = Some((right_top, left_top));
            }
        } else {
            self.split_sync = Some((right_top, left_top));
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
        let idx = self.doc.line_index_of(offset)?;
        let y = self.doc.y_of_line(idx);
        // 内容坐标 → 偏移量：行落在 `ratio * 视口高` 处
        let target = y - self.viewport_height * ratio.clamp(0.0, 1.0) + PAD_TOP;
        let content_h = (self.doc.total_height() + PAD_TOP + crate::doc_view::PAD_BOTTOM).max(360.0);
        let max_down = (content_h - self.viewport_height).max(0.0);
        let target = target.clamp(0.0, max_down);
        self.animate_scroll_to(-target, cx);
        Some(-target)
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
        let sub_off = self
            .rows
            .iter()
            .rev()
            .find(|r| head >= r.box_.src_start && head <= r.box_.src_end)
            .and_then(|r| {
                let lh = px(r.box_.line_height);
                r.caret_pos(head, lh).map(|p| f32::from(p.y) - r.box_.y_top)
            })
            .unwrap_or(0.0);
        let y = self.doc.y_of_line(idx) + sub_off;
        let h = self.doc.single_line_height_of(idx);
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
    pub(super) fn scroll_y_into_view(&mut self, y: f32, h: f32, cx: &mut Context<Self>) {
        let Some(new_offset) = scroll_offset_for_line(
            y,
            h,
            f32::from(self.scroll.offset().y),
            self.viewport_height,
            PAD_TOP,
        ) else {
            // 已经在视口里 —— 但可能正停在**上一次滚动的半路**。
            //
            // 早先这里会 `animate_scroll_to(cur)`：把当前偏移当成新目标，
            // 再起一帧动画去「收敛」。问题在于它**多播了一次位移** ——
            // 按回车时上方文字会先往上蹭一下再落回去。既然本来就不需要
            // 滚，正确做法是直接把动画停掉、偏移留在原处（内容是按偏移
            // 绘制的，停在哪都自洽）。
            if self.scroll_target.is_some() {
                self.cancel_scroll_anim();
            }
            return;
        };
        // 结构编辑（插入/删除换行）后不播滚动插值：光标是**跳**到新行的，
        // 视口跟着一次性落位才不会和历史动画叠成两段位移。
        if std::mem::take(&mut self.scroll_snap_next) {
            self.cancel_scroll_anim();
            self.scroll
                .set_offset(point(self.scroll.offset().x, px(new_offset)));
            return;
        }
        self.animate_scroll_to(new_offset, cx);
    }

    /// 平滑滚到目标偏移（**内容坐标**，与 `scroll.offset().y` 同号约定）。
    ///
    /// 注意这里**没有**「距离太小就直接跳」的阈值：那会把光标跟随也管住
    /// （回车后新行被推下去几像素就跳、几十像素就滑，手感「有的跳、有的滑」）。
    /// 跟随光标的滚动本来就该连续 —— 它是内容在动，不是视点在跳。
    pub(crate) fn animate_scroll_to(&mut self, target: f32, cx: &mut Context<Self>) {
        let from = f32::from(self.scroll.offset().y);
        // 已经完全一致，不必启动动画。
        if (target - from).abs() < 0.5 {
            self.cancel_scroll_anim();
            self.scroll.set_offset(point(self.scroll.offset().x, px(target)));
            return;
        }
        // 只改目标，**从不重启动画**。
        //
        // 用户报的「按住 ↑/↓ 滚动很怪：只滑一点点，停下来才滑到位」
        // 就是早期版本每次都把进度打回 0、重新跑满固定帧数 —— 按住方向键
        // 时每行一次事件，动画永远重启，屏幕上只蹭一点点；松手没有新事件
        // 了动画才跑完，于是「停止之后才到位」。
        //
        // 指数逼近天然没有这个问题：目标变了就换成新的，
        // 当前位置连续过渡，中途改变目标只是换个追赶对象。
        if self.scroll_target.is_none() {
            self.scroll_anim_last = Some(from);
        }
        self.scroll_target = Some(target);
        self.ensure_scroll_anim(cx);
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
            + if self.view_mode == ViewMode::Edit && !self.show_settings {
                FORMAT_BAR_H
            } else {
                0.0
            }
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

    /// 排帧。与 `ensure_theme_anim` 同理：**不能在 render 里 notify**。
    ///
    /// ## 为什么是「指数逼近」而不是「从起点插值到终点」
    ///
    /// 从 A 插到 B 需要知道 A、B 和进度 t。问题在于：中途目标变了（用户
    /// 按住方向键、连续滚轮），要么重启动画（回到 A 重新来，视觉上顿一下），
    /// 要么改 B 但 t 已经过半（于是「半路加速」）。两种都不顺。
    ///
    /// 指数逼近只做一件事：每帧把**剩余距离**按固定比例吃掉一截。
    ///
    /// ```text
    /// current += (target - current) * k        // k ≈ 0.28
    /// ```
    ///
    /// 目标随时可以换，当前值始终连续，永远不会「跳」。距离大时每帧走得
    /// 多、距离小时走得少，天然就是先快后慢的缓出曲线 —— 这正是滚动该有
    /// 的手感。剩余不足 0.5px 就精确落到目标并结束。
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
                        // 与时间相关的指数逼近：`1 - exp(-dt/τ)`。
                        //
                        // 早先写的是「每帧吃掉 28% 剩余距离」—— 那是按
                        // **帧**而不是按时间算的，掉帧时动画自动变慢：
                        // 同一台机器上忙一点就慢一点，手感不稳定。
                        //
                        // `SCROLL_TAU_MS`（46ms）→ 95% 到位约 138ms，
                        // 落在「看得出顺滑、但不用等」的区间里。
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
}
