//! HTML 导出入口：`html_from_doc` 组装整页（样式、目录、正文）。

use super::*;

pub fn html_from_doc(
    doc: &Doc,
    source: &str,
    title: &str,
    theme: &Theme,
    base_dir: &std::path::Path,
) -> String {
    let mut out = String::with_capacity(source.len() * 2 + 8192);
    let css = format!(
        r#":root{{--bg:{bg};--surface:{surface};--surface-alt:{surface_alt};--text:{text};--muted:{muted};--faint:{faint};--border:{border};--accent:{accent};--code-bg:{code_bg};--code-fg:{code_fg};--inline-code-bg:{icbg};--inline-code-fg:{icfg};--quote-text:{qt};--quote-bar:{qb};--heading:{heading};--link:{link}}}
*{{box-sizing:border-box}}
body{{max-width:860px;margin:40px auto;padding:0 24px;font:16px/1.75 "HarmonyOS Sans SC",system-ui,-apple-system,"Segoe UI","Microsoft YaHei",sans-serif;background:var(--bg);color:var(--text)}}
h1,h2,h3,h4,h5,h6{{color:var(--heading);line-height:1.4;margin:1.6em 0 .6em}}
h1{{font-size:1.9em}}h2{{font-size:1.5em}}h3{{font-size:1.25em}}h4{{font-size:1.1em}}
p{{margin:.7em 0}}
a{{color:var(--link);text-decoration:none}}a:hover{{text-decoration:underline}}
code{{font-family:ui-monospace,Consolas,monospace;font-size:.9em;background:var(--inline-code-bg);color:var(--inline-code-fg);padding:.15em .4em;border-radius:4px}}
pre{{background:var(--code-bg);color:var(--code-fg);padding:14px 16px;border-radius:8px;overflow:auto;border:1px solid var(--border)}}
pre code{{background:none;color:inherit;padding:0}}
blockquote{{border-left:4px solid var(--quote-bar);margin:.8em 0;padding:.2em 1em;color:var(--quote-text);background:var(--surface-alt);border-radius:0 6px 6px 0}}
table{{border-collapse:collapse;margin:.9em 0;width:100%}}
th,td{{border:1px solid var(--border);padding:6px 10px}}
th{{background:var(--surface-alt)}}
img{{max-width:100%;border-radius:6px}}
p.img{{text-align:center}}
hr{{border:none;border-top:1px solid var(--border);margin:1.6em 0}}
del{{opacity:.75}}
.math-block{{text-align:center;margin:1em 0;overflow-x:auto}}
.mermaid{{text-align:center;margin:1em 0;overflow-x:auto}}
.math-src,.mermaid-src,.html-raw{{background:var(--surface-alt);color:var(--muted);padding:10px 14px;border-radius:8px;font-size:.85em}}
.callout{{border:1px solid var(--border);border-left-width:4px;border-radius:6px;padding:10px 14px;margin:.9em 0;background:var(--surface-alt)}}
.callout-title{{font-weight:600;margin-bottom:4px}}
.callout p:first-child{{margin-top:0}}.callout p:last-child{{margin-bottom:0}}
.callout-note{{border-left-color:#4a7dbf}}.callout-note>.callout-title{{color:#4a7dbf}}
.callout-tip{{border-left-color:#3e9b6b}}.callout-tip>.callout-title{{color:#3e9b6b}}
.callout-important{{border-left-color:#8a63c9}}.callout-important>.callout-title{{color:#8a63c9}}
.callout-warning{{border-left-color:#c08a2d}}.callout-warning>.callout-title{{color:#c08a2d}}
.callout-caution{{border-left-color:#c95f5f}}.callout-caution>.callout-title{{color:#c95f5f}}
.callout-custom{{border-left-color:#8a8a90}}.callout-custom>.callout-title{{color:#8a8a90}}
input[type=checkbox]{{accent-color:var(--accent);margin-right:.35em}}
.toc{{background:var(--surface-alt);border:1px solid var(--border);border-radius:8px;padding:14px 20px;margin:0 0 28px}}
.toc-title{{font-weight:600;color:var(--muted);margin-bottom:.5em;font-size:.9em;letter-spacing:.05em}}
.toc ul{{list-style:none;margin:.2em 0;padding-left:1.1em}}
.toc>ul{{padding-left:0}}
.toc li{{margin:.15em 0}}
.toc a{{color:var(--text);font-size:.95em}}
.toc a:hover{{color:var(--accent)}}"#,
        bg = hex(theme.bg),
        surface = hex(theme.surface),
        surface_alt = hex(theme.surface_alt),
        text = hex(theme.text),
        muted = hex(theme.text_muted),
        faint = hex(theme.text_faint),
        border = hex(theme.border),
        accent = hex(theme.accent),
        code_bg = hex(theme.code_bg),
        code_fg = hex(theme.code_fg),
        icbg = hex(theme.inline_code_bg),
        icfg = hex(theme.inline_code_fg),
        qt = hex(theme.quote_text),
        qb = hex(theme.quote_bar),
        heading = hex(theme.heading),
        // 链接文字用 `link`：对背景过 AA 的正文小字语义（黑白灰下
        // 就是比正文亮/暗一档的灰，可点性由下划线与悬停承载）。
        // `accent_text` 是 accent **色块上**的文字（对 accent 比），
        // 与背景无关，不在这里用。
        link = hex(theme.link),
    );
    out.push_str(&format!(
        "<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
<title>{}</title><style>{}</style></head><body>",
        escape_html(title),
        css
    ));
    let dark = theme.appearance == antheia_theme::Appearance::Dark;
    let mut lists = ListCtx::new();
    let mut headings = Headings::default();
    // ── 两遍渲染 ──────────────────────────────────
    //
    // 正文里可能有 `[toc]` 块，它需要**完整的标题清单**才能渲染，
    // 而清单只有扫完整篇才有。所以：
    //
    //   第一遍：只为收集标题（输出丢弃）
    //   第二遍：真正出 HTML，遇到 `[toc]` 就用第一遍的清单
    //
    // 代价是扫两遍 AST。文档是内存里的树、标题收集本身很轻，
    // 相对于导出 PDF 的耗时可以忽略 —— 不值得为此把标题清单
    // 塞进一个「先占位、后回填」的机制里（那更容易出错）。
    let has_toc = doc.blocks.iter().any(|b| matches!(b.kind, BlockKind::Toc));
    if has_toc {
        let mut discard = String::new();
        let mut pre = Headings::default();
        let mut pre_lists = ListCtx::new();
        for block in &doc.blocks {
            push_block(
                &mut discard,
                block,
                source,
                theme,
                dark,
                &mut pre_lists,
                base_dir,
                &mut pre,
            );
        }
        headings = pre;
        lists = ListCtx::new();
    }
    let mut body = String::new();
    for block in &doc.blocks {
        push_block(
            &mut body,
            block,
            source,
            theme,
            dark,
            &mut lists,
            base_dir,
            &mut headings,
        );
    }
    lists.close_all(&mut body);
    // 文档里写了 `[toc]` 就**不再**自动前置一份目录 —— 那会出现两份。
    // 位置由用户决定：`[toc]` 在正文中间，目录就在正文中间。
    if !has_toc {
        let toc = headings.to_html(3);
        out.push_str(&toc);
    }
    out.push_str(&body);
    out.push_str("</body></html>");
    out
}
