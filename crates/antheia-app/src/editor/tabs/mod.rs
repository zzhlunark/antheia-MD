//! 多标签页（BACKLOG S5）。
//!
//! ## 为什么不是「每 tab 一个 `Entity<Editor>`」
//!
//! `Editor` 是根视图，113 个字段里有 70 多个是**应用级**的：主题、字体、
//! 滚动动画、侧栏、命令面板、设置、性能面板…… 每 tab 复制一份意味着
//! 切 tab 时这些状态要么各自漂移（主题在一个 tab 里改了另一个没改），
//! 要么得写一套同步逻辑把它们再串起来。两条路都比"共享"复杂。
//!
//! 所以这里反过来：**`Editor` 继续持有"当前文档"的全部状态**（所有方法
//! 签名不变），只把"非活动标签"的快照存成一个 `Tab`。切换时做一次
//! 「保存当前 → 载入目标」的往返。
//!
//! 这个往返听起来重，但它正是切换文档本来就要做的事：重建布局、重置
//! 滚动、重挂文件监视。而且它让「谁拥有某份状态」这个问题变得无歧义 ——
//! 活动标签的状态在 `Editor` 上，其他标签的在 `Tab` 里，**任何时刻只有
//! 一份**。
//!
//! ## 不搬的东西
//!
//! 布局缓存（`rows`/`resize_strips`/`line_tops_prev`）、动画任务、
//! 命中的 `Task` 句柄 —— 全是**每帧可重建**的派生状态，切回来时重建
//! 一次就好。搬它们只会让 `Tab` 变成 `Editor` 的影子。

use std::path::PathBuf;

use antheia_doc::Document;

use crate::editor::ViewMode;
use crate::editor::Editor;
use antheia_doc::Selection;
use gpui::Context;

/// 一个**非活动**标签。活动标签的状态活在 `Editor` 上。
pub(crate) struct Tab {
    pub doc: Document,
    pub path: Option<PathBuf>,
    pub encoding: antheia_io::Encoding,
    pub eol: antheia_io::Eol,
    pub dirty: bool,
    /// 光标位置。切回来时恢复 —— 用户切走再切回来希望还在原地。
    pub caret: usize,
    /// 选区的另一端。与 `caret` 相同表示没有选区。
    pub anchor: usize,
    /// 垂直滚动偏移（像素，负数向上）。
    pub scroll_y: f32,
    pub view_mode: ViewMode,
    /// 显示名。没保存过的新文档是「未命名 N」。
    pub title: String,
    pub external_stamp: Option<std::time::SystemTime>,
    pub show_line_numbers: bool,
    pub typewriter: bool,
    pub focus_mode: bool,
}

impl Tab {
    /// 标签条上显示的名字。
    ///
    /// 有路径用文件名；没有就是「未命名」。**脏标记不在这里** ——
    /// 它是渲染层的责任（一个圆点），混进名字里会让
    /// 「同名未保存文档」和「已保存的」看起来不一样长。
    pub(crate) fn display_name(&self, show_extensions: bool) -> String {
        match &self.path {
            Some(path) => crate::session::display_file_name(path, show_extensions),
            None => self.title.clone(),
        }
    }

}

/// 给新标签起一个不重名的「未命名 N」。
///
/// `taken` 是现有标签显示名的集合。不重名不是洁癖：标签条上两个一模一样的
/// 「未命名」用户没法区分要点哪个 —— 而它们的内容完全不同。
pub(crate) fn untitled_title(taken: &[String]) -> String {
    for i in 1.. {
        let name = format!("未命名 {i}");
        if !taken.iter().any(|t| t == &name) {
            return name;
        }
    }
    unreachable!("1.. 是无限的，一定找得到")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untitled_titles_do_not_collide() {
        assert_eq!(untitled_title(&[]), "未命名 1");
        assert_eq!(untitled_title(&["未命名 1".into()]), "未命名 2");
        // 中间空出来也要补上第一个空位，而不是一直往后数
        assert_eq!(
            untitled_title(&["未命名 2".into(), "未命名 3".into()]),
            "未命名 1"
        );
    }
}

use super::*;

mod bar;
mod open;
mod switching;

/// 标签条高度。分栏源码窗的点击换算要从窗口坐标推出列表顶，
/// 布局与换算必须同源（见 `render_tab_bar`）。
pub(crate) const TAB_BAR_H: f32 = 30.0;
/// 单个标签的最大宽度（进出场从 0 插值到它）。
const TAB_MAX_W: f32 = 180.0;
