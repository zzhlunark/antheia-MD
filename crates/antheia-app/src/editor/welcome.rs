//! 欢迎页：空文档时的首页与最近文件。

use super::*;

impl Editor {
    /// 欢迎页可见性：**一份文档都没开**（[`Self::no_document`]）且白纸
    /// 还是空的。新建的未命名文档、打开的空 `.md` 都不算 —— 那是一张
    /// 正在写的纸，直接给光标与「写点什么…」占位，别拿欢迎页盖住它。
    pub(crate) fn welcome_visible(&self) -> bool {
        self.no_document && self.doc.is_empty()
    }

    /// 占位提示「写点什么…」：空文档、不是欢迎页、不在分栏源码里，
    /// 且没有输入法组字（组字串为空的那一瞬也不能露出来）。
    pub(crate) fn placeholder_visible(&self) -> bool {
        self.view_mode != ViewMode::Split
            && self.doc.is_empty()
            && self.marked.is_none()
            && !self.welcome_visible()
    }

    /// 空文档欢迎页。取代原来的「开始写吧…」一行灰字：应用名、
    /// 打开 / 新建两个入口、最近文件 —— 启动后第一眼就能落到下一步。
    ///
    /// 与占位提示同一个机制：**独立的绝对定位层**，不是文档内容
    /// （内容会被保存/删掉）；是 `DocView` 的兄弟节点，不包父层
    /// （包了会遮断滚动）。外围空白不拦鼠标 —— 点空白仍会落光标。
    /// 没放快捷键提示行：把快捷键当说明书贴在界面上是本项目明令
    /// 不要的 UI（见 render 里 mode badge 的删除记录）。
    pub(crate) fn render_welcome(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme.clone();
        let body_font = self.fonts.body.family.clone();
        let editor = cx.entity();
        let show_ext = self.settings.show_file_extensions;
        // 最近文件前 5 个。recent 本身「最近用的在前」（打开即顶到最前），
        // 前 5 个正好是高频续写的那几篇；没有就整块不显示。
        let recents: Vec<(String, String, PathBuf)> = self
            .settings
            .recent
            .iter()
            .take(WELCOME_RECENTS)
            .map(|r| {
                let path = PathBuf::from(&r.path);
                let label =
                    crate::session::display_file_name(&path, show_ext);
                // 目录提示只留尾部两段（与命令面板文件模式同一拼法）：
                // 「不同目录的同名文件」需要一点上下文。
                let dir = path
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                let parts: Vec<&str> =
                    dir.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
                let hint = parts
                    .iter()
                    .rev()
                    .take(2)
                    .rev()
                    .copied()
                    .collect::<Vec<_>>()
                    .join("/");
                (label, hint, path)
            })
            .collect();

        // 视觉重心在 40% 高度附近：上下两段弹性空白按 2 : 3 分配剩余高度
        // （内容块本身不高，重心约等于上段占比）。
        let mut col = gpui::div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(18.0));

