//! 编码侦测：多语言旧编码、BOM、UTF-16 嗅探与退化输入。

use super::*;

// ── 编码检测：非 UTF-8 的几种语言 ─────────────────
//
// 这些测试的价值在于它们以前全都会失败：旧实现把任何
// 非 UTF-8 的字节流一律当 GB18030 解，于是 Big5 / Shift_JIS
// 都变成乱码，而且编码名还被记成 GB18030 —— 保存回去就写坏了。

#[test]
fn big5_traditional_chinese_is_detected() {
    // 「繁體中文測試」在 Big5 里的字节
    let text = "繁體中文測試這是一段夠長的文字用來讓檢測器有足夠樣本";
    let (bytes, _, _) = encoding_rs::BIG5.encode(text);
    let (got, enc) = decode(&bytes);
    assert_eq!(enc, Encoding::Big5, "应当识别成 Big5，实际 {}", enc.name());
    assert_eq!(got, text, "解码内容必须正确");
}

#[test]
fn shift_jis_japanese_is_detected() {
    let text = "これは日本語のテストです。十分な長さの文章を用意します。";
    let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode(text);
    let (got, enc) = decode(&bytes);
    assert_eq!(
        enc,
        Encoding::ShiftJis,
        "应当识别成 Shift_JIS，实际 {}",
        enc.name()
    );
    assert_eq!(got, text);
}

#[test]
fn gbk_simplified_chinese_still_works() {
    // 回归：中文用户最常见的场景不能因为引入检测器而变差
    let text = "这是简体中文的一段测试文字，应该被识别成 GB18030 或其兼容编码。";
    let (bytes, _, _) = encoding_rs::GB18030.encode(text);
    let (got, enc) = decode(&bytes);
    assert_eq!(enc, Encoding::Gb18030, "应当识别成 GB18030");
    assert_eq!(got, text);
}

#[test]
fn encoding_round_trips_through_write() {
    // 检测出来的编码要能原样写回去 —— 否则「另存为」会悄悄换编码
    for (text, want) in [
        ("繁體中文測試這是一段夠長的文字", Encoding::Big5),
        ("これは日本語のテストです。十分な長さ", Encoding::ShiftJis),
    ] {
        let dir = std::env::temp_dir().join(format!(
            "antheia-enc-{}-{:?}",
            std::process::id(),
            want
        ));
        let _ = fs::create_dir_all(&dir);
        let p = dir.join("t.md");
        write_atomic_encoded(&p, text, want).expect("写入应当成功");
        let (back, read_enc, _) = read_text(&p).expect("读回应当成功");
        assert_eq!(read_enc, want, "编码必须原样保留");
        assert_eq!(back, text, "内容必须原样保留");
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn plain_utf8_is_detected() {
    let (s, e) = decode("hello 世界".as_bytes());
    assert_eq!(s, "hello 世界");
    assert_eq!(e, Encoding::Utf8);
}

#[test]
fn utf8_bom_is_stripped() {
    // BOM 必须剥掉：留在文本里会让第 0 个字节变成不可见字符，
    // 光标位置与用户预期差 1，而且保存时会把这个垃圾写回去。
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice("# 标题".as_bytes());
    let (s, e) = decode(&bytes);
    assert_eq!(s, "# 标题");
    assert_eq!(e, Encoding::Utf8Bom);
    assert!(!s.starts_with('\u{feff}'));
}

#[test]
fn utf16le_with_bom_is_detected() {
    let mut bytes = vec![0xFF, 0xFE];
    for u in "# 标题".encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let (s, e) = decode(&bytes);
    assert_eq!(s, "# 标题");
    assert_eq!(e, Encoding::Utf16Le);
}

#[test]
fn utf16be_with_bom_is_detected() {
    let mut bytes = vec![0xFE, 0xFF];
    for u in "# 标题".encode_utf16() {
        bytes.extend_from_slice(&u.to_be_bytes());
    }
    let (s, e) = decode(&bytes);
    assert_eq!(s, "# 标题");
    assert_eq!(e, Encoding::Utf16Be);
}

#[test]
fn bomless_utf16le_of_ascii_is_sniffed_by_the_nul_pattern() {
    // 靠奇数位上的成片 0x00 判定。ASCII 为主的 UTF-16 一定长这样。
    let mut bytes = Vec::new();
    for u in "# A heading\nsome english text".encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let (s, e) = decode(&bytes);
    assert_eq!(e, Encoding::Utf16Le, "got {:?} -> {:?}", e, s);
    assert_eq!(s, "# A heading\nsome english text");
}

#[test]
fn bomless_utf16be_of_ascii_is_sniffed() {
    let mut bytes = Vec::new();
    for u in "hello".encode_utf16() {
        bytes.extend_from_slice(&u.to_be_bytes());
    }
    assert_eq!(decode(&bytes).1, Encoding::Utf16Be);
}

#[test]
fn bomless_cjk_utf16_is_known_to_be_unsupported() {
    // 记录一个已知的取舍，不是期望正确行为。
    //
    // 以汉字为主的 UTF-16（无 BOM）我们认不出，会落到 GB18030 分支。
    // 曾经试过用「高位字节落在 U+4E00..U+9FFF 对应的 0x4E..0x9F」
    // 来判定，但那个区间把大部分小写 ASCII 字母也包住了，
    // 会把纯 UTF-8 文件误判成 UTF-16 —— 那是更常见的情况。
    // 宁可认不出，也不猜错：现实里 UTF-16 文件几乎都带 BOM。
    let mut bytes = Vec::new();
    for u in "中文内容测试".encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let (_, e) = decode(&bytes);
    assert_eq!(e, Encoding::Gb18030, "已知限制：汉字为主的 UTF-16 认不出");
}

#[test]
fn ascii_is_not_mistaken_for_utf16() {
    // 纯 ASCII 的高位字节全是 0，绝不能被判成 UTF-16
    let (s, e) = decode(b"plain ascii text");
    assert_eq!(e, Encoding::Utf8);
    assert_eq!(s, "plain ascii text");
}

#[test]
fn invalid_utf8_falls_back_to_gb18030() {
    // GBK 的「中文」= 0xD6 0xD0 0xCE 0xC4，这不是合法 UTF-8
    let (s, e) = decode(&[0xD6, 0xD0, 0xCE, 0xC4]);
    assert_eq!(e, Encoding::Gb18030);
    assert_eq!(s, "中文");
}

#[test]
fn empty_input_does_not_panic() {
    let (s, e) = decode(&[]);
    assert!(s.is_empty());
    assert_eq!(e, Encoding::Utf8);
}

#[test]
fn lone_bom_does_not_panic() {
    for b in [&[0xEFu8, 0xBB, 0xBF][..], &[0xFF, 0xFE], &[0xFE, 0xFF]] {
        let (s, _) = decode(b);
        assert!(s.is_empty() || !s.contains('\u{0}'));
    }
}

#[test]
fn odd_length_utf16_does_not_panic() {
    let _ = decode(&[0x41, 0x00, 0x42]);
}

#[test]
fn unknown_encoding_is_never_saved_as_utf8_silently() {
    let dir = std::env::temp_dir().join(format!("antheia-unknown-encoding-{}", std::process::id()));
    let path = dir.join("note.md");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(&path, b"original bytes").unwrap();

    let error = write_atomic_encoded(&path, "replacement", Encoding::Unknown).unwrap_err();

    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(fs::read(&path).unwrap(), b"original bytes");
    fs::remove_dir_all(dir).unwrap();
}
