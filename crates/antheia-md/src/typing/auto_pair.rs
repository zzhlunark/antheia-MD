//! 自动配对与智能引号。
//!
//! ## 为什么单独一个模块
//!
//! 这两件事的判据都是「用户刚敲下的那一个字符 + 光标前后的上下文」，
//! 与文档结构无关，也和 gpui / 排版无关。放进 `editor.rs` 只会摊薄
//! 那份已经有七千行的文件；单独放这里能直接单测，不必起窗口。
//!
//! ## 与输入法的关系
//!
//! 中文标点分两类：
//!
//! - 成对的全角括号（`（）`、`「」`、`《》`、`【】`…）：微信输入法
//!   是直接上屏的，不走组字，所以 `replace_text_in_range` 拿到的
//!   就是单个字符 —— 能被这里的判据接住，照常配对。
//! - 有方向的引号（`“”`、`‘’`）：本身已带方向，敲一个就配一个。
//!
//! 组字中（拼音还没上屏）一律不处理 —— 那会把拼音拆碎。判据在调用方
//! （`Editor::replace_text_in_range`），这里只负责逻辑。
//!
//! ## 第一版的 bug
//!
//! 敲 `(` 出来 `))`。原因是 [`Pairing`] 只存了「右半边」，调用方要自己
//! 拼上用户敲的那个字符，而它把右半边插了两次。
//! 现在这里直接给出完整要插入的字符串，调用方不再需要拼。

/// 配对表：(左, 右, 完整插入串, 光标停在串内第几字节)。
///
/// ## 为什么用一张合并表
///
/// 第一版拆成了 `PAIRS`（配对的左符号）和 `INSERT_TABLE`（完整串）
/// 两张表，得靠 `find` 对齐 —— 加一种符号要改两处，漏改就静默出错
/// （正是 `))` 那个 bug 的同类风险）。合并成一张，加一行就是加一种。
///
/// ## 光标位置
///
/// 都在左右两半之间，所以恒等于左半边的字节长度。写死在表里而不是
/// 现算，是为了让「加一行」时不必再想一遍这个推导。
const PAIRS: &[(char, char, &str, usize)] = &[
    ('(', ')', "()", 1),
    ('[', ']', "[]", 1),
    ('{', '}', "{}", 1),
    ('`', '`', "``", 1),
    ('*', '*', "**", 1),
    ('_', '_', "__", 1),
    ('~', '~', "~~", 1),
    ('$', '$', "$$", 1),
    // ── 中文标点（微信输入法直接上屏，不走组字）──────────────
    ('（', '）', "（）", 3),
    ('「', '」', "「」", 3),
    ('『', '』', "『』", 3),
    ('《', '》', "《》", 3),
    ('〈', '〉', "〈〉", 3),
    ('【', '】', "【】", 3),
    ('〔', '〕', "〔〕", 3),
    ('〖', '〗', "〖〗", 3),
];

/// 全角引号：本身带方向，不需要看上下文判断左右。
///
/// 英文的 `"` / `'` 是不带方向的，要靠 [`smart_quote`] 猜；
/// 而 `“` 和 `”` 是两个不同的字符，用户敲哪个就是哪个。
/// 所以这类走配对表，只是表里不需要「猜左边还是右边」。
const CJK_QUOTES: &[(char, char, &str, usize)] = &[
    ('“', '”', "“”", 3),
    ('‘', '’', "‘’", 3),
];

/// 自动配对的结果。
///
/// 调用方只做两件事：把 `insert` 写进去，把光标设成 `起点 + caret`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pairing {
    /// 要插入的完整文本（左半边 + 右半边）。
    pub insert: &'static str,
    /// 光标应停在这个字符串里的哪个字节偏移（即左右两半之间）。
    pub caret: usize,
}

/// 用户敲下 `typed` 时，是否该补一个右边。
///
/// ## 不补的两种情况（都是实打实的观感问题）
///
/// 1. 选区非空：选了一段文字再打 `(` 时，期望是把选区包起来
///    （`abc` → `(abc)`），而不是把选区换成 `()`。包装由调用方处理，
///    这里只报「不配对」。
/// 2. 右边紧邻的正是那个右半边：用户已经手打了 `)`，或者在补全
///    的括号里继续输入/闭合强调（`*` 收尾）。再补一个就变成 `())`。
pub fn pairing(typed: char, next_char: Option<char>, has_selection: bool) -> Option<Pairing> {
    if has_selection {
        return None;
    }
    let (_, close, insert, caret) = PAIRS
        .iter()
        .chain(CJK_QUOTES.iter())
        .find(|(o, _, _, _)| *o == typed)
        .copied()?;
    // 右边已经是这个右半边：让它自然「越过」，不再插一个
    if next_char == Some(close) {
        return None;
    }
    Some(Pairing { insert, caret })
}

