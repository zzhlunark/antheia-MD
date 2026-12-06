//! 结构块的边界：代码块（围栏、缩进）与公式块、HTML 块、表格、分隔线。
//!
//! 这些块的源码有固定的骨架（围栏行、`|` 与分隔行、`---`），普通的退格、删除和合行不能穿过它们：
//!
//! - 从块里往外删，碰到边界就停。空块例外，一次删掉整块。
//! - 从块外往里删，第一下只把光标挪到块的边上并「上膛」，第二下删掉整块。
//! - 删掉整块后，前后的段落仍各自独立，不会被并进别的块。

use std::ops::Range;

use antheia_md::cell_caret;
use antheia_text::{Edit, EditKind, Selection, Transaction};

use crate::Engine;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Fence,
    /// 缩进代码块、HTML 块：没有围栏行，每一行都是内容。
    Code,
    Table,
    Rule,
}

/// 一个结构块：首末行号、整行的字节范围（不含末尾换行）。
#[derive(Debug, Clone)]
struct Solid {
    kind: Kind,
    first: usize,
    last: usize,
    range: Range<usize>,
}

/// 分隔线可以套在引用、列表里（`> ---`、`- ***`）。
fn is_rule(line: &str) -> bool {
    crate::commands::is_rule(line) || crate::commands::is_rule(&line[crate::stops::frame_len(line)..])
}

fn is_fence(line: &str) -> bool {
    let t = line.trim_start_matches(['>', ' ', '\t']);
    t.starts_with("```") || t.starts_with("~~~") || t.starts_with("$$")
}

impl Engine {
    fn walls_apply(&self) -> bool {
        self.live && !self.source && self.buffer().selection().is_empty()
    }

    fn blank(&self, line: usize) -> bool {
        self.line_text_at(line).trim().is_empty()
    }

    /// 第 `line` 行所在的结构块。
    fn solid_at(&self, line: usize) -> Option<Solid> {
        let b = self.buffer();
        // 块可能套在引用、列表里，范围从记号之后算起：按行比。
        let lines = |l: &antheia_md::LeafRange| (b.line_of(l.range.start), b.line_of(l.range.end.saturating_sub(1).max(l.range.start)));
        let l = self.parsed().leaves.iter().find(|l| !l.prose && (lines(l).0..=lines(l).1).contains(&line))?;
        let (first, last) = lines(l);
        let head = self.line_text_at(first);
        let kind = if l.table {
            Kind::Table
        } else if is_fence(&head) {
            Kind::Fence
        } else if first == last && is_rule(&head) {
            Kind::Rule
        } else {
            Kind::Code
        };
        let range = b.line_range(first).start..b.line_range(last).end;
        Some(Solid { kind, first, last, range })
    }

    /// 代码块、公式块的内容行（不含围栏行）。
    fn content_lines(&self, s: &Solid) -> Range<usize> {
        if s.kind == Kind::Code {
            return s.first..s.last + 1;
        }
        let closed = s.last > s.first && is_fence(&self.line_text_at(s.last));
        s.first + 1..if closed { s.last } else { s.last + 1 }
    }

    fn is_empty(&self, s: &Solid) -> bool {
        match s.kind {
            Kind::Fence | Kind::Code => self.content_lines(s).all(|l| self.blank(l)),
            Kind::Table => self.buffer().slice(s.range.clone()).chars().all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t' | '\n')),
            // 分隔线没有内容可言，但它本身就是要保留的东西：照样两步删。
            Kind::Rule => false,
        }
    }

    fn table_cells(&self, s: &Solid) -> Vec<Range<usize>> {
        let text = self.buffer().slice(s.range.clone()).into_owned();
        cell_caret::stops(&text).into_iter().map(|c| c.start + s.range.start..c.end + s.range.start).collect()
    }

    /// 从块后面删过来时光标停的位置：内容的末尾。
    fn back_edge(&self, s: &Solid) -> usize {
        match s.kind {
            Kind::Fence | Kind::Code => {
                let c = self.content_lines(s);
                self.buffer().line_range(c.end.saturating_sub(1).max(c.start)).end
            }
            Kind::Table => self.table_cells(s).last().map_or(s.range.end, |c| c.end),
            Kind::Rule => s.range.end,
        }
    }

    /// 从块前面删过来时光标停的位置：内容的开头。
    fn front_edge(&self, s: &Solid) -> usize {
        match s.kind {
            Kind::Fence | Kind::Code => self.buffer().line_range(self.content_lines(s).start).start,
            Kind::Table => self.table_cells(s).first().map_or(s.range.start, |c| c.start),
            Kind::Rule => s.range.start + crate::stops::frame_len(&self.line_text_at(s.first)),
        }
    }

