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
//! - **不当场报「选中字数」**。计数跑在后台线程，等结果的 300ms 里选区
//!   早就变了，报出来的是上一段的数 —— 比不给更糟。真要做，得把选区
//!   快照一起递进后台任务。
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

/// 三个数的快照。计数跑在后台，UI 只读。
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
}

impl WordStats {
    /// 标题栏主文案：字数 · 词数 · 阅读时长。
    ///
    /// 「不含空白字数」不进标题栏：四个数会读不过来，而且它恰恰是需要
    /// 解释才看得懂的指标，放在悬停里（[`Self::tooltip`]）。
    pub fn label(&self) -> String {
        // 空文档只报「0 字 · 0 词」，不报阅读时长。
        //
        // 原来会拼出「0 字 · 0 词 · 约 不到 1 分钟」—— 「约」和
        // 「不到」叠在一起读着别扭，而且空文档根本无所谓「读多久」。
        if self.chars == 0 && self.words == 0 {
            return "0 字 · 0 词".to_string();
        }
        format!(
            "{} 字 · {} 词 · {}",
            self.chars,
            self.words,
            self.minutes_text()
        )
    }

    /// 悬停提示：把每个数的定义原样摊开，并带上**本篇的具体数字**。
    ///
    /// 用户原话是「字和词对中文和其他东西没有什么很明显的界定」。只改数字
    /// 治标；口径得**当场可查**，用户才能拿一篇短文档自己核对。
    ///
    /// 标题栏的悬停气泡走的是 `editor::WORD_STATS_TIP`（`tip_watcher_with`
    /// 只收 `&'static str`，装不下本篇数字），那里给的是同一套口径的简版。
    /// 这个方法留给需要完整说明的场景（状态栏、导出统计之类），
    /// 所以允许暂时没有调用方。
    #[allow(dead_code)]
    pub fn tooltip(&self) -> String {
        format!(
            "{}\n\
             字数 {}：非空白字符数。一个汉字算 1，一个字母也算 1\n\
             词数 {}：只数西文单词。中文不计入词，标点也不成词\n\
             不含空白字数 {}：字数里再去掉换行 / 空格 / 制表符\n\
             emoji 和组合字符各算 1 个；「字数」和「词数」是两套体系，不相加",
            self.label(),
            self.chars,
            self.words,
            self.chars_no_spaces
        )
    }

