//! 解析入口：解析选项、全量 `parse`、front matter 区间与独立图片识别。

use super::*;

/// 解析选项。GFM 全家桶 + 数学 + 任务列表。
pub fn parse_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_GFM
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_SUPERSCRIPT
        | Options::ENABLE_SUBSCRIPT
}

pub fn parse(src: &str) -> Doc {
    // front matter 必须在**喂给 pulldown 之前**剥掉，否则开头的 `---`
    // 会被当成分隔线。剥掉之后照样把它记成一个块，`src` 仍指向原文。
    if let Some(fm) = front_matter_span(src) {
        let rest = &src[fm.end..];
        // 整篇就是 front matter（文件末尾没有正文）时，`rest` 是空的。
        // 这时**不要**再喂给 pulldown —— 开区间 `fm.end..` 会在边界上
        // 产出一个指向 front matter 内部的幽灵段落。
        if rest.trim().is_empty() {
            let mut block = Block::new(fm.clone(), BlockKind::FrontMatter);
            block.literal = src[fm].to_string();
            return Doc {
                blocks: vec![block],
            };
        }
        let mut doc = Builder::new(src).run(
            Parser::new_ext(rest, parse_options())
                .into_offset_iter()
                .map(|(ev, r)| (ev, r.start + fm.end..r.end + fm.end)),
        );
        // 插到最前面。后面的块下标整体后移一位 —— 但 `blocks` 是**按
        // `src.start` 升序**的，插在 0 号正好保持这个不变量。
        let mut block = Block::new(fm.clone(), BlockKind::FrontMatter);
        block.literal = src[fm.clone()].to_string();
        doc.blocks.insert(0, block);
        return doc;
    }
    let parser = Parser::new_ext(src, parse_options()).into_offset_iter();
    Builder::new(src).run(parser)
}

/// 识别文件开头的 YAML front matter，返回它**覆盖的字节区间**（含两行 `---`）。
///
/// ## 判定规则（故意从严）
///
/// - 必须在**第 0 字节**就是 `---`（前面有空格或空行都不算）
/// - 必须有**闭合**的 `---`，且闭合行独占一行
/// - 中间不能有 4 个以上空行（防止把「开头一条分隔线 + 后面一大段正文」
///   误吞成一整块 front matter）
///
/// 最后一条很关键：用户打一条 `---` 分隔线下来是很常见的，后面跟着的
/// 正文可能几屏长。不加这个限制的话，那整段正文会突然变成灰色元信息块。
///
/// 返回的区间**包含**末尾闭合 `---` 所在行的换行符之前的部分，
/// 渲染时由布局层逐行处理。
pub fn front_matter_span(src: &str) -> Option<Range<usize>> {
    /// 两行 `---` 之间最多容忍多少个空行。
    ///
    /// 取 2：正常的 front matter 里不会连续空两行以上；
    /// 而「分隔线 + 正文」这种情况，正文和分隔线之间常有空行。
    const MAX_BLANK_RUN: usize = 2;

    if !src.starts_with("---") {
        return None;
    }
    // 开头这行必须只有 `---`（允许行尾空白）
    let first_nl = src.find('\n')?;
    if !src[..first_nl].trim_end().eq("---") {
        return None;
    }

    let mut pos = first_nl + 1;
    let mut blank_run = 0usize;
    while pos < src.len() {
        let line_end = src[pos..].find('\n').map_or(src.len(), |i| pos + i);
        let line = &src[pos..line_end];
        let trimmed = line.trim_end();
        if trimmed == "---" {
            // 闭合行。区间到这一行的行尾（不含换行符）。
            return Some(0..line_end);
        }
        if trimmed.trim().is_empty() {
            blank_run += 1;
            if blank_run > MAX_BLANK_RUN {
                return None;
            }
        } else {
            blank_run = 0;
        }
        pos = line_end + 1;
    }
    // 没闭合：不认。正在输入时不该整篇突然变成元信息块。
    None
}


/// 单独占一段的图片，用 CommonMark 解析器解析目标，避免括号/转义路径被截断。
pub fn standalone_image(src: &str) -> Option<String> {
    let mut image = None;
    let mut inside = false;
    for event in Parser::new_ext(src, parse_options()) {
        match event {
            Event::Start(Tag::Paragraph) | Event::End(TagEnd::Paragraph) => {}
            Event::Start(Tag::Image { dest_url, .. }) if image.is_none() => {
                image = Some(dest_url.into_string());
                inside = true;
            }
            Event::End(TagEnd::Image) => inside = false,
            Event::Text(_) | Event::Code(_) if inside => {}
            Event::Start(Tag::Emphasis | Tag::Strong)
            | Event::End(TagEnd::Emphasis | TagEnd::Strong)
                if inside => {}
            _ => return None,
        }
    }
    image
}
