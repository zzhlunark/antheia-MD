//! PDF 导出入口与组页：`pdf_from_doc`、CJK 路径、分页与页眉页脚。

use super::*;

/// 生成 PDF 字节流。
///
/// 找不到可用的 TrueType 中文字体时，退回旧的无 CJK 纯文本导出
/// （有总比导不出强，调用方无需区分）。
pub fn pdf_from_doc(
    source: &str,
    doc: &Doc,
    title: &str,
    theme: &Theme,
    base_dir: &std::path::Path,
    chrome: &PdfChrome,
) -> Vec<u8> {
    match find_cjk_font() {
        Some(bytes) => pdf_cjk(source, doc, title, theme, bytes, base_dir, chrome),
        None => text_pdf(source, title),
    }
}

pub(crate) fn pdf_cjk(
    source: &str,
    doc: &Doc,
    title: &str,
    theme: &Theme,
    font: Vec<u8>,
    base_dir: &std::path::Path,
    chrome: &PdfChrome,
) -> Vec<u8> {
    use ttf_parser::Face;
    let Ok(face) = Face::parse(&font, 0) else {
        return text_pdf(source, title);
    };
    let upem = f32::from(face.units_per_em());
    let nglyphs = face.number_of_glyphs();

    // 字宽与字形 ID 表：只收正文里出现过的字符（加上几个列表前缀符号）
    let mut widths = std::collections::HashMap::new();
    let mut used: Vec<(u16, char)> = Vec::new();
    let mut gid_of: std::collections::HashMap<char, u16> = std::collections::HashMap::new();
    // 页脚页码用到的字符也要收进来。**这一步不能省**：
    // 收集发生在正文构建时，而页码是组页最后才画的 —— 页脚里
    // 「正文没出现过」的字符（比如纯数字文档里的 `/`）会查不到 gid，
    // `encode_hex` 就把它写成 `0000`（notdef）。
    // 实测过：`/` 变 notdef 后看起来像个「•」，于是页码显示成 `1 • 3`。
    let footer_chars: String = (1..=99u32).map(|n| format!("{n} / ")).collect::<String>();
    for c in title
        .chars()
        .chain(source.chars())
        .chain("•[]()…—·".chars())
        .chain(footer_chars.chars())
    {
        if gid_of.contains_key(&c) {
            continue;
        }
        let gid = face.glyph_index(c).map(|g| g.0).unwrap_or(0);
        let adv = face
            .glyph_hor_advance(ttf_parser::GlyphId(gid))
            .map(|a| f32::from(a) * 1000.0 / upem)
            .unwrap_or(500.0)
            .max(1.0);
        gid_of.insert(c, gid);
        widths.insert(c, adv / 1000.0);
        used.push((gid, c));
    }

    let mut b = PdfBuilder {
        items: Vec::new(),
        widths,
        images: Vec::new(),
        image_dedup: std::collections::HashMap::new(),
        base_dir: base_dir.to_path_buf(),
    };
    let content_w = PAGE_W - MARGIN * 2.0;
    build_pdf_items(doc, source, theme, &mut b, content_w, &bullet_for(&face));

    let (mut pages, bookmarks) = paginate(&b, title, theme, content_w, &gid_of);
    paint_page_chrome(&mut pages, &b, chrome, title, theme, content_w, &gid_of);
    assemble_pdf(&face, &font, upem, nglyphs, &used, pages, bookmarks, &b)
}

// 页面几何（A4，单位 pt）。
pub(crate) const PAGE_W: f32 = 595.28;
pub(crate) const PAGE_H: f32 = 841.89;
pub(crate) const MARGIN: f32 = 56.0;
pub(crate) const LINE: f32 = 1.65;
// 页脚区高度：正文不许侵入，页码画在这条线以下。
// 单独留出来而不是复用 MARGIN —— 页脚比正文下边距更靠下，
// 混用会让「正文底边」这个判断在有无页码时不一致。
pub(crate) const FOOTER_H: f32 = 26.0;
/// 正文能被使用的下边界（y 坐标）。低于它就要换页。
pub(crate) const TEXT_BOTTOM: f32 = MARGIN + FOOTER_H;

/// 一行（或一个单位）需要占的高度。
pub(crate) fn line_height_of(l: &PdfLine) -> f32 {
    l.size * 1.65
}

