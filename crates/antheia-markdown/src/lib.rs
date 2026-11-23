//! Markdown → 块模型，每个块携带**源码字节区间**。
//!
//! 为什么必须带字节区间：整套 WYSIWYG 的坐标系是字节偏移，不是行号。
//! 没有 `src`，就无法把「光标在这个字符后面」翻译回「这是哪个块的哪个标记」，
//! 也就没法做增量重解析与 marker 隐形。
//!
//! 铁律：本 crate 不依赖 gpui、不依赖文件 IO。

use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    None,
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
    /// 未收录的类型（`> [!FOO]`）。Obsidian 的行为：照样按提示块渲染，
    /// 走中性配色。**名字不进枚举** —— 保持 Copy，标题从源码第一行
    /// 提取（`callout_title_from_source` / 导出侧同款），需要它的只有
    /// 「显示」这一层。
    Custom,
}

/// 普通代码块的正文可由源码区间按需读取，AST 不必再常驻一份完整副本。
/// 小块仍保留 `literal` 以兼容已有调用方；超大代码块留空，避免打开大文档
/// 时代码正文在 Rope、源码快照和 AST 中各占一份。
const MAX_CODE_LITERAL_BYTES: usize = 32 * 1024;
/// 超大 Mermaid 源码不做图形预览：复杂图会让解析与栅格化的临时内存无界增长，
/// 编辑器仍可按原文编辑与保存。
const MAX_MERMAID_LITERAL_BYTES: usize = 1024 * 1024;

impl CalloutKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Note => "备注",
            Self::Tip => "提示",
            Self::Important => "重要",
            Self::Warning => "警告",
            Self::Caution => "注意",
            // 自定义类型的标题永远从源码提取（类型名本身），这个兜底
            // 只在源码里连名字都提不出来时才可能被走到。
            Self::Custom => "自定义",
        }
    }
}

impl From<pulldown_cmark::BlockQuoteKind> for CalloutKind {
    fn from(kind: pulldown_cmark::BlockQuoteKind) -> Self {
        use pulldown_cmark::BlockQuoteKind as K;
        match kind {
            K::Note => Self::Note,
            K::Tip => Self::Tip,
            K::Important => Self::Important,
            K::Warning => Self::Warning,
            K::Caution => Self::Caution,
        }
    }
}

/// 块的类型。刻意与 pulldown-cmark 的 Tag 解耦 —— 上游一改标签名，
/// 这个枚举不用动。
#[derive(Clone, PartialEq, Debug)]
pub enum BlockKind {
    /// 标题，level 1..=6
    Heading {
        level: u8,
    },
    Paragraph,
    /// 列表项。`depth` 是嵌套层级（0 起）。
    ListItem {
        depth: u8,
        ordered: bool,
        marker: String,
        checked: Option<bool>,
    },
    /// 引用容器（一个连续的 `> ...` 段）
    Quote,
    /// 围栏代码块。`fence` 记录用的是 ``` 还是 ~~~，长度是多少，
    /// 因为闭合围栏要与开启处匹配，而输入过程中常常不闭合。
    CodeBlock {
        lang: Option<String>,
        fence: char,
        fence_len: usize,
        closed: bool,
        /// 块源码的内容哈希（解析时算一次）。增量解析复用未变块的
        /// `Block`，这个值跟着一起复用 —— 下游（语法高亮的缓存键）
        /// 靠它判「这块代码改没改」，不必每个按键重哈希整段代码。
        chash: u64,
    },
    Table {
        align: Vec<Align>,
        has_header: bool,
    },
    /// `$$...$$` 数学块
    MathBlock,
    /// mermaid 围栏（```` ``` ````）
    Mermaid,
    /// 脚注定义：`[^id]: 内容`。
    ///
    /// 单独一种块而不是当普通段落，是因为它**不属于正文流**：
    /// 渲染时要在文末汇总成「脚注区」，正文里那几行 `[^1]: ...`
    /// 不该出现在 reading flow 中间。
    Footnote {
        /// 脚注标识（不含 `[^` 与 `]:`），如 `1`、`note`
        id: String,
    },
    /// `[toc]` 自动目录。
    ///
    /// ## 为什么要单独一种块
    ///
    /// 不单独标出来的话它就是一行普通文字 `[toc]`，编辑器里显示成
    /// 光秃秃五个字符，用户看不出「这里会自动生成目录」。
    ///
    /// 标出来之后：
    /// - 编辑器里渲染成一个只读的目录块（条目由本文的标题实时算出）
    /// - 光标仍能进去（可删可写），但不提供行内编辑 —— 目录内容是
    ///   派生出来的，改它没有意义
    ///
    /// 判定见 [`is_toc_line`]：整段只有一个 `[toc]`（大小写不敏感，
    /// 允许前后空白）。
    Toc,
    /// `---` / `***` / `___`
    ThematicBreak,
    /// 原始 HTML。整块当作文本，不解释。
    Html,
    /// YAML front matter：文件**最开头**被 `---` 夹住的那一段。
    ///
    /// ## 为什么要单独一种块
    ///
    /// 不剥离的话 pulldown 会把开头的 `---` 当成 `ThematicBreak`、把
    /// 中间的 `title: xxx` 当成普通段落 —— 于是 front matter 在编辑器里
    /// 显示成「一条分隔线 + 几行没人看得懂的 key: value」。
    ///
    /// 剥离之后：
    /// - 它**仍然是文档的一部分**（`src` 覆盖原文，编辑、撤销、保存都正常）
    /// - 渲染成一块独立的、等宽的「元信息」区，与正文视觉上分开
    /// - 不含任何行内解析（`title: **x**` 不该被当成粗体）
    ///
    /// 判定条件见 [`front_matter_span`]：必须在**第 0 字节**开始，
    /// 必须有闭合的 `---`。不闭合就不认（正在输入的时候不应该整篇变色）。
    FrontMatter,
    /// 空行 —— 保留它，因为 Enter 拆块要靠它定位。
    Blank,
}

/// 行内样式。位标记，可叠加（`**粗斜体**`）。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct InlineStyle {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    /// 行内代码 / 围栏代码
    pub code: bool,
    /// 链接的 `[text]` 部分
    pub link: bool,
    /// 数学 `$...$`
    pub math: bool,
    pub sup: bool,
    pub sub: bool,
    /// 高亮 `==文字==`（Typora 1.6 / Obsidian 的点选高亮）
    /// `==xx==` 高亮
    pub highlight: bool,
    /// `[^1]` 脚注引用 / 脚注区内容。
    ///
    /// 渲染时画成上标小字：这是 Typora、GitHub 一致的约定，
    /// 用户看到 `¹` 就知道可以跳转看注释。
    pub footnote: bool,
}

impl InlineStyle {
    pub const NONE: InlineStyle = InlineStyle {
        bold: false,
        italic: false,
        strike: false,
        code: false,
        link: false,
        math: false,
        sup: false,
        sub: false,
        highlight: false,
        footnote: false,
    };

    pub const fn bold() -> Self {
        Self {
            bold: true,
            ..Self::NONE
        }
    }
    pub const fn italic() -> Self {
        Self {
            italic: true,
            ..Self::NONE
        }
    }
    pub const fn code() -> Self {
        Self {
            code: true,
            ..Self::NONE
        }
    }
    pub const fn strike() -> Self {
        Self {
            strike: true,
            ..Self::NONE
        }
    }
    pub const fn math() -> Self {
        Self {
            math: true,
            ..Self::NONE
        }
    }
    pub const fn sup() -> Self {
        Self {
            sup: true,
            ..Self::NONE
        }
    }
    pub const fn sub() -> Self {
        Self {
            sub: true,
            ..Self::NONE
        }
    }
    pub const fn highlight() -> Self {
        Self {
            highlight: true,
            ..Self::NONE
        }
    }

    pub const fn footnote() -> Self {
        Self {
            footnote: true,
            ..Self::NONE
        }
    }

    pub fn union(self, other: InlineStyle) -> InlineStyle {
        InlineStyle {
            bold: self.bold || other.bold,
            italic: self.italic || other.italic,
            strike: self.strike || other.strike,
            code: self.code || other.code,
            link: self.link || other.link,
            math: self.math || other.math,
            sup: self.sup || other.sup,
            sub: self.sub || other.sub,
            highlight: self.highlight || other.highlight,
            footnote: self.footnote || other.footnote,
        }
    }

    /// 合并连续的同样式片段。一个中文段落能有几百个 InlineSpan，
    /// 不合并的话滚动会直接卡住 —— 旧项目实测踩过。
    ///
    /// ## 为什么是 u16
    ///
    /// 字段数从 8 涨到 10 时 u8 就装不下了。改成 u16 而不是「只把新
    /// 字段塞进去、旧字段照旧」——后者会让两种不同样式拿到同一个 key，
    /// 于是合并缓存把高亮和正文揉成同一段，画出来的颜色全错，而且
    /// 极难复现。key 穷尽所有字段是唯一安全的写法。
    pub fn key(self) -> u16 {
        (self.bold as u16)
            | ((self.italic as u16) << 1)
            | ((self.strike as u16) << 2)
            | ((self.code as u16) << 3)
            | ((self.link as u16) << 4)
            | ((self.math as u16) << 5)
            | ((self.sup as u16) << 6)
            | ((self.sub as u16) << 7)
            | ((self.highlight as u16) << 8)
            | ((self.footnote as u16) << 9)
    }
}

/// 一段行内内容。`src` 是它在**原始文档**里的字节区间。
#[derive(Clone, PartialEq, Debug)]
pub struct InlineSpan {
    pub src: Range<usize>,
    pub style: InlineStyle,
}

/// 表格的一行。
#[derive(Clone, PartialEq, Debug, Default)]
pub struct TableRow {
    /// 每个单元格是一组行内片段。
    pub cells: Vec<Vec<InlineSpan>>,
    /// 单元格在源码里的区间，命中测试用。
    pub cell_src: Vec<Range<usize>>,
    /// 是否是表头行（决定背景与字重）
    pub header: bool,
}

/// 一个块。
#[derive(Clone, PartialEq, Debug)]
pub struct Block {
    pub src: Range<usize>,
    pub kind: BlockKind,
    pub callout: Option<CalloutKind>,
    /// Obsidian 的折叠语法 `> [!NOTE]-`：这个提示块**默认收起**。
    /// 只在装文档时给 app 的折叠集合播种一次；会话中途手敲的
    /// `-[提示块]` 不自动收 —— 打字者自己正盯着那一行。
    pub callout_fold: bool,
    /// 行内片段。只对能容纳行内内容的块（段落/标题/表格单元格）有意义。
    pub inlines: Vec<InlineSpan>,
    /// 嵌套的子块（引用里的段落、列表项里的子列表……）。
    pub children: Vec<Block>,
    /// 表格按行存储。刻意不拍平成一维 —— 拍平之后表头和边框都对不上行。
    pub rows: Vec<TableRow>,
    /// 代码块 / 数学块 / mermaid 的原文。
    pub literal: String,
}

impl Block {
    pub fn new(src: Range<usize>, kind: BlockKind) -> Self {
        Self {
            src,
            kind,
            callout: None,
            callout_fold: false,
            inlines: Vec::new(),
            children: Vec::new(),
            rows: Vec::new(),
            literal: String::new(),
        }
    }

    /// 块在源码里的行数（含结束行）。
    pub fn line_count(&self, src: &str) -> usize {
        src.get(self.src.start..self.src.end)
            .map(|s| s.bytes().filter(|b| *b == b'\n').count() + 1)
            .unwrap_or(1)
    }

    pub fn heading_level(&self) -> Option<u8> {
        match self.kind {
            BlockKind::Heading { level } => Some(level),
            _ => None,
        }
    }

    pub fn is_blank(&self) -> bool {
        matches!(self.kind, BlockKind::Blank)
    }
}

/// 整个文档的块序列。顶层容器，扁平化存储 —— 嵌套在 `Block::children`。
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Doc {
    pub blocks: Vec<Block>,
}

impl Doc {
    /// 找到包含 `offset` 的顶层块。若 `offset` 正好落在块与块的边界上
    /// （例如空行末尾），返回它前面那块 —— 因为用户刚敲完 Enter，
    /// 意图显然是「我还属于上面那块」。
    pub fn block_at(&self, offset: usize) -> Option<usize> {
        let i = self.blocks.partition_point(|block| block.src.end < offset);
        if self
            .blocks
            .get(i)
            .is_some_and(|block| block.src.start <= offset)
        {
            Some(i)
        } else {
            i.checked_sub(1)
        }
    }

    /// 严格包含 `offset` 的块。块尾边界返回 `None`，不会回退到前一版。
    ///
    /// 渲染激活块必须用它，不能用 [`Self::block_at`]：后者为 Enter 编辑
    /// 语义有意把边界归给前一块，光标落在块后的空行时会把整块继续当成
    /// 激活态，导致公式源码、引用底色等残留在新行。
    pub fn block_covering(&self, offset: usize) -> Option<usize> {
        let i = self.blocks.partition_point(|block| block.src.start <= offset);
        let index = i.checked_sub(1)?;
        (offset < self.blocks[index].src.end).then_some(index)
    }

    /// 受 `range` 影响、需要重解析的顶层块下标。
    ///
    /// 关键取舍：列表/引用这类**容器块**不能只重解析被改动的那一行，
    /// 因为改一个 `-` 会让整块的嵌套层级与松紧关系全变。所以只要
    /// 交集非空就整块重来。这就是「粗但对」的增量策略。
    pub fn affected_blocks(&self, range: &Range<usize>) -> Vec<usize> {
        self.blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| b.src.start <= range.end && range.start <= b.src.end)
            .map(|(i, _)| i)
            .collect()
    }

    pub fn all_headings(&self) -> Vec<(u8, Range<usize>)> {
        self.blocks
            .iter()
            .filter_map(|b| b.heading_level().map(|l| (l, b.src.clone())))
            .collect()
    }
}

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

#[cfg(test)]
mod image_tests {
    use super::standalone_image;

    #[test]
    fn image_targets_use_commonmark_escaping_and_titles() {
        assert_eq!(
            standalone_image("![alt](<folder/a b.png> \"title\")"),
            Some("folder/a b.png".into())
        );
        assert_eq!(
            standalone_image(r"![*alt*](folder/a\(1\).png)"),
            Some("folder/a(1).png".into())
        );
        assert!(standalone_image("before ![alt](sample.png)").is_none());
        assert!(standalone_image("![a](a.png) ![b](b.png)").is_none());
        assert!(standalone_image("![broken](").is_none());
    }
}

/// 一次替换：旧文本的 `[start, old_end)` 换成了新文本的 `[start, new_end)`。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Edit {
    pub start: usize,
    pub old_end: usize,
    pub new_end: usize,
}

impl Edit {
    /// 这次编辑让编辑点之后的字节整体平移了多少。
    pub fn delta(&self) -> i64 {
        self.new_end as i64 - self.old_end as i64
    }
}

