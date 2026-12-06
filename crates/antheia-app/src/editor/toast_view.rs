//! 提示条的外观：底部居中的一张卡片。
//!
//! 「前导图标（按严重度着色）+ 文字 + 可选动作（accent 文字按钮）+ 关闭」。
//! 宽度随文字在 360～480 之间伸缩，至少 44 高；圆角、底色、边框只读主题，
//! 进退场走 `motion` 令牌（`fast` 淡入上移、`micro` 淡出下沉）。
//! 逻辑（排队、自动消失、撤销）全在 `toast.rs`，这里只画。

use super::*;
use crate::theme_bridge::{hsla, hsla_alpha};
use gpui::div;

const MIN_W: f32 = 360.0;
const MAX_W: f32 = 480.0;
const MIN_H: f32 = 44.0;

impl ToastKind {
    /// 前导图标（Lucide）。
    fn icon(self) -> &'static str {
        match self {
            ToastKind::Info => "info",
            ToastKind::Success => "circle-check",
            ToastKind::Warning => "triangle-alert",
            ToastKind::Error => "circle-x",
        }
    }

    /// 图标颜色：成功绿、提醒琥珀、错误红，普通提示中性。
    fn tint(self, theme: &antheia_theme::Theme) -> antheia_theme::Rgb {
        match self {
            ToastKind::Info => theme.text_muted,
            ToastKind::Success => theme.success,
            ToastKind::Warning => theme.warning,
            ToastKind::Error => theme.danger,
        }
    }
}

impl Editor {
    pub(super) fn render_toast(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let leaving = self.toast.is_none();
        let Some(toast) = self.toast.clone().or_else(|| self.toast_leaving.clone()) else {
            return div().into_any_element();
        };
        let theme = self.theme.clone();
        let font = self.fonts.body.family.clone();
        let editor = cx.entity();

        let close = {
            let entity = editor.clone();
            // 关闭按钮：错误不会自动消失，必须能关；其余也给（用户要「可以关掉的那种」）。
            div()
                .id("antheia-toast-close")
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .size(px(20.0))
                .rounded(px(theme.radius_sm))
                .cursor(gpui::CursorStyle::PointingHand)
                .hover(|d| d.bg(hsla_alpha(theme.hover)))
                .child(crate::icons::icon("x", 12.0, hsla(theme.text_faint)))
                .on_click(move |_, _, cx| {
                    entity.update(cx, |e, cx| e.dismiss_toast(cx));
                    cx.stop_propagation();
                })
        };

        // 动作按钮（「撤销」「前往下载」）。独立子元素而非整条可点：
        // 正文区域保持不吃鼠标事件，下面的文字照样能选。
        let action = toast.action.clone().map(|action| {
            let editor = editor.clone();
            div()
                .id("antheia-toast-action")
                .flex()
                .flex_shrink_0()
                .items_center()
                .h(px(28.0))
                .px(px(8.0))
                .rounded(px(theme.radius_sm))
                .cursor(gpui::CursorStyle::PointingHand)
                .text_size(px(13.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(hsla(theme.accent))
                .hover(|d| d.bg(hsla_alpha(theme.hover)))
                .whitespace_nowrap()
                .child(action.label)
                .on_click(move |_, _, cx| {
                    editor.update(cx, |e, cx| {
                        if let ToastActionKind::OpenUrl(url) = &action.kind {
                            let _ = crate::opener::open_external(url);
                        }
                        e.dismiss_toast(cx);
                        if action.kind == ToastActionKind::RestoreDeleted {
                            e.restore_deleted(cx);
                        }
                    });
                    cx.stop_propagation();
                })
        });

        let card = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .min_w(px(MIN_W))
            .max_w(px(MAX_W))
            .min_h(px(MIN_H))
            .pl(px(14.0))
            .pr(px(8.0))
            .py(px(6.0))
            .rounded(px(theme.radius_md))
            .bg(hsla(theme.surface))
            .border_1()
            .border_color(hsla(theme.border))
            .shadow_lg()
            .font_family(font)
            .child(crate::icons::icon(toast.kind.icon(), 18.0, hsla(toast.kind.tint(&theme))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(13.0))
                    .text_color(hsla(theme.text))
                    .child(toast.text.clone()),
            )
            .children(action)
            .child(close)
            .with_animation(
                if leaving { "toast-out" } else { "toast-in" },
                if leaving { crate::motion::exit() } else { crate::motion::enter() },
                move |d, t| {
                    let shown = if leaving { 1.0 - t } else { t };
                    d.opacity(shown)
                        .mb(px(-crate::motion::ENTER_SHIFT * 2.0 * (1.0 - shown)))
                },
            );

        // 底部居中：一层与窗口同宽、不拦鼠标的定位条，卡片在里面居中。
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(TOAST_BOTTOM))
            .flex()
            .justify_center()
            .child(card)
            .into_any_element()
    }
}
