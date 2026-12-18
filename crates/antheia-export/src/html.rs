//! HTML 导出：块和行内样式按语义写成标签，公式与 Mermaid 图用编辑器的排版画成内嵌 SVG，
//! 本地图片内嵌为 data URI，单个文件就能分享。

use std::fmt::Write as _;
use std::path::Path;

use antheia_engine::Theme;
use antheia_md::{Alert, Align, Block, IMAGE_MARK, Inline, Style};

use crate::escape;
use crate::measure::FontMeasure;
use crate::pdf::find_font;

struct Html<'a> {
    out: String,
    theme: &'a Theme,
    base_dir: Option<&'a Path>,
    m: FontMeasure<'a>,
}

/// 把 `source` 导出成一页完整的 HTML。
pub fn html(source: &str, title: &str, theme: &Theme, base_dir: Option<&Path>) -> String {
    let font = find_font();
    let face = font.as_ref().and_then(|font| ttf_parser::Face::parse(&font.bytes, font.face_index).ok());
    let mut h = Html { out: String::new(), theme, base_dir, m: FontMeasure::new(face) };
    let md = antheia_md::parse(source);
    for b in &md.blocks {
        h.block(b);
    }
    let css = css(theme);
    format!(
        "<!doctype html>\n<html lang=\"zh-CN\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\n<title>{}</title>\n<style>{css}</style>\n</head>\n<body>\n<main>\n{}</main>\n</body>\n</html>\n",
        escape(title),
        h.out
    )
}

fn hex(c: antheia_engine::typeset::Color) -> String {
    let k = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", k(c.r), k(c.g), k(c.b))
}

fn css(t: &Theme) -> String {
    let (text, muted, accent, bg) = (hex(t.text), hex(t.muted), hex(t.accent), hex(t.surface));
    format!(
        "*{{box-sizing:border-box}}\
body{{margin:0;background:{bg};color:{text};font:16px/1.75 -apple-system,'Segoe UI','PingFang SC','Microsoft YaHei',sans-serif;-webkit-font-smoothing:antialiased}}\
main{{max-width:760px;margin:0 auto;padding:56px 28px 96px}}\
h1,h2,h3,h4,h5,h6{{line-height:1.35;margin:1.6em 0 .6em;font-weight:650}}\
h1{{font-size:2em}}h2{{font-size:1.5em}}h3{{font-size:1.25em}}\
p,ul,ol,blockquote,pre,table,figure{{margin:0 0 1em}}\
a{{color:{accent};text-decoration:none;border-bottom:1px solid color-mix(in srgb,{accent} 35%,transparent)}}\
code{{font:.88em ui-monospace,Consolas,monospace;background:color-mix(in srgb,{text} 7%,transparent);padding:.12em .36em;border-radius:4px}}\
pre{{position:relative;background:color-mix(in srgb,{text} 4%,transparent);padding:14px 16px;border-radius:8px;overflow:auto;line-height:1.55}}\
pre code{{background:none;padding:0;font-size:.86em}}\
pre[data-lang]::after{{content:attr(data-lang);position:absolute;top:6px;right:10px;font:11px ui-monospace,monospace;color:{muted}}}\
blockquote{{border-left:4px solid color-mix(in srgb,{text} 16%,transparent);padding:.1em 0 .1em 1em;color:{muted}}}\
.alert{{border-radius:0 8px 8px 0;padding:.7em 1em;color:{text}}}\
.alert>.title{{font-weight:650;margin:0 0 .3em}}\
.note{{border-color:#0969da;background:#0969da10}}.note>.title{{color:#0969da}}\
.tip{{border-color:#1a7f37;background:#1a7f3710}}.tip>.title{{color:#1a7f37}}\
.important{{border-color:#8250df;background:#8250df10}}.important>.title{{color:#8250df}}\
.warning{{border-color:#9a6700;background:#9a670010}}.warning>.title{{color:#9a6700}}\
.caution{{border-color:#d1242f;background:#d1242f10}}.caution>.title{{color:#d1242f}}\
table{{border-collapse:collapse;display:block;overflow-x:auto;max-width:100%}}\
th,td{{border:1px solid color-mix(in srgb,{text} 12%,transparent);padding:6px 12px}}\
th{{background:color-mix(in srgb,{text} 4%,transparent);font-weight:600}}\
hr{{border:0;height:1px;background:color-mix(in srgb,{text} 14%,transparent);margin:2em 0}}\
img{{max-width:100%;border-radius:6px}}\
.math{{display:block;text-align:center;overflow-x:auto}}.math svg,.inline-math svg{{vertical-align:middle}}\
mark{{background:color-mix(in srgb,#f5d90a 45%,transparent);color:inherit;border-radius:3px;padding:0 .1em}}\
li.task{{list-style:none;margin-left:-1.3em}}li.task input{{margin-right:.5em}}\
.footnotes{{font-size:.9em;color:{muted};border-top:1px solid color-mix(in srgb,{text} 12%,transparent);margin-top:3em;padding-top:1em}}\
details{{margin:0 0 1em}}summary{{cursor:pointer;font-weight:600}}"
    )
}

