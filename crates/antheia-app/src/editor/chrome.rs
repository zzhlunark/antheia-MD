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
            .map(|p| crate::session::display_file_name(p, self.settings.show_file_extensions))
            .unwrap_or_else(|| "未命名".to_string());
        let editor = cx.entity();
        let body_font = self.fonts.body.family.clone();
        let unsaved = self.path.is_none() || self.dirty;

        // ── Apple 统一工具栏（两栏结构的第一栏）──────────────
        // 侧栏展开时，标题栏在侧栏跨度上的那一截与侧栏是**同一块表面**
        // —— 不画分割线；水平线只走内容区上方，在转角处与侧栏的竖直
        // 分隔线相接。侧栏收起时整条标题栏恢复连续的底线。
        //
        // 分区（用户定的方向）：**左 = 文件级操作**（新建 / 打开 / 保存），
        // **中 = 居中标题**，**右 = 三大金刚**。编辑与更改类的工具
        // （撤销 / 查找 / 导出 / 主题 / 视图 / 设置）在**第二栏**
        // （format_bar，见 format_bar.rs）。多标签时的标签条就是
        // 「多窗口的那一栏」，多于一个标签才出现。
        // 2026-11-22：左段**不再**撑到侧栏宽度。早先侧栏展开时左段与侧栏
        // 同宽（Apple 统一工具栏的「转角相接」），按钮右侧留下一整块写死
        // 的空白，窗口一窄标题就被挤走 —— 用户报「顶栏有一部分空是固定
        // 的」。现在三段都按内容取宽，空余只出现在中段（弹性、可压到 0）。

        // 侧栏开关按钮。
        //
        // 不能只靠快捷键：键位要么在某个平台上没注册、要么用户根本不知道，
        // 那样侧栏就等于不存在。给一个**看得见的按钮**才是可靠的入口
        // —— Typora 也是把开关放在标题栏最左边。
        let hamburger = {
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
                        // 与旁边的新建/打开/保存同规格（24×24）：高宽不一致
                        // 的容器让这个图标的中心比邻居低 1px（150% DPI 下
                        // 实测），整排看着歪。
                        .w(px(24.0))
                        .h(px(24.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_sm()
                        .text_color(crate::theme_bridge::hsla(if self.sidebar {
                            theme.accent
                        } else {
                            theme.text_faint
                        }))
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
                                e.toggle_sidebar(_w, cx);
                            });
                        })
                })
                .when(sidebar_tip_on, |d| {
                    d.child(crate::icons::bubble(
                        "切换侧栏",
                        crate::theme_bridge::tip_colors(&theme),
                    ))
                })
        };

        // 文件级操作（第一栏的左区）：新建 / 打开 / 保存状态。
        // 编辑与更改类工具在第二栏（format_bar），不在这里。
        let muted = crate::theme_bridge::hsla(theme.text_muted);
        let hover_bg = crate::theme_bridge::hsla_alpha(theme.hover);
        let tip_colors = crate::theme_bridge::tip_colors(&theme);
        let file_tools = gpui::div()
            .flex()
            .items_center()
            .gap(px(2.0))
            // 新建（Ctrl+N = 新标签）。标题栏原来没有可见入口 ——
            // 「打开」有、新建没有不对称；两栏分区后文件级操作都在左区。
            .child({
                let ed = editor.clone();
                crate::icons::icon_button(
                    "tb-new",
                    "file-plus",
                    "新建（Ctrl+N）",
                    muted,
                    hover_bg,
                    24.0,
                    self.tip_on("tb-new"),
                    tip_colors,
                    Self::tip_watcher(&editor, "tb-new"),
                )
                .on_click(move |_, _, cx| ed.update(cx, |e, cx| e.new_tab(cx)))
            })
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
            // 保存状态 = 图标 + 状态点；点它**只保存**，不再顺带切换
            // 自动保存（自动保存是设置项，见 render_settings）。
            .child(self.render_save_status_button(cx));

        // 左段：侧栏展开时占满侧栏跨度（含拖拽条），文件级操作坐在
        // 这一段的左缘；收起时只留文件级操作自己的宽度。收起时这一段
        // 也画底线 —— 否则底线在按钮右侧断掉一截，看着像 bug。
        let left_slot = gpui::div()
            .flex()
            .items_center()
            .bg(crate::theme_bridge::hsla(theme.surface))
            // 与 file_tools 内部的间距同款：整排按钮的节奏一致
            // （原来 hamburger → 新建之间是 0，实测中心距 27/32/30px 不均）。
            .gap(px(2.0))
            .h_full()
            .flex_shrink_0()
            .pl(px(8.0))
            .pr(px(8.0))
            .border_b_1()
            .border_color(crate::theme_bridge::hsla(theme.border))
            .child(hamburger)
            .child(file_tools);

        // 标题相对整条顶栏居中，左右操作区不参与它的中线计算。
        let centered_title = gpui::div()
            .absolute()
            .left_0()
            .right_0()
            .w_full()
            .h_full()
            .px(px(12.0))
            .flex()
            .items_center()
            .justify_center()
            .border_b_1()
            .border_color(crate::theme_bridge::hsla(theme.border))
            .window_control_area(WindowControlArea::Drag)
            .overflow_hidden()
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .min_w_0()
                    .when_some(unsaved.then_some(()), |d, _| {
                        d.child(
                            gpui::div()
                                .flex_shrink_0()
                                .w(px(5.0))
                                .h(px(5.0))
                                .rounded_full()
                                .bg(crate::theme_bridge::hsla(theme.warning)),
                        )
                    })
                    .child(
                        gpui::div()
                            .min_w_0()
                            .truncate()
                            .text_color(crate::theme_bridge::hsla(theme.text_muted))
                            .text_size(px(12.5))
                            .font_family(body_font.clone())
                            .child(name),
                    ),
            );

        // ── 右段：底线 + 三大金刚 ───────────────────────────
        // 字数统计移到第二栏右端（内容信息跟内容栏走）；这里只留
        // 最小化 / 最大化 / 关闭。
        let right_slot = gpui::div()
            .ml_auto()
            .flex_shrink_0()
            .h_full()
            .bg(crate::theme_bridge::hsla(theme.surface))
            .flex()
            .items_center()
            // 四个全局动作按钮之间原来是 0 间距（左区是 2px），同一栏
            // 两种节奏。统一成 2px（Apple HIG：同组控件等距）。
            .gap(px(2.0))
            .pr(px(10.0))
            .border_b_1()
            .border_color(crate::theme_bridge::hsla(theme.border))
            // 拖动区交给中段标题；按钮本身仍由 GPUI 事件接管，关闭操作
            // 会经过脏文档确认，不会绕过编辑器的保存流程。
            // ── 高频全局动作提到第一栏（用户定的分区）：
            //    导出两种、亮暗切换、设置 —— 都是与「当前文件/窗口」
            //    相关的操作，跟保存状态一排放右区；四种视图模式留在
            //    第二栏右端（那是「怎么看内容」的分区）。
            .child({
                let ed = editor.clone();
                crate::icons::icon_button(
                    "tb-html",
                    "code",
                    "导出 HTML（Ctrl+Shift+E）",
                    muted,
                    hover_bg,
                    24.0,
                    self.tip_on("tb-html"),
                    tip_colors,
                    Self::tip_watcher(&editor, "tb-html"),
                )
                .on_click(move |_, _, cx| ed.update(cx, |e, cx| e.export_file(false, cx)))
            })
            .child({
                let ed = editor.clone();
                crate::icons::icon_button(
                    "tb-pdf",
                    "file-text",
                    "导出 PDF（Ctrl+Shift+P）",
                    muted,
                    hover_bg,
                    24.0,
                    self.tip_on("tb-pdf"),
                    tip_colors,
                    Self::tip_watcher(&editor, "tb-pdf"),
                )
                .on_click(move |_, _, cx| ed.update(cx, |e, cx| e.export_file(true, cx)))
            })
            .child({
                let ed = editor.clone();
                let (icon, tip) = if self.theme.appearance == Appearance::Dark {
                    ("sun", "切换浅色主题（Ctrl+Shift+T）")
                } else {
                    ("moon", "切换深色主题（Ctrl+Shift+T）")
                };
                crate::icons::icon_button(
                    "tb-theme",
                    icon,
                    tip,
                    muted,
                    hover_bg,
                    24.0,
                    self.tip_on("tb-theme"),
                    tip_colors,
                    Self::tip_watcher(&editor, "tb-theme"),
                )
                .on_click(move |_, _, cx| {
                    ed.update(cx, |e, cx| {
                        e.toggle_theme(cx);
                        e.settings.dark_theme = e.theme.appearance == Appearance::Dark;
                        crate::session::save(&e.settings);
                    });
                })
            })
            .child({
                let ed = editor.clone();
                crate::icons::icon_button(
                    "tb-settings",
                    "settings",
                    "设置（Ctrl+,）",
                    muted,
                    hover_bg,
                    24.0,
                    self.tip_on("tb-settings"),
                    tip_colors,
                    Self::tip_watcher(&editor, "tb-settings"),
                )
                .on_click(move |_, _, cx| {
                    ed.update(cx, |e, cx| {
                        e.show_settings = !e.show_settings;
                        cx.notify();
                    });
                })
            })
            .child(
                // 与 format_bar 的分隔线同一规格（1×16、左右 6px）：
                // 两栏的分隔线不一样高，扫一眼会觉得两栏不是一个系统。
                gpui::div()
                    .w(px(1.0))
                    .h(px(16.0))
                    .mx(px(6.0))
                    .bg(crate::theme_bridge::hsla(theme.border)),
            )
            // 无边框窗口也要保留平台最基本的三个控制：最小化、最大化
            // 与关闭。关闭按钮走 request_file_action，确保未保存文档
            // 仍会弹确认框。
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
                    // 最小化也是图标（Lucide minus），不再用「—」字形
                    // 占位 —— 字形由系统字体决定，不跟随主题色。
                    .child(
                        // 窗控三连的图标统一 14px：原来 —/□ 是 12px、✕ 是
                        // 14px，并排三种规格，✕ 明显大一圈（150% DPI 下
                        // 差 3 物理像素）。
                        gpui::svg()
                            .path("icons/minus.svg")
                            .size(px(14.0))
                            .text_color(faint),
                    )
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
                            .size(px(14.0))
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
            });

        gpui::div()
            .relative()
            .flex()
            .items_center()
            .h(px(34.0))
            .bg(crate::theme_bridge::hsla(theme.surface))
            .child(centered_title)
            .child(left_slot)
            .child(right_slot)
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
