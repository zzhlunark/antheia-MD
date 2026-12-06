//! 结构命令：行内格式、Tab（表格走格 / 列表缩进）、任务框、按词按段选择。
//! 规则来自 `antheia_md`（format、cells、enter::shift），这里只负责把它们落成事务。

use antheia_md::{cells, enter, format};
pub use antheia_md::cells::Change as TableChange;
use antheia_text::{Edit, EditKind, Selection, Transaction};

use crate::Engine;

/// 行内格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// 粗体 `**`。
    Strong,
    /// 斜体 `*`。
    Emphasis,
    /// 行内代码 `` ` ``。
    Code,
    /// 删除线 `~~`。
    Strike,
    /// 高亮 `==`。
    Highlight,
}

impl Mark {
    fn text(self) -> &'static str {
        match self {
            Mark::Strong => "**",
            Mark::Emphasis => "*",
            Mark::Code => "`",
            Mark::Strike => "~~",
            Mark::Highlight => "==",
        }
    }
}

/// 词的类别：连续的英文字母数字算一个词，连续的汉字（及其他文字）算一个词，标点、空白不算。
fn word_class(c: char) -> u8 {
    if c.is_ascii_alphanumeric() || c == '_' { 1 } else if c.is_alphanumeric() { 2 } else { 0 }
}

/// `rel` 落在一个词内部（两边都是同类的字）时，返回这个词的范围。
fn word_around(text: &str, rel: usize) -> Option<std::ops::Range<usize>> {
    let (before, after) = (text[..rel].chars().next_back()?, text[rel..].chars().next()?);
    let k = word_class(after);
    if k == 0 || word_class(before) != k {
        return None;
    }
    let start = text[..rel].char_indices().rev().take_while(|&(_, c)| word_class(c) == k).last().map_or(rel, |(i, _)| i);
    let end = text[rel..].char_indices().find(|&(_, c)| word_class(c) != k).map_or(text.len(), |(i, _)| rel + i);
    Some(start..end)
}

impl Engine {
    /// 切换行内格式（选区跨行时只作用于光标所在行的部分）。
    pub fn toggle_mark(&mut self, mark: Mark) {
        let sel = self.buffer().selection();
        let line = self.buffer().line_range(self.buffer().line_of(sel.head));
        let (a, b) = (sel.start().clamp(line.start, line.end), sel.end().clamp(line.start, line.end));
        let text = self.buffer().slice(line.clone()).into_owned();
        // 光标在词中间时作用于整个词，光标留在词里原来的位置。
        let word = if a == b { word_around(&text, a - line.start) } else { None };
        let range = word.clone().unwrap_or(a - line.start..b - line.start);
        let t = format::toggle(&text, range.clone(), mark.text());
        let start = line.start + t.range.start;
        let edit = Edit::replace(start..line.start + t.range.end, t.text);
        let select = match word {
            Some(w) => Selection::caret(line.start + t.select.start + (a - line.start - w.start)),
            None => Selection::new(line.start + t.select.start, line.start + t.select.end),
        };
        self.apply(Transaction::single(edit).with_selection(select), EditKind::Other);
    }

