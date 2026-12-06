//! Markdown 语义层：pulldown-cmark 解析（CommonMark 加 GFM 扩展：表格、任务列表、删除线、
//! 脚注、`> [!NOTE]` 提示块），转成排版要用的块和行内文字，并提供所见即所得编辑所需的
//! 纯函数：光标处露标记（[`reveal`]）、回车与退格（[`enter`]）、表格格内编辑（[`cells`]）、
//! 行内格式切换（[`format`]）、段落命令（[`paragraph`]）、局部重解析。
//!
//! 只描述内容，不涉及字号、颜色和坐标；不依赖 gpui。
//!
//! 移植自 Winc（https://github.com/DEEIX-AI/Winc，Apache-2.0 License）的
//! `crates/winc-preview/src/markdown`，按职责拆分为不超过 500 行的文件。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::path::Path;

use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, Parser, Tag, TagEnd,
};

pub use thin_vec::{ThinVec, thin_vec};

mod builder;
mod convert;
mod inline;
mod source_map;
mod util;
pub use builder::parse;
use builder::*;
pub use util::slug;
use util::*;

/// 行内图片在 [`Inline::text`] 里占的字符；第 n 个此字符对应 [`Inline::images`] 的第 n 项。
pub const IMAGE_MARK: char = '\u{FFFC}';

/// 容器块的最大嵌套层数（层）：引用、列表和列表项、脚注、`<details>` 各算一层。
///
/// 解析结果的处理按层递归（收缩容量、调整原文位置、比较、释放，以及预览的排版和绘制），数万层
/// `>` 会导致栈溢出、进程中止。超过上限的引用、列表、`<details>` 结束时不再嵌套一层，其中的块
/// 直接放进外层容器，文字仍然显示。依据 Markdown 解析器 markdown-it 的 `maxNesting` 默认值。
const MAX_NESTING: usize = 100;

/// 是否为 Markdown 文件（按扩展名判断）。
pub fn is_markdown(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        ["md", "markdown", "mdown", "mkd", "mkdn"]
            .iter()
            .any(|m| e.eq_ignore_ascii_case(m))
    })
}

/// 一个叶子块（见 [`Markdown::leaves`]）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeafRange {
    /// 在原文中的字节范围。
    pub range: Range<usize>,
    /// 是否为正文（段落、标题）：正文中回车另起一段、列表续一项；代码块、公式、表格、HTML 块中
    /// 回车只是换行。
    pub prose: bool,
    /// 是否为表格：可编辑的预览中按单元格编辑。
    pub table: bool,
}

/// 解析完成的 Markdown 文档。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Markdown {
    /// 顶层的块，依次排列；脚注的内容统一放在最后。
    pub blocks: Vec<Block>,
    /// 每个顶层块的内容哈希，与 `blocks` 一一对应。
    pub hashes: Vec<u64>,
    /// 每个顶层块的起始行号（从 0 起），与 `blocks` 一一对应，单调不减；分栏预览时两侧按它对齐
    /// 滚动。
    ///
    /// 移到最后的脚注算在原文末尾。
    pub lines: Vec<usize>,
    /// 每个顶层块在原文中的字节范围，与 `blocks` 一一对应；块里记下的原文位置（见
    /// [`SourceMap`]）都相对于范围的起点。
    ///
    /// 移到最后的脚注是脚注定义所在的范围，分隔线是原文末尾的空范围。
    pub ranges: Vec<Range<usize>>,
    /// 各叶子块（段落、标题、代码块、公式、分隔线、表格、HTML 块）按起点排列，互不重叠。
    ///
    /// 可编辑的预览中，光标所在的叶子块显示原文。
    pub leaves: Vec<LeafRange>,
    /// 原文的字节数：与当前文档的长度相比，得出解析之后又改了多少。
    pub len: usize,
    /// 原文是否包含链接引用定义（`[id]: url`）：存在时局部重解析回退全文解析。
    has_link_defs: bool,
    /// 文档是否包含 `[TOC]` / `[[TOC]]` 目录占位：存在时编辑标题回退全文解析。
    has_toc: bool,
    /// 是否已通过 [`Markdown::with_blank_lines`] 插入块间空行段落。
    blank_lines: bool,
}

