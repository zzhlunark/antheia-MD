use regex::{Regex, RegexBuilder};
use std::ops::Range;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
}

pub struct SearchQuery {
    pattern: Regex,
    regex: bool,
    whole_word: bool,
}

impl SearchQuery {
    pub fn new(query: &str, options: SearchOptions) -> Result<Self, regex::Error> {
        let pattern = if options.regex {
            query.to_string()
        } else {
            regex::escape(query)
        };
        // 正则 crate 的线性时间保证与大小限制适合交互输入，不允许回溯拖住 UI。
        let pattern = RegexBuilder::new(&pattern)
            .case_insensitive(!options.case_sensitive)
            .multi_line(true)
            .size_limit(2 * 1024 * 1024)
            .build()?;
        Ok(Self {
            pattern,
            regex: options.regex,
            whole_word: options.whole_word,
        })
    }

    pub fn matches(&self, text: &str) -> Vec<Range<usize>> {
        self.pattern
            .find_iter(text)
            .filter(|m| self.accepts(text, m.start(), m.end()))
            .map(|m| m.start()..m.end())
            .collect()
    }

    fn accepts(&self, text: &str, start: usize, end: usize) -> bool {
        if !self.whole_word {
            return true;
        }
        let word = |c: char| c.is_alphanumeric() || c == '_';
        !text[..start].chars().next_back().is_some_and(word)
            && !text[end..].chars().next().is_some_and(word)
    }

    pub fn replacements(&self, text: &str, replacement: &str) -> Vec<(Range<usize>, String)> {
        if !self.regex {
            return self
                .matches(text)
                .into_iter()
                .map(|r| (r, replacement.to_string()))
                .collect();
        }
        self.pattern
            .captures_iter(text)
            .filter_map(|caps| {
                let m = caps.get(0)?;
                if !self.accepts(text, m.start(), m.end()) {
                    return None;
                }
                let mut value = String::new();
                caps.expand(replacement, &mut value);
                Some((m.start()..m.end(), value))
            })
            .collect()
    }
}

pub fn next_match(matches: &[Range<usize>], offset: usize, backwards: bool) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    Some(if backwards {
        matches
            .partition_point(|r| r.start < offset)
            .checked_sub(1)
            .unwrap_or(matches.len() - 1)
    } else {
        let i = matches.partition_point(|r| r.start < offset);
        if i == matches.len() { 0 } else { i }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_offsets_case_and_words() {
        let q = SearchQuery::new(
            "hello",
            SearchOptions {
                whole_word: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(q.matches("\u{4e2d} Hello hello_ hello"), vec![4..9, 17..22]);
        assert!(
            SearchQuery::new(
                "[",
                SearchOptions {
                    regex: true,
                    ..Default::default()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn captures_and_zero_width_are_supported() {
        let q = SearchQuery::new(
            r"(a)(\d)",
            SearchOptions {
                regex: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            q.replacements("a1 a2", "$2$1"),
            vec![(0..2, "1a".into()), (3..5, "2a".into())]
        );
        let q = SearchQuery::new(
            "^",
            SearchOptions {
                regex: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(q.matches("a\nb"), vec![0..0, 2..2]);
        assert_eq!(next_match(&[0..1, 3..4], 4, false), Some(0));
        assert_eq!(next_match(&[0..1, 3..4], 0, true), Some(1));
    }
}
