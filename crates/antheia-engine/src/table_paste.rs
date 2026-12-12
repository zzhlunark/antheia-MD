//! 表格粘贴：在表格里粘贴制表符分隔的文字（Excel / WPS 复制的格子）时，从光标所在单元格起
//! 向右下逐格填入，行不够就补行，超出列数的部分丢弃；一步撤销。删除跨格选区也在这里。

use antheia_md::cells::{cells, is_delimiter};
use antheia_text::{Edit, EditKind, Selection, Transaction};

use crate::Engine;

impl Engine {
    /// 表格数据按格填入；表格外的多行制表符数据转成表格；其余原样插入。
    pub fn paste_text(&mut self, text: &str) {
        if !self.paste_cells(text) {
            match antheia_md::cells::from_tsv(text) {
                Some(table) if !self.in_table() => self.insert_text(&format!("{table}\n")),
                _ => self.insert_text(text),
            }
        }
    }

    /// 光标在表格里且 `text` 像表格数据（含制表符或多行）时按格填入，返回是否处理了。
    pub fn paste_cells(&mut self, text: &str) -> bool {
        if !(text.contains('\t') || text.trim_end().contains('\n')) {
            return false;
        }
        let at = self.buffer().selection().head;
        let Some(leaf) = self.table_at(at) else { return false };
        let table = self.buffer().slice(leaf.range.clone()).into_owned();
        let mut lines: Vec<String> = table.split('\n').map(str::to_owned).collect();
        // 光标所在行与列。
        let rel = at - leaf.range.start;
        let (mut row, mut start) = (0, 0);
        for (i, l) in lines.iter().enumerate() {
            if rel <= start + l.len() {
                row = i;
                break;
            }
            start += l.len() + 1;
        }
        if is_delimiter(&lines[row]) {
            return false;
        }
        let col = cells(&lines[row]).iter().position(|c| rel - start <= c.segment.end).unwrap_or(0);
        let width = cells(&lines[0]).len();
        let data: Vec<Vec<&str>> = text.trim_end_matches(['\n', '\r']).lines().map(|l| l.trim_end_matches('\r').split('\t').collect()).collect();
        let mut line = row;
        let mut last = (row, col);
        for values in &data {
            while line < lines.len() && is_delimiter(&lines[line]) {
                line += 1;
            }
            if line >= lines.len() {
                lines.push(format!("|{}", "     |".repeat(width)));
            }
            for (k, v) in values.iter().enumerate() {
                let c = col + k;
                let cs = cells(&lines[line]);
                let Some(cell) = cs.get(c) else { break };
                let v = v.trim().replace('|', "\\|");
                let seg = cell.segment.clone();
                lines[line].replace_range(seg, &format!(" {v} "));
                last = (line, c);
            }
            line += 1;
        }
        let new = lines.join("\n");
        // 光标放到最后填入的单元格内容末尾。
        let caret = {
            let before: usize = lines[..last.0].iter().map(|l| l.len() + 1).sum();
            let cs = cells(&lines[last.0]);
            before + cs.get(last.1).map_or(0, |c| c.content.end)
        };
        let base = leaf.range.start;
        let tx = Transaction::single(Edit::replace(leaf.range, new)).with_selection(Selection::caret(base + caret));
        self.apply(tx, EditKind::Other);
        true
    }
}

impl Engine {
    /// 选区整行盖住的表格行：（顶层块序号，按显示的行号范围）。按删除会删掉这些行，界面给它们
    /// 套一个外框提示。
    pub fn doomed_rows(&self) -> Option<(usize, std::ops::Range<usize>)> {
        let sel = self.buffer().selection();
        if sel.is_empty() && !self.source {
            return self.armed_table();
        }
        if self.source {
            return None;
        }
        let range = sel.range();
        let table = self.table_at(range.start).or_else(|| self.table_at(range.end))?;
        let block = table.range.clone();
        let text = self.buffer().slice(block.clone()).into_owned();
        let body = text.trim_end_matches(['\n', '\r']);
        let span = block.start..block.start + body.len();
        if range.start < span.start || range.end > span.end + 1 {
            return None;
        }
        let rel = range.start - span.start..range.end.min(span.end) - span.start;
        let rows = antheia_md::table_cut::whole_rows(body, rel)?;
        Some((table.block, rows))
    }

    /// 删除跨格的选区：整行选中的行连原文删掉，其余清空选中的格子。返回是否按表格处理了。
    pub(crate) fn cut_table_selection(&mut self, range: std::ops::Range<usize>) -> bool {
        use antheia_md::table_cut::{Cut, cut};
        let leaf = |at| self.table_at(at);
        let Some(table) = leaf(range.start).or_else(|| leaf(range.end)) else { return false };
        let block = table.range.clone();
        let text = self.buffer().slice(block.clone()).into_owned();
        let body = text.trim_end_matches(['\n', '\r']);
        let span = block.start..block.start + body.len();
        // 选区从表格外开始或伸到表格外：整张表都在选区里时照常删，不然只处理表格这一段。
        if range.start < span.start && range.end > span.end {
            return false;
        }
        let rel = range.start.max(span.start) - span.start..range.end.min(span.end) - span.start;
        let (edit, caret) = match cut(body, rel) {
            None => return false,
            Some(Cut::Table) => {
                let end = (block.end).min(self.buffer().len());
                (Edit::delete(span.start..end), span.start)
            }
            Some(Cut::Rows(new, caret)) => (Edit::replace(span.clone(), new), span.start + caret),
        };
        // 选区伸出表格的那部分照常删掉（从后往前，表格内的偏移不受影响）。
        let mut edits = Vec::new();
        if range.start < span.start {
            edits.push(Edit::delete(range.start..span.start));
        }
        let caret = if range.start < span.start { caret - (span.start - range.start) } else { caret };
        // 整表删除时已经带走了表格后的换行，伸出去的部分从那之后算起，免得两段重叠。
        let tail = edit.range.end.max(span.end);
        edits.push(edit);
        if range.end > tail {
            edits.push(Edit::delete(tail..range.end));
        }
        let tx = Transaction::new(edits).with_selection(Selection::caret(caret));
        self.apply(tx, EditKind::Delete);
        true
    }
}
