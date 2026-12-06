//! HTML 表格转 Markdown 表格，以及单元格文本整理。

use super::*;

/// 表格：吃 `<table>…</table>`，按行列重组。
pub(crate) fn convert_table(out: &mut String, html: &str, from: usize) -> usize {
    let end = match html[from..].to_ascii_lowercase().find("</table>") {
        Some(k) => from + k + "</table>".len(),
        None => html.len(),
    };
    let body = &html[from..end];
    // 逐行取 `<tr>` 内的 `<td>` / `<th>`
    let mut rows: Vec<Vec<String>> = Vec::new();
    let lower = body.to_ascii_lowercase();
    let mut at = 0usize;
    while let Some(k) = lower[at..].find("<tr") {
        let row_start = at + k;
        let row_end = lower[row_start..]
            .find("</tr>")
            .map(|e| row_start + e)
            .unwrap_or(body.len());
        let row_html = &body[row_start..row_end];
        let cells = cells_of(row_html);
        if !cells.is_empty() {
            rows.push(cells);
        }
        at = row_end.max(row_start + 3);
        if at >= lower.len() {
            break;
        }
    }
    if rows.is_empty() {
        return end;
    }
    let cols = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    if cols == 0 {
        return end;
    }
    for (i, row) in rows.iter().enumerate() {
        out.push('|');
        for c in 0..cols {
            let cell = row.get(c).map(|s| s.as_str()).unwrap_or("");
            out.push(' ');
            out.push_str(cell);
            out.push_str(" |");
        }
        out.push('\n');
        if i == 0 {
            // 分隔行
            out.push('|');
            for _ in 0..cols {
                out.push_str(" --- |");
            }
            out.push('\n');
        }
    }
    out.push('\n');
    end
}

/// 取一段 `<tr>…</tr>` 里的每个单元格文本。
pub(crate) fn cells_of(row_html: &str) -> Vec<String> {
    let lower = row_html.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < lower.len() {
        let td = lower[at..].find("<td").map(|k| (at + k, "</td>"));
        let th = lower[at..].find("<th").map(|k| (at + k, "</th>"));
        let (start, close) = match (td, th) {
            (Some(a), Some(b)) => {
                if a.0 <= b.0 {
                    a
                } else {
                    b
                }
            }
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => break,
        };
        let open_end = lower[start..].find('>').map(|e| start + e + 1);
        let Some(open_end) = open_end else { break };
        let cell_end = lower[open_end..]
            .find(close)
            .map(|e| open_end + e)
            .unwrap_or(lower.len());
        let mut cell = String::new();
        convert(&mut cell, &row_html[open_end..cell_end]);
        // 表格单元格里不能有换行 / 竖线
        let cell = cell
            .replace('\n', " ")
            .replace('|', "\\|")
            .trim()
            .to_string();
        out.push(cell);
        at = cell_end + close.len();
    }
    out
}

/// 收尾：折叠多余空行、去掉行尾空白。
///
/// 只折叠连续 3 个以上的空行到 2 个，不能压成 0 或 1。
///
/// 第一版把连续空行压到最多 1 个，结果 `## 标题` 和正文之间只剩一个
/// 换行 —— Markdown 里标题后必须空一行才是独立段落，压掉之后
/// 正文被并进标题行，整个结构就错了。
pub(crate) fn tidy(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut blank_run = 0usize;
    for line in s.lines() {
        let t = line.trim_end();
        if t.is_empty() {
            blank_run += 1;
            // 最多留一个空行：`l1\n\nl2` 里的 blank_run 就是 1
            if blank_run > 1 {
                continue;
            }
            out.push('\n');
        } else {
            blank_run = 0;
            out.push_str(t);
            out.push('\n');
        }
    }
    // 去掉开头结尾的空行
    out.trim_matches('\n').to_string()
}
