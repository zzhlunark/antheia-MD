//! `Render for Editor`：每帧状态同步与根布局的组装。

use super::*;

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        self.sync_window_state(window, cx);
        // 浮层 / Tab 栏进场动画的序号推进（见字段注释）。
        // 浮层的进 / 出场阶段：关掉后还画一段 `micro` 退场（见 `motion::Presence`）。
        let settings_phase =
            crate::motion::presence(&mut self.settings_presence, self.show_settings, window);
        // 字体选择器关掉后状态即清空，画不出残影：只有进场。
        let font_picker_phase = crate::motion::presence(
            &mut self.font_picker_presence,
            self.font_picker.is_some(),
            window,
        )
        .filter(|p| matches!(p, crate::motion::Phase::Enter(_)));
        let search_phase = crate::motion::presence(&mut self.search_presence, self.search.open, window)
            .filter(|p| matches!(p, crate::motion::Phase::Enter(_)));
        let palette_phase =
            crate::motion::presence(&mut self.palette_presence, self.palette.open, window);
        let overflow_open = self.overflow_menu_open && !self.overflow_menu.is_empty();
        let overflow_phase =
            crate::motion::presence(&mut self.overflow_presence, overflow_open, window);
        self.sync_layout_state(window, cx);

        let theme = self.theme.clone();
        let view_mode = self.view_mode;

        // `ANTHEIA_SCROLL=<px>`：启动时滚到指定偏移。
        //
        // gpui 0.2.2 的滚动容器不会把偏移夹到 >= 0，向上滚过头会得到
        // 负偏移。此时内容盒被抬到屏幕上方，而 `visible_range` 收到一个
        // 负的 top，仍然从第 0 行开始算，于是每一行都画在屏幕外 ——
        // 整个窗口一片空白（用户描述为「滚到一定位置东西就不见了」）。
        //
        // 上界要按**滚动容器的内容高度**算：内容高 = 全文高 + 上下留白，
        // 少了 PAD_BOTTOM 会在文档末尾差一屏时提前夹住滚动。
        // `ANTHEIA_SCROLL=<px>`：启动时滚到指定偏移。
        // 滚动相关的 bug（「滚到某处东西不见了」）只能靠**逐个偏移量截图比对**
        // 才能稳定复现，靠手动滚是碰运气。
        self.apply_debug_env();

        let body = gpui::div()
            .size_full()
            .bg(crate::theme_bridge::hsla(theme.bg))
            .flex()
            .flex_col()
            .map(|d| self.with_root_handlers(d, window, cx))
            .child(self.render_titlebar(window, cx))
            .when(self.tabs.len() > 1, |d| d.child(self.render_tab_bar(window, cx)))
            .map(|d| self.with_external_warning(d, window, cx))
            // 查找条占一条布局槽位（推下正文），所以只淡入、不做高度动画也不留
            // 退场残影 —— 那都会让正文跟着逐帧上下挪。
            .when_some(search_phase, |d, ph| {
                d.child(crate::motion::mask(self.render_search(cx), "search-band", ph))
            })
            // 第二栏（编辑工具栏）：撤销 / 重做 / 查找 + 格式按钮（编辑
            // 视图）+ 导出 / 主题 / 视图 / 设置 / 字数。**常驻** —— 两栏
            // 分区后它不再随视图模式出现消失（content_top_y 同步恒计入）。
            .when(!self.show_settings, |d| d.child(self.render_format_bar(cx)))
            // 恢复提示（A3/F-03，在工具栏下方、正文顶上）：自己槽位有草稿，**或**其它窗口的槽位里还困着
            // 草稿时出现。只有「恢复」「忽略」两个按钮会动作（见 recovery_prompt）。
            .when(self.recovery_prompt_visible(), |d| d.child(self.render_recovery_prompt(cx)))
            .when_some(self.table_grid_overlay(cx), |d, grid| d.child(grid))

            .child(
                // 这一层是加侧栏时引入的。**它必须有确定的高度**，
                // 否则里面的 `overflow_y_scroll` 拿不到视口高度，
                // gpui 会认为「没有可滚动区域」—— 表现为滚轮完全没反应。
                //
                // `min_h_0` 是关键：flex 子项默认 `min-height: auto`，
                // 会被内容顶开，于是滚动容器自己长到文档那么高，
                // 滚动范围算出来是 0。
                gpui::div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .relative()
                    .overflow_hidden()
                    .when(self.sidebar_mounted() && self.sidebar_layout_open, |d| {
                        d.child(self.render_sidebar(window, cx))
                    })
                    .child(
                        gpui::div()
                            .id("antheia-content")
                            .min_h_0()
                            .flex_1()
                            .relative()
                            .when(view_mode == ViewMode::Split, |d| d.flex().flex_row())
                            .when(view_mode != ViewMode::Split, |d| {
                                d.overflow_y_scroll()
                                    .overflow_x_scroll()
                                    .scrollbar_width(px(8.0))
                                    .track_scroll(&self.scroll)
                            })
                            .when(view_mode == ViewMode::Split, |d| d.overflow_hidden())
                            .when(view_mode != ViewMode::Split, |d| d.track_focus(&self.focus))
                            .map(|d| self.with_content_handlers(d, window, cx))
                            .map(|d| self.with_content_body(d, window, cx))
                    )
                    .child(self.render_scrollbar(cx))
                    // 侧栏展开动画期间布局里还没有它的槽位：浮在正文之上滑入
                    // （排在正文之后 = 画在上层），播完才进 flex 行。
                    .when(self.sidebar_mounted() && !self.sidebar_layout_open, |d| {
                        d.child(
                            gpui::div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .flex()
                                .child(self.render_sidebar(window, cx)),
                        )
                    }),
            )
            .when(self.show_perf, |d| d.child(self.render_perf(cx)))
            // 这里原来还挂了一个 `render_mode_badge()` —— 右上角一块常驻的
            // 「源码视图：标记全部显示。Ctrl+E 切换」。已删除：
            //
            .when_some(settings_phase, |d, ph| d.child(self.render_settings(ph, cx)))
            // 字体选择器盖在设置面板之上：挂在它后面 = 更高一层。
            // 只能从设置面板打开，关设置时一并收起（见 close_settings）。
            .when_some(font_picker_phase, |d, ph| {
                d.child(self.render_font_picker(ph, cx))
            })
            // 命令面板最后挂 —— 绝对定位，谁在最上谁盖住谁。
            .when_some(palette_phase, |d, ph| d.child(self.render_palette(ph, cx)))
            .children(self.render_table_float(cx))
            .children(self.render_table_insert_hint(cx))
            .when_some(overflow_phase, |d, ph| d.child(self.render_overflow_menu(ph, cx)))
            .children(self.render_context_menu(window, cx))
            .when(self.toast.is_some() || self.toast_leaving.is_some(), |d| {
                d.child(self.render_toast(cx))
            })
            .children(self.render_stats_card(window, cx))
            .children(self.render_link_hint())
            .when_some(self.render_link_popup(cx), |d, p| d.child(p));

        body
    }

}

