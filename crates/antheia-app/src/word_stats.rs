//! 字数统计。中文字符逐个计（含 CJK 标点），英文按空白分词；
//! 阅读时长按「中文 400 字/分钟 + 英文 200 词/分钟」折算。
//!
//! 计算是 O(全文)，所以只在后台任务里跑（编辑后 300ms 去抖，
//! 与语法高亮同一套路），UI 线程只读结果。

use ropey::Rope;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WordStats {
    /// 中文字符数（含 CJK 标点）
    pub cjk: usize,
    /// 英文/西文词数
    pub words: usize,
    /// 预计阅读分钟数
    pub minutes: usize,
}

impl WordStats {
    /// 标题栏展示文案。
    pub fn label(&self) -> String {
        let minutes = if self.minutes == 0 {
            "不到 1 分钟".to_string()
        } else {
            format!("{} 分钟", self.minutes)
        };
        format!("{} 字 {} 词 · 约 {}", self.cjk, self.words, minutes)
    }
}

pub fn count_words(rope: &Rope) -> WordStats {
    let mut cjk = 0usize;
    let mut words = 0usize;
    let mut in_word = false;
    for chunk in rope.chunks() {
        for c in chunk.chars() {
            if is_cjk(c) {
                cjk += 1;
                if in_word {
                    words += 1;
                    in_word = false;
                }
            } else if c.is_whitespace() {
                if in_word {
                    words += 1;
                    in_word = false;
                }
            } else {
                in_word = true;
            }
        }
    }
    if in_word {
        words += 1;
    }
    let minutes = ((cjk as f32 / 400.0) + (words as f32 / 200.0)).ceil() as usize;
    WordStats { cjk, words, minutes }
}

/// CJK 统一表意文字 + 扩展 A + 兼容表意 + 假名 + 谚文 + CJK/全角标点。
fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x4E00..=0x9FFF
            | 0x3400..=0x4DBF
            | 0xF900..=0xFAFF
            | 0x3040..=0x30FF
            | 0x31F0..=0x31FF
            | 0xAC00..=0xD7AF
            | 0x3000..=0x303F
            | 0xFF00..=0xFFEF
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(text: &str) -> WordStats {
        let mut rope = Rope::new();
        rope.insert(0, text);
        count_words(&rope)
    }

    #[test]
    fn cjk_counts_per_char_and_latin_per_word() {
        let s = stats("你好世界 hello world 中文");
        assert_eq!(s.cjk, 6, "中文字符逐个计");
        assert_eq!(s.words, 2, "英文按词计");
        assert!(s.minutes >= 1);
    }

    #[test]
    fn cjk_punctuation_counts_and_digits_form_words() {
        let s = stats("你好，世界。");
        assert_eq!(s.cjk, 6, "CJK 标点也算字");
        let s = stats("abc123 456");
        assert_eq!(s.words, 2);
    }

    #[test]
    fn empty_document_is_zero() {
        let s = stats("");
        assert_eq!(s, WordStats::default());
        assert!(s.label().contains("不到 1 分钟"));
    }
}
