//! 删除表格里的选区：整行选中的行（表头也算）连同原文一起删掉，只选中一部分的行清空选中的格子，
//! 表格的竖线和分隔行保持完整。整张表都选中时整表删除。

use std::ops::Range;

use crate::cells::{cells, is_delimiter};

/// 删除后的结果。
#[derive(Debug, PartialEq, Eq)]
pub enum Cut {
    /// 整张表被选中：删掉整个表格。
    Table,
    /// 表格的新原文与光标位置（都相对表格原文）。
    Rows(String, usize),
}

/// `table` 是表格原文（不含末尾换行），`sel` 是选区（相对 `table`）。选区在同一个格子里时
/// 返回 `None`，按普通文字删除。
pub fn cut(table: &str, sel: Range<usize>) -> Option<Cut> {
    let (a, b) = (sel.start.min(table.len()), sel.end.min(table.len()));
    if a >= b {
        return None;
    }
    let mut lines = Vec::new();
    let mut at = 0;
    for line in table.split('\n') {
        lines.push((at, line));
        at += line.len() + 1;
    }
    let content = |(ls, line): (usize, &str)| -> Option<Range<usize>> {
        let cs = cells(line);
        Some(ls + cs.first()?.content.start..ls + cs.last()?.content.end)
    };
    let first = content(*lines.first()?)?;
    let last = content(*lines.last()?)?;
    if a <= first.start && b >= last.end {
        return Some(Cut::Table);
    }
    // 同一格内：普通删除。
    let line_of = |x: usize| lines.iter().rposition(|(ls, _)| *ls <= x).unwrap_or(0);
    let (la, lb) = (line_of(a), line_of(b));
    if la == lb {
        let (ls, line) = lines[la];
        let cs = cells(line);
        let cell = |x: usize| cs.iter().position(|c| x - ls <= c.segment.end);
        if cell(a) == cell(b) {
            return None;
        }
    }
    let mut out = String::with_capacity(table.len());
    let mut caret = None;
    let mut row = 0;
    let mut head_gone = false;
    for (i, &(ls, line)) in lines.iter().enumerate() {
        let le = ls + line.len();
        let delim = is_delimiter(line);
        let touched = !delim && i >= la && i <= lb && b > ls && a <= le;
        let whole = touched && content((ls, line)).is_some_and(|c| a <= c.start && b >= c.end);
        head_gone |= whole && row == 0;
        if !delim {
            row += 1;
        }
        if whole {
            continue;
        }
        let start = out.len();
        if touched {
            // 清空选中的那部分内容，从右往左改，前面的偏移不受影响。
            let mut text = line.to_string();
            for c in cells(line).iter().rev() {
                let (cs, ce) = (ls + c.content.start, ls + c.content.end);
                let (from, to) = (a.max(cs), b.min(ce));
                if from < to {
                    text.replace_range(from - ls..to - ls, "");
                }
            }
            out.push_str(&text);
        } else {
            out.push_str(line);
        }
        if caret.is_none() && (i == la || i > la) && !delim {
            caret = Some(if i == la { start + (a - ls).min(out.len() - start) } else { start + cells(&out[start..]).first().map_or(0, |c| c.content.start) });
        }
        out.push('\n');
    }
    out.pop();
    // 表头删掉了：剩下的第一行顶上来当表头，放到分隔行前面。
    if head_gone {
        let mut rows: Vec<&str> = out.split('\n').collect();
        if let (Some(d), Some(r)) = (rows.iter().position(|l| is_delimiter(l)), rows.iter().position(|l| !is_delimiter(l))) {
            if r > d {
                let line = rows.remove(r);
                rows.insert(d, line);
            }
        }
        let out = rows.join("\n");
        let caret = cells(out.split('\n').next().unwrap_or("")).first().map_or(0, |c| c.content.start);
        return Some(Cut::Rows(out, caret));
    }
    let caret = caret.unwrap_or(out.len());
    Some(Cut::Rows(out, caret))
}

/// 选区整行盖住的行（按显示的行数，表头是第 0 行，分隔行不算）；按删除时这些行会整行去掉，
/// 表头去掉时下一行顶上来当表头。
/// 整张表都选中时是全部行。没有整行选中时为 `None`。
pub fn whole_rows(table: &str, sel: Range<usize>) -> Option<Range<usize>> {
    let (a, b) = (sel.start.min(table.len()), sel.end.min(table.len()));
    if a >= b {
        return None;
    }
    let mut rows = Vec::new();
    let mut at = 0;
    for line in table.split('\n') {
        if !is_delimiter(line) {
            let cs = cells(line);
            if let (Some(f), Some(l)) = (cs.first(), cs.last()) {
                rows.push(at + f.content.start..at + l.content.end);
            }
        }
        at += line.len() + 1;
    }
    let (first, last) = (rows.first()?, rows.last()?);
    if a <= first.start && b >= last.end {
        return Some(0..rows.len());
    }
    let mut hit = (0..rows.len()).filter(|&i| a <= rows[i].start && b >= rows[i].end);
    let start = hit.next()?;
    let end = hit.last().unwrap_or(start) + 1;
    Some(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "| a | b |\n|---|---|\n| 1 | 2 |\n| 3 | 4 |\n| 5 | 6 |";

    fn sel(from: &str, to: &str) -> Range<usize> {
        T.find(from).unwrap()..T.find(to).unwrap() + to.len()
    }

    #[test]
    fn whole_rows_go_away() {
        let Some(Cut::Rows(t, c)) = cut(T, sel("1", "4")) else { panic!() };
        assert_eq!(t, "| a | b |\n|---|---|\n| 5 | 6 |");
        assert_eq!(&t[c..c + 1], "5");
    }

    #[test]
    fn header_can_go_too() {
        let Some(Cut::Rows(t, c)) = cut(T, sel("a", "2")) else { panic!() };
        assert_eq!(t, "| 3 | 4 |\n|---|---|\n| 5 | 6 |");
        assert_eq!(&t[c..c + 1], "3");
        assert_eq!(whole_rows(T, sel("a", "2")), Some(0..2));
    }

    #[test]
    fn whole_rows_are_reported() {
        assert_eq!(whole_rows(T, sel("1", "4")), Some(1..3));
        assert_eq!(whole_rows(T, sel("1", "2")), Some(1..2));
        assert_eq!(whole_rows(T, sel("2", "3")), None, "跨行但都没整行盖住");
        assert_eq!(whole_rows(T, 0..T.len()), Some(0..4));
    }

    #[test]
    fn line_selection_with_newline_removes_row() {
        let r = T.find("| 3").unwrap()..T.find("| 5").unwrap();
        let Some(Cut::Rows(t, _)) = cut(T, r) else { panic!() };
        assert_eq!(t, "| a | b |\n|---|---|\n| 1 | 2 |\n| 5 | 6 |");
    }

    #[test]
    fn partial_rows_clear_cells() {
        let Some(Cut::Rows(t, _)) = cut(T, sel("2", "3")) else { panic!() };
        assert_eq!(t, "| a | b |\n|---|---|\n| 1 |  |\n|  | 4 |\n| 5 | 6 |");
    }

    #[test]
    fn whole_table_and_single_cell() {
        assert_eq!(cut(T, 0..T.len()), Some(Cut::Table));
        assert_eq!(cut(T, sel("1", "1")), None);
    }
}
