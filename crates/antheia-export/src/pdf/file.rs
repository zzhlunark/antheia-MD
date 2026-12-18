//! PDF 对象组装与 xref，十六进制编码，以及无 CJK 字体时的纯文本 PDF。

use super::image::{PdfImage, deflate};
use super::{PAGE_H, PAGE_W};

#[derive(Clone, Copy)]
pub(crate) enum FontKind {
    TrueType,
    Cff,
}

/// 对象组装：字体 / ToUnicode / 页 / 位图 / 书签对象与 xref，输出完整 PDF 字节。
#[allow(clippy::too_many_arguments)]
pub(crate) fn assemble_pdf(
    face: &ttf_parser::Face,
    font: &[u8],
    font_kind: FontKind,
    used: &[(u16, u16, char)],
    pages: Vec<String>,
    bookmarks: Vec<(String, usize, f32)>,
    images: &[PdfImage],
) -> Vec<u8> {
    // ── 对象组装 ─────────────────────────────────────────
    // 1 Catalog; 2 Pages; 3 Type0 字体; 4 CIDFont; 5 FontDescriptor;
    // 6 嵌入字体; 7 ToUnicode; 8.. 每页两个对象（Page + Contents）；
    // 位图 XObject 排在所有页对象之后（编号见 `image_obj`）。
    let n_pages = pages.len();
    let page_obj = |i: usize| 8 + i * 2;
    // 页对象占 8..8+2n-1，图片对象从 8+2n 开始
    let image_obj = |i: usize| 8 + n_pages * 2 + i;

    // W 数组以 PDF CID 编号列出使用到的字形宽度。
    let upem = f32::from(face.units_per_em());
    let mut codes: Vec<(u16, u16)> = used.iter().map(|&(code, gid, _)| (code, gid)).collect();
    codes.sort_unstable();
    codes.dedup_by_key(|(code, _)| *code);
    let mut w = String::from("[");
    for (code, gid) in codes {
        let adv = face
            .glyph_hor_advance(ttf_parser::GlyphId(gid))
            .map_or(500.0, |a| f32::from(a) * 1000.0 / upem);
        w.push_str(&format!("{code} [{}] ", adv.round() as i64));
    }
    w.push(']');

    let bbox = face.global_bounding_box();
    let scale = |v: i16| (f32::from(v) * 1000.0 / upem).round() as i32;
    let ascent = scale(face.ascender());
    let descent = scale(face.descender());

    // ToUnicode：只映射用到的字形，复制出来才是正确文本
    let mut tou = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <ffff>\nendcodespacerange\n",
    );
    for chunk in used.chunks(100) {
        tou.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for (code, _, c) in chunk {
            let mut buf = [0u16; 2];
            let mut utf16 = String::new();
            for u in c.encode_utf16(&mut buf) {
                utf16.push_str(&format!("{u:04x}"));
            }
            tou.push_str(&format!("<{code:04x}> <{utf16}>\n"));
        }
        tou.push_str("endbfchar\n");
    }
    tou.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");

    // 字体流再压一道 Flate。
    let font_len1 = font.len();
    let packed = deflate(font);
    let font: &[u8] = packed.as_deref().unwrap_or(font);
    let font_bytes_len = font.len();
    let filter = if packed.is_some() {
        " /Filter /FlateDecode"
    } else {
        ""
    };

    // ── 书签（PDF Outline）─────────────────────────────────
    //
    // 结构：一个 `/Outlines` 根 + 每个标题一个 `/Outlines` 项。
    // 用扁平结构（所有书签都是根的 `/First`/`/Next` 链）而不做
    // 嵌套：PDF 的嵌套大纲要维护 `/First /Last /Next /Prev /Parent`
    // 五组指针，是最容易写错的部分；而扁平的大纲在所有阅读器的
    // 书签面板里都能正常列出，只是不折叠。
    //
    // 有书签时 `/Outlines` 才存在；没有就整个不写 —— 空大纲根
    // 有些阅读器会抱怨。
    let n_pages = pages.len(); // 重新取一次（上面那个 n_pages 是组页前的）
    let outline_obj = |i: usize| 8 + n_pages * 2 + images.len() + i;
    let has_outline = !bookmarks.is_empty();
    // 对象编号：0 = 根大纲，1.. = 每一项
    let root_no = outline_obj(0);
    let item_no = |i: usize| outline_obj(1 + i);
    let outlines_ref = if has_outline {
        format!(" /Outlines {root_no} 0 R")
    } else {
        String::new()
    };
    let mut outline_objects: Vec<String> = Vec::new();
    if has_outline {
        let n = bookmarks.len();
        // `/Count` 是正数 → 阅读器里默认展开显示。标题本来就不多，
        // 默认展开比让用户再点一次更省事。
        outline_objects.push(format!(
            "<< /Type /Outlines /First {} 0 R /Last {} 0 R /Count {n} >>",
            item_no(0),
            item_no(n - 1)
        ));
        for (i, (text, page, top)) in bookmarks.iter().enumerate() {
            // PDF 大纲项的文本是 PDFDocEncoding/UTF-16BE 字符串。
            // 这里一律用 UTF-16BE 带 BOM：中文标题用 PDFDocEncoding
            // 表达不了，混用两种编码只会更麻烦。
            let title = utf16be_hex(text);
            let prev = if i > 0 {
                format!(" /Prev {} 0 R", item_no(i - 1))
            } else {
                String::new()
            };
            let next = if i + 1 < n {
                format!(" /Next {} 0 R", item_no(i + 1))
            } else {
                String::new()
            };
            // 目标用 `/XYZ page top null`：跳到该页、顶部对准 y。
            // `null` 表示「保持原来的缩放」，这是最不打扰用户的选择。
            outline_objects.push(format!(
                "<< /Title <{title}> /Parent {root_no} 0 R{prev}{next} \
/Dest [{} 0 R /XYZ 0 {top:.2} null] /F 2 >>",
                page_obj(*page)
            ));
        }
    }

    let (descendant_type, cid_map, font_file, font_subtype) = match font_kind {
        FontKind::TrueType => ("CIDFontType2", " /CIDToGIDMap /Identity", "FontFile2", ""),
        FontKind::Cff => ("CIDFontType0", "", "FontFile3", " /Subtype /CIDFontType0C"),
    };
    let objects: Vec<String> = vec![
        format!("<< /Type /Catalog /Pages 2 0 R{outlines_ref} >>"),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {n_pages} >>",
            (0..n_pages)
                .map(|i| format!("{} 0 R", page_obj(i)))
                .collect::<Vec<_>>()
                .join(" ")
        ),
        "<< /Type /Font /Subtype /Type0 /BaseFont /AntheiaCJK /Encoding /Identity-H \
/DescendantFonts [4 0 R] /ToUnicode 7 0 R >>"
            .into(),
        format!(
            "<< /Type /Font /Subtype /{descendant_type} /BaseFont /AntheiaCJK \
/CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> \
/FontDescriptor 5 0 R{cid_map} /W {w} >>"
        ),
        format!(
            "<< /Type /FontDescriptor /FontName /AntheiaCJK /Flags 4 \
/FontBBox [{} {} {} {}] /ItalicAngle 0 /Ascent {ascent} /Descent {descent} \
/CapHeight {ascent} /StemV 80 /{font_file} 6 0 R >>",
            scale(bbox.x_min),
            scale(bbox.y_min),
            scale(bbox.x_max),
            scale(bbox.y_max)
        ),
        format!(
            "<< /Length {font_bytes_len} /Length1 {font_len1}{font_subtype}{filter} >>\nstream\n"
        ),
        format!("<< /Length {} >>\nstream\n{}\nendstream", tou.len(), tou),
    ];

    let mut out: Vec<u8> = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets: Vec<usize> = Vec::new();
    let push_obj = |out: &mut Vec<u8>, offsets: &mut Vec<usize>, body: &[u8]| {
        offsets.push(out.len());
        out.extend_from_slice(body);
    };

    for (i, obj) in objects.iter().enumerate() {
        if i + 1 == 6 {
            // FontFile2：对象头 + 流头 + 原始字体字节 + 流尾
            //
            // 这里曾经漏掉 `6 0 obj` 这一行（只有流头），
            // 于是 xref 里指向对象 6 的偏移落在一个 `<< /Length ... >>` 上，
            // 而不是对象起始处。后果：阅读器报
            // `Internal Error: xref num 6 not found but needed,
            // try to reconstruct`，然后靠**重建**才勉强打开 ——
            // 结构是坏的，只是多数阅读器宽容。
            //
            // 是「嵌入位图」把它暴露出来的：多了 XObject 之后
            // poppler 在 `pdfimages` 这一步非要把对象 6 解出来，
            // 才把这个一直存在的洞翻了出来。
            let mut body = format!("{} 0 obj\n", i + 1).into_bytes();
            body.extend_from_slice(obj.as_bytes());
            body.extend_from_slice(font);
            body.extend_from_slice(b"\nendstream\nendobj\n");
            push_obj(&mut out, &mut offsets, &body);
        } else {
            let mut body = format!("{} 0 obj\n", i + 1).into_bytes();
            body.extend_from_slice(obj.as_bytes());
            body.extend_from_slice(b"\nendobj\n");
            push_obj(&mut out, &mut offsets, &body);
        }
    }
    for (i, content) in pages.iter().enumerate() {
        let no = page_obj(i);
        // `/XObject` 里要把所有图都列上。
        //
        // 只列「这一页用到的」能省几十字节，但要求逐页追踪用了哪些图；
        // 而资源字典里多列几个没被引用的 XObject 是完全合法的
        // （PDF 规范不要求资源必须被用到）。这里选简单的那条路。
        let xobjects = if images.is_empty() {
            String::new()
        } else {
            let entries = (0..images.len())
                .map(|k| format!("/Im{k} {} 0 R", image_obj(k)))
                .collect::<Vec<_>>()
                .join(" ");
            format!(" /XObject << {entries} >>")
        };
        let body = format!(
            "{no} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W} {PAGE_H}] \
/Resources << /Font << /F1 3 0 R >>{xobjects} >> /Contents {} 0 R >>\nendobj\n",
            no + 1
        );
        push_obj(&mut out, &mut offsets, body.as_bytes());
        // 内容流压缩后通常只剩三成。
        let mut stream = format!("{} 0 obj\n", no + 1).into_bytes();
        match deflate(content.as_bytes()) {
            Some(z) => {
                stream.extend_from_slice(
                    format!("<< /Length {} /Filter /FlateDecode >>\nstream\n", z.len()).as_bytes(),
                );
                stream.extend_from_slice(&z);
            }
            None => {
                stream.extend_from_slice(
                    format!("<< /Length {} >>\nstream\n", content.len()).as_bytes(),
                );
                stream.extend_from_slice(content.as_bytes());
            }
        }
        stream.extend_from_slice(b"\nendstream\nendobj\n");
        push_obj(&mut out, &mut offsets, &stream);
    }

    // ── 位图 XObject ──────────────────────────────────────
    //
    // 像素数据用 flate2 压缩为 zlib，通过 `/FlateDecode` 写入 PDF。
    // 导出由调用方放到后台线程执行。
    for (k, img) in images.iter().enumerate() {
        let no = image_obj(k);
        // 压缩失败就退回未压缩：不带 `/Filter`，并把长度写对的
        // 是原始字节数。半途而废（声明了 /FlateDecode 却写原始数据）
        // 会让整份 PDF 解不开，所以这两件事必须一起决定。
        let (filter, data) = match deflate(&img.rgb) {
            Some(z) if !z.is_empty() => (" /Filter /FlateDecode", z),
            _ => ("", img.rgb.clone()),
        };
        let body = format!(
            "{no} 0 obj\n<< /Type /XObject /Subtype /Image /Width {} /Height {} \
/ColorSpace /DeviceRGB /BitsPerComponent 8{filter} /Length {} >>\nstream\n",
            img.width,
            img.height,
            data.len()
        );
        let mut buf = body.into_bytes();
        buf.extend_from_slice(&data);
        buf.extend_from_slice(b"\nendstream\nendobj\n");
        push_obj(&mut out, &mut offsets, &buf);
    }

    // ── 书签对象 ──────────────────────────────────────────
    //
    // 对象号必须与 `outline_obj` 算出来的一致。`offsets` 的长度
    // 就是「已经写了多少个对象」，所以下一个对象的编号是 len+1 ——
    // 这与 `outline_obj(0) = 8 + 2n + images` 必须相等。
    // 有测试（`pdf_outline_objects_are_numbered_as_referenced`）
    // 钉住这一点：编号错位是最难查的一类 PDF bug。
    debug_assert_eq!(
        offsets.len() + 1,
        outline_obj(0),
        "书签对象起始编号与 /Outlines 引用不一致"
    );
    for obj in &outline_objects {
        let mut body = format!("{} 0 obj\n", offsets.len() + 1).into_bytes();
        body.extend_from_slice(obj.as_bytes());
        body.extend_from_slice(b"\nendobj\n");
        push_obj(&mut out, &mut offsets, &body);
    }

    let total = objects.len() + n_pages * 2 + images.len() + outline_objects.len() + 1;
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {total}\n0000000000 65535 f \n").as_bytes());
    for off in &offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size {total} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
    );
    out
}

