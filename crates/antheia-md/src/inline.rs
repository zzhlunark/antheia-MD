// 本文件移植自 Winc（https://github.com/DEEIX-AI/Winc，Apache-2.0 License），
// 原文件：crates/winc-preview/src/markdown.rs；按职责拆分，逻辑未改。

use super::*;

impl Hash for Inline {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.text.hash(state);
        self.runs.hash(state);
        self.links.hash(state);
        self.images.hash(state);
        self.align.hash(state);
        self.map.hash(state);
        self.ids.hash(state);
    }
}

impl Inline {
    /// 依次返回各样式段的字节范围和样式。
    pub fn runs(&self) -> impl Iterator<Item = (Range<usize>, Style)> + '_ {
        let mut start = 0;
        self.runs.iter().map(move |run| {
            let range = start..run.end;
            start = run.end;
            (range, run.style)
        })
    }

    /// 文字中第 `at` 个字节在原文中的位置（字节偏移，相对所在顶层块的起点）；没有对照时
    /// 为 `None`。
    pub fn source_of(&self, at: usize) -> Option<usize> {
        self.map.source(at).map(|s| s + self.source)
    }

    /// 返回文字中第 `at` 个字节在所在顶层块原文中的位置，见 [`SourceMap::char_source`]。
    pub fn char_source_of(&self, at: usize) -> Option<usize> {
        self.map.char_source(at).map(|s| s + self.source)
    }

    /// 是否没有可显示的内容（只有空白）。
    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    pub(crate) fn push(&mut self, text: &str, style: Style) {
        if text.is_empty() {
            return;
        }
        self.text.push_str(text);
        match self.runs.last_mut() {
            Some(last) if last.style == style => last.end = self.text.len(),
            _ => self.runs.push(Run {
                end: self.text.len(),
                style,
            }),
        }
    }

    /// 去掉开头的 `n` 个字节（提示块标记）。
    pub(crate) fn drop_prefix(&mut self, n: usize) {
        let n = n.min(self.text.len());
        if n == 0 {
            return;
        }
        self.map.replace(0..n, 0);
        let runs = self
            .runs()
            .filter_map(|(range, style)| (range.end > n).then_some(Run { end: range.end - n, style }))
            .collect();
        self.text = self.text[n..].to_owned();
        self.runs = runs;
    }

    /// 去掉开头和末尾的空白（HTML 里常见，分段处的换行和缩进）。
    pub(crate) fn trim(mut self) -> Inline {
        let start = self.text.len() - self.text.trim_start().len();
        let end = self.text.trim_end().len().max(start);
        if start == 0 && end == self.text.len() {
            return self;
        }
        let text = self.text[start..end].to_owned();
        self.map.replace(0..start, 0);
        let runs = self
            .runs()
            .filter_map(|(range, style)| {
                let (from, to) = (range.start.max(start), range.end.min(end));
                (from < to).then_some(Run {
                    end: to - start,
                    style,
                })
            })
            .collect();
        self.text = text;
        self.runs = runs;
        self
    }
}
