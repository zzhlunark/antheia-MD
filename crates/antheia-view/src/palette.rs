//! 视图配色：全部取自 `antheia_theme::Theme`（亮 / 暗 / 用户覆盖），这里不写任何色值。

use std::sync::Arc;

use antheia_engine::Theme;
use antheia_engine::typeset::{Color, TokenKind};
use antheia_theme::Rgb;

/// 视图自己用到、排版主题里没有的颜色。
#[derive(Clone, Copy)]
pub struct Palette {
    /// 光标。
    pub caret: Color,
    /// 选区底色（含透明度）。
    pub selection: Color,
    /// 勾选框的勾选底色。
    pub check: Color,
    /// 勾选框里的勾。
    pub check_mark: Color,
    /// 组字下划线。
    pub preedit: Color,
    /// 查找命中的底色。
    pub find: Color,
    /// 滚动条的滑块（不透明，画的时候再按状态调透明度）。
    pub scrollbar: Color,
    /// 按删除会整行删掉的表格行的外框。
    pub doomed: Color,
}

fn rgb(c: Rgb) -> Color {
    Color::hex((c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32)
}

/// 由应用主题得到排版主题与视图配色。
pub fn from_theme(t: &antheia_theme::Theme) -> (Theme, Palette) {
    let s = t.syntax;
    let text = rgb(t.text);
    let token = move |k: TokenKind| {
        use TokenKind::*;
        rgb(match k {
            Keyword => s.keyword,
            String => s.string,
            Comment => s.comment,
            Number | Escape => s.number,
            Function => s.function,
            Type | Builtin => s.type_name,
            Decorator | Attribute | Property => s.attribute,
            Tag | Heading | Deleted => s.constant,
            Variable => s.plain,
            Inserted => s.string,
            Link => s.function,
            _ => s.plain,
        })
    };
    let theme = Theme {
        text,
        muted: rgb(t.text_muted),
        accent: rgb(t.accent),
        surface: rgb(t.bg),
        dark: t.bg.is_dark(),
        token: Arc::new(token),
    };
    let palette = Palette {
        caret: rgb(t.caret),
        // 主题的选区色偏淡（黑白灰主题 12%），在正文上要一眼看出选区：不透明度加倍，最多 0.32。
        selection: rgb(t.selection.rgb).alpha((t.selection.a as f32 / 255.0 * 2.0).clamp(0.18, 0.32)),
        check: rgb(t.accent),
        check_mark: rgb(t.accent_text),
        preedit: rgb(t.accent),
        find: rgb(t.highlight).alpha(0.55),
        scrollbar: rgb(t.scrollbar_thumb),
        doomed: rgb(t.danger).alpha(0.85),
    };
    (theme, palette)
}

/// 默认亮色主题。
pub fn light() -> (Theme, Palette) {
    from_theme(&antheia_theme::LIGHT)
}

/// 默认暗色主题。
pub fn dark() -> (Theme, Palette) {
    from_theme(&antheia_theme::DARK)
}
