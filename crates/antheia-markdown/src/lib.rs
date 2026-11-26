//! Markdown → 块模型，每个块携带**源码字节区间**。
//!
//! 为什么必须带字节区间：整套 WYSIWYG 的坐标系是字节偏移，不是行号。
//! 没有 `src`，就无法把「光标在这个字符后面」翻译回「这是哪个块的哪个标记」，
//! 也就没法做增量重解析与 marker 隐形。
//!
//! 铁律：本 crate 不依赖 gpui、不依赖文件 IO。

use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

mod builder;
mod helpers;
mod incremental;
mod parse;
use builder::*;
pub use helpers::*;
pub use incremental::*;
pub use parse::*;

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

#[cfg(test)]
mod tests;
