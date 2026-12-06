//! 行内 run 构建器：样式片段、marker gap 与左右定界符长度。

use super::*;

/// 逐段构建 text 与 runs，并记录所有被剔除的 gap。
pub(crate) struct Builder {
    pub(crate) mode: MarkerMode,
    pub(crate) out: String,
    pub(crate) runs: Vec<RunSpec>,
    pub(crate) gaps: Vec<Gap>,
    /// 已处理到的源码位置
    pub(crate) cursor: usize,
    /// 光标所在的源码偏移（`None` = 不知道，或光标不在这一行）。
    ///
    /// 用来决定**行内**标记（`**粗**` 的星号、`` `码` `` 的反引号）要不要露：
    /// 只有在光标真正进入那一段时才露。整行都露是不对的 —— 一行里常有
    /// 好几个行内片段，全露出来等于把这一行变回源码，而用户只想编辑
    /// 当前那一个。
    ///
    /// **只在光标行上才是 `Some`**：非光标行连块首标记都不露，行内标记
    /// 更不该露。调用方负责这个判断（见 [`Self::caret_on_this_line`]）。
    pub(crate) caret: Option<usize>,
    /// 这条物理行是不是光标所在的行。
    ///
    /// 与 `mode` 分开：`mode` 说的是「块首标记露不露」，而光标行上
    /// 块首标记会露（`mode = Visible`），但**行内**标记仍要按片段细分。
    pub(crate) caret_on_this_line: bool,
}

impl Builder {
    /// 这个行内片段的标记该不该露？
    ///
    /// 三条规则，按顺序：
    /// 1. 源码视图（`All`）：全露。
    /// 2. 不是光标所在行：全藏。非光标行连 `#` 都不露。
    /// 3. 光标行：光标落在这段（含两侧标记）里才露。
    ///    不知道光标位置时退化成全露（保持旧行为，免得「什么都不露」）。
    #[inline]
    fn shows_inline_markers(&self, start: usize, end: usize) -> bool {
        if self.mode == MarkerMode::All {
            return true; // 源码视图
        }
        if !self.caret_on_this_line {
            return false;
        }
        match self.caret {
            Some(c) => start <= c && c <= end,
            None => true,
        }
    }

    /// 处理一段行首标记。返回标记之后的源码位置。
    /// 可见时当普通 marker 文字，不可见时记一条 gap。
    pub(crate) fn lead_marker(&mut self, src: &str, from: usize, to: usize, mode: MarkerMode) -> usize {
        let to = to.min(src.len());
        if to <= from {
            return from;
        }
        if mode.show() {
            if let Some(t) = src.get(from..to) {
                self.push(t, SpanKind::Marker, InlineStyle::NONE);
            }
        } else {
            self.gap(from..to);
        }
        self.cursor = to;
        to
    }

    pub(crate) fn push(&mut self, s: &str, kind: SpanKind, style: InlineStyle) {
        if s.is_empty() {
            return;
        }
        if let Some(last) = self.runs.last_mut()
            && last.kind == kind
            && last.style == style
            && !style.math
        {
            last.len += s.len();
        } else {
            self.runs.push(RunSpec {
                len: s.len(),
                kind,
                style,
            });
        }
        self.out.push_str(s);
    }

    pub(crate) fn gap(&mut self, r: Range<usize>) {
        let at = self.out.len();
        self.gaps.push(Gap { src: r, at });
    }

    /// 一个带样式的行内片段，连同它左右的标记。
    pub(crate) fn push_span(&mut self, src: &str, sp: &InlineSpan, line: &Range<usize>, base: SpanKind) {
        let start = sp.src.start.clamp(line.start, line.end);
        let end = sp.src.end.clamp(start, line.end);

        // **顺序至关重要**：必须先算出左侧标记的起点，再补前面的普通文字。
        // 反过来（先补文字再剥标记）会把 `**` 当普通文字推进 text 里 ——
        // 症状是屏幕上冒出 `**粗`，而这正是整套方案要消灭的东西。
        // 光标在这段里**才**露标记：一行里常有多个行内片段，全露等于把
        // 这一行变回源码，而用户只想编辑当前那一个（Obsidian 的观感）。
        // 判据含两侧的标记本身 —— 光标停在 `**` 与文字之间时也该露，
        // 否则用户没法知道自己在什么的边界上。
        let left_n = left_marker_len(src, start, sp.style).unwrap_or(0);
        let right_n = right_marker_len(src, end, sp.style).unwrap_or(0);
        // 判据是 `show`，**不是** `mode`：光标行上 `mode` 是 `Visible`
        // （因为块首标记要露），但行内标记仍要按「光标在不在这一段」细分。
        // 第一版这里写的是 `self.mode == Hidden`，于是光标行上恒为
        // 可见 —— 整行还是一起亮，白改。
        let show = self.shows_inline_markers(start - left_n, end + right_n);
        let left = if show { 0 } else { left_n };
        let content_start = start.saturating_sub(left);

        // 标记之前的普通文字（例如 `a **b**` 的 `a `）
        if content_start > self.cursor {
            if let Some(t) = src.get(self.cursor..content_start) {
                self.push(t, base, InlineStyle::NONE);
            }
            self.cursor = content_start;
        }

        // 左侧标记
        if left > 0 && start >= self.cursor {
            self.gap(start - left..start);
        }

        // 内容
        if let Some(t) = src.get(start..end) {
            let kind = if sp.style.code {
                SpanKind::InlineCode
            } else {
                base
            };
            self.push(t, kind, sp.style);
        }
        self.cursor = end;

        // 右侧标记
        if !show && right_n > 0 {
            self.gap(end..end + right_n);
            self.cursor = end + right_n;
        }
    }

