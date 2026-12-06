//! 粘贴 HTML 时转成 Markdown（对齐 Obsidian 的 `autoConvertHtml`）。
//!
//! ## 范围
//!
//! 只做粘贴常见来源会遇到的标签：标题、段落、粗斜体、删除线、行内代码、
//! 代码块、链接、图片、无序/有序列表、引用、水平线、表格、换行、实体。
//!
//! 明确不做：CSS 样式、`<div>` 布局、脚本、自定义组件、嵌套表格。
//! 遇到不认识的标签就脱掉标签保留文字 —— 这是比「原样保留」更好的
//! 默认：用户粘一段网页，想要的是文字内容，不是那段 HTML。
//!
//! ## 为什么判定条件收得很紧
//!
//! 这是本模块最容易造成灾难的地方。用户在写 Markdown 教程时粘一段
//! `` `<div>` ``，或者粘一段 Vue 模板 —— 如果转换器擅自把它转成 Markdown，
//! 内容就被改写了。所以 [`looks_like_html`] 要求：
//!
//! 1. 去掉前导空白后以 `<` 开头
//! 2. 且至少含一个已知块级标签（`<p>` `<div>` `<h1>` `<table>` …）
//!
//! 只有 `<T>` 或 `<Foo>` 这种单个未知标签不满足条件 2，会原样粘贴。

mod convert;
mod table;

pub(crate) use convert::*;
pub(crate) use table::*;

/// 是否值得当作 HTML 处理。
pub fn looks_like_html(text: &str) -> bool {
    let t = text.trim_start();
    if !t.starts_with('<') {
        return false;
    }
    // 已知块级标签至少出现一个
    const BLOCK: &[&str] = &[
        "<p", "<div", "<h1", "<h2", "<h3", "<h4", "<h5", "<h6", "<ul", "<ol", "<li", "<table",
        "<tr", "<td", "<th", "<blockquote", "<pre", "<br", "<hr", "<span", "<strong", "<b>", "<em",
        "<i>", "<a ", "<img", "<code", "<s>", "<del",
    ];
    let lower = t.to_ascii_lowercase();
    BLOCK.iter().any(|tag| lower.contains(tag))
}

/// HTML → Markdown。不像 HTML 就返回 `None`（调用方原样粘贴）。
pub fn to_markdown(text: &str) -> Option<String> {
    if !looks_like_html(text) {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    convert(&mut out, text);
    let out = tidy(&out);
    // 转换完是空的（例如整段只有 `<script>`）就别替换
    if out.trim().is_empty() {
        None
    } else {
        Some(out)
    }
}

#[cfg(test)]
mod tests;
