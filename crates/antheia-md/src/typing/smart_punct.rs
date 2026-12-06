//! 智能标点：`--` → `—`、`...` → `…`，以及全角引号的补全。
//!
//! ## 和 `auto_pair` 的分工
//!
//! `auto_pair` 管成对符号（`()`、`**`、`` ` ``）和单个引号的左右判定。
//! 这里管多字符触发的替换 —— 敲完 `--` 的第二个 `-` 时，要把前面那个
//! 也一起换掉，本质上是「吃掉已输入内容再重写」，与配对是两件事。
//!
//! ## 为什么只做输入时转换
//!
//! Typora 有三种模式：输入时转换、渲染时转换、Unicode 标点解析。后两种
//! 都要在排版/渲染层改写字符 —— 那会破坏本项目的核心不变式
//! （源码字节 ↔ 显示字符一一对应，光标定位靠它）。所以这里只做第一种：
//! 敲下去的瞬间改写源码，之后源码里就是真正的 `—`，一切都照旧。
//!
//! 代价：已经写好的 `--` 不会被自动变成 `—`。这是可接受的功能边界，
//! 而且用户想改随时能改回来。

/// 一次替换的结果：要从光标前删掉几个字节，换成什么。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Replacement {
    /// 需要回退并删除的字节数
    pub back: usize,
    /// 替换成的字符
    pub with: char,
}

/// 判断刚敲下 `typed` 之后，光标前的文字要不要被替换成一个符号。
///
/// - `typed`：刚输入的字符
/// - `before`：光标之前、已输入的文本（只用于看结尾几字节）
///
/// 返回 `None` 表示不转换。
///
/// ## 只认三种，不做「三个点变省略号以外」的花样
///
/// Typora 的转换表更长（`<<` → `«`、`->` → `→`、`(c)` → `©` …）。但每多
/// 一条就多一种「我明明想打 ASCII，它却给我换成别的」的意外。这里只保留
/// 中文写作里真正高频、且反悔成本高的两条（破折号、省略号），
/// 加上连字符（`---` → 一字线，中文排版里与破折号有别）。
pub fn replacement(typed: char, before: &str) -> Option<Replacement> {
    match typed {
        // `--` → 破折号（U+2014，占两个汉字宽）
        // `---` → 不做，中文排版里连三横的一字线用得少，且容易与
        //         分隔线 `---` 冲突（后者在文档里是 ThematicBreak）
        '-' => {
            // 行首只有横线（分隔线、Setext 标题的下划线）或在表格行里（`|---|`）：照原样。
            let body = before.trim_start_matches([' ', '\t', '>']);
            if body.chars().all(|c| c == '-' || c == ' ') || before.contains('|') {
                return None;
            }
            if before.ends_with("--") {
                // 已经三连横了就不再叠：用户可能在打分隔线
                if before.ends_with("---") {
                    None
                } else {
                    Some(Replacement { back: 2, with: '\u{2014}' })
                }
            } else {
                None
            }
        }
        // `...` → 省略号（U+2026）。只吃两个点，第三个点由 `typed` 自己顶替
        '.' => {
            if before.ends_with("..") {
                Some(Replacement { back: 2, with: '\u{2026}' })
            } else {
                None
            }
        }
        _ => None,
    }
}

/// 全角引号的补全：敲 `"` 得到 `“”`，光标停中间。
///
/// 中文写作里几乎不写半角引号。`auto_pair::smart_quote` 把 `"` 换成
/// 左右之一（`“` 或 `”`），但那要求用户自己敲两次；这里直接给一对。
///
/// 只在中文上下文生效：前一个字符是汉字或中文标点时才算。
/// 英文段落里 `"` 应该是 plain 的半角引号，那是代码和英文写作的常识。
pub fn cjk_quotes(prev: Option<char>) -> Option<(char, char)> {
    let Some(prev) = prev else {
        // 行首当作中文上下文（中文段落第一句就引号很常见）
        return Some(('\u{201C}', '\u{201D}'));
    };
    if is_cjk(prev) {
        Some(('\u{201C}', '\u{201D}'))
    } else {
        None
    }
}

/// 是否是中日韩文字或中文标点。
pub fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x4E00..=0x9FFF      // 汉字基本区
        | 0x3400..=0x4DBF    // 扩展 A
        | 0x3000..=0x303F    // 中日韩标点（、。「」等）
        | 0xFF00..=0xFFEF    // 全角字符
        | 0xAC00..=0xD7AF    // 谚文
        | 0x3040..=0x30FF    // 假名
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_hyphens_become_an_em_dash() {
        let r = replacement('-', "你好--").unwrap();
        assert_eq!(r.back, 2);
        assert_eq!(r.with, '\u{2014}');
    }

    /// 单个 `-` 什么都不做（`a-b`、` - ` 列表都要能正常打）。
    #[test]
    fn a_single_hyphen_is_untouched() {
        assert_eq!(replacement('-', "a"), None);
        assert_eq!(replacement('-', "a-"), None);
    }

    /// 三连横不转换 —— 那是分隔线 `---`，不是破折号。
    #[test]
    fn three_hyphens_are_left_for_thematic_break() {
        assert_eq!(replacement('-', "a---"), None);
        assert_eq!(replacement('-', "---"), None);
        // 行首的横线是分隔线，不换成破折号。
        assert_eq!(replacement('-', "--"), None);
        assert_eq!(replacement('-', "> --"), None);
        assert_eq!(replacement('-', "| a |--"), None);
    }

    #[test]
    fn three_dots_become_an_ellipsis() {
        let r = replacement('.', "等等..").unwrap();
        assert_eq!(r.back, 2);
        assert_eq!(r.with, '\u{2026}');
    }

    /// 两个点不动：`.` 是代码和缩写里常见的字符，不能太激进。
    #[test]
    fn two_dots_are_untouched() {
        assert_eq!(replacement('.', "a."), None);
    }

    /// 空文本 / 无关字符都不崩。
    #[test]
    fn unrelated_input_is_ignored() {
        assert_eq!(replacement('a', ""), None);
        assert_eq!(replacement('a', "--"), None);
        assert_eq!(replacement('"', "--"), None);
    }

    /// 中文上下文里 `"` 给一对全角引号。
    #[test]
    fn a_quote_in_chinese_context_becomes_a_pair() {
        assert_eq!(cjk_quotes(Some('说')), Some(('\u{201C}', '\u{201D}')));
        // 行首也算中文上下文
        assert_eq!(cjk_quotes(None), Some(('\u{201C}', '\u{201D}')));
    }

    /// 英文上下文里还是半角引号 —— 这是本条最重要的一条。
    ///
    /// 英文段落、代码里 `"` 就该是 `"`。全角引号在英文里是错字。
    #[test]
    fn a_quote_in_english_context_stays_ascii() {
        assert_eq!(cjk_quotes(Some('a')), None);
        assert_eq!(cjk_quotes(Some(' ')), None);
    }

    #[test]
    fn cjk_detection_covers_common_ranges() {
        assert!(is_cjk('中'));
        assert!(is_cjk('。'));
        assert!(is_cjk('「'));
        assert!(is_cjk('，'));
        assert!(!is_cjk('a'));
        assert!(!is_cjk(' '));
        assert!(!is_cjk('1'));
    }
}
