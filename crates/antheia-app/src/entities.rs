//! HTML 实体的解码与再编码。
//!
//! ## 为什么需要
//!
//! pulldown-cmark 会把 `&amp;`、`&copy;`、`&#128512;` 当作文本原样吐出
//! （它只做转义、不做解码）。于是编辑器里显示的是 `&amp;` 而不是 `&` ——
//! 用户在 Word / 别处粘贴一段带实体的文本时，看到的是一堆 `&nbsp;`
//! 而不是空格，而想要「显示成 `&amp;`」的极端场景远少于前者。
//!
//! ## 只解码，不转义
//!
//! 解码是显示层的事：源码里 `&amp;` 四个字节必须继续存在（否则保存一次
//! 用户的内容就被改写）。所以这里只提供一个纯函数，由渲染层决定
//! 「用解码后的字符画」还是「用原文字节画」。
//!
//! ## 为什么不用第三方 crate
//!
//! 实体表是死的（HTML5 定了 2231 个），自己写 200 行就够，而引入一个
//! crate 会给这个已经 7 个 crate 的工程再加一条依赖链。常见的那几十个
//! 用一张静态表覆盖，其余走 `&#...;` 数字路径。

/// HTML5 命名实体的常用子集。
///
/// 完整表有 2231 项，这里覆盖日常写作会遇到的。查不到就走数字形式，
/// 所以漏一个不影响功能，只是那个字符显示成原文。
const NAMED: &[(&str, char)] = &[
    ("amp", '&'),
    ("lt", '<'),
    ("gt", '>'),
    ("quot", '"'),
    ("apos", '\''),
    ("nbsp", '\u{00A0}'),
    ("copy", '©'),
    ("reg", '®'),
    ("trade", '™'),
    ("hellip", '…'),
    ("mdash", '—'),
    ("ndash", '–'),
    ("lsquo", '\u{2018}'),
    ("rsquo", '\u{2019}'),
    ("ldquo", '\u{201C}'),
    ("rdquo", '\u{201D}'),
    ("laquo", '«'),
    ("raquo", '»'),
    ("bull", '•'),
    ("dagger", '†'),
    ("Dagger", '‡'),
    ("permil", '‰'),
    ("prime", '′'),
    ("Prime", '″'),
    ("lsaquo", '‹'),
    ("rsaquo", '›'),
    ("oline", '‾'),
    ("frasl", '⁄'),
    ("euro", '€'),
    ("pound", '£'),
    ("yen", '¥'),
    ("cent", '¢'),
    ("curren", '¤'),
    ("sect", '§'),
    ("para", '¶'),
    ("middot", '·'),
    ("deg", '°'),
    ("plusmn", '±'),
    ("times", '×'),
    ("divide", '÷'),
    ("frac12", '½'),
    ("frac14", '¼'),
    ("frac34", '¾'),
    ("sup2", '²'),
    ("sup3", '³'),
    ("sup1", '¹'),
    ("micro", 'µ'),
    ("alpha", 'α'),
    ("beta", 'β'),
    ("gamma", 'γ'),
    ("delta", 'δ'),
    ("epsilon", 'ε'),
    ("theta", 'θ'),
    ("lambda", 'λ'),
    ("mu", 'μ'),
    ("pi", 'π'),
    ("sigma", 'σ'),
    ("phi", 'φ'),
    ("omega", 'ω'),
    ("Alpha", 'Α'),
    ("Beta", 'Β'),
    ("Gamma", 'Γ'),
    ("Delta", 'Δ'),
    ("Omega", 'Ω'),
    ("Sigma", 'Σ'),
    ("infin", '∞'),
    ("ne", '≠'),
    ("le", '≤'),
    ("ge", '≥'),
    ("larr", '←'),
    ("rarr", '→'),
    ("uarr", '↑'),
    ("darr", '↓'),
    ("harr", '↔'),
    ("spades", '♠'),
    ("clubs", '♣'),
    ("hearts", '♥'),
    ("diams", '♦'),
    ("check", '✓'),
    ("cross", '✗'),
    ("star", '★'),
    ("starf", '☆'),
];