        col = col
            .child(
                gpui::div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        gpui::div()
                            .text_size(px(22.0))
                            .font_family(body_font.clone())
                            .text_color(crate::theme_bridge::hsla(theme.text))
                            .child("Antheia"),
                    )
                    .child(
                        gpui::div()
                            .text_size(px(12.5))
                            .font_family(body_font.clone())
                            .text_color(crate::theme_bridge::hsla(theme.text_faint))
                            .child("本地优先 · 所见即所得的 Markdown 编辑器"),
                    ),
            )
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child({
                        let ed = editor.clone();
                        gpui::div()
                            .id("welcome-open")
                            .cursor(gpui::CursorStyle::PointingHand)
                            .h(px(30.0))
                            .px(px(14.0))
                            .flex()
                            .items_center()
                            .gap_1()
                            .rounded_md()
                            .bg(crate::theme_bridge::hsla(theme.accent))
                            .text_color(crate::theme_bridge::hsla(theme.accent_text))
                            .text_size(px(12.5))
                            .font_family(body_font.clone())
                            .hover(|d| d.opacity(0.92))
                            .child("打开 Markdown 文件…")
                            .on_click(move |_, _, cx| {
                                ed.update(cx, |e, cx| e.choose_file(cx));
                            })
                    })
                    .child({
                        let ed = editor.clone();
                        gpui::div()
                            .id("welcome-new")
                            .cursor(gpui::CursorStyle::PointingHand)
                            .h(px(30.0))
                            .px(px(14.0))
                            .flex()
                            .items_center()
                            .gap_1()
                            .rounded_md()
                            .border_1()
                            .border_color(crate::theme_bridge::hsla(theme.border))
                            .text_color(crate::theme_bridge::hsla(theme.text_muted))
                            .text_size(px(12.5))
                            .font_family(body_font.clone())
                            .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                            .child(
                                gpui::svg()
                                    .path("icons/file-plus.svg")
                                    .size(px(14.0))
                                    .text_color(crate::theme_bridge::hsla(theme.text_muted)),
                            )
                            .child("新建")
                            .on_click(move |_, window, cx| {
                                ed.update(cx, |e, cx| {
                                    // 直接进入编辑：光标在第一行，占位提示「写点什么…」。
                                    e.focus.focus(window);
                                    e.request_file_action(FileAction::New, window, cx);
                                });
                            })
                    }),
            );

        if !recents.is_empty() {
            let mut list = gpui::div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.0))
                .child(
                    gpui::div()
                        .mt(px(10.0))
                        .text_size(px(11.0))
                        .font_family(body_font.clone())
                        .text_color(crate::theme_bridge::hsla(theme.text_faint))
                        .child("最近文件"),
                );
            for (i, (label, hint, path)) in recents.into_iter().enumerate() {
                let open_ed = editor.clone();
                list = list.child(
                    gpui::div()
                        .id(SharedString::from(format!("welcome-recent-{i}")))
                        .cursor(gpui::CursorStyle::PointingHand)
                        .h(px(26.0))
                        .px(px(10.0))
                        .rounded_sm()
                        .w(px(340.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .map(|d| crate::list_row::with_row_fill(d, crate::list_row::RowState::Idle, &theme))
                        .text_size(px(12.0))
                        .font_family(body_font.clone())
                        .text_color(crate::theme_bridge::hsla(theme.text_muted))
                        .child(
                            gpui::div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(label),
                        )
                        .child(
                            gpui::div()
                                .max_w(px(160.0))
                                .min_w_0()
                                .truncate()
                                .text_size(px(10.5))
                                .text_color(crate::theme_bridge::hsla(theme.text_faint))
                                .child(hint),
                        )
                        .on_click(move |_, window, cx| {
                            open_ed.update(cx, |e, cx| {
                                e.request_file_action(FileAction::Open(path.clone()), window, cx);
                            });
                        }),
                );
            }
            col = col.child(list);
        }
        let page = gpui::div()
            .id("antheia-welcome")
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .child(welcome_spacer(2.0))
            .child(col)
            .child(welcome_spacer(3.0));
        // `fast` 淡入：只在挂载（切到空文档）时播一次。动画是链式最后
        // 一步（with_animation 返回包装类型，不能再补子节点）。
        page.with_animation("welcome-fade", crate::motion::enter(), |d, delta| {
            d.opacity(delta)
        })
        .into_any_element()
    }
}

/// 欢迎页最多列几个最近文件。
pub(crate) const WELCOME_RECENTS: usize = 5;

/// 欢迎页上下的弹性空白：按 `grow` 分配剩余高度（上 2 下 3 → 重心约在 40%）。
pub(crate) fn welcome_spacer(grow: f32) -> gpui::Div {
    let mut d = gpui::div().w_full().flex_basis(px(0.0)).min_h(px(0.0));
    d.style().flex_grow = Some(grow);
    d
}
