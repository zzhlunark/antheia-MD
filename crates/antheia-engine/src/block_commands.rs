//! 标题、链接、围栏与段落前缀命令。

use std::ops::Range;

use antheia_text::Selection;

use crate::Engine;

impl Engine {
    /// 把当前行改为 `level` 级标题（0 为正文）。
    pub fn set_heading(&mut self, level: u8) {
        let b = self.buffer();
        let line = b.line_range(b.line_of(b.selection().head));
        let text = b.slice(line.clone()).into_owned();
        let body = text.trim_start_matches('#').trim_start();
        let prefix = if level == 0 {
            String::new()
        } else {
            format!("{} ", "#".repeat(level as usize))
        };
        let caret = line.start + prefix.len() + body.len();
        self.set_selection(Selection::new(line.start, line.end));
        self.insert_text(&format!("{prefix}{body}"));
        self.set_selection(Selection::caret(caret));
    }

    /// 把 `range` 换成链接 `[text](url)`，光标放在链接之后。
    pub fn insert_link(&mut self, range: Range<usize>, text: &str, url: &str) {
        let len = self.buffer().len();
        let range = range.start.min(len)..range.end.min(len);
        let link = format!("[{text}]({url})");
        let caret = range.start + link.len();
        self.set_selection(Selection::new(range.start, range.end));
        self.insert_text(&link);
        self.set_selection(Selection::caret(caret));
    }

    /// 另起一段插入一对围栏（代码块、公式块），光标放在中间。选区作为内容。
    pub fn insert_block(&mut self, open: &str, close: &str) {
        let b = self.buffer();
        let sel = b.selection();
        let inner = b.slice(sel.range()).into_owned();
        let line = b.line_range(b.line_of(sel.start()));
        let at_line_start = sel.start() == line.start;
        let lead = if at_line_start { "" } else { "\n\n" };
        let text = format!("{lead}{open}{inner}{close}\n");
        let caret = sel.start() + lead.len() + open.len() + inner.len();
        self.insert_text(&text);
        self.set_selection(Selection::caret(caret));
    }

    /// 给选区覆盖的每一行加上 `prefix`；都已有时去掉（引用、列表、任务）。
    pub fn toggle_line_prefix(&mut self, prefix: &str) {
        let b = self.buffer();
        let sel = b.selection();
        let (l0, l1) = (b.line_of(sel.start()), b.line_of(sel.end()));
        let range = b.line_range(l0).start..b.line_range(l1).end;
        let lines: Vec<String> = (l0..=l1)
            .map(|l| b.slice(b.line_range(l)).into_owned())
            .collect();
        let strip = |l: &str| -> Option<String> {
            let body = l.trim_start();
            let indent = &l[..l.len() - body.len()];
            for p in ["- [ ] ", "- [x] ", "> ", "- ", "* ", "+ "] {
                if let Some(rest) = body.strip_prefix(p) {
                    return Some(format!("{indent}{rest}"));
                }
            }
            let digits = body.bytes().take_while(u8::is_ascii_digit).count();
            if digits > 0 && body[digits..].starts_with(". ") {
                return Some(format!("{indent}{}", &body[digits + 2..]));
            }
            None
        };
        let all_have = lines.iter().all(|l| {
            l.trim_start().starts_with(prefix.trim_end())
                || prefix == "1. "
                    && l.trim_start()
                        .split_once(". ")
                        .is_some_and(|(n, _)| n.parse::<u32>().is_ok())
        });
        let out: Vec<String> = lines
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let base = strip(l).unwrap_or_else(|| l.clone());
                if all_have {
                    base
                } else {
                    let body = base.trim_start();
                    let indent = &base[..base.len() - body.len()];
                    let p = if prefix == "1. " {
                        format!("{}. ", i + 1)
                    } else {
                        prefix.to_string()
                    };
                    format!("{indent}{p}{body}")
                }
            })
            .collect();
        let text = out.join("\n");
        let end = range.start + text.len();
        self.set_selection(Selection::new(range.start, range.end));
        self.insert_text(&text);
        self.set_selection(Selection::caret(end));
    }
}
