//! 滚动条、链接编辑与统计浮层。

use super::*;

impl Editor {
    /// 无框窗口下不依赖系统主题滚动条。GPUI 负责滚轮与滚动范围，
    /// 这里补一个始终可见的细滚动条。
    ///
    /// ## 拖动是怎么实现的（以及为什么之前拖不动）
    ///
    /// 原实现只有滑块的 `on_mouse_down` —— 按下去时**跳一次**，之后鼠标
    /// 再怎么移动都不会更新，因为压根没有 `on_mouse_move`。所以「按住滚动条
    /// 拖动」从来没有生效过，只有「点一下跳到那里」能用。
    ///
    /// 现在按下时记下**鼠标在滑块内部的偏移**（`scrollbar_drag`），移动时
    /// 用「鼠标位置 - 偏移」当新的滑块顶部，再反解成滚动距离。拖动过程中
    /// 保持偏移不变，滑块就不会跳到鼠标底下。
    ///
    /// ## 几何全部走 `scrollbar_metrics` / `scroll_for_thumb_top`
    ///
    /// 那两个纯函数互为逆运算，拖动时不会出现「拖到底但没到底」的偏差。
    pub(super) fn render_scrollbar(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        use crate::scrollbar::{MIN_THUMB_H, SCROLLBAR_W, scroll_for_thumb_top, scrollbar_metrics};

        // `ScrollHandle::bounds()` 属于上一轮布局，首帧经常还是 0；
        // 编辑器在渲染前已经算好了真实视口高度。
        let track_h = self.viewport_height.max(1.0);
        let content_h = self.doc.total_height();
        let scrolled = -f32::from(self.scroll.offset().y);
        let Some(m) = scrollbar_metrics(track_h, content_h, scrolled, track_h) else {
            // 内容装得下视口 → 不画滚动条（画一条满格滑块只是噪音）
            return gpui::div().into_any_element();
        };

        let theme = self.theme.clone();
        let editor = cx.entity();
        // 轨道在窗口坐标里的顶部：内容区上方还有标题栏和格式工具栏。
        let origin_y = self.scrollbar_origin_y();

        // 悬停/拖动时滑块更实，平时淡一些。
        let active = self.scrollbar_hover || self.scrollbar_drag.is_some();
        let thumb_alpha = if active { 1.0 } else { 0.65 };

        // ── 轨道 ─────────────────────────────────────
        let track = {
            let editor = editor.clone();
            let editor_down = editor.clone();
            gpui::div()
                .id("antheia-scrollbar-overlay")
                .absolute()
                .top(px(0.0))
                .right(px(1.0))
                .w(px(SCROLLBAR_W))
                .h(px(m.track_h))
                .on_hover(move |hovered, _window, cx| {
                    editor.update(cx, |e, cx| {
                        if e.scrollbar_hover != *hovered {
                            e.scrollbar_hover = *hovered;
                            cx.notify();
                        }
                    });
                })
                // 点轨道空白：把滑块中心移到点击处
                .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _window, cx| {
                    editor_down.update(cx, |e, cx| {
                        let in_track = f32::from(ev.position.y) - origin_y;
                        let want = scroll_for_thumb_top(
                            track_h,
                            content_h,
                            (in_track - m.thumb_h / 2.0).max(0.0),
                            m.track_h,
                        );
                        e.scroll
                            .set_offset(point(e.scroll.offset().x, px(-want)));
                        cx.stop_propagation();
                        cx.notify();
                    });
                })
        };

