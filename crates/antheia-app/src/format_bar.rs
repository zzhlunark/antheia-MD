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
//! ## tooltip 为什么走 `tip_watcher_with`
//!
//! 项目里所有气泡都走顶层浮层（见 `icons::icon_button_floating` 的注释）：
//! 行内气泡会被裁剪容器截断。工具栏本身在滚动区之外，但保持同一套机制就
//! 不会有「别的按钮有气泡、这几个没有」的不一致。

use gpui::{Context, IntoElement, SharedString, div, prelude::*, px};

use crate::editor::Editor;
use crate::theme_bridge::{hsla, hsla_alpha};

/// 表格选择器的网格边长。用户先要求 5×5，随后扩充到 8×8。
pub const TABLE_GRID: usize = 8;

/// 表格网格的格子边长与间距（像素）。
const CELL: f32 = 16.0;
const GAP: f32 = 3.0;

impl Editor {
    /// 一行格式按钮。放在标题栏下方、文档区上方。
    ///
    /// 只在编辑视图显示：源码视图下这些按钮做的同样是插入 Markdown
    /// 标记，但用户此刻要看的就是源码，再给一堆按钮反而碍事；分栏视图
    /// 同理。
    pub fn render_format_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        let hover = hsla_alpha(theme.hover);
        let muted = hsla(theme.text_muted);
        let border = hsla(theme.border);
        let editor = cx.entity();