/// 文字与原文的对照：文字中的字节偏移对应原文中的哪个字节偏移。
///
/// 按文字的先后记下若干段：每段文字与原文逐字节相同；由原文生成的文字（软换行换成的空格、
/// emoji、脚注编号）记一个对应点。[`SourceMap::source`] 中不在任何一段里的文字对应前一段的
/// 末尾，[`SourceMap::char_source`] 中只有对应点之后的文字有位置。
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash)]
pub struct SourceMap(ThinVec<Anchor>);

/// [`SourceMap`] 的一段：文字从 `text` 起、原文从 `source` 起的 `len` 个字节相同；`len` 为 0
/// 时只是一个对应点。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Anchor {
    text: u32,
    source: u32,
    len: u32,
}

/// 把原文的字节偏移转成 [`Anchor`] 中记录的 `u32`；超过 4 GB 时返回 `None`。
///
/// 超过 4 GB 的文件按大文件打开，不生成预览，因此不记录文字与原文的对照。


/// 一个块。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Block {
    /// 段落。
    Paragraph(Inline),
    /// 标题，级别 1 至 6。
    Heading(u8, Inline),
    /// 代码块。
    Code {
        /// 围栏后面写的第一个词；没有写语言时为空。
        lang: String,
        /// 代码，末尾不带换行。
        text: String,
        /// 代码与原文的对照，原文位置相对所在顶层块的起点；HTML 的 `<pre>` 中没有对照。
        map: SourceMap,
    },
    /// 引用；GFM 的 `> [!NOTE]` 这类提示块带上种类。
    Quote(Option<Alert>, Vec<Block>),
    /// 列表：有序列表的起始编号，无序列表为 `None`。
    List(Option<u64>, Vec<Item>),
    /// 表格：各列的对齐方式、各行单元格、第一行是不是表头（Markdown 的表格总是，HTML 写的
    /// 看第一行是不是 `<th>`）。
    Table(Vec<Align>, Vec<Vec<Inline>>, bool),
    /// 单独成行的公式（`$$…$$`、```` ```math ````）：LaTeX 原文（见 [`math`]）和公式在原文中的
    /// 起点（字节偏移，解析完成后相对所在的顶层块）。
    Math(String, usize),
    /// 分隔线和它在原文中的起点（字节偏移，解析完成后相对所在的顶层块）；HTML 的 `<hr>`、
    /// 脚注之前生成的分隔线没有对应的原文，为 `None`。
    Rule(Option<usize>),
    /// 一条脚注：编号（按正文里第一次引用的先后）和内容。
    Footnote(String, Vec<Block>),
    /// HTML 的 `<details>`：点标题（`<summary>`，没写时是「Details」）展开、收起的一块。
    Details {
        /// 是否写了 `open` 属性；带 `open` 时一开始就是展开的。
        open: bool,
        /// 标题。
        summary: Inline,
        /// 展开时显示的内容。
        blocks: Vec<Block>,
    },
}

/// 列表里的一项。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Item {
    /// 任务列表的勾选状态；不是任务时为 `None`。
    pub task: Option<bool>,
    /// 勾选框 `[ ]` 在原文中的位置（字节偏移，相对顶层块的开头）。
    ///
    /// 点击预览中的勾选框时据此修改原文；不是任务项时为 0。
    pub task_source: usize,
    /// 内容。
    pub blocks: Vec<Block>,
    /// 记号之后没有空格的空项（原文只有 `-`、`1.`）：按文字显示记号，不画圆点和序号。
    ///
    /// 输入记号后再输入空格才成为列表项；`blocks` 是记号原文构成的一个段落。
    pub bare: bool,
}

/// 表格一列的对齐方式；HTML 的 `align="center"` 等写法也归到这里的各变体。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Align {
    /// 没有指定对齐方式，按左对齐显示。
    #[default]
    None,
    /// 左对齐。
    Left,
    /// 居中。
    Center,
    /// 右对齐。
    Right,
}

