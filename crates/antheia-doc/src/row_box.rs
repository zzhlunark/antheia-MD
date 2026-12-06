//! `RowBox`：屏幕几何的唯一来源（绘制、光标、命中、IME 共用）。

use super::*;

/// 一行在**窗口坐标系**里的位置与尺寸。
///
/// 这是绘制、命中测试、光标定位、IME 候选框定位**唯一**的几何来源。
///
/// 之前的 bug 全部源于这几件事各算各的：
/// - 文字画在 `origin.x + left + indent_px`，光标却画在 `origin.x + left`
///   → 列表/引用行的光标横向差一整个缩进
/// - 「哪些行可见」用一套 y 累加，「行画在哪」用另一套
///   → 行号错位，纵向漂移
/// - IME 候选框返回元素原点 + 零尺寸（占位没实现）
///   → 候选框飞到别处
///
/// 现在全部改成读这个结构。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowBox {
    /// 逻辑行在 `Layout` 里的下标
    pub line: usize,
    /// 该行覆盖的**源码**区间（含 marker）。命中测试与光标定位都要它。
    pub src_start: usize,
    pub src_end: usize,
    /// **单个视觉行**的高度。
    ///
    /// 和 `height` 分开是必须的：`height` 是这一行占的总高（折行后是
    /// `line_height × 视觉行数`），而画字形、算光标位置要的是**单行**高度。
    /// 早先混用同一个值，于是折成 4 行的段落里，gpui 会按 112px 的行距
    /// 去画那 4 行 —— 视觉行被拉散，跑到别的行位置上去。
    pub line_height: f32,
    /// 行顶（窗口坐标，含滚动与视口内边距）
    pub y_top: f32,
    /// 行高
    pub height: f32,
    /// **文字**的左边界（窗口坐标）。含居中留白与该行的缩进。
    /// 光标、选区、命中测试全部以它为基准。
    pub text_left: f32,
    /// 该行可排版的内容宽度
    pub content_width: f32,
    /// 该行的缩进
    pub indent_px: f32,
}

impl RowBox {
    /// 行底
    pub fn y_bottom(&self) -> f32 {
        self.y_top + self.height
    }
    /// 行右边界
    pub fn text_right(&self) -> f32 {
        self.text_left + self.content_width
    }
    /// 点是否落在这一行内
    pub fn contains_y(&self, y: f32) -> bool {
        y >= self.y_top && y < self.y_bottom()
    }
}

/// 由文档算出某一帧的所有可见行位置。
///
/// 全部参数都是显式的，没有隐含状态 —— 这样它可以被单测覆盖，
/// 而不用真的开一个窗口。
///
/// ## `origin` 与 `scroll_offset` 的区别（很容易搞错）
///
/// - **`origin`**：内容盒在**窗口坐标系**里的左上角。**已经包含滚动位移**
///   —— GPUI 会把滚动变换应用到子元素的 bounds 上，我们拿到的就是变换后的值。
/// - **`scroll_offset`**：**只用来挑出哪些行可见**，不参与坐标计算。
///
/// 所以滚动 100px 时应该传 `origin.y = 原值 - 100`（GPUI 给的）
/// 同时 `scroll_offset = 100`（我们自己记的）。
/// 之前把两者混为一谈，就是光标纵向漂移的来源之一。
pub fn row_boxes(
    doc: &Document,
    origin: (f32, f32),
    content_left: f32,
    scroll_offset: f32,
    viewport_h: f32,
    pad_top: f32,
    overscan_lines: usize,
) -> Vec<RowBox> {
    let (ox, oy) = origin;
    // 视口在「内容顶」坐标系里的范围
    let top = scroll_offset - pad_top;
    let range = doc.visible_range(top, viewport_h + pad_top, overscan_lines);
    let mut out = Vec::with_capacity(range.len());
    for li in range {
        let Some(plan) = doc.layout().lines.get(li) else {
            continue;
        };
        out.push(RowBox {
            line: li,
            src_start: plan.src.start,
            src_end: plan.src.end,
            y_top: oy + pad_top + doc.y_of_line(li),
            height: doc.line_height_of(li),
            line_height: doc.single_line_height_of(li),
            text_left: ox + content_left + plan.indent_px,
            content_width: plan.content_width,
            indent_px: plan.indent_px,
        });
    }
    out
}
