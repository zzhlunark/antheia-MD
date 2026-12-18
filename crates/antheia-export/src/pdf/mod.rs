//! PDF 导出：按 A4 版心排版，把排版结果逐项画成 PDF 内容流，内嵌一个系统中文字体。
//!
//! 排版以逻辑像素进行，画到纸面时整体缩放（一个像素 0.75pt）；纸面坐标 y 朝上，内容流开头
//! 用一个翻转矩阵把 y 改回朝下，后面直接用排版坐标作画。

mod encoding;
mod file;
mod font;
mod image;
mod subset;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use antheia_engine::Theme;
use antheia_engine::typeset::{Color, Item, Rect, Stroke};
use antheia_md::Block;

use crate::lay::lay;
use crate::measure::FontMeasure;
use encoding::Encoding;
use file::{assemble_pdf, encode_hex, text_pdf};
pub(crate) use font::find_cjk_font as find_font;
use image::{PdfImage, load_pdf_image, resolve_image_path};

pub(crate) const PAGE_W: f32 = 595.28;
pub(crate) const PAGE_H: f32 = 841.89;
const MARGIN: f32 = 56.0;
const FOOTER: f32 = 26.0;
/// 一个逻辑像素在纸面上的点数。
const S: f32 = 0.75;

/// 页眉、页脚模板：`{title}`、`{page}`、`{pages}` 在导出时替换。都为空时只在多页时画页码。
#[derive(Clone, Debug, Default)]
pub struct Chrome {
    pub header: String,
    pub footer: String,
}

impl Chrome {
    fn expand(t: &str, title: &str, page: usize, pages: usize) -> String {
        t.replace("{title}", title)
            .replace("{page}", &page.to_string())
            .replace("{pages}", &pages.to_string())
    }
}

pub(crate) fn resolve(base: Option<&Path>, url: &str) -> Option<PathBuf> {
    resolve_image_path(base.unwrap_or(Path::new(".")), url)
}