/// GFM 的提示块种类（`> [!NOTE]` 等）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Alert {
    /// `[!NOTE]`。
    Note,
    /// `[!TIP]`。
    Tip,
    /// `[!IMPORTANT]`。
    Important,
    /// `[!WARNING]`。
    Warning,
    /// `[!CAUTION]`。
    Caution,
}

/// 一段行内文字：文字本身，加上按顺序覆盖全部文字的样式段。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Inline {
    /// 文字；软换行已换成空格，硬换行是 `\n`，图片是 [`IMAGE_MARK`]。
    pub text: String,
    /// 样式段：每段到 `end`（字节偏移，不含）为止，前一段的 `end` 是这一段的起点。
    pub runs: ThinVec<Run>,
    /// 链接地址，[`Style::link`] 从 1 起指向这里。
    pub links: ThinVec<String>,
    /// 图片，按在文字里出现的先后。
    pub images: ThinVec<Image>,
    /// 段落、标题的对齐：外面包着 `<p align="center">`、`<div align="center">` 这类 HTML 时
    /// 不为 [`Align::None`]（README 顶部居中的图标、徽章常用这种写法）。
    pub align: Align,
    /// 文字与原文的对照，原文位置相对于 [`Inline::source`]；由原文生成的文字（列表、表格之外
    /// 自动加的标题、front matter 的表格）为空。
    pub map: SourceMap,
    /// HTML 写的锚点（`<a id="…">`、`<a name="…">`，转成小写）：排版时记在这段文字所在块的
    /// 上边缘，链接 `#…` 可以转到这里。
    pub ids: ThinVec<String>,
    /// 这段文字最靠前的原文位置（字节偏移，相对所在顶层块的起点，见 [`Markdown::ranges`]）。
    ///
    /// 不计入哈希：排版缓存按内容取用，同样的文字挪了位置仍然命中，取出时再按记录的原文
    /// 位置偏移。
    pub source: usize,
}


/// 一段同样式的文字，范围见 [`Inline::runs`]。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Run {
    /// 这一段的终点（字节偏移，不含）。
    pub end: usize,
    /// 样式。
    pub style: Style,
}

/// 行内样式。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Style {
    /// [`Style::STRONG`] 等标志位。
    pub flags: u16,
    /// 所在链接在 [`Inline::links`] 中的序号加 1；不是链接时为 0。
    pub link: u16,
}

impl Style {
    /// 粗体。
    pub const STRONG: u16 = 1;
    /// 斜体。
    pub const EMPHASIS: u16 = 1 << 1;
    /// 删除线。
    pub const STRIKE: u16 = 1 << 2;
    /// 行内代码。
    pub const CODE: u16 = 1 << 3;
    /// 脚注引用（上标的编号）。
    pub const NOTE: u16 = 1 << 4;
    /// 上标（HTML 的 `<sup>`）。
    pub const SUP: u16 = 1 << 5;
    /// 下标（HTML 的 `<sub>`）。
    pub const SUB: u16 = 1 << 6;
    /// 行内公式：这一段文字是 LaTeX 原文，排版时按 [`math::parse`] 排成公式。
    pub const MATH: u16 = 1 << 7;
    /// 下划线（HTML 的 `<u>`、`<ins>`）。
    pub const UNDERLINE: u16 = 1 << 8;
    /// 荧光笔底色（HTML 的 `<mark>`）。
    pub const MARK: u16 = 1 << 9;
    /// 小一号的字（HTML 的 `<small>`）。
    pub const SMALL: u16 = 1 << 10;
    /// Markdown 的标记（`**`、`[`、`](网址)`、`` ` ``、`#` 等）。
    ///
    /// 可编辑的预览中，光标所在段落内光标接触到的元素显示其标记，以次要色排版（见 [`reveal`]）。
    pub const SYNTAX: u16 = 1 << 11;

    /// 是否带有标志 `flag`。
    pub fn has(self, flag: u16) -> bool {
        self.flags & flag != 0
    }
}

