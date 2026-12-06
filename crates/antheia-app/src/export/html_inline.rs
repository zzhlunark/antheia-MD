//! HTML 行内输出：提示块标题、列表上下文、行内片段、链接与图片（data URI / base64）。

use super::*;

/// 提示块的自定义标题：源码第一行 `> [!NOTE] 标题` 里 `]` 之后的文本。
/// 没写就是 `None`，调用方回落到分类中文标题。折叠标志 `]-` 不算
/// 标题的一部分 —— 剥掉行首的 `-` 再看。
pub(crate) fn callout_custom_title(source: &str, block: &Block) -> Option<String> {
    let line = source.get(block.src.clone())?.lines().next()?;
    let open = line.find("[!")?;
    let close = line[open..].find(']')? + open;
    let after = line[close + 1..].strip_prefix('-').unwrap_or(&line[close + 1..]);
    let title = after.trim();
    (!title.is_empty()).then(|| title.to_string())
}

/// 提示块的第一个子块里，落在标记行（含标题文本）内的行内片段要去掉，
/// 否则导出的正文会把标题再渲染一遍。
pub(crate) fn strip_callout_marker_line(spans: &[InlineSpan], source: &str, block: &Block) -> Vec<InlineSpan> {
    let first_line_end = source
        .get(block.src.clone())
        .and_then(|s| s.find('\n'))
        .map(|i| block.src.start + i)
        .unwrap_or(block.src.end);
    let Some(first) = spans.first() else {
        return Vec::new();
    };
    if first.src.start >= first_line_end {
        return spans.to_vec();
    }
    spans
        .iter()
        .filter_map(|s| {
            if s.src.end <= first_line_end {
                return None;
            }
            let mut clipped = s.clone();
            clipped.src.start = first_line_end;
            Some(clipped)
        })
        .collect()
}

// ═══════════════════════════════════════════════════════════════
//  HTML 导出
// ═══════════════════════════════════════════════════════════════

/// 列表的开合状态。栈里每层 = 一个开着的 `<ul>`/`<ol>` 及其 `<li>` 是否未闭合。
pub(crate) struct ListCtx {
    stack: Vec<(bool, bool)>,
}

impl ListCtx {
    pub(crate) fn new() -> Self {
        Self { stack: Vec::new() }
    }

    fn close_one(&mut self, out: &mut String) {
        if let Some((_, open)) = self.stack.pop() {
            if open {
                out.push_str("</li>");
            }
            out.push_str("</ul>");
        }
    }

    pub(crate) fn close_all(&mut self, out: &mut String) {
        while !self.stack.is_empty() {
            self.close_one(out);
        }
    }

    /// 栈里第 i 层对应「深度为 i 的项所在的列表」—— 开列表的时机由
    /// 第一个落到该深度的项决定，而不是假设祖先列表已经存在。
    pub(crate) fn push_item(&mut self, out: &mut String, depth: u8, ordered: bool) {
        // 过深的层级整段收掉
        while self.stack.len() > depth as usize + 1 {
            self.close_one(out);
        }
        // 当前最深一层就是本深度的列表：换序列类型就关掉重开；
        // 同层上一项还开着则先闭合
        if self.stack.len() == depth as usize + 1
            && let Some((ord, open)) = self.stack.last_mut()
        {
            if *ord != ordered {
                self.close_one(out);
            } else if *open {
                out.push_str("</li>");
                *open = false;
            }
        }
        // 补齐到本深度（含本层列表本身）
        while self.stack.len() < depth as usize + 1 {
            out.push_str(if ordered { "<ol>" } else { "<ul>" });
            self.stack.push((ordered, false));
        }
        if let Some((_, open)) = self.stack.last_mut()
            && !*open
        {
            out.push_str("<li>");
            *open = true;
        }
    }
}

