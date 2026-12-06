//! 字数统计。
//!
//! ## 为什么重写口径
//!
//! 旧版报「84 字 34 词」，两个数的边界都说不清：
//!
//! - 旧 `cjk` 只数 CJK 码位，**ASCII 和其它文字一个都不算**。「你好 hello」
//!   报「2 字」，用户眼里却是 7 个非空白字符。同一次统计里「字」跳过
//!   拉丁字母、「词」又靠拉丁字母凑出来，两个数不在一个坐标系里，
//!   没法互相校验。
//! - 旧 `words` 是「非空白、非 CJK 的连续串」，于是 `，` `。` `？` 这些
//!   夹在两个英文词之间的全角标点会各自算**一个词**。中文里本来就该用
//!   全角标点，于是统计里多出一堆凭空的词。
//!
//! ## 现在的口径（每个数一句话能说清，并且互相可校验）
//!
//! 先把全文按 **Unicode 字素簇**（UAX #29）切开 —— 和编辑器光标、退格、
//! `text_field.rs` 里的 `graphemes(true)` 是**同一个单位**，所以「按了几次
//! 退格」和「少了几字」永远对得上。
//!
//! - **字数** = 不是空白的字素簇个数。空白只认 ASCII 空白（空格、`\t`、
//!   `\n`、`\r`、`\x0B`、`\x0C`）。一个汉字 / 假名 / 谚文 = 1，一个 ASCII
//!   字母 = 1，一个 emoji（含肤色、ZWJ 组合）= 1，`e` + 组合重音 = 1，
//!   `——`（两条破折号合成一个横）= 1，`...`（三个句点）= 1。
//! - **词数** = 西文词个数：按 UAX #29 分词，只保留含拉丁字母或数字的
//!   片段（[`UnicodeSegmentation::unicode_words`] 的定义，再加一道
//!   [`is_latin_word`] 过滤 —— 后者是必须的，见那里的注释）。拼写是整体：
//!   `can't`、`rock'n'roll` 各算 1，`32.3`、`1,000` 也各算 1。
//!   中文不计入词，标点永远不成词。
//! - **不含空白字数** = 字数里再去掉换行 / 制表符 —— 也就是「排出来能看
//!   到的字」。整篇按段落换行写时，它和字数相等。
//! - **阅读时长** = 字数 ÷ 400 + 词数 ÷ 200，向上取整到分钟。
//!
//! 新口径是旧口径的**超集**：旧版算进 `cjk` 的每个 CJK 字符仍算一字，
//! 旧版算进 `words` 的每个连续串仍算一词；新口径只是把「标点算词」
//! 这个虚增修掉了，并且把拉丁字母、数字、标点、emoji 一并算进字数。
//!
//! ## 刻意不做的事
//!
//! - **不按行数折算阅读时长**。编辑器开着软换行，一行常常只是排版断行，
//!   按行数纯属噪声。
//! - **大选区不报「已选 N 字」**。选区字数在 UI 线程同步算（等后台结果
//!   的 300ms 里选区早就变了），所以只在选区小于 64KB 时算。
//! - **不做中文分词**。中文的「词」要词库（jieba 之类）才切得动，切出来
//!   还高度依赖词库与领域；中文只报字，这是 Word / WPS 的常态，也是
//!   用户能一眼核对的口径。
//!
//! ## 性能
//!
//! 全文只能扫**一遍**：`ropey::Rope` 的一次性迭代器（`chars()` 等）要持有
//! 整文副本，几十 MB 文档每次编辑后在后台线程里复制一遍不划算。所以按
//! `chunks()` 分段扫，把上块留下的尾巴接在下一块前面一起分词（[`Scanner`]），
//! 跨块的词和字素簇都能接上，同一段文字也不会被数两遍。
//!
//! 计算是 O(全文)，所以只在后台任务里跑（编辑后 300ms 去抖，与语法高亮
//! 同一套路），UI 线程只读结果。

use ropey::Rope;
use unicode_segmentation::UnicodeSegmentation;

mod scanner;

pub(crate) use scanner::*;

/// 尾部留作「待定」的最大字节数，超过就强制结算。
///
/// 单词和字素簇都可能横跨 `ropey` 的块边界（块 1~2 KB，边界落在哪不保证）。
/// 正常情况下一块结束就能结算掉绝大部分，尾巴只剩「最后一个片段 + 它的
/// 后缀」。这个上限只是防御：万一整篇是一个超长无空白串（base64、长
/// URL），尾巴会一直续长，攒到这么大就先断开 —— 长串后面本来也没有词
/// 边界可等，多算一个词，好过让内存跟着文档长度涨。
const MAX_TAIL_BYTES: usize = 4096;

/// 中文阅读速度：字/分钟。Word / WPS 那套标称 300~500，从中间取。
const ZH_WORDS_PER_MINUTE: f32 = 400.0;
/// 西文阅读速度：词/分钟。英语常见口径 200 WPM。
const EN_WORDS_PER_MINUTE: f32 = 200.0;

