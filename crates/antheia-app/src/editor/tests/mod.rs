//! 编辑器层的单元测试。
//!
//! 这些测试覆盖的是「按键/鼠标 → 文档操作」这一层的**意图**，不涉及
//! 像素。几何相关的测试在 `doc_view` 与 `antheia-layout` 里。
//!
//! 按主题分成若干组（IME、光标动画、表格焦点、纵向移动、粘贴吸附、
//! 剪贴板、滚动数学、行滑动、勾选）：每组都能独立阅读，改哪一块就
//! 跑哪一组。

use super::*;

#[cfg(test)]
mod ime_tests;

#[cfg(test)]
mod caret_anim_tests;

#[cfg(test)]
mod vertical_move_tests;

#[cfg(test)]
mod edit_snapping_tests;

#[cfg(test)]
mod clipboard_tests;

#[cfg(test)]
mod scroll_math_tests;
