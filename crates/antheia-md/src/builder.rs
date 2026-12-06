// 本文件移植自 Winc（https://github.com/DEEIX-AI/Winc，Apache-2.0 License），
// 原文件：crates/winc-preview/src/markdown.rs；按职责拆分，逻辑未改。

use super::*;

mod core;
mod events;
mod finish;


/// 解析 `text`。
pub fn parse(text: &str) -> Markdown {
    let options = options();
    let mut builder = Builder {
        attr_ok: false,
        source: text,
        ..Builder::default()
    };
    // `\(…\)`、`\[…\]` 和公式环境换成等长的 `$$` 后解析，位置仍按原文；pandoc 表格换成等长空白，
    // 解析后再插回表格块。
    let tables = crate::pandoc::find(text);
    let masked = delims::mask(text);
    let masked: std::borrow::Cow<'_, str> = if tables.is_empty() { masked } else { crate::pandoc::mask(&masked, &tables).into() };
    for (event, range) in Parser::new_ext(&masked, options).into_offset_iter() {
        // 顶层段落开头的 1–3 个空格不属于段落（CommonMark 4.8）；段落的范围从行首算起，段首
        // 输入的空格仍属于该段落，光标在其中有位置。
        let block_start =
            if matches!(event, Event::Start(Tag::Paragraph)) && builder.stack.is_empty() {
                let line_start = text[..range.start].rfind('\n').map_or(0, |n| n + 1);
                if line_start < range.start
                    && text[line_start..range.start]
                        .bytes()
                        .all(|b| matches!(b, b' ' | b'\t'))
                {
                    line_start
                } else {
                    range.start
                }
            } else {
                range.start
            };
        // 顶层块开始的地方：不在任何容器、段落、代码块、HTML 块里。分隔线没有开始、结束两个
        // 事件，只有一个。
        if matches!(event, Event::Start(_) | Event::Rule)
            && builder.stack.is_empty()
            && builder.inline.is_none()
            && builder.code.is_none()
            && builder.html.is_none()
        {
            builder.start_at = block_start;
        }
        (builder.start, builder.cursor, builder.end) = (block_start, range.start, range.end);
        builder.event(event);
        if builder.inline.is_some() {
            let leaf = builder.leaf.get_or_insert(block_start..range.end);
            *leaf = leaf.start.min(block_start)..leaf.end.max(range.end);
        }
    }
    let mut md = builder.finish(text);
    crate::pandoc::insert(&mut md, text, tables);
    md.shrink();
    md
}

/// 正在收集行内文字的块。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Leaf {
    Paragraph,
    Heading(u8),
    /// 表格的一个单元格。
    Cell,
    /// 紧凑列表的一项里直接写的文字（没有 `Paragraph` 包着），当作段落。
    Loose,
    /// `<details>` 的标题。
    Summary,
}

/// 还没结束的容器块。
#[derive(Debug)]
pub(crate) enum Container {
    Quote(Option<Alert>, Vec<Block>),
    List(Option<u64>, Vec<Item>),
    /// 列表的一项：勾选状态、勾选框在原文中的位置（见 [`Item::task_source`]）和内容。
    Item(Option<(bool, usize)>, Vec<Block>),
    Footnote(String, Vec<Block>),
    /// `<details>`：有没有 `open`、标题、里面的块。
    Details(bool, Option<Inline>, Vec<Block>),
    /// 各列对齐、已经结束的行、正在填的一行、第一行是不是表头。
    Table(Vec<Align>, Vec<Vec<Inline>>, Vec<Inline>, bool),
}

/// 解析过程中逐步收集块和行内文字的状态。
#[derive(Debug, Default)]
pub(crate) struct Builder<'s> {
    /// 原文。
    pub(crate) source: &'s str,
    /// 上一个事件是链接、图片或行内代码的结尾：紧跟的 pandoc 属性 `{.class}`、`{=html}` 不显示。
    pub(crate) attr_ok: bool,
    /// 当前事件在原文中的范围（`start..end`），以及在其中已经对照到哪里（见 [`locate`]）。
    pub(crate) start: usize,
    pub(crate) cursor: usize,
    pub(crate) end: usize,
    /// 最近一个软换行在原文中的位置：换成的换行或空格对应这里。
    pub(crate) soft_at: usize,
    /// 正在收集的代码块与原文的对照。
    pub(crate) code_map: SourceMap,
    pub(crate) root: Vec<Block>,
    pub(crate) stack: Vec<Container>,
    pub(crate) inline: Option<(Leaf, Inline)>,
    /// 行内样式的栈：强调、链接等开始时压入，结束时弹出。
    pub(crate) styles: Vec<Style>,
    /// 正在收集替代文字的图片。
    pub(crate) image: Option<Image>,
    /// 正在收集的代码块：语言和代码。
    pub(crate) code: Option<(String, String)>,
    /// 正在收集的 HTML 块。
    pub(crate) html: Option<String>,
    /// 当前 HTML 块中已读到的 `<img>` 个数。
    pub(crate) html_images: usize,
    /// 正文里引用过的脚注标签，按第一次引用的先后；编号是位置加 1。
    pub(crate) notes: Vec<String>,
    /// 脚注的内容和定义所在的原文范围，放到文档最后。
    pub(crate) footnotes: Vec<(String, Vec<Block>, Range<usize>)>,
    /// 包着当前内容的 HTML 标签（`<p>`、`<div>`、`<center>`、`<h1>`……）各自的对齐，一层一层。
    pub(crate) aligns: Vec<Align>,
    /// 刚才有一个软换行，还没写入：段落里照原文换行；标题等处两边都是中日韩文字时不加，否则加
    /// 一个空格。
    pub(crate) soft: bool,
    /// `<picture>` 里浅色、深色外观的 `<source>` 写的地址，留给后面的 `<img>`。
    pub(crate) sources: (Option<String>, Option<String>),
    /// 正在填的 HTML 表格单元格是 `<th>`（或者正在写 `<dt>`），压了一层粗体，结束时弹出。
    pub(crate) cell_style: bool,
    /// 正在收集的代码块是文件开头的 YAML front matter。
    pub(crate) front: bool,
    /// 当前顶层块在原文里的起点（字节偏移）。
    pub(crate) start_at: usize,
    /// 各顶层块在原文中的范围，与 `root` 一一对应。
    pub(crate) ranges: Vec<Range<usize>>,
    /// 各叶子块，见 [`Markdown::leaves`]。
    pub(crate) leaves: Vec<LeafRange>,
    /// 正在收集的行内文字所在叶子块的范围：参与收集的各事件的范围合起来。
    ///
    /// 紧凑列表的一项没有段落事件，范围只能这样得到。
    pub(crate) leaf: Option<Range<usize>>,
    /// 正在处理 HTML 块：块里排出的段落、表格不单独记为叶子块，整个 HTML 块是一个。
    pub(crate) in_html: bool,
    /// 还没有落到段落或标题上的锚点（见 [`Inline::ids`]）：写在段落之外，或者所在的段落没有
    /// 文字，记到下一个段落或标题上。
    pub(crate) ids: Vec<String>,
}