    /// Tab / ⇧Tab：表格里走格（末格继续加行），列表项缩进 / 反缩进，其余插入四个空格。
    pub fn tab(&mut self, back: bool) {
        if self.table_step(if back { cells::Step::Previous } else { cells::Step::Next }) {
            return;
        }
        let at = self.buffer().selection().head;
        let line_no = self.buffer().line_of(at);
        let line = self.buffer().line_range(line_no);
        let text = self.buffer().slice(line.clone()).into_owned();
        let above: Vec<String> = (0..line_no).rev().take(200).map(|l| self.buffer().slice(self.buffer().line_range(l)).into_owned()).collect();
        if let Some((range, new)) = enter::shift(&text, above.iter().map(String::as_str), back) {
            let delta = new.len() as isize - range.len() as isize;
            let caret = (at as isize + delta).max(line.start as isize) as usize;
            let old_indent = enter::indent(&text);
            let new_indent = {
                let mut t = text.clone();
                t.replace_range(range.clone(), &new);
                enter::indent(&t)
            };
            let shift = new_indent as isize - old_indent as isize;
            let mut edits = vec![Edit::replace(line.start + range.start..line.start + range.end, new)];
            // 子项与续行（缩进比这一项深的行）一起移动。
            for l in line_no + 1..self.buffer().line_count() {
                let r = self.buffer().line_range(l);
                let t = self.buffer().slice(r.clone()).into_owned();
                if t.trim().is_empty() {
                    continue;
                }
                let ind = enter::indent(&t);
                if ind <= old_indent || shift == 0 {
                    break;
                }
                if shift > 0 {
                    edits.push(Edit::insert(r.start, " ".repeat(shift as usize)));
                } else {
                    let cut = (-shift as usize).min(t.len() - t.trim_start_matches(' ').len());
                    edits.push(Edit::delete(r.start..r.start + cut));
                }
            }
            self.apply(Transaction::new(edits).with_selection(Selection::caret(caret)), EditKind::Other);
        } else if !back {
            self.insert_text("    ");
        }
    }

    /// 在表格里按 `step` 走格；不在表格里时返回 `false`。
    pub fn table_step(&mut self, step: cells::Step) -> bool {
        let Some(leaf) = self.table_at(self.buffer().selection().head).filter(|_| self.live) else { return false };
        let at = self.buffer().selection().head;
        let text = self.buffer().slice(leaf.range.clone()).into_owned();
        let Some(t) = cells::step(&text, at - leaf.range.start, step) else { return false };
        let base = leaf.range.start;
        let select = Selection::new(base + t.select.start, base + t.select.end);
        match t.insert {
            Some((pos, row)) => {
                let tx = Transaction::single(Edit::insert(base + pos, row)).with_selection(select);
                self.apply(tx, EditKind::Other);
            }
            None => self.set_selection(select),
        }
        true
    }

    /// 切换原文 `source`（`[ ]` 的位置）处的任务框。
    pub fn toggle_task(&mut self, source: usize) {
        let Some(mark) = self.buffer().slice(source..source + 3).get(1..2).map(str::to_owned) else { return };
        let new = if mark == " " { "x" } else { " " };
        let sel = self.buffer().selection();
        let tx = Transaction::single(Edit::replace(source + 1..source + 2, new)).with_selection(sel);
        self.apply(tx, EditKind::Other);
    }

    /// 选中 `at` 处的词（双击）。
    pub fn select_word(&mut self, at: usize) {
        let line = self.buffer().line_range(self.buffer().line_of(at));
        let text = self.buffer().slice(line.clone()).into_owned();
        let rel = at - line.start;
        let class = |c: char| if c.is_whitespace() { 0 } else if c.is_alphanumeric() || c == '_' { if c.is_ascii() { 1 } else { 2 } } else { 3 };
        let k = text[rel..].chars().next().or_else(|| text[..rel].chars().next_back()).map_or(0, class);
        let mut start = rel;
        for (i, c) in text[..rel].char_indices().rev() {
            if class(c) != k || k == 2 && rel - i > 6 { break; }
            start = i;
        }
        let mut end = rel;
        for (i, c) in text[rel..].char_indices() {
            if class(c) != k || k == 2 && i >= 6 { break; }
            end = rel + i + c.len_utf8();
        }
        self.set_selection(Selection::new(line.start + start, line.start + end));
    }

    /// 选中 `at` 所在的段落（三击）：上下扩到空行。
    pub fn select_paragraph(&mut self, at: usize) {
        let b = self.buffer();
        let blank = |l: usize| b.slice(b.line_range(l)).trim().is_empty();
        let (mut first, mut last) = (b.line_of(at), b.line_of(at));
        while first > 0 && !blank(first - 1) { first -= 1; }
        while last + 1 < b.line_count() && !blank(last + 1) { last += 1; }
        let sel = Selection::new(b.line_range(first).start, b.line_range(last).end);
        self.set_selection(sel);
    }

    /// 光标所在处是哪一类块，界面据此决定显示哪些工具。
    pub fn spot(&self) -> Spot {
        match live_leaf_any(self) {
            Some(l) if l.table => Spot::Table,
            Some(l) if !l.prose => Spot::Block,
            _ => Spot::Prose,
        }
    }