/// 一张图片。
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash)]
pub struct Image {
    /// 地址：相对路径、绝对路径或网址，不解析、不转义。
    pub url: String,
    /// 替代文字：图片无法显示时显示的文字。
    pub alt: String,
    /// 写明的宽度：HTML 的 `width`、`style="width: …"`，或替代文字末尾的 `|300`。
    pub width: Option<Length>,
    /// 写明的高度（像素）：HTML 的 `height`、`style="height: …"`，或替代文字末尾的 `|300x200`。
    pub height: Option<u32>,
    /// `style="zoom: …"` 写明的缩放比例（百分数），只在没有写明宽高时生效。
    pub zoom: Option<u32>,
    /// 深色外观时换用的地址：`<picture>` 里 `media="(prefers-color-scheme: dark)"` 的
    /// `<source>` 的地址（README 常这样为深色主题配一张图）。
    pub dark: Option<String>,
}

/// HTML 里写的宽度。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Length {
    /// 像素（`width="200"`、`width="200px"`）。
    Px(u32),
    /// 占一行宽度的百分比，取值单位是万分之一（`width="49.45%"` 为 4945）。
    ///
    /// 用这种写法可以让几张图并排显示。
    Percent(u32),
}


impl Markdown {
    /// 去掉各个 `Vec`、`String` 构建时多留的容量：解析结果常驻内存，留着的空位能占到一半。
    pub(crate) fn shrink(&mut self) {
        for b in &mut self.blocks {
            b.shrink();
        }
        self.blocks.shrink_to_fit();
        self.hashes.shrink_to_fit();
        self.lines.shrink_to_fit();
        self.ranges.shrink_to_fit();
        self.leaves.shrink_to_fit();
    }
}

impl Block {
    fn shrink(&mut self) {
        match self {
            Block::Paragraph(i) | Block::Heading(_, i) => i.shrink(),
            Block::Code { lang, text, map } => {
                lang.shrink_to_fit();
                text.shrink_to_fit();
                map.0.shrink_to_fit();
            }
            Block::Quote(_, blocks) | Block::Footnote(_, blocks) => {
                blocks.iter_mut().for_each(Block::shrink);
                blocks.shrink_to_fit();
            }
            Block::List(_, items) => {
                for item in items.iter_mut() {
                    item.blocks.iter_mut().for_each(Block::shrink);
                    item.blocks.shrink_to_fit();
                }
                items.shrink_to_fit();
            }
            Block::Table(aligns, rows, _) => {
                aligns.shrink_to_fit();
                for row in rows.iter_mut() {
                    row.iter_mut().for_each(Inline::shrink);
                    row.shrink_to_fit();
                }
                rows.shrink_to_fit();
            }
            Block::Math(tex, _) => tex.shrink_to_fit(),
            Block::Details { summary, blocks, .. } => {
                summary.shrink();
                blocks.iter_mut().for_each(Block::shrink);
                blocks.shrink_to_fit();
            }
            Block::Rule(_) => {}
        }
    }
}

impl Inline {
    fn shrink(&mut self) {
        self.text.shrink_to_fit();
        self.runs.shrink_to_fit();
        self.links.shrink_to_fit();
        self.images.shrink_to_fit();
        self.ids.shrink_to_fit();
        self.map.0.shrink_to_fit();
    }
}

mod autolink;
mod blank;
pub mod cells;
pub mod cell_caret;
pub mod table_cut;
pub mod delims;
mod pandoc;
mod cjk;
mod emoji;
pub mod enter;
pub mod format;
pub mod from_html;
mod front;
mod html;
mod incremental;
mod mark;
mod shrink;
pub mod syntax;
mod toc;
use syntax::{link_url, options};
pub mod math;
pub mod mermaid;
pub mod typing;
pub mod paragraph;
pub mod resize;
mod sections;
pub use sections::Section;
#[cfg(test)]
mod corpus;
pub mod reveal;
#[cfg(test)]
mod tests;
pub mod words;
