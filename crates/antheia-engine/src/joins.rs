//! 退格 / 删除一次就合回上一行（下一行）：段落之间的空行、引用里的续行与分隔行、空的列表项。
//! 这些情况原样逐字删要按好几次，中间还会露出一个「被吞掉」的状态。

use antheia_text::{Edit, EditKind, Selection, Transaction};

use crate::Engine;

/// 行首的引用标记（`>` 连同空格），没有时为空。
fn quote(line: &str) -> &str {
    let rest = line.trim_start_matches(['>', ' ', '\t']);
    let prefix = &line[..line.len() - rest.len()];
    if prefix.contains('>') { prefix } else { "" }
}

fn depth(line: &str) -> usize {
    quote(line).bytes().filter(|&b| b == b'>').count()
}

/// 只有引用标记、没有内容的一行。
fn quote_blank(line: &str) -> bool {
    !quote(line).is_empty() && line.trim_start_matches(['>', ' ', '\t']).is_empty()
}

/// 内容是列表项：`-`、`*`、`+` 或 `1.`、`1)` 后跟空格。
pub(crate) fn list_item(rest: &str) -> bool {
    let body = rest.trim_start_matches([' ', '\t']);
    let digits = body.bytes().take_while(u8::is_ascii_digit).count();
    let bullet = match body.as_bytes().first() {
        Some(b'-' | b'*' | b'+') => 1,
        Some(b'0'..=b'9') if matches!(body.as_bytes().get(digits), Some(b'.' | b')')) => digits + 1,
        _ => return false,
    };
    matches!(body.as_bytes().get(bullet), Some(b' ' | b'\t'))
}

/// 整行只有列表记号（可带引用、缩进、任务框）。
pub(crate) fn bare_item(line: &str) -> bool {
    let rest = &line[quote(line).len()..];
    if !list_item(rest) {
        return false;
    }
    let body = rest.trim_start_matches([' ', '\t']);
    let body = body.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '-' | '*' | '+' | '.' | ')'));
    let body = body.trim_start();
    let body = ["[ ]", "[x]", "[X]"].iter().find_map(|t| body.strip_prefix(t)).unwrap_or(body);
    body.trim().is_empty()
}

/// 合不进去的行：围栏、公式块、表格、HTML、分隔线。
pub(crate) fn hard(line: &str) -> bool {
    let t = line.trim_start_matches(['>', ' ', '\t']).trim_end();
    let rule = t.len() >= 3 && t.chars().all(|c| matches!(c, '-' | '*' | '_' | ' ')) && t.chars().filter(|c| *c != ' ').count() >= 3;
    rule || ["```", "~~~", "$$", "|", "<"].iter().any(|p| t.starts_with(p))
}

/// 不从 1 起的有序列表项（`3. 丙`）：它打断不了段落，紧跟在段落后面会被当成段落的续行。
fn late_ordered(line: &str) -> bool {
    let d = line.bytes().take_while(u8::is_ascii_digit).count();
    d > 0 && list_item(line) && line[..d].parse::<u64>().is_ok_and(|n| n != 1)
}

impl Engine {
    /// 删掉 `range` 合行后，这一行成了段落而下一行是 `3. 丙` 这样的项：中间补一个空行，
    /// 列表照旧是列表，不被段落吞进去露出序号原文。
    pub(crate) fn keep_list_apart(&self, range: std::ops::Range<usize>) -> Option<Edit> {
        let b = self.buffer();
        let first = b.line_range(b.line_of(range.start));
        let last_no = b.line_of(range.end);
        let last = b.line_range(last_no);
        if last_no + 1 >= b.line_count() {
            return None;
        }
        let merged = format!("{}{}", b.slice(first.start..range.start), b.slice(range.end..last.end));
        let next = b.slice(b.line_range(last_no + 1)).into_owned();
        let paragraph = !merged.trim().is_empty() && crate::stops::frame_len(&merged) == 0 && !hard(&merged);
        (paragraph && late_ordered(&next)).then(|| Edit::insert(last.end, "\n"))
    }

    /// 只在可编辑预览的正文里合行；源码模式、代码块、公式里照常逐字删。
    fn prose_here(&self) -> bool {
        self.live && self.live_leaf().is_none_or(|l| l.prose)
    }

