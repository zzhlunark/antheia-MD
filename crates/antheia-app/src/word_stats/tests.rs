//! 字数统计的单元测试：中英混排、标点、表情、分块边界、阅读时长与结构计数。

use super::*;

fn stats(text: &str) -> WordStats {
    let mut rope = Rope::new();
    rope.insert(0, text);
    count_words(&rope)
}

/// 一次断言三个计数。分开写是为了失败时报出到底是哪个数不对。
fn check(text: &str, chars: usize, chars_no_spaces: usize, words: usize) {
    let s = stats(text);
    assert_eq!(s.chars, chars, "字数不对：{text:?}");
    assert_eq!(
        s.chars_no_spaces, chars_no_spaces,
        "不含空白字数不对：{text:?}"
    );
    assert_eq!(s.words, words, "词数不对：{text:?}");
}

// ── 纯中文 ────────────────────────────────────────────

#[test]
fn chinese_counts_every_character_and_no_words() {
    check("你好世界", 4, 4, 0);
    // 中文的「词」要词库才切得出来，不假装切得动，所以中文只贡献字数
    check("中华人民共和国", 7, 7, 0);
}

#[test]
fn chinese_punctuation_counts_as_characters_but_never_as_words() {
    // 旧口径会把「，」「。」各算成一个词，这里专门钉住
    check("你好，世界。", 6, 6, 0);
    check("真的吗？！", 5, 5, 0);
    // `「引号」` 4 字 + `『书名号』` 5 字 + `——` 2 字 = 11，没有空白。
    // 注意 `——` 是**两个**破折号字符 = 两个字素簇，各算 1 字。
    check("「引号」『书名号』——", 11, 11, 0);
}

// ── 纯英文 ────────────────────────────────────────────

#[test]
fn english_counts_letters_as_characters_and_spaces_as_blank() {
    check("hello world", 10, 10, 2);
    check("  hello   world  ", 10, 10, 2);
    check("a", 1, 1, 1);
}

#[test]
fn english_punctuation_counts_as_characters_not_as_words() {
    // 13 个字符去掉 1 个空格：`,` `!` 各算 1 字，但都不成词
    check("Hello, world!", 12, 12, 2);
    // 撇号是词的一部分（`Don't`），不是独立标点
    check("Don't stop.", 10, 10, 2);
    // `...` 是一个字素簇，`?` 又一个 —— 两段标点各算 1 字
    check("wait... what?", 12, 12, 2);
}
#[test]
fn contractions_and_numbers_are_one_word_each() {
    check("can't", 5, 5, 1);
    check("rock'n'roll", 11, 11, 1);
    check("32.3", 4, 4, 1);
    check("1,000", 5, 5, 1);
    check("v1.2.3", 6, 6, 1);
}

#[test]
fn european_accented_letters_are_words() {
    check("café", 4, 4, 1);
    // café 拆成 cafe + U+0301 时字素簇仍是 4 个；直接写法的 `naïve Größe`
    // 是 5 + 5 个字母 / 字素簇 = 10
    check("naïve Größe", 10, 10, 2);
}

// ── 中英混排 ──────────────────────────────────────────

#[test]
fn mixed_chinese_and_english_counts_both_sides() {
    // 旧口径在这里报「2 字 1 词」
    check("你好 hello", 7, 7, 1);
    // 11 个字符去掉 2 个空格：汉字 4 + 字母 5
    check("你好 world 世界", 9, 9, 1);
    // 全角标点夹在中间：旧口径会凭空多出两个词。
    // 字数 2 + `，`1 + 5 + `。`1 + 2 = 11，没有空白
    check("你好，world。世界", 11, 11, 1);
    // `Rust`、`Markdown` 两个西文词，`用` `写` `编辑器` 都算字不计词
    check("用 Rust 写 Markdown 编辑器", 17, 17, 2);
}

#[test]
fn chinese_glued_to_a_word_keeps_the_word() {
    // 中英之间没有空格（中文排版里很常见）
    check("用Rust写", 6, 6, 1);
    check("第3章", 3, 3, 1);
}

// ── 边界：空 / 只有空白 / 非 ASCII 空白 ────────────────

#[test]
fn empty_and_blank_documents_are_zero() {
    for text in ["", " ", "\n", "\n\n\n", "   \t  ", "\r\n\r\n"] {
        let s = stats(text);
        assert_eq!(s, WordStats::default(), "{text:?} 应当是空文档");
        assert_eq!(s.minutes, 0);
        assert_eq!(s.label(), "0 字");
        assert_eq!(s.reading_text(), "0 分钟");
    }
}

#[test]
fn multibyte_whitespace_counts_as_a_character() {
    // U+3000 全角空格：占一个汉字位、看得出缩进，算字。
    // U+00A0 不换行空格同样是字 —— 但它会让左右两个字母**连成一个
    // 词**（UAX #29 把 U+00A0 当可延伸的格式字符），这是分词标准
    // 的行为，不是本模块的取舍。
    check("\u{3000}", 1, 1, 0);
    check("a\u{3000}b", 3, 3, 2);
    check("\u{00A0}hello", 6, 6, 1);
}