/// 统计快照。计数跑在后台，UI 只读。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WordStats {
    /// 字数：非空白字素簇个数。
    pub chars: usize,
    /// 不显示字形的字数（去掉换行 / 空格 / 制表符）。
    pub chars_no_spaces: usize,
    /// 西文词数。
    pub words: usize,
    /// 预计阅读分钟数（向上取整）。0 = 没有可读内容。
    pub minutes: usize,
    /// 文档结构（[`count_structure`]）；只统计选区时为零。
    pub structure: Structure,
}

/// 统计卡第二行的结构计数，与字数在同一趟后台任务里算出。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Structure {
    /// 段落：普通段落，加上没有段落包裹的紧凑列表项（每项算一段）。
    pub paragraphs: usize,
    pub headings: usize,
    pub images: usize,
    pub tables: usize,
    pub links: usize,
}

impl WordStats {
    /// 状态区文案：只报字数。
    pub fn label(&self) -> String {
        format!("{} 字", self.chars)
    }

    /// 统计卡上的阅读时长：「3 分钟」；不足一分钟写「< 1 分钟」，空文档「0 分钟」。
    pub fn reading_text(&self) -> String {
        if self.chars == 0 {
            "0 分钟".to_string()
        } else if self.under_a_minute() {
            "< 1 分钟".to_string()
        } else {
            format!("{} 分钟", self.minutes)
        }
    }

    fn under_a_minute(&self) -> bool {
        // 与 `reading_minutes` 用同一套速率，只是不取整。
        let seconds = self.chars as f32 / ZH_WORDS_PER_MINUTE * 60.0
            + self.words as f32 / EN_WORDS_PER_MINUTE * 60.0;
        seconds < 60.0
    }

    fn reading_minutes(chars: usize, words: usize) -> usize {
        // 每个词至少含一个非空白字符，所以词数不可能超过字数；
        // 真超了说明分词和字素簇两条口径打架，调试期就该炸出来。
        debug_assert!(words <= chars, "词数 {words} 不该超过字数 {chars}");
        let minutes = chars as f32 / ZH_WORDS_PER_MINUTE + words as f32 / EN_WORDS_PER_MINUTE;
        // 分子分母都是有限非负数，`ceil` 不会得到 NaN / 负数
        minutes.ceil() as usize
    }
}

/// 统计全文：字 / 词 + 结构。后台任务调用，O(全文)。
pub fn count_document(rope: &Rope) -> WordStats {
    WordStats {
        structure: count_structure(&rope.to_string()),
        ..count_words(rope)
    }
}

/// 选区字数（「已选 N 字」）。调用方只在选区较小时同步调用。
pub fn count_selection(slice: ropey::RopeSlice<'_>) -> usize {
    count_chunks(slice.chunks()).chars
}

/// 数段落、标题、图片、表格、链接。front matter 先剥掉（否则开头的 `---`
/// 和 `key: value` 会被当成分隔线与段落）。
pub fn count_structure(src: &str) -> Structure {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};
    let body = match antheia_markdown::front_matter_span(src) {
        Some(span) => &src[span.end..],
        None => src,
    };
    let mut out = Structure::default();
    // 每个打开的列表项：里面出现过段落没有。紧凑列表项没有段落事件，
    // 收尾时补记一段。
    let mut items: Vec<bool> = Vec::new();
    for event in Parser::new_ext(body, antheia_markdown::parse_options()) {
        match event {
            Event::Start(Tag::Paragraph) => {
                out.paragraphs += 1;
                if let Some(has_paragraph) = items.last_mut() {
                    *has_paragraph = true;
                }
            }
            Event::Start(Tag::Item) => items.push(false),
            Event::End(TagEnd::Item) => {
                if items.pop() == Some(false) {
                    out.paragraphs += 1;
                }
            }
            Event::Start(Tag::Heading { .. }) => out.headings += 1,
            Event::Start(Tag::Image { .. }) => out.images += 1,
            Event::Start(Tag::Table(_)) => out.tables += 1,
            Event::Start(Tag::Link { .. }) => out.links += 1,
            _ => {}
        }
    }
    out
}

/// 统计全文字 / 词。绝不 panic：输入是用户文档，任何字符组合都必须能出数。
pub fn count_words(rope: &Rope) -> WordStats {
    count_chunks(rope.chunks())
}

fn count_chunks<'a>(chunks: impl Iterator<Item = &'a str>) -> WordStats {
    let mut scanner = Scanner::default();
    for chunk in chunks {
        scanner.push(chunk);
    }
    // 收尾：最后那一截尾巴是文档末尾那个**可能被切断**的片段，
    // 后面没有块了，「被截断」已经不成立，整段当完整片段结算。
    scanner.finish();
    let chars = scanner.chars;
    let words = scanner.words;
    WordStats {
        chars,
        chars_no_spaces: scanner.chars_no_spaces,
        words,
        minutes: WordStats::reading_minutes(chars, words),
        structure: Structure::default(),
    }
}

#[cfg(test)]
mod tests;