/// 增量重解析给出的「脏块」提示：**只有第 `index` 个顶层块的内容变了**。
///
/// 这不仅仅是个下标。带着 `start..new_end`（这次编辑在新文本里的区间），
/// 排版层才能**校验**「这个下标确实就是被改的那一块」，而不是盲信一个数字
/// —— 传错了不是变慢，是**静默沿用旧内容**，那是最难查的一类故障。
///
/// 它同时说明了另外两件事，两件都由 `parse_incremental` 的判据保证：
/// 下标小于 `index` 的块逐字节未变，大于的只是整体平移、内容未变。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DirtyBlock {
    pub index: usize,
    /// 编辑区间在新文本里的起点
    pub start: usize,
    /// 编辑区间在新文本里的终点
    pub new_end: usize,
    /// 这次编辑**没有增删换行**，所以全文的物理行数与上一份完全相同。
    /// 由 [`parse_incremental`] 的判据 1 保证（`old` 与 `new` 都不含 `\n`）。
    ///
    /// 排版层原本要为此**数一遍全文的 `\n`**（741KB 文档每次按键一次，
    /// 见 `try_patch_dirty_block`），现在可以直接跳过那一笔 O(全文)。
    ///
    /// 字段私有 + 只有 [`parse_incremental`] 能构造它 —— 「凭证」这个词
    /// 才是真的：没有任何一条外部路径能塞一个未经验证的 `true` 进来。
    no_newline_delta: bool,
}

impl DirtyBlock {
    /// 这次编辑是否**证明了**全文行数不变（判据 1）。
    ///
    /// 为真时排版层可以跳过「数一遍全文 `\n`」的校验。
    pub fn no_newline_delta(&self) -> bool {
        self.no_newline_delta
    }

    /// **只给测试用**：伪造一个提示，用来验证排版层的绊线确实拦得住
    /// 「指错块」的提示。生产路径只有 [`parse_incremental`] 能构造本类型。
    #[doc(hidden)]
    pub fn forge(index: usize, start: usize, new_end: usize, no_newline_delta: bool) -> Self {
        Self {
            index,
            start,
            new_end,
            no_newline_delta,
        }
    }
}

/// 把 `r` 整体平移 `delta`。
fn shift_range(r: &mut Range<usize>, delta: i64) {
    if delta == 0 {
        return;
    }
    r.start = (r.start as i64 + delta).max(0) as usize;
    r.end = (r.end as i64 + delta).max(0) as usize;
}

/// 把一个块（含全部嵌套区间）整体平移 `delta`。
fn shift_block(b: &mut Block, delta: i64) {
    if delta == 0 {
        return;
    }
    shift_range(&mut b.src, delta);
    for s in &mut b.inlines {
        shift_range(&mut s.src, delta);
    }
    for c in &mut b.children {
        shift_block(c, delta);
    }
    for row in &mut b.rows {
        for r in &mut row.cell_src {
            shift_range(r, delta);
        }
        for cell in &mut row.cells {
            for s in cell {
                shift_range(&mut s.src, delta);
            }
        }
    }
}

/// 增量重解析：只重解析被改动的那**一个**顶层块，其余块整体平移。
///
/// 返回 `None` 表示「这次改动可能有全局影响，请走全量 [`parse`]」。
///
/// ## 凭什么可以只重解析一个块
///
/// 顶层块在多数情况下是**自足**的：把它的源码单独喂给 pulldown-cmark，
/// 结果与放在整篇文档里一致。会破坏自足性的只有这几种**跨块**机制：
///
/// | 机制 | 为什么危险 |
/// |---|---|
/// | 链接引用定义 `[a]: url` | 文档别处有没有它，决定 `[a]` 是链接还是文字 |
/// | 未闭合的围栏 | 会把后面所有行都吞进去 |
/// | HTML 块 | 同样可以跨行吞并 |
/// | 列表 / 引用的松紧与懒续行 | 容器块的边界由**相邻行**共同决定 |
///
/// 所以这里不猜，而是**先证明自足再重解析**：
///
/// 1. 这次编辑不增删换行（`old` 与 `new` 都不含 `\n`）；
/// 2. 文档里没有引用定义（扫 `]:`，它同时覆盖脚注定义 `[^1]:`）；
/// 3. 没有任何未闭合围栏 / HTML 块；
/// 4. 被改的块是**段落 / 标题 / 空行** —— 这三类不含子容器，
///    也不会被上面任何一条影响；
/// 5. 这次编辑**严格落在块的内部**（不贴边）。贴着块的末尾改，可能把
///    后面那个块吞掉 —— 实测反例：`"]\n> "` 里在位置 2 插一个 `` ` ``，
///    反引号会跨过换行把后面的引用块并进同一个段落；
/// 6. **自检**：把新文本里的这一段重新解析，必须还是「一个块、同一个类型」。
///    类型变了（敲个 `#` 变成标题、在空行上敲字把两段并成一段……）
///    就说明块的边界真的动了，此时返回 `None` 退化成全量。
///
/// 任何一条不满足就返回 `None`。**宁可多排一次，不能排错。**
///
/// `prev` 按值传入：未改动的块是**移动**过去的，不克隆。
/// 克隆一份 `Block` 要连它的 `inlines` / `children` / `rows` 一起深拷贝，
/// 两万个块就是几毫秒 —— 那样省下来的解析时间会被组装吃光。
///
/// ## 返回值里的那个下标
///
/// 成功时一并返回一个 [`DirtyBlock`]：**被重新解析的那个顶层块下标**
/// 以及这次编辑的区间。这不是顺手捎带的调试信息，而是排版层最需要的
/// 一条线索：它意味着
///
/// - 下标小于它的块**逐字节未变**；
/// - 下标大于它的块只是整体平移，**内容未变**。
///
/// 于是排版层不必再自己哈希全文去猜「哪些单元变了」—— 每次按键里
/// 那笔最大的开销（哈希 700KB 的单元文本 + 结构指纹）可以直接省掉。
/// 这份信息**只在这里**能可靠拿到：别处要重新证明它就得再解析一遍。
/// 旧文档里增量重解析真正需要的**两条**信息（PERF-03）：
///
/// 1. 被编辑区间的**旧字节**（`edit.start..edit.old_end` 的原文）；
/// 2. 旧文档是否包含引用定义（`]:`，同时覆盖脚注 `[^1]:`）。
///
/// 早先这个位置传的是**整份旧文本** —— 只为读这两条，大文档每次
/// 按键都要在内存里同时挂两份近似全文。超过快照上限的文档拿不出
/// 旧全文，干脆整键退回全量解析（8MiB 文档每键 5–8ms）。拆成轻量
/// 凭证后，生产路径只需保存这一小段旧字节 + 一个布尔。
pub struct IncrementalPrev<'a> {
    /// 被替换区间的旧内容。必须与 `edit` 对应；越界（拿不到）时
    /// `parse_incremental` 返回 `None` 退回全量 —— 与旧契约一致。
    pub old_edit_text: &'a str,
    /// 旧文档是否包含引用定义。
    pub prev_had_refdef: bool,
}

impl Edit {
    /// 从「旧全文」提取增量上下文 —— 测试与示例的便捷路径。
    /// 生产路径（`Document::replace`）用轻量凭证，不为增量复制全文。
    pub fn prev_from<'a>(&self, prev_src: &'a str) -> IncrementalPrev<'a> {
        IncrementalPrev {
            old_edit_text: prev_src.get(self.start..self.old_end).unwrap_or(""),
            prev_had_refdef: prev_src.contains("]:"),
        }
    }
}

pub fn parse_incremental(
    src: &str,
    prev: Doc,
    edit: &Edit,
    prev_edit: &IncrementalPrev,
) -> Option<(Doc, DirtyBlock)> {
    let old = prev_edit.old_edit_text;
    let new = src.get(edit.start..edit.new_end)?;

    // 1. 不增删换行 —— 增删换行可能拆块 / 并块
    if old.contains('\n') || new.contains('\n') {
        return None;
    }

    // 2. 引用定义（含脚注）会改变别处 `[a]` 的解析结果。
    //    它在块表里看不见（pulldown-cmark 不产出事件），只能扫文本。
    //    `str::contains` 是 SIMD 的，扫 700KB 约几十微秒。
    if prev_edit.prev_had_refdef || src.contains("]:") {
        return None;
    }

    // 3. 未闭合围栏 / HTML 块会吞掉后面的行
    for b in &prev.blocks {
        match b.kind {
            BlockKind::CodeBlock { closed: false, .. } | BlockKind::Html => return None,
            _ => {}
        }
    }

    // 4. 找到唯一一个包含这次编辑的顶层块
    let i = prev
        .blocks
        .iter()
        .position(|b| b.src.start <= edit.start && edit.old_end <= b.src.end)?;
    let b = &prev.blocks[i];
    if !matches!(
        b.kind,
        BlockKind::Paragraph | BlockKind::Heading { .. } | BlockKind::Blank
    ) {
        return None;
    }

    // 5. 重解析这一段（新坐标），并自检
    let delta = edit.delta();
    let new_start = b.src.start;
    let new_end = (b.src.end as i64 + delta) as usize;
    // 编辑必须**严格在块内部**：贴边就可能改变块的边界
    if edit.start <= b.src.start || edit.old_end >= b.src.end {
        return None;
    }
    // 6. 自检：把这一块的新源码**单独**喂给解析器，必须还是「一个块、
    //    同一个类型」。
    //
    // ── 为什么不再单独查「惰性字符」 ──────────────────────
    //
    // 早先这里还有一条判据：新旧文本只含「惰性字符」（字母/数字/空格
    // 加 `.` `,` `、` `。` `，`），反引号 `*` `_` `$` `[` `\` `<` 等
    // 一律不做增量。理由是「它们能开启跨行的行内构造」。
    //
    // **这个理由不成立。** `inert_diff` 差分实测
    //（`examples/inert_diff.rs`，10 种上下文 × 55 个字符，逐个与全量
    // 解析结果逐字段对拍）：`**` 在段中补全、`` ` `` 落在已有未闭合
    // 反引号之后、`$` 落进未闭合公式段 —— 这些情况下**这条判据全放行**，
    // 增量结果与全量完全一致。被它挡在门外的反而是 `！？；：、“”（）`
    // 这批在 CommonMark 里毫无行内语义的中文标点，后果是用户每敲一个
    // 冒号就走全量重解析（12000 行实测 **5.5ms** vs 增量 0.38ms）。
    //
    // 真正保证正确的是**下面这个自检**，与字符白名单无关：
    // 它把新块源码重新解析，并要求「还是一个块、类型没变」。
    // 行内构造跨行吞并（未闭合反引号吃掉后面的块）必然改变块的数量或
    // 类型，自检一抓一个准；而敲个 `：` 这种不改变任何结构的编辑，
    // 本来就没有理由被拒。
    //
    // 判据 5（严格在块内部）也在同一个方向上兜底：贴着块末尾改才可能
    // 改变块的边界，那种情况已经被它挡掉了。
    //
    // ⚠️ 这不是「黑名单放宽」，而是**删掉字符判据、只留结构自检**。
    // 想改回白名单，或想往任何方向调整这条边界，先跑
    // `cargo run -p antheia-markdown --example inert_diff`：
    // 它会把每个候选字符与全量解析逐字段对比，不一致的才该被拒。
    // 靠猜某个字符「看起来会跨行」是不行的 —— `` ` `` 全都通过了。
    let snippet = src.get(new_start..new_end)?;
    let mut sub = parse(snippet);
    if sub.blocks.len() != 1 || sub.blocks[0].kind != b.kind {
        return None;
    }

    // 6. 组装：前面的块原样、这一块换成新解析的、后面的整体平移
    //
    // **原地改，不重建 `Vec`。** 原来的写法是新建一个 `Vec` 再把两万个块
    // 一个个 `push` 过去，20000 行文档上那是 2MB 的搬动（约 0.2ms）——
    // 而这里真正要动的只有第 i 块和它后面的偏移。
    let mut nb = sub.blocks.pop()?;
    // 子解析的区间是相对 `snippet` 的，平移回文档坐标
    shift_block(&mut nb, new_start as i64);
    let mut blocks = prev.blocks;
    for blk in &mut blocks[i + 1..] {
        shift_block(blk, delta);
    }
    blocks[i] = nb;
    Some((
        Doc { blocks },
        DirtyBlock {
            index: i,
            start: edit.start,
            new_end: edit.new_end,
            // 判据 1 已保证 `old` / `new` 都不含 `\n`
            no_newline_delta: true,
        },
    ))
}

/// 64 位内容哈希（SipHash 1-3）。只为缓存键服务：碰撞概率在
/// 「同一文档的几十个代码块」尺度上可忽略，下游判等还有内容兜底。
fn content_hash(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

/// 块构造器。
///
/// 结构化走一遍 `pulldown_cmark` 的事件流。不用递归下降手写 Markdown 解析 ——
/// 上游已经处理了 CommonMark 的全部边界情况（嵌套引用里的代码块、
/// 列表里的 HTML 块……），自己写一遍只会引入 bug。
struct Builder<'a> {
    src: &'a str,
    doc: Doc,
    /// 当前正在填充的块
    cur: Vec<Block>,
    /// 行内样式的栈：`[` 链接、`**` 粗体…
    style_stack: Vec<InlineStyle>,
    /// 代码块 / 数学块的原始文本
    literal: String,
    literal_truncated: bool,
    in_literal: bool,
    /// 当前段落里累积的块级公式源码（升级成 MathBlock 时用）
    display_math: String,
    /// 段落里是否混进了公式之外的东西 —— 混了就不升级
    in_paragraph_extra: bool,
    /// 围栏信息
    fence: char,
    fence_len: usize,
    fence_lang: Option<String>,
    /// 表格：当前行已收完的单元格
    row: Vec<Vec<InlineSpan>>,
    row_src: Vec<Range<usize>>,
    /// 正在攒的那个单元格。表格解析期间 `cur` 上没有块，
    /// 所以行内片段必须先进这里 —— 之前直接 push 到 cur.last() 会被丢掉。
    cell: Vec<InlineSpan>,
    cell_start: usize,
    in_cell: bool,
    in_table: bool,
    table_align: Vec<Align>,
    /// 当前正在收的这一行是不是表头行
    table_header: bool,
    /// 整张表有没有表头 —— 与上面那个是两件事，不能共用一个 flag，
    /// 否则表头行收完把 flag 清掉之后，BlockKind 里也会跟着变成 false。
    table_has_header: bool,
    pending_rows: Vec<TableRow>,
    /// 列表栈：`Some(n)` 为有序（n 是起始编号），`None` 为无序
    list_stack: Vec<Option<u64>>,
}

