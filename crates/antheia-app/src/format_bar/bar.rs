//! 工具栏主体：高度 / 行数、`render_format_bar`（裁剪模式、左 / 中 / 右三组）与两侧组宽度。

use super::*;

impl Editor {
    /// 第二栏（编辑工具栏）。放在标题栏下方、文档区上方，**常驻**。
    ///
    /// ## 两栏分区（用户定的方向）
    ///
    /// 第一栏（标题栏）：左 = 文件级操作（新建 / 打开 / 保存），
    /// 中 = 居中标题，右 = 三大金刚。**第二栏（本栏）= 编辑与更改**：
    /// 左组撤销 / 重做 / 查找，中组格式按钮（仅编辑视图 —— 看源码的
    /// 人用不着 B/I 按钮），右组导出 / 主题 / 视图 / 设置 / 字数。
    ///
    /// 格式栏高度：**恒为 34**（用户定的铁律：顶栏永远一行）。
    ///
    /// 早先是「两行制」（装不下换行）。改为：放不下的按钮收进省略号
    /// 的弹层菜单（`render_overflow_menu`）—— 展开多行的方案被用户
    /// 明确否了：顶栏本来就只该有一行，展开是把臃肿摆回来。
    pub(crate) fn format_bar_height(&self) -> f32 {
        crate::editor::FORMAT_BAR_H
    }

    pub fn render_format_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_selection_chars();
        let theme = &self.theme;
        let hover = hsla_alpha(theme.hover);
        let muted = hsla(theme.text_muted);
        let border = hsla(theme.border);
        let editor = cx.entity();

        // 外层：左 / 右两组固定，中组单行（伸缩两档：先压空隔再出省略号）。
        // 分隔线复用同一形状。
        let sep = || div().w(px(1.0)).h(px(16.0)).mx(px(6.0)).bg(border).into_any_element();
        // **永远贴顶**：左组、中组行、右组各自包在 34 高的行盒里
        // （行内 items_center），三组共用同一条水平线。早先多行时
        // 右组贴顶、中组行内居中，两边中心差 5px —— 用户报
        // 「左边和右边的图标对齐格式都不一样」。
        let row_box = |gap_px: f32| {
            div()
                .h(px(crate::editor::FORMAT_BAR_H))
                .flex()
                .items_center()
                .gap(px(gap_px))
        };
        let mut bar = div()
            .id("format-bar")
            .h(px(self.format_bar_height()))
            .flex_shrink_0()
            .flex()
            .items_start()
            .gap(px(2.0))
            .px(px(12.0))
            // 光标进表格时中组会同时出现 14 个格式按钮 + 13 个表格按钮。
            // 窗口一窄就必然放不下 —— 不让它裁的话按钮会画到栏外、
            // 压到旁边的元素上。宁可截断也不要溢出。
            .overflow_hidden()
            .bg(hsla(theme.surface))
            .border_b_1()
            .border_color(border);

        // ── 裁剪模式（F-07）：接管整条工具栏 ─────────────
        //
        // 裁剪期间正文按键全被吞（editor/keys/），工具栏也应只显示与裁剪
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

        // ── 左组：撤销 / 重做 / 查找 ─────────────────────
        //
        bar = bar.child(
            row_box(2.0)
                .child({
                    let ed = editor.clone();
                    icon_button(
                        "bar-undo",
                        "undo-2",
                        "撤销 · Ctrl+Z",
                        muted,
                        24.0,
                        theme,
                    )
                    .on_click(move |_, _, cx| ed.update(cx, |e, cx| e.undo(cx)))
                })
                .child({
                    let ed = editor.clone();
                    icon_button(
                        "bar-redo",
                        "redo-2",
                        "重做 · Ctrl+Shift+Z",
                        muted,
                        24.0,
                        theme,
                    )
                    .on_click(move |_, _, cx| ed.update(cx, |e, cx| e.redo(cx)))
                })
                .child({
                    let ed = editor.clone();
                    icon_button(
                        "bar-find",
                        "search",
                        "查找替换 · Ctrl+F",
                        muted,
                        24.0,
                        theme,
                    )
                    .on_click(move |_, window, cx| {
                        ed.update(cx, |e, cx| e.open_search(false, window, cx))
                    })
                })
                .child(sep()),
        );

