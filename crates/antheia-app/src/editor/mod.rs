//! 编辑器视图：持有文档、接收输入、把绘制委托给 [`DocView`]。
//!
//! 这一层只做「意图」：把按键与鼠标事件翻译成对 [`Document`] 的操作。
//! 它**不碰任何几何** —— 坐标换算全部通过上一帧绘制留下的 `rows` 反查，
//! 而那些几何直接来自 gpui 的排版结果。

use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::collections::HashSet;

use antheia_doc::{Document, OutlineItem, RowBox, Selection};
use antheia_theme::{Appearance, Theme};
use gpui::prelude::*;
use gpui::{
    AnimationExt, Bounds, Context, Entity, EntityInputHandler, FocusHandle,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollHandle, SharedString, UTF16Selection, Window, WindowControlArea, WrappedLine,
    ExternalPaths, point, px,
};

use crate::doc_view::{DocView, PAD_TOP, TITLEBAR_H};
use crate::theme_bridge::{Fonts, layout_params};

pub(crate) mod settings;
mod sidebar;
pub(crate) mod tabs;
pub(crate) mod table_ops;
mod table_toolbar;
pub(crate) mod table_menu;
mod body_menu;
mod clipboard;
mod toast;
mod toast_view;
mod recovery_prompt;
mod text_input;
mod chrome;
mod titlebar;
mod files;
mod keys;
mod util;
mod caret;
mod overlay;
use overlay::opens_links;
mod view_state;
mod outline;
mod scroll;
mod source_pane;
mod blink;
mod callout_fold;
mod construct;
mod content_pane;
mod edit_flow;
mod edit_ops;
mod hit_test;
mod painted;
mod render;
mod render_chrome;
mod state;
mod status;
mod typing;
mod welcome;

pub use painted::*;
pub use state::*;
pub use status::*;

pub use caret::CaretAnim;

pub use util::{clipboard_text, scroll_offset_for_line, tsv_to_markdown_table};
pub(crate) use util::{
    caret_range, clamp_range, next_char, ordered_prefix_len, prev_char, snap_for_edit,
    table_character_target, vertical_target, visual_index_at, VerticalTarget,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
use text_input::{byte_to_utf16, input_range, marked_span, utf16_to_byte};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    /// 编辑（WYSIWYG）
    Edit,
    /// 源码
    Source,
    /// 分栏：源码 + 渲染
    Split,
    /// 只读
    Read,
}

impl ViewMode {
    /// 这个模式在标题栏上用的图标（Lucide 图标名，见 `icons.rs`）。
    ///
    /// 原来标题栏是个**文字标签**（「编辑」「源码」…）。文字标签有两个
    /// 问题：宽度随语言变、吸走视线，而且和大片正文比起来毫无必要 ——
    /// 视图模式是个开关，不是数据。改成图标：**
    /// 一个按钮，点一下按顺序循环**四态。
    pub fn icon(self) -> &'static str {
        match self {
            ViewMode::Edit => "pen-line",
            ViewMode::Source => "code-xml",
            ViewMode::Split => "columns-2",
            ViewMode::Read => "book-open",
        }
    }

    /// 中文名（tooltip 用）。
    pub fn label(self) -> &'static str {
        match self {
            ViewMode::Edit => "编辑",
            ViewMode::Source => "源码",
            ViewMode::Split => "分栏",
            ViewMode::Read => "阅读",
        }
    }
}

impl Editor {
    /// 当前视图能不能改内容。阅读模式不能。
    pub fn is_editable(&self) -> bool {
        self.view_mode != ViewMode::Read
    }

    /// 侧栏此刻是否该挂载（含「收起动画还在播」的情形 —— 那时
    /// `sidebar` 已经是 false，但面板还要继续画到滑完为止）。
    pub(crate) fn sidebar_mounted(&self) -> bool {
        self.sidebar || self.sidebar_leaving
    }

    /// 侧栏滑动的当前绘制状态：`(水平偏移 px, 不透明度, 是否动画中)`。
    ///
    /// 偏移是**负的**（抽屉从左缘外滑进来）：-(1-t)·槽宽 → 0。槽宽含拖拽条，
    /// t = 0 时抽屉整块（连分隔线）都在裁剪框外。
    pub(crate) fn sidebar_slide(&self) -> (f32, f32) {
        (-(1.0 - self.sidebar_t) * (self.sidebar_w + SIDEBAR_DRAG_W), self.sidebar_t)
    }

