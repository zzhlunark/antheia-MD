// 移植自 Winc（Apache-2.0），按职责从上级文件拆出。

use super::*;

/// 一行里攒着的一段同样式的文字：文字、每个字的宽度、在块文字里的起点、横坐标。
#[derive(Default)]
pub(super) struct Pending {
    pub(super) text: String,
    pub(super) advances: Vec<f32>,
    pub(super) start: usize,
    pub(super) x: f32,
    /// 第一个字符在原文中的位置、原文不连续之处（见 [`Span`]）。
    pub(super) source: Option<u32>,
    pub(super) jumps: Vec<(u32, u32)>,
    /// 下一个字符在原文中紧跟其后的位置（字节偏移）。
    pub(super) next: u32,
}

/// 攒着的一段文字（同一样式、中间没有图片）推成一项；没有原文位置的空格不画（块文字里仍然有）。
pub(super) fn flush_text(out: &mut Vec<Item>, text: &mut Pending, baseline: f32, st: RunStyle) {
    let pending = std::mem::take(text);
    if pending.text.trim_end().is_empty() && pending.source.is_none() {
        return;
    }
    out.push(Item::Text {
        x: pending.x,
        baseline,
        text: pending.text.into(),
        font: st.font,
        faux: st.faux,
        size: st.size,
        color: st.color,
        span: Some(Span {
            start: pending.start,
            advances: pending.advances.into(),
            source: pending.source,
            jumps: (!pending.jumps.is_empty()).then(|| pending.jumps.into()),
        }),
    });
}

/// `inline` 中第 `at` 个字节在原文中的位置（相对顶层块）。
pub(super) fn source_of(inline: &Inline, at: usize) -> Option<u32> {
    inline.source_of(at).and_then(|s| u32::try_from(s).ok())
}

/// 返回各行的范围：按 `width`（逻辑像素）把 `atoms` 分成行。
pub(super) fn break_lines(atoms: &[Atom], width: f32) -> Vec<std::ops::Range<usize>> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut i = 0;
    let mut x = 0.0;
    let mut last_break: Option<usize> = None;
    while i < atoms.len() {
        let atom = &atoms[i];
        if matches!(atom.kind, AtomKind::Newline) {
            lines.push(start..i);
            start = i + 1;
            i = start;
            x = 0.0;
            last_break = None;
            continue;
        }
        if atom.brk && i > start {
            last_break = Some(i);
        }
        // 保留 0.01 逻辑像素的余量：测得的宽度加上边距再减去（表格的列宽）会产生浮点误差，
        // 恰好放得下的最后一个字符不应折到下一行。
        if x + atom.width > width + 0.01 && i > start && !atom.space {
            // 没有可断处、只能在字与字之间强制断行时，若下一行将以不能出现在行首的标点或行内代码
            // 结尾的留白开头，断点向前移一个字，使它与前一个字一起换行；行内代码开头的留白不留在
            // 行尾。
            let forced = |mut at: usize| {
                while at > start + 1
                    && match atoms[at].kind {
                        AtomKind::Char(c) => no_break_before(c),
                        AtomKind::Pad => !atoms[at].brk,
                        _ => false,
                    }
                {
                    at -= 1;
                }
                if at > start + 1
                    && matches!(atoms[at - 1].kind, AtomKind::Pad)
                    && atoms[at - 1].brk
                {
                    at -= 1;
                }
                at
            };
            let at = last_break
                .filter(|&b| b > start)
                .unwrap_or_else(|| forced(i));
            lines.push(start..at);
            start = at;
            while start < atoms.len() && atoms[start].space {
                start += 1;
            }
            i = start;
            x = 0.0;
            last_break = None;
            continue;
        }
        x += atom.width;
        i += 1;
    }
    if start < atoms.len() || lines.is_empty() {
        lines.push(start..atoms.len());
    }
    lines
}

pub(super) fn is_space(c: char) -> bool {
    c == ' ' || c == '\t'
}

/// 中日韩文字和全角标点：每个字前后都可以换行。
pub(super) fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFFEF
        | 0x20000..=0x2FA1F)
}

/// 是否可以在字 `p` 与紧随其后的 `c` 之间换行。
///
/// 空格之后、中日韩文字前后可以换行；`c` 不能出现在行首时不换行；`p` 不能出现在行尾时，除非
/// `p` 是空格，否则不换行。
pub(super) fn can_break(p: char, c: char) -> bool {
    (is_space(p) || is_cjk(p) || is_cjk(c))
        && !no_break_before(c)
        && (is_space(p) || !no_break_after(p))
}

/// 标点 `c` 是否不能出现在行首。
///
/// 包括中点 `·`、`・`：用空格隔开的中点作为分隔符时，留在前一个词所在行的末尾。
pub(super) fn no_break_before(c: char) -> bool {
    "，。．、；：？！）〕］｝」』】》〉〗〙〟…‥—”’»›,.;:?!)]}%·・".contains(c)
}

/// 标点 `c` 是否不能出现在行尾。
pub(super) fn no_break_after(c: char) -> bool {
    "（〔［｛「『【《〈〖〘〝“‘«‹([{".contains(c)
}

/// 行内图片显示面积的上限（逻辑像素的平方）。
///
/// 图片按显示大小分配像素，显示大小取自文档（`height` 属性、SVG 自身的尺寸），不限制时一张
/// 图即可要求任意多的内存。取自调参：1600 万相当于 800 × 20000 的长截图，更大的图按比例
/// 缩小；长边因此不超过 1600 万，仍可由 `f32` 逐一表示。
pub(super) const MAX_IMAGE_AREA: f32 = 16_000_000.0;

/// 返回把 `width` × `height`（逻辑像素，均不小于 1）按比例缩小到 [`MAX_IMAGE_AREA`] 以内的
/// 大小，每边至少 1 像素；已在上限以内时原样返回。
pub(super) fn bounded(width: f32, height: f32) -> (f32, f32) {
    let shrink = (MAX_IMAGE_AREA / (width * height)).sqrt();
    if shrink >= 1.0 {
        return (width, height);
    }
    let side = |side: f32| (side * shrink).floor().clamp(1.0, MAX_IMAGE_AREA);
    (side(width), side(height))
}