        // ── 中组：格式按钮（仅编辑视图）──────────────────
        //
        // **伸缩两档制**（用户定的顺序）：窗口变窄时**先压空隔**（按钮
        // 间距 2px → 0px，按钮贴合），左/右两组快碰上了才把放不下的
        // 按钮收进省略号 —— 源码 / 分栏 / 阅读模式下整组隐藏。
        if self.view_mode == crate::editor::ViewMode::Edit {
            // 可用宽度：窗口宽 − 左右内边距 − 左组 − 右组（含字数统计的
            // 长标签）。容量按「坑宽」除：间距 2px 时坑 26、压紧后 24。
            // 早先这里是写死的 `BAR_RESERVE = 414`：左右两组实际多宽都按
            // 414 扣，字数标签短的时候中组明明放得下也被收进省略号，栏里
            // 留出一截**固定的空白**（用户报「顶栏有一部分空是固定的」）。
            // 现在按两组的真实构成算（见 `side_groups_width`）。
            let avail = (self.window_width - 24.0 - self.side_groups_width()).max(0.0);
            let cap_normal = ((avail / 26.0).floor() as usize).max(1); // 间距 2px
            let cap_tight = ((avail / 24.0).floor() as usize).max(1); // 间距 0px
            let mut items: Vec<gpui::AnyElement> = Vec::new();
            // 与 items **一一对应**的弹层条目：`items` 只取放得下的前缀，
            // 放不下的那段（含分隔线）原样进省略号弹层。
            let mut entries: Vec<OverflowEntry> = Vec::new();

            // ── 裁剪入口（F-07）：光标在本地图片块内时出现 ──
            let crop_available = self
                .doc
                .active_block()
                .and_then(|bi| self.media.local_image_path(bi))
                .is_some();
            if crop_available {
                let ed = editor.clone();
                items.push(
                    icon_button("fmt-crop", "crop", "裁剪图片", muted, 24.0, theme)
                        .on_click(move |_, _, cx| {
                            ed.update(cx, |e, cx| e.begin_image_crop(cx));
                        })
                        .into_any_element(),
                );
                entries.push(OverflowEntry::new(
                    "crop",
                    "裁剪图片",
                    |e, _w, cx| e.begin_image_crop(cx),
                ));
                items.push(sep());
                entries.push(OverflowEntry::separator());
            }

            // ── 所有按钮都用图标，tooltip 只写名字 ─────────────
            //
            // 用户要求：「列表啥的要用图标表示，而不是用文字，tooltip 只做简单
            // 的名称说明，不要多说」。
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
                Btn { id: "fmt-bold", icon: "bold", tip: "加粗 · Ctrl+B", mark: "**", line: false },
                Btn { id: "fmt-italic", icon: "italic", tip: "斜体 · Ctrl+I", mark: "*", line: false },
                Btn { id: "fmt-strike", icon: "strikethrough", tip: "删除线", mark: "~~", line: false },
                Btn { id: "fmt-highlight", icon: "highlighter", tip: "高亮", mark: "==", line: false },
                Btn { id: "fmt-code", icon: "code", tip: "行内代码", mark: "`", line: false },
                // 上下标：mark 只要**单个**字符，因为 `toggle_mark` 是靠
                // 「前后各补一个」来包住选区的（见 editor::wrap_selection）。
                // 这两个是 pandoc 扩展而不是 GFM 标准，Typora / Obsidian 都认。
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
                let (mark, line) = (b.mark, b.line);
                entries.push(OverflowEntry::new(b.icon, b.tip.split(" · ").next().unwrap_or(b.tip), move |e, _w, cx| {
                    if line {
                        e.set_line_prefix(mark, cx);
                    } else {
                        e.toggle_inline_marker(mark, cx);
                    }
                }));
                items.push(
                    icon_button(b.id, b.icon, b.tip, muted, 24.0, theme)
                        .on_click(move |_, _, cx| {
                            editor.update(cx, |e, cx| {
                                if line {
                                    e.set_line_prefix(mark, cx);
                                } else {
                                    e.toggle_inline_marker(mark, cx);
                                }
                            });
                        })
                        .into_any_element(),
                );
            }
            items.push(sep());
            entries.push(OverflowEntry::separator());

