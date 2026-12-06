//! 设置页的绘制：左栏（搜索框 + 分类导航）、右栏（标题 + 分组卡片）。
//!
//! 卡片由行**拼成**：滚动容器的直接子元素是「组标题」与「行」，同组的行
//! 首行带上圆角与上边、末行带下圆角与下边、其余行之间一条发丝线。这样
//! 每一行都是滚动容器的直接子元素，键盘移动时 `scroll_to_item` 能把它
//! 滚进视野；选中 / 悬停底色直接刷在行上（`list_row`：一行一层，选中赢）。

use gpui::{
    AnyElement, Entity, FontWeight, HighlightStyle, MouseButton, SharedString, StyledText, div,
    prelude::*, px,
};

use super::controls::icon;
use super::registry::{Category, all};
use super::search::{Hit, search};
use crate::editor::Editor;
use crate::list_row::{RowState, with_row_fill};
use crate::theme_bridge::{hsla, hsla_alpha};
use antheia_theme::Theme;

const NAV_W: f32 = 212.0;
const PANEL_W: f32 = 820.0;
const PANEL_H: f32 = 580.0;

impl Editor {
    /// 设置页浮层。绝对定位盖在最上层；进出场用浮层的标准动效
    /// （`fast` 淡入 + 上滑，关掉后 `micro` 退场）。
    pub(crate) fn render_settings(
        &mut self,
        phase: crate::motion::Phase,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let theme = self.theme.clone();
        let font = self.fonts.body.family.clone();
        let ed = cx.entity();
        let query = self.settings_page.query.read(cx).text.clone();
        let searching = !query.trim().is_empty();
        let hits: Vec<Hit> = if searching {
            search(&query)
        } else {
            super::registry::in_category(self.settings_page.category)
                .into_iter()
                .map(|index| Hit {
                    index,
                    title: Vec::new(),
                    hint: Vec::new(),
                })
                .collect()
        };
        let page = &mut self.settings_page;
        page.selected = page.selected.min(hits.len().saturating_sub(1));
        let selected = page.selected;

        // ── 左栏：搜索框 + 分类 ─────────────────────────
        let search_box = div()
            .h(px(32.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(theme.radius_sm))
            .border_1()
            .border_color(hsla(theme.border))
            .bg(hsla(theme.surface))
            .child(icon("search", 14.0, hsla(theme.text_faint)))
            .child(page.query.clone());
        let mut nav = div()
            .w(px(NAV_W))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(12.0))
            .bg(hsla(theme.surface_alt))
            .border_r_1()
            .border_color(hsla(theme.border))
            .child(div().pb(px(10.0)).child(search_box));
        for c in Category::ALL {
            let active = !searching && c == page.category;
            let ed = ed.clone();
            nav = nav.child(
                div()
                    .id(SharedString::from(format!("set-nav-{}", c.icon())))
                    .cursor(gpui::CursorStyle::PointingHand)
                    .h(px(32.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .rounded(px(theme.radius_sm))
                    .map(|d| with_row_fill(d, RowState::of(active, false), &theme))
                    .text_size(px(13.0))
                    .font_family(font.clone())
                    .text_color(hsla(if active { theme.text } else { theme.text_muted }))
                    .child(icon(
                        c.icon(),
                        16.0,
                        hsla(if active { theme.text } else { theme.text_muted }),
                    ))
                    .child(c.label())
                    .on_click(move |_, _, cx| {
                        ed.update(cx, |e, cx| e.select_settings_category(c, cx));
                    }),
            );
        }

        // ── 右栏：组标题 + 行（拼成卡片） ───────────────
        let mut items: Vec<AnyElement> = Vec::new();
        let mut selected_child = 0;
        let key = |i: usize| {
            let s = &all()[hits[i].index];
            if searching {
                s.category.label()
            } else {
                s.group
            }
        };
        for (pos, hit) in hits.iter().enumerate() {
            let first = pos == 0 || key(pos - 1) != key(pos);
            let last = pos + 1 == hits.len() || key(pos + 1) != key(pos);
            if first {
                items.push(group_header(key(pos), pos == 0, &theme, &font));
            }
            if pos == selected {
                selected_child = items.len();
            }
            items.push(self.setting_row(pos, hit, pos == selected, first, last, &ed));
        }
        if searching && hits.is_empty() {
            items.push(
                div()
                    .pt(px(40.0))
                    .flex()
                    .justify_center()
                    .text_size(px(13.0))
                    .font_family(font.clone())
                    .text_color(hsla(theme.text_faint))
                    .child("没有匹配的设置")
                    .into_any_element(),
            );
        }
        let page = &mut self.settings_page;
        if std::mem::take(&mut page.want_scroll) {
            page.scroll.scroll_to_item(selected_child);
        }

        let title = if searching {
            "搜索结果"
        } else {
            page.category.label()
        };
        let close_ed = ed.clone();
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(28.0))
            .pt(px(20.0))
            .pb(px(12.0))
            .child(
                div()
                    .text_size(px(18.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .font_family(font.clone())
                    .text_color(hsla(theme.text))
                    .child(title),
            )
            .child(
                div()
                    .id("set-close-x")
                    .cursor(gpui::CursorStyle::PointingHand)
                    .size(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(theme.radius_sm))
                    .hover(|d| d.bg(hsla_alpha(theme.hover)))
                    .child(icon("x", 16.0, hsla(theme.text_muted)))
                    .on_click(move |_, window, cx| {
                        close_ed.update(cx, |e, cx| e.close_settings(window, cx));
                    }),
            );
        let content = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .id("antheia-settings-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&page.scroll)
                    .px(px(28.0))
                    .pb(px(24.0))
                    .flex()
                    .flex_col()
                    .children(items),
            );

        let panel = div()
            .id("antheia-settings-panel")
            .flex()
            .w(px(PANEL_W))
            .max_w(gpui::relative(0.92))
            .h(px(PANEL_H))
            .max_h(gpui::relative(0.88))
            .rounded(px(theme.radius_lg))
            .overflow_hidden()
            .border_1()
            .border_color(hsla(theme.border))
            .bg(hsla(theme.surface))
            .shadow_lg()
            // 点面板本体不触发背板的「点空白处关闭」
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .child(nav)
            .child(content);
        let panel = crate::motion::panel(panel, "settings-panel", phase);

        // 背板：中性压暗（深浅两套都要「压暗」）；滚轮不穿透到正文，
        // 也不冒泡成 Ctrl+滚轮缩放。
        let mask = div()
            .absolute()
            .inset_0()
            .bg(hsla_alpha(theme.scrim))
            .flex()
            .items_center()
            .justify_center()
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|e, _, window, cx| e.close_settings(window, cx)),
            )
            .child(panel);
        crate::motion::mask(mask, "settings-mask", phase)
    }

    /// 一行：标题（+ 灰色短提示）在左、控件在右。`first` / `last` 决定
    /// 它在卡片里的圆角与边。
    fn setting_row(
        &self,
        pos: usize,
        hit: &Hit,
        is_sel: bool,
        first: bool,
        last: bool,
        ed: &Entity<Editor>,
    ) -> AnyElement {
        let theme = &self.theme;
        let font = self.fonts.body.family.clone();
        let s = &all()[hit.index];
        let mark = HighlightStyle {
            color: Some(hsla(theme.text)),
            background_color: Some(hsla(theme.highlight)),
            ..Default::default()
        };
        let styled = |text: &'static str, ranges: &[std::ops::Range<usize>]| {
            StyledText::new(text).with_highlights(ranges.iter().map(|r| (r.clone(), mark)))
        };
        let r = px(theme.radius_md);
        let select_ed = ed.clone();
        div()
            .id(SharedString::from(format!("set-row-{}", s.id)))
            .min_h(px(if s.hint.is_empty() { 44.0 } else { 54.0 }))
            .px(px(14.0))
            .py(px(8.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .border_l_1()
            .border_r_1()
            .border_t_1()
            .border_color(hsla(theme.border))
            .when(first, |d| d.rounded_t(r))
            .when(last, |d| d.border_b_1().rounded_b(r))
            .map(|d| with_row_fill(d, RowState::of(is_sel, false), theme))
            .font_family(font)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(hsla(theme.text))
                            .child(styled(s.title, &hit.title)),
                    )
                    .when(!s.hint.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.5))
                                .text_color(hsla(theme.text_faint))
                                .child(styled(s.hint, &hit.hint)),
                        )
                    }),
            )
            .child(self.setting_control(hit.index, ed))
            .on_click(move |_, _, cx| {
                select_ed.update(cx, |e, cx| {
                    e.settings_page.selected = pos;
                    cx.notify();
                });
            })
            .into_any_element()
    }
}

fn group_header(
    label: &'static str,
    first: bool,
    theme: &Theme,
    font: &SharedString,
) -> AnyElement {
    div()
        .pt(px(if first { 0.0 } else { 18.0 }))
        .pb(px(6.0))
        .pl(px(2.0))
        .text_size(px(11.5))
        .font_family(font.clone())
        .text_color(hsla(theme.text_faint))
        .child(label)
        .into_any_element()
}