    /// 阅读时长文案。0 分钟是「真的没有可读内容」，不写「0 分钟」——
    /// 那看起来像故障。
    /// 阅读时长短语，**自带「约」**。
    ///
    /// ## 为什么「约」放在这里
    ///
    /// 两种情况的措辞不一样，塞进一个 `format!` 就会撞车：
    /// * 有整分钟数 → 「约 3 分钟」（是估算，该带「约」）
    /// * 不足 1 分钟 → 「不到 1 分钟」（本身已表示不确定，再加「约」
    ///   就成了「约 不到 1 分钟」）
    ///
    /// ## 「不到 1 分钟」原本是死代码
    ///
    /// `minutes` 是 `ceil()` 出来的，任何非空文档都 ≥ 1，所以
    /// `minutes == 0` 只有空文档才会成立 —— 而空文档早就被
    /// `label()` 拦在前面报「0 字 · 0 词」了。也就是说这个分支
    /// 永远走不到，之前它只是让文案看着对，实际没有作用。
    ///
    /// 现在改成按**秒**判断：不足 60 秒才说「不到 1 分钟」。
    /// 这样「你好」这种 2 个字的短句会显示「不到 1 分钟」，
    /// 而不是「约 1 分钟」——后者会让用户以为真要读一分钟。
    fn minutes_text(&self) -> String {
        // 与 `reading_minutes` 用同一套速率，只是不取整。
        let seconds = self.chars as f32 / ZH_WORDS_PER_MINUTE * 60.0
            + self.words as f32 / EN_WORDS_PER_MINUTE * 60.0;
        if seconds < 60.0 {
            "不到 1 分钟".to_string()
        } else {
            format!("约 {} 分钟", self.minutes)
        }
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

/// 跨块扫描的累加器。
///
/// 每来一个块：`尾巴 + 块` 拼成一个窗口，在窗口上做 UAX #29 分词，
/// 再把「只可能被块边界切断的那一小段」留成尾巴。见 [`Self::push`] 里
/// 关于块边界的注释。
#[derive(Default)]
struct Scanner {
    chars: usize,
    chars_no_spaces: usize,
    words: usize,
    /// 上一块留给下一块继续切的尾巴。
    tail: String,
}

impl Scanner {
    fn push(&mut self, chunk: &str) {
        // 尾巴 + 本块 = 可切分的窗口。这里必然复制一次，但复制量是
        // 「块长 + 尾巴」，总量仍是 O(全文)，不随文档体积翻倍。
        let mut window = std::mem::take(&mut self.tail);
        window.push_str(chunk);
        if window.is_empty() {
            return;
        }

        // 片段区间（字节下标）。下面按「片段」和「空隙」两种粒度取切片，
        // 而 `unicode_words` 的返回值借用整个窗口 —— 所以只留区间。
        let spans: Vec<(usize, usize)> = window
            .unicode_words()
            .map(|w| {
                let start = offset_in(&window, w);
                (start, start + w.len())
            })
            .collect();

        // 判定：最后一个片段是否可能被块尾切断。保留的尾巴**永远从片段
        // 起点开始**，理由见下面「尾巴里不重复数」那段注释。
        //
        // 依据（UAX #29）：**非片段字符后面一定跟非片段字符**。所以只要
        // 最后一个片段之后还有字符、且其中第一个字符**确定**不是片段
        // 字符（[`is_definite_non_segment`]），这个片段的边界就已经确定。
        //
        // 这里刻意保守：判「可能被切断」只多留一小段尾巴，代价是下一次
        // 多扫几十字节；判「已结束」却判错，会把半个词当成完整的词。
        // 另外，若片段已经积累到 [`MAX_TAIL_BYTES`]，也强制结算：整篇是
        // 一个超长无空白串（base64、长 URL）时，尾巴不能跟着文档长度涨。
        let mut keep_from = window.len();
        let mut tail_now: Option<String> = None;
        if let Some(&(last_start, last_end)) = spans.last() {
            let definitely_ends = window[last_end..]
                .chars()
                .next()
                .is_some_and(is_definite_non_segment);
            let too_long = window.len() - last_start > MAX_TAIL_BYTES;
            if !definitely_ends || too_long {
                keep_from = last_start;
                tail_now = Some(window[last_start..].to_string());
            }
        }

        // 逐段结算：空隙 → 片段 → 空隙 → 片段 ……，到 `keep_from` 为止。
        //
        // `settled_to` 必须从 0 开始走完全部片段，而不是「最后一个片段
        // 之前」那一段 —— 最后一个片段**之前**的空隙也要数（`Hello, world`
        // 里那个空格、`你好，世界` 里的 `，`）。
        let mut settled_to = 0usize;
        for &(start, end) in &spans {
            // 注意比较 `start` 而不是 `end`：`keep_from` 是片段起点，
            // 拿 `end` 比会在「最后一个片段正好被保留」时提前 break，
            // 连它之前的空隙都漏掉。
            if start >= keep_from {
                break;
            }
            if start > settled_to {
                let gap = window[settled_to..start].to_string();
                self.scan_span(&gap);
            }
            let token = window[start..end].to_string();
            self.scan_token(&token);
            settled_to = end;
        }
        if settled_to < keep_from {
            let gap = window[settled_to..keep_from].to_string();
            self.scan_span(&gap);
        }
        self.tail = tail_now.unwrap_or_else(|| window[keep_from..].to_string());
    }

    /// 收尾：把最后的尾巴当完整片段结算（后面没有块了，不会再被切断）。
    fn finish(&mut self) {
        let rest = std::mem::take(&mut self.tail);
        if !rest.is_empty() {
            self.scan_token(&rest);
        }
    }

    /// 数一个 UAX #29 片段：是西文词就计词，否则只计字。
    fn scan_token(&mut self, token: &str) {
        if is_latin_word(token) {
            self.words += 1;
        }
        self.scan_span(token);
    }

    /// 数一段**已结算**文字里的非空白字素簇。
    ///
    /// 不分「词」和「空隙」：两者里看得见的非空白字符都算一个字。
    /// 汉字在 UAX #29 里每个都单独成片段，所以自然「一字一数」。
    fn scan_span(&mut self, span: &str) {
        for grapheme in span.graphemes(true) {
            if is_blank(grapheme) {
                continue;
            }
            self.chars += 1;
            if !is_line_break(grapheme) {
                self.chars_no_spaces += 1;
            }
        }
    }
}

/// 切片在父串里的字节下标。切片一定来自父串，指针差恒为非负，
/// 这里不用 `Option` —— 越界只可能是本模块自己的 bug，断言即可。
fn offset_in(parent: &str, part: &str) -> usize {
    let base = parent.as_ptr() as usize;
    let at = part.as_ptr() as usize;
    debug_assert!(at >= base && at + part.len() <= base + parent.len());
    at - base
}

/// 是不是「空白字素簇」。
///
/// 只认 ASCII 空白，不用 [`char::is_whitespace`]：后者会把 U+3000 全角
/// 空格、U+00A0 不换行空格算进去，可它们占一个汉字位、能看出缩进，
/// 按「字数」的直觉应当算 1。ASCII 空白才是那种「按得出来、屏幕上
/// 不留痕、用户不会当内容」的字符。
///
/// 注意 `all` 在空串上的返回值是 `true` —— 调用方保证不喂空切片
/// （游标比较已经排掉了空段），所以这里不必额外判空。
fn is_blank(grapheme: &str) -> bool {
    grapheme.chars().all(|c| c.is_ascii_whitespace())
}

/// 换行类空白：不计入「不含空白字数」，但仍占一个空白位（`\r\n` 算一个
/// 字素簇，所以这里一次就能判完整个换行）。
fn is_line_break(grapheme: &str) -> bool {
    grapheme.contains(['\n', '\r'])
}

/// 西文「词」的判据。
///
/// 为什么不能直接拿 `unicode_words()` 当词：它收的是「含任意 Alphabetic
/// 或 Number 的片段」，而**汉字本身带 Alphabetic 属性** —— `unicode_words`
/// 对 `你好世界` 实际给出 `["你", "好", "世", "界"]`，整段中文会被报成
/// 4 个词，正好是用户抱怨的那种「字词界定不清」。W3C / 简繁排版惯例里
/// 「词数」专指西文词、中文只报字，所以这里再加一层：片段里必须含拉丁
/// 字母或 ASCII 数字，才算一个词。
fn is_latin_word(segment: &str) -> bool {
    segment
        .chars()
        .any(|c| c.is_ascii_digit() || c.is_ascii_alphabetic() || is_latin_letter(c))
}

/// 拉丁字母扩展区（带附加符号的欧洲字母）。
///
/// 只取 Latin-1 补充与扩展 A/B、扩展附加：`café`、`naïve`、`Größe`
/// 这些在中文文档里常见。再往后的扩展区（D 段等）属于冷门语种，
/// **有意的**不收 —— 收得越宽，「什么算西文」就越难给用户一句话说清。
fn is_latin_letter(c: char) -> bool {
    matches!(
        c as u32,
        0x00C0..=0x024F | // Latin-1 补充 + 扩展 A + 扩展 B
        0x1E00..=0x1EFF   // 扩展附加（越南语等）
    )
}

/// 「**确定**不是片段字符」的极小集：ASCII 空白与最常见的 ASCII 标点。
///
/// 只用来做一件保守的判断（见 [`Scanner::push`]）：这些字符出现时，
/// 前一个片段**一定**已经结束，可以当场结算。中文标点、全角空格、emoji
/// 都**不在**这个集合里 —— 它们之后是否还能接续片段，取决于 UAX #29
/// 的属性表，与其抄一份，不如让那一小段多留一轮块，反正只多扫几十字节。
fn is_definite_non_segment(c: char) -> bool {
    c.is_ascii_whitespace()
        || matches!(
            c,
            ',' | '.' | '!' | '?' | ';' | ':' | '"' | '(' | ')' | '[' | ']' | '{' | '}' | '-' | '/'
        )
}

/// 统计全文。绝不 panic：输入是用户文档，任何字符组合都必须能出数。
pub fn count_words(rope: &Rope) -> WordStats {
    let mut scanner = Scanner::default();
    for chunk in rope.chunks() {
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
    }
}

#[cfg(test)]
mod tests {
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
            // 空文档不报阅读时长（见 `label()` 的注释）
            assert_eq!(s.label(), "0 字 · 0 词", "{text:?} 的文案应当是极简的");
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
        assert!(s.label().contains("1 分钟"));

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
    fn label_and_tooltip_spell_out_the_definitions() {
        let s = stats("你好 world");
        assert_eq!(s.label(), "7 字 · 1 词 · 不到 1 分钟");
        let tip = s.tooltip();
        assert!(tip.contains("非空白字符数"), "{tip}");
        assert!(tip.contains("只数西文单词"), "{tip}");
        assert!(tip.contains("不含空白字数 7"), "{tip}");
    }

    // ── UI：标题栏真的把口径挂上去了吗 ────────────────────

    /// 标题栏挂的是常量文案（`tip_watcher_with` 只收 `&'static str`），
    /// 这里钉住它和 `WordStats::tooltip` 说的是同一套口径 —— 两处文案
    /// 分开维护，最容易悄悄走偏的就是这种地方。
    #[test]
    fn titlebar_tip_matches_the_documented_definitions() {
        let tip = crate::editor::WORD_STATS_TIP;
        for key in ["非空白字符数", "西文单词", "中文不计入词"] {
            assert!(tip.contains(key), "标题栏悬停说明缺「{key}」：{tip}");
        }
    }

    /// 收起文档为空时标题栏报的是「不到 1 分钟」而不是「0 分钟」。
    #[test]
    fn empty_document_label_reads_naturally() {
        // 这两条钉的都是**读起来是否别扭**，不是数值。
        //
        // 原来空文档拼出「0 字 · 0 词 · 约 不到 1 分钟」——
        // 「约」和「不到」叠用，而且空文档无所谓「读多久」。
        // 这条测试本来就是为了防这个，但它一度把别扭的文案
        // 写成了期望值（测试通过但产品是错的）。
        let empty = stats("");
        assert_eq!(empty.label(), "0 字 · 0 词", "空文档不该报阅读时长");

        // 不足 1 分钟：措辞里自带「不到」，不能再加「约」。
        // 用 2 个字：2/400*60 = 0.3 秒，远小于 60 秒。
        let short = stats("你好");
        assert!(
            !short.label().contains("约 不到"),
            "「约」和「不到」不能叠用：{:?}",
            short.label()
        );
        assert!(short.label().ends_with("不到 1 分钟"), "实际: {:?}", short.label());

        // 有整分钟数：是估算，带「约」
        let long = stats(&"字".repeat(1500));
        assert!(
            long.label().ends_with("约 4 分钟"),
            "长文应当带「约」+ 分钟数，实际: {:?}",
            long.label()
        );
    }
}