    fn join(&mut self, range: std::ops::Range<usize>, caret: usize) -> bool {
        let mut edits = vec![Edit::delete(range.clone())];
        edits.extend(self.keep_list_apart(range));
        let tx = Transaction::new(edits).with_selection(Selection::caret(caret));
        self.apply(tx, EditKind::Delete);
        true
    }

    /// 退格合回上一行；不属于这几种情况时返回 `false`。
    pub(crate) fn join_backward(&mut self, at: usize) -> bool {
        if !self.prose_here() {
            return false;
        }
        let b = self.buffer();
        let l = b.line_of(at);
        if l == 0 {
            return false;
        }
        let ls = b.line_range(l).start;
        let cur = self.line_text_at(l);
        let (before, after) = cur.split_at(at - ls);
        let prev = self.line_text_at(l - 1);
        // 空的列表项：整行去掉，回到上一行末尾。
        let in_list = list_item(&prev[quote(&prev).len()..]) || prev[quote(&prev).len()..].starts_with([' ', '\t']);
        if bare_item(before) && after.trim().is_empty() && in_list && !quote_blank(&prev) {
            let end = self.buffer().line_range(l - 1).end;
            return self.join(end..ls + cur.len(), end);
        }
        // 引用里紧跟标记：和上一行（跳过分隔行）合成一行。
        let q = quote(&cur);
        if !q.is_empty() && before == q && !list_item(&cur[q.len()..]) && depth(&prev) == depth(&cur) {
            let target = if quote_blank(&prev) {
                let up = l.checked_sub(2).map(|u| self.line_text_at(u));
                match up {
                    Some(u) if depth(&u) == depth(&cur) && !quote_blank(&u) && !hard(&u) => l - 2,
                    _ => return false,
                }
            } else if hard(&prev) {
                return false;
            } else {
                l - 1
            };
            let end = self.buffer().line_range(target).end;
            return self.join(end..ls + q.len(), end);
        }
        // 段落之间的空行：行首退格直接和上一段合起来。
        if before.is_empty() && l >= 2 && prev.trim().is_empty() {
            let up = self.line_text_at(l - 2);
            if !up.trim().is_empty() && !quote_blank(&up) && !hard(&up) && !hard(&cur) {
                let end = self.buffer().line_range(l - 2).end;
                return self.join(end..ls, end);
            }
        }
        false
    }

    /// 行尾删除合进下一行；不属于这几种情况时返回 `false`。
    pub(crate) fn join_forward(&mut self, at: usize) -> bool {
        if !self.prose_here() {
            return false;
        }
        let b = self.buffer();
        let l = b.line_of(at);
        if at != b.line_range(l).end || l + 1 >= b.line_count() {
            return false;
        }
        let cur = self.line_text_at(l);
        if cur.trim().is_empty() || quote_blank(&cur) || hard(&cur) {
            return false;
        }
        let next = self.line_text_at(l + 1);
        let start = |e: &Self, line: usize| e.buffer().line_range(line).start;
        // 引用里：吃掉下一行的标记（和中间的分隔行）。
        if !quote(&cur).is_empty() && depth(&next) == depth(&cur) {
            let (line, text) = if quote_blank(&next) {
                match (l + 2 < self.buffer().line_count()).then(|| self.line_text_at(l + 2)) {
                    Some(t) if depth(&t) == depth(&cur) && !quote_blank(&t) => (l + 2, t),
                    // 后面没有能接的行：只去掉这一行空的引用行。
                    _ => {
                        let to = start(self, l + 1) + next.len();
                        return self.join(at..to, at);
                    }
                }
            } else {
                (l + 1, next)
            };
            let q = quote(&text).len();
            if list_item(&text[q..]) || hard(&text) {
                return false;
            }
            let to = start(self, line) + q;
            return self.join(at..to, at);
        }
        // 段落之间的空行。
        if next.trim().is_empty() && l + 2 < self.buffer().line_count() {
            let down = self.line_text_at(l + 2);
            if !down.trim().is_empty() && !hard(&down) && quote(&down).is_empty() == quote(&cur).is_empty() {
                let to = start(self, l + 2) + crate::stops::frame_len(&down);
                return self.join(at..to, at);
            }
        }
        // 下一行有外框（列表记号、缩进）：外框和换行一起去掉，只把字接过来。
        let frame = crate::stops::frame_len(&next);
        if frame > 0 && !next.trim().is_empty() && !hard(&next) {
            let to = start(self, l + 1) + frame;
            return self.join(at..to, at);
        }
        false
    }
}
