//! 列表行的高亮：侧栏（文件 / 大纲 / 最近）、右键菜单、命令面板、字体列表
//! 共用一套规则。
//!
//! ## 一行只画一层
//!
//! 早先悬停底色刷在行根上（满宽、`rounded_sm`），「当前文件」又是另一层
//! 内缩 6px 的圆角 pill —— 当前行一悬停，两块不同大小的框叠在一起，像
//! 画了两遍。现在每行**只有一块**底色，状态只决定它的深浅：
//!
//! - 选中 / 当前**赢**：底色固定，悬停不再叠加；
//! - 悬停只出现在空闲行上；
//! - 悬停与选中同一个圆角、同一个内缩，只差色深。

use crate::theme_bridge::{hsla_alpha, rgba};
use antheia_theme::Theme;
use gpui::{Div, Hsla, InteractiveElement, ParentElement, Styled, div, px};

/// 行的高亮状态（不含悬停 —— 悬停只是空闲行的一种表现）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowState {
    Idle,
    /// 键盘 / 鼠标选中的那一行（Enter 会作用于它）
    Selected,
    /// 当前打开的文件、当前读到的那一节：accent 淡染
    Current,
}

impl RowState {
    pub fn of(selected: bool, current: bool) -> Self {
        if current {
            RowState::Current
        } else if selected {
            RowState::Selected
        } else {
            RowState::Idle
        }
    }
}

/// 侧栏行高亮层的左右内缩（px）。
pub const ROW_INSET: f32 = 6.0;

/// 高亮层挂在行根的哪个 group 上（`group_hover` 找最近的同名祖先，
/// 所有行用同一个名字即可）。
pub const ROW_GROUP: &str = "list-row";

/// 这一行此刻的底色；`None` = 不画。纯函数：规则只在这里。
pub fn row_fill(state: RowState, hovered: bool, theme: &Theme) -> Option<Hsla> {
    match state {
        RowState::Current => Some(rgba(theme.accent, 0.12)),
        RowState::Selected => Some(selected_fill(theme)),
        RowState::Idle => hovered.then(|| hsla_alpha(theme.hover)),
    }
}

/// 选中比悬停深一档（同色相，透明度约 1.8 倍）。
fn selected_fill(theme: &Theme) -> Hsla {
    let mut c = hsla_alpha(theme.hover);
    c.a = (c.a * 1.8).min(1.0);
    c
}

/// 侧栏行的高亮层：绝对定位、左右内缩 [`ROW_INSET`]、圆角，画在文字
/// 下面、不参与布局。行根要 `.relative().group(ROW_GROUP)`。
pub fn row_highlight_layer(state: RowState, theme: &Theme) -> Div {
    let layer = div()
        .absolute()
        .left(px(ROW_INSET))
        .right(px(ROW_INSET))
        .top_0()
        .bottom_0()
        .rounded(px(theme.radius_sm));
    match row_fill(state, false, theme) {
        Some(fill) => layer.bg(fill),
        None => {
            let hover = hsla_alpha(theme.hover);
            layer.group_hover(ROW_GROUP, move |s| s.bg(hover))
        }
    }
}

/// 自身就是高亮块的行（菜单项、面板行）：同一套规则直接刷在行上。
pub fn with_row_fill<E: Styled + InteractiveElement>(el: E, state: RowState, theme: &Theme) -> E {
    match row_fill(state, false, theme) {
        Some(fill) => el.bg(fill),
        None => {
            let hover = hsla_alpha(theme.hover);
            el.hover(move |s| s.bg(hover))
        }
    }
}

/// 侧栏行：根元素挂 group、垫一层高亮。
pub fn with_row_layer<E: Styled + ParentElement + InteractiveElement>(
    el: E,
    state: RowState,
    theme: &Theme,
) -> E {
    el.relative().group(ROW_GROUP).child(row_highlight_layer(state, theme))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 选中 / 当前赢：悬停不改变它们；悬停只在空闲行上出现，且比选中浅。
    #[test]
    fn one_layer_per_row_selected_wins() {
        let theme = Theme::default_theme();
        for state in [RowState::Selected, RowState::Current] {
            assert_eq!(row_fill(state, true, theme), row_fill(state, false, theme));
        }
        assert_eq!(row_fill(RowState::Idle, false, theme), None);
        let hover = row_fill(RowState::Idle, true, theme).unwrap();
        let sel = row_fill(RowState::Selected, false, theme).unwrap();
        assert!(sel.a > hover.a, "选中要比悬停深");
        assert_eq!((sel.h, sel.s, sel.l), (hover.h, hover.s, hover.l), "只差色深");
        assert_eq!(RowState::of(true, true), RowState::Current);
    }
}
