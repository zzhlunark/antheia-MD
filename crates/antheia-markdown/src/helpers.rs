//! 解析辅助：目录行判定、`==高亮==` 标注、定界符修剪、脚注 id、代码语言名与标题级别。

use super::*;

/// 给一组行内片段标上 `==文字==` 的高亮。
///
/// ## 定界符怎么处理
///
/// pulldown 给的行内片段，其 `src` 区间**含**定界符（`Event::Code` 的区间
/// 是 `` `x` `` 整个）。所以 `==` 的两个定界符也会出现在片段的原文里。
///
/// 处理方式与 `trim_delims` **故意不同**：这里**不裁剪已有区间**，而是
/// 往 `mark` 里塞两个「隐藏区间」，让布局层在显示时跳过这两个字节。
/// 裁剪会把相邻片段的边界搞得对不上源码，光标定位也要跟着改，代价太大。
///
/// ## 输入输出
///
/// 输入输出都是同一组片段（顺序、区间、`src` 全部不变），只有
/// `style.highlight` 和新增的隐藏区间不同。返回的片段数**只会不变或更多**，
/// 不会丢失任何字节 —— 这也是防丢数据的一条底线。
/// 一段文字是不是 `[toc]` 目录标记。
///
/// 判定刻意严格：整段（去掉前后空白后）**只有** `[toc]` 这几个字符，
/// 大小写不敏感。
///
/// 为什么严格：`[toc]` 也可能是普通文本（比如一行在讲 toc 是什么意思）。
/// 多一个字就不认 —— 宁可漏判，也不能把用户的说明文字变成目录。
pub fn is_toc_line(text: &str) -> bool {
    text.trim().eq_ignore_ascii_case("[toc]")
}

pub(crate) fn mark_highlights(spans: &[InlineSpan], src: &str) -> Vec<InlineSpan> {
    // 软换行会把同一段落切成多个 span。选区套上的一对 `==` 可能正好
    // 落在这两个 span 的两端，先按软换行联合识别，再按原 span 边界拆回，
    // 这样布局仍然能逐行读取同一套源码区间。
    if spans.iter().any(|s| {
        src.get(s.src.clone())
            .is_some_and(|text| text.contains('='))
    }) {
        let mut out = Vec::with_capacity(spans.len());
        let mut start = 0;
        while start < spans.len() {
            let mut end = start + 1;
            while end < spans.len()
                && spans[end - 1].style == spans[end].style
                && !spans[end].style.code
                && !spans[end].style.math
                && src
                    .get(spans[end - 1].src.end..spans[end].src.start)
                    .is_some_and(|gap| gap == "\n")
            {
                end += 1;
            }

            if end == start + 1 {
                out.extend(mark_highlights_local(&spans[start..end], src));
            } else {
                let joined = InlineSpan {
                    src: spans[start].src.start..spans[end - 1].src.end,
                    style: spans[start].style,
                };
                for marked in mark_highlights_local(std::slice::from_ref(&joined), src) {
                    for original in &spans[start..end] {
                        let from = marked.src.start.max(original.src.start);
                        let to = marked.src.end.min(original.src.end);
                        if from < to {
                            out.push(InlineSpan {
                                src: from..to,
                                style: marked.style,
                            });
                        }
                    }
                }
            }
            start = end;
        }
        return out;
    }
    spans.to_vec()
}