    fn park(&mut self, at: usize, s: &Solid) -> bool {
        let at = self.to_stop(at, None);
        self.buffer_mut().set_selection(Selection::caret(at));
        self.phantom = None;
        self.armed = Some((at, s.first));
        true
    }

    /// 删掉整个块，连同把它和下文隔开的一个空行。
    fn remove(&mut self, s: &Solid) -> bool {
        let b = self.buffer();
        let len = b.len();
        let (mut start, mut end) = (s.range.start, s.range.end);
        let set_off = s.first == 0 || self.blank(s.first - 1);
        if end < len {
            end += 1;
            if set_off && s.last + 1 < b.line_count() && self.blank(s.last + 1) {
                end = (b.line_range(s.last + 1).end + 1).min(len);
            }
        } else {
            while start > 0 && b.slice(start - 1..start) == "\n" {
                start -= 1;
            }
        }
        let tx = Transaction::single(Edit::delete(start..end)).with_selection(Selection::caret(start));
        self.apply(tx, EditKind::Delete);
        true
    }

    /// 上过膛的块：光标还停在上膛的位置时才算。
    fn armed_solid(&self, at: usize) -> Option<Solid> {
        let (pos, line) = self.armed?;
        (pos == at).then(|| self.solid_at(line)).flatten()
    }

    /// 表格上了膛时整张表都画上要删的外框。
    pub(crate) fn armed_table(&self) -> Option<(usize, Range<usize>)> {
        let s = self.armed_solid(self.buffer().selection().head).filter(|s| s.kind == Kind::Table)?;
        let leaf = self.table_at(s.range.start)?;
        let text = self.buffer().slice(s.range.clone()).into_owned();
        Some((leaf.block, antheia_md::table_cut::whole_rows(&text, 0..text.len())?))
    }

    /// 退格碰到结构块的边界时按规则处理；返回是否处理了。
    pub(crate) fn wall_backspace(&mut self) -> bool {
        if !self.walls_apply() {
            return false;
        }
        let at = self.buffer().selection().head;
        if let Some(s) = self.armed_solid(at) {
            return self.remove(&s);
        }
        let b = self.buffer();
        let line = b.line_of(at);
        let ls = b.line_range(line).start;
        let text = self.line_text_at(line);
        let head = at <= ls + crate::stops::frame_len(&text);
        if let Some(s) = self.solid_at(line) {
            return match s.kind {
                Kind::Fence | Kind::Code if line == s.first && head => true,
                Kind::Fence if line == self.content_lines(&s).start && head => !self.is_empty(&s) || self.remove(&s),
                Kind::Table if self.is_empty(&s) && self.table_cells(&s).first().is_none_or(|c| c.start == at) => self.remove(&s),
                Kind::Rule if head => true,
                Kind::Rule => self.remove(&s),
                _ => false,
            };
        }
        if !head || line == 0 {
            return false;
        }
        let above = match self.solid_at(line - 1) {
            Some(s) if s.last == line - 1 => Some(s),
            _ if line >= 2 && self.blank(line - 1) => self.solid_at(line - 2).filter(|s| s.last == line - 2),
            _ => None,
        };
        match above {
            Some(s) if self.is_empty(&s) => self.remove(&s),
            Some(s) => {
                let to = self.back_edge(&s);
                self.park(to, &s)
            }
            None => false,
        }
    }

    /// Delete 碰到结构块的边界时按规则处理；返回是否处理了。
    pub(crate) fn wall_delete(&mut self) -> bool {
        if !self.walls_apply() {
            return false;
        }
        let at = self.buffer().selection().head;
        if let Some(s) = self.armed_solid(at) {
            return self.remove(&s);
        }
        let b = self.buffer();
        let line = b.line_of(at);
        let le = b.line_range(line).end;
        let count = b.line_count();
        if let Some(s) = self.solid_at(line) {
            let content = self.content_lines(&s);
            return match s.kind {
                Kind::Fence | Kind::Code if line == s.last && at == le => true,
                Kind::Fence if line + 1 == content.end && at == le => !self.is_empty(&s) || self.remove(&s),
                Kind::Table if self.is_empty(&s) && self.table_cells(&s).last().is_none_or(|c| c.end == at) => self.remove(&s),
                Kind::Rule if at == le => true,
                Kind::Rule => self.remove(&s),
                _ => false,
            };
        }
        if at != le || line + 1 >= count {
            return false;
        }
        let below = match self.solid_at(line + 1) {
            Some(s) if s.first == line + 1 => Some(s),
            _ if line + 2 < count && self.blank(line + 1) => self.solid_at(line + 2).filter(|s| s.first == line + 2),
            _ => None,
        };
        match below {
            Some(s) if self.is_empty(&s) => self.remove(&s),
            Some(s) => {
                let to = self.front_edge(&s);
                self.park(to, &s)
            }
            None => false,
        }
    }
}
