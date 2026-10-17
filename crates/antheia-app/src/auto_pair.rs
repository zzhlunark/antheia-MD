//! 自动配对与智能引号。
//!
//! ## 为什么单独一个模块
//!
//! 这两件事的判据都是「用户刚敲下的那一个字符 + 光标前后的上下文」，
//! 与文档结构无关，也和 gpui / 排版无关。放进 `editor.rs` 只会摊薄
//! 那份已经有七千行的文件；单独放这里能**直接单测**，不必起窗口。
//!
//! ## 与输入法的关系
//!
//! 只有**单个 ASCII 字符**、且**不在组字中**时才处理。
//! 中文标点（`，。；：`）走输入法，不该触发配对 —— 用户打 `（` 时
//! 输入法自己就会给出全角括号，我们再补一个就是双份。
//! 判据在调用方（`Editor::replace_text_in_range`），这里只负责逻辑。

/// 需要成对插入的符号：敲下左边那个，自动补右边。
///
/// 刻意**不包含引号** —— 引号有左右之分，由 [`quoted`] 单独处理。
const PAIRS: &[(char, char)] = &[
    ('(', ')'),
    ('[', ']'),
    ('{', '}'),
    ('`', '`'),
    ('*', '*'),
    ('_', '_'),
    ('~', '~'),
    ('$', '$'),
];

/// 自动配对的结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pairing {
    /// 真正要插入的文本
    pub insert: char,
    /// 光标要相对插入点后移多少（字节）。0 表示不补偿。
    ///
    /// 插入 `(` 得到 `()`，光标停在这 1 个字节之后 —— 也就是括号中间。
    pub caret_back: usize,
}

/// 用户敲下 `typed` 时，是否该补一个右半边。
///
/// ## 不补的三种情况（都是实打实的观感问题）
///
/// 1. **选区非空**：选了一段文字再打 `(` 时，期望是把选区**包起来**
///    （`abc` → `(abc)`），而不是把选区换成 `()`。包装由调用方处理，
///    这里只报「不配对」。
/// 2. **右边紧邻的正是那个右半边**：用户已经手打了 `)`，或者在补全
///    的括号里继续输入。再补一个就变成 `())`。
/// 3. **同一个字符的右半边**：`*`、`` ` ``、`_`、`~`、`$` 这些是
///    对称的，右边紧邻时应当**跳过**而不是再插一个 —— 这是 Markdown
///    里最常用的「闭合强调」动作。
pub fn pairing(typed: char, next_char: Option<char>, has_selection: bool) -> Option<Pairing> {
    if has_selection {
        return None;
    }
    let &(open, close) = PAIRS.iter().find(|(o, _)| *o == typed)?;
    // 右边已经是这个右半边：让它自然「越过」，不再插一个
    if next_char == Some(close) {
        return None;
    }
    Some(Pairing {
        insert: close,
        caret_back: close.len_utf8(),
    })
}

/// 智能引号：把直引号换成弯引号。
///
/// ## 判定规则
///
/// 只看**前一个字符**（`prev`）：
/// - 前一个是空白、`(`、`[`、`{` 或行首（`None`）→ 左引号
/// - 否则 → 右引号
///
/// 这是 Typora / Word 的通用启发式。缺点存在（英文里 `'90s` 会被判成
/// 右引号，那是对的；但 `rock 'n' roll` 里第一个 `'` 会变成右引号），
/// 不过这些是少数情况，而它带来的收益更大。
///
/// ## 必须跳过的地方
///
/// 代码块 / 行内代码 / front matter 里**不能**替换 —— 那里的引号是
/// 字面量，改了源码就错了。由调用方判断。
pub fn smart_quote(typed: char, prev_char: Option<char>) -> Option<char> {
    let left_context = match prev_char {
        None => true,
        Some(c) => c.is_whitespace() || matches!(c, '(' | '[' | '{' | '-' | '\u{2014}' | '"'),
    };
    match typed {
        '"' => Some(if left_context { '\u{201C}' } else { '\u{201D}' }),
        '\'' => Some(if left_context { '\u{2018}' } else { '\u{2019}' }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_bracket_inserts_its_pair() {
        for (o, c) in [('(', ')'), ('[', ']'), ('{', '}')] {
            let p = pairing(o, None, false).unwrap_or_else(|| panic!("{o} 应当配对"));
            assert_eq!(p.insert, c);
            assert_eq!(p.caret_back, c.len_utf8(), "光标要停在括号中间");
        }
    }

    #[test]
    fn symmetric_markers_pair_only_when_not_already_closed() {
        let p = pairing('*', None, false).expect("星号应当配对");
        assert_eq!(p.insert, '*');
        // 右边已经是 `*`：说明要闭合强调，不再插
        assert_eq!(pairing('*', Some('*'), false), None);
        assert_eq!(pairing('`', Some('`'), false), None);
    }

    #[test]
    fn no_pairing_when_selection_is_non_empty() {
        // 选了一段文字再打 `(`：应当由调用方包起来，而不是换成 `()`
        assert_eq!(pairing('(', None, true), None);
    }

    #[test]
    fn no_pairing_for_unrelated_characters() {
        assert_eq!(pairing('a', None, false), None);
        assert_eq!(pairing(')', None, false), None);
        assert_eq!(pairing('，', None, false), None, "全角标点不配对");
    }

    #[test]
    fn smart_quotes_open_at_line_start_and_after_space() {
        assert_eq!(smart_quote('"', None), Some('\u{201C}'));
        assert_eq!(smart_quote('"', Some(' ')), Some('\u{201C}'));
        assert_eq!(smart_quote('"', Some('(')), Some('\u{201C}'));
        assert_eq!(smart_quote('\'', None), Some('\u{2018}'));
    }

    #[test]
    fn smart_quotes_close_after_text() {
        assert_eq!(smart_quote('"', Some('a')), Some('\u{201D}'));
        assert_eq!(smart_quote('"', Some('。')), Some('\u{201D}'), "中文句号后也是右引号");
        assert_eq!(smart_quote('\'', Some('s')), Some('\u{2019}'));
    }

    #[test]
    fn smart_quote_leaves_other_chars_alone() {
        assert_eq!(smart_quote('a', Some('b')), None);
        assert_eq!(smart_quote('“', None), None, "已经是弯引号就不再处理");
    }
}
