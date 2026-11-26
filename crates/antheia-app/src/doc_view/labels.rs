//! 代码块语言标签与提示块标题的 shaping 与配色。

use super::*;

pub(crate) fn shape_language(
    cache: &mut ShapeCache,
    lang: &str,
    ctx: &PaintCtx,
    width: f32,
    window: &Window,
) -> Rc<Vec<WrappedLine>> {
    let key = ShapeKey {
        line: 0,
        text_hash: fnv1a(lang.as_bytes()),
        style_hash: 0,
        width: width.to_bits(),
        font_size: 12.0f32.to_bits(),
        theme_epoch: ctx.theme_epoch,
        font_epoch: ctx.fonts.epoch,
        view_mode: ctx.view_mode as u32,
        sub: u32::MAX,
    };
    if let Some(lines) = cache.get(key) {
        return lines;
    }
    let run = TextRun {
        len: lang.len(),
        font: ctx.fonts.mono.clone(),
        color: hsla(ctx.theme.text_faint),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window
        .text_system()
        .shape_text(
            SharedString::from(lang.to_string()),
            px(12.0),
            &[run],
            Some(px(width.max(1.0))),
            Some(1),
        )
        .unwrap_or_default();
    let lines = Rc::new(shaped.into_vec());
    cache.put(key, lines.clone());
    lines
}

/// 提示块的配色令牌（BACKLOG P3：不再硬编码 RGB）。
/// ≥4.5。早先这里绕过令牌手写十个 RGB 值，后果有两个：
/// 不参与逐帧插值），全屏换色时它是唯一冻在原色的东西。
pub(crate) fn callout_colors(
    kind: antheia_markdown::CalloutKind,
    ctx: &PaintCtx,
) -> antheia_theme::CalloutColors {
    use antheia_markdown::CalloutKind::*;
    match kind {
        Note => ctx.theme.callout_note,
        Tip => ctx.theme.callout_tip,
        Important => ctx.theme.callout_important,
        Warning => ctx.theme.callout_warning,
        Caution => ctx.theme.callout_caution,
        // 未收录类型：中性灰，不带语义色相（Obsidian 同款）
        Custom => ctx.theme.callout_custom,
    }
}

pub(crate) fn shape_callout_title(
    cache: &mut ShapeCache,
    kind: antheia_markdown::CalloutKind,
    title: &str,
    ctx: &PaintCtx,
    width: f32,
    window: &Window,
) -> Rc<Vec<WrappedLine>> {
    let text = title;
    let key = ShapeKey {
        line: 0,
        text_hash: fnv1a(text.as_bytes()),
        style_hash: kind as u64,
        width: width.to_bits(),
        font_size: 14f32.to_bits(),
        theme_epoch: ctx.theme_epoch,
        font_epoch: ctx.fonts.epoch,
        view_mode: ctx.view_mode as u32,
        sub: u32::MAX - 1,
    };
    if let Some(lines) = cache.get(key) {
        return lines;
    }
    let run = TextRun {
        len: text.len(),
        font: ctx.fonts.body_bold.clone(),
        color: hsla(callout_colors(kind, ctx).fg),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window
        .text_system()
        .shape_text(
            // 标题可能来自当前文档源码，必须复制到拥有所有权的字符串，
            // 不能把短生命周期的 `&str` 交给需要 `'static` 的 GPUI 文本。
            SharedString::from(text.to_string()),
            px(14.0),
            &[run],
            Some(px(width)),
            Some(1),
        )
        .unwrap_or_default();
    let lines = Rc::new(shaped.into_vec());
    cache.put(key, lines.clone());
    lines
}

/// 解析 GitHub 风格提示块的可选自定义标题：`> [!WARNING] 标题`。
/// 标题时继续使用本地化默认标题。
pub(crate) fn callout_title_from_source(raw: &str, kind: antheia_markdown::CalloutKind) -> String {
    let line = raw.lines().next().unwrap_or("").trim_start();
    let line = line.strip_prefix('>').unwrap_or(line).trim_start();
    // (默认标题, 标记后的正文)。内置五种的标记是等长前缀，字节层比较；
    // 自定义类型的名字只在源码里 —— 从 `[!` 到第一个 `]` 就是它，
    // `]` 后面的折叠标志 `-` 不算标题的一部分。
    let (default_title, rest) = match kind {
        antheia_markdown::CalloutKind::Custom => {
            let body = line.strip_prefix("[!").unwrap_or(line);
            let close = body.find(']');
            match close {
                Some(close) => {
                    let name = body[..close].trim();
                    let after = body[close + 1..].strip_prefix('-').unwrap_or(&body[close + 1..]);
                    (name.to_string(), after.trim().to_string())
                }
                // 源码里连 `]` 都没有 —— 不该发生（解析层已保证），
                // 回落到「自定义」至少不 panic。
                None => ("自定义".to_string(), String::new()),
            }
        }
        k => {
            let marker = format!("[!{}]", match k {
                antheia_markdown::CalloutKind::Note => "NOTE",
                antheia_markdown::CalloutKind::Tip => "TIP",
                antheia_markdown::CalloutKind::Important => "IMPORTANT",
                antheia_markdown::CalloutKind::Warning => "WARNING",
                antheia_markdown::CalloutKind::Caution => "CAUTION",
                antheia_markdown::CalloutKind::Custom => unreachable!(),
            });
            // 先在字节层比较 ASCII 标记，再通过 `get` 取后缀；避免源码以中文
            // 开头时直接切片落在 UTF-8 字符中间而 panic。
            let custom = line
                .as_bytes()
                .get(..marker.len())
                .filter(|prefix| prefix.eq_ignore_ascii_case(marker.as_bytes()))
                .and_then(|_| line.get(marker.len()..))
                .map(str::trim)
                .filter(|s| !s.is_empty());
            (k.label().to_string(), custom.unwrap_or_default().to_string())
        }
    };
    if rest.is_empty() {
        default_title
    } else {
        rest
    }
}
