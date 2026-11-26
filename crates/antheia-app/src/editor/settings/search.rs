//! 设置搜索：跨全部分类按标题 / 提示 / 关键词过滤，并给出标题与提示里
//! 命中文字的**字节区间**（供 `StyledText` 高亮）。
//!
//! 大小写不敏感：逐字符比较 `to_lowercase` 的首个字符，所以区间永远落在
//! 原文的字符边界上（不会因为某些字符小写后变长而错位）。不做拼音。

use std::ops::Range;

use super::registry::{Control, Setting, all};

/// 一条命中：全表下标 + 标题、提示里要高亮的区间。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub index: usize,
    pub title: Vec<Range<usize>>,
    pub hint: Vec<Range<usize>>,
}

fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// `needle` 在 `hay` 里每一处（不重叠）出现的字节区间。`needle` 不能为空。
pub fn find_ranges(hay: &str, needle: &str) -> Vec<Range<usize>> {
    let pat: Vec<char> = needle.chars().map(fold).collect();
    let chars: Vec<(usize, char)> = hay.char_indices().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + pat.len() <= chars.len() {
        if chars[i..i + pat.len()]
            .iter()
            .zip(&pat)
            .all(|(&(_, c), &p)| fold(c) == p)
        {
            let start = chars[i].0;
            let end = chars.get(i + pat.len()).map_or(hay.len(), |&(b, _)| b);
            out.push(start..end);
            i += pat.len();
        } else {
            i += 1;
        }
    }
    out
}

fn contains(hay: &str, needle: &str) -> bool {
    !find_ranges(hay, needle).is_empty()
}

/// 一项是否命中：标题、提示、关键词，快捷键项还有键位本身（搜 `ctrl+s`）。
fn matches(s: &Setting, q: &str) -> bool {
    contains(s.title, q)
        || contains(s.hint, q)
        || contains(s.keywords, q)
        || matches!(s.control, Control::Keys(k) if contains(k, q))
}

/// 过滤。顺序 = 清单顺序（已按分类排好），所以结果天然按分类分组。
/// 查询去掉首尾空白后为空时返回空表 —— 调用方此时显示当前分类。
pub fn search(query: &str) -> Vec<Hit> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    all()
        .iter()
        .enumerate()
        .filter(|(_, s)| matches(s, q))
        .map(|(index, s)| Hit {
            index,
            title: find_ranges(s.title, q),
            hint: find_ranges(s.hint, q),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::settings::registry::Category;

    #[test]
    fn ranges_are_case_insensitive_byte_ranges() {
        assert_eq!(find_ranges("Debug.LOG debug", "debug"), vec![0..5, 10..15]);
        // 中文：字节区间落在字符边界上
        let t = "自动配对括号";
        let r = find_ranges(t, "配对");
        assert_eq!(r, vec![6..12]);
        assert_eq!(&t[r[0].clone()], "配对");
        assert!(find_ranges("abc", "abcd").is_empty());
    }

    #[test]
    fn search_spans_categories_and_highlights_what_matched() {
        // 标题命中，带高亮区间
        let hits = search("模式");
        let titles: Vec<&str> = hits.iter().map(|h| all()[h.index].title).collect();
        assert!(
            titles.contains(&"打字机模式") && titles.contains(&"专注模式"),
            "{titles:?}"
        );
        let h = hits
            .iter()
            .find(|h| all()[h.index].id == "typewriter")
            .unwrap();
        assert_eq!(h.title, vec![9..15]);

        // 关键词命中（英文别名、不区分大小写），不在可见文字里就没有高亮区间
        let hits = search("TYPEWRITER");
        assert_eq!(hits.len(), 1);
        assert!(hits[0].title.is_empty() && hits[0].hint.is_empty());

        // 跨分类：结果按分类顺序分组
        let hits = search("pdf");
        let cats: Vec<Category> = hits.iter().map(|h| all()[h.index].category).collect();
        assert!(cats.windows(2).all(|w| w[0] <= w[1]));
        assert!(cats.contains(&Category::Files) && cats.contains(&Category::Shortcuts));

        // 键位本身可搜
        assert!(
            search("ctrl+s")
                .iter()
                .any(|h| all()[h.index].title == "保存")
        );
        assert!(search("  ").is_empty());
        assert!(search("没有这种设置").is_empty());
    }
}