impl Editor {
    /// 每帧开头同步窗口 / 焦点 / 主题 / 侧栏动画等状态（不 notify）。
    fn sync_window_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 最大化状态给标题栏的「最大化 / 还原」按钮用。每帧同步，
        // 别处（拖动标题栏到屏幕边缘的 Windows 吸附）改动也能跟上。
        self.window_maximized =
            matches!(window.window_bounds(), gpui::WindowBounds::Maximized(_));
        // 释放上一次换文档时挪出来的旧 watcher。
        //
        // （为什么不在挪的地方直接 drop：那里持有 `&mut self`，而
        // `FileWatcher` 内含后台线程的 `JoinHandle`，join 会同步等待。
        // 虽然那线程不碰 `&mut Editor`，但把“等待”放在渲染开头更安全、
        // 也更容易看出是谁在等。）
        if !self.pending_watch_teardown.is_empty() {
            let retired: Vec<_> = self.pending_watch_teardown.drain(..).collect();
            drop(retired);
        }
        // 每帧先看：滚动是不是被用户接管了。是就停掉动画，
        // 否则动画会每帧把用户拖回原目标（「滚不动」）。
        self.detect_user_scroll();
        // 打开后主动抢一次焦点。
        //
        // 为什么必须在这里做：`open_window` 的 root 构建回调里调
        // `focus.focus(window)` 太早了 —— 那时窗口还没显示，焦点请求会被丢弃。
        // 结果是「窗口打开了但没人接收按键」，用户表现为「打字没反应」。
        //
        // 只做一次（`pending_focus`），否则每次渲染都抢焦点会打断用户切窗口。
        if self.pending_focus {
            self.pending_focus = false;
            let editor = cx.weak_entity();
            window.on_window_should_close(cx, move |window, cx| {
                editor
                    .update(cx, |e, cx| {
                        if e.dirty || e.saving || e.file_prompt {
                            e.request_file_action(
                                FileAction::Close(window.window_handle()),
                                window,
                                cx,
                            );
                            false
                        } else {
                            true
                        }
                    })
                    .unwrap_or(true)
            });
            if !self.focus.is_focused(window) {
                window.activate_window();
                self.focus.focus(window);
            }
        }
        if self.pending_font_focus {
            self.pending_font_focus = false;
            if let Some(picker) = self.font_picker.as_ref() {
                picker.query.read(cx).focus.focus(window);
            }
        }

