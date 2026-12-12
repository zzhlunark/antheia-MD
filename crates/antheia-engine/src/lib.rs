//! 文档引擎：一篇文档的全部事实与派生结果，按「一条管线」组织。
//!
//! ```text
//! 编辑 → Buffer（Rope，唯一事实）→ 同步增量解析（Markdown）→ 按块复用的排版（Laid）
//!      → 光标、选区、命中、输入法全部查询同一份 Laid
//! ```
//!
//! - 解析总是同步完成：排版和几何永远对应当前正文，没有「解析落后于输入」的中间态。
//!   局部重解析（只重解析改动所在的几个块）接不住时退回全文解析。
//! - 排版按块内容哈希复用；光标所在的叶子块按原文显示（Typora 式露标记），换一个键缓存。
//! - 字形测量经 [`antheia_typeset::Measure`] 由调用方提供，文档引擎可无头运行。
//!
//! 排版与查询的算法移植自 Winc（https://github.com/DEEIX-AI/Winc，Apache-2.0 License）
//! `winc-app/src/app/preview/markdown/{laid.rs, laid/block.rs, live_caret.rs}`。

mod atoms;
mod block_commands;
mod commands;
mod engine;
mod hscroll;
mod ime;
mod images;
mod joins;
mod layout;
mod live;
mod parse;
mod phantom;
mod query;
mod selection;
mod source;
mod stops;
mod structure;
mod table_caret;
mod table_paste;
mod typing;
mod walls;
mod style;

pub use commands::Step;
pub use engine::Engine;
pub use hscroll::TableBar;
pub use images::image_path;
pub use layout::{Laid, line_box};
pub use live::LiveLeaf;
pub use phantom::PhantomSlot;
pub use query::{Hit, Point};
pub use structure::{Mark, Spot, TableChange};
pub use typing::Typing;
pub use ime::Ime;
pub use style::{Key, Theme};

pub use antheia_md as md;
pub use antheia_text as text;
pub use antheia_typeset as typeset;

#[cfg(test)]
mod tests;