/// 解码字符串里的 HTML 实体。
///
/// - `&amp;` → `&`
/// - `&#38;` → `&`
/// - `&#x26;` → `&`
/// - 不认识的实体原样保留（`&foo;` 还是 `&foo;`）
/// - 没有 `&` 时返回 `None`，调用方可据此跳过分配
pub fn decode(text: &str) -> Option<String> {
    if !text.contains('&') {
        return None;
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    let mut changed = false;
    while i < bytes.len() {
        if bytes[i] != b'&' {
            // 直接找下一个 `&`，整段推入（比逐字节快得多）
            let next = text[i..].find('&').map(|k| i + k).unwrap_or(bytes.len());
            out.push_str(&text[i..next]);
            i = next;
            continue;
        }
        // `&` 之后必须是 `#数字` / `#x十六进制` / `名字`
        let rest = &text[i + 1..];
        let semi = rest.find(';');
        match semi {
            Some(k) if k >= 1 && k <= 12 => {
                let name = &rest[..k];
                if let Some(c) = lookup(name) {
                    out.push(c);
                    i += 1 + k + 1;
                    changed = true;
                    continue;
                }
                // 必须确认 `lookup` 真的失败才往下走，否则合法的
                // 实体会被当普通字符而又不推进 `i` → 死循环。
                // （下面的 `i += 1` 就是那个推进。）
            }
            _ => {}
        }
        // 认不出来：原样推一个 `&`，从下一个字符继续
        out.push('&');
        i += 1;
    }
    changed.then_some(out)
}

/// 查一个实体名（不含 `&` 与 `;`）。数字形式也在这里处理。
fn lookup(name: &str) -> Option<char> {
    if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
        let n = u32::from_str_radix(hex, 16).ok()?;
        return char::from_u32(n);
    }
    if let Some(dec) = name.strip_prefix('#') {
        let n: u32 = dec.parse().ok()?;
        return char::from_u32(n);
    }
    NAMED
        .iter()
        .find(|(k, _)| *k == name)
        .map(|(_, v)| *v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_named_entities() {
        assert_eq!(decode("&amp;").as_deref(), Some("&"));
        assert_eq!(decode("&copy;").as_deref(), Some("©"));
        assert_eq!(decode("a &lt; b").as_deref(), Some("a < b"));
        // 大小写敏感：`&AMP;` 不在表里，原样保留
        assert_eq!(decode("&AMP;").as_deref(), None);
    }

    #[test]
    fn decodes_numeric_forms() {
        assert_eq!(decode("&#38;").as_deref(), Some("&"));
        assert_eq!(decode("&#x26;").as_deref(), Some("&"));
        // 十进制与十六进制必须给同一个字符
        assert_eq!(decode("&#169;"), decode("&#xA9;"));
        assert_eq!(decode("&#169;").as_deref(), Some("©"));
    }

    #[test]
    fn unknown_entities_are_left_alone() {
        assert_eq!(decode("&foo;").as_deref(), None);
        assert_eq!(decode("x & ; y").as_deref(), None);
    }

    /// 没有 `&` 就不分配 —— 中文段落里绝大多数是不含实体的，
    /// 这条快路径省下的是每一帧的一次 String 构造。
    #[test]
    fn text_without_ampersand_is_untouched() {
        assert_eq!(decode("普通文本"), None);
        assert_eq!(decode(""), None);
    }

    #[test]
    fn multiple_entities_in_one_string() {
        assert_eq!(decode("&lt;a&gt; &amp; &copy;").as_deref(), Some("<a> & ©"));
    }

    /// `&amp;amp;` 只解一层（不是递归解码）。
    /// 递归解码会把用户故意写出来的 `&amp;` 显示成 `&`。
    #[test]
    fn decoding_is_not_recursive() {
        assert_eq!(decode("&amp;amp;").as_deref(), Some("&amp;"));
    }

    /// 半截实体不能吃掉后面的内容。
    #[test]
    fn truncated_entities_survive() {
        assert_eq!(decode("&amp").as_deref(), None);
        assert_eq!(decode("abc &amp; def").as_deref(), Some("abc & def"));
    }
}