            // ── 表格（点开 8×8 网格选择器）──────────────────
            {
                let editor = editor.clone();
                entries.push(OverflowEntry::new("table", "表格", |e, _w, cx| {
                    // 阅读模式下不给开：表格是「插入」动作，读者不该
                    // 能改文档（与按钮同一个守卫）。
                    if !e.is_editable() {
                        return;
                    }
                    e.table_grid_open = !e.table_grid_open;
                    cx.notify();
                }));
                items.push(
                    icon_button("fmt-table", "table", "插入表格 · Ctrl+T", muted, 24.0, theme)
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
                        })
                        .into_any_element(),
                );
            }

            // ── 省略号（用户定的铁律：**收起态永远一行**）─────────
            //
            // 伸缩两档制：先压空隔（常规装不下 → 间距 2px→0px 再算一次），
            // 压完了还装不下（左右两组快碰上）才把放不下的按钮收进
            // 省略号的**弹层菜单**。不换行也不展开顶栏。
            let total = items.len();
            let (visible_n, tight, overflow) = if total <= cap_normal {
                (total, false, false)
            } else if total <= cap_tight {
                (total, true, false)
            } else {
                // 省略号占一坑
                (cap_tight.saturating_sub(1).max(1).min(total), true, true)
            };
            if overflow {
                items.truncate(visible_n);
                let overflow_btn = self.render_overflow_button(cx);
                items.push(overflow_btn);
            }
            // 被收起的条目交给弹层（弹层在顶层渲染，拿不到构建现场的
            // 闭包，走"寄存"通道）；放得下就不留弹层，开着的状态顺手关。
            self.overflow_menu = entries.split_off(visible_n);
            if !overflow && self.overflow_menu_open {
                self.overflow_menu_open = false;
            }
            // 单行渲染：行**固定 34 高**（`FORMAT_BAR_H`），间距按当前
            // 档位（常规 2px / 压紧 0px）。
            let mid_rows = vec![row_box(if tight { 0.0 } else { 2.0 })
                .children(items)
                .into_any_element()];
            bar = bar.child(
                div()
                    .id("format-bar-mid")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    // 中组**靠左排**：按钮紧跟左组，空档留在右端、随窗口
                    // 缩小自然减小 —— 不做居中（用户澄清：缩放时空档变小
                    // 即可，中心对齐反而让按钮位置漂）。
                    .gap(px(2.0))
                    .overflow_hidden()
                    .children(mid_rows),
            );
        } else {
            // 中组空缺：一条弹性的空档把右组推到最右。
            bar = bar.child(div().flex_1());
        }

        // ── 右组：四种视图模式 + 字数 ──────────────────────
        //
        // 「怎么看内容」的分区。四个模式**各一个按钮**并排（当前模式
        // 提亮），不再是一个按钮循环切换 —— 用户报「间隔非常大」：
        // 单按钮加弹性空档在宽窗口下右端一片空白，四个并排后右组
        // 充实、一眼可点。字数放最右（窄窗口 overflow 先裁它）。

        // 字数统计：后台去抖算出来的缓存值，第二栏只读不卡顿；有小选区时
        // 换成同步算出的「已选 N 字」。点击弹出统计卡。放在四视图按钮左侧
        // —— 四个视图按钮贴右缘。
        let mut right = row_box(2.0).child(sep());
        right = right.child({
            let fonts = self.fonts.clone();
            tooltip(div()
                .id("antheia-word-stats")
                .relative()
                .flex_shrink_0()
                .px(px(10.0))
                .cursor(gpui::CursorStyle::PointingHand)
                .text_color(hsla(theme.text_faint))
                .text_size(px(11.5))
                .font_family(fonts.body.family.clone()), "文档统计", theme)
                .on_click({
                    let editor = editor.clone();
                    move |ev: &gpui::ClickEvent, _, cx| {
                        let at = ev.position();
                        editor.update(cx, |e, cx| e.toggle_stats_card(at, cx));
                    }
                })
                .children(self.stats_label())
        });
        let modes = [
            (ViewMode::Edit, "编辑视图 · Ctrl+1"),
            (ViewMode::Source, "源码视图 · Ctrl+2"),
            (ViewMode::Split, "分栏视图 · Ctrl+3"),
            (ViewMode::Read, "阅读视图 · Ctrl+4"),
        ];
        for (index, (mode, tip)) in modes.into_iter().enumerate() {
            let active = self.view_mode == mode;
            let ed = editor.clone();
            let key = SharedString::from(format!("bar-view-{index}"));
            let color = hsla(if active { theme.accent } else { theme.text_muted });
            right = right.child(
                icon_button(key, mode.icon(), tip, color, 24.0, theme)
                    .when(active, |button| button.bg(hover))
                    .on_click(move |_, _window, cx| {
                        ed.update(cx, |e, cx| e.set_view(mode, cx));
                    })
                    .into_any_element(),
            );
        }
        bar = bar.child(right);
        bar
    }

    /// 格式栏左组（撤销 / 重做 / 查找 + 分隔线）与右组（分隔线 + 字数 +
    /// 四个视图按钮）的**实际宽度**，供中组算容量。
    ///
    /// 与渲染同一组常量：按钮 24、组内间距 2、分隔线 1 + 左右 6、外层
    /// 组间距 2。字数标签宽度按字符估算（CJK 一个字号宽、其余 0.56 字号），
    /// 误差在一两个像素 —— 中组按 24/26 的坑宽取整，估算偏差吸收得掉。
    pub(crate) fn side_groups_width(&self) -> f32 {
        const BTN: f32 = 24.0;
        const GAP: f32 = 2.0;
        const SEP: f32 = 13.0;
        const OUTER_GAP: f32 = 2.0;
        // 左组：3 按钮 + 2 内间距 + 尾随（间距 + 分隔线）
        let left = 3.0 * BTN + 3.0 * GAP + SEP;
        // 右组：分隔线 + 字数（左右各 10 内边距）+ 4 个视图按钮 + 内间距
        let stats_w = self
            .stats_label()
            .map(|label| {
                let size = 11.5f32;
                let w: f32 = label
                    .chars()
                    .map(|c| if (c as u32) >= 0x2E80 { size } else { size * 0.56 })
                    .sum();
                w + 20.0
            })
            .unwrap_or(0.0);
        let right = SEP + stats_w + 4.0 * BTN + 5.0 * GAP;
        left + right + 2.0 * OUTER_GAP
    }
}