impl<'a> Builder<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            doc: Doc::default(),
            cur: Vec::new(),
            style_stack: Vec::new(),
            literal: String::new(),
            literal_truncated: false,
            in_literal: false,
            display_math: String::new(),
            in_paragraph_extra: false,
            fence: '`',
            fence_len: 0,
            fence_lang: None,
            row: Vec::new(),
            row_src: Vec::new(),
            cell: Vec::new(),
            cell_start: 0,
            in_cell: false,
            in_table: false,
            table_align: Vec::new(),
            table_header: false,
            table_has_header: false,
            pending_rows: Vec::new(),
            list_stack: Vec::new(),
        }
    }

    fn style(&self) -> InlineStyle {
        self.style_stack
            .iter()
            .copied()
            .fold(InlineStyle::NONE, |a, s| a.union(s))
    }

    /// 记录一段行内文本。`range` 是它在源码里的位置。
    fn push_inline(&mut self, range: Range<usize>) {
        // 纯空白片段不生成 span：它们不承载样式，只会稀释片段数量。
        let text = &self.src[range.start.min(self.src.len())..range.end.min(self.src.len())];
        if text.trim().is_empty() {
            return;
        }
        // 任何非公式内容都阻止整段升级成数学块，包括公式之前的正文。
        self.in_paragraph_extra = true;
        let style = self.style();
        // 与上一段样式相同就合并（中文段落不合并会有几百段）
        if let Some(last) = self.cur.last_mut()
            && last.inlines.last().map(|s| s.style) == Some(style)
            && last.inlines.last().map(|s| s.src.end) == Some(range.start)
        {
            last.inlines.last_mut().unwrap().src.end = range.end;
            return;
        }
        if self.in_cell {
            // 合并相邻同样式片段（表格单元格里的中文正文同理）
            if let Some(last) = self.cell.last_mut()
                && last.style == style
                && last.src.end == range.start
            {
                last.src.end = range.end;
            } else {
                self.cell.push(InlineSpan { src: range, style });
            }
            return;
        }
        if let Some(last) = self.cur.last_mut() {
            last.inlines.push(InlineSpan { src: range, style });
        }
    }

    fn open(&mut self, start: usize, kind: BlockKind) {
        self.cur.push(Block::new(start..start, kind));
    }

    /// 关闭当前块，把它的 `src.end` 补上。
    fn close(&mut self, end: usize) {
        let Some(mut b) = self.cur.pop() else { return };
        if b.src.end < end {
            b.src.end = end;
        }
        // 内容哈希在 src 区间定稿之后算（TagEnd 处算的是开区间，
        // 少了收尾围栏 —— 测试当场抓住过这个时序）。
        if let BlockKind::CodeBlock { chash, .. } = &mut b.kind {
            *chash = content_hash(self.src[b.src.start..b.src.end].as_bytes());
        }
        match self.cur.last_mut() {
            // 容器块（引用 / 列表项 / 脚注定义）吞掉子块。
            //
            // 脚注定义必须是容器：它的正文是一个子 Paragraph。若不是容器，
            // 正文会被平铺到顶层 `doc.blocks`，于是「这一行属于哪条脚注」
            // 就丢了 —— 而脚注行首的 `[^1]: ` 需要按这个归属决定显隐。
            Some(parent)
                if matches!(
                    parent.kind,
                    BlockKind::Quote | BlockKind::ListItem { .. } | BlockKind::Footnote { .. }
                ) =>
            {
                parent.children.push(b)
            }
            _ => self.doc.blocks.push(b),
        }
    }

    /// 向上冒泡关闭到最外层（用于 End(Paragraph) 这类没有专属容器的标签）。
    fn close_to_top(&mut self, end: usize) {
        while !self.cur.is_empty() {
            let is_container = matches!(
                self.cur.last().unwrap().kind,
                BlockKind::Quote | BlockKind::ListItem { .. } | BlockKind::Footnote { .. }
            );
            self.close(end);
            if !is_container {
                break;
            }
        }
    }

    fn run<I>(mut self, parser: I) -> Doc
    where
        I: Iterator<Item = (Event<'a>, Range<usize>)>,
    {
        for (event, range) in parser {
            self.handle(event, range);
        }
        let end = self.src.len();
        self.close_to_top(end);
        self.fill_gaps();
        self.apply_highlights();
        self.mark_toc();
        self.doc
    }

    /// 把内容是 `[toc]` 的段落改标成 [`BlockKind::Toc`]。
    ///
    /// 放在最后做后处理，而不是在 `Tag::Paragraph` 里判：pulldown 给
    /// `start` 事件时还没有段落文字，判不了「整段只有一个 `[toc]`」。
    fn mark_toc(&mut self) {
        let src = self.src;
        fn walk(b: &mut Block, src: &str) {
            if matches!(b.kind, BlockKind::Paragraph) {
                let text = src.get(b.src.clone()).unwrap_or("");
                if is_toc_line(text) {
                    b.kind = BlockKind::Toc;
                    // 目录块的文字由渲染方实时算出，不留行内片段 ——
                    // 留着会让 `[toc]` 五个字符被当成正文画出来。
                    b.inlines.clear();
                }
            }
            for c in &mut b.children {
                walk(c, src);
            }
        }
        let mut blocks = std::mem::take(&mut self.doc.blocks);
        for b in &mut blocks {
            walk(b, src);
        }
        self.doc.blocks = blocks;
    }

    /// 给 `==文字==` 打上高亮标。放在 Builder 里做后处理
    ///
    /// pulldown-cmark 0.13 **不解析 `==高亮==`** —— 它不是 CommonMark / GFM
    /// 的语法，Typora 和 Obsidian 都是自己实现的。这里也不能靠加一个
    /// `Options` 开关解决。
    ///
    /// 后处理的做法：扫每个块的行内片段，遇到 `==...==` 就把**中间那一段**
    /// 的 `style.highlight` 置真，并把定界符从可见范围里剔出去。
    ///
    /// ## 为什么不做成「独立块」
    ///
    /// `==` 是**行内**语法，可以嵌在任何行内上下文里（粗体内部、链接文字、
    /// 表格单元格）。做成块就得处理块在行内的问题，那是把简单事情复杂化。
    fn apply_highlights(&mut self) {
        let src = self.src;
        // 递归进子块。块的 `inlines` 是扁平的（不含子块），所以要逐层走。
        fn walk(b: &mut Block, src: &str) {
            if !b.inlines.is_empty() {
                let spans = std::mem::take(&mut b.inlines);
                b.inlines = mark_highlights(&spans, src);
            }
            for c in &mut b.children {
                walk(c, src);
            }
            for row in &mut b.rows {
                for cell in &mut row.cells {
                    let spans = std::mem::take(cell);
                    *cell = mark_highlights(&spans, src);
                }
            }
        }
        for b in &mut self.doc.blocks {
            walk(b, src);
        }
    }

    /// 判断代码块在源码里是否被正确闭合。
    ///
    /// 规则：块的最后一行去掉首尾空白后，必须是「至少 `fence_len` 个围栏字符」
    /// 且整行只有围栏字符（CommonMark 允许闭合围栏后跟空白）。
    fn detect_fence_closed(&self, start: usize, end: usize) -> bool {
        if self.fence_len == 0 {
            return true; // 缩进代码块
        }
        let text = self.src.get(start..end).unwrap_or("");
        let Some(last) = text.lines().last() else {
            return false;
        };
        let t = last.trim();
        let n = t.chars().take_while(|c| *c == self.fence).count();
        n >= self.fence_len && t.chars().all(|c| c == self.fence)
    }

    /// 补上事件流没覆盖到的源码区域。
    ///
    /// **这一段是防丢数据的，不是锦上添花。** pulldown-cmark 对空行不产生任何
    /// 事件，而用户敲出来的每一个空行都必须留在文档里 —— 否则一保存就丢。
    /// 所以凡是块与块之间的空隙，一律补成块：纯空白补 `Blank`，含非空白
    /// 补 `Paragraph`（后者意味着有内容被解析器漏掉了，宁可显示出来也不能
    /// 在保存时悄悄删掉）。
    fn fill_gaps(&mut self) {
        let mut gaps: Vec<Range<usize>> = Vec::new();
        let mut cursor = 0usize;
        for b in &self.doc.blocks {
            if b.src.start > cursor {
                gaps.push(cursor..b.src.start);
            }
            cursor = cursor.max(b.src.end);
        }
        if cursor < self.src.len() {
            gaps.push(cursor..self.src.len());
        }
        for gap in gaps {
            let text = &self.src[gap.clone()];
            if text.trim().is_empty() {
                self.doc.blocks.push(Block::new(gap, BlockKind::Blank));
            } else {
                // 解析器漏掉的内容。降级成普通段落渲染，宁可丑不可丢。
                let mut b = Block::new(gap.clone(), BlockKind::Paragraph);
                b.literal = text.to_string();
                self.doc.blocks.push(b);
            }
        }
        self.doc.blocks.sort_by_key(|b| b.src.start);
    }

    fn handle(&mut self, event: Event<'a>, range: Range<usize>) {
        match event {
            Event::Start(tag) => self.start(tag, range),
            Event::End(tag) => self.end(tag, range),
            Event::Text(t) => {
                if self.in_literal {
                    // 普通代码块的正文稍后会按源码区间读取；解析阶段也不要
                    // 先把超大正文攒进临时 String，避免打开大文件时出现一
                    // 个额外的峰值副本。Mermaid 仍需完整文本交给图表渲染。
                    let is_mermaid = self
                        .fence_lang
                        .as_deref()
                        .is_some_and(|lang| lang.eq_ignore_ascii_case("mermaid"));
                    // 多留一个字节作为「超出上限」哨兵，结束时丢弃整段缓存，
                    // 不会把截断正文误暴露给调用方。
                    let limit = if is_mermaid {
                        MAX_MERMAID_LITERAL_BYTES
                    } else {
                        MAX_CODE_LITERAL_BYTES
                    };
                    let room = (limit + 1).saturating_sub(self.literal.len());
                    if room > 0 {
                        let mut end = room.min(t.len());
                        while end > 0 && !t.is_char_boundary(end) {
                            end -= 1;
                        }
                        self.literal.push_str(&t[..end]);
                        if end < t.len() {
                            self.literal_truncated = true;
                        }
                    } else {
                        self.literal_truncated = true;
                    }
                } else {
                    self.push_inline(range);
                }
            }
            Event::Code(_) => {
                // **区间含反引号**。pulldown-cmark 给 `` `x` `` 的 range 是
                // 整个 `` `x` ``，不剥掉的话反引号会被当正文显示出来。
                // 剥在解析层而不是布局层：布局层看到的 src 区间应当永远
                // 等于「用户会看到的字符」。
                self.style_stack.push(InlineStyle::code());
                self.push_inline(trim_delims(&self.src, range.clone(), '`'));
                self.style_stack.pop();
            }
            Event::InlineMath(_) => {
                self.style_stack.push(InlineStyle::math());
                self.push_inline(trim_delims(&self.src, range.clone(), '$'));
                self.style_stack.pop();
            }
            Event::DisplayMath(t) => {
                // 块级公式（`$$...$$`）。
                //
                // pulldown-cmark 把它作为段落里的一个文本事件发出来，
                // 不带 Start/End 标记。以前这里只 `push_inline`，结果整块
                // 仍然是 Paragraph，`$$` 原样显示出来 —— 数学块从来没被识别过。
                //
                // 做法：记住见过公式，段落收尾时把整个块升级成 MathBlock，
                // 内容进 literal。块里若还夹着别的普通文本就**不升级**，
                // 宁可当普通段落显示，也不要把非公式内容吞进 literal。
                if !self.in_literal && self.display_math.is_empty() {
                    self.display_math.push_str(&t);
                } else {
                    self.in_paragraph_extra = true;
                    self.push_inline(range.clone());
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                // 折行不产生样式变化，但要把片段切开，否则
                // 「一个段落只有一个 span」会让选区高亮跨行时算出错误的 x。
                if let Some(b) = self.cur.last_mut()
                    && let Some(last) = b.inlines.last_mut()
                {
                    last.src.end = last.src.end.min(range.start);
                }
            }
            Event::Rule => {
                self.open(range.start, BlockKind::ThematicBreak);
                self.close(range.end);
            }
            Event::Html(_) => {
                self.open(range.start, BlockKind::Html);
                if range.len() <= MAX_CODE_LITERAL_BYTES
                    && let Some(b) = self.cur.last_mut()
                {
                    b.literal = self.src[range.start..range.end].to_string();
                }
                self.close(range.end);
            }
            Event::FootnoteReference(_) => {
                // 脚注引用：`[^1]`。
                //
                // pulldown 把整个 `[^id]` 作为一个事件发出来（含方括号）。
                // 这里**保持区间完整**地推进去，不剥定界符 —— 剥了之后
                // 光标定位会错位：删掉 `[` 时该字符已经不在 span 里了。
                //
                // 显示层负责把 `[^` 与 `]` 藏起来，只留数字上标。
                // 这是本项目「解析层保真、渲染层裁饰」的一贯分工。
                //
                // 注意 `push_trimmed`：span 的 src 指向**剥掉定界符后的
                // 内容**（即 `1`），这样 layout 的 `left_marker_len` /
                // `right_marker_len` 才能在 span 外侧看到 `[^` 与 `]`，
                // 按「光标在才露」的规则决定显隐。span.src 与源码字符
                // 不连通时用这条路径。
                self.style_stack.push(InlineStyle::footnote());
                // 剥不出来（正在输入 `[^`）就退回原区间，原样显示
                let inner = footnote_inner(&self.src, range.clone()).unwrap_or(range.clone());
                self.push_inline(inner);
                self.style_stack.pop();
            }
            Event::TaskListMarker(checked) => {
                if let Some(b) = self.cur.last_mut()
                    && let BlockKind::ListItem { checked: c, .. } = &mut b.kind
                {
                    *c = Some(checked);
                }
            }
            Event::InlineHtml(_) => {
                self.push_inline(range);
            }
        }
    }

    /// 从引用第一行认 callout 头（`> [!X]` / `> [!X] 标题` / `> [!X]-`）。
    /// 返回 (kind, 是否默认收起)。剥掉 `>` 与空格后必须以 `[!X]` 开头，
    /// 五种 kind 大小写不敏感；`-` 必须紧贴闭合 `]`（Obsidian 语法），
    /// `> [!NOTE] 注意]-` 这种标题里碰巧出现 `]-` 的不算。
    fn detect_callout_head(&self, quote_start: usize) -> Option<(CalloutKind, bool)> {
        let head_end = self.src[quote_start..]
            .find('\n')
            .map_or(self.src.len(), |p| quote_start + p);
        let mut head = &self.src[quote_start..head_end];
        loop {
            let t = head.trim_start();
            match t.strip_prefix('>') {
                Some(rest) => head = rest,
                None => {
                    head = t;
                    break;
                }
            }
        }
        let body = head.strip_prefix("[!")?;
        let close = body.find(']')?;
        let kind = match &body[..close] {
            n if n.eq_ignore_ascii_case("NOTE") => CalloutKind::Note,
            n if n.eq_ignore_ascii_case("TIP") => CalloutKind::Tip,
            n if n.eq_ignore_ascii_case("IMPORTANT") => CalloutKind::Important,
            n if n.eq_ignore_ascii_case("WARNING") => CalloutKind::Warning,
            n if n.eq_ignore_ascii_case("CAUTION") => CalloutKind::Caution,
            // 未收录的类型照样是提示块（Obsidian 行为）。名字得像个
            // 单词：非空、无空白、不过长、不含括号 —— `[!FOO BAR]`、
            // `[!]` 这种不算，回落成普通引用。
            n if !n.is_empty()
                && n.len() <= 32
                && !n.chars().any(char::is_whitespace)
                && !n.contains('[') =>
            CalloutKind::Custom,
            _ => return None,
        };
        let after = &body[close + 1..];
        let fold = after.starts_with('-');
        Some((kind, fold))
    }

    fn start(&mut self, tag: Tag<'a>, range: Range<usize>) {
        match tag {
            Tag::Paragraph => {
                // **每个段落开始时重置「本段含非公式内容」旗标。**
                //
                // 踩过的坑（`$$` 公式在特定文档里不出块）：这个旗标只在
                // `TagEnd::Paragraph` 里清，而标题、列表项、代码块、mermaid
                // 的结束**都不走那个分支**。于是：
                //
                //   `# 标题`（有行内文本 → 旗标置 true，Heading 结束不清）
                //   → `$$...$$` 段落开始 → 旗标还是 true → 拒绝升级成
                //   MathBlock → 公式显示成源码。
                //
                // 症状是「有时能显示有时不能」，取决于公式前一个块是不是
                // 段落 —— 那种最难排查的组合。在段首重置是唯一可靠的位置：
                // 旗标的语义就是「**本段**含非公式内容」，段首天然该是 false。
                self.in_paragraph_extra = false;
                self.open(range.start, BlockKind::Paragraph);
            }
            Tag::Heading { level, .. } => {
                let level = heading_level(level);
                self.open(range.start, BlockKind::Heading { level });
            }
            Tag::BlockQuote(kind) => {
                self.open(range.start, BlockKind::Quote);
                // pulldown 的 `scan_blockquote_tag` 要求标记**独占一行**
                // （`]` 后面只许空白 + 行尾），于是两种真实世界常见的写法
                // 它都不认：同行自定义标题（`> [!WARNING] 标题`）与 Obsidian
                // 的折叠标志（`> [!NOTE]-`）。这里从**源码第一行**补认 ——
                // 剥掉 `>` 与空格后必须以 `[!X]` 开头，大小写不敏感，
                // `-` 必须紧贴闭合 `]`。pulldown 认出的 kind 优先，
                // 折叠标志只可能来自源码检测。
                let detected = self.detect_callout_head(range.start);
                let (callout, fold) = match kind {
                    Some(k) => (Some(k.into()), detected.is_some_and(|(_, f)| f)),
                    None => match detected {
                        Some((k, f)) => (Some(k), f),
                        None => (None, false),
                    },
                };
                let cur = self.cur.last_mut().unwrap();
                cur.callout = callout;
                cur.callout_fold = fold;
            }
            Tag::CodeBlock(kind) => {
                // 围栏字符与长度必须从**源码**读，不能从 `info` 串读。
                // pulldown-cmark 给的 `Fenced(info)` 里 `info` 是语言名
                // （"rust" / "js"），**不含围栏本身**。
                // 踩过的坑：把 info 的首字符当围栏，于是 ```rust 被认成 'r'、
                // ~~~js 被认成 'j'，围栏闭合判断全错。
                let line = self.src[range.start.min(self.src.len())..]
                    .lines()
                    .next()
                    .unwrap_or("");
                let trimmed = line.trim_start();
                let (fence, fence_len, lang) = match kind {
                    CodeBlockKind::Fenced(info) => {
                        let f = trimmed
                            .chars()
                            .next()
                            .filter(|c| *c == '`' || *c == '~')
                            .unwrap_or('`');
                        let n = trimmed.chars().take_while(|c| *c == f).count();
                        (f, n, normalize_lang(&info))
                    }
                    // 缩进代码块没有围栏，闭合性恒为真
                    CodeBlockKind::Indented => (' ', 0, None),
                };
                self.fence = fence;
                self.fence_len = fence_len;
                self.fence_lang = lang.clone();
                self.literal.clear();
                self.literal_truncated = false;
                self.in_literal = true;
                let is_mermaid = fence_len > 0
                    && lang
                        .as_deref()
                        .map(|l| l.eq_ignore_ascii_case("mermaid"))
                        .unwrap_or(false);
                let kind = if is_mermaid {
                    BlockKind::Mermaid
                } else {
                    BlockKind::CodeBlock {
                        lang,
                        fence: fence,
                        fence_len,
                        closed: false,
                        chash: 0,
                    }
                };
                self.open(range.start, kind);
            }
            Tag::List(start) => {
                // Some(n) = 有序，None = 无序。之前硬编码 ordered:false，
                // 导致有序列表的编号没被抽走，屏幕上会露出 "1. 第一"。
                self.list_stack.push(start);
            }
            Tag::Item => {
                // 只数**列表**层级。引用不能算进来：引用的缩进由布局层
                // 按祖先结构单独算，若混进 depth 就会在 `> - x` 上重复缩进。
                let depth = self
                    .cur
                    .iter()
                    .filter(|b| matches!(b.kind, BlockKind::ListItem { .. }))
                    .count() as u8;
                let ordered = self.list_stack.last().is_some_and(|s| s.is_some());
                self.open(
                    range.start,
                    BlockKind::ListItem {
                        depth,
                        ordered,
                        marker: String::new(),
                        checked: None,
                    },
                );
            }
            Tag::Emphasis => self.style_stack.push(InlineStyle::italic()),
            Tag::Superscript => self.style_stack.push(InlineStyle::sup()),
            Tag::Subscript => self.style_stack.push(InlineStyle::sub()),
            Tag::Strong => self.style_stack.push(InlineStyle::bold()),
            Tag::Strikethrough => self.style_stack.push(InlineStyle::strike()),
            Tag::Link { .. } => self.style_stack.push(InlineStyle {
                link: true,
                ..InlineStyle::NONE
            }),
            Tag::Image { .. } => self.style_stack.push(InlineStyle {
                link: true,
                ..InlineStyle::NONE
            }),
            Tag::Table(aligns) => {
                self.in_table = true;
                // 列对齐信息只在 Start(Table) 上给一次，必须在这里抓住。
                self.table_align = aligns
                    .iter()
                    .map(|a| match a {
                        pulldown_cmark::Alignment::None => Align::None,
                        pulldown_cmark::Alignment::Left => Align::Left,
                        pulldown_cmark::Alignment::Center => Align::Center,
                        pulldown_cmark::Alignment::Right => Align::Right,
                    })
                    .collect();
                self.table_header = false;
            }
            Tag::TableHead => {
                self.table_header = true;
                self.table_has_header = true;
            }
            Tag::TableRow => {
                self.row.clear();
                self.row_src.clear();
            }
            Tag::TableCell => {
                self.cell.clear();
                self.cell_start = range.start;
                self.in_cell = true;
            }
            // 以下标签在本项目里当普通内容处理，只保持结构平衡。
            Tag::HtmlBlock => self.open(range.start, BlockKind::Html),
            Tag::FootnoteDefinition(label) => {
                // 脚注定义开一个块。它内部仍会有 Paragraph 等子块 ——
                // `open` 的语义就是把当前容器与之互换，所以这里可以
                // 直接复用，不需要特殊处理子结构。
                let id = label.to_string();
                self.open(range.start, BlockKind::Footnote { id });
            }
            Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::MetadataBlock(_) => {}
        }
    }

    fn end(&mut self, tag: TagEnd, range: Range<usize>) {
        match tag {
            TagEnd::Paragraph => {
                // 整段都是块级公式 → 升级成 MathBlock。
                // 否则 pulldown 会把它当普通段落，`$$` 会原样显示出来。
                if !self.display_math.is_empty()
                    && !self.in_paragraph_extra
                    && let Some(b) = self
                        .cur
                        .iter_mut()
                        .rev()
                        .find(|b| matches!(b.kind, BlockKind::Paragraph))
                {
                    b.kind = BlockKind::MathBlock;
                    b.literal = std::mem::take(&mut self.display_math);
                    b.inlines.clear();
                }
                self.display_math.clear();
                self.in_paragraph_extra = false;
                self.close_to_top(range.end);
            }
            TagEnd::Heading(_) => {
                self.close(range.end);
            }
            TagEnd::BlockQuote(_) => self.close(range.end),
            TagEnd::CodeBlock => {
                self.in_literal = false;
                let literal = std::mem::take(&mut self.literal);
                // 借用顺序：先只读地算闭合性（它要读 self.src 与块起点），
                // 再拿可变借用写回。写反了就是 E0502。
                let closed = self
                    .cur
                    .last()
                    .map(|b| self.detect_fence_closed(b.src.start, range.end))
                    .unwrap_or(true);
                if let Some(b) = self.cur.last_mut() {
                    // 普通代码块的渲染和语法高亮都按 b.src 回读源码；Mermaid
                    // 仍需 literal 交给图表渲染，小代码块保留旧 API 行为。
                    let is_mermaid = matches!(b.kind, BlockKind::Mermaid);
                    let limit = if is_mermaid {
                        MAX_MERMAID_LITERAL_BYTES
                    } else {
                        MAX_CODE_LITERAL_BYTES
                    };
                    if !self.literal_truncated && literal.len() <= limit
                    {
                        b.literal = literal;
                    }
                    if let BlockKind::CodeBlock { closed: c, .. } = &mut b.kind {
                        *c = closed;
                    }
                }
                self.close(range.end);
            }
            TagEnd::List(_) => {
                self.list_stack.pop();
            }
            TagEnd::Item => {
                // 把开头那个列表标记（`-` / `1.` / `- [ ]`）记下来，
                // 渲染时要靠它画出 bullet 圆点或数字。
                if let Some(b) = self.cur.last_mut()
                    && let BlockKind::ListItem { marker, .. } = &mut b.kind
                {
                    if let Some(first) = self.src[b.src.start..].lines().next() {
                        // 标记由「项目符号 + 可选编号 + 可选任务框 + 空格」组成。
                        // 逐字符判定太啰嗦，实践中更稳的做法是：
                        // 取行首连续属于「标记字符集」的前缀。
                        // 踩过的坑：字符集写成 "-+. " 时，"3. 第三" 的首字符
                        // '3' 不在里面，end 变成 0，标记整个丢了。
                        const MARKER_CHARS: &str = "-*+0123456789.)]xX \t";
                        let t = first.trim_start();
                        let end = t
                            .find(|c: char| !MARKER_CHARS.contains(c))
                            .unwrap_or(t.len());
                        // 标记里**保留**标记后的那个空格：`- ` 与 `-` 的区别在于
                        // 前者吃掉空格后仍是零宽，后者若也吃掉空格，
                        // `-项目` 就会连「-」和内容之间的分隔一起吞掉。
                        // 只有当标记后没有空格时才不补。
                        let mut m = t[..end].to_string();
                        if m.is_empty() {
                            m.push(' ');
                        }
                        *marker = m;
                    }
                }
                self.close(range.end);
            }
            TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Link
            | TagEnd::Image => {
                self.style_stack.pop();
            }
            TagEnd::TableCell => {
                // 单元格结束 → 收进当前行。
                // 表格解析期间 cur 上没有块，所以行内片段先进 self.cell；
                // 这里必须真的收走，否则整个单元格的内容会被丢掉。
                let start = self.cell_start;
                self.row.push(std::mem::take(&mut self.cell));
                self.row_src.push(start..range.end.max(start));
                self.in_cell = false;
            }
            TagEnd::TableHead | TagEnd::TableRow => {
                // 一行结束 → 收成一个 TableRow。必须在 TagEnd::Table 之前，
                // 否则表格块还没建出来，行会丢（上一版正是这个顺序错的）。
                if self.in_table {
                    let cells = std::mem::take(&mut self.row);
                    let cell_src = std::mem::take(&mut self.row_src);
                    let header = self.table_header;
                    self.pending_rows.push(TableRow {
                        cells,
                        cell_src,
                        header,
                    });
                    // 表头行结束就不再是表头了，否则正文行也会被当表头渲染
                    if header {
                        self.table_header = false;
                    }
                }
            }
            TagEnd::Table => {
                self.in_table = false;
                let align = std::mem::take(&mut self.table_align);
                let has_header = std::mem::take(&mut self.table_has_header);
                let rows = std::mem::take(&mut self.pending_rows);
                let mut b = Block::new(
                    range.start..range.end,
                    BlockKind::Table { align, has_header },
                );
                b.rows = rows;
                // 表格和段落一样归属外层容器，否则引用区间会与表格顶层区间重叠。
                match self.cur.last_mut() {
                    Some(parent)
                        if matches!(parent.kind, BlockKind::Quote | BlockKind::ListItem { .. }) =>
                    {
                        parent.children.push(b);
                    }
                    _ => self.doc.blocks.push(b),
                }
            }
            // 以下这些在本项目里全部「当普通内容渲染」，所以只需要
            // 保持样式栈平衡，不产生额外块。
            TagEnd::HtmlBlock => self.close_to_top(range.end),
            TagEnd::FootnoteDefinition => self.close_to_top(range.end),
            TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::MetadataBlock(_) => self.close_to_top(range.end),
            TagEnd::Superscript | TagEnd::Subscript => {
                self.style_stack.pop();
            }
        }
    }
}

/// 给一组行内片段标上 `==文字==` 的高亮。
///
/// ## 定界符怎么处理
///
/// pulldown 给的行内片段，其 `src` 区间**含**定界符（`Event::Code` 的区间
/// 是 `` `x` `` 整个）。所以 `==` 的两个定界符也会出现在片段的原文里。
///
/// 处理方式与 `trim_delims` **故意不同**：这里**不裁剪已有区间**，而是
/// 往 `mark` 里塞两个「隐藏区间」，让布局层在显示时跳过这两个字节。
/// 裁剪会把相邻片段的边界搞得对不上源码，光标定位也要跟着改，代价太大。
///
/// ## 输入输出
///
/// 输入输出都是同一组片段（顺序、区间、`src` 全部不变），只有
/// `style.highlight` 和新增的隐藏区间不同。返回的片段数**只会不变或更多**，
/// 不会丢失任何字节 —— 这也是防丢数据的一条底线。
/// 一段文字是不是 `[toc]` 目录标记。
///
/// 判定刻意严格：整段（去掉前后空白后）**只有** `[toc]` 这几个字符，
/// 大小写不敏感。
///
/// 为什么严格：`[toc]` 也可能是普通文本（比如一行在讲 toc 是什么意思）。
/// 多一个字就不认 —— 宁可漏判，也不能把用户的说明文字变成目录。
pub fn is_toc_line(text: &str) -> bool {
    text.trim().eq_ignore_ascii_case("[toc]")
}

fn mark_highlights(spans: &[InlineSpan], src: &str) -> Vec<InlineSpan> {
    // 软换行会把同一段落切成多个 span。选区套上的一对 `==` 可能正好
    // 落在这两个 span 的两端，先按软换行联合识别，再按原 span 边界拆回，
    // 这样布局仍然能逐行读取同一套源码区间。
    if spans.iter().any(|s| {
        src.get(s.src.clone())
            .is_some_and(|text| text.contains('='))
    }) {
        let mut out = Vec::with_capacity(spans.len());
        let mut start = 0;
        while start < spans.len() {
            let mut end = start + 1;
            while end < spans.len()
                && spans[end - 1].style == spans[end].style
                && !spans[end].style.code
                && !spans[end].style.math
                && src
                    .get(spans[end - 1].src.end..spans[end].src.start)
                    .is_some_and(|gap| gap == "\n")
            {
                end += 1;
            }

            if end == start + 1 {
                out.extend(mark_highlights_local(&spans[start..end], src));
            } else {
                let joined = InlineSpan {
                    src: spans[start].src.start..spans[end - 1].src.end,
                    style: spans[start].style,
                };
                for marked in mark_highlights_local(std::slice::from_ref(&joined), src) {
                    for original in &spans[start..end] {
                        let from = marked.src.start.max(original.src.start);
                        let to = marked.src.end.min(original.src.end);
                        if from < to {
                            out.push(InlineSpan {
                                src: from..to,
                                style: marked.style,
                            });
                        }
                    }
                }
            }
            start = end;
        }
        return out;
    }
    spans.to_vec()
}

fn mark_highlights_local(spans: &[InlineSpan], src: &str) -> Vec<InlineSpan> {
    // 快速路径：整组片段连一个 `=` 都没有，直接返回原样。
    // 这一条把绝大多数段落的开销降到零。
    if !spans.iter().any(|s| {
        src.get(s.src.clone())
            .is_some_and(|t| t.contains('='))
    }) {
        return spans.to_vec();
    }

    let mut out: Vec<InlineSpan> = Vec::with_capacity(spans.len());
    for span in spans {
        let Some(text) = src.get(span.src.clone()) else {
            out.push(span.clone());
            continue;
        };
        // 行内代码里的 `==` **不算**高亮：`a == b` 在代码里就是相等判断。
        if span.style.code || span.style.math {
            out.push(span.clone());
            continue;
        }
        // 两两配对：`==` 开、下一个 `==` 闭。非贪婪。
        //
        // ⚠️ **下标全部用相对 `span` 起点的偏移量**，最后再一次性加
        // `span.src.start`。早先这里相对量和绝对量混用（`last_emit` 存的是
        // 绝对偏移，`i` 是相对偏移），于是闭合定界符被算到区间外面被丢掉，
        // 「a ==重点== b」拼出来是「a ==重点 b」。混用下标是最难查的一类
        // bug，因为大部分情况下两者数值接近、看起来是对的。
        let bytes = text.as_bytes();
        // 结果按「是否高亮交替」收集，最后统一转成绝对区间
        let mut pieces: Vec<(std::ops::Range<usize>, bool)> = Vec::new();
        let mut cursor = 0usize;
        let mut i = 0usize;
        while i + 1 < bytes.len() {
            if bytes[i] != b'=' || bytes[i + 1] != b'=' {
                i += 1;
                continue;
            }
            // 找闭合的 `==`：必须非空，否则 `====` 这种会被吃穿
            let mut j = i + 2;
            while j + 1 < bytes.len() && !(bytes[j] == b'=' && bytes[j + 1] == b'=') {
                j += 1;
            }
            if j + 1 >= bytes.len() {
                // 没有闭合 → 这个 `==` 是普通文字，等用户继续输入
                i += 2;
                continue;
            }
            // 闭合与开启不能紧贴（`====` 内容是空的，不成立）
            if j == i + 2 {
                // 跳过这两个字节当普通文本
                i += 2;
                continue;
            }
            // 闭合的 `==` 后面**不能再紧跟 `=`**：`===x===` 里的 `===` 是
            // 三个等号，闭合的那个 `==` 只吃掉两个、漏下一个 `=`，于是内容
            // 变成 `=x=` —— 少了一个字符。Typora 同样不把 `===x===` 当高亮，
            // 这里必须整段放过。
            if j + 2 < bytes.len() && bytes[j + 2] == b'=' {
                i += 2;
                continue;
            }
            // 开定界符之前的普通文本
            if i > cursor {
                pieces.push((cursor..i, false));
            }
            // 高亮内容
            pieces.push((i + 2..j, true));
            cursor = j + 2;
            i = cursor;
        }
        // 尾部剩余（含没有闭合的 `==`）
        if cursor < bytes.len() {
            pieces.push((cursor..bytes.len(), false));
        }

        for (rel, hl) in pieces {
            let abs = span.src.start + rel.start..span.src.start + rel.end;
            if abs.is_empty() {
                continue;
            }
            out.push(InlineSpan {
                src: abs,
                style: if hl {
                    InlineStyle {
                        highlight: true,
                        ..span.style
                    }
                } else {
                    span.style
                },
            });
        }
    }
    out
}

/// 从围栏 info 串里取出语言名。
///
/// 处理 `rust`、`rust,ignore`、`{.rust}`、`rust title=x` 四种写法。
/// 把区间两端同类定界符剥掉。
///
/// pulldown-cmark 的 `Event::Code` / `Event::InlineMath` 给的区间**含定界符**
/// （`` `x` `` → 整个三字节）。布局层要靠「紧贴内容的同类字符」识别标记，
/// 所以这里必须先把定界符摘干净。
fn trim_delims(src: &str, r: Range<usize>, delim: char) -> Range<usize> {
    let Some(text) = src.get(r.clone()) else {
        return r;
    };
    let lead = text.chars().take_while(|c| *c == delim).count();
    if lead == 0 {
        return r;
    }
    let trail = text.chars().rev().take_while(|c| *c == delim).count();
    let start = r.start + lead;
    let end = r.end.saturating_sub(trail);
    if start >= end {
        // 区间被剥空了（用户正在输入，比如只有 "`"）→ 交回原区间，
        // 宁可原样显示也不要把内容弄丢
        return r;
    }
    start..end
}

/// 脚注引用 `[^id]` 剥掉定界符后的区间（只剩 `id`）。
///
/// 返回 `None` 表示「剥完就空了 / 形态不对」，调用方应退回原区间 ——
/// 用户正在输入 `[^` 时就是这样，那时原样显示才符合直觉。
fn footnote_inner(src: &str, r: Range<usize>) -> Option<Range<usize>> {
    let text = src.get(r.clone())?;
    let rest = text.strip_prefix("[^")?;
    let end = rest.rfind(']')?;
    if end == 0 || end + 1 != rest.len() {
        return None;
    }
    Some(r.start + 2..r.start + 2 + end)
}

fn normalize_lang(info: &str) -> Option<String> {
    let s = info.trim();
    if s.is_empty() {
        return None;
    }
    // `{.rust}` / `{#id .cls}` 属性写法：花括号里第一个 `.` 之后的部分
    if s.starts_with('{') {
        let inner = s.trim_start_matches('{').trim_end_matches('}');
        let lang = inner
            .split_whitespace()
            .find_map(|t| t.strip_prefix('.'))
            .unwrap_or("");
        return if lang.is_empty() {
            None
        } else {
            Some(lang.to_string())
        };
    }
    // 只要第一个词：`rust,ignore` / `rust title="a.c"` 都取 rust
    let first = s.split_whitespace().next().unwrap_or("");
    let first = first.split(',').next().unwrap_or("");
    if first.is_empty() {
        None
    } else {
        Some(first.to_string())
    }
}

fn heading_level(l: HeadingLevel) -> u8 {
    match l {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── front matter ──────────────────────────────────────────────

    #[test]
    fn commonmark_thematic_break_forms_parse_as_rules() {
        for src in ["---\n", "----\n", "- - -\n", "***\n", "* * *\n", "___\n", "   ---\n"] {
            assert!(
                parse(src)
                    .blocks
                    .iter()
                    .any(|b| matches!(b.kind, BlockKind::ThematicBreak)),
                "{src:?} 应是分隔线"
            );
        }
        assert!(matches!(
            parse("标题\n---\n").blocks[0].kind,
            BlockKind::Heading { level: 2 }
        ));
        assert!(
            !parse("    ---\n")
                .blocks
                .iter()
                .any(|b| matches!(b.kind, BlockKind::ThematicBreak)),
            "四空格缩进应是代码块"
        );
    }

    #[test]
    fn front_matter_becomes_its_own_block() {
        let src = "---\ntitle: 标题\ntags: [a, b]\n---\n\n正文\n";
        let doc = parse(src);
        assert!(
            matches!(doc.blocks[0].kind, BlockKind::FrontMatter),
            "首块应当是 FrontMatter，实际 {:?}",
            doc.blocks[0].kind
        );
        // `---\ntitle: 标题\ntags: [a, b]\n---` 的 UTF-8 字节长度。
        // 注意「标题」两个汉字各占 3 字节，不是字符数。
        assert_eq!(
            doc.blocks[0].src,
            0..34,
            "区间必须覆盖整个 front matter（不含闭合行之后的换行）"
        );
        assert!(doc.blocks[0].literal.contains("title: 标题"));
        // 正文仍然是普通段落，没有被吞掉
        assert!(
            doc.blocks.iter().any(|b| matches!(b.kind, BlockKind::Paragraph)),
            "正文段落必须还在"
        );
    }

    #[test]
    fn front_matter_without_closing_fence_is_not_front_matter() {
        // 未闭合：正在输入 `---` 的中间态，不能整篇变色
        let src = "---\ntitle: x\n";
        let doc = parse(src);
        assert!(
            !doc.blocks
                .iter()
                .any(|b| matches!(b.kind, BlockKind::FrontMatter)),
            "未闭合不该被认成 front matter"
        );
    }

    #[test]
    fn a_thematic_break_followed_by_body_is_not_front_matter() {
        // 用户打一条分隔线，后面跟几屏正文 —— 最常见的误吞场景。
        let src = "---\n\n第一段\n\n第二段\n\n第三段\n\n第四段\n";
        assert_eq!(
            front_matter_span(src),
            None,
            "空行超过上限就必须放弃，否则正文会被整段吞掉"
        );
        let doc = parse(src);
        assert!(
            !doc.blocks
                .iter()
                .any(|b| matches!(b.kind, BlockKind::FrontMatter)),
            "不该被认成 front matter"
        );
    }

    #[test]
    fn front_matter_must_start_at_byte_zero() {
        assert_eq!(front_matter_span("\n---\na: 1\n---\n"), None);
        assert_eq!(front_matter_span(" ---\na: 1\n---\n"), None);
        assert!(front_matter_span("---\na: 1\n---\n").is_some());
    }

    #[test]
    fn front_matter_is_literal_so_yaml_is_not_parsed_as_markdown() {
        // `**粗体**` 在 front matter 里必须原样保留，不能被当成行内标记。
        let src = "---\ntitle: **不是粗体**\n---\n\n正文\n";
        let doc = parse(src);
        let fm = &doc.blocks[0];
        assert!(matches!(fm.kind, BlockKind::FrontMatter));
        assert!(
            fm.inlines.is_empty(),
            "front matter 不该产生任何行内片段，实际 {:?}",
            fm.inlines
        );
        assert!(fm.literal.contains("**不是粗体**"));
    }

    #[test]
    fn front_matter_only_document_parses() {
        let src = "---\ntitle: x\n---";
        let doc = parse(src);
        let fm: Vec<_> = doc
            .blocks
            .iter()
            .filter(|b| matches!(b.kind, BlockKind::FrontMatter))
            .collect();
        assert_eq!(fm.len(), 1, "有且只有一个 front matter 块");
        assert_eq!(fm[0].src, 0..src.len(), "整篇都是 front matter");
        // front matter 之后的块只能是空壳（空行被 pulldown 丢掉后可能
        // 残留零长块），不能有实质内容。
        let rest: Vec<_> = doc.blocks[1..]
            .iter()
            .filter(|b| !b.src.is_empty() && !matches!(b.kind, BlockKind::Blank))
            .collect();
        assert!(rest.is_empty(), "除 front matter 外不该有实质内容，实际 {rest:?}");
    }

    /// pulldown 只认「标记独占一行」；同行自定义标题与 Obsidian 的折叠
    /// 标志（`]-`）都靠源码级 `detect_callout_head` 补认 —— 这也让
    /// README 承诺的「`[!NOTE]` 后可跟自定义标题」真正生效（此前
    /// pulldown 对它返回 None，标题分支根本没机会跑）。
    #[test]
    fn callout_head_is_detected_from_source_inclusively() {
        for (src, kind_expected, folded) in [
            ("> [!NOTE]\n> 内容\n", true, false),
            ("> [!NOTE] 标题\n> 内容\n", true, false),
            ("> [!NOTE]-\n> 内容\n", true, true),
            ("> [!NOTE]- 标题\n> 内容\n", true, true),
            ("> [!TIP]-\n> 内容\n", true, true),
            // `-` 必须紧贴闭合 `]`：标题里碰巧出现 `]-` 不算折叠
            ("> [!NOTE] 注意]-\n> 内容\n", true, false),
            // 正文里出现 `[!NOTE]` 不是 callout —— 必须在行头
            ("> 正文提到 [!NOTE]\n> 内容\n", false, false),
            // 未收录类型照样是提示块（Obsidian 行为），折叠标志照认
            ("> [!FOO]-\n> 内容\n", true, true),
            ("> [!FOO] 部署\n> 内容\n", true, false),
            ("> [!info]\n> 内容\n", true, false),
            // 名字得像个单词：空白 / 空 / 过长不算
            ("> [!FOO BAR]\n> 内容\n", false, false),
            ("> [!]\n> 内容\n", false, false),
        ] {
            let doc = parse(src);
            assert_eq!(
                doc.blocks[0].callout.is_some(),
                kind_expected,
                "callout 判定：{src:?}"
            );
            assert_eq!(doc.blocks[0].callout_fold, folded, "折叠标志：{src:?}");
        }
    }

    /// 自定义类型落到 `Custom` 变体；名字不进枚举，显示层从源码提取。
    #[test]
    fn unknown_callout_types_become_custom() {
        let doc = parse("> [!FOO]-\n> 内容\n");
        assert_eq!(doc.blocks[0].callout, Some(CalloutKind::Custom));
        let doc = parse("> [!FOO BAR]\n> 内容\n");
        assert_eq!(doc.blocks[0].callout, None);
    }

    fn callouts_keep_container_ranges_and_nested_tables() {
        for (tag, kind) in [
            ("NOTE", CalloutKind::Note),
            ("tip", CalloutKind::Tip),
            ("IMPORTANT", CalloutKind::Important),
            ("WARNING", CalloutKind::Warning),
            ("CAUTION", CalloutKind::Caution),
        ] {
            let source = format!(
                "> [!{tag}]\n> text\n>\n> | a | b |\n> | --- | --- |\n> | c | d |\n\nend\n"
            );
            let doc = parse(&source);
            let quote = &doc.blocks[0];
            assert_eq!(quote.kind, BlockKind::Quote);
            assert_eq!(quote.callout, Some(kind));
            assert!(
                quote
                    .children
                    .iter()
                    .any(|b| matches!(b.kind, BlockKind::Table { .. }))
            );
            assert!(
                doc.blocks
                    .windows(2)
                    .all(|b| b[0].src.end <= b[1].src.start)
            );
        }
        assert_eq!(parse("> [!UNKNOWN]\n> text\n").blocks[0].callout, None);
    }

    #[test]
    fn empty_source_yields_no_blocks() {
        let d = parse("");
        assert!(d.blocks.is_empty(), "got {:?}", d.blocks);
    }

    #[test]
    fn heading_block_covers_its_source() {
        let src = "# 你好\n";
        let d = parse(src);
        assert_eq!(d.blocks.len(), 1);
        assert_eq!(d.blocks[0].kind, BlockKind::Heading { level: 1 });
        assert_eq!(d.blocks[0].src, 0..src.len());
    }

    #[test]
    fn block_ranges_are_sorted_and_non_overlapping() {
        // 增量重解析全靠这个不变量。乱序或重叠会让「只重解析受影响的块」
        // 退化成「重解析整个文档」，性能直接崩。
        let src = "# t\n\npara one\n\n- a\n- b\n\n> q\n\n```rs\nlet x=1;\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
        let d = parse(src);
        let mut prev_end = 0;
        for b in &d.blocks {
            assert!(b.src.start >= prev_end, "overlap at {:?}", b.src);
            assert!(b.src.end <= src.len(), "out of range {:?}", b.src);
            assert!(
                b.src.start < b.src.end || b.is_blank(),
                "empty range {:?}",
                b
            );
            prev_end = b.src.end;
        }
    }

    #[test]
    fn paragraphs_and_blank_lines_are_separate_blocks() {
        let src = "one\n\ntwo\n";
        let d = parse(src);
        let paras: Vec<_> = d
            .blocks
            .iter()
            .filter(|b| matches!(b.kind, BlockKind::Paragraph))
            .collect();
        assert_eq!(paras.len(), 2);
        // 空行必须是独立块：Enter 拆块 / Backspace 并块都靠它
        assert!(d.blocks.iter().any(|b| b.is_blank()));
    }

    #[test]
    fn inline_bold_and_italic_produce_separate_spans_with_source_ranges() {
        let src = "a **b** *c*\n";
        let d = parse(src);
        let p = &d.blocks[0];
        let styled: Vec<_> = p.inlines.iter().filter(|s| s.style != InlineStyle::NONE).collect();
        assert_eq!(styled.len(), 2, "got {:?}", p.inlines);
        // 片段里的文本必须是它声明的字节区间
        for s in styled {
            let text = &src[s.src.start..s.src.end];
            assert!(
                text.contains('b') || text.contains('c'),
                "bad span {:?}",
                text
            );
        }
    }

    #[test]
    fn inline_code_is_marked_as_code() {
        let src = "see `x = 1`\n";
        let d = parse(src);
        assert!(
            d.blocks[0].inlines.iter().any(|s| s.style.code),
            "no code span in {:?}",
            d.blocks[0].inlines
        );
    }

    #[test]
    fn nested_bold_italic_union_styles() {
        let src = "***x***\n";
        let d = parse(src);
        let strong_italic: Vec<_> = d.blocks[0]
            .inlines
            .iter()
            .filter(|s| s.style.bold && s.style.italic)
            .collect();
        assert_eq!(strong_italic.len(), 1, "got {:?}", d.blocks[0].inlines);
    }

    #[test]
    fn task_list_item_records_checked_state() {
        let src = "- [x] done\n- [ ] todo\n";
        let d = parse(src);
        let states: Vec<Option<bool>> = d
            .blocks
            .iter()
            .filter_map(|b| match b.kind {
                // 普通列表项是 None，任务列表项是 Some(勾没勾)
                BlockKind::ListItem { checked, .. } => Some(checked),
                _ => None,
            })
            .filter(|c| c.is_some())
            .collect();
        assert_eq!(states, vec![Some(true), Some(false)]);
    }

    #[test]
    fn list_item_depth_increases_with_nesting() {
        let src = "- a\n  - b\n    - c\n";
        let d = parse(src);
        fn collect(b: &Block, out: &mut Vec<u8>) {
            if let BlockKind::ListItem { depth, .. } = b.kind {
                out.push(depth);
            }
            for c in &b.children {
                collect(c, out);
            }
        }
        let mut depths = Vec::new();
        for b in &d.blocks {
            collect(b, &mut depths);
        }
        assert_eq!(depths, vec![0, 1, 2], "got {:?}", depths);
    }

    #[test]
    fn fenced_code_captures_literal_and_language() {
        let src = "```rust\nfn main() {}\n```\n";
        let d = parse(src);
        let b = &d.blocks[0];
        assert_eq!(
            b.kind,
            BlockKind::CodeBlock {
                lang: Some("rust".into()),
                fence: '`',
                fence_len: 3,
                closed: true,
                chash: content_hash(&src.as_bytes()[b.src.clone()])
            }
        );
        assert!(b.literal.contains("fn main()"), "literal={:?}", b.literal);
    }

    #[test]
    fn oversized_fenced_code_does_not_duplicate_body_in_ast() {
        let body = "x".repeat(MAX_CODE_LITERAL_BYTES + 1);
        let src = format!("```text\n{body}\n```\n");
        let d = parse(&src);
        let b = &d.blocks[0];
        assert!(matches!(b.kind, BlockKind::CodeBlock { .. }));
        assert!(b.literal.is_empty(), "大代码块不应再复制 literal");
        assert!(src[b.src.clone()].contains(&body));
    }

    #[test]
    fn oversized_unicode_code_does_not_leave_a_truncated_literal() {
        let body = "中".repeat(MAX_CODE_LITERAL_BYTES / 3 + 2);
        let src = format!("```text\n{body}\n```\n");
        let d = parse(&src);
        assert!(d.blocks[0].literal.is_empty());
    }

    #[test]
    fn mermaid_fence_is_its_own_block_kind() {
        let src = "```mermaid\ngraph TD;\n```\n";
        let d = parse(src);
        assert_eq!(d.blocks[0].kind, BlockKind::Mermaid);
    }

    #[test]
    fn unclosed_fence_is_marked_not_closed() {
        // 输入过程中围栏几乎总是未闭合的，这个状态必须能被渲染层区分，
        // 否则每敲一个字符代码块都会闪一下。
        let src = "```py\nprint(1)\n";
        let d = parse(src);
        match &d.blocks[0].kind {
            BlockKind::CodeBlock { closed, lang, .. } => {
                assert!(!closed, "should be open");
                assert_eq!(lang.as_deref(), Some("py"));
            }
            other => panic!("unexpected kind {:?}", other),
        }
    }

    #[test]
    fn tilde_fence_is_distinguished_from_backtick() {
        let src = "~~~js\nlet a=1;\n~~~\n";
        let d = parse(src);
        match &d.blocks[0].kind {
            BlockKind::CodeBlock {
                fence, fence_len, ..
            } => {
                assert_eq!(*fence, '~');
                assert_eq!(*fence_len, 3);
            }
            other => panic!("unexpected kind {:?}", other),
        }
    }

    #[test]
    fn blockquote_nests_children() {
        let src = "> quoted\n";
        let d = parse(src);
        let q = d
            .blocks
            .iter()
            .find(|b| b.kind == BlockKind::Quote)
            .expect("no quote");
        assert!(!q.children.is_empty(), "quote should contain the paragraph");
    }

    #[test]
    fn block_at_returns_containing_block() {
        let src = "# a\n\nb\n";
        let d = parse(src);
        // 偏移 2 在标题内
        assert_eq!(d.block_at(2), Some(0));
        let para = d
            .blocks
            .iter()
            .position(|b| matches!(b.kind, BlockKind::Paragraph))
            .expect("no paragraph");
        // 落在段落正文字节上 -> 命中段落
        let start = d.blocks[para].src.start;
        assert_eq!(d.block_at(start + 1), Some(para));
        assert_eq!(d.block_at(d.blocks[para].src.end), Some(para));
    }

    #[test]
    fn block_at_paragraph_start_snaps_to_the_blank_line_before_it() {
        // 这是有意的取舍：offset 正好等于前一块的 end 时归给前一块。
        // 用户敲完 Enter 的那一刻 offset 就是这个值，归给「刚敲完的那块」
        // 才符合直觉。
        let src = "# a\n\nb\n";
        let d = parse(src);
        let para = d
            .blocks
            .iter()
            .position(|b| matches!(b.kind, BlockKind::Paragraph))
            .expect("no paragraph");
        assert_eq!(d.block_at(d.blocks[para].src.start), Some(para - 1));
    }

    #[test]
    fn blank_blocks_exist_between_blocks() {
        // 空行必须成为独立块：Enter 拆块 / Backspace 并块都靠它定位。
        let src = "# a\n\nb\n";
        let d = parse(src);
        let kinds: Vec<_> = d.blocks.iter().map(|b| b.is_blank()).collect();
        assert_eq!(kinds, vec![false, true, false], "got {:?}", kinds);
    }

    #[test]
    fn affected_blocks_includes_touching_container_blocks() {
        // 改列表里的一行会改变整块的嵌套结构，所以整块都要重来
        let src = "- a\n- b\n- c\n";
        let d = parse(src);
        let range = 2..3;
        let affected = d.affected_blocks(&range);
        assert!(
            !affected.is_empty(),
            "editing a list line must dirty the list"
        );
    }

    #[test]
    fn headings_collected_in_document_order() {
        let src = "# a\n\n## b\n\n### c\n";
        let d = parse(src);
        let hs = d.all_headings();
        assert_eq!(hs.len(), 3);
        assert_eq!(hs[0].0, 1);
        assert_eq!(hs[1].0, 2);
        assert_eq!(hs[2].0, 3);
        assert!(hs[0].1.start < hs[1].1.start && hs[1].1.start < hs[2].1.start);
    }

    #[test]
    fn inline_spans_of_one_block_are_contiguous_after_merging() {
        // 不变量：同一个块里，片段要么首尾相接，要么被样式边界隔开。
        // 段落内不应出现空洞 —— 空洞会让选区矩形算错。
        let src = "中文**加粗**继续，*斜体*结尾\n";
        let d = parse(src);
        let mut cursor = d.blocks[0].src.start;
        for s in &d.blocks[0].inlines {
            assert!(
                s.src.start >= cursor,
                "hole/overlap at {:?} cursor={:?}",
                s.src,
                cursor
            );
            cursor = s.src.end;
        }
    }

    #[test]
    fn table_produces_a_table_block_with_cells() {
        let src = "| h1 | h2 |\n|---|--:|\n| a | b |\n";
        let d = parse(src);
        let t = d
            .blocks
            .iter()
            .find(|b| matches!(b.kind, BlockKind::Table { .. }))
            .expect("no table block");
        assert_eq!(
            t.rows.len(),
            2,
            "header + one body row, got {:?}",
            t.rows.len()
        );
        assert!(t.rows[0].header, "first row is the header");
        assert_eq!(t.rows[0].cells.len(), 2);
        assert!(!t.rows[1].header);
        match &t.kind {
            BlockKind::Table { align, has_header } => {
                assert!(has_header);
                assert_eq!(align.len(), 2, "got {:?}", align);
                assert_eq!(align[1], Align::Right, "second column is right aligned");
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn inline_code_span_excludes_the_backticks() {
        // 区间含反引号的话，布局层会把反引号当正文显示出来。
        let src = "见 `x` 段\n";
        let d = parse(src);
        let code: Vec<_> = d.blocks[0]
            .inlines
            .iter()
            .filter(|s| s.style.code)
            .collect();
        assert_eq!(code.len(), 1, "{:?}", d.blocks[0].inlines);
        assert_eq!(&src[code[0].src.start..code[0].src.end], "x");
    }

    #[test]
    fn inline_code_with_inner_backtick_keeps_its_content() {
        // ``a`b`` 内容里就有反引号，不能被当成定界符剥掉
        let src = "``a`b``\n";
        let d = parse(src);
        let code: Vec<_> = d.blocks[0]
            .inlines
            .iter()
            .filter(|s| s.style.code)
            .collect();
        assert_eq!(code.len(), 1);
        assert_eq!(&src[code[0].src.start..code[0].src.end], "a`b");
    }

    #[test]
    fn lone_backtick_does_not_swallow_content() {
        // 用户正在输入时可能只有一个 `。剥空了就交回原区间，宁可丑不可丢。
        let src = "a ` b\n";
        let d = parse(src);
        for b in &d.blocks {
            assert!(b.src.end <= src.len());
        }
    }

    #[test]
    fn ordered_list_items_are_marked_ordered() {
        let src = "1. 一\n2. 二\n";
        let d = parse(src);
        let flags: Vec<bool> = d
            .blocks
            .iter()
            .filter_map(|b| match b.kind {
                BlockKind::ListItem { ordered, .. } => Some(ordered),
                _ => None,
            })
            .collect();
        assert_eq!(flags, vec![true, true]);
    }

    #[test]
    fn bullet_list_items_are_not_ordered() {
        let src = "- a\n- b\n";
        let d = parse(src);
        let flags: Vec<bool> = d
            .blocks
            .iter()
            .filter_map(|b| match b.kind {
                BlockKind::ListItem { ordered, .. } => Some(ordered),
                _ => None,
            })
            .collect();
        assert_eq!(flags, vec![false, false]);
    }

    #[test]
    fn ordered_list_marker_text_is_captured() {
        let src = "3. 第三\n";
        let d = parse(src);
        let marker = d.blocks.iter().find_map(|b| match &b.kind {
            BlockKind::ListItem { marker, .. } if !marker.is_empty() => Some(marker.clone()),
            _ => None,
        });
        assert_eq!(marker.as_deref(), Some("3. "));
        assert!(
            marker.as_deref().unwrap().ends_with(' '),
            "标记必须含尾随空格"
        );
    }

    #[test]
    fn nested_quote_list_keeps_structure() {
        let src = "> - 项目\n";
        let d = parse(src);
        let quote = d
            .blocks
            .iter()
            .find(|b| b.kind == BlockKind::Quote)
            .expect("no quote");
        fn depth(b: &Block) -> Option<u8> {
            b.children.iter().find_map(|c| match c.kind {
                BlockKind::ListItem { depth, .. } => Some(depth),
                _ => None,
            })
        }
        // 引用不计入列表深度：缩进由布局层按祖先结构算，
        // 混进来会在 `> - x` 上被缩进两次。
        assert_eq!(depth(quote), Some(0));
    }

    #[test]
    fn fence_info_variants_all_yield_the_language() {
        // 围栏语言名的四种写法都要归一，否则高亮会在某些文档上静默失效。
        assert_eq!(normalize_lang("rust"), Some("rust".into()));
        assert_eq!(normalize_lang("rust,ignore"), Some("rust".into()));
        assert_eq!(normalize_lang("rust title=\"a.c\""), Some("rust".into()));
        assert_eq!(normalize_lang("{.rust}"), Some("rust".into()));
        assert_eq!(normalize_lang(""), None);
        assert_eq!(normalize_lang("   "), None);
    }

    #[test]
    fn blank_lines_survive_the_round_trip() {
        // 防丢数据：空行不产生事件，但不补回去的话一保存就没了。
        let src = "a\n\n\n\nb\n";
        let d = parse(src);
        let blanks: Vec<_> = d.blocks.iter().filter(|b| b.is_blank()).collect();
        assert_eq!(blanks.len(), 1, "the 3 blank lines form one blank block");
    }

    #[test]
    fn blank_block_range_spans_all_its_newlines() {
        let src = "a\n\n\nb\n";
        let d = parse(src);
        let b = d.blocks.iter().find(|b| b.is_blank()).expect("no blank");
        assert_eq!(
            &src[b.src.start..b.src.end],
            "\n\n",
            "got {:?}",
            &src[b.src.start..b.src.end]
        );
    }

    #[test]
    fn every_source_byte_is_covered_by_exactly_one_block() {
        // 最强的不变量：所有块首尾相接盖满全文。
        // 有任何空洞就意味着保存时会丢字符。
        for src in [
            "# a\n\npara\n\n- x\n- y\n\n> q\n\n```rs\ncode\n```\n\ntail",
            "no blank lines at all",
            "\n\n\n",
            "| a | b |\n|---|---|\n| 1 | 2 |\n\nend",
            "> - nested\n>   - deeper\n> \n> text",
        ] {
            let d = parse(src);
            let mut cursor = 0;
            for b in &d.blocks {
                assert_eq!(
                    b.src.start, cursor,
                    "gap/overlap at {:?} in {:?}",
                    b.src, src
                );
                cursor = b.src.end;
            }
            assert_eq!(cursor, src.len(), "tail not covered for {:?}", src);
        }
    }

    #[test]
    fn parse_is_deterministic() {
        // 同样的输入必须给出同样的输出，否则增量重解析无法复用缓存。
        let src = "# t\n\n- a\n  - b\n\n> q\n\n```rs\nx\n```\n";
        assert_eq!(parse(src), parse(src));
    }

    #[test]
    fn crlf_source_does_not_break_ranges() {
        let src = "# a\r\n\r\nb\r\n";
        let d = parse(src);
        for b in &d.blocks {
            assert!(b.src.end <= src.len());
            assert!(
                src.get(b.src.start..b.src.end).is_some(),
                "invalid range {:?}",
                b.src
            );
        }
    }

    #[test]
    fn degenerate_input_does_not_panic() {
        // 上一版有个 bug：退化输入会让 `for` 里的 `continue` 只跳内层循环，
        // 片段重复。空/畸形输入必须全部安全。
        for src in [
            "",
            "\n",
            "\n\n\n",
            "#",
            "# ",
            "- ",
            "-",
            ">",
            ">",
            "```",
            "```\n",
            "|",
            "||",
            "[]()",
            "**",
            "*",
            "$",
            "$$",
            "$x$",
            "> - - -",
            "[a](b",
            "\t",
            "   \n   \n",
            "1. ",
            "#".repeat(100).as_str(),
        ] {
            let d = parse(src);
            for b in &d.blocks {
                assert!(
                    b.src.end <= src.len(),
                    "{:?} out of range for {:?}",
                    b.src,
                    src
                );
            }
        }
    }
}

#[cfg(test)]
mod math_tests {
    use super::*;

    /// `$$...$$` 必须成为 MathBlock —— 以前它是 Paragraph，
    /// 于是 `$$` 原样显示在屏幕上。
    #[test]
    fn display_math_becomes_a_math_block() {
        let src = "before\n\n$$\nE = mc^2\n$$\n\nafter\n";
        let d = parse(src);
        let math: Vec<_> = d
            .blocks
            .iter()
            .filter(|b| matches!(b.kind, BlockKind::MathBlock))
            .collect();
        assert_eq!(
            math.len(),
            1,
            "应恰好有一个数学块，实际 {:?}",
            d.blocks.iter().map(|b| &b.kind).collect::<Vec<_>>()
        );
        assert!(
            math[0].literal.contains("E = mc^2"),
            "公式内容应进 literal，实际 {:?}",
            math[0].literal
        );
        // 定界符不该留在 literal 里
        assert!(
            !math[0].literal.contains("$$"),
            "literal 里不该还有 $$，实际 {:?}",
            math[0].literal
        );
    }

    /// 公式里混了普通文本时**不要**升级 —— 否则普通内容会被吞进 literal
    #[test]
    fn math_mixed_with_text_stays_a_paragraph() {
        for src in ["文字 $$x$$ 还有文字\n", "文字 $$x$$\n"] {
            let d = parse(src);
            let para = d
                .blocks
                .iter()
                .find(|b| matches!(b.kind, BlockKind::Paragraph))
                .expect("混排不该升级成数学块");
            assert!(
                para.inlines
                    .iter()
                    .any(|span| src[span.src.clone()].contains("文字")),
                "公式前的正文不能丢"
            );
        }
    }

    /// 行内公式仍然是行内的，且去掉 `$`
    #[test]
    fn inline_math_keeps_the_dollars_out_of_the_text() {
        let src = "值 $a^2+b^2$ 结束\n";
        let d = parse(src);
        let para = d
            .blocks
            .iter()
            .find(|b| !b.inlines.is_empty())
            .expect("应有段落");
        let text: String = para.inlines.iter().map(|s| &src[s.src.clone()]).collect();
        assert!(!text.contains('$'), "行内公式的 $ 应被去掉，实际 {text:?}");
        assert!(para.inlines.iter().any(|s| s.style.math), "应带 math 样式");
    }
}

/// 增量结果与全量结果是否一致（结构 + 行内）。
#[cfg(test)]
fn same_doc(a: &Doc, b: &Doc) -> bool {
    if a.blocks.len() != b.blocks.len() {
        return false;
    }
    for (x, y) in a.blocks.iter().zip(b.blocks.iter()) {
        if x.kind != y.kind || x.src != y.src {
            return false;
        }
        if x.inlines.len() != y.inlines.len() {
            return false;
        }
        for (i, j) in x.inlines.iter().zip(y.inlines.iter()) {
            if i.style != j.style || i.src != j.src {
                return false;
            }
        }
    }
    true
}

/// 上下文选得足够「坏」：覆盖跨行构造的开启、块边界的扰动、
/// 容器块的懒续行。只测段中的话，这份差分会全绿，等于没测。
///
/// 偏移一律用 [`at`] 从字符串里现算 —— CJK 是 3 字节/字，手写数字
/// 几乎必然落在字符中间。
#[cfg(test)]
const INERT_BASES: &[(&str, &str, usize, &str)] = &[
    // (源文本, 锚点子串, 第几个字符之后, 上下文名)
    ("普通的一段正文。\n\n后文。\n", "普通", 1, "段中"),
    ("普通的一段正文。\n\n后文。\n", "普通的一段正文", 1, "段尾"),
    ("普通的一段正文。\n\n后文。\n", "普通的一段正文。\n\n", 0, "行首"),
    ("一句话 *粗* 结尾。\n\n后文。\n", "一句话 *", 0, "跟星号后"),
    ("一句话 `代码 在这里。\n\n后文。\n", "一句话 ", 0, "未闭合反引号段"),
    ("一句话 **粗体 在这里。\n\n后文。\n", "一句话 ", 0, "未闭合星号段"),
    ("一句话 $公式 在这里。\n\n后文。\n", "一句话 ", 0, "未闭合公式段"),
    ("- 列表项内容\n  续行内容\n\n后文。\n", "- 列表", 0, "列表项中间"),
    ("> 引用内容\n> 续行内容\n\n后文。\n", "> 引用", 0, "引用中间"),
    ("一句话 [链接 在这里。\n\n后文。\n", "一句话 ", 0, "跟方括号后"),
];

/// 在 `s` 里第 `n` 个字符**之后**的字节偏移（保证落在字符边界上）。
#[cfg(test)]
fn at(s: &str, n: usize) -> usize {
    s.char_indices()
        .nth(n)
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(s.len())
}

/// **候选字符表。** 想改「哪些字符走增量」这条边界，先改这里再跑
/// [`every_candidate_character_matches_full_parse`] —— 它会逐个字符
/// 与全量解析对拍。靠猜某个字符「看起来会跨行」是不行的。
#[cfg(test)]
const INERT_CANDIDATES: &[&str] = &[
    "！", "？", "；", "：", "、", "。", "，", "“", "”", "‘", "’", "（", "）", "《", "》", "—", "…",
    "·", "「", "」", "『", "』", "～", "!", "?", ";", ":", "(", ")", "[", "]", "{", "}", "<", ">",
    "#", "*", "_", "`", "$", "\\", "|", "~", "-", "+", "=", "/", "&", "%", "^", "@", "\"", "'",
    ".", ",", "字",
];

#[cfg(test)]
mod inert_boundary_tests {
    use super::*;

    #[test]
    fn differential_is_not_vacuous() {
        // 必须先证明差分有在跑：增量路径全都返回 None 的话，
        // 后面那条「全绿」什么都不能说明。
        let took = INERT_BASES
            .iter()
            .filter(|(base, anchor, n, _)| {
                let offset = base.find(anchor).unwrap() + at(anchor, *n);
                let mut new = String::with_capacity(base.len() + 3);
                new.push_str(&base[..offset]);
                new.push('字');
                new.push_str(&base[offset..]);
                let edit = Edit {
                    start: offset,
                    old_end: offset,
                    new_end: offset + 3,
                };
                parse_incremental(&new, parse(base), &edit, &edit.prev_from(base)).is_some()
            })
            .count();
        assert!(
            took >= INERT_BASES.len() / 2,
            "差分空转：只有 {took}/{} 个上下文走到了增量",
            INERT_BASES.len()
        );
    }

    /// **核心差分**：每个候选字符、每种上下文，增量结果必须与全量一致。
    ///
    /// 这是「删掉字符白名单、只留结构自检」这条决策的全部依据。
    /// 谁想改回去或往任何方向调整，先跑这条；红了就是真的会排错。
    #[test]
    fn every_candidate_character_matches_full_parse() {
        let mut bad = Vec::new();
        for ch in INERT_CANDIDATES {
            for (base, anchor, n, label) in INERT_BASES {
                let offset = base.find(anchor).unwrap() + at(anchor, *n);
                let mut new = String::with_capacity(base.len() + ch.len());
                new.push_str(&base[..offset]);
                new.push_str(ch);
                new.push_str(&base[offset..]);
                let edit = Edit {
                    start: offset,
                    old_end: offset,
                    new_end: offset + ch.len(),
                };
                let prev = parse(base);
                if let Some((inc, _)) = parse_incremental(&new, prev, &edit, &edit.prev_from(base))
                    && !same_doc(&inc, &parse(&new))
                {
                    bad.push(format!("`{ch}` @ {label}"));
                }
            }
        }
        assert!(
            bad.is_empty(),
            "这些字符会让增量结果与全量不一致，必须退回全量：\n{}",
            bad.join("\n")
        );
    }

    /// 生产路径**必须**真的走增量：中文标点不该被字符判据挡住。
    ///
    /// 这条是「5.5ms → 0.19ms」的守门人。字符白名单复活它会立刻红。
    #[test]
    fn chinese_punctuation_takes_the_incremental_path() {
        let base = "普通的一段正文。\n\n后文。\n";
        let anchor = "普通的一段正文";
        let offset = base.find(anchor).unwrap() + anchor.len(); // `。` 之前
        for ch in ["！", "？", "；", "：", "“", "（", "—", "…"] {
            let mut new = String::with_capacity(base.len() + ch.len());
            new.push_str(&base[..offset]);
            new.push_str(ch);
            new.push_str(&base[offset..]);
            let edit = Edit {
                start: offset,
                old_end: offset,
                new_end: offset + ch.len(),
            };
            let prev = parse(base);
            assert!(
                parse_incremental(&new, prev, &edit, &edit.prev_from(base)).is_some(),
                "`{ch}` 该走增量重解析（否则每敲一次这个标点都全量重排）"
            );
        }
    }

    /// 反过来：真的会破坏自足性的编辑，必须**仍然**退回全量。
    ///
    /// 没有这条，把所有判据都删掉也能让上面几条全绿。
    #[test]
    fn genuinely_dangerous_edits_still_fall_back() {
        // 增删换行 —— 判据 1
        let base = "一段。\n\n二段。\n";
        let anchor = "一段。";
        let off = base.find(anchor).unwrap() + anchor.len();
        let new = format!("{}\n{}", &base[..off], &base[off..]);
        let edit = Edit {
            start: off,
            old_end: off,
            new_end: off + 1,
        };
        assert!(
            parse_incremental(&new, parse(base), &edit, &edit.prev_from(base)).is_none(),
            "增删换行必须退回全量"
        );

        // 未闭合围栏 —— 判据 3
        let base = "```\n代码\n";
        let anchor = "``";
        let off = base.find(anchor).unwrap() + anchor.len();
        let mut new = String::with_capacity(base.len() + 3);
        new.push_str(&base[..off]);
        new.push_str("字");
        new.push_str(&base[off..]);
        let edit = Edit {
            start: off,
            old_end: off,
            new_end: off + 3,
        };
        assert!(
            parse_incremental(&new, parse(base), &edit, &edit.prev_from(base)).is_none(),
            "未闭合围栏必须退回全量"
        );

        // 贴上块边界 —— 判据 5
        let base = "一段。\n\n二段。\n";
        let anchor = "一段。";
        let off = base.find(anchor).unwrap() + anchor.len();
        let edit = Edit {
            start: off,
            old_end: off,
            new_end: off + 1,
        };
        assert!(
            parse_incremental("#", parse(base), &edit, &edit.prev_from(base)).is_none(),
            "贴边的编辑必须退回全量"
        );
    }
}

#[cfg(test)]
mod incremental_parse_tests {
    use super::*;

    /// 确定性的小 PRNG（xorshift64*）。不引第三方 crate ——
    /// 测试必须在任何机器上复现同一串编辑，否则「偶发红」没法查。
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.0 = x;
            x.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }

        fn below(&mut self, n: usize) -> usize {
            if n == 0 {
                0
            } else {
                (self.next() % n as u64) as usize
            }
        }
    }

    /// 造一篇「什么都有」的文档。增量判据的每一条在这里都有反例：
    /// 引用定义（`]:`）、围栏、HTML、列表、引用、表格。
    fn fixture() -> String {
        let mut s = String::new();
        s.push_str("# 标题一\n\n");
        s.push_str("第一段正文，带**粗体**和 `代码` 还有 [链接](https://a.b)。\n\n");
        s.push_str("- 列表项甲\n- 列表项乙\n  - 嵌套项\n\n");
        s.push_str("> 引用第一行\n> 引用第二行\n\n");
        s.push_str("| 列 A | 列 B |\n| --- | ---: |\n| 1 | 2 |\n\n");
        s.push_str("```rust\nfn main() {}\n```\n\n");
        s.push_str("## 标题二\n\n");
        s.push_str("最后一段。\n");
        s
    }

    /// 把一次编辑作用到文本上，同时给出对应的 `Edit`。
    fn apply(text: &str, start: usize, end: usize, new: &str) -> (String, Edit) {
        let mut s = String::with_capacity(text.len() + new.len());
        s.push_str(&text[..start]);
        s.push_str(new);
        s.push_str(&text[end..]);
        (
            s,
            Edit {
                start,
                old_end: end,
                new_end: start + new.len(),
            },
        )
    }

    /// **门禁测试**：随机编辑下，只要 `parse_incremental` 敢返回 `Some`，
    /// 结果就必须与全量 `parse` 完全相同。
    ///
    /// 这是增量重解析唯一的保护网。判据放宽一点点 —— 允许跨块、允许增删
    /// 换行、忘了查引用定义、忘了自检块的类型 —— 这里立刻就会红。
    ///
    /// 编辑里**故意**掺了 `\n` / `#` / `]` / `|` / `` ` `` / `>`，
    /// 就是为了往判据的边界上撞。
    #[test]
    fn incremental_parse_never_disagrees_with_full_parse() {
        let mut rng = Rng(0x1234_5678_9abc_def0);
        let mut text = fixture();
        let mut doc = parse(&text);
        let (mut accepted, mut total) = (0usize, 0usize);

        for _ in 0..4000 {
            let n = text.len();
            let mut a = rng.below(n + 1);
            while !text.is_char_boundary(a) {
                a += 1;
            }
            let mut b = a + rng.below((n - a).min(6) + 1);
            while !text.is_char_boundary(b) {
                b += 1;
            }

            let new: String = match rng.below(8) {
                0 => "\n".into(),
                1 => "#".into(),
                2 => "]".into(),
                3 => "|".into(),
                4 => "`".into(),
                5 => ">".into(),
                6 => String::new(), // 纯删除
                _ => ["字", "a", " ", "1", "-", "*"][rng.below(6)].to_string(),
            };

            let (new_text, edit) = apply(&text, a, b, &new);
            let full = parse(&new_text);
            total += 1;
            if let Some((inc, _)) = parse_incremental(&new_text, doc.clone(), &edit, &edit.prev_from(&text)) {
                accepted += 1;
                assert_eq!(
                    inc, full,
                    "增量重解析与全量不一致！\ntext={new_text:?}\nedit={edit:?}"
                );
            }
            text = new_text;
            doc = full;
        }

        // 判据不能是「一律拒绝」—— 那样这条测试等于没测。
        assert!(
            accepted > 100,
            "接受率过低：{accepted}/{total}，增量判据可能过严到失效"
        );
    }

    /// 结构变了就必须**拒绝**，不能靠运气蒙对。
    #[test]
    fn structural_edits_are_rejected() {
        let text = "# h\n\npara\n\n- item\n";
        let doc = parse(text);

        // 在段落里敲一个字：应当接受
        let (t, e) = apply(text, 8, 8, "字");
        assert!(
            parse_incremental(&t, doc.clone(), &e, &&e.prev_from(text)).is_some(),
            "普通打字不该被拒"
        );

        // 敲换行：可能拆块，必须拒绝
        let (t, e) = apply(text, 8, 8, "\n");
        assert!(
            parse_incremental(&t, doc.clone(), &e, &&e.prev_from(text)).is_none(),
            "插入换行必须走全量"
        );

        // 在空行上敲字：会把两个块并起来，必须拒绝
        let (t, e) = apply(text, 4, 4, "x");
        assert!(
            parse_incremental(&t, doc.clone(), &e, &&e.prev_from(text)).is_none(),
            "并块必须走全量"
        );

        // 文档里有引用定义时，一律不做增量
        let with_ref = "para\n\n[a]: https://x\n";
        let d2 = parse(with_ref);
        let (t, e) = apply(with_ref, 2, 2, "字");
        assert!(
            parse_incremental(&t, d2, &e, &&e.prev_from(with_ref)).is_none(),
            "有引用定义必须走全量"
        );
    }

    /// 返回的「脏块下标」必须**真的**是那一个。
    ///
    /// 排版层拿它跳过其余单元的哈希 —— 报错了不是变慢，是**静默排错**：
    /// 没变的单元会被原样沿用，屏幕上就停在旧内容上。
    #[test]
    fn dirty_index_points_at_the_edited_block() {
        let text = "# h\n\npara\n\n## h2\n\nlast\n";
        let doc = parse(text);

        // 在 `## h2` 那一块里敲一个字
        let at = text.find("h2").unwrap() + 2;
        let (t, e) = apply(text, at, at, "字");
        let (inc, dirty) = parse_incremental(&t, doc.clone(), &e, &&e.prev_from(text)).expect("普通打字应当接受");
        assert_eq!(inc, parse(&t), "结果必须与全量一致");
        let got = &t[inc.blocks[dirty.index].src.clone()];
        assert!(got.starts_with("## h2"), "脏块应当是 `## h2`，实际 {got:?}");
        assert_eq!(dirty.start, at);
        assert_eq!(dirty.new_end, at + 3);

        // 换到第一块里敲，脏块下标也要跟着变
        let (t2, e2) = apply(text, 2, 2, "字");
        let (inc2, dirty2) =
            parse_incremental(&t2, doc.clone(), &e2, &&e2.prev_from(text)).expect("普通打字应当接受");
        assert_eq!(inc2, parse(&t2), "结果必须与全量一致");
        let got2 = &t2[inc2.blocks[dirty2.index].src.clone()];
        assert!(got2.starts_with('#'), "脏块应当是那个标题，实际 {got2:?}");
        assert_ne!(dirty.index, dirty2.index, "两处编辑的脏块下标不该相同");
    }
}

#[cfg(test)]
mod highlight_tests {
    use super::*;

    /// `==x==` 里的内容要带高亮标。
    #[test]
    fn marks_highlighted_text() {
        let src = "a ==重点== b";
        let doc = parse(src);
        let spans: Vec<_> = doc
            .blocks
            .iter()
            .flat_map(|b| b.inlines.iter())
            .cloned()
            .collect();
        let hl: Vec<_> = spans.iter().filter(|s| s.style.highlight).collect();
        assert_eq!(hl.len(), 1, "应当恰好一段被标成高亮：{:?}", spans.iter().map(|s| (&s.src, s.style.highlight)).collect::<Vec<_>>());
        assert_eq!(&src[hl[0].src.clone()], "重点", "高亮区间应当是里的内容");
    }

    /// 闭合不成对时**不能吞字**：`==x` 得原样留着。
    #[test]
    fn unclosed_marker_is_left_alone() {
        let src = "a ==没闭合";
        let doc = parse(src);
        let text: String = doc
            .blocks
            .iter()
            .flat_map(|b| b.inlines.iter())
            .map(|s| src[s.src.clone()].to_string())
            .collect();
        assert_eq!(text, "a ==没闭合", "未闭合的 == 必须原样保留");
    }

    /// 行内代码里的 `==` 不算高亮。
    #[test]
    fn code_spans_do_not_highlight() {
        let src = "`a == b` 外面 ==高亮==";
        let doc = parse(src);
        let code = doc
            .blocks
            .iter()
            .flat_map(|b| b.inlines.iter())
            .find(|s| s.style.code)
            .expect("应当有一段行内代码");
        assert!(
            !code.style.highlight,
            "行内代码里的 == 是相等判断，不能当高亮"
        );
        let hl = doc
            .blocks
            .iter()
            .flat_map(|b| b.inlines.iter())
            .any(|s| s.style.highlight);
        assert!(hl, "代码外的高亮要正常识别");
    }

    /// **不能丢正文字节。** 这是解析层的第一底线。
    ///
    /// 注意断言是「剔除 == 定界符之后」仍等于原文 —— 定界符本来就该
    /// 在显示时消失（这是高亮的语义），但它不能把**内容**也带走。
    #[test]
    fn highlight_never_loses_a_byte() {
        for (src, want) in [
            ("==x==", "x"),
            ("a ==重点== b", "a 重点 b"),
            ("==A== 中间 ==B== 多个", "A 中间 B 多个"),
            ("只有 ==没闭合", "只有 ==没闭合"),
            ("==", "=="),
            ("===", "==="),
            ("===x===", "===x==="),
            ("a === b", "a === b"),
        ] {
            let doc = parse(src);
            let text: Vec<_> = doc
                .blocks
                .iter()
                .flat_map(|b| b.inlines.iter())
                .map(|s| src[s.src.clone()].to_string())
                .collect();
            let joined = text.join("");
            assert_eq!(
                joined, want,
                "「{src}」剥离定界符后应当是「{want}」，实际拼出「{joined}」"
            );
        }
    }

    /// 高亮不能吞掉**嵌套在内的其他格式**。
    ///
    /// `**==粗高亮==**` 的片段要既有粗体又有高亮 —— 合并而不是覆盖。
    #[test]
    fn highlight_composes_with_bold() {
        let src = "**==粗高亮==**";
        let doc = parse(src);
        let both: Vec<_> = doc
            .blocks
            .iter()
            .flat_map(|b| b.inlines.iter())
            .filter(|s| s.style.highlight && s.style.bold)
            .collect();
        assert_eq!(
            both.len(),
            1,
            "应当恰好一段同时是粗体+高亮，实际 {:?}",
            doc.blocks
                .iter()
                .flat_map(|b| b.inlines.iter())
                .map(|s| (src[s.src.clone()].to_string(), s.style.bold, s.style.highlight))
                .collect::<Vec<_>>()
        );
        assert_eq!(&src[both[0].src.clone()], "粗高亮");
    }

    /// 多个 `==` 要两两配对，不能跨对匹配。
    #[test]
    fn pairs_match_enclosed_pairs() {
        let src = "==A== 和 ==B==";
        let doc = parse(src);
        let hl: Vec<_> = doc
            .blocks
            .iter()
            .flat_map(|b| b.inlines.iter())
            .filter(|s| s.style.highlight)
            .map(|s| src[s.src.clone()].to_string())
            .collect();
        assert_eq!(hl, vec!["A".to_string(), "B".to_string()], "应当各自配对");
    }

    #[test]
    fn highlight_can_cross_a_soft_break() {
        let src = "==第一行\n第二行==";
        let doc = parse(src);
        let hl: Vec<_> = doc
            .blocks
            .iter()
            .flat_map(|b| b.inlines.iter())
            .filter(|s| s.style.highlight)
            .map(|s| src[s.src.clone()].to_string())
            .collect();
        assert_eq!(hl, vec!["第一行".to_string(), "第二行".to_string()]);
    }
}

#[cfg(test)]
mod footnote_tests {
    use super::*;

    /// `[^1]: 内容` 必须是独立的 Footnote 块，不是普通段落。
    #[test]
    fn a_footnote_definition_is_its_own_block() {
        let src = "正文[^1]\n\n[^1]: 这是脚注内容。\n";
        let doc = parse(src);
        let fns: Vec<_> = doc
            .blocks
            .iter()
            .filter(|b| matches!(b.kind, BlockKind::Footnote { .. }))
            .collect();
        assert_eq!(fns.len(), 1, "应当有一个脚注块，实际 {:?}", doc.blocks.iter().map(|b| b.kind.clone()).collect::<Vec<_>>());
        if let BlockKind::Footnote { id } = &fns[0].kind {
            assert_eq!(id, "1");
        }
        // 脚注的内容收在 **children** 里（Footnote 是容器块）。
        // 这是「这一行属于哪条脚注」的唯一依据 —— 行首的 `[^1]: `
        // 要按它决定显隐，所以内容不能是顶层平铺块。
        let has_content = !fns[0].inlines.is_empty()
            || fns[0]
                .children
                .iter()
                .any(|c| !c.inlines.is_empty() || !c.literal.is_empty());
        assert!(has_content, "脚注内容不能丢，children={:?}", fns[0].children.len());
        // 脚注块自身必须覆盖 `[^1]: ...` 那段源码 —— 否则拖动光标
        // 到脚注上时选不中它，用户会觉得「这几行点不动」。
        assert_eq!(&src[fns[0].src.clone()][..3], "[^1");
    }

    /// 多个脚注要各自成块。
    #[test]
    fn several_footnotes_stay_separate() {
        let doc = parse("甲[^a]乙[^b]\n\n[^a]: 注甲\n[^b]: 注乙\n");
        let ids: Vec<String> = doc
            .blocks
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::Footnote { id } => Some(id.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(ids, vec!["a".to_string(), "b".to_string()]);
    }

    /// 脚注引用本身仍留在正文里（渲染层要把它变成上标数字）。
    #[test]
    fn the_reference_survives_in_the_body() {
        let src = "正文[^1]结尾";
        let doc = parse(src);
        let body = doc.blocks.iter().find(|b| matches!(b.kind, BlockKind::Paragraph)).unwrap();
        let joined: String = body
            .inlines
            .iter()
            .map(|s| src[s.src.clone()].to_string())
            .collect();
        assert!(joined.contains("[^1]"), "引用要留在正文里，实际「{joined}」");
    }
}

#[cfg(test)]
mod style_key_tests {
    use super::*;

    /// **每个字段都必须进 key。**
    ///
    /// 这是被坑过之后加的回归：`highlight` 加进来时 `key()` 忘了登记，
    /// 于是「高亮」与「正文」拿到同一个 key，run 合并缓存把两段揉成一段，
    /// 画出来的颜色全错，而且不崩、不报错 —— 极难复现的那一类。
    ///
    /// 这里穷举每一种单字段样式，断言它的 key 与 NONE 不同、且彼此不同。
    /// 加新字段时忘了改 `key()`，这个测试会立刻失败。
    #[test]
    fn every_field_participates_in_the_key() {
        let fields: Vec<(&str, InlineStyle)> = vec![
            ("bold", InlineStyle::bold()),
            ("italic", InlineStyle::italic()),
            ("code", InlineStyle::code()),
            ("strike", InlineStyle::strike()),
            ("math", InlineStyle::math()),
            ("sup", InlineStyle::sup()),
            ("sub", InlineStyle::sub()),
            ("highlight", InlineStyle::highlight()),
            ("footnote", InlineStyle::footnote()),
        ];
        let none = InlineStyle::NONE.key();
        let mut seen: Vec<u16> = vec![none];
        for (name, st) in fields {
            let k = st.key();
            assert_ne!(k, none, "{name} 的 key 必须与 NONE 不同（说明它没被登记进 key）");
            assert!(
                !seen.contains(&k),
                "{name} 的 key {k} 与前面的样式撞了 —— 会被合并缓存揉成同一段"
            );
            seen.push(k);
        }
    }

    /// `union` 之后 key 要能反映「这是并集」。
    /// 并集的 key 不一定等于两个 key 的按位或之外的什么，但至少要
    /// 与其中任何一个不同，否则组合样式会被误当成单个样式合并。
    #[test]
    fn a_union_is_distinguishable_from_its_parts() {
        let b = InlineStyle::bold().key();
        let i = InlineStyle::italic().key();
        let bi = InlineStyle::bold().union(InlineStyle::italic()).key();
        assert_ne!(bi, b);
        assert_ne!(bi, i);
    }
}

/// `[toc]` 自动目录标记的识别。
///
/// 这里最要紧的是**判定要严格**：`[toc]` 也可能是正文里的一句说明，
/// 多一个字都不能当成目录 —— 否则用户的文字会被悄悄换成目录。
mod toc_tests {
    use super::*;

    fn kinds(src: &str) -> Vec<BlockKind> {
        parse(src)
            .blocks
            .iter()
            .map(|b| b.kind.clone())
            .collect()
    }

    #[test]
    fn a_lone_toc_line_becomes_a_toc_block() {
        let k = kinds("[toc]\n\n# 标题\n");
        assert!(
            k.iter().any(|k| matches!(k, BlockKind::Toc)),
            "`[toc]` 独立成段时应当识别成目录块，实际: {k:?}"
        );
    }

    #[test]
    fn toc_is_case_insensitive() {
        for src in ["[TOC]\n\n# 标题\n", "[Toc]\n\n# 标题\n"] {
            assert!(
                kinds(src).iter().any(|k| matches!(k, BlockKind::Toc)),
                "{src:?} 应当识别成目录块"
            );
        }
    }

    /// **不是目录的几种情况** —— 这一组才是关键。
    #[test]
    fn ordinary_text_is_not_a_toc() {
        for src in [
            "说 明 见 [toc] 一节。",   // 句中出现
            "[toc] 是什么意思？",      // 后面还有字
            "这里的 `[toc]` 是标记",    // 行内代码里
        ] {
            assert!(
                !kinds(src).iter().any(|k| matches!(k, BlockKind::Toc)),
                "{src:?} 不该被当成目录"
            );
        }
    }

    #[test]
    fn is_toc_line_trims_whitespace() {
        assert!(is_toc_line("[toc]"));
        assert!(is_toc_line("  [toc]  "));
        assert!(is_toc_line("[TOC]"));
        assert!(!is_toc_line("[toc] x"));
        assert!(!is_toc_line("x [toc]"));
        assert!(!is_toc_line(""));
        assert!(!is_toc_line("[toc"));
    }

    /// 目录块的 `src` 仍覆盖原文 —— 编辑、删除、保存都要正常。
    #[test]
    fn the_toc_block_still_owns_its_source_bytes() {
        let src = "前文。\n\n[toc]\n\n# 标题\n";
        let doc = parse(src);
        let b = doc
            .blocks
            .iter()
            .find(|b| matches!(b.kind, BlockKind::Toc))
            .expect("应当有目录块");
        // 块的 `src` 含结尾换行（本项目的一致约定，见 fill_gaps）
        assert_eq!(src.get(b.src.clone()), Some("[toc]\n"));
    }
}
