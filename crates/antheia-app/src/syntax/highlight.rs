//! syntect 高亮：按代码块着色、scope → 颜色 / 字形样式（仅 `syntax` 特性）。

use super::*;

#[cfg(feature = "syntax")]
pub(crate) fn highlight(key: &CodeKey) -> HashMap<usize, Arc<[Highlight]>> {
    use std::sync::OnceLock;
    use syntect::{
        highlighting::{HighlightState, Highlighter, ThemeSet},
        parsing::{ParseState, ScopeStack, SyntaxSet},
    };
    static SYNTAX: OnceLock<SyntaxSet> = OnceLock::new();
    static THEMES: OnceLock<ThemeSet> = OnceLock::new();
    let syntax = SYNTAX.get_or_init(SyntaxSet::load_defaults_newlines);
    let themes = THEMES.get_or_init(ThemeSet::load_defaults);
    // syntect 的主题只用来**分词和拿字体样式**（粗体/斜体），
    // 颜色一律丢给 `scope_color()` 按 `Theme.syntax` 重新算。
    //
    // ## 为什么不再直接用 syntect 自带主题的颜色
    //
    // 原来这里直接用 `base16-ocean.dark` / `InspiredGitHub` 的配色，
    // 后果是**代码块和正文是两套设计体系**：暗色正文换成了 Apple 深灰
    // 体系（#1C1C1E 背景 + 系统蓝强调），代码块却还是 base16 的深蓝底，
    // 摆在一起像贴了张截图。`Theme.syntax` 那 11 个字段当时**全项目零消费**。
    //
    // 现在让代码块也吃主题色，两者终于是同一套配色了。
    let theme = &themes.themes[if key.dark {
        "base16-ocean.dark"
    } else {
        "InspiredGitHub"
    }];
    let mut out = HashMap::new();
    let Some(language) = syntax.find_syntax_by_token(&key.lang) else {
        return out;
    };
    // ⚠️ 这里**不能用 `HighlightLines`**：`highlight_line()` 只回
    // `(Style, &str)`，丢掉了 scope —— 而我们恰恰要按 scope 取主题色。
    // 所以直接下到 `ParseState` + `HighlightState` + `HighlightIterator`，
    // 每步之后读 `state.path`（公开的 `ScopeStack`）拿到当前 scope。
    let mut parse_state = ParseState::new(language);
    let highlighter = Highlighter::new(theme);
    let mut highlight_state = HighlightState::new(&highlighter, ScopeStack::new());
    let mut start = 0;
    for (i, raw) in key.source.split_inclusive('\n').enumerate() {
        let text = raw.trim_end_matches(['\r', '\n']);
        let trimmed = text.trim_start();
        let closing_len = trimmed.chars().take_while(|c| *c == key.fence).count();
        let closing = closing_len >= key.fence_len && trimmed[closing_len..].trim().is_empty();
        let Ok(ops) = parse_state.parse_line(raw, syntax) else {
            start += raw.len();
            continue;
        };
        if i > 0 && !closing {
            // ⚠️ 不用 HighlightIterator：它只回 (Style, &str)，
            // 把 scope 丢掉了 —— 而我们恰恰要按 scope 取主题色。
            // 而且它持有 &mut HighlightState，我们没法同时读
            // state.path。所以这里**自己按 ops 切分**：ops 是
            // (字节偏移, ScopeStackOp)，按偏移把这一行切成若干段，
            // 每段对应一个 scope stack，再从主题取色。
            let mut runs = Vec::new();
            let mut position = 0usize;
            for (idx, (offset, op)) in ops.iter().enumerate() {
                // 这一 op 生效前的范围是 [position, offset)
                let end = (*offset).min(text.len());
                if end > position {
                    let seg = &raw[position..end];
                    let style = style_from_path(&key.colors, &highlight_state.path);
                    runs.push(Highlight {
                        len: seg.len(),
                        color: style.0,
                        bold: style.1,
                        italic: style.2,
                    });
                    position = end;
                }
                let _ = idx;
                // 应用这一 op，更新 scope stack
                let _ = highlight_state.path.apply(op);
            }
            // 收尾：最后一个 op 之后的残段
            if position < text.len() {
                let seg = &raw[position..text.len()];
                let style = style_from_path(&key.colors, &highlight_state.path);
                runs.push(Highlight {
                    len: seg.len(),
                    color: style.0,
                    bold: style.1,
                    italic: style.2,
                });
                position = text.len();
            }
            if position >= text.len() {
                out.insert(start, Arc::from(runs));
            }
        }
        start += raw.len();
    }
    out
}

