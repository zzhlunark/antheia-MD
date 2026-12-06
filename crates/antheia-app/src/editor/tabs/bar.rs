//! 标签条渲染（`render_tab_bar`）。

use super::*;

impl Editor {
    /// 标题栏下面的标签条。只有 1 个标签时不渲染（见 `mod.rs` 的调用点）。
    ///
    /// 高度固定 30px：标签条是**永远在同一个位置**的东西，跟着内容
    /// 变高会让下面的正文每开一个 tab 就往上跳一下。
    ///
    /// 高度是常量（[`Self::TAB_BAR_H`]）：分栏源码窗的点击换算要从
    /// 窗口坐标推出列表顶，布局与换算必须同源。
    pub(crate) fn render_tab_bar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl gpui::IntoElement {
        let theme = self.theme.clone();
        let fonts = self.fonts.clone();
        let labels = self.tab_labels();
        let editor = cx.entity();
        let bar_seq = self.tabbar_enter_seq;
        let now = std::time::Instant::now();
        let fast = |at: std::time::Instant| {
            crate::motion::progress(now - at, crate::motion::FAST, crate::motion::ease_out_cubic)
        };
        // 进出场进度；播完即清，不再要帧。
        let enter = self.tab_enter.map(|(i, at)| (i, fast(at))).filter(|(_, t)| *t < 1.0);
        let leave = self
            .tab_leave
            .clone()
            .map(|(i, name, at)| (i, name, fast(at)))
            .filter(|(_, _, t)| *t < 1.0);
        if enter.is_none() {
            self.tab_enter = None;
        }
        if leave.is_none() {
            self.tab_leave = None;
        }

        // 一个标签的外壳：进出场只改它的最大宽度与不透明度（标签条内的
        // 布局，正文几何不受影响）。
        let shell = |id: SharedString, shown: f32| {
            gpui::div()
                .id(id)
                .flex_shrink_0()
                .h(px(22.0))
                .px(px(8.0))
                .rounded(px(theme.radius_sm))
                .flex()
                .items_center()
                .gap_1()
                .max_w(px(TAB_MAX_W * shown))
                .opacity(shown)
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(12.0))
                .font_family(fonts.body.family.clone())
        };

        let mut tabs: Vec<gpui::AnyElement> = Vec::with_capacity(labels.len() + 1);
        for (i, (name, dirty, active)) in labels.into_iter().enumerate() {
            let t = &theme;
            let click_ed = editor.clone();
            let close_ed = editor.clone();
            let shown = match enter {
                Some((k, p)) if k == i => p,
                _ => 1.0,
            };
            let hover_bg = crate::theme_bridge::hsla_alpha(t.hover);
            tabs.push(
                shell(SharedString::from(format!("tab-{i}")), shown)
                    .cursor(gpui::CursorStyle::PointingHand)
                    // 活动标签：底色更亮 + 下面那条会滑的强调色下划线。
                    .when(active, |d| d.bg(hover_bg))
                    .hover(move |d| d.bg(hover_bg))
                    .text_color(crate::theme_bridge::hsla(if active { t.text } else { t.text_muted }))
                    .child(gpui::div().flex_1().min_w_0().overflow_hidden().child(name))
                    // 脏标记：一个圆点。
                    .when(dirty, |d| {
                        d.child(
                            gpui::div()
                                .size(px(6.0))
                                .rounded_full()
                                .flex_shrink_0()
                                .bg(crate::theme_bridge::hsla(t.accent)),
                        )
                    })
                    .child(
                        gpui::div()
                            .id(SharedString::from(format!("tab-close-{i}")))
                            .cursor(gpui::CursorStyle::PointingHand)
                            .flex_shrink_0()
                            .size(px(16.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(t.radius_sm))
                            .hover(move |d| d.bg(hover_bg))
                            .child(
                                gpui::svg()
                                    .path("icons/x.svg")
                                    .size(px(12.0))
                                    .text_color(crate::theme_bridge::hsla(t.text_faint)),
                            )
                            .on_click(move |_, window, cx| {
                                // 必须拦住：否则会冒泡成「切换到这一页」
                                cx.stop_propagation();
                                close_ed.update(cx, |e, cx| {
                                    e.request_close_tab(i, Some(window), cx)
                                });
                            }),
                    )
                    .on_click(move |_, _, cx| {
                        click_ed.update(cx, |e, cx| e.switch_tab(i, cx));
                    })
                    .into_any_element(),
            );
        }
        // 刚关掉的标签：原位收窄淡出，不接事件。
        let ghost_at = leave.as_ref().map(|(i, ..)| (*i).min(tabs.len()));
        if let Some((_, name, p)) = &leave {
            tabs.insert(
                ghost_at.unwrap_or(0),
                shell("tab-leaving".into(), 1.0 - p)
                    .text_color(crate::theme_bridge::hsla(theme.text_muted))
                    .child(name.clone())
                    .into_any_element(),
            );
        }

        // 活动下划线：读上一帧量到的标签矩形，横向位置与宽度都插值（`fast`），
        // 切换 / 开关标签时从当前位置滑过去，播完停帧。
        let active_child = self.active_tab + usize::from(ghost_at.is_some_and(|g| g <= self.active_tab));
        if let (Some(first), Some(b)) = (self.tab_bounds.first(), self.tab_bounds.get(active_child)) {
            let x = f32::from(b.origin.x - first.origin.x) + 8.0;
            let w = (f32::from(b.size.width) - 16.0).max(0.0);
            if self.tab_indicator_w.target() == 0.0 {
                self.tab_indicator_x.snap(x);
                self.tab_indicator_w.snap(w);
            } else {
                let ease = crate::motion::ease_out_cubic;
                self.tab_indicator_x.set(x, crate::motion::FAST, ease, now);
                self.tab_indicator_w.set(w, crate::motion::FAST, ease, now);
            }
        }
        let ind_x = crate::motion::sample(&self.tab_indicator_x, window);
        let ind_w = crate::motion::sample(&self.tab_indicator_w, window);
        if enter.is_some() || leave.is_some() {
            window.request_animation_frame();
        }
        let measure_ed = editor.clone();
        let strip = gpui::div()
            .relative()
            .h_full()
            .flex()
            .items_center()
            .gap_1()
            .children(tabs)
            .child(
                gpui::div()
                    .absolute()
                    .left(px(ind_x))
                    .bottom(px((TAB_BAR_H - 1.0 - 22.0) / 2.0))
                    .w(px(ind_w))
                    .h(px(2.0))
                    .rounded(px(1.0))
                    .bg(crate::theme_bridge::hsla(theme.accent)),
            )
            .on_children_prepainted(move |bounds, _, cx| {
                measure_ed.update(cx, |e, _| e.tab_bounds = bounds);
            });

        // 栏首次出现：整条淡入 + 上滑（id 带进场序号）。
        gpui::div()
            .id("antheia-tab-bar")
            .h(px(TAB_BAR_H))
            .flex()
            .items_center()
            .px(px(8.0))
            .border_b_1()
            .border_color(crate::theme_bridge::hsla(theme.border))
            .bg(crate::theme_bridge::hsla(theme.surface))
            .overflow_hidden()
            .child(strip)
            .with_animation(("tab-bar", bar_seq), crate::motion::enter(), |d, t| {
                d.opacity(t).mt(px(crate::motion::ENTER_SHIFT * (1.0 - t)))
            })
    }
}