        // 失焦 = 组字一定已经结束（系统会自己收掉组字状态，但 gpui 的
        // Windows 后端不一定转达过来）。不在这里清掉 `marked`，
        // 窗口就可能在重新获得焦点后一直被认为「正在组字」——
        // 那时**所有按键都会被转交给输入法**，Ctrl+Z / Ctrl+A / Delete
        // 全部失灵。宁可多清一次。
        let now_focused = self.focus.is_focused(window);
        if self.focused && !now_focused {
            self.doc.end_undo_group();
            self.marked = None;
            self.marked_text = None;
            self.marked_cursor = None;
        }
        if self.focused != now_focused {
            self.reset_caret_blink();
            // 失焦期间光标不推进也不绘制；重新拿到焦点时立刻常亮。

        }
        self.focused = now_focused;
        self.ensure_blink_timer(cx);

        // 主题过渡动画：朝**固定的目标主题**按帧插值（见字段注释的两条铁律）。
        if let Some((from, target, left)) = self.theme_anim.clone() {
            let raw = 1.0 - left as f32 / THEME_ANIM_FRAMES as f32; // 0→1
            let t = (raw * raw * (3.0 - 2.0 * raw)).clamp(0.0, 1.0); // smoothstep
            let typography = self.theme.typography.clone();
            self.theme = from.blend(&target, t);
            self.theme_epoch += 1;
            let left = left.saturating_sub(1);
            if left == 0 {
                self.theme = target;
                self.theme_anim = None;
            } else {
                self.theme_anim = Some((from, target, left));
            }
            self.theme.typography = typography;
        }

        // 侧栏展开/收起：本帧采样一次，面板与正文平移读同一个值。播着就要
        // 下一帧；播完的这一帧布局提交到终态（一次重排），平移归零 ——
        // 两者抵消，正文不跳。播完不再要帧。
        {
            let now = std::time::Instant::now();
            let running = self.sidebar_reveal.running(now);
            if running {
                window.request_animation_frame();
            }
            self.sidebar_t = if running {
                self.sidebar_reveal.value(now)
            } else if self.sidebar {
                1.0
            } else {
                0.0
            };
            self.sidebar_leaving = !self.sidebar && running;
            if !running {
                self.sidebar_layout_open = self.sidebar;
            }
            let slot = self.sidebar_w + SIDEBAR_DRAG_W;
            let layout_t = if self.sidebar_layout_open { 1.0 } else { 0.0 };
            // 分栏视图两栏各占一半、不是居中单栏，平移对不上终态，只做提交。
            self.doc_shift_x = if self.view_mode == ViewMode::Split {
                0.0
            } else {
                (self.sidebar_t - layout_t) * slot / 2.0
            };
        }