        let mut bar = div()
            .id("format-bar")
            .h(px(34.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(2.0))
            .px(px(12.0))
            // 光标进表格时这里会同时出现 14 个格式按钮 + 13 个表格按钮。
            // 窗口一窄就必然放不下 —— 不让它裁的话按钮会画到栏外、
            // 压到旁边的元素上。宁可截断也不要溢出。
            .overflow_hidden()
            .bg(hsla(theme.surface))
            .border_b_1()
            .border_color(border);

        // ── 所有按钮都用图标，tooltip 只写名字 ─────────────
        //
        // 用户要求：「列表啥的要用图标表示，而不是用文字，tooltip 只做简单
        // 的名称说明，不要多说」。
        //
        // 早先 H1/H2/H3 和「• 列表」是**文字按钮**，和左边三个图标按钮排在
        // 一起，一行里两种视觉语言，看着乱；tooltip 也写着
        // 「加粗（Ctrl+B）」「无序列表」这种带解释的句子。
        //
        // 现在统一：全部 24×24 图标按钮，tooltip 只有名称。
        // 快捷键不写进 tooltip —— 它属于命令面板（Ctrl+K），那里有完整列表。
        struct Btn {
            id: &'static str,
            icon: &'static str,
            tip: &'static str,
            /// 行内标记或行首前缀
            mark: &'static str,
            /// `true` = 行首前缀（`# ` / `- `）；`false` = 行内标记（`**`）
            line: bool,
        }
        let buttons = [
            Btn { id: "fmt-bold", icon: "bold", tip: "加粗", mark: "**", line: false },
            Btn { id: "fmt-italic", icon: "italic", tip: "斜体", mark: "*", line: false },
            Btn { id: "fmt-strike", icon: "strikethrough", tip: "删除线", mark: "~~", line: false },
            Btn { id: "fmt-highlight", icon: "highlighter", tip: "高亮", mark: "==", line: false },
            Btn { id: "fmt-code", icon: "code", tip: "行内代码", mark: "`", line: false },
            // 上下标：mark 只要**单个**字符，因为 `toggle_mark` 是靠
            // 「前后各补一个」来包住选区的（见 editor::wrap_selection）。
            // 放两个字符会被当成两个标记，`~~` 就是这么表示删除线的。
            //
            // 这两个是 pandoc 扩展而不是 GFM 标准，Typora / Obsidian 都认。
            // 放在行内样式的末尾，和高亮、删除线同一组 —— 它们都是
            // 「包住选中文字」的动作。
            Btn { id: "fmt-sup", icon: "superscript", tip: "上标", mark: "^", line: false },
            Btn { id: "fmt-sub", icon: "subscript", tip: "下标", mark: "~", line: false },
            Btn { id: "fmt-h1", icon: "heading-1", tip: "一级标题", mark: "# ", line: true },
            Btn { id: "fmt-h2", icon: "heading-2", tip: "二级标题", mark: "## ", line: true },
            Btn { id: "fmt-h3", icon: "heading-3", tip: "三级标题", mark: "### ", line: true },
            Btn { id: "fmt-ul", icon: "list", tip: "无序列表", mark: "- ", line: true },
            Btn { id: "fmt-ol", icon: "list-ordered", tip: "有序列表", mark: "1. ", line: true },
            Btn { id: "fmt-task", icon: "square-check", tip: "任务列表", mark: "- [ ] ", line: true },
            Btn { id: "fmt-quote", icon: "quote", tip: "引用", mark: "> ", line: true },
            Btn { id: "fmt-hr", icon: "minus", tip: "分隔线", mark: "---", line: true },
        ];
        for b in buttons {
            let editor = editor.clone();
            let key = SharedString::from(b.id);
            bar = bar.child(
                div()
                    .id(b.id)
                    .cursor(gpui::CursorStyle::PointingHand)
                    .w(px(24.0))
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .hover(move |d| d.bg(hover))
                    .on_hover(Self::tip_watcher_with(&editor, key, b.tip))
                    .child(
                        gpui::svg()
                            .path(format!("icons/{}.svg", b.icon))
                            .size(px(16.0))
                            .text_color(muted),
                    )
                    .on_click(move |_, _window, cx| {
                        editor.update(cx, |e, cx| {
                            if b.line {
                                e.set_line_prefix(b.mark, cx);
                            } else {
                                e.toggle_inline_marker(b.mark, cx);
                            }
                        });
                    }),
            );
        }

        // 分隔线
        bar = bar.child(
            div()
                .w(px(1.0))
                .h(px(16.0))
                .mx(px(6.0))
                .bg(border),
        );

        // ── 表格（点开 8×8 网格选择器）──────────────────
        {
            let editor = editor.clone();
            bar = bar.child(
                div()
                    .id("fmt-table")
                    .cursor(gpui::CursorStyle::PointingHand)
                    .w(px(24.0))
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .hover(move |d| d.bg(hover))
                    .on_hover(Self::tip_watcher_with(&editor, "fmt-table", "表格"))
                    .child(
                        gpui::svg()
                            .path("icons/table.svg")
                            .size(px(16.0))
                            .text_color(muted),
                    )
                    .on_click(move |_, _window, cx| {
                        editor.update(cx, |e, cx| {
                            // 阅读模式下不给开：表格是「插入」动作，读者不该
                            // 能改文档。早先这个按钮任何模式都亮着，点开网格
                            // 再点格子就真插进去了。
                            if !e.is_editable() {
                                return;
                            }
                            e.table_grid_open = !e.table_grid_open;
                            cx.notify();
                        });
                    }),
            );
        }

        // ── 表格操作组（光标在表格里时才出现）──────────
        //
        // 这些按钮早先独占**一整行**（`table_tools::render_table_tools`），
        // 一进表格文档就多出一条通栏工具栏，把正文往下挤、还和格式栏视觉
        // 上打架。用户要求「表格这种工具可以合并到工具条，就不要过多的
        // 行数了」—— 现在把它们接到格式栏右侧，同一行里共存。
        if self.doc.table_position().is_some() {
            let mut sep = div()
                .w(px(1.0))
                .h(px(16.0))
                .mx(px(6.0))
                .bg(border);
            bar = bar.child(sep);
            // `render_table_tools` 现在返回的是「按钮组」而不是整条 bar
            bar = bar.child(self.render_table_tool_buttons(cx));
        }

        bar
    }

    /// 编辑视图下才允许格式操作。
    fn edit_mode(&self) -> bool {
        self.view_mode == crate::editor::ViewMode::Edit
    }

