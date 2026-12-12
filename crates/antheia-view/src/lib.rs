//! 视图层：唯一的绘制与交互入口，跑在 cpui 的自绘区域上。
//!
//! - [`measure`]：用 cpui 的文字系统实现排版所需的字形测量；绘制按同一份宽度逐字落位，
//!   所以光标、选区、命中与屏幕上的字像素级一致。
//! - [`paint`]：把可见块的排版项画出来（文字、底色、描边、勾选框、图片）。
//! - [`view`]：每帧的输入、排版、滚动与绘制顺序。
//! - [`editor`]：一篇文档的引擎与视图状态。

pub mod api;
mod blocks;
pub use blocks::Stats;
pub mod caret;
pub mod crop;
pub mod editor;
pub mod fonts;
pub mod images;
mod keys;
pub mod measure;
mod mouse;
pub mod paint;
pub mod palette;
mod pointer;
mod scrollbar;
mod sync;
mod view;

pub use editor::DocEditor;
pub use fonts::Fonts;