/// 文本 → UTF-16BE 十六进制串，带 BOM（PDF 的 `/Title` 用）。
///
/// 必须带 `FEFF` BOM：PDF 靠它区分 UTF-16BE 与 PDFDocEncoding。
/// 少了 BOM，中文标题会被按 PDFDocEncoding 解成乱码。
pub(crate) fn utf16be_hex(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 4 + 4);
    out.push_str("feff");
    for u in s.encode_utf16() {
        out.push_str(&format!("{u:04x}"));
    }
    out
}

/// 文本 → Identity-H 十六进制字形串。缺字形的字符用 notdef（gid 0）。
pub(crate) fn encode_hex(text: &str, gid_of: &std::collections::HashMap<char, u16>) -> String {
    let mut s = String::with_capacity(text.len() * 4 + 2);
    s.push('<');
    for c in text.chars() {
        let gid = gid_of.get(&c).copied().unwrap_or(0);
        s.push_str(&format!("{gid:04x}"));
    }
    s.push('>');
    s
}

/// 无 CJK 字体时的兜底：纯 ASCII 文本 PDF（Helvetica）。
/// 中文环境基本不会走到这里 —— Windows/macOS/主流 Linux 都有可用字体。
pub fn text_pdf(source: &str, title: &str) -> Vec<u8> {
    // 这是一个稳定、无外部运行时依赖的兜底导出器；复杂布局保留在 HTML 导出中。
    let mut stream = format!("BT /F1 10 Tf 48 760 Td ({}) Tj", pdf_escape(title));
    let mut y = 744i32;
    for line in source.lines().take(240) {
        let line = line.chars().take(110).collect::<String>();
        stream.push_str(&format!(" 0 -14 Td ({}) Tj", pdf_escape(&line)));
        y -= 14;
        if y < 42 {
            break;
        }
    }
    stream.push_str(" ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        format!("<< /Length {} >>\nstream\n{}\nendstream", stream.len(), stream),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.len() + 1);
    offsets.push(0usize);
    for (i, obj) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", i + 1, obj).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for off in offsets.iter().skip(1) {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            objects.len() + 1,
            xref
        )
        .as_bytes(),
    );
    out
}

pub(crate) fn pdf_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
        .chars()
        .filter(|c| c.is_ascii() && !c.is_control())
        .collect()
}
