//! 插入表格的网格选择器（行 × 列）及其浮层。

use super::*;

impl Editor {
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
            self.content_area_width + if self.sidebar_layout_open { self.sidebar_w } else { 0.0 };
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