    /// 测试专用：组字区间是否已清（`marked` 是私有字段）。
    #[cfg(test)]
    pub(crate) fn marked_is_none_for_test(&self) -> bool {
        self.marked.is_none()
    }
}

/// 侧栏显示什么。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarTab {
    Outline,
    Files,
    /// 最近打开的文件（数据来自 settings.recent）
    Recent,
}

impl SidebarTab {
    /// 在分页条里的位置（下划线的落点）。
    pub(crate) fn segment(self) -> usize {
        self as usize
    }
}

/// 文件级动作。统一走 `request_file_action` 以获得脏文档确认与保存排队。
pub enum FileAction {
    New,
    Open(PathBuf),
    Close(gpui::AnyWindowHandle),
}

/// 表格里的**当前焦点**：正在编辑哪一格。
///
/// ## 为什么坐标仍然是字节偏移
///
/// 这个项目只有一套坐标：**绝对 UTF-8 字节偏移**（见 `antheia-doc` 的
/// 模块注释）。表格也不例外 —— 焦点只记「这一格的源码区间」，行号/列号
/// **不存**，每次要用时从上一帧画出来的 `rows` 反查。理由：
///
/// - 存 `(行号, 列号)` 就等于引入第二套坐标。表格上方内容一变，所有行号
///   都要平移；项目历史上因为「两套坐标各算各的」出过一串光标错位的
///   bug（`RowBox` 的注释里列了三个），不要再加一套。
/// - 列号在源码里根本不存在：一行是 `| a | b |`，列是排版切出来的。
///   把这一格的 `src.start` 存下来，列号想什么时候推就什么时候推。
///
/// 「选中一个格子」和「在格子里拖选几个字」在**数据上**是同一件事
/// （一个非空选区）。区别只在**入口**：鼠标按下那一刻所在的格子被锁住。
/// 用户从 A 格拖到 B 格，选区跟着变，但「当前格」必须一直是 A —— 否则
/// 每一帧焦点都在换格，高亮会跟着乱跳，截图选区时也不知道该以谁为准。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableFocus {
    /// 按下鼠标时所在格的源码区间（**绝对字节偏移**）
    pub anchor_cell: Range<usize>,
}

impl TableFocus {
    pub fn new(anchor_cell: Range<usize>) -> Self {
        Self { anchor_cell }
    }
}

/// 表格列宽拖动状态。宽度属于视图状态，不写回 Markdown；同一张表的
/// 所有行都通过 `TableCacheKey` 共享它，因此拖动后会立即整表同步。
struct TableResize {
    key: crate::doc_view::TableCacheKey,
    col: usize,
    start_x: f32,
    start_width: f32,
}

/// ↑/↓ 记住的目标。
///
/// `line` 是落点所在的**视觉行**（行内或格内第几行）：折行处的字节偏移
/// 既是上一视觉行的行尾、也是下一视觉行的行首，`position_for_index`
/// 一律报成上一行。目标列在最左时 ↓ 恰好落在折行点上，再按 ↓ 若按偏移
/// 反推视觉行，就回到同一行原地打转 —— 所以落点的视觉行随目标一起记住。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VerticalGoal {
    /// 目标列（窗口 x）
    pub x: f32,
    /// 上次纵向移动的落点
    pub at: usize,
    pub revision: u64,
    pub line: usize,
}

/// 空文档。
///
/// 以前这里是一篇内置示例（标题、列表、表格、代码块各一段）。用户实测
/// 反馈：**只有示例文档会出现各种奇怪的编辑问题，自己手打的文档从来
/// 没有**。示例里浓缩了太多边界情况（嵌套列表紧跟表格、行内标记紧贴
/// 行尾……），把它当默认内容等于让用户一打开就踩在边界上。
///
/// 现在默认是空文档 + 灰色占位提示（见 [`PLACEHOLDER`]），输入第一个字
/// 后占位自动消失。示例仍然保留给冒烟脚本和测试用 —— 设
/// `ANTHEIA_SAMPLE=1` 即可。
const SAMPLE: &str = "";

