//! PDF 内容流：把 AST 块转成 `PdfItem`（含表格绘制）。

use super::*;

/// 从自家 AST 生成「已断行的条目流」。排版从简，但结构语义要全。
pub(crate) fn build_pdf_items(
    doc: &Doc,
    source: &str,
    theme: &Theme,
    b: &mut PdfBuilder,
    content_w: f32,
    bullet: &str,
) {
    const BODY: f32 = 10.5;
    let heading_sizes = [22.0, 18.0, 16.0, 14.0, 12.5, 12.0];

    macro_rules! para {
        ($text:expr, $size:expr, $color:expr, $indent:expr, $bg:expr) => {
            for l in b.wrap($text, $size, content_w - $indent) {
                b.items.push(PdfItem::Line(PdfLine {
                    text: l,
                    size: $size,
                    color: $color,
                    indent: $indent,
                    bg: $bg,
                    heading: None,
                    keep_with_next: false,
                }));
            }
        };
    }

    /// 标题专用：**只有第一个视觉行**带 `heading` 标记。
    ///
    /// 折行的长标题会变多行，书签只该有一处、且指向第一行 ——
    /// 每行都标的话，目录里会出现好几条同名书签。
    macro_rules! heading_para {
        ($text:expr, $size:expr, $color:expr, $level:expr) => {{
            let lines = b.wrap($text, $size, content_w);
            for (i, l) in lines.into_iter().enumerate() {
                b.items.push(PdfItem::Line(PdfLine {
                    text: l,
                    size: $size,
                    color: $color,
                    indent: 0.0,
                    bg: None,
                    heading: if i == 0 { Some($level) } else { None },
                    // 标题与它后面的内容同页 —— 见 `keep_with_next` 注释
                    keep_with_next: true,
                }));
            }
        }};
    }

    for block in &doc.blocks {
        match &block.kind {
            // 脚注定义在 PDF 里按普通段落渲染，但带一条上边框和缩进 ——
            // PDF 分页后「文末」不存在，只能靠样式把它和正文区分开。
            BlockKind::Footnote { .. } => {
                b.items.push(PdfItem::Gap(8.0));
                b.items.push(PdfItem::Rule {
                    width: 24.0,
                    thickness: 0.5,
                    color: pdf_color(theme.border),
                });
                b.items.push(PdfItem::Gap(4.0));
                b.items.push(PdfItem::Line(PdfLine {
                    text: block_text(block, source),
                    size: 9.0,
                    color: pdf_color(theme.text_muted),
                    // 缩进 12pt：脚注天生比正文「退后一步」
                    indent: 12.0,
                    bg: None,
                    heading: None,
                    keep_with_next: false,
                }));
            }
            BlockKind::Toc => {
                // PDF 里的 `[toc]`：把整篇的标题列成一份缩进清单。
                //
                // 只做「纯文本清单」，不做可点击跳转 —— PDF 的页内跳转
                // 需要目标注解（`/Dest`），而标题所在页要排版时才知道，
                // 现在是边排边写页的。阅读器的书签栏（`/Outlines`，
                // 已经实现）承担了「跳转」这个职责，正文里的清单
                // 只需要让人一眼看到全文结构。
                b.items.push(PdfItem::Gap(6.0));
                let mut listed = 0usize;
                for block2 in &doc.blocks {
                    let BlockKind::Heading { level } = &block2.kind else {
                        continue;
                    };
                    let text = block_text(block2, source);
                    let text = text.trim();
                    if text.is_empty() {
                        continue;
                    }
                    listed += 1;
                    // 按级别缩进：每深一层退 14pt
                    let indent = 12.0 + (*level as f32 - 1.0).max(0.0) * 14.0;
                    b.items.push(PdfItem::Line(PdfLine {
                        text: text.to_string(),
                        size: 10.0,
                        color: pdf_color(theme.text_muted),
                        indent,
                        bg: None,
                        heading: None,
                        keep_with_next: false,
                    }));
                }
                if listed == 0 {
                    b.items.push(PdfItem::Line(PdfLine {
                        text: "（目录：本文没有标题）".to_string(),
                        size: 10.0,
                        color: pdf_color(theme.text_faint),
                        indent: 12.0,
                        bg: None,
                        heading: None,
                        keep_with_next: false,
                    }));
                }
                b.items.push(PdfItem::Gap(6.0));
            }
            BlockKind::Heading { level } => {
                let l = (*level).clamp(1, 6) as usize;
                // 标题层级用**递减的留白 + 可选的下划线**区分，
                // 而不是只靠字号 —— 纯字号层级在缩略图或小屏上分不出来。
                // 这里是本项目版式的特点之一：一级标题带一条细横线，
                // 二级带一条更短更淡的，三四级只留留白。
                b.items.push(PdfItem::Gap(if l == 1 { 16.0 } else { 11.0 }));
                if l == 1 {
                    // 一级标题**上方**画一条主色细线，作为章节的视觉起点
                    b.items.push(PdfItem::Rule {
                        width: 46.0,
                        thickness: 2.0,
                        color: pdf_color(theme.accent),
                    });
                    b.items.push(PdfItem::Gap(6.0));
                }
                heading_para!(
                    &block_text(block, source),
                    heading_sizes[l - 1],
                    pdf_color(theme.heading),
                    l as u8
                );
                b.items.push(PdfItem::Gap(4.0));
            }
            BlockKind::Paragraph => {
                let bt = source.get(block.src.clone()).unwrap_or_default();
                if bt.trim_start().starts_with("![")
                    && let Some(src) = antheia_markdown::standalone_image(bt)
                {
                    // 真嵌入位图。读不出来（文件不在、格式不支持、是远程
                    // 地址）时才退回文字占位 —— 但**占位要保留地址**，
                    // 否则用户不知道是哪张图丢了。
                    match b.image_index(&src) {
                        Some(index) => {
                            b.items.push(PdfItem::Gap(6.0));
                            b.items.push(PdfItem::Image { index });
                            b.items.push(PdfItem::Gap(6.0));
                        }
                        None => {
                            para!(
                                &format!("[图片未嵌入：{src}]"),
                                9.5,
                                pdf_color(theme.text_faint),
                                0.0,
                                None
                            );
                            b.items.push(PdfItem::Gap(4.0));
                        }
                    }
                    continue;
                }
                let text = block_text(block, source);
                if text.trim().is_empty() {
                    continue;
                }
                para!(&text, BODY, pdf_color(theme.text), 0.0, None);
                b.items.push(PdfItem::Gap(4.0));
            }
            BlockKind::ListItem {
                depth,
                marker,
                checked,
                ..
            } => {
                let indent = (*depth as f32) * 16.0;
                let prefix = match checked {
                    Some(true) => "[x] ".to_string(),
                    Some(false) => "[ ] ".to_string(),
                    None if marker.contains('.') || marker.contains(')') => {
                        format!("{marker} ")
                    }
                    None => bullet.to_string(),
                };
                let full = format!("{prefix}{}", block_text(block, source));
                let lines = b.wrap(&full, BODY, content_w - indent);
                for (i, l) in lines.iter().enumerate() {
                    b.items.push(PdfItem::Line(PdfLine {
                        text: l.clone(),
                        size: BODY,
                        color: pdf_color(theme.text),
                        indent: if i == 0 { indent } else { indent + 12.0 },
                        bg: None,
                        heading: None,
                        keep_with_next: false,
                    }));
                }
            }
            BlockKind::Quote => {
                let title = block
                    .callout
                    .map(|k| {
                        callout_custom_title(source, block).unwrap_or_else(|| k.label().to_string())
                    });
                if let Some(t) = &title {
                    let color = block.callout.map(callout_pdf_color).unwrap_or(pdf_color(theme.accent));
                    b.items.push(PdfItem::Gap(6.0));
                    para!(t, BODY, color, 12.0, None);
                }
                for (i, child) in block.children.iter().enumerate() {
                    let mut text = block_text(child, source);
                    if i == 0 && block.callout.is_some() {
                        // 掐掉标记行（自定义标题在那里）
                        let line_end = source
                            .get(block.src.clone())
                            .and_then(|s| s.find('\n'))
                            .map(|p| block.src.start + p)
                            .unwrap_or(block.src.end);
                        if child.src.start < line_end {
                            let cut = line_end.min(child.src.end);
                            if let Some(head) = source.get(child.src.start..cut) {
                                text = text.strip_prefix(head).unwrap_or(&text).to_string();
                            }
                        }
                    }
                    if text.trim().is_empty() && title.is_none() {
                        continue;
                    }
                    para!(&text, BODY, pdf_color(theme.quote_text), 14.0, None);
                }
                b.items.push(PdfItem::Gap(4.0));
            }
            BlockKind::CodeBlock { .. } => {
                let literal = if block.literal.is_empty() {
                    source
                        .get(block.src.clone())
                        .map(|s| {
                            let lines: Vec<&str> = s.lines().skip(1).collect();
                            let n = lines.len().saturating_sub(1);
                            lines[..n].join("\n")
                        })
                        .unwrap_or_default()
                } else {
                    block.literal.clone()
                };
                b.items.push(PdfItem::Gap(4.0));
                for l in literal.lines() {
                    para!(l, 9.0, pdf_color(theme.code_fg), 0.0, Some(pdf_color(theme.code_bg)));
                }
                b.items.push(PdfItem::Gap(6.0));
            }
            BlockKind::Table {
                align, has_header, ..
            } => {
                draw_pdf_table(b, block, source, theme, align, *has_header, content_w);
                b.items.push(PdfItem::Gap(6.0));
            }
            BlockKind::MathBlock => {
                para!(
                    &format!("$$ {} $$", block.literal),
                    9.5,
                    pdf_color(theme.text_muted),
                    0.0,
                    None
                );
                b.items.push(PdfItem::Gap(4.0));
            }
            BlockKind::Mermaid => {
                para!(
                    "[Mermaid 图 —— 导出为源码占位]",
                    9.5,
                    pdf_color(theme.text_faint),
                    0.0,
                    None
                );
                for l in block.literal.lines().take(12) {
                    para!(l, 9.0, pdf_color(theme.code_fg), 0.0, Some(pdf_color(theme.code_bg)));
                }
                b.items.push(PdfItem::Gap(4.0));
            }
            BlockKind::ThematicBreak => b.items.push(PdfItem::Rule {
                    width: 0.0,
                    thickness: 0.7,
                    color: pdf_color(theme.border),
                }),
            BlockKind::Html => {
                for l in block.literal.lines() {
                    para!(l, 9.0, pdf_color(theme.text_faint), 0.0, None);
                }
            }
            BlockKind::FrontMatter => {
                for l in block.literal.lines() {
                    para!(l, 9.0, pdf_color(theme.text_faint), 0.0, None);
                }
            }
            BlockKind::Blank => {}
        }
    }
}