/// 把 `source` 导出成 PDF，嵌入字体 `font`（一般是编辑器自带的正文字体，只嵌用到的字形）；
/// 没给时找系统中文字体，都没有就退回纯文本 PDF。
pub fn pdf(
    source: &str,
    title: &str,
    theme: &Theme,
    base_dir: Option<&Path>,
    chrome: &Chrome,
    font: Option<&[u8]>,
) -> Vec<u8> {
    let found = if font.is_none() { find_font() } else { None };
    let (font, face_index): (&[u8], u32) = match (font, found.as_ref()) {
        (Some(bytes), _) => (bytes, 0),
        (None, Some(found)) => (&found.bytes, found.face_index),
        (None, None) => return text_pdf(source, title),
    };
    let Ok(face) = ttf_parser::Face::parse(font, face_index) else {
        return text_pdf(source, title);
    };
    let Some(mut encoding) = Encoding::new(&face) else {
        return text_pdf(source, title);
    };
    let mut m = FontMeasure::new(Some(face.clone()));
    let width = (PAGE_W - MARGIN * 2.0) / S;
    let doc = lay(source, base_dir, width, 16.0, theme, &mut m);
    let laid = doc.laid();
    let parsed = doc.engine.parsed();

    // 所有项换成整篇坐标。
    let mut items: Vec<(f32, &Item)> = Vec::new();
    for (i, (_, b)) in laid.blocks.iter().enumerate() {
        items.extend(b.items.iter().map(|it| (laid.tops[i], it)));
    }
    let heads: Vec<(usize, f32, f32)> = parsed
        .blocks
        .iter()
        .enumerate()
        .filter(|(_, b)| matches!(b, Block::Heading(..)))
        .filter_map(|(i, _)| {
            Some((
                i,
                *laid.tops.get(i)?,
                laid.tops.get(i)? + laid.blocks.get(i)?.1.height,
            ))
        })
        .collect();
    let page_h = (PAGE_H - MARGIN * 2.0 - FOOTER) / S;
    let breaks = paginate(&items, &heads, laid.height, page_h);

    // 用到的字与字形号。
    for (_, it) in &items {
        if let Item::Text { text, .. } = it {
            encoding.take(&face, &plain_math(text).0);
        }
    }
    let pages_n = breaks.len();
    let chrome_text: Vec<(String, String)> = (1..=pages_n)
        .map(|p| {
            let footer = if chrome.footer.is_empty() && pages_n > 1 {
                format!("{p} / {pages_n}")
            } else {
                Chrome::expand(&chrome.footer, title, p, pages_n)
            };
            (Chrome::expand(&chrome.header, title, p, pages_n), footer)
        })
        .collect();
    for (h, f) in &chrome_text {
        encoding.take(&face, h);
        encoding.take(&face, f);
    }

    let bg = theme.surface;
    let mut images: Vec<PdfImage> = Vec::new();
    let mut image_ix: HashMap<PathBuf, Option<usize>> = HashMap::new();
    let mut pages = Vec::new();
    for (p, &(start, end)) in breaks.iter().enumerate() {
        let mut c = String::new();
        let _ = writeln!(c, "{} rg 0 0 {PAGE_W} {PAGE_H} re f", rgb(bg));
        let _ = writeln!(
            c,
            "q {MARGIN} {:.2} {:.2} {:.2} re W n",
            MARGIN + FOOTER,
            PAGE_W - MARGIN * 2.0 + 40.0,
            PAGE_H - MARGIN * 2.0 - FOOTER
        );
        let _ = writeln!(
            c,
            "{S} 0 0 {} {MARGIN} {:.3} cm",
            -S,
            PAGE_H - MARGIN + start * S
        );
        for &(top, it) in &items {
            let (a, b) = it.span_y();
            let (a, b) = (top + a, top + b);
            let on_page = match it {
                Item::Text { baseline, .. } => (start..end).contains(&(top + baseline)),
                Item::Image { rect, .. } => (start..end).contains(&(top + rect.y)),
                _ => b > start && a < end,
            };
            if !on_page {
                continue;
            }
            draw(&mut c, top, it, bg, &encoding.codes, &mut |path: &Path| {
                *image_ix.entry(path.to_path_buf()).or_insert_with(|| {
                    let img = load_pdf_image(path)?;
                    images.push(img);
                    Some(images.len() - 1)
                })
            });
        }
        c.push_str("Q\n");
        let (header, footer) = &chrome_text[p];
        for (text, y) in [(header, PAGE_H - MARGIN * 0.55), (footer, MARGIN * 0.6)] {
            if text.is_empty() {
                continue;
            }
            let size = 9.0;
            let w = text
                .chars()
                .map(|ch| {
                    face.glyph_index(ch)
                        .and_then(|g| face.glyph_hor_advance(g))
                        .map_or(500.0, f32::from)
                })
                .sum::<f32>()
                / f32::from(face.units_per_em())
                * size;
            let _ = writeln!(
                c,
                "BT /F1 {size} Tf {} rg 1 0 0 1 {:.2} {y:.2} Tm {} Tj ET",
                rgb(blend(theme.muted, bg)),
                (PAGE_W - w) / 2.0,
                encode_hex(text, &encoding.codes)
            );
        }
        pages.push(c);
    }

    let bookmarks: Vec<(String, usize, f32)> = heads
        .iter()
        .filter_map(|&(i, top, _)| {
            let Block::Heading(_, inline) = &parsed.blocks[i] else {
                return None;
            };
            let p = breaks.iter().position(|&(s, e)| top >= s && top < e)?;
            let text = inline
                .text
                .replace(antheia_md::IMAGE_MARK, "")
                .trim()
                .to_owned();
            Some((text, p, PAGE_H - MARGIN - (top - breaks[p].0) * S))
        })
        .collect();
    let gids: Vec<u16> = encoding.used.iter().map(|&(_, gid, _)| gid).collect();
    let subset = subset::subset(font, face_index, &gids);
    let embedded_font = encoding.cff_data.or(subset.as_deref()).unwrap_or(font);
    assemble_pdf(
        &face,
        embedded_font,
        encoding.kind(),
        &encoding.used,
        pages,
        bookmarks,
        &images,
    )
}