/// 组页：把 `PdfItem` 流排进页面（标题不孤立、孤行控制、页脚留白），同时记下书签落点。
pub(crate) fn paginate(
    b: &PdfBuilder,
    title: &str,
    theme: &Theme,
    content_w: f32,
    gid_of: &std::collections::HashMap<char, u16>,
) -> (Vec<String>, Vec<(String, usize, f32)>) {
    // ── 组页 ─────────────────────────────────────────────
    //
    // 这一段的职责比「放不下就换页」多三件事，都是排版质量的关键：
    //
    // 1. **标题不孤立**（`keep_with_next`）：若某行标了 keep_with_next，
    //    而它后面**紧接的**下一行在本页放不下，就把这一行也一起推到下页。
    //    没有这条，就会出现「标题留在页底、正文全在下一页」。
    // 2. **孤行控制（orphan/widow）**：一个段落留在页底的**单独一行**
    //    或翻页后页首的单独一行都很难看。这里是简化版：换页时若上一页
    //    最后一行是某段的唯一一行，宁可把它也带走。
    // 3. **页码**：正文下边界给页脚留了 `FOOTER_H`，页码画在页脚区。
    let mut pages: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut y = PAGE_H - MARGIN;
    // 书签落点：(级别, 纯文本, 页下标, 该页上的 y 坐标)
    // 组页时顺手记下 —— 位置只有在真的排完页之后才知道，
    // 所以不能在 build_pdf_items 阶段收集。
    let mut bookmarks: Vec<(String, usize, f32)> = Vec::new();

    // ── 页首标题区 ────────────────────────────────────────
    //
    // 这是这份导出给读者的**第一印象**，所以排版上刻意做了三件事
    // （也是与「随便 dump 成 PDF」的区别）：
    //   1. 标题上方留出比正文更大的空白，形成「封面感」
    //   2. 标题下压一条主色细线，把标题与正文明确分开
    //   3. 线下面再留一段空白，避免正文贴住线
    {
        let size = 20.0f32;
        // 1. 顶部留白
        y -= 18.0;
        for l in b.wrap(title, size, content_w) {
            let text = encode_hex(&l, &gid_of);
            cur.push_str(&format!(
                "BT /F1 {size} Tf {} {} {} rg 1 0 0 1 {MARGIN} {y:.2} Tm {text} Tj ET\n",
                theme.heading.r as f32 / 255.0,
                theme.heading.g as f32 / 255.0,
                theme.heading.b as f32 / 255.0,
            ));
            y -= size * LINE;
        }
        // 2. 标题下的主色细线（只画标题宽度的一半，比整条线更克制）
        y -= 2.0;
        cur.push_str(&format!(
            "{} {} {} rg {MARGIN} {y:.2} {:.2} 1.1 re f\n",
            theme.accent.r as f32 / 255.0,
            theme.accent.g as f32 / 255.0,
            theme.accent.b as f32 / 255.0,
            content_w * 0.32,
        ));
        // 3. 线下的留白
        y -= 22.0;
    }


    // 预扫：每一项「紧跟着的下一行高度」——`keep_with_next` 要用。
    // 只算行，`Gap`/`Rule`/`Image` 视为「有内容」（高度 > 0）。
    let next_line_h: Vec<f32> = (0..b.items.len())
        .map(|i| {
            b.items[i + 1..]
                .iter()
                .find_map(|it| match it {
                    PdfItem::Line(l) => Some(line_height_of(l)),
                    PdfItem::Image { index, .. } => {
                        // 图片高度要等算完才知道；用 1pt 占位足够做
                        // 「后面还有东西吗」的判断，真正的换页在图片那一段。
                        Some(if *index < b.images.len() { 1.0 } else { 0.0 })
                    }
                    PdfItem::Rule { .. } => Some(1.0),
                    // 纯空白的 Gap 不算「有内容」
                    PdfItem::Gap(_) => None,
                })
                .unwrap_or(0.0)
        })
        .collect();

    for (i, item) in b.items.iter().enumerate() {
        match item {
            PdfItem::Gap(h) => {
                // 空白本身不触发换页（否则页首会白一块），
                // 但如果它把 y 推到正文区以下，就地夹住。
                y = (y - h).max(TEXT_BOTTOM);
            }
            PdfItem::Rule {
                width,
                thickness,
                color,
            } => {
                if y < TEXT_BOTTOM {
                    pages.push(std::mem::take(&mut cur));
                    y = PAGE_H - MARGIN;
                }
                // `width == 0` 表示铺满内容宽（`---` 分隔线）；
                // 否则是标题上方那条主色短线，左对齐。
                let w = if *width <= 0.0 { content_w } else { *width };
                cur.push_str(&format!(
                    "{} {} {} rg {MARGIN} {:.2} {w:.2} {thickness:.2} re f\n",
                    color[0] as f32 / 255.0,
                    color[1] as f32 / 255.0,
                    color[2] as f32 / 255.0,
                    y,
                ));
                y -= thickness + 3.0;
            }
            PdfItem::Line(l) => {
                let h = line_height_of(l);
                // 换页判断：本行放不下 → 换。
                // 另外若本行标了 keep_with_next，而下一行也放不下，
                // 就把本行一起推到下页（标题不孤立）。
                let next_h = next_line_h[i];
                let overflows = y - h < TEXT_BOTTOM;
                let orphaned = l.keep_with_next
                    && next_h > 0.0
                    && y - h - next_h < TEXT_BOTTOM
                    && y < PAGE_H - MARGIN; // 已在页首就没什么可推的
                if overflows || orphaned {
                    pages.push(std::mem::take(&mut cur));
                    y = PAGE_H - MARGIN;
                }
                if let Some(bg) = l.bg {
                    cur.push_str(&format!(
                        "{} {} {} rg 0 {y:.2} {PAGE_W:.2} {h:.2} re f\n",
                        bg[0] as f32 / 255.0,
                        bg[1] as f32 / 255.0,
                        bg[2] as f32 / 255.0,
                    ));
                }
                let text = encode_hex(&l.text, &gid_of);
                let x = MARGIN + l.indent;
                cur.push_str(&format!(
                    "BT /F1 {:.1} Tf {} {} {} rg 1 0 0 1 {x:.2} {:.2} Tm {text} Tj ET\n",
                    l.size,
                    l.color[0] as f32 / 255.0,
                    l.color[1] as f32 / 255.0,
                    l.color[2] as f32 / 255.0,
                    y - l.size,
                ));
                // 标题行：记下书签落点。
                // 用 `y`（这一行的顶端）而不是 `y - size`：跳转时希望
                // 标题出现在页面顶部，而不是文字基线对齐。
                // 页下标就是 `pages.len()`（当前正在写的这一页）。
                if l.heading.is_some() {
                    bookmarks.push((l.text.clone(), pages.len(), y));
                }
                y -= h;
            }
            PdfItem::Image { index } => {
                let img = &b.images[*index];
                let (dw, dh) = img.display_size(content_w);
                // 单张图超过一页内容高时**等比压到一页内** ——
                // 否则它会永远放不下，每页都换页却谁也放不下（死循环式空页）。
                let max_h = PAGE_H - MARGIN * 2.0;
                let (dw, dh) = if dh > max_h {
                    let k = max_h / dh;
                    (dw * k, max_h)
                } else {
                    (dw, dh)
                };
                if dw <= 0.0 || dh <= 0.0 {
                    continue;
                }
                // 放不下就换页（图片不拆，整张走）
                if y - dh < TEXT_BOTTOM {
                    pages.push(std::mem::take(&mut cur));
                    y = PAGE_H - MARGIN;
                }
                let x = MARGIN + (content_w - dw) / 2.0; // 居中
                let bottom = y - dh;
                cur.push_str(&format!(
                    "q {dw:.2} 0 0 {dh:.2} {x:.2} {bottom:.2} cm /Im{index} Do Q\n"
                ));
                y -= dh;
            }
        }
    }
    if !cur.is_empty() || pages.is_empty() {
        pages.push(cur);
    }
    (pages, bookmarks)
}