/// 内置示例文档，**只在 `ANTHEIA_SAMPLE=1` 时使用**（冒烟脚本、测试）。
///
/// 它浓缩了各种块类型，用来验证排版与绘制；但**不能**当默认内容 ——
/// 见 [`SAMPLE`] 的注释。
pub const DEMO: &str = "# Antheia\n\n花一般轻的 Markdown 编辑器。**加粗**、`行内代码`、[链接](https://example.com)\n\n- 列表项一\n- 列表项二\n  - 嵌套项，缩进要跟着走\n\n1. 有序列表\n2. 第二条\n\n> 引用块：左侧有一条竖线\n\n```rust\nfn main() { println!(\"hi\"); }\n```\n\n| 列 A | 列 B |\n|---|---|\n| 1 | 2 |\n\n---\n\n最后一段。试着点一下标题、删一个字、或者在粗体里打字。\n";

/// 空文档时显示的灰色提示。
///
/// 只描述「能在这里写什么」，**不写快捷键** —— 用户明确说过不需要
/// 「任何 esc 退出之类的」提示文字。这段话在输入第一个字之后立刻消失，
/// 不占任何常驻空间。
pub const PLACEHOLDER: &str = "写点什么…";

/// 侧栏的初始宽度。`render_sidebar` 与折行宽度的扣减必须用**同一个值**，
/// 而这个值现在是用户可拖的（`Editor::sidebar_w`），常量只负责初值。
pub const SIDEBAR_W: f32 = 216.0;

pub const SIDEBAR_W_MIN: f32 = 160.0;

/// 侧栏宽度的上限：420px。
///
/// 上限的约束在**正文**而不是侧栏自己：编辑视图的正文有行宽天花板
/// （46em，16px 字号下约 736px），但窗口最小宽度只有 640px 左右，
/// 侧栏一旦超过 420，正文可排版宽度就掉到 `usable_width` 的 200px 兜底
/// 附近 —— 每行只剩十来个字，折行密到没法读。420 时 1400px 宽的窗口
/// 还剩 ~980px 给正文，够用。
pub const SIDEBAR_W_MAX: f32 = 420.0;

// 复制/剪切/粘贴**不在** `handle_key` 里手写快捷键，而是走 gpui 的
// action 系统：
// - macOS 是 Cmd、Windows/Linux 是 Ctrl，一处写全平台生效
// - Linux/X11 的**中键粘贴**由平台层直接派发这个动作，不用自己实现
// - 与 gpui 自己的键位分发顺序一致，不会和 on_key_down 抢同一个按键
gpui::actions!(editor, [Copy, Cut, Paste]);

/// 侧栏右边缘拖拽条的宽度。
///
/// 6px 与表格列宽拖拽条一致：3px 太细，鼠标要瞄；再宽就会吃掉侧栏里
/// 大纲行右侧的点击面积（大纲整行可点跳转），8px 开始会有「点行跳转
/// 却调出拖拽」的误触。
pub(crate) const SIDEBAR_DRAG_W: f32 = 6.0;

/// 任务方框的**命中放大值**（px）。
///
/// 方框本身只有字号 0.78 见方（16px 字号 ≈ 12px），鼠标和手指都不好点。
/// 向外扩 5px 后命中区约 22px，但仍小于字号 —— 不会伸到文字上，
/// 于是「想选中这一行」不会误触发勾选。
const CHECKBOX_HIT_PAD: f32 = 5.0;

/// 侧栏一次拖拽的起点（`<width>` 是拖拽瞬间的宽度）。
///
/// 存「按下时的宽度 + 按下时的 x」而不是每帧 `sidebar_w += dx`：
/// 后者会把每一次鼠标移动的舍入误差累加进去，而且鼠标移动事件有合并
/// （快速拖动时一帧可能跳 20px），累加会丢增量。用「起点 + 总位移」
/// 再夹上下限，结果只取决于当前位置，与帧率无关。
///
/// 为什么放在 `Editor` 上而不是 gpui 的 `on_drag`：本项目的拖动手势
/// （表格列宽、正文拖选）全是「mouse_down 记起点 → on_mouse_move 更新」
/// 这一套，没有用过 gpui 的 drag 抽象；沿用同一套，光标和事件就都只有
/// 一条路径。代价是**拖到侧栏外面（正文上）鼠标松开**时收不到 mouse_up，
/// 所以拖拽期间把 body 最外层也当成兜底监听点（见 `render` 里的
/// `on_mouse_up`），任何一处松开都能收尾。
#[derive(Clone, Copy, Debug)]
pub struct SidebarResize {
    pub start_x: f32,
    pub start_w: f32,
}

