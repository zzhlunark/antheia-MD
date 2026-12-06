//! 排版条件：任何一项变化，排版缓存整体失效。

use std::sync::Arc;

use antheia_typeset::{Color, Colors};
use winc_syntax::TokenKind;

/// 配色。由应用层的主题换算而来。
#[derive(Clone)]
pub struct Theme {
    /// 正文。
    pub text: Color,
    /// 次要文字（露出的标记、引用正文）。
    pub muted: Color,
    /// 强调色（链接、勾选框）。
    pub accent: Color,
    /// 编辑区底色。
    pub surface: Color,
    /// 是否深色。
    pub dark: bool,
    /// 代码高亮：各语法类别的颜色。
    pub token: Arc<dyn Fn(TokenKind) -> Color + Send + Sync>,
}

impl Theme {
    /// 排版用的派生配色。
    pub fn colors(&self) -> Colors {
        Colors::new(self.text, self.muted, self.accent, self.dark)
    }

    /// 浅色默认主题（测试与首帧兜底）。
    pub fn light() -> Theme {
        let text = Color::hex(0x1f2328);
        Theme {
            text,
            muted: Color::hex(0x6e7781),
            accent: Color::hex(0x0969da),
            surface: Color::hex(0xffffff),
            dark: false,
            token: Arc::new(move |_| text),
        }
    }

    /// 参与缓存键的部分。
    pub(crate) fn signature(&self) -> [u32; 17] {
        let mut out = [0u32; 17];
        for (i, c) in [self.text, self.muted, self.accent, self.surface].iter().enumerate() {
            for (j, v) in [c.r, c.g, c.b, c.a].iter().enumerate() {
                out[i * 4 + j] = v.to_bits();
            }
        }
        out[16] = self.dark as u32;
        out
    }
}

/// 排版条件。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Key {
    /// 正文一栏的宽度（逻辑像素）。
    pub width: f32,
    /// 正文字号（逻辑像素）。
    pub base: f32,
    /// 图片版本：图片读好后 +1。
    pub images: u64,
    /// 代码块是否显示行号。
    pub numbers: bool,
    /// 图的高度上限（逻辑像素）。
    pub tall: f32,
    /// 正文两侧可占用的留白（宽表格用）。
    pub bleed: (f32, f32),
    /// 主题版本：换主题后 +1，颜色烘在排版结果里，需整篇重排。
    pub theme: u64,
    /// 源码模式：整篇按原文显示（等宽、Markdown 着色）。
    pub source: bool,
}

impl Default for Key {
    fn default() -> Self {
        Key { width: 720.0, base: 16.0, images: 0, numbers: false, tall: 600.0, bleed: (0.0, 0.0), theme: 0, source: false }
    }
}
