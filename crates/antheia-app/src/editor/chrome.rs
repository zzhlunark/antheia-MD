//! 窗口装饰：标题栏、滚动条、链接气泡、视图模式按钮、保存状态、性能角标。
//!
//! ## 为什么单独一个文件
//!
//! 这里全是**只读绘制** —— 除了标题栏上的按钮回调，没有一行改动文档。
//! 它们合起来占了七百行，留在主文件里会让「按键怎么处理」那段
//! 被推到很远的地方。
//!
//! ## 标题栏为什么在这里而不在 main
//!
//! 它需要读 `self.doc`（未保存标记）、`self.path`（文件名）和一堆
//! 视图状态。挪出去就得把这些状态再复制一份出来，反而更难维护。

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

    pub(super) fn render_titlebar(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        // clone 而不是借用：下面会调 self.render_save_status_button(cx)
        // 这类 &mut self 的方法，借用会和它们冲突。
        let theme = self.theme.clone();
        let name = self
            .path
            .as_ref()
            .map(|p| {
                p.file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default()
            })
            .unwrap_or_else(|| "未命名".to_string());
        let editor = cx.entity();
        gpui::div()
            .flex()
            .items_center()
            .h(px(34.0))
            .px(px(14.0))
            .bg(crate::theme_bridge::hsla(theme.surface))
            .border_b_1()
            .border_color(crate::theme_bridge::hsla(theme.border))
            // 侧栏开关按钮。
            //
            // 不能只靠快捷键：键位要么在某个平台上没注册、要么用户根本不知道，
            // 那样侧栏就等于不存在。给一个**看得见的按钮**才是可靠的入口
            // —— Typora 也是把开关放在标题栏最左边。
            .child({
                // 侧栏开关的气泡 tooltip：状态驱动（`hover_tip`），见
                // `icons::bubble` 的注释 —— deferred 里解析不到 group 状态。
                let sidebar_tip_on = self.tip_on("antheia-sidebar-toggle");
                gpui::div()
                    .id("tipwrap-sidebar")
                    .relative()
                    .flex_shrink_0()
                    .on_hover(Self::tip_watcher(&cx.entity(), "antheia-sidebar-toggle"))
                    .child({
                        let editor = cx.entity();
                        gpui::div()
                            .id("antheia-sidebar-toggle")
                            .cursor(gpui::CursorStyle::PointingHand)
                            .w(px(26.0))
                            .h(px(22.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .text_color(crate::theme_bridge::hsla(if self.sidebar {
                                theme.accent
                            } else {
                                theme.text_faint
                            }))
                            // 三条横线（汉堡）
                            .child(
                                gpui::svg()
                                    .path("icons/panel-left.svg")
                                    .size(px(16.0))
                                    .text_color(crate::theme_bridge::hsla(if self.sidebar {
                                        theme.accent
                                    } else {
                                        theme.text_faint
                                    })),
                            )
                            .text_size(px(14.0))
                            .on_click(move |_, _w, cx| {
                                editor.update(cx, |e, cx| {
                                    e.sidebar = !e.sidebar;
                                    e.settings.sidebar = e.sidebar;
                                    crate::session::save(&e.settings);
                                    if e.sidebar {
                                        e.refresh_sidebar();
                                    }
                                    cx.notify();
                                });
                            })
                    })
                    .when(sidebar_tip_on, |d| {
                        d.child(crate::icons::bubble(
                            "切换侧栏",
                            crate::theme_bridge::tip_colors(&theme),
                        ))
                    })
            })
            .child(
                gpui::div()
                    .text_color(crate::theme_bridge::hsla(theme.text_muted))
                    .text_size(px(12.5))
                    .font_family(self.fonts.body.family.clone())
                    .child(name),
            )
            // 字数统计：后台去抖算出来的缓存值，标题栏只读不卡顿。
            // 悬停给出「字 / 词」的口径（`WORD_STATS_TIP`），
            // 点击弹出统计明细，再点收起。
            .child(
                gpui::div()
                    .id("antheia-word-stats")
                    .relative()
                    .px(px(10.0))
                    .cursor(gpui::CursorStyle::PointingHand)
                    .text_color(crate::theme_bridge::hsla(theme.text_faint))
                    .text_size(px(11.5))
                    .font_family(self.fonts.body.family.clone())
                    .on_hover(Self::tip_watcher_with(
                        &editor,
                        "antheia-word-stats",
                        WORD_STATS_TIP,
                    ))
                    .on_click({
                        let editor = editor.clone();
                        move |_, _, cx| {
                            editor.update(cx, |e, cx| {
                                e.show_stats = !e.show_stats;
                                cx.notify();
                            });
                        }
                    })
                    .children(self.word_stats.as_ref().map(|s| s.label())),
            )
            // 中间空白区负责拖动无边框窗口；按钮本身仍由 GPUI 事件接管，
            // 这样关闭操作会经过脏文档确认，而不会绕过编辑器的保存流程。
            .child(
                gpui::div()
                    .flex_1()
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            // ── 工具栏：快捷键功能的可见入口 ────────────────
            // 每个按钮对应一个**已经存在**的快捷键，不是第二套命令；
            // 开关类（主题）的状态都在 settings 里，重启后原样恢复。
            // 悬停有平滑 tooltip；执行路径与命令面板 / 快捷键完全同源。
            .child({
                let muted = crate::theme_bridge::hsla(theme.text_muted);
                let hover_bg = crate::theme_bridge::hsla_alpha(theme.hover);
                // 走主题 token：tooltip 配色成套取。
                // 注意别叫 `tip` —— 这个块里 `tip` 是按钮的文案变量。
                let tip_colors = crate::theme_bridge::tip_colors(&theme);
                let sep = || {
                    gpui::div()
                        .w(px(1.0))
                        .h(px(14.0))
                        .mx(px(4.0))
                        .bg(crate::theme_bridge::hsla(theme.border))
                };
                let dark = self.theme.appearance == Appearance::Dark;
                gpui::div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .mr(px(8.0))
                    // 打开文件。只在命令面板 / 快捷键里能开文件太隐蔽了，
                    // 标题栏必须有可见入口（与保存按钮对称）。
                    .child({
                        let ed = editor.clone();
                        crate::icons::icon_button(
                            "tb-open",
                            "folder-open",
                            "打开文件（Ctrl+O）",
                            muted,
                            hover_bg,
                            24.0,
                            self.tip_on("tb-open"),
                            tip_colors,
                            Self::tip_watcher(&editor, "tb-open"),
                        )
                        .on_click(move |_, _, cx| ed.update(cx, |e, cx| e.choose_file(cx)))
                    })
                    .child({
                        let ed = editor.clone();
                        crate::icons::icon_button("tb-undo", "undo-2", "撤销（Ctrl+Z）", muted, hover_bg, 24.0,
                                self.tip_on("tb-undo"),
                        tip_colors, Self::tip_watcher(&editor, "tb-undo"))
                            .on_click(move |_, _, cx| ed.update(cx, |e, cx| e.undo(cx)))
                    })
                    .child({
                        let ed = editor.clone();
                        crate::icons::icon_button("tb-redo", "redo-2", "重做（Ctrl+Shift+Z）", muted, hover_bg, 24.0,
                                self.tip_on("tb-redo"),
                        tip_colors, Self::tip_watcher(&editor, "tb-redo"))
                            .on_click(move |_, _, cx| ed.update(cx, |e, cx| e.redo(cx)))
                    })
                    .child(sep())
                    .child({
                        let ed = editor.clone();
                        crate::icons::icon_button("tb-find", "search", "查找 / 替换（Ctrl+F）", muted, hover_bg, 24.0,
                                self.tip_on("tb-find"),
                        tip_colors, Self::tip_watcher(&editor, "tb-find"))
                            .on_click(move |_, window, cx| {
                                ed.update(cx, |e, cx| e.open_search(false, window, cx))
                            })
                    })
                    .child(sep())
                    .child({
                        let ed = editor.clone();
                        crate::icons::icon_button("tb-html", "code", "导出 HTML（Ctrl+Shift+E）", muted, hover_bg, 24.0,
                                self.tip_on("tb-html"),
                        tip_colors, Self::tip_watcher(&editor, "tb-html"))
                            .on_click(move |_, _, cx| ed.update(cx, |e, cx| e.export_file(false, cx)))
                    })
                    .child({
                        let ed = editor.clone();
                        crate::icons::icon_button("tb-pdf", "file-text", "导出 PDF（Ctrl+Shift+P）", muted, hover_bg, 24.0,
                                self.tip_on("tb-pdf"),
                        tip_colors, Self::tip_watcher(&editor, "tb-pdf"))
                            .on_click(move |_, _, cx| ed.update(cx, |e, cx| e.export_file(true, cx)))
                    })
                    .child(sep())
                    .child({
                        let ed = editor.clone();
                        let (icon, tip) = if dark {
                            ("sun", "切换浅色主题（Ctrl+Shift+T）")
                        } else {
                            ("moon", "切换深色主题（Ctrl+Shift+T）")
                        };
                        crate::icons::icon_button("tb-theme", icon, tip, muted, hover_bg, 24.0,
                                self.tip_on("tb-theme"),
                        tip_colors, Self::tip_watcher(&editor, "tb-theme"))
                            .on_click(move |_, _, cx| {
                                ed.update(cx, |e, cx| {
                                    e.toggle_theme(cx);
                                    e.settings.dark_theme =
                                        e.theme.appearance == Appearance::Dark;
                                    crate::session::save(&e.settings);
                                });
                            })
                    })
                    .child({
                        let ed = editor.clone();
                        crate::icons::icon_button("tb-settings", "settings", "设置（Ctrl+,）", muted, hover_bg, 24.0,
                                self.tip_on("tb-settings"),
                        tip_colors, Self::tip_watcher(&editor, "tb-settings"))
                            .on_click(move |_, _, cx| {
                                ed.update(cx, |e, cx| {
                                    e.show_settings = !e.show_settings;
                                    cx.notify();
                                });
                            })
                    })
            })
                        // 保存状态 = 图标 + 状态点；点它**只保存**，不再顺带切换
            // 自动保存（自动保存是设置项，见 render_settings）。
            .child(self.render_save_status_button(cx))
            // 视图模式 = 一个图标，点一下循环切换四态。
            .child(self.render_view_mode_button(cx))
            // 无边框窗口也要保留平台最基本的两个控制：最小化与关闭。
            // 关闭按钮走 request_file_action，确保未保存文档仍会弹确认框。
            .child({
                let faint = crate::theme_bridge::hsla(theme.text_faint);
                gpui::div()
                    .id("antheia-window-minimize")
                    .cursor(gpui::CursorStyle::PointingHand)
                    .w(px(30.0))
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .text_color(faint)
                    .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                    .child("—")
                    .on_click(move |_, window, _cx| window.minimize_window())
            })
            // 最大化 / 还原（BACKLOG P3）：无边框窗口一直没有这个按钮，
            // 双击标题栏之外没有别的入口。`zoom_window` 是切换语义；
            // 图标随窗口状态切（□ = 最大化，❐ = 还原）。
            .child({
                let maximized = self.window_maximized;
                let faint = crate::theme_bridge::hsla(theme.text_faint);
                gpui::div()
                    .id("antheia-window-maximize")
                    .cursor(gpui::CursorStyle::PointingHand)
                    .w(px(30.0))
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .text_color(faint)
                    .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                    .child(
                        gpui::svg()
                            .path(if maximized {
                                "icons/copy.svg"
                            } else {
                                "icons/maximize.svg"
                            })
                            .size(px(12.0))
                            .text_color(faint),
                    )
                    .on_click(move |_, window, _cx| window.zoom_window())
            })
            .child({
                let editor = cx.entity();
                gpui::div()
                    .id("antheia-window-close")
                    .cursor(gpui::CursorStyle::PointingHand)
                    .w(px(30.0))
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .hover(|d| d.bg(crate::theme_bridge::hsla(theme.danger)))
                    .child(
                        gpui::svg()
                            .path("icons/x.svg")
                            .size(px(14.0))
                            .text_color(crate::theme_bridge::hsla(theme.text_faint)),
                    )
                    .on_click(move |_, window, cx| {
                        editor.update(cx, |e, cx| {
                            e.request_file_action(
                                FileAction::Close(window.window_handle()),
                                window,
                                cx,
                            );
                        });
                    })
            })
    }

    /// 标题栏的**视图模式按钮**：一个图标，点一下按
    /// 编辑 → 源码 → 分栏 → 阅读 → 编辑 循环。
    ///
    /// 之前这里是文字标签（「编辑」「源码」…）。视图模式是个开关，
    /// 不是数据，用文字既占地方又把视线从正文上拉走；而且中文/英文
    /// 标签宽度还不一样。图标 + tooltip 说明当前模式，信息一点不少。
    ///
    /// 图标的 `text_color` 用强调色，让用户一眼看出这是个**可点的状态**
    /// 而不是纯装饰。
    pub(super) fn render_view_mode_button(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = self.theme.clone();
        let editor = cx.entity();
        let mode = self.view_mode;
        let accent = crate::theme_bridge::hsla(theme.accent);
        let hover_bg = crate::theme_bridge::hsla_alpha(theme.hover);
        // tooltip 只写「模式名 + 快捷键」，不解释这个模式干什么 ——
        // 说明性文字看过一次就不再需要，悬停时反而挡视线。
        let tip: &'static str = match mode {
            ViewMode::Edit => "编辑视图（Ctrl+1）",
            ViewMode::Source => "源码视图（Ctrl+2）",
            ViewMode::Split => "分栏视图（Ctrl+4）",
            ViewMode::Read => "阅读视图（Ctrl+3）",
        };
        gpui::div()
            .id("antheia-mode")
            .relative()
            .flex_shrink_0()
            .on_hover(Self::tip_watcher_with(&editor, "antheia-mode", tip))
            .child(
                gpui::div()
                    .id("antheia-mode-btn")
                    .cursor(gpui::CursorStyle::PointingHand)
                    .w(px(24.0))
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .hover(move |d| d.bg(hover_bg))
                    .child(
                        gpui::svg()
                            .path(format!("icons/{}.svg", mode.icon()))
                            .size(px(16.0))
                            .text_color(accent),
                    )
                    .on_click(move |_, _window, cx| {
                        editor.update(cx, |e, cx| e.toggle_view(cx));
                    }),
            )
    }

    /// 标题栏的**保存状态按钮**：一个图标 + 状态点。
    ///
    /// 原来的实现是一段文字（「已保存」「未保存 · 自动」），而且
    /// **点一下会把自动保存开关切掉** —— 一个「状态显示」居然是个
    /// 会改变行为的按钮，很容易误触。
    ///
    /// 现在拆成两件事：
    /// * 这个按钮 = **立即保存**（点一下存一次），菜单里没别的
    /// * 自动保存 = **设置面板里的一个复选项**（见 `render_settings`）
    ///
    /// 颜色仍然表达状态：已保存 = 弱色、未保存 = 警示色、保存中 = 弱色
    /// 呼吸、失败 = 错误色。
    pub(super) fn render_save_status_button(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = self.theme.clone();
        let editor = cx.entity();
        let (tip, color): (String, gpui::Hsla) = match &self.save_error {
            Some(why) => (
                // 失败原因要带出来，否则用户既不知道为什么失败，
                // 也判断不了重试有没有意义（BACKLOG U3）。
                format!("保存失败：{why}"),
                crate::theme_bridge::hsla(theme.danger),
            ),
            None if self.saving => (
                "保存中…".into(),
                crate::theme_bridge::hsla(theme.text_faint),
            ),
            None if self.path.is_none() => (
                "未保存 · 点击选择位置".into(),
                crate::theme_bridge::hsla(theme.warning),
            ),
            None if self.dirty => (
                "未保存 · 点击保存".into(),
                // 琥珀色：提示但不吓人
                crate::theme_bridge::hsla(theme.warning),
            ),
            None => ("已保存".into(), crate::theme_bridge::hsla(theme.text_faint)),
        };
        let hover_bg = crate::theme_bridge::hsla_alpha(theme.hover);
        // 状态点的判据是「**磁盘上没有这一版内容**」，而不是单看 `dirty`：
        // 没有路径的文档连文件都没有，即使一个字没打也算「未落盘」，
        // 该给用户一个视觉提示。保存中不画（避免闪烁）。
        let unsaved = self.path.is_none() || self.dirty;
        let dot = if unsaved && !self.saving {
            Some(color)
        } else {
            None
        };
        gpui::div()
            .id("antheia-save-state")
            .relative()
            .flex_shrink_0()
            .on_hover(Self::tip_watcher_with(&editor, "antheia-save-state", tip))
            .child(
                gpui::div()
                    .id("antheia-save-btn")
                    .cursor(gpui::CursorStyle::PointingHand)
                    .w(px(24.0))
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .relative()
                    .hover(move |d| d.bg(hover_bg))
                    .child(
                        gpui::svg()
                            .path("icons/save.svg")
                            .size(px(16.0))
                            .text_color(color),
                    )
                    // 有未保存改动时右上角一个小圆点 —— 比整段文字安静，
                    // 但一眼能看见。已保存时**不画**，界面就干净。
                    .when_some(dot, |d, dot| {
                        d.child(
                            gpui::div()
                                .absolute()
                                .top(px(4.0))
                                .right(px(4.0))
                                .w(px(5.0))
                                .h(px(5.0))
                                .rounded_full()
                                .bg(dot),
                        )
                    })
                    .on_click(move |_, _window, cx| {
                        editor.update(cx, |e, cx| {
                            // 只保存，不改任何开关 —— 这正是之前的问题所在。
                            //
                            // ⚠️ 必须走 `save_or_prompt`，不能直接 `save`：
                            // 新建 / 空白文档没有路径，`save` 会立刻静默
                            // 返回，表现为「点保存没反应」。
                            e.save_or_prompt(cx);
                            cx.notify();
                        });
                    }),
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
            .top(px(crate::editor::TOAST_TOP))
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
            "measured={} rev={} undo={} win={}",
            self.doc.measured_height_lines(),
            self.doc.revision(),
            self.doc.undo_depth(),
            self.recovery_slot,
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