/// 行内片段 → HTML。链接目标从**源码**里反查：span 覆盖的是 `[text]`
/// 里的 text，它后面紧跟的 `](url)` 就是地址。
pub(crate) fn push_inlines(out: &mut String, spans: &[InlineSpan], source: &str, theme: &Theme) {
    for span in spans {
        let text = source.get(span.src.clone()).unwrap_or_default();
        if span.style.code {
            out.push_str("<code>");
            out.push_str(&escape_html(text));
            out.push_str("</code>");
            continue;
        }
        if span.style.math {
            let latex = text.trim_matches('$');
            match antheia_math::render_inline_svg(
                latex,
                16.0,
                [theme.text.r, theme.text.g, theme.text.b],
            ) {
                Ok(f) => {
                    out.push_str("<span class=\"inline-math\" style=\"vertical-align:middle\">");
                    out.push_str(&f.svg);
                    out.push_str("</span>");
                }
                Err(_) => out.push_str(&escape_html(text)),
            }
            continue;
        }
        let mut wrapped = String::new();
        if span.style.bold {
            wrapped.push_str("<strong>");
        }
        if span.style.italic {
            wrapped.push_str("<em>");
        }
        if span.style.strike {
            wrapped.push_str("<del>");
        }
        if span.style.sup {
            wrapped.push_str("<sup>");
        }
        if span.style.sub {
            wrapped.push_str("<sub>");
        }
        if span.style.highlight {
            wrapped.push_str("<mark>");
        }
        // HTML 实体在导出时解码：pulldown 把 `&amp;` 原样吐出来，不解码
        // 的话 PDF/HTML 里显示的是一串实体名而不是符号本身。
        // 这里是导出路径，不涉及「源码字节 ↔ 显示字符」的对应关系
        // （那套映射只在编辑器里有效），所以可以放心替换。
        let text = crate::entities::decode(text).unwrap_or_else(|| text.to_string());
        let mut body = escape_html(&text);
        if span.style.link
            && let Some(url) = link_target(source, span.src.end)
        {
            body = format!("<a href=\"{}\">{}</a>", escape_html(&url), body);
        }
        wrapped.push_str(&body);
        if span.style.highlight {
            wrapped.push_str("</mark>");
        }
        if span.style.sub {
            wrapped.push_str("</sub>");
        }
        if span.style.sup {
            wrapped.push_str("</sup>");
        }
        if span.style.strike {
            wrapped.push_str("</del>");
        }
        if span.style.italic {
            wrapped.push_str("</em>");
        }
        if span.style.bold {
            wrapped.push_str("</strong>");
        }
        out.push_str(&wrapped);
    }
}

/// `[text](url)` 的 url。span 结束处应紧跟 `](`，找不到就不当链接。
pub(crate) fn link_target(source: &str, after: usize) -> Option<String> {
    let rest = source.get(after..)?;
    let rest = rest.trim_start();
    let rest = rest.strip_prefix("](")?;
    let end = rest.find(|c| c == ')' || c == '\n')?;
    let url = rest[..end].trim();
    (!url.is_empty()).then(|| url.to_string())
}

pub(crate) fn push_image(out: &mut String, block: &Block, source: &str, alt: &str, base_dir: &std::path::Path) {
    let block_text = source.get(block.src.clone()).unwrap_or_default();
    let Some(src) = antheia_markdown::standalone_image(block_text) else {
        return;
    };
    // 本地图片转成 `data:` URI 内嵌进 HTML。
    //
    // **为什么**：导出的 HTML 用的是相对路径 `src="img/a.png"`，
    // 把 .html 单独发给别人、或者移动位置，图就全裂了。
    // 内嵌成 data URI 之后这个文件是**自包含**的 —— 一个文件带走全部内容，
    // 这正是「导出」这个动作大多数时候想要的语义。
    //
    // 远程地址（http/https）保持原样不动：那些地址本来就是可用的，
    // 而且下载它们需要网络和异步（导出是同步的）。
    let is_remote = src.starts_with("http://") || src.starts_with("https://");
    let embedded = if is_remote {
        None
    } else {
        resolve_image_path(base_dir, &src)
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| data_uri(&src, &bytes))
    };
    match embedded {
        Some(uri) => out.push_str(&format!(
            "<p class=\"img\"><img src=\"{}\" alt=\"{}\" loading=\"lazy\"></p>",
            uri,
            escape_html(alt)
        )),
        // 读不出来就保持原样（相对路径仍然可能对，比如 HTML 就写在文档旁边）
        None => out.push_str(&format!(
            "<p class=\"img\"><img src=\"{}\" alt=\"{}\" loading=\"lazy\"></p>",
            escape_html(&src),
            escape_html(alt)
        )),
    }
}

/// 把文件字节包成 `data:` URI。
///
/// MIME 按**后缀**给（这里没有别的线索）：认不出的后缀用
/// `application/octet-stream` —— 浏览器多半还是能靠内容嗅探显示出来，
/// 而给一个错的 `image/png` 反而更糟。
///
/// 只处理图片类后缀。非图片（比如 `.pdf`）返回 `None`，
/// 让调用方退回原路径 —— 一个几 MB 的 PDF 内嵌成 data URI 没有意义。
pub(crate) fn data_uri(src: &str, bytes: &[u8]) -> Option<String> {
    let ext = std::path::Path::new(src)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        _ => return None,
    };
    Some(format!("data:{mime};base64,{}", base64(bytes)))
}

/// 标准 base64（RFC 4648，带 `=` 填充）。
///
/// 自己写十几行而不是引 `base64` crate：这个项目对多一个依赖是谨慎的
/// （见 Cargo.toml 里 ttf-parser 那条注释），而这里只有一处要用，
/// 且 base64 是**不会变**的格式。
pub(crate) fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        // 不足 3 字节时补 `=`，否则解码器会多吐字节
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}
