//! antheia-markdown 单元测试，按主题分文件；这里放增量对拍共用的 `same_doc` 与惰性边界语料。

use super::*;

/// 增量结果与全量结果是否一致（结构 + 行内）。
fn same_doc(a: &Doc, b: &Doc) -> bool {
    if a.blocks.len() != b.blocks.len() {
        return false;
    }
    for (x, y) in a.blocks.iter().zip(b.blocks.iter()) {
        if x.kind != y.kind || x.src != y.src {
            return false;
        }
        if x.inlines.len() != y.inlines.len() {
            return false;
        }
        for (i, j) in x.inlines.iter().zip(y.inlines.iter()) {
            if i.style != j.style || i.src != j.src {
                return false;
            }
        }
    }
    true
}

/// 上下文选得足够「坏」：覆盖跨行构造的开启、块边界的扰动、
/// 容器块的懒续行。只测段中的话，这份差分会全绿，等于没测。
///
/// 偏移一律用 [`at`] 从字符串里现算 —— CJK 是 3 字节/字，手写数字
/// 几乎必然落在字符中间。
const INERT_BASES: &[(&str, &str, usize, &str)] = &[
    // (源文本, 锚点子串, 第几个字符之后, 上下文名)
    ("普通的一段正文。\n\n后文。\n", "普通", 1, "段中"),
    ("普通的一段正文。\n\n后文。\n", "普通的一段正文", 1, "段尾"),
    ("普通的一段正文。\n\n后文。\n", "普通的一段正文。\n\n", 0, "行首"),
    ("一句话 *粗* 结尾。\n\n后文。\n", "一句话 *", 0, "跟星号后"),
    ("一句话 `代码 在这里。\n\n后文。\n", "一句话 ", 0, "未闭合反引号段"),
    ("一句话 **粗体 在这里。\n\n后文。\n", "一句话 ", 0, "未闭合星号段"),
    ("一句话 $公式 在这里。\n\n后文。\n", "一句话 ", 0, "未闭合公式段"),
    ("- 列表项内容\n  续行内容\n\n后文。\n", "- 列表", 0, "列表项中间"),
    ("> 引用内容\n> 续行内容\n\n后文。\n", "> 引用", 0, "引用中间"),
    ("一句话 [链接 在这里。\n\n后文。\n", "一句话 ", 0, "跟方括号后"),
];

/// 在 `s` 里第 `n` 个字符**之后**的字节偏移（保证落在字符边界上）。
fn at(s: &str, n: usize) -> usize {
    s.char_indices()
        .nth(n)
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(s.len())
}

/// **候选字符表。** 想改「哪些字符走增量」这条边界，先改这里再跑
/// [`every_candidate_character_matches_full_parse`] —— 它会逐个字符
/// 与全量解析对拍。靠猜某个字符「看起来会跨行」是不行的。
const INERT_CANDIDATES: &[&str] = &[
    "！", "？", "；", "：", "、", "。", "，", "“", "”", "‘", "’", "（", "）", "《", "》", "—", "…",
    "·", "「", "」", "『", "』", "～", "!", "?", ";", ":", "(", ")", "[", "]", "{", "}", "<", ">",
    "#", "*", "_", "`", "$", "\\", "|", "~", "-", "+", "=", "/", "&", "%", "^", "@", "\"", "'",
    ".", ",", "字",
];

mod blocks;
mod footnote;
mod front_matter;
mod highlight;
mod image;
mod incremental_parse;
mod inert_boundary;
mod math;
mod structure;
mod style_key;
mod toc;