impl Html<'_> {
    fn block(&mut self, b: &Block) {
        match b {
            Block::Paragraph(i) => {
                // 单独一张图的段落不包 <p>，图下的说明文字更好排。
                self.out.push_str("<p>");
                self.inline(i);
                self.out.push_str("</p>\n");
            }
            Block::Heading(level, i) => {
                let id = antheia_md::slug(&i.text);
                let _ = write!(self.out, "<h{level} id=\"{}\">", escape(&id));
                self.inline(i);
                let _ = writeln!(self.out, "</h{level}>");
            }
            Block::Code { lang, text, .. } => {
                let l = lang.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
                if l == "mermaid"
                    && let Some(svg) = crate::svg::snippet(&format!("```mermaid\n{text}\n```\n"), 700.0, 16.0, self.theme, &mut self.m)
                {
                    let _ = writeln!(self.out, "<figure class=\"math\">{svg}</figure>");
                    return;
                }
                let attr = if l.is_empty() { String::new() } else { format!(" data-lang=\"{}\"", escape(&l)) };
                let _ = writeln!(self.out, "<pre{attr}><code class=\"language-{}\">{}</code></pre>", escape(&l), escape(text));
            }
            Block::Math(tex, _) => match crate::svg::snippet(&format!("$$\n{tex}\n$$\n"), 700.0, 16.0, self.theme, &mut self.m) {
                Some(svg) => {
                    let _ = writeln!(self.out, "<div class=\"math\">{svg}</div>");
                }
                None => {
                    let _ = writeln!(self.out, "<pre><code>{}</code></pre>", escape(tex));
                }
            },
            Block::Quote(alert, blocks) => {
                match alert {
                    Some(a) => {
                        let (class, title) = match a {
                            Alert::Note => ("note", "Note"),
                            Alert::Tip => ("tip", "Tip"),
                            Alert::Important => ("important", "Important"),
                            Alert::Warning => ("warning", "Warning"),
                            Alert::Caution => ("caution", "Caution"),
                        };
                        let _ = writeln!(self.out, "<blockquote class=\"alert {class}\"><p class=\"title\">{title}</p>");
                    }
                    None => self.out.push_str("<blockquote>\n"),
                }
                for b in blocks {
                    self.block(b);
                }
                self.out.push_str("</blockquote>\n");
            }
            Block::List(start, items) => {
                let tag = if start.is_some() { "ol" } else { "ul" };
                match start {
                    Some(n) if *n != 1 => {
                        let _ = writeln!(self.out, "<ol start=\"{n}\">");
                    }
                    _ => {
                        let _ = writeln!(self.out, "<{tag}>");
                    }
                }
                for item in items {
                    match item.task {
                        Some(done) => {
                            let _ = write!(self.out, "<li class=\"task\"><input type=\"checkbox\" disabled{}>", if done { " checked" } else { "" });
                        }
                        None => self.out.push_str("<li>"),
                    }
                    // 紧凑列表里的段落不包 <p>，行距与编辑器一致。
                    for b in &item.blocks {
                        match b {
                            Block::Paragraph(i) if item.bare => self.inline(i),
                            _ => self.block(b),
                        }
                    }
                    self.out.push_str("</li>\n");
                }
                let _ = writeln!(self.out, "</{tag}>");
            }
            Block::Table(aligns, rows, head) => {
                self.out.push_str("<table>\n");
                for (r, row) in rows.iter().enumerate() {
                    let tag = if r == 0 && *head { "th" } else { "td" };
                    self.out.push_str("<tr>");
                    for (c, cell) in row.iter().enumerate() {
                        let align = match aligns.get(c).copied().unwrap_or_default() {
                            Align::Left => " style=\"text-align:left\"",
                            Align::Center => " style=\"text-align:center\"",
                            Align::Right => " style=\"text-align:right\"",
                            Align::None => "",
                        };
                        let _ = write!(self.out, "<{tag}{align}>");
                        self.inline(cell);
                        let _ = write!(self.out, "</{tag}>");
                    }
                    self.out.push_str("</tr>\n");
                }
                self.out.push_str("</table>\n");
            }
            Block::Rule(_) => self.out.push_str("<hr>\n"),
            Block::Footnote(label, blocks) => {
                let _ = writeln!(self.out, "<section class=\"footnotes\" id=\"fn-{0}\"><sup>{0}</sup>", escape(label));
                for b in blocks {
                    self.block(b);
                }
                self.out.push_str("</section>\n");
            }
            Block::Details { open, summary, blocks } => {
                let _ = write!(self.out, "<details{}><summary>", if *open { " open" } else { "" });
                self.inline(summary);
                self.out.push_str("</summary>\n");
                for b in blocks {
                    self.block(b);
                }
                self.out.push_str("</details>\n");
            }
        }
    }

    fn inline(&mut self, i: &Inline) {
        let mut images = i.images.iter();
        let mut start = 0;
        let mut open_link = 0u16;
        for run in &i.runs {
            let text = &i.text[start..run.end.min(i.text.len())];
            start = run.end;
            let st = run.style;
            if st.link != open_link {
                if open_link != 0 {
                    self.out.push_str("</a>");
                }
                if st.link != 0 {
                    let url = i.links.get(st.link as usize - 1).map_or("", String::as_str);
                    let _ = write!(self.out, "<a href=\"{}\">", escape(url));
                }
                open_link = st.link;
            }
            if st.has(Style::MATH) {
                match crate::svg::snippet(&format!("${text}$"), 2000.0, 16.0, self.theme, &mut self.m) {
                    Some(svg) => {
                        let _ = write!(self.out, "<span class=\"inline-math\">{svg}</span>");
                    }
                    None => {
                        let _ = write!(self.out, "<code>{}</code>", escape(text));
                    }
                }
                continue;
            }
            let tags: &[(u16, &str)] = &[
                (Style::CODE, "code"),
                (Style::STRONG, "strong"),
                (Style::EMPHASIS, "em"),
                (Style::STRIKE, "del"),
                (Style::MARK, "mark"),
                (Style::UNDERLINE, "u"),
                (Style::SUP, "sup"),
                (Style::SUB, "sub"),
                (Style::NOTE, "sup"),
                (Style::SMALL, "small"),
            ];
            let on: Vec<&str> = tags.iter().filter(|(f, _)| st.has(*f)).map(|(_, t)| *t).collect();
            for t in &on {
                let _ = write!(self.out, "<{t}>");
            }
            for part in text.split_inclusive(IMAGE_MARK) {
                let (words, image) = match part.strip_suffix(IMAGE_MARK) {
                    Some(w) => (w, images.next()),
                    None => (part, None),
                };
                self.out.push_str(&escape(words).replace('\n', "<br>\n"));
                if let Some(img) = image {
                    let src = self.image_src(&img.url);
                    let _ = write!(self.out, "<img src=\"{}\" alt=\"{}\">", escape(&src), escape(&img.alt));
                }
            }
            for t in on.iter().rev() {
                let _ = write!(self.out, "</{t}>");
            }
        }
        if open_link != 0 {
            self.out.push_str("</a>");
        }
    }

    /// 本地图片内嵌为 data URI，远程地址原样保留。
    fn image_src(&self, url: &str) -> String {
        if url.starts_with("http://") || url.starts_with("https://") || url.starts_with("data:") {
            return url.to_owned();
        }
        let path = crate::pdf::resolve(self.base_dir, url);
        let Some(bytes) = path.and_then(|p| std::fs::read(p).ok()) else { return url.to_owned() };
        let mime = match url.rsplit('.').next().map(str::to_ascii_lowercase).as_deref() {
            Some("png") => "image/png",
            Some("jpg" | "jpeg") => "image/jpeg",
            Some("gif") => "image/gif",
            Some("webp") => "image/webp",
            Some("svg") => "image/svg+xml",
            _ => "application/octet-stream",
        };
        format!("data:{mime};base64,{}", base64(&bytes))
    }
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        for k in 0..4 {
            if k <= chunk.len() {
                out.push(T[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}
