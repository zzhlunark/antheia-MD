//! 文本内核：正文的唯一事实。
//!
//! - [`Buffer`]：Rope 正文 + 代次 + 撤销历史。所有修改都经 [`Buffer::apply`] 落到一个
//!   [`Transaction`] 上，返回 [`Applied`]（改动区间与位移），下游据此只重算受影响的部分。
//! - 坐标只有一种：UTF-8 字节偏移。UTF-16 只在输入法边界换算（[`Buffer::utf16_of`]）。
//! - 纯内存文本模型，可无头测试；依赖与 IO 边界由 `scripts/check-boundaries.sh` 检查。

mod buffer;
mod coords;
mod edit;
mod history;
mod selection;

pub use buffer::{Applied, Buffer};
pub use edit::{Edit, Transaction, TransactionError};
pub use history::{EditKind, History};
pub use selection::Selection;

#[cfg(test)]
mod tests;
