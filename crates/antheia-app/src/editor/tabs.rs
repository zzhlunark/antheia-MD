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

    /// 标签的悬停提示：完整路径（或「未保存」）。
    pub(crate) fn tooltip(&self) -> String {
        match &self.path {
            Some(p) => p.display().to_string(),
            None => "未保存的新文档".to_string(),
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

// ═══════════════════════════════════════════════════════════════
//  切换：保存当前 → 载入目标
// ═══════════════════════════════════════════════════════════════

use crate::editor::Editor;
use antheia_doc::Selection;
use gpui::Context;
use super::*;

/// 标签条高度。分栏源码窗的点击换算要从窗口坐标推出列表顶，
/// 布局与换算必须同源（见 `render_tab_bar`）。
pub(crate) const TAB_BAR_H: f32 = 30.0;

impl Editor {
    /// 把活动状态写回 `tabs[self.active_tab]`。
    ///
    /// ## 唯一的硬约束：**之后必须紧跟 `load_tab_state`**
    ///
    /// `Document` 没有 `Clone`（含 Rope + 撤销栈，整体复制代价太大），
    /// 所以它只能 move。真值任何时刻只有一份：它要么在 `self.doc` 上
    /// （活动时），要么在 `tabs[i].doc` 上（非活动时）。
    ///
    /// 因此这个函数**会把 `self.doc` 换成一页空占位**，只在
    /// `switch_tab` / `new_tab` / `close_tab` 内部成对调用。别处直接调
    /// 会让当前文档凭空变空 —— 这类 bug 在测试里表现为「切回来是一页白纸」。
    fn save_tab_state(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let sel: Selection = self.doc.selection();
        let params = self.doc.params();
        tab.doc = std::mem::replace(&mut self.doc, Document::new("", params));
        // 路径/名字也是**每标签**的：不同步的话，切走之后
        // 这个标签就不记得自己开的是哪个文件了
        // —— 「已经开着就切过去」也就找不到它。
        tab.path = self.path.clone();
        tab.caret = sel.head;
        tab.anchor = sel.anchor;
        tab.dirty = self.dirty;
        tab.encoding = self.encoding;
        tab.eol = self.eol;
        tab.view_mode = self.view_mode;
        tab.external_stamp = self.external_stamp;
        tab.show_line_numbers = self.show_line_numbers;
        tab.typewriter = self.typewriter;
        tab.focus_mode = self.focus_mode;
        tab.scroll_y = self.scroll.offset().y.into();
        //
        // ⚠️ 阅读位置的**落盘不在这里**：本函数会把 `self.doc` 换成交换
        // 占位符，之后读 selection 永远是 0；而且 close 流程会连调两次
        // （request → close_tab），第二次会把第一次写的真值覆盖成 0。
        // 落盘点在三个转换入口的 `save_tab_state()` **之前**
        // （`remember_reading_position`），那时真文档还在 `self.doc` 上。
    }

    /// 从 `tabs[self.active_tab]` 载入状态到 `Editor`。
    ///
    /// 与 `save_tab_state` 成对使用：那边把真文档交出去，这边取回来。
    /// `Tag.doc` 从此留空占位，直到这个标签下次被切走时再填。
    pub(crate) fn load_tab_state(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        // 占位：真正的文档马上被换进来
        let placeholder = Document::new("", self.doc.params());
        let doc = std::mem::replace(&mut tab.doc, placeholder);
        self.doc = doc;
        self.path = tab.path.clone();
        self.encoding = tab.encoding;
        self.eol = tab.eol;
        self.dirty = tab.dirty;
        self.view_mode = tab.view_mode;
        self.external_stamp = tab.external_stamp;
        self.show_line_numbers = tab.show_line_numbers;
        self.typewriter = tab.typewriter;
        self.focus_mode = tab.focus_mode;
        let scroll_y = tab.scroll_y;
        self.doc.set_selection(Selection {
            anchor: tab.anchor,
            head: tab.caret,
        });
        // 阅读位置跟标签走。宽度变化后偏移可能越界，绘制时由 gpui
        // 夹到合法区间（`doc_view` 里的 `scroll_offset.y.clamp`）。
        self.scroll
            .set_offset(point(self.scroll.offset().x, px(scroll_y)));
        // 切标签必须**丢弃**所有和旧文档绑定的派生状态 —— 否则会拿旧
        // 文档的块 id / 表格列宽去套新文档（坐标系串了）。清完顺手装上
        // 磁盘上为这个标签的文档存过的列宽（BACKLOG F-05）。
        self.rows.clear();
        self.resize_strips.clear();
        self.reset_table_widths();
        self.collapsed_outline.clear();
        self.collapsed_callouts.clear();
        self.link_popup = None;
        self.table_grid_open = false;
        self.table_grid_hover = None;
        self.image_crop = None;
        self.rename_target = None;
        self.external_warning = false;
        self.document_epoch += 1;
        self.syntax = crate::syntax::SyntaxState::default();
        self.schedule_syntax(cx);
        // ── 派生/瞬态状态随文档走，切标签必须重置（整体检查抓到的泄漏）──
        // 这些在 `install_document`（打开新文件）里都有对应清理，
        // `load_tab_state` 早先漏掉了。查找面板**保留**（VS Code 式：
        // 面板是视图层的，不属于文档），但 revision 置 MAX 强制按新
        // 文档重搜 —— 高亮坐标属于旧文档，一条都不能留。
        self.search.revision = u64::MAX;
        self.refresh_search(cx);
        self.media = crate::media::MediaState::default();
        self.inline_math = crate::inline_math::InlineMathState::default();
        self.marked = None;
        self.marked_text = None;
        self.marked_cursor = None;
        self.link_popup = None; // 已在上面置过，重复无害
        self.source_scroll = gpui::UniformListScrollHandle::new();
        self.save_error = None;
        self.autosave_task = None;
        self.project_search_observed = false;
        // 切回来的文档停在上次的位置
        self.scroll_applied = false;
        // 钉住的是**上一份文档**的大纲下标，不能带过来
        self.outline_pin = None;
        // ⚠️ **切标签绝不能置 `pending_focus`**。
        //
        // 那个标志的语义是「窗口刚打开，还没抢过焦点」，而 render 里它会
        // 走到 `window.activate_window()` + `focus.focus()`。切标签时置它，等于每切一次
        // 都去抢一次窗口激活 —— 真机上表现为 **Ctrl+N 直接未响应**：
        // 切换激活会引起焦点变化，焦点变化又要求再激活，两边互相抽。
        //
        // 切标签时正文本来就有焦点（用户正在敲键盘），根本不需要抢。
        self.refresh_sidebar();
        self.ensure_external_watch(cx);
    }

    /// 切到第 `idx` 个标签。越界 / 就是当前这个都直接返回。
    pub(crate) fn switch_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() || idx == self.active_tab {
            return;
        }
        // 切走前把阅读位置写进最近文件 —— 只读没保存的文档也在此列：
        // 用户看了一半关程序，下次打开应该还在原地（BACKLOG P3）。
        // 必须在 `save_tab_state` 交换 `self.doc` **之前**。
        self.remember_reading_position();
        self.save_tab_state();
        self.active_tab = idx;
        self.load_tab_state(cx);
        // 大纲 tab 的数据跟着文档走，光标行得重新算
        self.active_outline = None;
        self.last_outline_scroll = None;
        self.sidebar_cursor = None;
        cx.notify();
    }

    /// 新建一个空标签，并切过去。
    pub(crate) fn new_tab(&mut self, cx: &mut Context<Self>) {
        self.remember_reading_position();
        self.save_tab_state();
        let taken: Vec<String> = self
            .tabs
            .iter()
            .map(|t| t.display_name(self.settings.show_file_extensions))
            .collect();
        let title = untitled_title(&taken);
        let doc = Document::new("", self.doc.params());
        self.tabs.push(Tab {
            doc,
            path: None,
            encoding: antheia_io::Encoding::Utf8,
            eol: antheia_io::Eol::Lf,
            dirty: false,
            caret: 0,
            anchor: 0,
            scroll_y: 0.0,
            view_mode: ViewMode::Edit,
            title,
            external_stamp: None,
            show_line_numbers: self.show_line_numbers,
            typewriter: self.typewriter,
            focus_mode: self.focus_mode,
        });
        self.active_tab = self.tabs.len() - 1;
        self.load_tab_state(cx);
        self.active_outline = None;
        self.sidebar_cursor = None;
        cx.notify();
    }

    /// 关闭第 `idx` 个标签。
    ///
    /// **最后一个标签关掉 = 换成一个空文档**，不是退出程序。理由：多标签
    /// 编辑器里「关掉最后一页」的直觉是「我暂时不想看任何东西」，
    /// 而不是「我要退出」—— 后者有窗口的关闭按钮。
    ///
    /// 脏文档**不在这里**弹确认：确认框由调用方（`request_close_tab`）
    /// 负责，这里假设已经确认过了。把「问」和「做」分开，是因为
    /// 提示框是异步的，混在一起会让这个函数没法在测试里直接调。
    pub(crate) fn close_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        let was_active = idx == self.active_tab;
        // 关活动标签前先把它的最新状态写回去（虽然马上就丢弃，
        // 但保持"快照永远是最新的"这条不变量，别让别处读到陈旧值）
        if was_active {
            self.save_tab_state();
        }
        self.tabs.remove(idx);
        if self.tabs.is_empty() {
            // 换成一张白纸。用一个全新的空标签承载它，语义和 Ctrl+N 一致
            self.tabs.push(Tab {
                doc: Document::new("", self.doc.params()),
                path: None,
                encoding: antheia_io::Encoding::Utf8,
                eol: antheia_io::Eol::Lf,
                dirty: false,
                caret: 0,
                anchor: 0,
                scroll_y: 0.0,
                view_mode: ViewMode::Edit,
                title: "未命名 1".to_string(),
                external_stamp: None,
                show_line_numbers: self.show_line_numbers,
                typewriter: self.typewriter,
                focus_mode: self.focus_mode,
            });
            self.active_tab = 0;
            self.load_tab_state(cx);
        } else if was_active {
            // 关掉当前标签：选中右邻居；关的是最后一个就选新的最后一个
            self.active_tab = idx.min(self.tabs.len() - 1);
            self.load_tab_state(cx);
        } else if idx < self.active_tab {
            // 关掉的是左边的：活动标签在数组里前移一位
            self.active_tab -= 1;
        }
        self.sidebar_cursor = None;
        cx.notify();
    }

    /// 关掉一个标签。有未保存修改时**弹确认框**，不是拒绝关闭。
    ///
    /// ## 为什么改成弹框
    ///
    /// 早先这里是一条 toast：「有未保存的修改，先保存再关闭」，然后
    /// 什么都不做。用户的原话是「现在不保存不让关」—— 这条提示既没有
    /// 按钮也没有出路，想关掉这个标签只能自己先按 Ctrl+S。而这正是
    /// 一个确认框该干的事：**给选择**，不是拦路。
    ///
    /// 三个选项与 Typora / VS Code 一致：保存 / 不保存 / 取消。
    /// 「不保存」是**真的丢弃**，所以必须由用户明确点一次。
    ///
    /// ## 为什么 `window` 是必需的
    ///
    /// `Window::prompt` 只能在有窗口时调用。`None` 走原来的 toast 路径
    /// —— 测试与无窗口路径（比如程序退出时的批量清理）用它。
    pub(crate) fn request_close_tab(
        &mut self,
        idx: usize,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        let dirty = if idx == self.active_tab {
            self.dirty
        } else {
            tab.dirty
        };
        if !dirty {
            if idx == self.active_tab {
                self.remember_reading_position();
            }
            self.close_tab(idx, cx);
            return;
        }
        let name = tab.display_name(self.settings.show_file_extensions);
        let Some(window) = window else {
            // 没有窗口（测试 / 批量清理）：不能弹框，保持原行为
            self.show_toast(
                format!("「{name}」有未保存的修改，先保存再关闭"),
                crate::editor::ToastKind::Info,
                cx,
            );
            return;
        };
        if self.file_prompt {
            return;
        }
        self.file_prompt = true;
        let epoch = self.document_epoch;
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &format!("「{name}」有未保存的修改，要保存吗？"),
            None,
            &["保存", "不保存", "取消"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |e, cx| {
                e.file_prompt = false;
                if e.document_epoch != epoch {
                    return;
                }
                match answer {
                    // 保存：先切到那个标签，再走保存流程，成功后关掉
                    Ok(0) => {
                        if idx == e.active_tab {
                            e.save_or_prompt(cx);
                            e.pending_close_tab = Some(idx);
                        } else {
                            // 非活动标签保存要走「切过去再存」——
                            // 文档实体只在活动标签上有一份真值。
                            e.switch_tab(idx, cx);
                            e.save_or_prompt(cx);
                            e.pending_close_tab = Some(idx);
                        }
                    }
                    // 不保存：明确丢弃
                    Ok(1) => {
                        if idx == e.active_tab {
                            e.remember_reading_position();
                        }
                        e.close_tab(idx, cx);
                    }
                    _ => {}
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 关掉当前标签（走未保存检查）。
    pub(crate) fn request_close_active_tab(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.request_close_tab(self.active_tab, window, cx);
    }

    /// 标签条的显示数据：`(名字, 是否脏, 是否活动)`。
    ///
    /// 活动那个的**真值在 `Editor` 上**，所以单独补一次 —— 否则切换之后
    /// 标签条上那个 tab 的脏标记会停在旧值（用户改了内容但圆点不出现）。
    pub(crate) fn tab_labels(&self) -> Vec<(String, bool, bool)> {
        self.tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                if i == self.active_tab {
                    (
                        t.display_name(self.settings.show_file_extensions),
                        self.dirty,
                        true,
                    )
                } else {
                    (
                        t.display_name(self.settings.show_file_extensions),
                        t.dirty,
                        false,
                    )
                }
            })
            .collect()
    }
}

// ═══════════════════════════════════════════════════════════════
//  标签条
// ═══════════════════════════════════════════════════════════════

impl Editor {
    /// 标题栏下面的标签条。只有 1 个标签时不渲染（见 `mod.rs` 的调用点）。
    ///
    /// 高度固定 30px：标签条是**永远在同一个位置**的东西，跟着内容
    /// 变高会让下面的正文每开一个 tab 就往上跳一下。
    ///
    /// 高度是常量（[`Self::TAB_BAR_H`]）：分栏源码窗的点击换算要从
    /// 窗口坐标推出列表顶，布局与换算必须同源。
    pub(super) fn render_tab_bar(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = self.theme.clone();
        let fonts = self.fonts.clone();
        let labels = self.tab_labels();
        let editor = cx.entity();
        // 进场/切换动画序号（render 里推进，见 mod.rs 字段注释）。
        let bar_seq = self.tabbar_enter_seq;
        let active_seq = self.tab_active_seq;
        let mut row = gpui::div()
            .id("antheia-tab-bar")
            .h(px(TAB_BAR_H))
            .flex()
            .items_center()
            .gap_1()
            .px(px(8.0))
            .border_b_1()
            .border_color(crate::theme_bridge::hsla(theme.border))
            .bg(crate::theme_bridge::hsla(theme.surface))
            .overflow_hidden();

        for (i, (name, dirty, active)) in labels.into_iter().enumerate() {
            let t = theme.clone();
            let f = fonts.clone();
            let click_ed = editor.clone();
            let close_ed = editor.clone();
            // 活动标签：底色更亮 + 强调色下划线。用两个独立信号而不是
            // 只靠颜色 —— 只靠底色的话在浅色主题里几乎看不出来。
            let text_color = if active { t.text } else { t.text_muted };
            let bg = if active {
                crate::theme_bridge::hsla_alpha(t.hover)
            } else {
                crate::theme_bridge::transparent()
            };
            let row_el = gpui::div()
                    .id(SharedString::from(format!("tab-{i}")))
                    .cursor(gpui::CursorStyle::PointingHand)
                    .h(px(22.0))
                    .px(px(8.0))
                    .rounded_sm()
                    .flex()
                    .items_center()
                    .gap_1()
                    .max_w(px(180.0))
                    .overflow_hidden()
                    .bg(bg)
                    .border_b_2()
                    .border_color(if active {
                        crate::theme_bridge::hsla(t.accent)
                    } else {
                        crate::theme_bridge::transparent()
                    })
                    .hover({
                        let hb = crate::theme_bridge::hsla_alpha(t.hover);
                        move |d| d.bg(hb)
                    })
                    .text_size(px(12.0))
                    .font_family(f.body.family.clone())
                    .text_color(crate::theme_bridge::hsla(text_color))
                    .child(
                        gpui::div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(name),
                    )
                    // 脏标记：一个圆点。用文字「•」而不是图标资源 ——
                    // 这个字符所有字体都有，不必再加一个 svg。
                    .when(dirty, |d| {
                        d.child(
                            gpui::div()
                                .text_size(px(14.0))
                                .text_color(crate::theme_bridge::hsla(t.accent))
                                .child("•"),
                        )
                    })
                    .child(
                        gpui::div()
                            .id(SharedString::from(format!("tab-close-{i}")))
                            .cursor(gpui::CursorStyle::PointingHand)
                            .px(px(2.0))
                            .rounded_sm()
                            .text_size(px(11.0))
                            .text_color(crate::theme_bridge::hsla(t.text_faint))
                            .hover({
                                let hb = crate::theme_bridge::hsla_alpha(t.hover);
                                move |d| d.bg(hb)
                            })
                            .child("✕")
                            .on_click(move |_, window, cx| {
                                // 必须拦住：否则会冒泡成「切换到这一页」
                                cx.stop_propagation();
                                close_ed.update(cx, |e, cx| {
                                    e.request_close_tab(i, Some(window), cx)
                                });
                            }),
                    )
                    .on_click(move |_, _, cx| {
                        click_ed.update(cx, |e, cx| e.switch_tab(i, cx));
                    });
            if active {
                // 活动切换时整块淡入一下（id 带 tab_active_seq，换了活动
                // 标签才重放）：视觉上是「亮起来」，比瞬移柔和。
                let seq = active_seq;
                row = row.child(row_el.with_animation(
                    ("tab-active", seq),
                    gpui::Animation::new(std::time::Duration::from_millis(TAB_ANIM_MS)),
                    |d, delta| d.opacity(0.4 + 0.6 * delta),
                ));
            } else {
                row = row.child(row_el);
            }
        }
        // 栏首次出现：整条淡入 + 4px 上滑（id 带进场序号）。
        let seq = bar_seq;
        row.with_animation(
            ("tab-bar", seq),
            gpui::Animation::new(std::time::Duration::from_millis(TAB_ANIM_MS)),
            |d, delta| d.opacity(delta).mt(px(4.0 * (1.0 - delta))),
        )
    }
}

impl Editor {
    /// 在**标签**里打开一个文件（BACKLOG S5）。
    ///
    /// 三件事：
    ///
    /// 1. 这个文件已经在某个标签里 → 切过去，**不重复打开**。同一个文件
    ///    开成两个标签，用户改哪一份都会和另一份打架。
    /// 2. 当前标签是「没改过的空文档」→ 复用它，而不是留一张白纸在后面。
    ///    否则从空白启动后点几次文件，会攒出一堆空标签。
    /// 3. 否则新开一个标签。
    pub(crate) fn open_in_tab(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let needle = super::files::file_identity(&path);
        // 1. 已经开着？切过去
        if let Some(idx) = self
            .tabs
            .iter()
            .enumerate()
            .find(|(i, t)| {
                // 活动标签的真值在 `Editor` 上，不在快照里
                let p = if *i == self.active_tab {
                    self.path.as_ref()
                } else {
                    t.path.as_ref()
                };
                p.is_some_and(|path| super::files::file_identity(path) == needle)
            })
            .map(|(i, _)| i)
        {
            self.switch_tab(idx, cx);
            return;
        }
        // 2. 当前是干净的空文档？直接复用这一页
        let reuse = self.path.is_none() && !self.dirty;
        if !reuse {
            self.save_tab_state();
            let taken: Vec<String> = self
                .tabs
                .iter()
                .map(|t| t.display_name(self.settings.show_file_extensions))
                .collect();
            let title = untitled_title(&taken);
            self.tabs.push(Tab {
                doc: Document::new("", self.doc.params()),
                path: None,
                encoding: antheia_io::Encoding::Utf8,
                eol: antheia_io::Eol::Lf,
                dirty: false,
                caret: 0,
                anchor: 0,
                scroll_y: 0.0,
                view_mode: self.view_mode,
                title,
                external_stamp: None,
                show_line_numbers: self.show_line_numbers,
                typewriter: self.typewriter,
                focus_mode: self.focus_mode,
            });
            self.active_tab = self.tabs.len() - 1;
            self.load_tab_state(cx);
            self.active_outline = None;
            self.sidebar_cursor = None;
        }
        // 3. 真正读文件（异步）。`open_path` 装好之后会自己
        //    `ensure_external_watch` 并刷新侧栏。
        self.open_path(path, cx);
        cx.notify();
    }

    /// 把当前文档保存成功后，让标签条上的名字跟着变。
    ///
    /// 由 `files.rs` 的保存路径调用。不同步的话「未命名 1」会一直挂着，
    /// 哪怕文件早就存成 `notes.md` 了。
    pub(crate) fn sync_active_tab_meta(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        tab.path = self.path.clone();
        tab.dirty = self.dirty;
        tab.encoding = self.encoding;
        tab.eol = self.eol;
        tab.external_stamp = self.external_stamp;
    }
}
