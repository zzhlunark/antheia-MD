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
    /// 格式栏高度：装得下就单行（34），装不下换两行（70）。
    ///
    /// 为什么是「两行制」而不是滚动或溢出菜单：光标进表格时按钮最多
    /// （15 格式 + 1 网格 + 13 表格工具 ≈ 850px），窄窗口必然放不下；
    /// `overflow_hidden` 直接把「删除表格」这类按钮裁出可点范围
    /// （BACKLOG P3）。换行让所有按钮始终可点，高度估算与
    /// `content_top_y`（scroll.rs）用同一方法，视口高度不会算错。
    pub(crate) fn format_bar_height(&self) -> f32 {
        const ROW: f32 = crate::editor::FORMAT_BAR_H;
        // 裁剪模式整条工具栏只剩三个元素，永远单行
        if self.image_crop.is_some() {
            return ROW;
        }
        let in_table = self.doc.table_position().is_some();
        let crop = self.view_mode == crate::editor::ViewMode::Edit
            && self
                .doc
                .active_block()
                .and_then(|bi| self.media.local_image_path(bi))
                .is_some();
        // 15 格式按钮 + 表格网格 + 13 表格工具（进表格时）+ 裁剪入口
        let count = 15 + 1 + usize::from(in_table) * 13 + usize::from(crop);
        // 栏可用宽 = 窗口宽 − 侧栏 − 内边距；每按钮约 28px（26 + 间距），
        // 三条分隔线各约 14px
        let bar_w = f32::from(self.viewport.width)
            - if self.sidebar {
                self.sidebar_w + crate::editor::SIDEBAR_DRAG_W
            } else {
                0.0
            }
            - 24.0;
        let need = count as f32 * 28.0 + 3.0 * 14.0 + 24.0;
        if need <= bar_w {
            ROW
        } else {
            ROW * 2.0 + 2.0
        }
    }

    pub fn render_format_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        let hover = hsla_alpha(theme.hover);
        let muted = hsla(theme.text_muted);
        let border = hsla(theme.border);
        let editor = cx.entity();

        let mut bar = div()
            .id("format-bar")
            .h(px(self.format_bar_height()))
            .flex_wrap()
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

        // ── 裁剪模式（F-07）：接管整条工具栏 ─────────────
        //
        // 裁剪期间正文按键全被吞（keys.rs），工具栏也应只显示与裁剪
        // 有关的动作：当前尺寸 + 应用 + 取消。普通格式按钮全藏 ——
        // 它们全都不可用（按键被吞、点击会挪光标）。
        if let Some(c) = &self.image_crop {
            let ed_ok = editor.clone();
            let ed_cancel = editor.clone();
            return div()
                .id("format-bar")
                .h(px(34.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(12.0))
                .bg(hsla(theme.surface))
                .border_b_1()
                .border_color(border)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.0))
                        .text_color(hsla(theme.text_muted))
                        .child(format!(
                            "裁剪 {}×{} → {}×{} · Enter 应用 · Esc 取消",
                            c.img_w,
                            c.img_h,
                            c.rect.w.round() as u32,
                            c.rect.h.round() as u32,
                        )),
                )
                .child(
                    div()
                        .id("crop-apply")
                        .cursor(gpui::CursorStyle::PointingHand)
                        .px(px(10.0))
                        .py(px(3.0))
                        .rounded_sm()
                        .text_size(px(12.0))
                        .text_color(hsla(theme.accent))
                        .border_1()
                        .border_color(hsla(theme.accent))
                        .hover(move |d| d.bg(hover))
                        .child("应用")
                        .on_click(move |_, _, cx| {
                            ed_ok.update(cx, |e, cx| e.apply_image_crop(cx));
                        }),
                )
                .child(
                    div()
                        .id("crop-cancel")
                        .cursor(gpui::CursorStyle::PointingHand)
                        .px(px(10.0))
                        .py(px(3.0))
                        .rounded_sm()
                        .text_size(px(12.0))
                        .text_color(hsla(theme.text_muted))
                        .border_1()
                        .border_color(border)
                        .hover(move |d| d.bg(hover))
                        .child("取消")
                        .on_click(move |_, _, cx| {
                            ed_cancel.update(cx, |e, cx| e.cancel_image_crop(cx));
                        }),
                );
        }

        // ── 裁剪入口（F-07）：光标在本地图片块内时出现 ──
        let crop_available = self
            .doc
            .active_block()
            .and_then(|bi| self.media.local_image_path(bi))
            .is_some()
            && self.view_mode == crate::editor::ViewMode::Edit;
        if crop_available {
            let ed = editor.clone();
            bar = bar.child(
                div()
                    .id("fmt-crop")
                    .cursor(gpui::CursorStyle::PointingHand)
                    .w(px(24.0))
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .hover(move |d| d.bg(hover))
                    .on_hover(Self::tip_watcher_with(&editor, "fmt-crop", "裁剪图片"))
                    .child(
                        gpui::svg()
                            .path("icons/crop.svg")
                            .size(px(16.0))
                            .text_color(muted),
                    )
                    .on_click(move |_, _, cx| {
                        ed.update(cx, |e, cx| e.begin_image_crop(cx));
                    }),
            );
            bar = bar.child(
                div()
                    .w(px(1.0))
                    .h(px(16.0))
                    .mx(px(6.0))
                    .bg(border),
            );
        }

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

    /// 表格网格选择器（8×8）。
    ///
    /// 悬停预览：鼠标停在 (r, c)（**含格子之间的空隙**——空隙算它左/上
    /// 那格的，连续划过时高亮不闪烁；这对小格子是体验刚需，BACKLOG 里
    /// 用户点名要的），前 r+1 行、前 c+1 列一起高亮。点击即按该尺寸建表。
    ///
    /// 画成**绝对定位浮层**（挂在编辑区根节点上），不占布局空间 ——
    /// 否则展开时会挤压文档、把正在看的那一行顶走。
    ///
    /// ⚠️ 浮层自己要 `on_mouse_down + stop_propagation`：外面的全屏
    /// 「点空白收起」层靠它区分内外 —— 按在格子里时，子元素的
    /// stop_propagation 先于父层执行（gpui 冒泡按注册逆序），父层
    /// 不再收关。早先没有这一层拦截，按下的瞬间浮层就被「外面点击」
    /// 卸载，格子的 on_click（挂在 mouse_up 上）永远轮不到 ——
    /// 表格从此插不进去，只有帧间隔内完成的一次鬼速连击才碰巧成功。
    pub fn render_table_grid(&mut self, _cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        let hover = hsla_alpha(theme.hover);
        let accent = hsla(theme.accent);
        let accent_soft = gpui::Hsla { a: 0.20, ..accent };
        let border = hsla(theme.border);
        let muted = hsla(theme.text_muted);
        let editor = _cx.entity();
        let hovered = self.table_grid_hover;

        // 空隙归邻格：每个格子包一层 GAP/2 的内边距，行/列之间不再用
        // flex gap —— 相邻两格的半空隙合起来就是一条完整空隙，指针
        // 划过时始终悬停在某个 wrapper 上。
        let mut grid = div().flex().flex_col().p(px(8.0));
        for r in 0..TABLE_GRID {
            let mut row = div().flex();
            for c in 0..TABLE_GRID {
                let active = hovered.map(|(hr, hc)| r <= hr && c <= hc).unwrap_or(false);
                let editor = editor.clone();
                let editor2 = editor.clone();
                row = row.child(
                    div()
                        .id(("tbl-cell", r * TABLE_GRID + c))
                        .p(px(GAP / 2.0))
                        .cursor(gpui::CursorStyle::PointingHand)
                        // 悬停只更新高亮，不重建整棵树。离开时**只清自己**：
                        // 从 A 划到 B 时 B 的 enter 可能先于 A 的 leave 到达，
                        // 无条件置 None 会把 B 的高亮闪掉（tooltip 那边同款坑）。
                        .on_hover(move |is_hovered, _window, cx| {
                            editor.update(cx, |e, cx| {
                                let want = if *is_hovered { Some((r, c)) } else { None };
                                let changed = match want {
                                    Some(_) => e.table_grid_hover != want,
                                    // 离开：仅当当前还停在本格才清
                                    None => e.table_grid_hover == Some((r, c)),
                                };
                                if changed {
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
                        })
                        .child(
                            div()
                                .w(px(CELL))
                                .h(px(CELL))
                                .rounded_sm()
                                .border_1()
                                .border_color(if active { accent } else { border })
                                .bg(if active { accent_soft } else { hover }),
                        ),
                );
            }
            grid = grid.child(row);
        }

        let label = hovered
            .map(|(r, c)| format!("{} × {}", r + 1, c + 1))
            .unwrap_or_else(|| "选择行列".into());

        // 位置：浮层挂在**窗口根**（deferred 全屏层的孩子），所以 top 要
        // 累计标题栏 +（多标签时的）标签条 + 格式栏 —— 早先写死 34，
        // 多标签落地后弹层直接压在标签条/格式栏上（用户报「弹出的位置
        // 有问题」）。left 对齐到表格按钮正下方（px(12) 内边距 +
        // 15 个 24px 按钮 + 分隔线），并按窗口宽度夹住不越界。
        let bar_top = crate::doc_view::TITLEBAR_H
            + if self.tabs.len() > 1 {
                crate::editor::tabs::TAB_BAR_H
            } else {
                0.0
            }
            + self.format_bar_height();
        let table_btn_x: f32 = 12.0 + 15.0 * (24.0 + 2.0) - 2.0 + 13.0;
        let window_w =
            self.content_area_width + if self.sidebar { self.sidebar_w } else { 0.0 };
        let left = table_btn_x.min((window_w - 180.0).max(8.0)).max(8.0);

        div()
            .id("table-grid-popover")
            .absolute()
            .top(px(bar_top))
            .left(px(left))
            .rounded_md()
            .bg(hsla(theme.surface))
            .border_1()
            .border_color(border)
            .shadow_lg()
            // 按在浮层内（格子或尺寸标签上）不算「点外面」—— 见函数头
            // 注释：没有这句，按下即卸载，on_click 永远不触发。
            .on_mouse_down(gpui::MouseButton::Left, |_, _window, cx| {
                cx.stop_propagation();
            })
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
                // 点空白处收起（B1）。
                //
                // 「空白」的判定靠事件冒泡：按在网格浮层里时，浮层的
                // on_mouse_down 先 stop_propagation（见 render_table_grid），
                // 这一层只会在按到浮层之外时执行 —— 收起 + 挡传播。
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