/// 从 scope stack 算出 (颜色, 粗体, 斜体)。
///
/// 颜色来自主题；粗体/斜体由**scope 语义**决定，沿用编辑器的通行约定：
/// * 注释 → 斜体（几乎所有配色都这么做，用来把注释和代码拉开）
/// * ntity.name.function / 类型名 → 粗体
/// * keyword / storage → 粗体
///
/// 不再从 syntect 主题读 ont_style —— 那个信息同样只能通过
/// HighlightIterator 拿到，而我们为了 scope 已经绕开它了。
/// 按 scope 自算反而更可控：换主题时字形样式不会跟着漂。
pub(crate) fn style_from_path(
    c: &antheia_theme::SyntaxColors,
    path: &syntect::parsing::ScopeStack,
) -> ([u8; 3], bool, bool) {
    let color = scope_color(c, path);
    let mut bold = false;
    let mut italic = false;
    for scope in path.as_slice() {
        let s = scope.build_string();
        if s.contains("comment") {
            italic = true;
        }
        if s.contains("keyword")
            || s.contains("storage")
            || s.contains("entity.name.function")
            || s.contains("entity.name.type")
            || s.contains("entity.name.class")
        {
            bold = true;
        }
    }
    (color, bold, italic)
}

/// 把一个 scope stack 映射到主题里的语法色。
///
/// 按 **最具体优先** 匹配：syntect 的 scope stack 是「父 → 子 → 孙」
/// 由粗到细排列的，越靠后越具体。所以**倒序**遍历，第一个命中的就是
/// 最贴合的那条规则。
///
/// 匹配不到就退回 `plain`（= 代码正文色），这与任何编辑器的行为一致：
/// 想不出该上什么色就不上色。
#[cfg(feature = "syntax")]
pub(crate) fn scope_color(
    c: &antheia_theme::SyntaxColors,
    path: &syntect::parsing::ScopeStack,
) -> [u8; 3] {
    let pick = |rgb: antheia_theme::Rgb| [rgb.r, rgb.g, rgb.b];
    // 倒序：从最具体的 scope 往上找
    let scopes = path.as_slice();
    for i in (0..scopes.len()).rev() {
        let s = scopes[i].build_string();
        // 顺序有讲究：`constant.numeric` 要在 `constant` 之前判，
        // `keyword.operator` 要在 `keyword` 之前判 —— 否则会被更宽的
        // 前缀先匹配走，数字变成关键字色、运算符变成关键字色。
        let hit = if s.contains("comment") {
            Some(c.comment)
        } else if s.contains("string") || s.contains("regexp") {
            Some(c.string)
        } else if s.contains("constant.numeric") || s.contains("numeric") {
            Some(c.number)
        } else if s.contains("constant") {
            Some(c.constant)
        } else if s.contains("entity.other.attribute") || s.contains("attribute") {
            Some(c.attribute)
        } else if s.contains("entity.name.function")
            || s.contains("support.function")
            || s.contains("function")
            || s.contains("method")
        {
            Some(c.function)
        } else if s.contains("entity.name.type")
            || s.contains("entity.name.class")
            || s.contains("support.type")
            || s.contains("support.class")
            || s.contains("type")
        {
            Some(c.type_name)
        } else if s.contains("keyword.operator") {
            Some(c.operator)
        } else if s.contains("keyword") || s.contains("storage") || s.contains("modifier") {
            Some(c.keyword)
        } else if s.contains("punctuation") || s.contains("meta.brace") {
            Some(c.punctuation)
        } else if s.contains("operator") {
            Some(c.operator)
        } else {
            None
        };
        if let Some(rgb) = hit {
            return pick(rgb);
        }
    }
    // 兜底：注释类插槽在 syntect 里也可能只挂在 `meta` 上，此时用
    // 主题的 plain。斜体/粗体仍由 `style` 决定，所以纯文本段落
    // 依旧保留“注释斜体”这类排版语义。
    pick(c.plain)
}