/// 定每页的起止（整篇坐标）：不把一行字、一张图切成两半，标题不落在页底。
fn paginate(items: &[(f32, &Item)], heads: &[(usize, f32, f32)], total: f32, page: f32) -> Vec<(f32, f32)> {
    // 不可切开的范围：文字行、图片。
    let mut solid: Vec<(f32, f32)> = items
        .iter()
        .filter_map(|&(top, it)| match it {
            Item::Text { baseline, size, .. } => Some((top + baseline - size * 1.05, top + baseline + size * 0.35)),
            Item::Image { rect, .. } => Some((top + rect.y, top + rect.bottom())),
            _ => None,
        })
        .filter(|(a, b)| b - a < page)
        .collect();
    solid.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    let mut start = 0.0f32;
    while start < total - 0.5 {
        let mut end = start + page;
        if end < total {
            loop {
                let mut moved = false;
                for &(a, b) in &solid {
                    if a > start && a < end && b > end {
                        end = a;
                        moved = true;
                    }
                }
                for &(_, a, b) in heads {
                    if a > start && a < end && b + page * 0.06 > end {
                        end = a;
                        moved = true;
                    }
                }
                if !moved {
                    break;
                }
            }
            if end <= start + page * 0.2 {
                end = start + page;
            }
        } else {
            end = total;
        }
        out.push((start, end));
        start = end;
    }
    if out.is_empty() {
        out.push((0.0, page));
    }
    out
}

/// 半透明色先叠在纸色上，PDF 里只用不透明色。
fn blend(c: Color, bg: Color) -> Color {
    let a = c.a.clamp(0.0, 1.0);
    Color { r: c.r * a + bg.r * (1.0 - a), g: c.g * a + bg.g * (1.0 - a), b: c.b * a + bg.b * (1.0 - a), a: 1.0 }
}

fn rgb(c: Color) -> String {
    format!("{:.3} {:.3} {:.3}", c.r, c.g, c.b)
}

/// 圆角矩形路径（各角半径 `r`：左上、右上、右下、左下）。
fn round_rect(c: &mut String, rect: &Rect, top: f32, r: [f32; 4]) {
    let (x, y, w, h) = (rect.x, top + rect.y, rect.w, rect.h);
    let lim = (w.min(h) / 2.0).max(0.0);
    let [a, b, d, e] = r.map(|v| v.min(lim));
    const K: f32 = 0.5523;
    let _ = write!(c, "{:.2} {y:.2} m {:.2} {y:.2} l ", x + a, x + w - b);
    let _ = write!(c, "{:.2} {y:.2} {:.2} {:.2} {:.2} {:.2} c ", x + w - b + b * K, x + w, y + b - b * K, x + w, y + b);
    let _ = write!(c, "{:.2} {:.2} l ", x + w, y + h - d);
    let _ = write!(c, "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ", x + w, y + h - d + d * K, x + w - d + d * K, y + h, x + w - d, y + h);
    let _ = write!(c, "{:.2} {:.2} l ", x + e, y + h);
    let _ = write!(c, "{:.2} {:.2} {x:.2} {:.2} {x:.2} {:.2} c ", x + e - e * K, y + h, y + h - e + e * K, y + h - e);
    let _ = write!(c, "{x:.2} {:.2} l ", y + a);
    let _ = writeln!(c, "{x:.2} {:.2} {:.2} {y:.2} {:.2} {y:.2} c h f", y + a - a * K, x + a - a * K, x + a);
}

