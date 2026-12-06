//! 格式工具栏：加粗、行内代码、标题、列表、表格。
//!
//! ## 为什么要有这个
//!
//! 之前所有格式操作都只能靠记快捷键。用户提出「加一些按钮来进行快速的
//! MD 文档编辑，比方说快速加粗，选中文字快速加粗，快速创建表格」。
//!
//! ## 表格选择器为什么做成网格
//!
//! 用户明确要求「模仿 word 这种，弹出一个 5×5 的方格图标进行预览，选中
//! 对应的方格，然后就会创建对应的大小的表格」。格子网格比「输入行数 /
//! 列数」两个输入框直观得多，也少两次交互。
//!
//! ## 这些按钮**不显示按下态**
//!
//! 加粗按钮没做成「光标在加粗里就高亮」：那需要每帧回查光标所在行的行内
//! 标记，代价高，而且 Markdown 源码视角下「按下态」和用户看到的加粗并不
//! 总一致（`**` 可能落在选区两侧）。这里只做**动作**，不做状态显示。
//!
use gpui::{Context, IntoElement, SharedString, div, prelude::*, px};
use std::rc::Rc;

use crate::editor::{Editor, ViewMode};
use crate::icons::{icon_button, tooltip};
use crate::theme_bridge::{hsla, hsla_alpha};

mod bar;
mod overflow;
mod table_grid;

/// 表格选择器的网格边长。用户先要求 5×5，随后扩充到 8×8。
pub const TABLE_GRID: usize = 8;

/// 省略号**弹层菜单**里的一行。
///
/// `action` 为 `None` 时是**分隔线**（弹层里保留按钮组的分组视觉）。
/// 动作签名与 gpui 的 on_click 对齐：拿到编辑器、窗口与上下文，
/// 由弹层行的 `cx.listener` 转发 —— 弹层在顶层渲染，拿不到构建
/// 现场的闭包，所以条目先在 `render_format_bar` 里"寄存"到
/// `Editor::overflow_menu`，每帧重建。
pub struct OverflowEntry {
    pub icon: &'static str,
    pub label: &'static str,
    action: Option<Rc<dyn Fn(&mut Editor, &mut gpui::Window, &mut Context<Editor>)>>,
}

impl OverflowEntry {
    pub fn new(
        icon: &'static str,
        label: &'static str,
        action: impl Fn(&mut Editor, &mut gpui::Window, &mut Context<Editor>) + 'static,
    ) -> Self {
        Self {
            icon,
            label,
            action: Some(Rc::new(action)),
        }
    }

    pub(crate) fn separator() -> Self {
        Self {
            icon: "",
            label: "",
            action: None,
        }
    }
}

/// 表格网格的格子边长与间距（像素）。
const CELL: f32 = 16.0;
const GAP: f32 = 3.0;
