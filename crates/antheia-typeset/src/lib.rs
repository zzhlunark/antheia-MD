//! Markdown 预览的排版：把解析好的块排成一项项待绘制的内容（文字、底色、图片、链接范围）。
//!
//! [`LaidBlock`] 是排好的一块，[`Item`] 是其中一项，[`Cx`] 带着排版上下文逐块排；行内文字、
//! 公式、流程图、饼图和时序图在子模块中。坐标都是逻辑像素，相对顶层块的左上角。排版不依赖
//! 应用层：配色、图片的状态和图片地址的解析由调用方通过 [`Cx`] 传入。

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::path::PathBuf;
use std::sync::Arc;

use antheia_md::{Alert, Align, Block, Inline, Item as ListItem, SourceMap, Style};

pub use winc_syntax::TokenKind;

/// 一张图片的状态（排版只关心尺寸；像素由绘制层持有）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageSlot {
    /// 正在后台读取：按 0 尺寸占位，读好后重排。
    Loading,
    /// 已读取。
    Ready {
        /// 原图的宽度（像素）。
        width: u32,
        /// 原图的高度（像素）。
        height: u32,
        /// 每个逻辑像素对应的像素数（高分屏截图为 2）。
        density: u32,
    },
    /// 无法读取：显示替代文字。
    Failed,
}

mod block;
mod geom;
pub use geom::*;
mod code;
mod diagram;
mod inline;
mod math;
mod memo;
mod raw;
mod table;
mod laid;
pub use laid::*;
mod item;
pub use item::*;
mod cx;
pub use cx::*;
mod live;
pub use live::*;
mod layout;
pub use layout::*;

pub use memo::Memo;
pub use memo::{key as memo_key, shift};

/// 收集一个块里要画的项和标题锚点。
#[derive(Default)]
pub struct Out {
    /// 要画的项，按绘制先后排列。
    pub items: Vec<Item>,
    /// 锚点（标题、脚注和 HTML 写的锚点）和所在高度（逻辑像素，相对块的左上角）。
    pub anchors: Vec<(String, f32)>,
    /// 比正文宽、可以横向滚动的表格。
    pub scrolls: Vec<Scroller>,
    /// 显示原文的块中渲染结果的第一项和上边缘（相对块的左上角）。
    pub preview: Option<(u32, f32)>,
}

/// 列表相邻两项之间的间距与正文字号之比。
const LIST_GAP: f32 = 0.25;

/// 分隔线的粗细（逻辑像素）：正文字号的四分之一。
fn rule_height(base: f32) -> f32 {
    (base * 0.25).round()
}

/// 块上下的外边距（逻辑像素）。
///
/// `tight` 为真时在列表项里：段落之间不额外留空，嵌套的列表之前只留出列表项之间的间距。
pub fn margins(block: &Block, base: f32, tight: bool) -> (f32, f32) {
    match block {
        // 项里的文字之后接嵌套的列表时，间距与相邻两项之间相同（见 [`LIST_GAP`]）。
        Block::List(..) if tight => (base * LIST_GAP, 0.0),
        Block::Paragraph(_) if tight => (0.0, 0.0),
        Block::Heading(..) => (base * 1.5, base),
        Block::Rule(_) => (base * 1.5, base * 1.5),
        Block::Footnote(..) => (0.0, base * 0.5),
        _ => (0.0, base),
    }
}

/// 折叠块标题的「链接」地址的开头，后面接 `details_id`：点击不是打开链接，而是展开、收起。
pub const DETAILS: &str = "\u{1}details:";

/// 返回折叠块的内容哈希（见 [`Cx::toggle_id`]）。
fn details_id(block: &Block) -> u64 {
    memo::key(|h| block.hash(h))
}

impl Cx<'_, '_> {
    /// 返回折叠块、高图的开合标识：由内容哈希 `base`、顶层块的重复序号和块中的出现次数得出。
    pub(crate) fn toggle_id(&mut self, base: u64) -> u64 {
        let repeat = self.repeat;
        let n = self.toggles.entry(base).or_default();
        let id = memo::key(|h| (base, repeat, *n).hash(h));
        *n += 1;
        id
    }
}

pub(crate) use antheia_md::slug;