        // **选区不再切源码态**（2026-11-22 改，推翻旧的「选中 → 源码态」）：
        // 旧的规则是「选区非空 → 全文档显示源码」，拖选扫过哪里哪里就
        // 变源码、重新折行 —— 内容跳来跳去，用户明确要求 Typora 那种
        // 「舒服的选中」。源码态现在只属于源码视图；编辑视图选中期间
        // 保持渲染态，标记露出只跟**锚点行**走（见 `Doc::reveal_at`）。
        // 复制语义不受影响：复制走的本来就是源码区间。
        let want_source_markers = self.view_mode == ViewMode::Source;
        if self.doc.show_all_markers != want_source_markers {
            self.doc.set_show_all_markers(want_source_markers);
        }
    }

    /// 每帧同步标签栏进场、内容区宽度、视口高度与可见媒体。
    fn sync_layout_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab_bar_visible = self.tabs.len() > 1;
        if tab_bar_visible && !self.tabbar_was_visible {
            self.tabbar_enter_seq += 1;
        }
        self.tabbar_was_visible = tab_bar_visible;
        // 标签数变多且停在新开的那个上 = 新标签进场。
        if self.tabs.len() > self.tab_count_seen && self.tab_count_seen > 0 {
            self.tab_enter = Some((self.active_tab, std::time::Instant::now()));
        }
        self.tab_count_seen = self.tabs.len();

        // 内容区宽度 = 窗口宽 - 侧栏宽 - 拖拽条宽。
        //
        // 之前一律用 `window.viewport_size().width`，侧栏展开后就比
        // 实际可用宽度大 216px：长段落右侧被截断，表格压到段落上。
        //
        // 现在侧栏宽是**用户拖出来的**（`self.sidebar_w`），不能再写死
        // `SIDEBAR_W` —— 否则侧栏变宽了、正文还按旧宽度折行，表格与段落
        // 就会互相压（这个 bug 在写死常量的版本里存在过，只是没人拖动，
        // 所以没暴露）。拖拽条那 6px 也要扣：它是 flex 行里的一个子项，
        // 不扣的话正文区域会比实际宽 6px，右边少折一行字。
        let sidebar_w = if self.sidebar_layout_open {
            self.sidebar_w + SIDEBAR_DRAG_W
        } else {
            0.0
        };
        self.window_width = f32::from(window.viewport_size().width);
        let split_scale = if self.view_mode == ViewMode::Split { 0.5 } else { 1.0 };
        let area_w = ((f32::from(window.viewport_size().width) - sidebar_w) * split_scale).max(240.0);
        self.content_area_width = area_w;

        // 侧栏章节同步：**每次渲染前**按视口上部 1/3 重算当前章节。
        //
        // 放在这里而不是滚动事件里，是因为滚动来源有四条（滚轮、滚动条、
        // 方向键、中键拖拽），逐个挂钩子必然漏掉一条。渲染是它们最终的
        // 汇合点。这里只写字段、**不 notify**（在 render 里 notify 会
        // 死循环），而滚动本身已经触发重绘了。
        self.update_active_outline();

        // 内容区宽度变了要同步给排版，否则折行位置会错
        let want = crate::doc_view::body_width(px(area_w), &self.theme, self.show_line_numbers);
        self.content_width = want;
        let mut p = self.doc.params();
        if (want - p.content_width).abs() > 0.5 || p.body_size != self.theme.typography.body_size {
            p.content_width = want;
            p.body_size = self.theme.typography.body_size;
            self.doc.set_params(p);
        }

        // **真正的视口高度**：滚动容器里子元素的 bounds.size.height 是
        // 「整篇文档那么高」，拿它当视口会让 visible_range 一次返回所有行
        // （大文档直接卡死），也会让 scroll_caret_into_view 永远不滚动。
        //
        // 内容区上面有多少东西要扣多少：标题栏、标签条、横幅、查找面板、
        // 格式工具栏。它们和滚动条 / 分栏点击用的是**同一份**高度
        // （`content_top_y`）—— 各算各的就会出现「视口比实际高一段」，
        // 表现为滚到底时最后几行被别的栏挡住、光标跟随也一起偏。
        self.viewport_height =
            (f32::from(window.viewport_size().height) - self.content_top_y()).max(1.0);

        self.sync_media_heights_anchored();
        let range = self.doc.visible_range(
            (-f32::from(self.scroll.offset().y) - PAD_TOP).max(0.0),
            self.viewport_height,
            4,
        );
        let mut owners: Vec<_> = self.doc.layout().lines[range]
            .iter()
            .map(|line| line.block_index)
            .collect();
        owners.sort_unstable();
        owners.dedup();
        // 只在可见块真的拿到了新的媒体尺寸时才再同步一次 —— 之前无条件
        // 连调两遍，第二遍把同一份高度表整个重算并重写。
        if self.request_visible_media(&owners, cx) {
            self.sync_media_heights_anchored();
        }
    }

    /// 调试用环境变量：`ANTHEIA_CARET` / `ANTHEIA_SCROLL` 启动时定位（各只生效一次）。
    fn apply_debug_env(&mut self) {
        if let Ok(v) = std::env::var("ANTHEIA_CARET")
            && let Ok(off) = v.parse::<usize>()
            && !self.caret_applied
        {
            self.caret_applied = true;
            let off = off.min(self.doc.len());
            self.doc.set_selection_raw(Selection::caret(off));
        }

        if let Ok(v) = std::env::var("ANTHEIA_SCROLL")
            && let Ok(target) = v.parse::<f32>()
            && !self.scroll_applied
        {
            self.scroll_applied = true;
            self.scroll
                .set_offset(point(self.scroll.offset().x, px(target)));
        }
    }
}