    /// 光标是否在表格里。
    pub fn in_table(&self) -> bool {
        live_leaf_any(self).is_some_and(|l| l.table)
    }

    /// 修改光标所在的表格（加减行列、对齐）；不在表格里或改不了时返回 `false`。
    pub fn table_change(&mut self, change: TableChange) -> bool {
        let Some(leaf) = live_leaf_any(self).filter(|l| l.table) else { return false };
        let at = self.buffer().selection().head;
        let text = self.buffer().slice(leaf.range.clone()).into_owned();
        let Some((new, caret)) = cells::change(&text, at - leaf.range.start, change) else { return false };
        let start = leaf.range.start;
        let tx = Transaction::single(Edit::replace(leaf.range.clone(), new)).with_selection(Selection::caret(start + caret));
        self.apply(tx, EditKind::Other);
        true
    }

    /// 在光标处插入 `rows`×`cols` 的空表格（另起一段），光标进第一格。
    pub fn insert_table(&mut self, rows: usize, cols: usize) {
        let (rows, cols) = (rows.max(1), cols.max(1));
        let line = |cells: &str| format!("|{}", format!(" {cells} |").repeat(cols));
        let mut t = line("   ");
        t.push('\n');
        t.push_str(&format!("|{}", " --- |".repeat(cols)));
        for _ in 1..rows {
            t.push('\n');
            t.push_str(&line("   "));
        }
        let at = self.buffer().selection().head;
        let line_r = self.buffer().line_range(self.buffer().line_of(at));
        let blank = self.buffer().slice(line_r.clone()).trim().is_empty();
        let (pos, prefix) = if blank { (line_r.start, String::new()) } else { (line_r.end, "\n\n".to_string()) };
        let text = format!("{prefix}{t}\n");
        let caret = pos + prefix.len() + 2;
        let tx = Transaction::single(Edit::replace(if blank { line_r } else { pos..pos }, text)).with_selection(Selection::caret(caret));
        self.apply(tx, EditKind::Other);
    }

    /// 光标所在行的图片设成宽度 `width`（`None` 去掉写明的大小）。没有图片时返回 `false`。
    pub fn resize_image(&mut self, width: Option<antheia_md::resize::Width>) -> bool {
        let at = self.buffer().selection().head;
        let parsed = self.parsed();
        let Some(block) = parsed.ranges.iter().rposition(|r| r.start <= at && at <= r.end).map(|i| parsed.ranges[i].clone()) else {
            return false;
        };
        let text = self.buffer().slice(block.clone()).into_owned();
        let rel = at - block.start;
        let line_start = text[..rel].rfind('\n').map_or(0, |i| i + 1);
        let line_end = text[rel..].find('\n').map_or(text.len(), |i| rel + i);
        // 光标前最近的一张；没有就取本行第一张。
        let starts: Vec<usize> = text[line_start..line_end]
            .match_indices("![")
            .chain(text[line_start..line_end].match_indices("<img"))
            .map(|(i, _)| line_start + i)
            .collect();
        let Some(img) = starts.iter().copied().filter(|&i| i <= rel).max().or_else(|| starts.iter().copied().min()) else {
            return false;
        };
        let Some((r, new)) = antheia_md::resize::resize(&text[img..], width, img == 0) else { return false };
        let range = block.start + img + r.start..block.start + img + r.end;
        let caret = range.start;
        let tx = Transaction::single(Edit::replace(range, new)).with_selection(Selection::caret(caret));
        self.apply(tx, EditKind::Other);
        true
    }
}

/// 光标所在处的块类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spot {
    /// 段落、标题、列表、引用里的文字。
    Prose,
    /// 表格。
    Table,
    /// 代码块、公式、HTML 这类按原文编辑的块。
    Block,
}

/// 光标所在的叶子块，不论是否在露原文（命令用）。
fn live_leaf_any(e: &Engine) -> Option<crate::live::LiveLeaf> {
    crate::live::live_leaf(e.parsed(), e.buffer(), e.buffer().selection().head)
}