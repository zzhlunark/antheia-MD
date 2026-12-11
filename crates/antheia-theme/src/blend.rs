//! 主题查询与过渡：默认 / 按明暗取主题，两套主题之间逐 token 插值。

use super::*;

impl Theme {
    /// 暗色为默认 —— Typora 也是这样，长时间写文档更省眼。
    pub fn default_theme() -> &'static Theme {
        &DARK
    }

    pub fn by_appearance(a: Appearance) -> &'static Theme {
        match a {
            Appearance::Dark => &DARK,
            Appearance::Light => &LIGHT,
        }
    }

    pub fn other_appearance(&self) -> Appearance {
        match self.appearance {
            Appearance::Dark => Appearance::Light,
            Appearance::Light => Appearance::Dark,
        }
    }

    /// 两套主题的线性插值，给切换时的平滑过渡用（app 层每帧调，
    /// t 从 0 走到 1）。
    ///
    /// 颜色与标量逐字段 lerp；枚举（appearance）与字重没法插值，
    /// 在 t ≥ 0.5 时整体切到目标侧 —— 中点切换在视觉上就是
    /// 「文字同时换装」的自然节点，不会显得突兀。
    pub fn blend(&self, to: &Theme, t: f32) -> Theme {
        let t = t.clamp(0.0, 1.0);
        let late = t >= 0.5;
        let f = |a: f32, b: f32| a + (b - a) * t;
        Theme {
            name: if late { to.name } else { self.name },
            appearance: if late { to.appearance } else { self.appearance },
            bg: self.bg.lerp(to.bg, t),
            surface: self.surface.lerp(to.surface, t),
            surface_alt: self.surface_alt.lerp(to.surface_alt, t),
            border: self.border.lerp(to.border, t),
            border_strong: self.border_strong.lerp(to.border_strong, t),
            window_edge: self.window_edge.lerp(to.window_edge, t),
            keycap_bg: self.keycap_bg.lerp(to.keycap_bg, t),
            keycap_border: self.keycap_border.lerp(to.keycap_border, t),
            keycap_lip: self.keycap_lip.lerp(to.keycap_lip, t),
            text: self.text.lerp(to.text, t),
            text_muted: self.text_muted.lerp(to.text_muted, t),
            text_faint: self.text_faint.lerp(to.text_faint, t),
            text_inactive: self.text_inactive.lerp(to.text_inactive, t),
            highlight: self.highlight.lerp(to.highlight, t),
            accent: self.accent.lerp(to.accent, t),
            accent_text: self.accent_text.lerp(to.accent_text, t),
            accent_muted: self.accent_muted.lerp(to.accent_muted, t),
            caret: self.caret.lerp(to.caret, t),
            selection: self.selection.lerp(to.selection, t),
            selection_inactive: self.selection_inactive.lerp(to.selection_inactive, t),
            scrim: self.scrim.lerp(to.scrim, t),
            hover: self.hover.lerp(to.hover, t),
            focus_ring: self.focus_ring.lerp(to.focus_ring, t),
            heading: self.heading.lerp(to.heading, t),
            quote_text: self.quote_text.lerp(to.quote_text, t),
            quote_bar: self.quote_bar.lerp(to.quote_bar, t),
            code_bg: self.code_bg.lerp(to.code_bg, t),
            code_fg: self.code_fg.lerp(to.code_fg, t),
            code_border: self.code_border.lerp(to.code_border, t),
            inline_code_bg: self.inline_code_bg.lerp(to.inline_code_bg, t),
            inline_code_fg: self.inline_code_fg.lerp(to.inline_code_fg, t),
            marker: self.marker.lerp(to.marker, t),
            link: self.link.lerp(to.link, t),
            link_hover: self.link_hover.lerp(to.link_hover, t),
            hr: self.hr.lerp(to.hr, t),
            table_border: self.table_border.lerp(to.table_border, t),
            table_header_bg: self.table_header_bg.lerp(to.table_header_bg, t),
            task_done: self.task_done.lerp(to.task_done, t),
            math_fg: self.math_fg.lerp(to.math_fg, t),
            scrollbar_thumb: self.scrollbar_thumb.lerp(to.scrollbar_thumb, t),
            danger: self.danger.lerp(to.danger, t),
            danger_bg: self.danger_bg.lerp(to.danger_bg, t),
            warning: self.warning.lerp(to.warning, t),
            success: self.success.lerp(to.success, t),
            info: self.info.lerp(to.info, t),
            tooltip_bg: self.tooltip_bg.lerp(to.tooltip_bg, t),
            tooltip_fg: self.tooltip_fg.lerp(to.tooltip_fg, t),
    tooltip_border: self.tooltip_border.lerp(to.tooltip_border, t),
            callout_note: self.callout_note.lerp(to.callout_note, t),
            callout_tip: self.callout_tip.lerp(to.callout_tip, t),
            callout_important: self.callout_important.lerp(to.callout_important, t),
            callout_warning: self.callout_warning.lerp(to.callout_warning, t),
            callout_caution: self.callout_caution.lerp(to.callout_caution, t),
            callout_custom: self.callout_custom.lerp(to.callout_custom, t),
            typography: Typography {
                body_size: f(self.typography.body_size, to.typography.body_size),
                line_height: f(self.typography.line_height, to.typography.line_height),
                measure_em: f(self.typography.measure_em, to.typography.measure_em),
                letter_spacing: f(self.typography.letter_spacing, to.typography.letter_spacing),
                code_scale: f(self.typography.code_scale, to.typography.code_scale),
                inline_code_scale: f(
                    self.typography.inline_code_scale,
                    to.typography.inline_code_scale,
                ),
                paragraph_gap: f(self.typography.paragraph_gap, to.typography.paragraph_gap),
                heading_scale: [
                    f(self.typography.heading_scale[0], to.typography.heading_scale[0]),
                    f(self.typography.heading_scale[1], to.typography.heading_scale[1]),
                    f(self.typography.heading_scale[2], to.typography.heading_scale[2]),
                    f(self.typography.heading_scale[3], to.typography.heading_scale[3]),
                    f(self.typography.heading_scale[4], to.typography.heading_scale[4]),
                    f(self.typography.heading_scale[5], to.typography.heading_scale[5]),
                ],
                heading_weight: if late {
                    to.typography.heading_weight
                } else {
                    self.typography.heading_weight
                },
            },
            spacing: Spacing {
                xs: f(self.spacing.xs, to.spacing.xs),
                sm: f(self.spacing.sm, to.spacing.sm),
                md: f(self.spacing.md, to.spacing.md),
                lg: f(self.spacing.lg, to.spacing.lg),
                xl: f(self.spacing.xl, to.spacing.xl),
            },
            syntax: SyntaxColors {
                plain: self.syntax.plain.lerp(to.syntax.plain, t),
                keyword: self.syntax.keyword.lerp(to.syntax.keyword, t),
                string: self.syntax.string.lerp(to.syntax.string, t),
                number: self.syntax.number.lerp(to.syntax.number, t),
                comment: self.syntax.comment.lerp(to.syntax.comment, t),
                function: self.syntax.function.lerp(to.syntax.function, t),
                type_name: self.syntax.type_name.lerp(to.syntax.type_name, t),
                operator: self.syntax.operator.lerp(to.syntax.operator, t),
                punctuation: self.syntax.punctuation.lerp(to.syntax.punctuation, t),
                constant: self.syntax.constant.lerp(to.syntax.constant, t),
                attribute: self.syntax.attribute.lerp(to.syntax.attribute, t),
            },
            radius_sm: f(self.radius_sm, to.radius_sm),
            radius_md: f(self.radius_md, to.radius_md),
            radius_lg: f(self.radius_lg, to.radius_lg),
        }
    }
}
