//! 分块扫描器：UAX #29 分词、块边界尾巴处理与字符 / 词分类判据。

use super::*;

/// 跨块扫描的累加器。
///
/// 每来一个块：`尾巴 + 块` 拼成一个窗口，在窗口上做 UAX #29 分词，
/// 再把「只可能被块边界切断的那一小段」留成尾巴。见 [`Self::push`] 里
/// 关于块边界的注释。
#[derive(Default)]
pub(crate) struct Scanner {
    pub(crate) chars: usize,
    pub(crate) chars_no_spaces: usize,
    pub(crate) words: usize,
    /// 上一块留给下一块继续切的尾巴。
    tail: String,
}

impl Scanner {
    pub(crate) fn push(&mut self, chunk: &str) {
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
    pub(crate) fn finish(&mut self) {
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
pub(crate) fn offset_in(parent: &str, part: &str) -> usize {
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
pub(crate) fn is_blank(grapheme: &str) -> bool {
    grapheme.chars().all(|c| c.is_ascii_whitespace())
}

/// 换行类空白：不计入「不含空白字数」，但仍占一个空白位（`\r\n` 算一个
/// 字素簇，所以这里一次就能判完整个换行）。
pub(crate) fn is_line_break(grapheme: &str) -> bool {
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
pub(crate) fn is_latin_word(segment: &str) -> bool {
    segment
        .chars()
        .any(|c| c.is_ascii_digit() || c.is_ascii_alphabetic() || is_latin_letter(c))
}

/// 拉丁字母扩展区（带附加符号的欧洲字母）。
///
/// 只取 Latin-1 补充与扩展 A/B、扩展附加：`café`、`naïve`、`Größe`
/// 这些在中文文档里常见。再往后的扩展区（D 段等）属于冷门语种，
/// **有意的**不收 —— 收得越宽，「什么算西文」就越难给用户一句话说清。
pub(crate) fn is_latin_letter(c: char) -> bool {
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
pub(crate) fn is_definite_non_segment(c: char) -> bool {
    c.is_ascii_whitespace()
        || matches!(
            c,
            ',' | '.' | '!' | '?' | ';' | ':' | '"' | '(' | ')' | '[' | ']' | '{' | '}' | '-' | '/'
        )
}
