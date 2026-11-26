//! 工具栏放不下时的省略号按钮与溢出菜单。

use super::*;

impl Editor {
    /// 第二栏末尾的**省略号按钮**：点开弹出被收起按钮的**列表菜单**
    /// （顶层浮层，见 `render_overflow_menu`）。开着时用 accent 提亮，
    /// 一眼能看出「菜单开着」。
    pub(crate) fn render_overflow_button(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = &self.theme;
        let hover = hsla_alpha(theme.hover);
        let open = self.overflow_menu_open;
        let (tip, color) = if open {
            ("收起", hsla(theme.accent))
        } else {
            ("更多", hsla(theme.text_muted))
        };
        icon_button("fmt-overflow", "ellipsis", tip, color, 24.0, theme)
            .when(open, |d| d.bg(hover))
            .on_click(cx.listener(move |e, ev: &gpui::ClickEvent, _, cx| {
                // 弹层从按钮正下方展开：记下点击位置（窗口坐标）。
                // 键盘触发（Enter）没有坐标，退回原点——可达性够用。
                e.overflow_menu_pos = match ev {
                    gpui::ClickEvent::Mouse(m) => m.up.position,
                    gpui::ClickEvent::Keyboard(_) => gpui::point(px(0.0), px(0.0)),
                };
                e.overflow_menu_open = !e.overflow_menu_open;
                cx.notify();
            }))
            .into_any_element()
    }

    /// 省略号的**弹层菜单**：被收起按钮的列表（图标 + 名称）。挂在
    /// 编辑器根节点（顶层浮层，同 tooltip 的位置约定），从省略号
    /// 正下方展开。点背板或任意一项都会收起；点项先执行动作。
    /// 「更多」弹层。`phase` 由 render 按开合算出（关掉后还有一段 `micro` 退场）。
    pub(crate) fn render_overflow_menu(
        &mut self,
        phase: crate::motion::Phase,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let closing = matches!(phase, crate::motion::Phase::Exit(_));
        let theme = &self.theme;
        let hover = hsla_alpha(theme.hover);
        let muted = hsla(theme.text_muted);
        let border = hsla(theme.border);
        let surface = hsla(theme.surface);
        let text = hsla(theme.text);
        let pos = self.overflow_menu_pos;
        let font = self.fonts.body.family.clone();
        let rows = self.overflow_menu.iter().enumerate().map(|(i, entry)| {
            // 分隔线（action = None）：纯视觉，保留按钮组的分组视觉
            let Some(action) = entry.action.clone() else {
                return div()
                    .h(px(1.0))
                    .mx(px(6.0))
                    .my(px(3.0))
                    .bg(border)
                    .into_any_element();
            };
            div()
                .id(SharedString::from(format!("ovm-{i}")))
                .h(px(28.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(8.0))
                .rounded_sm()
                .cursor(gpui::CursorStyle::PointingHand)
                .hover(move |d| d.bg(hover))
                .on_click(cx.listener(move |e, _, window, cx| {
                    action(e, window, cx);
                    e.overflow_menu_open = false;
                    cx.notify();
                }))
                .child(
                    gpui::svg()
                        .path(format!("icons/{}.svg", entry.icon))
                        .size(px(14.0))
                        .text_color(muted),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(text)
                        .font_family(font.clone())
                        .child(entry.label),
                )
                .into_any_element()
        });
        let panel = div()
            .absolute()
            .left(px(f32::from(pos.x) - 8.0))
            .top(px(f32::from(pos.y) + 22.0))
            .w(px(220.0))
            .p(px(4.0))
            .bg(surface)
            .border_1()
            .border_color(border)
            .rounded(px(theme.radius_md))
            .shadow_lg()
            .flex()
            .flex_col()
            // 点面板空白不落到背板（否则菜单当场关掉）
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .children(rows);
        let panel = crate::motion::panel(panel, "overflow-menu", phase);
        // 背板：盖住整窗，点空白只收菜单、不落到正文；退场中不拦点击。
        div()
            .absolute()
            .size_full()
            .when(!closing, |d| {
                d.on_mouse_down(gpui::MouseButton::Left, {
                    cx.listener(|e, _, _, cx| {
                        e.overflow_menu_open = false;
                        cx.notify();
                    })
                })
                .on_mouse_down(gpui::MouseButton::Right, {
                    cx.listener(|e, _, _, cx| {
                        e.overflow_menu_open = false;
                        cx.notify();
                    })
                })
            })
            .child(panel)
            .into_any_element()
    }

}
