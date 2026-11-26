//! 位图嵌入：路径解析、透明合成、缩放、去重、占位与 xref 完整性。

use super::*;

#[test]
fn resolve_image_path_rejects_remote_and_decodes_escapes() {
    let base = std::path::Path::new("C:/docs");
    // 远程地址不解析 —— 导出是同步的，不能为了导出去联网
    assert!(resolve_image_path(base, "https://e.com/a.png").is_none());
    assert!(resolve_image_path(base, "http://e.com/a.png").is_none());
    assert!(resolve_image_path(base, "data:image/png;base64,AAAA").is_none());
    assert!(resolve_image_path(base, "   ").is_none());
    // 相对路径挂在基准目录下
    assert_eq!(
        resolve_image_path(base, "img/a.png").unwrap(),
        base.join("img/a.png")
    );
    // 带空格的路径常被写成 %20
    assert_eq!(
        resolve_image_path(base, "my%20pic.png").unwrap(),
        base.join("my pic.png")
    );
    // 非法转义原样保留，不 panic
    assert_eq!(
        resolve_image_path(base, "100%ok.png").unwrap(),
        base.join("100%ok.png")
    );
}

#[test]
fn flatten_alpha_composites_transparent_pixels_onto_white() {
    // 全透明 → 白（不能变黑：带透明背景的 PNG 极常见）
    let mut rgba = image::RgbaImage::new(2, 1);
    rgba.put_pixel(0, 0, image::Rgba([0, 0, 0, 0]));
    // 半透明红 → 与白混合
    rgba.put_pixel(1, 0, image::Rgba([255, 0, 0, 128]));
    let rgb = flatten_alpha(rgba);
    assert_eq!(&rgb[0..3], &[255, 255, 255], "全透明应是白底");
    // 128/255 ≈ 0.502 → 255*0.502 + 255*0.498 ≈ 255；绿蓝 = 0 + 127
    assert_eq!(rgb[3], 255);
    assert!(
        (rgb[4] as i32 - 127).abs() <= 1,
        "半透明红与白混合后绿通道应约 127，实际 {}",
        rgb[4]
    );
}

#[test]
fn a_large_image_is_downscaled_to_the_pixel_cap() {
    // 造一张超过边长上限的图（直接用内存图，不落盘）
    let big = image::DynamicImage::ImageRgb8(image::RgbImage::new(3000, 1000));
    let out = to_pdf_image(big);
    assert!(
        out.width <= PDF_IMAGE_MAX_PX && out.height <= PDF_IMAGE_MAX_PX,
        "应被缩到上限内：{}x{}",
        out.width,
        out.height
    );
    // 等比：3000x1000 → 1600x533 附近
    assert_eq!(out.width, PDF_IMAGE_MAX_PX);
    let ratio = out.height as f32 / out.width as f32;
    assert!((ratio - 1.0 / 3.0).abs() < 0.02, "必须等比，实际比 {ratio}");
    // RGB 缓冲区大小必须与声明的尺寸一致 —— 不一致的话 PDF 会截断/越界
    assert_eq!(out.rgb.len(), (out.width * out.height * 3) as usize);
}

#[test]
fn display_size_never_upscales_small_images() {
    let small = PdfImage {
        width: 64,
        height: 32,
        rgb: vec![0; 64 * 32 * 3],
    };
    // 小图保持原始点数，不放大（放大只会糊）
    assert_eq!(small.display_size(483.0), (64.0, 32.0));
    // 大图按可用宽度收
    let wide = PdfImage {
        width: 966,
        height: 483,
        rgb: vec![],
    };
    let (w, h) = wide.display_size(483.0);
    assert_eq!(w, 483.0);
    assert!((h - 241.5).abs() < 0.01, "等比缩放，实际 {h}");
}