    /// 补上最后一个 span 之后的普通文字。
    ///
    /// 行尾空白必须成 gap 而不是普通文字：否则两空格换行会被算进 text，
    /// 光标能停在它中间，而那里屏幕上什么都没有。
    pub(crate) fn push_tail(&mut self, src: &str, line: &Range<usize>, base: SpanKind) {
        if self.cursor >= line.end {
            return;
        }
        if let Some(t) = src.get(self.cursor..line.end) {
            let only_ws = t.trim().is_empty();
            if self.mode.show() || !only_ws {
                self.push(t, base, InlineStyle::NONE);
            } else {
                self.gap(self.cursor..line.end);
            }
        }
        self.cursor = line.end;
    }

    /// 兜底：保证 runs 盖满全文。
    ///
    /// gpui 那边少一段不会报错，只会安静地少画几个字节 —— 必须在自测里堵住。
    pub(crate) fn finish_runs(&mut self, text_len: usize) -> Vec<RunSpec> {
        let covered: usize = self.runs.iter().map(|r| r.len).sum();
        if covered < text_len {
            self.runs.push(RunSpec {
                len: text_len - covered,
                kind: SpanKind::Plain,
                style: InlineStyle::NONE,
            });
        }
        std::mem::take(&mut self.runs)
    }
}

/// 内容片段左侧的标记字节数。
///
/// pulldown-cmark 已经判定这是粗体/斜体/行内代码，所以标记一定存在，
/// 只需要确定它有几个字节：紧贴内容左侧的同类连续字符。
pub(crate) fn left_marker_len(src: &str, content_start: usize, style: InlineStyle) -> Option<usize> {
    let before = src.get(..content_start)?;
    let last = before.chars().last()?;
    let delim: &[char] = if style.bold || style.italic {
        if last != '*' && last != '_' {
            return None;
        }
        &['*', '_']
    } else if style.strike {
        if last != '~' {
            return None;
        }
        &['~']
    } else if style.code {
        if last != '`' {
            return None;
        }
        &['`']
    } else if style.math {
        if last != '$' {
            return None;
        }
        &['$']
    } else if style.highlight {
        // `==文字==` 的左标记是 `==`。
        //
        // 漏了这一支的后果不是「高亮不明显」，而是**标记原样显示**：
        // 用户点工具栏的高亮按钮，屏幕上看到的是 `==文字==`，完全
        // 看不出加了个样式 —— 与按钮的承诺不符。
        if last != '=' {
            return None;
        }
        &['=']
    } else if style.sup {
        // `x^2^` 的左标记是 `^`（GFM 上标，需开启 ENABLE_SUPERSCRIPT）
        if last != '^' {
            return None;
        }
        &['^']
    } else if style.sub {
        // `H~2~O` 的左标记是 `~`（GFM 下标）。
        // 与删除线的 `~~` 不冲突：pulldown 已经判定好是哪个样式了。
        if last != '~' {
            return None;
        }
        &['~']
    } else if style.link {
        if before.ends_with("![") {
            return Some(2); // 图片：多一个 `!`
        }
        if last == '[' {
            return Some(1);
        }
        return None;
    } else if style.footnote {
        // `[^1]`：左标记是 `[^`（2 字节）。
        //
        // 藏掉之后正文里只看到上标的 `1`，和 GitHub / Typora 一致。
        // `^` 不能少 —— 只藏 `[` 会露出一个孤零零的 `^`。
        if before.ends_with("[^") {
            return Some(2);
        }
        return None;
    } else {
        return None;
    };
    let run = before
        .chars()
        .rev()
        .take_while(|c| delim.contains(c))
        .count();
    (run > 0).then_some(run)
}

/// 内容片段右侧的标记字节数。
pub(crate) fn right_marker_len(src: &str, content_end: usize, style: InlineStyle) -> Option<usize> {
    let after = src.get(content_end..)?;
    if style.link {
        // `](url)` 或 `](url "title")`，括号要配平。
        // 用户正在输入时括号常常没配平 → 只吃掉 `]`，剩下的当普通文字。
        if !after.starts_with(']') {
            return None;
        }
        let rest = &after[1..];
        if !rest.starts_with('(') {
            return Some(1);
        }
        let mut depth = 0i32;
        for (i, c) in rest.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(1 + i + c.len_utf8());
                    }
                }
                _ => {}
            }
        }
        return Some(1);
    }
    // `[^1]` 的右标记是 `]`。只有脚注样式才认，否则正文里独立的
    // `]` 也会被吞掉 —— 那会让列表 `[x]` 之类的内容缺字。
    if style.footnote {
        return after.starts_with(']').then_some(1);
    }
    let delim: &[char] = if style.bold || style.italic {
        &['*', '_']
    } else if style.strike {
        &['~']
    } else if style.code {
        &['`']
    } else if style.math {
        &['$']
    } else if style.highlight {
        // 右标记同样是 `==`（见 `left_marker_len` 的说明）。
        &['=']
    } else if style.sup {
        &['^']
    } else if style.sub {
        &['~']
    } else {
        return None;
    };
    let run = after.chars().take_while(|c| delim.contains(c)).count();
    (run > 0).then_some(run)
}
