//! 行内文字的排版：拆成一个个字、量宽度、按规则换行，再按样式合成一段段文字。
//!
//! [`Cx::flow_at`] 排一段行内文字（段落、标题、表格单元格都走这里），图片、行内公式、
//! 行内代码的留白各是一个不可再分的单位；换行规则见 [`break_lines`]。坐标和尺寸都是逻辑像素。

use std::path::PathBuf;
use std::sync::Arc;

use antheia_md::{Align, IMAGE_MARK, Inline, Length, Style};
use crate::geom::{Color, Faux, FontKind, Rect};

use super::math::MathBox;
use super::{Cx, Flow, Item, Para, Span};
use crate::ImageSlot;

/// 行内文字拆出的一个单位（一个字、图片、行内代码两边的留白）。
/// 查找 emoji 序列的起点时向前看的字符数上限（个）：Unicode 推荐的 emoji 序列最长 10 个
/// 字符（带肤色的多人组合），取 16 留有余量。
const SEQUENCE_LOOKBACK: usize = 16;

/// 字符 `c` 接在 `atoms` 末尾的若干字符之后组成 emoji 序列时，返回序列第一个字符在 `atoms`
/// 中的下标；只看样式 `run` 相同的连续字符，取最长的一个序列。
fn sequence_start(atoms: &[Atom], c: char, run: usize) -> Option<usize> {
    let tail: Vec<char> = atoms
        .iter()
        .rev()
        .take(SEQUENCE_LOOKBACK)
        .map_while(|a| match a.kind {
            AtomKind::Char(p) if a.run == run => Some(p),
            _ => None,
        })
        .collect();
    (1..=tail.len()).rev().find_map(|count| {
        let unit = tail[..count].iter().rev().copied().chain([c]);
        (winc_emoji::sequence_len(unit) == count + 1).then(|| atoms.len() - count)
    })
}

struct Atom {
    kind: AtomKind,
    /// 宽度（逻辑像素）。
    width: f32,
    /// 在样式表（`atoms` 返回的第二项）中的序号。
    run: usize,
    /// 这一个前面能不能换行。
    brk: bool,
    /// 是否空格：折行时行首的空格去掉，行尾的空格不算进底色和链接范围。
    space: bool,
    /// 在原文中的位置（字节偏移，相对顶层块）；由原文生成的文字为 `None`。
    source: Option<u32>,
}

enum AtomKind {
    /// 一个字符（制表符已换成空格）。
    Char(char),
    /// 行内代码两边的留白。
    Pad,
    /// 行内图片。
    Image {
        /// 图片文件的路径。
        path: PathBuf,
        /// 显示高度（逻辑像素），宽度记在同名的 `width` 字段。
        h: f32,
    },
    /// 行内公式：排好的结果和原文（复制、查找用）。
    Math { b: Arc<MathBox>, tex: Arc<str> },
    /// 原文里的硬换行（`<br>`、行尾两个空格）。
    Newline,
}

/// 一段样式解析好以后的字体、字号和颜色。
#[derive(Clone, Copy)]
struct RunStyle {
    /// 字体（正文用界面字体，行内代码用等宽字体）。
    font: FontKind,
    /// 模拟粗体、斜体。
    faux: Faux,
    /// 字号（逻辑像素）。
    size: f32,
    /// 文字颜色。
    color: Color,
    /// 样式位（`Style` 的位或）：决定底色、下划线、删除线、链接。
    flags: u16,
    /// 链接在 `Inline::links` 中的序号，从 1 起；不是链接时为 0。
    link: u16,
    /// 基线上移多少（脚注编号是上标）。
    rise: f32,
}