        // ── 滑块 ─────────────────────────────────────
        let thumb = {
            let editor_down = editor.clone();
            gpui::div()
                .id("antheia-scrollbar-thumb")
                .absolute()
                .top(px(m.thumb_top))
                .left(px(1.5))
                .w(px(SCROLLBAR_W - 3.0))
                .h(px(m.thumb_h.max(MIN_THUMB_H.min(m.track_h))))
                .rounded_full()
                // 滑块有专用 token：`scrollbar_thumb` 是按「在背景上达到
                // 3:1」直接定的不透明色，不是从 text_muted 合成出来的。
                .bg(gpui::Hsla {
                    a: thumb_alpha,
                    ..crate::theme_bridge::hsla(theme.scrollbar_thumb)
                })
                .cursor(gpui::CursorStyle::PointingHand)
                .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _window, cx| {
                    editor_down.update(cx, |e, cx| {
                        // 记下鼠标落在滑块内部的位置，拖动时保持
                        let in_track = f32::from(ev.position.y) - origin_y;
                        e.scrollbar_drag = Some(in_track - m.thumb_top);
                        cx.stop_propagation();
                        cx.notify();
                    });
                })
                // 拖动的**跟随**不在这里：`on_mouse_move` 只派发给光标
                // 悬停着的元素，而长文档里滑块只有十几像素高，鼠标一帧
                // 就能滑出它上一次渲染的位置 —— 之后 move 永远收不到，
                // 表现为「拖到一半停住、再也不跟手」。跟随逻辑在 body
                // 层（见 `render` 里的 on_mouse_move），松手收尾也在
                // body 层的 up 兜底里。
        };

        track.child(thumb).into_any_element()
    }

    /// 链接就地编辑浮层。
    ///
    /// 挂在窗口最顶层（和 tooltip 同级）—— 它必须浮在正文与侧栏之上，
    /// 否则会被 `overflow_y_scroll` 裁掉。
    pub(super) fn render_link_popup(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let (range, draft) = self.link_popup.clone()?;
        let theme = self.theme.clone();
        let editor = cx.entity();
        // hover 底色要 Rgba（和工具栏一致），不能直接塞 theme 的 Rgb token
        let hover_bg = crate::theme_bridge::hsla_alpha(theme.hover);

        // 位置：被编辑链接那一行的正下方。
        // 拿不到行几何时退到左上角，反正浮层会拦住交互。
        let (px_, py_) = self
            .rows
            .iter()
            .find(|r| r.box_.src_start <= range.start && range.end <= r.box_.src_end + 1)
            .map(|r| (r.box_.text_left + 40.0, r.box_.y_bottom() + 6.0))
            .unwrap_or((80.0, 80.0));

        let editor2 = editor.clone();
        let editor3 = editor.clone();
        Some(
            gpui::div()
                .id("antheia-link-popup")
                .absolute()
                .left(px(px_))
                .top(px(py_))
                .w(px(340.0))
                .p(px(10.0))
                .bg(crate::theme_bridge::hsla(theme.surface))
                .border_1()
                .border_color(crate::theme_bridge::hsla(theme.border))
                .rounded_md()
                .flex()
                .flex_col()
                .gap(px(6.0))
                // 拦截点击：别让浮层后面的正文收到点击
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    gpui::div()
                        .text_size(px(11.0))
                        .text_color(crate::theme_bridge::hsla(theme.text_faint))
                        .child("链接地址"),
                )
                .child(
                    gpui::div()
                        .id("antheia-link-input")
                        .w_full()
                        .h(px(26.0))
                        .px(px(8.0))
                        .border_1()
                        .border_color(crate::theme_bridge::hsla(theme.border))
                        .rounded_sm()
                        .text_size(px(12.0))
                        .text_color(crate::theme_bridge::hsla(theme.text))
                        // 光标：草稿末尾画一条竖线。
                        // 浮层不是真正的文本输入框（没有 FocusHandle），
                        // 靠这条线让用户知道「打字打到这里」。
                        .child(draft)
                        .child(
                            gpui::div()
                                .w(px(1.0))
                                .h(px(14.0))
                                .bg(crate::theme_bridge::hsla(theme.accent)),
                        ),
                )
                .child(
                    gpui::div()
                        .flex()
                        .gap(px(6.0))
                        .justify_end()
                        .child(
                            gpui::div()
                                .id("antheia-link-cancel")
                                .px(px(10.0))
                                .h(px(24.0))
                                .flex()
                                .items_center()
                                .rounded_sm()
                                .text_size(px(12.0))
                                .text_color(crate::theme_bridge::hsla(theme.text_muted))
                                .cursor(gpui::CursorStyle::PointingHand)
                                .hover(move |d| d.bg(hover_bg))
                                .on_click(move |_, _w, cx| {
                                    editor2.update(cx, |e, cx| e.close_link_popup(cx));
                                })
                                .child("取消"),
                        )
                        .child(
                            gpui::div()
                                .id("antheia-link-ok")
                                .px(px(10.0))
                                .h(px(24.0))
                                .flex()
                                .items_center()
                                .rounded_sm()
                                .text_size(px(12.0))
                                .text_color(crate::theme_bridge::hsla(theme.accent))
                                .cursor(gpui::CursorStyle::PointingHand)
                                .hover(move |d| d.bg(hover_bg))
                                .on_click(move |_, _w, cx| {
                                    editor3.update(cx, |e, cx| e.submit_link_popup(cx));
                                })
                                .child("确定"),
                        ),
                )
                .into_any_element(),
        )
    }

    /// 统计明细弹窗：点标题栏字数区弹出。四行明细，浅色浮层样式
    /// 与设置面板同族。点别处不关（它不是模态），再点字数区收起。
    pub(super) fn render_stats_popup(&mut self) -> impl gpui::IntoElement {
        let theme = &self.theme;
        let stats = self.word_stats.unwrap_or_default();
        let lines = self.doc.line_count();
        let chars = self.doc.len();
        let rows = [
            ("字符数（含空白）", chars.to_string()),
            ("字数（非空白）", stats.chars.to_string()),
            ("词数（西文）", stats.words.to_string()),
            ("行数", lines.to_string()),
            (
                "预计阅读",
                stats.label().rsplit('·').next().unwrap_or("").trim().to_string(),
            ),
        ];
        gpui::div()
            .absolute()
            .top(px(crate::editor::POPUP_TOP))
            .left(px(12.0))
            .rounded_md()
            .border_1()
            .border_color(crate::theme_bridge::hsla(theme.border))
            .bg(crate::theme_bridge::rgba(theme.surface, 0.96))
            .shadow_lg()
            .py(px(6.0))
            .child(
                gpui::div()
                    .px(px(10.0))
                    .pb(px(4.0))
                    .text_size(px(11.0))
                    .text_color(crate::theme_bridge::hsla(theme.text_faint))
                    .font_family(self.fonts.body.family.clone())
                    .child("文档统计"),
            )
            .children(rows.map(|(label, value)| {
                gpui::div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(24.0))
                    .px(px(10.0))
                    .py(px(2.0))
                    .text_size(px(12.0))
                    .font_family(self.fonts.body.family.clone())
                    .text_color(crate::theme_bridge::hsla(theme.text))
                    .child(label)
                    .child(
                        gpui::div()
                            .text_color(crate::theme_bridge::hsla(theme.text_muted))
                            .child(value),
                    )
            }))
    }

    pub(super) fn render_perf(&mut self, _cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = &self.theme;
        // 三行各管一件事（BACKLOG Debug 评估）：
        // 1. 帧概览 —— 早先只有这一行；
        // 2. 分段耗时 —— 「慢在 parse 还是 plan 还是 reindex」一.eye
        //    定位，数字本来就有，只是从来没显示过；
        // 3. 探针 —— measured 非零 = 每次按键在付实测行高过继的钱
        //    （P1 的活体探针）；rev/undo 看文档代数与撤销深度。
        let line2 = format!(
            "parse={} plan={} reindex={} µs",
            self.perf.parse_us, self.perf.plan_us, self.perf.reindex_us
        );
        let line3 = format!(
            "measured={} rev={} undo={} win={} shift={}",
            self.doc.measured_height_lines(),
            self.doc.revision(),
            self.doc.undo_depth(),
            self.recovery_slot,
            self.stab_shifts,
        );
        // PERF-09：四个缓存的命中率与驻留，一行放得下。只在角标可见
        // （开发者模式）时算，普通使用不付这个钱。
        let cache_line = self.perf.cache_summary(
            &self.syntax.stats,
            &self.inline_math.stats,
            &self.media.cache_stats(),
        );
        gpui::div()
            .absolute()
            .right(px(10.0))
            .bottom(px(10.0))
            .rounded_md()
            .px(px(8.0))
            .py(px(5.0))
            .bg(crate::theme_bridge::rgba(theme.surface, 0.92))
            .text_color(crate::theme_bridge::hsla(theme.text_muted))
            .text_size(px(11.0))
            .font_family(self.fonts.mono.family.clone())
            .child(self.perf.report())
            .child(gpui::div().child(line2))
            .child(gpui::div().child(line3))
            .child(gpui::div().child(cache_line))
    }
}
