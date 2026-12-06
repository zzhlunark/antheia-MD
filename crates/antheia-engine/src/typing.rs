//! 键入辅助：自动配对（括号、引号、反引号）、跳过已有的右半边、选区包裹、删除空的一对，
//! 智能标点（`--` → `—`、`...` → `…`）。规则在 `antheia_md::typing`，这里落成事务。

use antheia_md::typing::auto_pair::{self, Run};
use antheia_md::typing::smart_punct;
use antheia_text::{Edit, EditKind, Selection, Transaction};

use crate::Engine;

/// 键入辅助开关（对应设置里的同名项）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Typing {
    /// 自动配对。
    pub auto_pair: bool,
    /// 智能标点。
    pub smart_punct: bool,
}

/// 选区包裹用的成对符号。
const WRAP: &[(char, char)] = &[('(', ')'), ('[', ']'), ('{', '}'), ('"', '"'), ('`', '`'), ('“', '”'), ('‘', '’'), ('《', '》'), ('（', '）'), ('【', '】')];

impl Engine {
    fn char_before(&self, at: usize) -> Option<char> {
        let start = at.saturating_sub(4);
        let start = self.buffer().floor_boundary(start);
        self.buffer().slice(start..at).chars().next_back()
    }

    fn char_after(&self, at: usize) -> Option<char> {
        let end = self.buffer().floor_boundary((at + 4).min(self.buffer().len()));
        self.buffer().slice(at..end).chars().next()
    }

    /// 键入 `text`：单个字符时按 `opts` 套用键入辅助，否则同 [`Engine::insert_text`]。
    pub fn type_text(&mut self, text: &str, opts: Typing) {
        if self.type_into_phantom(text).is_some() {
            return;
        }
        let mut chars = text.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else { return self.insert_text(text) };
        let sel = self.buffer().selection();
        // 格子里的 `|` 会把一格拆成两格，写成 `\|`。
        if c == '|' && self.live && self.table_at(sel.head).is_some() {
            return self.insert_text("\\|");
        }
        if matches!(c, ' ' | '\u{3000}')
            && sel.is_empty()
            && let Some(at) = self.space_outside(sel.head)
        {
            let tx = Transaction::single(Edit::insert(at, text)).with_selection(Selection::caret(at + text.len()));
            self.apply(tx, EditKind::Type);
            return;
        }
        let (at, next) = (sel.head, self.char_after(sel.end()));
        if opts.auto_pair {
            if !sel.is_empty()
                && let Some(&(_, close)) = WRAP.iter().find(|(o, _)| *o == c)
            {
                let r = sel.range();
                let inner = self.buffer().slice(r.clone()).into_owned();
                let tx = Transaction::single(Edit::replace(r.clone(), format!("{c}{inner}{close}")))
                    .with_selection(Selection::new(r.start + c.len_utf8(), r.start + c.len_utf8() + inner.len()));
                self.apply(tx, EditKind::Other);
                return;
            }
            if sel.is_empty()
                && let Some(run) = self.marker_run(c, at)
            {
                let (edit, caret) = match run {
                    Run::Deepen(pair) => (Edit::insert(at, pair), at + c.len_utf8()),
                    Run::Skip => return self.set_selection(Selection::caret(at + c.len_utf8())),
                    Run::Plain => (Edit::insert(at, c.to_string()), at + c.len_utf8()),
                    Run::Collapse => {
                        let line = self.buffer().line_range(self.buffer().line_of(at));
                        (Edit::replace(at..line.end, c.to_string()), at + c.len_utf8())
                    }
                };
                self.apply(Transaction::single(edit).with_selection(Selection::caret(caret)), EditKind::Type);
                return;
            }
            if sel.is_empty() && auto_pair::should_skip_closing(c, next) {
                self.set_selection(Selection::caret(at + c.len_utf8()));
                return;
            }
            if let Some(p) = auto_pair::pairing(c, next, !sel.is_empty())
                && !self.in_word_for_quote(c, at)
            {
                let tx = Transaction::single(Edit::insert(at, p.insert)).with_selection(Selection::caret(at + p.caret));
                self.apply(tx, EditKind::Type);
                return;
            }
        }
        if opts.smart_punct && sel.is_empty() {
            let line = self.buffer().line_range(self.buffer().line_of(at));
            let before = self.buffer().slice(line.start..at).into_owned();
            if let Some(r) = smart_punct::replacement(c, &before) {
                let from = before.char_indices().rev().nth(r.back - 1).map_or(at, |(i, _)| line.start + i);
                let with = r.with.to_string();
                let tx = Transaction::single(Edit::replace(from..at, with.clone())).with_selection(Selection::caret(from + with.len()));
                self.apply(tx, EditKind::Type);
                return;
            }
        }
        self.insert_text(text);
    }

    fn marker_run(&self, c: char, at: usize) -> Option<Run> {
        let line = self.buffer().line_range(self.buffer().line_of(at));
        let before = self.buffer().slice(line.start..at).into_owned();
        let after = self.buffer().slice(at..line.end).into_owned();
        auto_pair::marker_run(c, &before, after.trim_end_matches('\n'))
    }

    /// 光标贴着粗体、斜体、删除线、高亮的内侧边缘时，空格该落的位置（标记外面）；
    /// 落在里面会让标记失效。不在边缘时为 `None`。
    fn space_outside(&self, at: usize) -> Option<usize> {
        if self.source || !self.live || !self.live_leaf().is_some_and(|l| l.prose) {
            return None;
        }
        let line = self.buffer().line_range(self.buffer().line_of(at));
        let text = self.buffer().slice(line.clone()).into_owned();
        let rel = at - line.start;
        let edges = antheia_md::reveal::emphasis_edges(&text);
        let hop = |mut p: usize, inner: usize, outer: usize| {
            while let Some(e) = edges.iter().find(|e| e[inner] == p && e[1] < e[2]) {
                p = e[outer];
            }
            p
        };
        // 收标记前面：跳到收标记之后；起标记后面：跳到起标记之前。
        let to = match hop(rel, 2, 3) {
            p if p != rel => p,
            _ => hop(rel, 1, 0),
        };
        (to != rel).then_some(line.start + to)
    }

    /// 英文撇号（don't）与单词内的引号不配对。
    fn in_word_for_quote(&self, c: char, at: usize) -> bool {
        matches!(c, '\'' | '"') && self.char_before(at).is_some_and(|p| p.is_alphanumeric())
    }

    /// 退格删掉光标两侧一对空的符号（`(|)` → `|`）；不是这种情况时返回 `false`。
    pub fn delete_pair(&mut self) -> bool {
        let sel = self.buffer().selection();
        if !sel.is_empty() {
            return false;
        }
        let (Some(a), Some(b)) = (self.char_before(sel.head), self.char_after(sel.head)) else { return false };
        let paired = auto_pair::pairing(a, None, false).is_some_and(|p| p.insert.chars().nth(1) == Some(b) && p.insert.chars().count() == 2);
        if !paired {
            return false;
        }
        let r = sel.head - a.len_utf8()..sel.head + b.len_utf8();
        let tx = Transaction::single(Edit::replace(r.clone(), "")).with_selection(Selection::caret(r.start));
        self.apply(tx, EditKind::Other);
        true
    }
}
