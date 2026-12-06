//! 导出：HTML 与 PDF 都从编辑器同一套解析和排版结果生成，导出的样子就是编辑时看到的样子。
//!
//! 不依赖 gpui，全部是同步函数，调用方放到后台线程执行。

mod html;
mod lay;
mod measure;
mod pdf;
mod svg;

pub use antheia_engine::Theme;
pub use html::html;
pub use pdf::{Chrome, pdf};

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}