    /// 表格网格选择器（Word 风格 5×5）。
    ///
    /// 悬停预览：鼠标停在第 (r, c) 格，前 r+1 行、前 c+1 列一起高亮。
    /// 点击即按该尺寸建表，并把光标放进第一个表头格。
    ///
    /// 画成**绝对定位浮层**（挂在编辑区根节点上），不占布局空间 ——
    /// 否则展开时会挤压文档、把正在看的那一行顶走。
    pub fn render_table_grid(&mut self, _cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        let hover = hsla_alpha(theme.hover);
        let accent = hsla(theme.accent);
        // 高亮底色只要淡淡的提示感，直接用 accent 降透明度
        let accent_soft = gpui::Hsla { a: 0.20, ..accent };
        let border = hsla(theme.border);
        let muted = hsla(theme.text_muted);
        let editor = _cx.entity();
        let hovered = self.table_grid_hover;

        let mut grid = div().flex().flex_col().gap(px(GAP)).p(px(8.0));
        for r in 0..TABLE_GRID {
            let mut row = div().flex().gap(px(GAP));
            for c in 0..TABLE_GRID {
                // 高亮的是「左上角这块矩形」：行号、列号都不超过悬停格
                let active = hovered.map(|(hr, hc)| r <= hr && c <= hc).unwrap_or(false);
                // 两个回调都要 `'static` 持有实体，各自克隆一份
                let editor = editor.clone();
                let editor2 = editor.clone();
                row = row.child(
                    div()
                        .id(("tbl-cell", r * TABLE_GRID + c))
                        .w(px(CELL))
                        .h(px(CELL))
                        .rounded_sm()
                        .border_1()
                        .border_color(if active { accent } else { border })
                        .bg(if active { accent_soft } else { hover })
                        .cursor(gpui::CursorStyle::PointingHand)
                        // 悬停只更新高亮，不重建整棵树
                        .on_hover(move |is_hovered, _window, cx| {
                            editor.update(cx, |e, cx| {
                                let want = if *is_hovered { Some((r, c)) } else { None };
                                if e.table_grid_hover != want {
                                    e.table_grid_hover = want;
                                    cx.notify();
                                }
                            });
                        })
                        .on_click(move |_, _window, cx| {
                            editor2.update(cx, |e, cx| {
                                e.table_grid_open = false;
                                e.table_grid_hover = None;
                                // 网格显示期间切到阅读模式的话，这里再挡一次
                                if !e.is_editable() {
                                    cx.notify();
                                    return;
                                }
                                e.doc.insert_table(r + 1, c + 1);
                                e.after_edit(cx);
                            });
                        }),
                );
            }
            grid = grid.child(row);
        }

        // 右下角尺寸文字（Word 也这样标 "3×4"）
        let label = hovered
            .map(|(r, c)| format!("{} × {}", r + 1, c + 1))
            .unwrap_or_else(|| "选择行列".into());

        div()
            .id("table-grid-popover")
            .absolute()
            // 工具栏高 34；表格按钮是第 3 个图标（每个 24 宽、间隔 2），
            // 所以左偏大约 12 + 2*(24+2) = 64 的位置对齐按钮左沿。
            .top(px(34.0))
            .left(px(50.0))
            .rounded_md()
            .bg(hsla(theme.surface))
            .border_1()
            .border_color(border)
            .shadow_lg()
            .child(grid)
            .child(
                div()
                    .px(px(8.0))
                    .pb(px(6.0))
                    .text_size(px(11.0))
                    .text_color(muted)
                    .child(label),
            )
    }

    /// 网格选择器的浮层包装：只有展开时才返回元素。
    ///
    /// 抽出来是为了在 `render` 里用 `when_some` 一行挂上 —— 网格本身是
    /// 绝对定位的，必须挂在**编辑区根节点**下，挂在工具栏里会被工具栏的
    /// 高度裁掉（工具栏只有 34px 高）。
    pub fn table_grid_overlay(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.table_grid_open {
            return None;
        }
        let editor3 = cx.entity();
        Some(
            // `deferred` 把整层挪到**窗口绘制顺序的最后** —— 表格网格
            // 必须盖在正文、标题栏、状态栏之上。早先只用了 `absolute`，
            // 它只改变「相对父级的位置」，绘制顺序仍由挂载点决定，于是
            // 网格会被后绘制的元素（表格工具条、滚动条）压在下面。
            gpui::deferred(
                gpui::div()
                .id("table-grid-layer")
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .size_full()
                // 点空白处收起。
                //
                // 早先这里只 `cx.stop_propagation()`（挡住下层正文收到点击），
                // 却**没有真的关掉**网格 —— 于是表格选择器只有一个退出路径：
                // 再点一次工具栏按钮。用户点正文、按 Esc 都关不掉，是
                // BACKLOG 的 B1。
                //
                // 现在两层都做：先收起，再挡传播。
                .on_mouse_down(gpui::MouseButton::Left, move |_, _window, cx| {
                    editor3.update(cx, |e, cx| {
                        if e.table_grid_open {
                            e.table_grid_open = false;
                            e.table_grid_hover = None;
                            cx.notify();
                        }
                    });
                    // 点在浮层之外才算「外面」—— 但格子自己的 on_click 先跑，
                    // 那时 `table_grid_open` 已经是 false，不会打架。
                    cx.stop_propagation();
                })
                .child(self.render_table_grid(cx)),
            )
            .into_any_element(),
        )
    }
}