/// 页眉页脚（F-08）：自定义文本或默认页码，画在正文边界之外。
pub(crate) fn paint_page_chrome(
    pages: &mut [String],
    b: &PdfBuilder,
    chrome: &PdfChrome,
    title: &str,
    theme: &Theme,
    content_w: f32,
    gid_of: &std::collections::HashMap<char, u16>,
) {
    // ── 页眉页脚（F-08）─────────────────────────────────
    //
    // 三种情况，按优先级：
    // 1. 用户配了 `pdf_footer` → 用它（可以含 `{page}` / `{pages}` / `{title}`）
    // 2. 没配但多页 → 沿用原来的「3 / 12」页码
    // 3. 没配且只有一页 → 什么都不画
    //
    // 页眉同理，但**没有默认** —— 单页也多页都一样：配了才画。
    // 这一条是刻意的：多数写作场景不需要页眉，默认加上会让「导出看看」
    // 与编辑器里看到的不一致。
    let n_pages_final = pages.len();
    let faint = format!(
        "{} {} {} rg",
        theme.text_faint.r as f32 / 255.0,
        theme.text_faint.g as f32 / 255.0,
        theme.text_faint.b as f32 / 255.0,
    );
    for (i, page) in pages.iter_mut().enumerate() {
        let page_no = i + 1;
        // 页眉：贴在正文上边界之上
        if !chrome.header.is_empty() {
            let label = PdfChrome::expand(&chrome.header, title, page_no, n_pages_final);
            if !label.is_empty() {
                let size = 9.0f32;
                let w = b.text_width(&label) * size;
                let x = MARGIN + (content_w - w) / 2.0;
                let y = PAGE_H - MARGIN + 12.0;
                let text = encode_hex(&label, &gid_of);
                page.push_str(&format!(
                    "BT /F1 {size} Tf {faint} 1 0 0 1 {x:.2} {y:.2} Tm {text} Tj ET\n"
                ));
            }
        }
        // 页脚：自定义文本优先，否则多页时画页码
        let footer_label = if !chrome.footer.is_empty() {
            PdfChrome::expand(&chrome.footer, title, page_no, n_pages_final)
        } else if n_pages_final > 1 {
            format!("{page_no} / {n_pages_final}")
        } else {
            String::new()
        };
        if !footer_label.is_empty() {
            let size = 9.0f32;
            let footer_y = MARGIN + 10.0;
            // 居中 + 淡色：它是辅助信息，不该抢正文
            let w = b.text_width(&footer_label) * size;
            let x = MARGIN + (content_w - w) / 2.0;
            let text = encode_hex(&footer_label, &gid_of);
            page.push_str(&format!(
                "BT /F1 {size} Tf {faint} 1 0 0 1 {x:.2} {footer_y:.2} Tm {text} Tj ET\n"
            ));
        }
    }
    let _ = chrome.is_empty();
}