pub(crate) fn mark_highlights_local(spans: &[InlineSpan], src: &str) -> Vec<InlineSpan> {
    // 快速路径：整组片段连一个 `=` 都没有，直接返回原样。
    // 这一条把绝大多数段落的开销降到零。
    if !spans.iter().any(|s| {
        src.get(s.src.clone())
            .is_some_and(|t| t.contains('='))
    }) {
        return spans.to_vec();
    }

    let mut out: Vec<InlineSpan> = Vec::with_capacity(spans.len());
    for span in spans {
        let Some(text) = src.get(span.src.clone()) else {
            out.push(span.clone());
            continue;
        };
        // 行内代码里的 `==` **不算**高亮：`a == b` 在代码里就是相等判断。
        if span.style.code || span.style.math {
            out.push(span.clone());
            continue;
        }
        // 两两配对：`==` 开、下一个 `==` 闭。非贪婪。
        //
        // ⚠️ **下标全部用相对 `span` 起点的偏移量**，最后再一次性加
        // `span.src.start`。早先这里相对量和绝对量混用（`last_emit` 存的是
        // 绝对偏移，`i` 是相对偏移），于是闭合定界符被算到区间外面被丢掉，
        // 「a ==重点== b」拼出来是「a ==重点 b」。混用下标是最难查的一类
        // bug，因为大部分情况下两者数值接近、看起来是对的。
        let bytes = text.as_bytes();
        // 结果按「是否高亮交替」收集，最后统一转成绝对区间
        let mut pieces: Vec<(std::ops::Range<usize>, bool)> = Vec::new();
        let mut cursor = 0usize;
        let mut i = 0usize;
        while i + 1 < bytes.len() {
            if bytes[i] != b'=' || bytes[i + 1] != b'=' {
                i += 1;
                continue;
            }
            // 找闭合的 `==`：必须非空，否则 `====` 这种会被吃穿
            let mut j = i + 2;
            while j + 1 < bytes.len() && !(bytes[j] == b'=' && bytes[j + 1] == b'=') {
                j += 1;
            }
            if j + 1 >= bytes.len() {
                // 没有闭合 → 这个 `==` 是普通文字，等用户继续输入
                i += 2;
                continue;
            }
            // 闭合与开启不能紧贴（`====` 内容是空的，不成立）
            if j == i + 2 {
                // 跳过这两个字节当普通文本
                i += 2;
                continue;
            }
            // 闭合的 `==` 后面**不能再紧跟 `=`**：`===x===` 里的 `===` 是
            // 三个等号，闭合的那个 `==` 只吃掉两个、漏下一个 `=`，于是内容
            // 变成 `=x=` —— 少了一个字符。Typora 同样不把 `===x===` 当高亮，
            // 这里必须整段放过。
            if j + 2 < bytes.len() && bytes[j + 2] == b'=' {
                i += 2;
                continue;
            }
            // 开定界符之前的普通文本
            if i > cursor {
                pieces.push((cursor..i, false));
            }
            // 高亮内容
            pieces.push((i + 2..j, true));
            cursor = j + 2;
            i = cursor;
        }
        // 尾部剩余（含没有闭合的 `==`）
        if cursor < bytes.len() {
            pieces.push((cursor..bytes.len(), false));
        }

        for (rel, hl) in pieces {
            let abs = span.src.start + rel.start..span.src.start + rel.end;
            if abs.is_empty() {
                continue;
            }
            out.push(InlineSpan {
                src: abs,
                style: if hl {
                    InlineStyle {
                        highlight: true,
                        ..span.style
                    }
                } else {
                    span.style
                },
            });
        }
    }
    out
}

/// 从围栏 info 串里取出语言名。
///
/// 处理 `rust`、`rust,ignore`、`{.rust}`、`rust title=x` 四种写法。
/// 把区间两端同类定界符剥掉。
///
/// pulldown-cmark 的 `Event::Code` / `Event::InlineMath` 给的区间**含定界符**
/// （`` `x` `` → 整个三字节）。布局层要靠「紧贴内容的同类字符」识别标记，
/// 所以这里必须先把定界符摘干净。
pub(crate) fn trim_delims(src: &str, r: Range<usize>, delim: char) -> Range<usize> {
    let Some(text) = src.get(r.clone()) else {
        return r;
    };
    let lead = text.chars().take_while(|c| *c == delim).count();
    if lead == 0 {
        return r;
    }
    let trail = text.chars().rev().take_while(|c| *c == delim).count();
    let start = r.start + lead;
    let end = r.end.saturating_sub(trail);
    if start >= end {
        // 区间被剥空了（用户正在输入，比如只有 "`"）→ 交回原区间，
        // 宁可原样显示也不要把内容弄丢
        return r;
    }
    start..end
}

/// 脚注引用 `[^id]` 剥掉定界符后的区间（只剩 `id`）。
///
/// 返回 `None` 表示「剥完就空了 / 形态不对」，调用方应退回原区间 ——
/// 用户正在输入 `[^` 时就是这样，那时原样显示才符合直觉。
pub(crate) fn footnote_inner(src: &str, r: Range<usize>) -> Option<Range<usize>> {
    let text = src.get(r.clone())?;
    let rest = text.strip_prefix("[^")?;
    let end = rest.rfind(']')?;
    if end == 0 || end + 1 != rest.len() {
        return None;
    }
    Some(r.start + 2..r.start + 2 + end)
}

pub(crate) fn normalize_lang(info: &str) -> Option<String> {
    let s = info.trim();
    if s.is_empty() {
        return None;
    }
    // `{.rust}` / `{#id .cls}` 属性写法：花括号里第一个 `.` 之后的部分
    if s.starts_with('{') {
        let inner = s.trim_start_matches('{').trim_end_matches('}');
        let lang = inner
            .split_whitespace()
            .find_map(|t| t.strip_prefix('.'))
            .unwrap_or("");
        return if lang.is_empty() {
            None
        } else {
            Some(lang.to_string())
        };
    }
    // 只要第一个词：`rust,ignore` / `rust title="a.c"` 都取 rust
    let first = s.split_whitespace().next().unwrap_or("");
    let first = first.split(',').next().unwrap_or("");
    if first.is_empty() {
        None
    } else {
        Some(first.to_string())
    }
}

pub(crate) fn heading_level(l: HeadingLevel) -> u8 {
    match l {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}
