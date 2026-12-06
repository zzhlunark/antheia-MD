//! 把一小段排好的内容（公式、Mermaid 图）画成 SVG，嵌进导出的 HTML。

use std::fmt::Write as _;

use antheia_engine::Theme;
use antheia_engine::typeset::{Color, FontKind, Item, Stroke};

use crate::escape;
use crate::lay::lay;
use crate::measure::FontMeasure;

/// 排 `snippet`（一段 Markdown，比如 `$x^2$`、```` ```mermaid ````），返回贴着内容裁好的 SVG。
pub(crate) fn snippet(snippet: &str, width: f32, base: f32, theme: &Theme, m: &mut FontMeasure<'_>) -> Option<String> {
    let laid = lay(snippet, None, width, base, theme, m);
    let laid = laid.laid();
    let mut items = Vec::new();
    for (i, (_, b)) in laid.blocks.iter().enumerate() {
        items.extend(b.items.iter().map(|it| (laid.tops[i], it)));
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (top, it) in &items {
        if matches!(it, Item::Link { .. } | Item::Spot { .. } | Item::Code { .. } | Item::Table { .. }) {
            continue;
        }
        let (a, b) = it.span_x();
        let (c, d) = it.span_y();
        x0 = x0.min(a);
        x1 = x1.max(b);
        y0 = y0.min(top + c);
        y1 = y1.max(top + d);
    }
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let (w, h) = (x1 - x0, y1 - y0);
    let mut s = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{x0:.1} {y0:.1} {w:.1} {h:.1}" width="{w:.0}" height="{h:.0}">"#);
    for (top, it) in items {
        paint(&mut s, top, it);
    }
    s.push_str("</svg>");
    Some(s)
}

fn rgba(c: Color) -> String {
    let k = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    if c.a >= 0.999 {
        format!("#{:02x}{:02x}{:02x}", k(c.r), k(c.g), k(c.b))
    } else {
        format!("rgba({},{},{},{:.3})", k(c.r), k(c.g), k(c.b), c.a)
    }
}

fn family(kind: FontKind) -> &'static str {
    match kind {
        FontKind::Math => "KaTeX_Main,'Latin Modern Math','Cambria Math','Times New Roman',serif",
        FontKind::Mono | FontKind::MonoItalic | FontKind::Terminal | FontKind::TerminalItalic => "ui-monospace,Consolas,monospace",
        _ => "inherit",
    }
}

fn paint(s: &mut String, top: f32, it: &Item) {
    match it {
        Item::Text { x, baseline, text, font, faux, size, color, span } => {
            if text.trim().is_empty() {
                return;
            }
            // 每个字的横坐标都写上：浏览器换了字体，公式里的上下标也不会错位。
            let mut xs = String::new();
            match span {
                Some(sp) if sp.advances.len() == text.chars().count() => {
                    let mut pen = *x;
                    for a in sp.advances.iter() {
                        let _ = write!(xs, "{pen:.2} ");
                        pen += a;
                    }
                }
                _ => {
                    let _ = write!(xs, "{x:.2}");
                }
            }
            let _ = write!(
                s,
                r#"<text x="{}" y="{:.2}" font-size="{size:.2}" font-family="{}" fill="{}"{}{}>{}</text>"#,
                xs.trim_end(),
                top + baseline,
                family(*font),
                rgba(*color),
                if faux.bold { r#" font-weight="700""# } else { "" },
                if faux.italic || matches!(font, FontKind::MonoItalic) { r#" font-style="italic""# } else { "" },
                escape(text),
            );
        }
        Item::Fill { rect, color, radius } => {
            let _ = write!(s, r#"<rect x="{:.2}" y="{:.2}" width="{:.2}" height="{:.2}" rx="{radius:.1}" fill="{}"/>"#, rect.x, top + rect.y, rect.w, rect.h, rgba(*color));
        }
        Item::Corners { rect, color, radii } => {
            let r = radii.iter().copied().fold(0.0f32, f32::max);
            let _ = write!(s, r#"<rect x="{:.2}" y="{:.2}" width="{:.2}" height="{:.2}" rx="{r:.1}" fill="{}"/>"#, rect.x, top + rect.y, rect.w, rect.h, rgba(*color));
        }
        Item::Path { strokes, width, color, .. } => {
            let mut d = String::new();
            for st in strokes.iter() {
                match *st {
                    Stroke::Line(a, b, c, e) => {
                        let _ = write!(d, "M{a:.2} {:.2}L{c:.2} {:.2}", top + b, top + e);
                    }
                    Stroke::Circle(cx, cy, r) => {
                        let cy = top + cy;
                        let _ = write!(d, "M{:.2} {cy:.2}a{r:.2} {r:.2} 0 1 0 {:.2} 0a{r:.2} {r:.2} 0 1 0 {:.2} 0", cx - r, 2.0 * r, -2.0 * r);
                    }
                    Stroke::Arc(cx, cy, r, from, to) => {
                        let (sx, sy) = (cx + r * from.cos(), top + cy + r * from.sin());
                        let (ex, ey) = (cx + r * to.cos(), top + cy + r * to.sin());
                        let large = u8::from((to - from).abs() > std::f32::consts::PI);
                        let _ = write!(d, "M{sx:.2} {sy:.2}A{r:.2} {r:.2} 0 {large} 1 {ex:.2} {ey:.2}");
                    }
                }
            }
            let _ = write!(s, r#"<path d="{d}" fill="none" stroke="{}" stroke-width="{width:.2}" stroke-linecap="round"/>"#, rgba(*color));
        }
        Item::Polygon { points, color, .. } => {
            let pts: Vec<String> = points.iter().map(|(x, y)| format!("{x:.2},{:.2}", top + y)).collect();
            let _ = write!(s, r#"<polygon points="{}" fill="{}"/>"#, pts.join(" "), rgba(*color));
        }
        _ => {}
    }
}