fn draw(c: &mut String, top: f32, it: &Item, bg: Color, code_of: &HashMap<char, u16>, image: &mut dyn FnMut(&Path) -> Option<usize>) {
    match it {
        Item::Text { x, baseline, text, faux, size, color, .. } => {
            if text.trim().is_empty() {
                return;
            }
            let col = rgb(blend(*color, bg));
            let (text, math) = plain_math(text);
            // 坐标系 y 朝下：字形矩阵再翻一次才是正的；斜体向右倾。
            let skew = if faux.italic || math { -0.2 } else { 0.0 };
            let bold = if faux.bold { format!("2 Tr {:.2} w {col} RG ", size * 0.035) } else { String::new() };
            let _ = writeln!(c, "BT /F1 {size:.2} Tf {col} rg {bold}1 0 {skew} -1 {x:.2} {:.2} Tm {} Tj ET{}", top + baseline, encode_hex(&text, code_of), if faux.bold { " 0 Tr" } else { "" });
        }
        Item::Fill { rect, color, radius } => {
            let _ = write!(c, "{} rg ", rgb(blend(*color, bg)));
            if *radius > 0.0 {
                round_rect(c, rect, top, [*radius; 4]);
            } else {
                let _ = writeln!(c, "{:.2} {:.2} {:.2} {:.2} re f", rect.x, top + rect.y, rect.w, rect.h);
            }
        }
        Item::Corners { rect, color, radii } => {
            let _ = write!(c, "{} rg ", rgb(blend(*color, bg)));
            round_rect(c, rect, top, *radii);
        }
        Item::Check { rect, checked, .. } => {
            let _ = writeln!(c, "0.55 0.55 0.55 RG 1 w {:.2} {:.2} {:.2} {:.2} re S", rect.x, top + rect.y, rect.w, rect.h);
            if *checked {
                let (x, y, w, h) = (rect.x, top + rect.y, rect.w, rect.h);
                let _ = writeln!(c, "1.6 w {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l S", x + w * 0.22, y + h * 0.52, x + w * 0.42, y + h * 0.72, x + w * 0.8, y + h * 0.3);
            }
        }
        Item::Image { rect, path, .. } => {
            if let Some(k) = image(path) {
                let _ = writeln!(c, "q {:.2} 0 0 {:.2} {:.2} {:.2} cm /Im{k} Do Q", rect.w, -rect.h, rect.x, top + rect.y + rect.h);
            }
        }
        Item::Path { strokes, width, color, .. } => {
            let _ = write!(c, "{} RG {width:.2} w 1 J ", rgb(blend(*color, bg)));
            for st in strokes.iter() {
                match *st {
                    Stroke::Line(a, b, d, e) => {
                        let _ = write!(c, "{a:.2} {:.2} m {d:.2} {:.2} l ", top + b, top + e);
                    }
                    Stroke::Circle(cx, cy, r) => arc(c, cx, top + cy, r, 0.0, std::f32::consts::TAU),
                    Stroke::Arc(cx, cy, r, from, to) => arc(c, cx, top + cy, r, from, to),
                }
            }
            c.push_str("S\n");
        }
        Item::Polygon { points, color, .. } => {
            let _ = write!(c, "{} rg ", rgb(blend(*color, bg)));
            for (i, (x, y)) in points.iter().enumerate() {
                let _ = write!(c, "{x:.2} {:.2} {} ", top + y, if i == 0 { "m" } else { "l" });
            }
            c.push_str("h f\n");
        }
        _ => {}
    }
}

fn arc(c: &mut String, cx: f32, cy: f32, r: f32, from: f32, to: f32) {
    let n = (((to - from).abs() / 0.3).ceil() as usize).max(2);
    for i in 0..=n {
        let t = from + (to - from) * i as f32 / n as f32;
        let _ = write!(c, "{:.2} {:.2} {} ", cx + r * t.cos(), cy + r * t.sin(), if i == 0 { "m" } else { "l" });
    }
}

/// 公式里的数学字母（U+1D400 起的斜体、粗体字母和数字）普通字体里没有，换回基本字母，
/// 是否含斜体字母一并返回。
fn plain_math(text: &str) -> (std::borrow::Cow<'_, str>, bool) {
    if !text.chars().any(|c| matches!(c as u32, 0x1D400..=0x1D7FF | 0x210E)) {
        return (text.into(), false);
    }
    let mut italic = false;
    let s = text
        .chars()
        .map(|c| match c as u32 {
            0x210E => {
                italic = true;
                'h'
            }
            v @ 0x1D400..=0x1D6A3 => {
                let (group, k) = ((v - 0x1D400) / 52, (v - 0x1D400) % 52);
                italic |= matches!(group, 1 | 3);
                char::from_u32(if k < 26 { 'A' as u32 + k } else { 'a' as u32 + k - 26 }).unwrap_or(c)
            }
            v @ 0x1D7CE..=0x1D7FF => char::from_u32('0' as u32 + (v - 0x1D7CE) % 10).unwrap_or(c),
            _ => c,
        })
        .collect::<String>();
    (s.into(), italic)
}
