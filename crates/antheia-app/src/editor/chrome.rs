//! 滚动条、链接编辑与统计浮层。

use super::*;
use gpui::div;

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
                .rounded(px(theme.radius_md))
                .shadow_lg()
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
                // 进场：`fast` 淡入 + 2px 落位（与右键菜单同一档）。
                .with_animation("link-popup-in", crate::motion::enter(), move |d, t| {
                    d.opacity(t).top(px(py_ - 2.0 * (1.0 - t)))
                })
                .into_any_element(),
        )
    }

    /// 「已选 N 字」：选区非空且小于 64KB 时在 UI 线程同步数，按
    /// （选区, revision）缓存，同一帧反复渲染不重算。更大的选区不报。
    pub(crate) fn refresh_selection_chars(&mut self) {
        const MAX_SELECTION_BYTES: usize = 64 * 1024;
        let range = self.doc.selection().range();
        if range.is_empty() || range.len() >= MAX_SELECTION_BYTES {
            self.selection_chars = None;
            return;
        }
        let revision = self.doc.revision();
        if self
            .selection_chars
            .as_ref()
            .is_some_and(|(r, rev, _)| *r == range && *rev == revision)
        {
            return;
        }
        let count =
            crate::word_stats::count_selection(self.doc.rope().byte_slice(range.clone()));
        self.selection_chars = Some((range, revision, count));
    }

    /// 状态区文案：「已选 N 字」或「N 字」。
    pub(crate) fn stats_label(&self) -> Option<String> {
        if let Some((_, _, n)) = self.selection_chars {
            return Some(format!("已选 {n} 字"));
        }
        self.word_stats.as_ref().map(|s| s.label())
    }

    /// 点字数区：开 / 关统计卡。
    pub(crate) fn toggle_stats_card(&mut self, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        if self.show_stats && !self.stats_closing {
            self.close_stats_card(cx);
            return;
        }
        self.stats_seq += 1;
        self.stats_anchor = at;
        self.stats_closing = false;
        self.stats_close_task = None;
        self.show_stats = true;
        cx.notify();
    }

    /// 收起统计卡：`micro` 退场（比进场快约 30%），播完摘掉。
    pub(crate) fn close_stats_card(&mut self, cx: &mut Context<Self>) {
        if !self.show_stats || self.stats_closing {
            return;
        }
        self.stats_closing = true;
        let seq = self.stats_seq;
        self.stats_close_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(crate::motion::MICRO)
                .await;
            this.update(&mut cx.clone(), |e, cx| {
                if e.stats_seq == seq {
                    e.show_stats = false;
                    e.stats_closing = false;
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    /// 统计卡：上两行大号数字（字数、词数 / 段落、阅读时长），下面一行小号
    /// 结构计数（标题、图片、表格、链接）。没有说明文字，数字下只写名称。
    pub(super) fn render_stats_card(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !self.show_stats {
            return None;
        }
        const WIDTH: f32 = 248.0;
        const HEIGHT: f32 = 196.0;
        const MARGIN: f32 = 8.0;
        let theme = &self.theme;
        let stats = self.word_stats.unwrap_or_default();
        let font = self.fonts.body.family.clone();
        let text = crate::theme_bridge::hsla(theme.text);
        let faint = crate::theme_bridge::hsla(theme.text_faint);
        let border = crate::theme_bridge::hsla(theme.border);
        let closing = self.stats_closing;
        let seq = self.stats_seq as usize;

        let viewport = window.viewport_size();
        // 右缘对齐指针附近，夹进窗口；挂在字数区下方。
        let x = (f32::from(self.stats_anchor.x) - WIDTH + 40.0)
            .min(f32::from(viewport.width) - WIDTH - MARGIN)
            .max(MARGIN);
        let y = (f32::from(self.stats_anchor.y) + 16.0)
            .min(f32::from(viewport.height) - HEIGHT - MARGIN)
            .max(MARGIN);

        let cell = |value: String, caption: &'static str, big: bool| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .min_w_0()
                .child(
                    div()
                        .text_size(px(if big { 22.0 } else { 15.0 }))
                        .line_height(px(if big { 28.0 } else { 20.0 }))
                        .text_color(text)
                        .whitespace_nowrap()
                        .child(value),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(faint)
                        .child(caption),
                )
        };
        let grid = |cols: usize, cells: Vec<gpui::Div>| {
            div()
                .grid()
                .grid_cols(cols as u16)
                .gap_x(px(12.0))
                .gap_y(px(12.0))
                .children(cells)
        };
        let s = stats.structure;
        let big = grid(
            2,
            vec![
                cell(stats.chars.to_string(), "字数", true),
                cell(stats.words.to_string(), "词数", true),
                cell(s.paragraphs.to_string(), "段落", true),
                cell(stats.reading_text(), "阅读时长", true),
            ],
        );
        let small = grid(
            4,
            vec![
                cell(s.headings.to_string(), "标题", false),
                cell(s.images.to_string(), "图片", false),
                cell(s.tables.to_string(), "表格", false),
                cell(s.links.to_string(), "链接", false),
            ],
        );
        let card = div()
            .id("antheia-stats-card")
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(WIDTH))
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .rounded(px(self.theme.radius_md))
            .border_1()
            .border_color(border)
            .bg(crate::theme_bridge::hsla(theme.surface))
            .shadow_lg()
            .font_family(font)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(big)
            .child(div().h(px(1.0)).bg(border))
            .child(small);
        let card = if closing {
            card.with_animation(
                ("stats-card-out", seq),
                crate::motion::exit(),
                move |d, t| d.opacity(1.0 - t).top(px(y - 2.0 * t)),
            )
            .into_any_element()
        } else {
            card.with_animation(
                ("stats-card-in", seq),
                crate::motion::enter(),
                move |d, t| d.opacity(t).top(px(y - 2.0 * (1.0 - t))),
            )
            .into_any_element()
        };
        // 背板：点卡片外任何地方只收卡片（这一下不落到下面）。退场中不拦。
        let layer = div()
            .absolute()
            .size_full()
            .when(!closing, |d| {
                d.occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|e, _, _, cx| {
                            e.close_stats_card(cx);
                            cx.stop_propagation();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|e, _, _, cx| {
                            e.close_stats_card(cx);
                            cx.stop_propagation();
                        }),
                    )
            })
            .child(card);
        Some(gpui::deferred(layer).with_priority(2).into_any_element())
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
