//! 后台导出。导出不复用编辑器的 GPUI 绘制树，避免导出时阻塞输入。

use pulldown_cmark::{html, Parser, Options};

pub fn markdown_to_html(source: &str, title: &str) -> String {
    let parser = Parser::new_ext(source, Options::all());
    let mut body = String::new();
    html::push_html(&mut body, parser);
    format!("<!doctype html><html><head><meta charset=\"utf-8\"><title>{}</title><style>body{{max-width:860px;margin:40px auto;padding:0 24px;font:16px/1.7 system-ui,sans-serif;color:#242833}}pre{{padding:14px;border-radius:8px;background:#f3f5f7;overflow:auto}}code{{font-family:ui-monospace,monospace}}blockquote{{border-left:4px solid #8aa4d6;padding-left:16px;color:#596579}}table{{border-collapse:collapse}}td,th{{border:1px solid #ccd2dc;padding:6px 10px}}</style></head><body>{}</body></html>", escape(title), body)
}

pub fn text_pdf(source: &str, title: &str) -> Vec<u8> {
    // 这是一个稳定、无外部运行时依赖的 PDF 文本导出器；复杂布局仍保留在 HTML 导出中。
    let mut stream = format!("BT /F1 10 Tf 48 760 Td ({}) Tj", pdf_escape(title));
    let mut y = 744i32;
    for line in source.lines().take(240) {
        let line = line.chars().take(110).collect::<String>();
        stream.push_str(&format!(" 0 -14 Td ({}) Tj", pdf_escape(&line)));
        y -= 14;
        if y < 42 { break; }
    }
    stream.push_str(" ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        format!("<< /Length {} >>\nstream\n{}\nendstream", stream.len(), stream),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.len() + 1); offsets.push(0usize);
    for (i, obj) in objects.iter().enumerate() { offsets.push(out.len()); out.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", i + 1, obj).as_bytes()); }
    let xref = out.len(); out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for off in offsets.iter().skip(1) { out.extend_from_slice(format!("{:010} 00000 n \n", off).as_bytes()); }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n", objects.len() + 1, xref).as_bytes());
    out
}

fn escape(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;") }
fn pdf_escape(s: &str) -> String { s.replace('\\', "\\\\").replace('(', "\\(").replace(')', "\\)").chars().filter(|c| c.is_ascii() && !c.is_control()).collect() }
