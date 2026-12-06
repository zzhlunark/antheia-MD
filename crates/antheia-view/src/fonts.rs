//! 字体：排版的字体种类到 cpui 字体的映射，以及整套字体的加载清单。

use antheia_engine::typeset::{Faux, FontKind};
use cpui::{Font, FontKind as UiKind, FontSet, FontSpec, FontStack};

/// 正文字体栈在 `FontSet::stacks` 里的序号。
const PROSE: u8 = 0;

/// 各字体种类所用的字体族（按顺序回退）。
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Fonts {
    /// 正文。
    pub prose: Vec<String>,
    /// 代码。
    pub mono: Vec<String>,
    /// 公式。
    pub math: Vec<String>,
    /// 界面。
    pub ui: Vec<String>,
}

impl Fonts {
    /// cpui 要加载的整套字体。
    pub fn font_set(&self) -> FontSet {
        let names = |v: &[String]| v.iter().map(|n| FontSpec::Name(n.clone())).collect::<Vec<_>>();
        let mut set = FontSet::default();
        // 都是本机字体：用户选的在最前，其后是各平台常见的候选，缺字时依次往后找。
        set.ui = names(&self.ui);
        set.mono = names(&self.mono);
        set.add(FontStack::proportional(names(&self.prose)));
        set.cjk_language = Some("zh-cn".into());
        let _ = &self.math;
        set
    }

    /// `kind` 按 `faux` 加粗、倾斜后的 cpui 字体。
    pub fn font(kind: FontKind, faux: Faux, size: f32) -> Font {
        let (k, italic) = match kind {
            FontKind::Mono | FontKind::Terminal => (UiKind::Mono, false),
            FontKind::MonoItalic | FontKind::TerminalItalic => (UiKind::Mono, true),
            FontKind::Math => (UiKind::Math, false),
            FontKind::Ui => (UiKind::Ui, false),
            FontKind::Prose => (UiKind::Custom(PROSE), false),
        };
        let mut f = Font::new(k, size);
        if faux.bold {
            f = f.bold();
        }
        if faux.italic || italic {
            f = f.italic();
        }
        f
    }
}