impl Cx<'_, '_> {
    fn style_of(&self, style: Style, para: Para) -> RunStyle {
        let code = style.has(Style::CODE);
        let note = style.has(Style::NOTE);
        let (sup, sub) = (style.has(Style::SUP), style.has(Style::SUB));
        let size = if code {
            para.size * 0.85
        } else if note || sup || sub {
            para.size * 0.75
        } else if style.has(Style::SMALL) {
            para.size * 0.85
        } else {
            para.size
        };
        RunStyle {
            font: if code {
                FontKind::Mono
            } else {
                FontKind::Prose
            },
            faux: Faux {
                bold: !code && (para.bold || style.has(Style::STRONG)),
                italic: style.has(Style::EMPHASIS),
            },
            size,
            color: if style.has(Style::SYNTAX) {
                self.colors.muted
            } else if style.link != 0 || note {
                self.colors.link
            } else {
                para.color
            },
            flags: style.flags,
            link: style.link,
            rise: if note || sup {
                para.size * 0.35
            } else if sub {
                -para.size * 0.15
            } else {
                0.0
            },
        }
    }

    /// 返回图片 `url` 的本地路径（网址的图片是下载到的缓存文件）和显示大小（逻辑像素）。
    ///
    /// 读不了或还在读时给一个占位框的大小。
    fn image(
        &mut self,
        image: &antheia_md::Image,
        room: f32,
    ) -> Option<(PathBuf, f32, f32)> {
        // `<picture>` 给深色外观配了图时，深色主题用它。
        let url = match &image.dark {
            Some(dark) if self.dark => dark,
            _ => &image.url,
        };
        let path = (self.image_path)(url)?;
        let (width, height) = match self.images.get(&path) {
            Some(ImageSlot::Ready {
                width,
                height,
                density,
                ..
            }) => (*width / (*density).max(1), *height / (*density).max(1)),
            // 读不到、还在读：留一个占位框（视图层画边框与说明），不让图片「消失」。
            Some(ImageSlot::Failed) | Some(ImageSlot::Loading) => return Some((path, placeholder(room), 44.0)),
            None => {
                self.wanted.push((path.clone(), url.clone()));
                return Some((path, placeholder(room), 44.0));
            }
        };
        let (w, h) = (width.max(1) as f32, height.max(1) as f32);
        // 百分比按一行的宽度算（README 里 `width="49.45%"` 的几张图并排）。
        // 只量宽度、不限行宽时（`room` 无穷大）按原图大小。
        let width = image.width.and_then(|width| match width {
            Length::Px(px) => Some(px),
            Length::Percent(p) if room.is_finite() => {
                Some((room * p as f32 / 10000.0).floor().max(1.0) as u32)
            }
            Length::Percent(_) => None,
        });
        // HTML 写了宽或高时按它，只写其中一项时另一项按比例计算。
        let zoom = image.zoom.map_or(1.0, |z| z as f32 / 100.0);
        let (w, h) = match (width, image.height) {
            (Some(ww), Some(hh)) => (ww as f32, hh as f32),
            (Some(ww), None) => (ww as f32, h * ww as f32 / w),
            (None, Some(hh)) => (w * hh as f32 / h, hh as f32),
            (None, None) => (w * zoom, h * zoom),
        };
        // 不超过一行的宽度，按比例缩小。
        let fit = (room / w).min(1.0);
        let (w, h) = bounded((w * fit).floor().max(1.0), (h * fit).floor().max(1.0));
        Some((path, w, h))
    }