pub(crate) fn draw_pdf_table(
    b: &mut PdfBuilder,
    block: &Block,
    source: &str,
    theme: &Theme,
    align: &[Align],
    has_header: bool,
    content_w: f32,
) {
    const BODY: f32 = 9.5;
    let pad = 5.0f32;
    let ncols = block.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
    if ncols == 0 {
        return;
    }
    // 列宽 = 各列内容最大宽 + 2*pad，封顶 45% 内容宽；超页宽整体等比压
    let mut col_w = vec![0.0f32; ncols];
    for row in &block.rows {
        for (ci, cell) in row.cells.iter().enumerate() {
            let w: f32 = cell
                .iter()
                .filter_map(|s| source.get(s.src.clone()))
                .map(|t| b.text_width(t) * BODY)
                .sum();
            col_w[ci] = col_w[ci].max(w);
        }
    }
    for w in &mut col_w {
        *w = (*w + pad * 2.0).min(content_w * 0.45);
    }
    let total: f32 = col_w.iter().sum();
    if total > content_w {
        let k = content_w / total;
        for w in &mut col_w {
            *w *= k;
        }
    }
    for row in &block.rows {
        let header = has_header && row.header;
        let size = if header { BODY + 0.5 } else { BODY };
        let color = if header {
            pdf_color(theme.heading)
        } else {
            pdf_color(theme.text)
        };
        let mut x = 0.0f32;
        for (ci, cell) in row.cells.iter().enumerate() {
            let width = col_w.get(ci).copied().unwrap_or(40.0);
            let text = cell
                .iter()
                .filter_map(|s| source.get(s.src.clone()))
                .collect::<String>();
            let lines = b.wrap(&text, size, width - pad * 2.0);
            for l in lines.iter().take(3) {
                // 按对齐落位；超 3 行截断（表格导出从简）
                let lw = b.text_width(l) * size;
                let off = match align.get(ci) {
                    Some(Align::Center) => ((width - lw) / 2.0).max(pad),
                    Some(Align::Right) => (width - lw - pad).max(0.0),
                    _ => pad,
                };
                b.items.push(PdfItem::Line(PdfLine {
                    text: l.clone(),
                    size,
                    color,
                    indent: x + off,
                    bg: None,
                    heading: None,
                    keep_with_next: false,
                }));
            }
            x += width;
        }
        b.items.push(PdfItem::Rule {
            width: 0.0,
            thickness: 0.7,
            color: pdf_color(theme.border),
        });
    }
}