#[test]
fn the_same_image_path_is_embedded_only_once() {
    let dir = std::env::temp_dir().join(format!("antheia-dedup-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    write_test_png(&dir, "logo.png", 40, 30);

    let mut b = PdfBuilder::for_wrapping(Default::default());
    b.base_dir = dir.clone();
    let a = b.image_index("logo.png").expect("应能读到");
    let c = b.image_index("logo.png").expect("应能读到");
    assert_eq!(a, c, "同一路径必须复用同一个 XObject 下标");
    assert_eq!(b.images.len(), 1, "只该嵌一份");
    assert_eq!((b.images[0].width, b.images[0].height), (40, 30));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_missing_image_returns_none_rather_than_panicking() {
    let dir = std::env::temp_dir().join(format!("antheia-missing-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut b = PdfBuilder::for_wrapping(Default::default());
    b.base_dir = dir.clone();
    // 文件不在 → None（调用方退回文字占位）
    assert!(b.image_index("nope.png").is_none());
    // 存在但不是图片 → None，不 panic
    let bad = dir.join("bad.png");
    std::fs::write(&bad, b"this is not a png at all").unwrap();
    assert!(b.image_index("bad.png").is_none());
    assert!(b.images.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(windows)]
#[test]
fn pdf_embeds_an_image_xobject_end_to_end() {
    let Some(font) = find_cjk_font() else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("antheia-pdfimg-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    write_test_png(&dir, "pic.png", 120, 80);

    let src = "前一段。\n\n![说明文字](pic.png)\n\n后一段。\n";
    let doc = parse(src);
    let bytes = pdf_cjk(
        src,
        &doc,
        "图片测试",
        &antheia_theme::LIGHT.clone(),
        font,
        &dir,
        &PdfChrome::default(),
    );
    let text = String::from_utf8_lossy(&bytes);

    // ① 必须有 Image XObject 声明
    assert!(text.contains("/Subtype /Image"), "应嵌入图像对象");
    assert!(text.contains("/DeviceRGB"), "应是 RGB 色彩空间");
    assert!(text.contains("/BitsPerComponent 8"), "应是 8bpc");
    assert!(text.contains("/Width 120"), "宽度应是原图宽 120：{}", &text[..0]);
    assert!(text.contains("/Height 80"), "高度应是原图高 80");

    // ② 页面内容流必须有真正「画这张图」的指令
    assert!(text.contains("/Im0 Do"), "内容流里应有 Do 调用");
    assert!(text.contains("/XObject <<"), "页面资源里应声明 XObject");

    // ③ 像素数据必须真的在文件里（未压缩 → 能直接找回来）
    let probe = [17u8, 23, 128]; // (x=17, y=23) 处按生成规则应当是这三字节
    assert!(
        bytes.windows(3).any(|w| w == probe),
        "原图像素应出现在 PDF 里"
    );

    // ④ 结构完整
    assert!(bytes.starts_with(b"%PDF-1.4"));
    assert!(bytes.windows(6).any(|w| w == b"%%EOF\n"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(windows)]
#[test]
fn pdf_falls_back_to_a_placeholder_for_an_unreadable_image() {
    let Some(font) = find_cjk_font() else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("antheia-pdfbad-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // 引一个不存在的文件：必须**留占位**，而不是静默丢掉整段
    let src = "前一段。\n\n![丢了](missing.png)\n\n后一段。\n";
    let doc = parse(src);
    let bytes = pdf_cjk(
        src,
        &doc,
        "缺图测试",
        &antheia_theme::LIGHT.clone(),
        font,
        &dir,
        &PdfChrome::default(),
    );
    let text = String::from_utf8_lossy(&bytes);
    // 不该有任何图像对象
    assert!(!text.contains("/Subtype /Image"), "读不到的图不该被嵌入");
    // 但文档结构必须完好（还能打开）
    assert!(bytes.starts_with(b"%PDF-1.4"));
    assert!(bytes.windows(6).any(|w| w == b"%%EOF\n"));
    // ⚠️ 占位文字在 PDF 里是**字形 ID 的十六进制串**（Identity-H），
    // 所以搜不到 "missing.png" 这段明文 —— 要经 ToUnicode 才还原。
    // 这里退一步验证「占位这一行确实产生了内容」：
    // 页内容流里应当有文本绘制指令，且比没有这张图时多。
    //
    // 真正的「占位提到了地址」由下面那个直接测 item 的测试钉住。
    assert!(text.contains("BT /F1"), "占位应产生一行文字");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 占位文字里必须**保留图片地址**（上面那个测试没法直接断言这点，
/// 因为 PDF 里的文字是字形 ID）。
#[test]
fn the_placeholder_keeps_the_image_address() {
    let dir = std::env::temp_dir().join(format!("antheia-ph-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "![丢了](missing.png)\n";
    let doc = parse(src);
    let mut b = PdfBuilder::for_wrapping("中缺图片未嵌入：a.png".chars().map(|c| (c, 1.0)).collect());
    b.base_dir = dir.clone();
    // 直接走 build_pdf_items，看它到底放了什么
    build_pdf_items(&doc, src, &antheia_theme::LIGHT.clone(), &mut b, 483.0, "- ");
    let joined: String = b
        .items
        .iter()
        .filter_map(|i| match i {
            PdfItem::Line(l) => Some(l.text.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        joined.contains("missing.png"),
        "占位必须保留地址，否则用户不知道哪张图丢了；实际：{joined}"
    );
    assert!(
        !b.items.iter().any(|i| matches!(i, PdfItem::Image { .. })),
        "读不到的图不该产生 Image item"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// **PDF 结构必须能被独立解析器吃下**。
///
/// 这条测试的来历：嵌入位图之后，poppler 的 `pdfimages` 报
/// `Internal Error: xref num 6 not found but needed, try to reconstruct`。
/// 根因是 FontFile2（对象 6）漏写了 `6 0 obj` 对象头 ——
/// 一个**一直存在**的结构缺陷，只是以前的输出里没有别的东西
/// 逼阅读器去解那一个对象，所以没暴露。
///
/// 这里不引 PDF 解析依赖，而是直接**校验 xref 表与对象头对得上**：
/// 每个 `n` 类型条目的偏移处，必须真的是 `<objnum> 0 obj`。
/// 这正是那个 bug 的直接特征，比「文件能被打开」更精确 ——
/// 坏的 xref 大多数阅读器会靠重建容忍过去。
#[cfg(windows)]
#[test]
fn every_xref_entry_points_at_a_real_object_header() {
    let Some(font) = find_cjk_font() else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("antheia-xref-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    write_test_png(&dir, "p.png", 60, 40);
    // 带上图，让对象数超过 7（这正是暴露该 bug 的形状）
    let src = "文字。\n\n![图](p.png)\n";
    let doc = parse(src);
    let bytes = pdf_cjk(src, &doc, "xref", &antheia_theme::LIGHT.clone(), font, &dir, &PdfChrome::default());

    // 找 xref 表：`xref\n0 N\n` 之后是 N 条 20 字节的定长条目
    let needle = b"xref\n0 ";
    let at = bytes
        .windows(needle.len())
        .position(|w| w == needle)
        .expect("应有 xref 表");
    let after = at + needle.len();
    let nl = bytes[after..].iter().position(|&b| b == b'\n').expect("行尾");
    let count: usize = std::str::from_utf8(&bytes[after..after + nl])
        .unwrap()
        .trim()
        .parse()
        .expect("对象总数");
    let entries_at = after + nl + 1;

    let mut checked = 0;
    for i in 1..count {
        // 跳过 free 头（条目 0）
        let off = entries_at + i * 20;
        let entry = std::str::from_utf8(&bytes[off..off + 18]).unwrap();
        let num: usize = entry[..10].trim().parse().unwrap();
        let kind = entry[17..18].to_string();
        assert_eq!(kind, "n", "条目 {i} 应是使用中对象");
        let expect = format!("{i} 0 obj");
        let got = &bytes[num..(num + expect.len()).min(bytes.len())];
        assert_eq!(
            got,
            expect.as_bytes(),
            "xref 条目 {i} 指向偏移 {num}，那里应是 `{expect}`，\
             实际是 `{}` —— PDF 结构损坏（阅读器会报 \
             xref not found / try to reconstruct）",
            String::from_utf8_lossy(got)
        );
        checked += 1;
    }
    assert!(checked >= 8, "应检查了不少于 8 个对象，实际 {checked}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 把真实 PDF 落到磁盘，交给**外部阅读器**验证。
///
/// ```
/// ANTHEIA_PDF_OUT=<目录> cargo test -p antheia-app -- --ignored --nocapture \
///     write_pdf_for_external_check
/// ```
/// 然后：
/// ```
/// pdfinfo   <目录>/with-image.pdf     # 结构合法性
/// pdfimages -list <目录>/with-image.pdf  # 图像对象与真实尺寸
/// pdftotext <目录>/with-image.pdf -   # 文字是否完好
/// ```
///
/// **为什么留着**：单测只能断言「字节里有这些东西」，
/// 证明不了「任何真实阅读器都吃得下」。这个 PDF 结构上的一个
/// 缺陷（对象 6 漏写对象头）就是 poppler 报出来的 ——
/// 单测当时全绿。改 PDF 相关代码后值得手工跑一次。
#[cfg(windows)]
#[test]
#[ignore]
fn write_pdf_for_external_check() {
    let Ok(dir) = std::env::var("ANTHEIA_PDF_OUT") else {
        eprintln!("未设置 ANTHEIA_PDF_OUT，跳过");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let Some(font) = find_cjk_font() else {
        eprintln!("没有 CJK 字体，跳过");
        return;
    };
    let png = image::RgbImage::from_fn(400, 260, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 90])
    });
    png.save(dir.join("pic.png")).unwrap();
    // 半透明 PNG：验证透明区按白底合成（不能变黑）
    let mut rgba = image::RgbaImage::new(200, 120);
    for (x, _y, p) in rgba.enumerate_pixels_mut() {
        *p = image::Rgba([220, 60, 60, if x < 100 { 255 } else { 0 }]);
    }
    rgba.save(dir.join("alpha.png")).unwrap();

    let src = "# 图片嵌入验证\n\n前一段文字。\n\n![测试图](pic.png)\n\n中间。\n\n\
               ![透明图](alpha.png)\n\n![读不到](missing.png)\n\n尾段。\n";
    let doc = parse(src);
    let theme = antheia_theme::LIGHT.clone();
    let bytes = pdf_cjk(src, &doc, "图片嵌入验证", &theme, font, &dir, &PdfChrome::default());
    let path = dir.join("with-image.pdf");
    std::fs::write(&path, &bytes).unwrap();
    eprintln!("写出 {} 字节 -> {}", bytes.len(), path.display());
    eprintln!("pic.png = 400x260, alpha.png = 200x120（供比对 pdfimages -list）");

    // 多页文档：验证分页、页码、标题不孤立。
    // `pdfinfo` 应报 Pages > 1；`pdftotext` 应能在每页底部看到 “n / N”。
    let mut multi = String::from("# 分页验证\n\n");
    for i in 0..8 {
        multi.push_str(&format!("# 第 {i} 节\n\n"));
        for _ in 0..5 {
            multi.push_str(
                "这一段用来把内容推下去，验证分页、页码与标题不孤立这三件事。\
                 还要有足够长度才能跨页。\n\n",
            );
        }
        multi.push_str("- 列表项一\n- 列表项二\n\n");
    }
    let mdoc = parse(&multi);
    let mpath = dir.join("multi-page.pdf");
    let mbytes = pdf_cjk(&multi, &mdoc, "分页与排版验证", &theme, find_cjk_font().unwrap(), &dir, &PdfChrome::default());
    std::fs::write(&mpath, &mbytes).unwrap();
    eprintln!("写出 {} 字节 -> {}", mbytes.len(), mpath.display());
    eprintln!("用 pdfinfo 看 Pages，用 pdftotext 看页脚 “n / N”");
}