/// 敲下成对的强调符号（`*` `_` `~` `$`）或反引号时该怎么处理。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Run {
    /// 在一对空的符号中间再加一层：`*|*` → `**|**`。
    Deepen(&'static str),
    /// 越过右边已有的那个符号。
    Skip,
    /// 只插入这一个字符，不补右边。
    Plain,
    /// 去掉右边那一串，只留左边：整行只有 `**|**` 时再敲 `*`，得到分隔线 `***|`。
    Collapse,
}

/// `before`、`after` 是光标同一行左右两边的文字。返回 `None` 时照普通配对处理。
///
/// 左边紧挨着的符号串前面是正文时，这一串是收尾：右边有就越过，没有就原样插入，
/// 不会在 `**ab**` 后面再补一对。
pub fn marker_run(typed: char, before: &str, after: &str) -> Option<Run> {
    const DEEPEN: &[(char, &str)] = &[('*', "**"), ('_', "__"), ('~', "~~"), ('$', "$$")];
    let left = before.chars().rev().take_while(|&c| c == typed).count();
    let right = after.chars().take_while(|&c| c == typed).count();
    if typed == '`' {
        // 连着敲反引号是在写围栏或多反引号代码，不再补。
        return (left > 0 && right == 0).then_some(Run::Plain);
    }
    let &(_, insert) = DEEPEN.iter().find(|(c, _)| *c == typed)?;
    if left == 0 {
        return None;
    }
    let rest = &before[..before.len() - left * typed.len_utf8()];
    let opening = rest.chars().next_back().is_none_or(|c| c.is_whitespace() || "([{\"'“‘（【《「『".contains(c));
    if !opening {
        return Some(if right > 0 { Run::Skip } else { Run::Plain });
    }
    if right != left {
        return Some(if right > 0 { Run::Skip } else { Run::Plain });
    }
    let alone = rest.trim().is_empty() && after[right * typed.len_utf8()..].trim().is_empty();
    if left + 1 >= 3 && matches!(typed, '*' | '_') && alone {
        return Some(Run::Collapse);
    }
    Some(Run::Deepen(insert))
}

/// 用户敲下的字符是不是一个右半边，且光标右边正好也是它。
///
/// ## 为什么需要这个
///
/// 这是 `(x))` 那个 bug 的另一半。配对逻辑只处理「敲左半边」；
/// 敲右半边时会走普通插入，于是在已经存在的 `)` 前面又插一个，
/// 结果就是 `(x))`。
///
/// 正确的行为是越过：光标在 `)` 左边时敲 `)`，应当直接跳过它
/// （因为那个 `)` 本来就是补全时替用户插入的，用户现在是在确认闭合）。
///
/// 注意只看右半边：敲 `(` 时右边就算有 `)`，也不该越过 ——
/// 用户是想在 `)` 前面插入一个左括号。所以这里返回 `true` 的
/// 前提是「敲的字符本身就是某个配对的右半边」。
pub fn should_skip_closing(typed: char, next_char: Option<char>) -> bool {
    let Some(next) = next_char else { return false };
    // 敲的必须是右半边，且与右边那个字符相同
    typed == next
        && PAIRS
            .iter()
            .chain(CJK_QUOTES.iter())
            .any(|(_, close, _, _)| *close == typed)
}