    /// 把行内文字拆成一个个字，量好宽度、标好哪里能换行。
    fn atoms(&mut self, inline: &Inline, para: Para, room: f32) -> (Vec<Atom>, Vec<RunStyle>) {
        let mut atoms: Vec<Atom> = Vec::with_capacity(inline.text.len());
        let mut runs = Vec::new();
        let mut images = inline.images.iter();
        for (range, style) in inline.runs() {
            let run = runs.len();
            let st = self.style_of(style, para);
            runs.push(st);
            if style.has(Style::MATH) {
                let tex = &inline.text[range.clone()];
                let b = self.math(tex, st.size, false, st.color);
                let width = b.w;
                atoms.push(Atom {
                    kind: AtomKind::Math {
                        b: Arc::new(b),
                        tex: tex.into(),
                    },
                    width,
                    run,
                    brk: true,
                    space: false,
                    source: source_of(inline, range.start),
                });
                continue;
            }
            let code = style.has(Style::CODE);
            let pad = st.size * 0.4;
            let lead = atoms.len();
            if code {
                atoms.push(Atom {
                    kind: AtomKind::Pad,
                    width: pad,
                    run,
                    brk: true,
                    space: false,
                    source: None,
                });
            }
            let start = range.start;
            for (i, c) in inline.text[range].char_indices() {
                // 不对应原文的生成文字（脚注末尾的 ↩）没有原文位置，排出时与正文分为两段。
                let source = inline
                    .char_source_of(start + i)
                    .and_then(|s| u32::try_from(s).ok());
                if c == IMAGE_MARK {
                    let Some(image) = images.next() else { continue };
                    match self.image(image, room) {
                        Some((path, w, h)) => atoms.push(Atom {
                            kind: AtomKind::Image { path, h },
                            width: w,
                            run,
                            brk: true,
                            space: false,
                            source,
                        }),
                        // 无法显示时用替代文字。
                        None => {
                            let alt = if image.alt.is_empty() {
                                "图片"
                            } else {
                                &image.alt
                            };
                            for c in alt.chars() {
                                self.push_char(&mut atoms, c, run, st, source);
                            }
                        }
                    }
                    continue;
                }
                if c == '\n' {
                    atoms.push(Atom {
                        kind: AtomKind::Newline,
                        width: 0.0,
                        run,
                        brk: true,
                        space: false,
                        source,
                    });
                    continue;
                }
                self.push_char(&mut atoms, c, run, st, source);
            }
            if code {
                // 开头的留白和第一个字之间不换行：否则留白留在上一行的行尾，画成一块空的底色。
                if let Some(first) = atoms.get_mut(lead + 1) {
                    first.brk = false;
                }
                atoms.push(Atom {
                    kind: AtomKind::Pad,
                    width: pad,
                    run,
                    brk: false,
                    space: false,
                    source: None,
                });
            }
        }
        // 图片后面可以换行。
        for i in 1..atoms.len() {
            if matches!(
                atoms[i - 1].kind,
                AtomKind::Image { .. } | AtomKind::Math { .. }
            ) {
                atoms[i].brk = true;
            }
        }
        (atoms, runs)
    }

    fn push_char(
        &mut self,
        atoms: &mut Vec<Atom>,
        c: char,
        run: usize,
        st: RunStyle,
        source: Option<u32>,
    ) {
        let c = if c == '\t' { ' ' } else { c };
        let prev = atoms.last().and_then(|a| match a.kind {
            AtomKind::Char(p) => Some(p),
            _ => None,
        });
        // 与前面的字符组成 emoji 序列：整个序列的宽度记在第一个字符上，其余为 0，中间不换行。
        if prev.is_some_and(|p| winc_emoji::may_join(p, c))
            && let Some(start) = sequence_start(atoms, c, run)
        {
            let chars: Vec<char> = atoms[start..]
                .iter()
                .filter_map(|a| match a.kind {
                    AtomKind::Char(p) => Some(p),
                    _ => None,
                })
                .chain([c])
                .collect();
            let widths = self.frame.advances_faux(st.font, st.faux, st.size, &chars);
            for (atom, &width) in atoms[start..].iter_mut().zip(&widths) {
                atom.width = width;
            }
            for atom in &mut atoms[start + 1..] {
                atom.brk = false;
            }
            atoms.push(Atom {
                kind: AtomKind::Char(c),
                width: 0.0,
                run,
                brk: false,
                space: false,
                source,
            });
            return;
        }
        let width = self.frame.advance_faux(st.font, st.faux, st.size, c);
        let brk = match prev {
            Some(p) => can_break(p, c),
            None => !atoms.is_empty(),
        };
        atoms.push(Atom {
            kind: AtomKind::Char(c),
            width,
            run,
            brk,
            space: is_space(c),
            source,
        });
    }

