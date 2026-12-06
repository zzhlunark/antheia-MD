//! 无头 UI 冒烟测试（gpui test-support 的假窗口，**不占前台**）。
//!
//! 两类真实回归都没有 UI 层的网：
//! 1. **表格编辑闪退** —— 文档层差分测试盖住了 parse / layout，
//!    但绘制、命中测试与光标 / 表格联动只有真机手测，而手测曾被
//!    桌面焦点问题挡住，从未完整跑过；
//! 2. **命令面板 / 设置面板**这类覆盖层交互。
//!
//! 这里把真实 `Editor` 装进 gpui 的 `TestWindow`（`NoopTextSystem` 出桩度量），
//! 把用户会做的操作序列走一遍：表格的打字、删格线、Tab / Enter、
//! 工具栏结构操作、拖列宽、撤销、IME 组字，以及 Ctrl+K 面板的
//! 开 / 滤 / 执行 —— 每一步之后完整渲染一帧。任何 panic 都会在这里
//! 炸出来，带着确切的操作序列。

use antheia_doc::{Document, TableEdit};
use gpui::{TestAppContext, VisualTestContext, px};

use crate::editor::Editor;

/// 覆盖：中文表头、转义竖线、行内格式、单元格内的行内公式（vendor 补丁的
/// `with_inline_objects` 路径）、对齐标记、引用内表格、任务列表、末尾段落，
/// 以及用户真机报告问题的**不可断行的超长数字串**（自然列宽极宽、
/// 只能靠单元格折行兜住的极端样本）。
const SRC: &str = concat!(
    "# 表格\n\n",
    "| 列甲 | 列乙 | 右对齐 |\n| --- | ---: |--: |\n",
    "| a\\|b | **粗**汉字 $x^2$ | 132132113222222222222222222223 |\n",
    "| 1 | 2 | 3 |\n",
    "| 中文 | 内容 | 4 |\n\n",
    "> | 引 | 表 |\n> | --- | --- |\n> | 甲 | 乙 |\n\n",
    "- [ ] 任务一\n- [x] 任务二\n\n",
    "尾段。\n",
);

fn editor_with(
    cx: &mut TestAppContext,
    src: &str,
) -> (VisualTestContext, gpui::WindowHandle<Editor>) {
    let handle = cx.add_window(|_window, cx| Editor::new(cx));
    handle
        .update(cx, |e, window, cx| {
            e.doc = Document::new(src, e.doc.params());
            e.external_stamp = None;
            e.pending_focus = false;
            // 这些测试钉的是滚动条 / 表格的**几何**，前提是「内容区宽 =
            // 窗口宽」。侧栏默认展开是产品决策（见 session/），与它们
            // 无关 —— 构造时固定收起，别让默认值翻转打碎测试前提。
            e.sidebar = false;
            // 抢焦点：光标绘制、IME 候选框定位都只在聚焦时才走到
            e.focus.focus(window);
            cx.notify();
        })
        .unwrap();
    let mut vis = VisualTestContext::from_window(handle.into(), cx);
    draw(&mut vis);
    (vis, handle)
}


/// 完整渲染一帧。表格相关的 panic 几乎都发生在绘制 / 命中测试上，
/// 所以每个操作之后都画一次，别只改数据。
fn draw(vis: &mut VisualTestContext) {
    vis.update(|window, cx| {
        let _ = window.draw(cx);
    });
}

fn undo_all(e: &mut Editor) {
    while e.doc.undo() {}
}

fn undo_all_in(vis: &mut VisualTestContext, handle: &gpui::WindowHandle<Editor>) {
    handle.update(vis, |e, _w, _cx| undo_all(e)).unwrap();
    draw(vis);
}

/// 把光标放进第 `row` 行第 `col` 列单元格的内容开头（递归找容器内的表格）。
fn caret_in_cell(e: &mut Editor, row: usize, col: usize) -> bool {
    fn find<'a>(blocks: &'a [antheia_markdown::Block], row: usize, col: usize) -> Option<usize> {
        for block in blocks {
            if let Some(cell) = block.rows.get(row).and_then(|r| r.cell_src.get(col)) {
                return Some(cell.start);
            }
            if let Some(at) = find(&block.children, row, col) {
                return Some(at);
            }
        }
        None
    }
    let Some(at) = find(e.doc.block_doc().blocks.as_slice(), row, col) else {
        return false;
    };
    e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
    true
}

// 单元格几何辅助（多组测试共用）。
/// 点一格的正中间。返回点坐标。
fn cell_center(e: &Editor, row: usize, col: usize) -> Option<gpui::Point<gpui::Pixels>> {
    let r = e.rows.iter().filter(|r| r.has_cells()).nth(row)?;
    let c = r.cells.get(col)?;
    Some(gpui::point(
        px(c.x + c.width / 2.0),
        px(r.box_.y_top + r.box_.height / 2.0),
    ))
}

/// 点某格文字**左起第 `frac` 比例**的位置（0 = 文字左边界，1 = 右边界）。
fn cell_point_at(e: &Editor, row: usize, col: usize, frac: f32) -> Option<gpui::Point<gpui::Pixels>> {
    let r = e.rows.iter().filter(|r| r.has_cells()).nth(row)?;
    let c = r.cells.get(col)?;
    let x0 = c.text_x();
    let x1 = c.x + c.width - crate::doc_view::CELL_PAD_X;
    Some(gpui::point(
        px(x0 + (x1 - x0) * frac),
        px(r.box_.y_top + r.box_.height / 2.0),
    ))
}

/// 第 `row` 行（只数可见表格行）第 `col` 格的源码区间。
fn cell_src(e: &Editor, row: usize, col: usize) -> Option<std::ops::Range<usize>> {
    let r = e.rows.iter().filter(|r| r.has_cells()).nth(row)?;
    Some(r.cells.get(col)?.src.clone())
}

/// 第 `row` 行共几格。
fn cell_count(e: &Editor, row: usize) -> usize {
    e.rows
        .iter()
        .filter(|r| r.has_cells())
        .nth(row)
        .map(|r| r.cells.len())
        .unwrap_or(0)
}

mod survive;
mod palette;
mod ime;
mod features;
mod cell_focus;
mod cell_nav;
mod toast;
mod sidebar_enter;
mod placeholder_save;
mod format_bar;
mod scrolling;
mod wrapping;
mod window_media_toast;
mod grid_outline_tasks;
mod after_table;
mod widths_wrap_nav;
mod cell_delete;
mod phase2;
