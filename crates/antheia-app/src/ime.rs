//! 输入法（IME）接线。
//!
//! 中文输入法在 GPUI 里走的是平台的原生通道：视图实现 [`EntityInputHandler`]，
//! 绘制时把它挂到窗口上（`window.handle_input`）。系统询问「选区在哪」
//! 时会回调过来，我们用 UTF-16 下标回答。
//!
//! 这一层只做一件事：构造 `ElementInputHandler`。真正的实现见
//! `editor.rs` 里的 `impl EntityInputHandler for Editor`。

use gpui::{Bounds, ElementInputHandler, Entity, EntityInputHandler, InputHandler, Pixels};

/// 构造 IME 输入处理器。绘制时调用。
pub fn element_input_handler<V: EntityInputHandler>(
    bounds: Bounds<Pixels>,
    view: Entity<V>,
) -> impl InputHandler {
    ElementInputHandler::new(bounds, view)
}