/// 主题过渡动画的帧数：12 帧 × 16ms ticker ≈ 192ms。
///
/// 取值原则：200ms 以内做完，超过就是「等它动画」而不是「操作有反馈」。
pub const THEME_ANIM_FRAMES: u32 = 12;

/// Split 源码窗每行的固定高度。行高恒定是 uniform_list 的前提，
/// 也是「滚动偏移 ÷ 行高 = 行号」换算的前提 —— 布局与换算必须同源。
pub(crate) const SOURCE_ROW_H: f32 = 20.0;

pub const TOAST_BOTTOM: f32 = 24.0;

/// 格式工具栏高度（`format_bar::render_format_bar` 里的 `h(px(34.0))`）。
/// 视口高度计算要扣掉它。
pub const FORMAT_BAR_H: f32 = 34.0;

/// 滚动条的横向命中宽度（像素）。
///
/// 实际滚动条宽度由 `scrollbar_width` 设成 8px。这里放宽到 16px：
/// 拖动时手往往会滑出去一两个像素，命中区窄了就会「拖着拖着松手」。
pub const SCROLLBAR_HIT_W: f32 = 16.0;

/// 跳转（大纲点击、搜索命中、快速打开）后目标行在视口里的位置比例。
///
/// 0.33 = 上部三分之一。用户要求「跳到中间偏上的位置」——
/// 放到正中会让上文占掉一半，而跳转的主要意图是读**下面的内容**。
///
/// 侧栏「当前是哪一节」的判断也用这个值（见 `update_active_outline`）：
/// 两处必须同源，否则跳过去之后高亮的不是刚点的那一节。
pub const JUMP_ANCHOR_RATIO: f32 = 0.33;

// ══════════════════════════════════════════════════════════════
//  动效时长 —— 全部集中在这里
// ══════════════════════════════════════════════════════════════
//
// 编辑器里所有会动的东西（光标、行、滚动、主题切换）共用这一组时间。
// 散落着写魔法数字的结果是：每一处单独看都合理，凑在一起节奏就对不上
// —— 光标 20ms、行 32ms、滚动 190ms，同一次回车里三个速度一起出现，
// 就看出「先顿一下、再弹一下」。
//
// 取值依据（Apple HIG 的 Motion 一节）：
// - 界面要**立刻**回应，200ms 以内做完；超过这个数是「等它动画」，
//   不是「操作有反馈」。
// - 用缓出（ease-out），起步快、收尾慢 —— 物体在减速停下，
//   符合人眼对质量的预期。
// - 同一时刻只让**一组**东西动。上下级同时各自插值必然看起来别扭。

/// 跳转滚动的平滑时间常数（毫秒）。46ms → 95% 到位约 138ms。
///
/// 落在「看得出顺滑、但不用等」的区间。只影响跳转（大纲、搜索命中），
/// 光标跟随是直接落位的，不读这个值。
pub(crate) const SCROLL_TAU_MS: f64 = 46.0;

/// 动画定时器的**睡眠分片**（ms）。整段睡下去的话，动画最多晚 `wait`
/// 才开始，第一帧就会跳。
const CARET_TICK_MS: u64 = 16;

/// 打字/移动光标之后，等这么久才开始明灭。
pub const CARET_IDLE_MS: f64 = 420.0;
/// 明灭一个完整周期。
pub const CARET_BLINK_PERIOD_MS: f64 = 1100.0;

/// alpha 变化超过这个量才值得重绘。
///
/// 明灭是余弦，一个 1.1s 的周期里每帧只动 1.5% 左右 —— 用 0.008 的
/// 阈值就得每帧重绘（约 18 次/秒），而这正是「延迟高」的来源：
/// 每次重绘都要把整篇可见内容重新画一遍。
/// 取 0.08 相当于一个周期只重绘十来次，肉眼看仍是平滑渐变。
const CARET_ALPHA_EPS: f32 = 0.08;