// ── 字素簇：emoji、组合字符、CRLF ─────────────────────

#[test]
fn emoji_sequences_and_combining_marks_are_one_character() {
    check("🇨🇳🇺🇸", 2, 2, 0);
    // 家庭 emoji：4 个码位 + 3 个 ZWJ，人眼看到的是 1 个
    check("👨‍👩‍👧‍👦", 1, 1, 0);
    check("❤️", 1, 1, 0);
    // e + 组合重音就是一个字
    check("e\u{0301}", 1, 1, 1);
}

#[test]
fn carriage_return_line_feed_is_one_blank() {
    check("a\r\nb", 2, 2, 2);
    check("\r\n", 0, 0, 0);
}

// ── 阅读时长 ──────────────────────────────────────────

#[test]
fn reading_minutes_rounds_up_and_covers_both_scripts() {
    let s = stats("你好世界 hello world");
    assert_eq!(s.chars, 14, "4 个汉字 + 10 个字母，两个空格不算");
    assert_eq!(s.words, 2);
    // 14/400 + 2/200 = 0.045 分钟 → 向上取整到 1
    assert_eq!(s.minutes, 1);
    assert_eq!(s.reading_text(), "< 1 分钟");

    // 纯中文 400 字 = 1 分钟，401 字 = 2 分钟
    assert_eq!(stats(&"字".repeat(400)).minutes, 1);
    assert_eq!(stats(&"字".repeat(401)).minutes, 2);
    // 纯英文：200 词 × 4 字母 = 800 字，800/400 + 200/200 = 3 分钟。
    // 两个速度是相加的（同一篇里中英都占时间），不是取大的那个。
    assert_eq!(stats(&"word ".repeat(200)).minutes, 3);
}

// ── 分块：跨 Rope 块边界不能数错 ──────────────────────

/// 长文档会被 `ropey` 切成多个块（默认 1~2 KB），跨块的词、字素簇
/// 都必须接得上。这里用不同长度前缀把块边界推到各种位置。
#[test]
fn chunk_boundaries_do_not_change_the_counts() {
    let text = format!("{} hello world ", "中".repeat(5000));
    let want = stats(&text);
    assert_eq!(want.chars, 5010, "5000 个汉字 + 10 个字母");
    assert_eq!(want.words, 2);

    for pad in [0usize, 1, 2, 3, 511, 1023, 1024, 1025, 2047, 4095] {
        let body = format!("{}{}", "字".repeat(pad), text);
        let got = stats(&body);
        assert_eq!(got.chars, pad + want.chars, "pad={pad} 时字数不对");
        assert_eq!(got.words, want.words, "pad={pad} 时词数不对");
    }
}

/// 一个完全不含词的长串：尾巴的防御上限不能吃掉字数，也不该 panic。
#[test]
fn very_long_unbroken_token_does_not_lose_characters() {
    let s = stats(&"a".repeat(MAX_TAIL_BYTES + 1000));
    assert_eq!(s.chars, MAX_TAIL_BYTES + 1000);
    assert!(s.words >= 1, "至少要算出一个词");
}

// ── 文案 ──────────────────────────────────────────────

#[test]
fn label_is_just_the_character_count() {
    assert_eq!(stats("你好 world").label(), "7 字");
    assert_eq!(stats(&"字".repeat(1500)).reading_text(), "4 分钟");
}

// ── 结构计数 ──────────────────────────────────────────

#[test]
fn structure_counts_headings_images_tables_links_and_paragraphs() {
    let src = "---\ntitle: x\n---\n# 标题\n\n段一 [链接](a.md) <https://x.y>\n\n![图](a.png)\n\n## 二\n\n| a | b |\n|---|---|\n| [l](b) | ![i](c.png) |\n\n- 甲\n- 乙\n  - 丙\n\n> 引用段\n\n```\n# 不是标题 [不是](链接)\n```\n";
    let s = count_structure(src);
    assert_eq!(s.headings, 2, "front matter 与代码块里的 # 不算");
    assert_eq!(s.images, 2);
    assert_eq!(s.tables, 1);
    assert_eq!(s.links, 3, "行内链接、自动链接、表格里的链接");
    // 段一、图片段、甲、乙、丙、引用段
    assert_eq!(s.paragraphs, 6);
    // 后台整篇统计带上结构
    let mut rope = Rope::new();
    rope.insert(0, src);
    assert_eq!(count_document(&rope).structure, s);
}

#[test]
fn selection_count_matches_the_whole_document_rule() {
    let mut rope = Rope::new();
    rope.insert(0, "你好 world，再见");
    let start = "你好 ".len();
    let end = "你好 world，".len();
    assert_eq!(count_selection(rope.byte_slice(start..end)), 6);
    assert_eq!(count_selection(rope.byte_slice(..)), count_words(&rope).chars);
}
