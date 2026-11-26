//! 后台导出。导出不复用编辑器的 GPUI 绘制树，避免导出时阻塞输入。
//!
//! HTML 走**自家的 AST**（`antheia_markdown::Doc`）：提示块、表格对齐、
//! 任务列表、行内/块级公式（RaTeX SVG）、Mermaid（Merman SVG）都按编辑器
//! 的语义输出 —— 之前用 pulldown 的默认 HTML 输出，这些全丢。
//!
//! PDF 内嵌一个系统 CJK TrueType 字体（CIDFontType2 + Identity-H）。
//! 之前的实现是 Helvetica + 把非 ASCII 全部过滤，**中文导出直接丢字**；
//! 现在按字形 ID 编码，中文、英文走同一个字体，所见即所得（简版排版）。
//!
//! 两者的排版都刻意从简：导出是一次性全量工作，目标是「可读、可分享」，
//! 不是像素级还原编辑器视图。

use antheia_markdown::{Align, Block, BlockKind, CalloutKind, Doc, InlineSpan};
use antheia_theme::{Rgb, Theme};

mod html;
mod html_blocks;
mod html_inline;
mod pdf;
mod pdf_assemble;
mod pdf_builder;
mod pdf_image;
mod pdf_items;

pub use html::*;
pub(crate) use html_blocks::*;
pub(crate) use html_inline::*;
pub use pdf::*;
pub use pdf_assemble::*;
pub(crate) use pdf_builder::*;
pub(crate) use pdf_image::*;
pub(crate) use pdf_items::*;

// ═══════════════════════════════════════════════════════════════
//  公共小件
// ═══════════════════════════════════════════════════════════════

fn escape_html(s: &str) -> String {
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

fn hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

/// 自家 AST → HTML。样式跟着主题走。
/// 导出快照（PERF-04 / 路线图 2.2）：一次性取得导出所需的全部上下文。
///
/// 之后的 HTML/PDF 生成在**后台线程**跑，只读这份快照 —— 不再触碰
/// 可变的 `Editor`。字段在 UI 线程上一次 captured：
/// * `source` / `doc`：全文与 AST。`doc` 是纯数据（块 + 行内片段 + 区间），
///   克隆是浅拷贝级的；成本已由 `export_snapshot_cost` 基准量化。
/// * `theme` / `base_dir` / `name`：配色、图片相对路径基准、输出文件名。
#[derive(Clone)]
pub struct ExportSnapshot {
    pub source: String,
    pub doc: Doc,
    pub name: String,
    pub theme: Theme,
    pub base_dir: std::path::PathBuf,
    /// PDF 页眉/页脚模板（F-08）。HTML 导出忽略它。
    pub chrome: PdfChrome,
}

/// PDF 的页眉页脚模板（F-08）。
///
/// 两个模板都是空串时行为与这个功能加入之前**完全一致**：
/// 没有页眉，页脚只有页码（且只在多页时才画）。
///
/// 占位符在导出时替换：
/// - `{title}` → 文档名（文件名去扩展名）
/// - `{page}`  → 当前页码
/// - `{pages}` → 总页数
#[derive(Clone, Debug, Default)]
pub struct PdfChrome {
    pub header: String,
    pub footer: String,
}

impl PdfChrome {
    /// 展开占位符。未知的 `{xxx}` 原样保留 —— 用户手误时看得见自己写了
    /// 什么，比静默吃掉更像「可调试的工具」。
    fn expand(template: &str, title: &str, page: usize, pages: usize) -> String {
        if template.is_empty() {
            return String::new();
        }
        template
            .replace("{title}", title)
            .replace("{page}", &page.to_string())
            .replace("{pages}", &pages.to_string())
    }

    /// 是否有任何自定义内容（没有就走原来的极简路径）。
    fn is_empty(&self) -> bool {
        self.header.is_empty() && self.footer.is_empty()
    }
}

#[cfg(test)]
mod tests;
