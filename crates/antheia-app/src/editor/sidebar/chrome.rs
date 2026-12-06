//! 侧栏顶部：工作区路径条与分段切换。

use super::*;

impl Editor {
    /// 工作区路径条：显示挂载的文件夹，并提供「收起」。
    pub(crate) fn sidebar_workspace_bar(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let theme = self.theme.clone();
        let editor = cx.entity();
        self.workspace_root.as_ref().map(|root| {
            let name = root
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| root.display().to_string());
            let bar_fonts = self.fonts.clone();
            let bar_theme = theme.clone();
            let close_ed = editor.clone();
            gpui::div()
                .flex()
                .items_center()
                .gap_1()
                .px(px(8.0))
                .pt(px(6.0))
                .child(
                    gpui::div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1()
                        .overflow_hidden()
                        // 完整路径放进 tooltip 才看得到；条上只留文件夹名，
                        // 窄侧栏放不下整条路径。图标用 Lucide folder ——
                        // emoji 由系统字体决定、不跟随主题色（图标规范）。
                        .child(
                            gpui::svg()
                                .path("icons/folder.svg")
                                .size(px(12.0))
                                .flex_shrink_0()
                                .text_color(crate::theme_bridge::hsla(bar_theme.text_faint)),
                        )
                        .child(
                            gpui::div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(11.0))
                                .font_family(bar_fonts.body.family.clone())
                                .text_color(crate::theme_bridge::hsla(bar_theme.text_faint))
                                .child(name),
                        ),
                )
                .child(
                    gpui::div()
                        .id("workspace-close")
                        .cursor(gpui::CursorStyle::PointingHand)
                        .px(px(4.0))
                        .rounded_sm()
                        .text_size(px(11.0))
                        .font_family(bar_fonts.body.family.clone())
                        .text_color(crate::theme_bridge::hsla(bar_theme.text_muted))
                        .hover({
                            let hb = crate::theme_bridge::hsla_alpha(bar_theme.hover);
                            move |d| d.bg(hb)
                        })
                        .child("收起")
                        .on_click({
                            let close_ed = close_ed.clone();
                            move |_, _, cx| {
                                cx.stop_propagation();
                                close_ed.update(cx, |e, cx| e.close_workspace(cx));
                            }
                        }),
                )
                .into_any_element()
        })
    }

    /// 顶部分段切换（大纲 / 文件 / 最近）与滑动指示线。
    pub(crate) fn sidebar_tabs(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) -> gpui::Div {
        let theme = self.theme.clone();
        let editor = cx.entity();
        let tab = self.sidebar_tab;
        const SEGMENTS: &[(&str, SidebarTab)] = &[
            ("大纲", SidebarTab::Outline),
            ("文件", SidebarTab::Files),
            ("最近", SidebarTab::Recent),
        ];
        let cur_seg = tab.segment();
        // 下划线跟着当前分页滑（`fast`），任何入口切页都一样；中途再切
        // 从当前位置接续，播完停帧。
        self.sidebar_seg.set(
            cur_seg as f32,
            crate::motion::FAST,
            crate::motion::ease_out_cubic,
            std::time::Instant::now(),
        );
        let seg_pos = crate::motion::sample(&self.sidebar_seg, window);
        let seg_w = ((self.sidebar_w - 12.0) / SEGMENTS.len() as f32).max(24.0);
        // 当前分页下的 2px 下划线。
        const LINE_INSET: f32 = 14.0;
        let line_w = (seg_w - 2.0 * LINE_INSET).max(12.0);
        let line_base = gpui::div()
            .absolute()
            .bottom_0()
            .w(px(line_w))
            .h(px(2.0))
            .rounded_sm()
            .bg(crate::theme_bridge::hsla(theme.accent));
        let pill = line_base.left(px(seg_w * seg_pos + LINE_INSET));
        let segs = SEGMENTS.iter().enumerate().map(|(idx, (label, want))| {
            let active = idx == cur_seg;
            let editor = editor.clone();
            gpui::div()
                .id(SharedString::from(format!("seg-{idx}")))
                .cursor(gpui::CursorStyle::PointingHand)
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.0))
                .font_family(self.fonts.body.family.clone())
                .text_color(crate::theme_bridge::hsla(if active {
                    theme.accent
                } else {
                    theme.text_muted
                }))
                .when(!active, |d| {
                    d.hover(|d| d.text_color(crate::theme_bridge::hsla(theme.text)))
                })
                .child(*label)
                .on_click(move |_, window, cx| {
                    editor.update(cx, |e, cx| {
                        if e.sidebar_tab == *want {
                            return;
                        }
                        e.sidebar_tab = *want;
                        e.file_rename = None;
                        e.sidebar_cursor = None;
                        e.sidebar_scroll = gpui::UniformListScrollHandle::new();
                        e.last_outline_scroll = None;
                        e.sidebar_focus.focus(window);
                        // 记住最后停留在哪个 tab，下次启动原样展开
                        e.settings.sidebar_tab = match *want {
                            SidebarTab::Outline => "outline",
                            SidebarTab::Files => "files",
                            SidebarTab::Recent => "recent",
                        }
                        .into();
                        crate::session::save(&e.settings);
                        cx.notify();
                    });
                })
        });
        let tabs = gpui::div()
            .relative()
            .mx(px(6.0))
            .mt(px(6.0))
            // 与下面列表之间留一截呼吸空隙（用户报「挨得太近了」）
            .mb(px(6.0))
            .h(px(28.0))
            .flex()
            .border_b_1()
            .border_color(crate::theme_bridge::hsla(theme.border))
            .children(segs)
            // 下划线后挂 = 压在底边分隔线上面
            .child(pill);
        tabs
    }
}