    /// 排一段行内文字：左上角在 `(x, y)`，最宽 `width`。
    ///
    /// 不经过缓存，见 [`Cx::flow`]。
    pub(crate) fn flow_at(
        &mut self,
        inline: &Inline,
        x: f32,
        y: f32,
        width: f32,
        para: Para,
        out: &mut Vec<Item>,
    ) -> Flow {
        let (atoms, runs) = self.atoms(inline, para, width);
        let lines = break_lines(&atoms, width);
        // 没有文字的段落（只有记号的列表项）仍记下原文位置，可编辑的预览中光标落在该行。
        // 光标所在的空段落按原文重新生成，没有对照，取段落的起点。
        let anchor = atoms
            .is_empty()
            .then(|| source_of(inline, 0).or_else(|| u32::try_from(inline.source).ok()))
            .flatten();
        let mut top = y;
        let mut first_baseline = None;
        let main = self.frame.metrics(FontKind::Prose, para.size);
        let mut prev_end = 0;
        for line in lines {
            // 块文字里：`<br>`、硬换行处换行，自动折行处不插入字符。
            if atoms[prev_end..line.start]
                .iter()
                .any(|a| matches!(a.kind, AtomKind::Newline))
            {
                self.text.push('\n');
                self.chars += 1;
            }
            prev_end = line.end;
            let atoms = &atoms[line.clone()];
            // 行高取正文的行距，图片较高时增加该行的高度；基线以下保留正文的下行高度。
            let (mut ascent, mut descent) = (main.ascent, main.descent);
            let mut image_h: f32 = 0.0;
            let mut math_below: f32 = 0.0;
            let mut line_h = para.size * para.line;
            for atom in atoms {
                match &atom.kind {
                    AtomKind::Image { h, .. } => image_h = image_h.max(*h),
                    // 公式较高时增加该行的高度，上下各保留少量间距。
                    AtomKind::Math { b, .. } => {
                        image_h = image_h.max(b.asc + para.size * 0.15);
                        math_below = math_below.max(b.desc + para.size * 0.15);
                    }
                    AtomKind::Char(_) => {
                        let st = runs[atom.run];
                        if st.size > para.size {
                            let m = self.frame.metrics(st.font, st.size);
                            ascent = ascent.max(m.ascent);
                            descent = descent.max(m.descent);
                            line_h = line_h.max(st.size * para.line);
                        }
                    }
                    _ => {}
                }
            }
            let half = ((line_h - ascent - descent) / 2.0).max(0.0);
            let above = (ascent + half).max(image_h);
            let below = (descent + half).max(math_below);
            let baseline = top + above;
            // 只有图片的一行，列表记号的顶端与图片的顶端对齐。
            let text = atoms
                .iter()
                .any(|a| !a.space && matches!(a.kind, AtomKind::Char(_) | AtomKind::Math { .. }));
            let tall = !text && image_h > ascent + half;
            first_baseline.get_or_insert(if tall {
                top + main.cap_height
            } else {
                baseline
            });
            let height = above + below;

            let used: f32 = atoms
                .iter()
                .rev()
                .skip_while(|a| a.space)
                .map(|a| a.width)
                .sum();
            let align = match para.align {
                Align::None => inline.align,
                align => align,
            };
            let mut pen = x + match align {
                Align::Center => ((width - used) / 2.0).max(0.0),
                Align::Right => (width - used).max(0.0),
                Align::None | Align::Left => 0.0,
            };
            self.emit_line(atoms, &runs, &mut pen, baseline, (top, height), inline, out);
            if let Some(source) = anchor {
                out.push(Item::Text {
                    x: pen,
                    baseline,
                    text: "".into(),
                    font: FontKind::Prose,
                    faux: Faux::default(),
                    size: para.size,
                    color: para.color,
                    span: Some(Span {
                        start: self.chars,
                        advances: Arc::from([]),
                        source: Some(source),
                        jumps: None,
                    }),
                });
            }
            top += height;
        }
        self.end_paragraph();
        Flow {
            height: top - y,
            first_baseline,
        }
    }

}


mod emit;
mod breaks;
use breaks::*;

#[cfg(test)]
mod tests;

/// 占位框的宽度：最宽 360，不超过一行。
fn placeholder(room: f32) -> f32 {
    if room.is_finite() { room.min(360.0).max(40.0) } else { 360.0 }
}
