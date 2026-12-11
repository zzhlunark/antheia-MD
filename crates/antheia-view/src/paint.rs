//! 把排版项画到帧上。坐标：排版项相对顶层块左上角，`origin` 是该块左上角的窗口坐标。

use antheia_engine::typeset::{Color, FontKind, Item, LaidBlock, Rect, rounded_outline};
use cpui::{Frame, Rect as URect};

use crate::fonts::Fonts;
use crate::images::ImageStore;

/// 排版颜色转 cpui 颜色。
pub fn color(c: Color) -> cpui::Color {
    cpui::Color { r: c.r, g: c.g, b: c.b, a: c.a }
}

pub(crate) fn rect(origin: (f32, f32), r: Rect) -> URect {
    URect::new(origin.0 + r.x, origin.1 + r.y, r.w, r.h)
}

/// 画一块里的项（按 `items` 给出的序号，先画的在下）。`clip` 是可见范围（窗口坐标）。
#[allow(clippy::too_many_arguments)]
pub fn paint_block(
    frame: &mut Frame<'_>,
    images: &ImageStore,
    failed: &dyn Fn(&std::path::Path) -> bool,
    palette: &crate::palette::Palette,
    block: &LaidBlock,
    items: &[u32],
    origin: (f32, f32),
    muted: Color,
    clip: URect,
) {
    for &i in items {
        match &block.items[i as usize] {
            Item::Text { x, baseline, text, font, faux, size, color: c, span } => {
                let f = Fonts::font(*font, *faux, *size);
                let mut pen = origin.0 + x;
                let base = origin.1 + baseline;
                let ink = color(*c);
                for (k, ch) in text.chars().enumerate() {
                    if matches!(ch, '\n' | '\r') {
                        continue;
                    }
                    let adv = span.as_ref().and_then(|sp| sp.advances.get(k).copied()).unwrap_or_else(|| frame.advance(f, ch));
                    if !ch.is_whitespace() {
                        frame.glyph(f, (pen, base), ch, ink, clip);
                    }
                    pen += adv;
                }
            }
            Item::Fill { rect: r, color: c, radius } => {
                frame.rect_clipped(rect(origin, *r), *radius, color(*c), clip);
            }
            Item::Corners { rect: r, color: c, radii } => {
                frame.rect_clipped(rect(origin, *r), *radii, color(*c), clip);
            }
            Item::Path { strokes, width, color: c, .. } => {
                let moved: Vec<cpui::Stroke> = strokes.iter().map(|s| shift(*s, origin)).collect();
                frame.stroke(&moved, width.max(0.5), color(*c), clip);
            }
            Item::Polygon { points, color: c, .. } => {
                let pts: Vec<(f32, f32)> = points.iter().map(|(x, y)| (origin.0 + x, origin.1 + y)).collect();
                frame.polygon(&pts, color(*c), clip);
            }
            Item::Check { rect: r, checked, .. } => paint_check(frame, rect(origin, *r), *checked, muted, palette, clip),
            Item::Image { rect: r, path, .. } => {
                let b = rect(origin, *r);
                // 还在读或读不到：淡底色加细边框的占位框，读不到时写明文件名。
                if !images.draw(frame, path, b, clip.intersect(b)) {
                    {
                        frame.rect_clipped(b, 6.0, color(muted.alpha(0.08)), clip);
                        let edge: Vec<cpui::Stroke> = rounded_outline(b.x, b.y, b.w, b.h, 6.0).iter().map(|s| shift(*s, (0.0, 0.0))).collect();
                        frame.stroke(&edge, 1.0, color(muted.alpha(0.35)), clip);
                        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        let label = if failed(path) { format!("图片无法加载：{name}") } else { format!("正在加载：{name}") };
                        let f = Fonts::font(FontKind::Prose, Default::default(), 13.0);
                        let inner = URect::new(b.x + 12.0, b.y, (b.w - 24.0).max(0.0), b.h).intersect(clip);
                        frame.text(f, (b.x + 12.0, b.y + b.h / 2.0 + 13.0 * 0.35), &label, color(muted), inner);
                    }
                }
            }
            Item::Link { .. } | Item::Spot { .. } | Item::Code { .. } | Item::Table { .. } => {}
        }
    }
}

/// 排版的描边换到窗口坐标。
pub(crate) fn shift(s: antheia_engine::typeset::Stroke, (dx, dy): (f32, f32)) -> cpui::Stroke {
    use antheia_engine::typeset::Stroke as S;
    match s {
        S::Line(x0, y0, x1, y1) => cpui::Stroke::Line(x0 + dx, y0 + dy, x1 + dx, y1 + dy),
        S::Circle(x, y, r) => cpui::Stroke::Circle(x + dx, y + dy, r),
        S::Arc(x, y, r, a, b) => cpui::Stroke::Arc(x + dx, y + dy, r, a, b),
    }
}

/// 任务列表的勾选框：圆角方框；勾选后填强调色并画一道对勾。
fn paint_check(frame: &mut Frame<'_>, b: URect, checked: bool, muted: Color, palette: &crate::palette::Palette, clip: URect) {
    if checked {
        frame.rect_clipped(b, 4.0, color(palette.check), clip);
        let (x, y, w, h) = (b.x, b.y, b.w, b.h);
        let tick = [
            cpui::Stroke::Line(x + w * 0.25, y + h * 0.52, x + w * 0.43, y + h * 0.70),
            cpui::Stroke::Line(x + w * 0.43, y + h * 0.70, x + w * 0.76, y + h * 0.32),
        ];
        frame.stroke(&tick, 1.8, color(palette.check_mark), clip);
    } else {
        let edge: Vec<cpui::Stroke> = rounded_outline(b.x, b.y, b.w, b.h, 4.0).iter().map(|s| shift(*s, (0.0, 0.0))).collect();
        frame.stroke(&edge, 1.0, color(muted.alpha(0.7)), clip);
    }
}

/// 表格里整行选中的行：套一个外框，提示按删除会把这几行整行去掉。`at` 是块在画布上的左上角。
pub(crate) fn doomed_rows(frame: &mut Frame<'_>, block: &antheia_engine::typeset::LaidBlock, rows: std::ops::Range<usize>, at: (f32, f32), c: cpui::Color, clip: URect) {
    use antheia_engine::typeset::{Item, Rect as R, rounded_frame};
    let Some((rect, heights)) = block.items.iter().find_map(|it| match it {
        Item::Table { rect, rows, .. } => Some((*rect, rows.clone())),
        _ => None,
    }) else {
        return;
    };
    if rows.end > heights.len() || rows.is_empty() {
        return;
    }
    let y = rect.y + heights[..rows.start].iter().sum::<f32>();
    let h = heights[rows].iter().sum::<f32>() + 1.0;
    // 宽表格横向滚动时只框看得见的那一段。
    let (x0, x1) = match block.scrolls.first() {
        Some(s) => (rect.x.max(s.rect.x), rect.right().min(s.rect.right())),
        None => (rect.x, rect.right()),
    };
    let strokes: Vec<cpui::Stroke> = rounded_frame(R::new(x0 - 1.0, y - 1.0, x1 - x0 + 2.0, h + 2.0), 6.0).into_iter().map(|s| shift(s, at)).collect();
    frame.stroke(&strokes, 1.5, c, clip);
}