/// 智能引号：把直引号换成弯引号。
///
/// ## 判定规则
///
/// 只看前一个字符（`prev`）：
/// - 前一个是空白、`(`、`[`、`{` 或行首（`None`）→ 左引号
/// - 否则 → 右引号
///
/// 这是 Typora / Word 的通用启发式。缺点存在（英文里 `'90s` 会被判成
/// 右引号，那是对的；但 `rock 'n' roll` 里第一个 `'` 会变成右引号），
/// 不过这些是少数情况，而它带来的收益更大。
///
/// ## 全角引号不走这里
///
/// `“`/`”` 本身就是不同字符、自带方向，由 [`pairing`] 直接配对。
/// 只有半角的 `"` / `'` 才需要猜。
///
/// ## 必须跳过的地方
///
/// 代码块 / 行内代码 / front matter 里不能替换 —— 那里的引号是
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
    fn opening_bracket_inserts_a_complete_pair() {
        // 这是第一版那个 bug 的回归测试：`(` 必须得到 `()`，
        // 不是 `))`、不是 `(()`。光标停在两半之间。
        for (typed, want) in [
            ('(', "()"),
            ('[', "[]"),
            ('{', "{}"),
            ('`', "``"),
            ('*', "**"),
        ] {
            let p = pairing(typed, None, false).unwrap_or_else(|| panic!("{typed} 应当配对"));
            assert_eq!(p.insert, want, "敲 {typed} 应当插入 {want:?}");
            assert_eq!(p.caret, 1, "光标必须停在两半之间");
            assert_eq!(
                &p.insert[..p.caret],
                &typed.to_string(),
                "光标左边必须正好是用户敲的那个字符"
            );
        }
    }

    #[test]
    fn second_star_between_a_pair_makes_bold() {
        assert_eq!(marker_run('*', "*", "*"), Some(Run::Deepen("**")));
        assert_eq!(marker_run('*', "a", "*"), None);
        assert_eq!(marker_run('*', "**ab*", "*"), Some(Run::Skip), "收尾时越过，不再加一层");
        assert_eq!(marker_run('~', "~~ab~", "~"), Some(Run::Skip));
        assert_eq!(marker_run('*', "ab*", ""), Some(Run::Plain));
        assert_eq!(marker_run('*', "**", "**"), Some(Run::Collapse), "整行 *** 是分隔线");
        assert_eq!(marker_run('*', "x **", "**"), Some(Run::Deepen("**")));
        assert_eq!(marker_run('`', "``", ""), Some(Run::Plain));
    }

    #[test]
    fn cjk_brackets_are_supported() {
        // 用户明确要求「自动补全不支持中文」——这里盯住全角括号。
        for (typed, want, caret) in [
            ('（', "（）", 3),
            ('「', "「」", 3),
            ('『', "『』", 3),
            ('《', "《》", 3),
            ('【', "【】", 3),
            ('〔', "〔〕", 3),
            ('〖', "〖〗", 3),
            ('〈', "〈〉", 3),
        ] {
            let p = pairing(typed, None, false).unwrap_or_else(|| panic!("{typed} 应当配对"));
            assert_eq!(p.insert, want, "敲 {typed} 应当插入 {want:?}");
            assert_eq!(p.caret, caret, "全角字符 3 字节，光标应在 3");
            assert_eq!(&p.insert[..p.caret], &typed.to_string());
        }
    }

    #[test]
    fn cjk_quotes_pair_without_looking_at_context() {
        // 全角引号自带方向，前面是汉字也要正常开引号
        let p = pairing('“', Some('他'), false).expect("“ 应当配对");
        assert_eq!(p.insert, "“”");
        assert_eq!(p.caret, 3);
        let p = pairing('‘', Some('他'), false).expect("‘ 应当配对");
        assert_eq!(p.insert, "‘’");
    }

    #[test]
    fn cjk_close_bracket_does_not_pair() {
        // 敲右半边不该再补一个 —— 否则 `））`
        assert_eq!(pairing('）', None, false), None);
        assert_eq!(pairing('」', None, false), None);
        assert_eq!(pairing('”', None, false), None);
    }

    #[test]
    fn symmetric_markers_pair_only_when_not_already_closed() {
        let p = pairing('*', None, false).expect("星号应当配对");
        assert_eq!(p.insert, "**");
        // 右边已经是 `*`：说明要闭合强调，不再插
        assert_eq!(pairing('*', Some('*'), false), None);
        assert_eq!(pairing('`', Some('`'), false), None);
    }

    #[test]
    fn no_pairing_when_next_char_is_the_closer() {
        // 已经手打了 `)`，再打 `(` 不该补 —— 否则 `())`。
        // 等等：这时用户敲的是 `(`，右边是 `)`，说明他想在 `)` 前面
        // 插一个 `(`——那 应该 补一个 `)` 吗？不。他会得到 `()()`。
        // 所以这里不补，让 `(` 直接落进 `)` 前面。
        assert_eq!(pairing('(', Some(')'), false), None);
        assert_eq!(pairing('（', Some('）'), false), None);
        assert_eq!(pairing('「', Some('」'), false), None);
    }

    #[test]
    fn no_pairing_when_selection_is_non_empty() {
        // 选了一段文字再打 `(`：应当由调用方包起来，而不是换成 `()`
        assert_eq!(pairing('(', None, true), None);
        assert_eq!(pairing('（', None, true), None);
    }

    #[test]
    fn no_pairing_for_unrelated_characters() {
        assert_eq!(pairing('a', None, false), None);
        assert_eq!(pairing(')', None, false), None);
        assert_eq!(pairing('，', None, false), None, "中文逗号不配对");
        assert_eq!(pairing('。', None, false), None, "中文句号不配对");
    }

    #[test]
    fn table_entries_are_internally_consistent() {
        // 防止以后加一行时把光标位置写错：左半边必须恰好是
        // `insert` 的前 `caret` 字节，且 `insert` 以左半开头、右半结尾。
        for &(open, close, insert, caret) in PAIRS.iter().chain(CJK_QUOTES.iter()) {
            assert!(insert.starts_with(open), "{open} 的插入串必须以它开头");
            assert!(insert.ends_with(close), "{open} 的插入串必须以 {close} 结尾");
            assert_eq!(
                caret,
                open.len_utf8(),
                "{open} 的光标位置应等于左半边字节长度"
            );
            assert_eq!(insert.len(), caret + close.len_utf8());
        }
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

    // ── 越过右半边 ────────────────────────────────────────
    //
    // 这是 `(x))` 那个 bug 的回归测试。用户报告「敲 ( 出 ))」，
    // 根因是敲右半边时走普通插入，在已有的 `)` 前面又插了一个。

    #[test]
    fn typing_a_closer_over_the_same_char_skips_it() {
        // 补全给出 `()`，光标在中间；用户敲 `)` 确认闭合 → 应当越过
        for (typed, next) in [
            (')', ')'),
            (']', ']'),
            ('}', '}'),
            ('`', '`'),
            ('*', '*'),
            ('）', '）'),
            ('」', '」'),
            ('》', '》'),
            ('】', '】'),
            ('”', '”'),
        ] {
            assert!(
                should_skip_closing(typed, Some(next)),
                "敲 {typed} 且右边是 {next} 时应当越过",
            );
        }
    }

    #[test]
    fn typing_a_closer_without_a_closer_ahead_does_not_skip() {
        // 右边不是同一个字符：正常插入
        assert!(!should_skip_closing(')', None), "右边没东西，正常插入");
        assert!(!should_skip_closing(')', Some('a')));
        assert!(!should_skip_closing(')', Some(']')), "右边是别的右半边，不越过");
        assert!(!should_skip_closing('）', Some('a')));
    }

    #[test]
    fn typing_an_opener_never_skips() {
        // 敲 `(` 时右边就算也是 `(`，也不该「越过」—— 用户是想插入
        assert!(!should_skip_closing('(', Some('(')));
        assert!(!should_skip_closing('(', Some(')')));
        assert!(!should_skip_closing('（', Some('）')));
    }

    #[test]
    fn ordinary_characters_never_skip() {
        // `a` 不是任何配对的右半边
        assert!(!should_skip_closing('a', Some('a')));
        assert!(!should_skip_closing('，', Some('，')));
    }

    #[test]
    fn the_full_pairing_cycle_never_duplicates() {
        // 模拟完整一轮：敲左半边 → 敲右半边。最终必须恰好是一对。
        for &(open, close, _, _) in PAIRS.iter() {
            // 步骤 1：敲左半边 → 得到 open+close，光标在中间
            let p = pairing(open, None, false).expect("左半边应当配对");
            assert_eq!(p.insert, format!("{open}{close}"));

            // 步骤 2：此时光标右边就是 close，再敲一次 close
            let typed_close = close;
            assert!(
                should_skip_closing(typed_close, Some(close)),
                "{open}{close} 之后再敲 {close} 应当越过而不是再插一个",
            );
            // 而且它绝不能被当成「配对」（close 不在左半边表里）
            assert_eq!(
                pairing(typed_close, Some(close), false),
                None,
                "{close} 不该触发配对"
            );
        }
    }
}
