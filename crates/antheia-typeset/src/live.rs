// 移植自 Winc（https://github.com/DEEIX-AI/Winc，Apache-2.0 License），原文件 crates/winc-typeset/src/lib.rs；按职责拆分。

use super::*;

/// 可编辑的预览中光标所在的叶子块：不排版，显示原文。
pub struct Raw {
    /// 所在顶层块现在的原文（从块的起点起，含解析之后的修改）。
    pub block: Arc<str>,
    /// 叶子块在 `block` 中的范围。
    pub leaf: std::ops::Range<usize>,
    /// 叶子块不含其后空行时的终点（相对顶层块，按当前文字）。
    ///
    /// 光标位于叶子块之后的空行上时，`leaf` 延伸到光标所在行；判断块是否属于该叶子块时与该
    /// 终点比较，空行生成的空段落不落入叶子块。
    pub parsed_end: usize,
    /// 顶层块内解析之后的改动（相对顶层块）：块里记下的原文位置来自解析结果，据此换算为当前
    /// 文字中的位置。
    pub drift: Drift,
    /// 已经显示过：同一个叶子块里排出的其余块（HTML 块里的几段、表格的其余单元格）不再显示。
    pub done: bool,
    /// 光标在 `block` 中的位置：表格只把光标所在的单元格显示为原文。
    pub caret: usize,
    /// 叶子块的种类，决定原文的显示方式。
    pub kind: RawKind,
    /// 输入法正在组合的文字（仅限正文），排入光标所在的行，见 `reveal`。
    pub preedit: Option<Arc<str>>,
}

/// 显示原文的叶子块的种类。
#[derive(Clone, PartialEq, Eq)]
pub enum RawKind {
    /// 段落、标题：按排版显示，只显示光标接触到的标记，见 `reveal`。
    Prose,
    /// 围栏代码块、公式（`$$`）：放入代码框按语言着色，围栏行只在光标位于其上时显示；
    /// 公式和 mermaid 图的下方另外绘制渲染结果。
    Fenced(Box<str>),
    /// HTML 块：放入代码框按 HTML 着色，下方另外绘制渲染结果。
    Html,
    /// 其余块：使用等宽字体，按 Markdown 着色。
    Plain,
}

impl Raw {
    /// 光标位于 `block` 的 `caret` 处，所在的叶子块为 `leaf`，不含其后空行时的终点为
    /// `parsed_end`，解析之后的改动为 `drift`；`prose` 表示正文。
    pub fn new(
        block: Arc<str>,
        leaf: std::ops::Range<usize>,
        parsed_end: usize,
        drift: Drift,
        caret: usize,
        prose: bool,
        preedit: Option<Arc<str>>,
    ) -> Raw {
        let mut raw = Raw {
            block,
            parsed_end: parsed_end.max(leaf.start),
            drift,
            leaf,
            done: false,
            caret,
            kind: RawKind::Plain,
            preedit,
        };
        raw.kind = if prose { RawKind::Prose } else { raw.guess() };
        raw
    }

    /// 按叶子块原文的第一行识别其种类（仅用于非正文的块）。
    pub fn guess(&self) -> RawKind {
        let text = self.block.get(self.leaf.clone()).unwrap_or_default();
        let first = text.split('\n').next().unwrap_or_default();
        let line = first.trim_start_matches(' ');
        if first.len() - line.len() > 3 {
            return RawKind::Plain;
        }
        if let Some(info) = ["```", "~~~"].iter().find_map(|f| line.strip_prefix(f)) {
            let info = info.trim_start_matches(['`', '~']).trim();
            let lang = info.split_whitespace().next().unwrap_or_default();
            return RawKind::Fenced(lang.into());
        }
        if line.starts_with("$$") {
            return RawKind::Fenced("latex".into());
        }
        if line.starts_with('<') {
            return RawKind::Html;
        }
        RawKind::Plain
    }
}

/// 可编辑的预览中光标所在的单元格：第几行（解析出的行，不含表头下面那一行）、第几列，和这一格
/// 两个 `|` 之间的原文在顶层块中的范围。
pub type LiveCell = (usize, usize, std::ops::Range<usize>);

/// [`Cx::raw_state`] 的结果：块不在光标所在的叶子块里、显示原文、或者原文已经显示过。
pub(crate) enum RawState {
    Laid,
    Show,
    Skip,
    /// 光标所在的段落、标题：按排版显示，只显示光标接触到的标记。
    ///
    /// 规则见 `antheia_md::reveal`。光标位于段落之后的空行上时，
    /// 这些空行（原文起点，相对顶层块）各排一行，供光标定位。
    Reveal(Box<Block>, Vec<usize>),
    /// 光标在代码块、分隔线等之后的空行上：块照常排版，其下为这些空行各排一行。
    After(Vec<usize>),
    /// 光标所在的分隔线，见 [`Cx::raw_rule`]。
    Rule,
}

/// `line` 是否为代码块或公式的围栏（三个以上的反引号或波浪号，或 `$$`）。
pub(crate) fn is_fence(line: &str) -> bool {
    let line = line.trim();
    ["```", "~~~", "$$"].iter().any(|f| line.starts_with(f))
}

/// 返回围栏代码块原文 `text` 中两行围栏之间的代码；还没有结尾围栏时到末尾为止。
pub(crate) fn fenced_code(text: &str) -> &str {
    let body = text.split_once('\n').map_or("", |(_, body)| body);
    match body.rsplit_once('\n') {
        Some((code, last)) if is_fence(last) => code,
        None if is_fence(body) => "",
        _ => body,
    }
}

/// 返回光标位于叶子块内容之后的空行上时需要排版的空行（原文起点，相对顶层块）。
///
/// 范围从内容之后的第一行到光标所在的行；在块末尾按回车后，光标位于这些行上。
pub(crate) fn blanks(raw: &Raw) -> Vec<usize> {
    let text = raw.block.get(raw.leaf.clone()).unwrap_or_default();
    let caret = raw.caret.saturating_sub(raw.leaf.start).min(text.len());
    let content = text.trim_end().len();
    match text[content..].find('\n').map(|n| content + n + 1) {
        Some(first) if caret >= first => std::iter::once(first)
            .chain(
                text[first..caret]
                    .match_indices('\n')
                    .map(|(n, _)| first + n + 1),
            )
            .map(|at| raw.leaf.start + at)
            .collect(),
        _ => Vec::new(),
    }
}

/// 返回光标所在的段落、标题按当前原文生成的块（见 `antheia_md::reveal`）、
/// 光标位于其后的空行上时需要排版的空行（原文起点，相对顶层块），以及组字是否已排入该块。
pub(crate) fn reveal(raw: &Raw) -> (Block, Vec<usize>, bool) {
    let text = raw.block.get(raw.leaf.clone()).unwrap_or_default();
    let caret = raw.caret.saturating_sub(raw.leaf.start).min(text.len());
    // 内容含最后一行末尾的空格，不含其后的空行。
    let end = text.trim_end().len();
    let content = end + text[end..].find(['\n', '\r']).unwrap_or(text.len() - end);
    let blanks = blanks(raw);
    let at = (caret <= content).then_some(caret);
    let preedit = raw.preedit.as_deref().filter(|_| at.is_some());
    let mut block = antheia_md::reveal::reveal(&text[..content], at, preedit);
    if let Block::Paragraph(inline) | Block::Heading(_, inline) = &mut block {
        inline.source = raw.leaf.start;
    }
    (block, blanks, preedit.is_some())
}
