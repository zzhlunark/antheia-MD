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
use std::rc::Rc;

use crate::editor::{Editor, ViewMode};
use crate::theme_bridge::{hsla, hsla_alpha};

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

    /// 中组的行数。**永远是 1**（用户定的铁律）：窗口再小，放不下的
    /// 按钮都收进省略号的**弹层菜单**，不换行 —— 早先"点开成多行"的
    /// 方案被否了：顶栏本来就只该有一行，展开就是把臃肿摆回来。
    pub(crate) fn format_bar_row_count(&self) -> usize {
        1
    }

    pub fn render_format_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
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

        // ── 左组：撤销 / 重做 / 查找 ─────────────────────
        //
        // 编辑与更改类的常驻工具。tooltip 走**顶层浮层**
        // （`icon_button_floating` + `tip_watcher_with`）：工具栏
        // `overflow_hidden` 会把行内 `deferred` 气泡裁掉 —— 与侧栏、
        // 表格按钮是同一个原因、同一个修法。
        //
        // 整组包在 34 高的行盒里：与中组行、右组共用同一条水平线。
        let tip = crate::theme_bridge::tip_colors(theme);
        bar = bar.child(
            row_box(2.0)
                .child({
                    let ed = editor.clone();
                    crate::icons::icon_button_floating(
                        "bar-undo",
                        "undo-2",
                        muted,
                        hover,
                        24.0,
                        tip,
                        Self::tip_watcher_with(&editor, "bar-undo", "撤销（Ctrl+Z）"),
                    )
                    .on_click(move |_, _, cx| ed.update(cx, |e, cx| e.undo(cx)))
                })
                .child({
                    let ed = editor.clone();
                    crate::icons::icon_button_floating(
                        "bar-redo",
                        "redo-2",
                        muted,
                        hover,
                        24.0,
                        tip,
                        Self::tip_watcher_with(&editor, "bar-redo", "重做（Ctrl+Shift+Z）"),
                    )
                    .on_click(move |_, _, cx| ed.update(cx, |e, cx| e.redo(cx)))
                })
                .child({
                    let ed = editor.clone();
                    crate::icons::icon_button_floating(
                        "bar-find",
                        "search",
                        muted,
                        hover,
                        24.0,
                        tip,
                        Self::tip_watcher_with(&editor, "bar-find", "查找 / 替换（Ctrl+F）"),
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
                Btn { id: "fmt-bold", icon: "bold", tip: "加粗", mark: "**", line: false },
                Btn { id: "fmt-italic", icon: "italic", tip: "斜体", mark: "*", line: false },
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
                let key = SharedString::from(b.id);
                let (mark, line) = (b.mark, b.line);
                entries.push(OverflowEntry::new(b.icon, b.tip, move |e, _w, cx| {
                    if line {
                        e.set_line_prefix(mark, cx);
                    } else {
                        e.toggle_inline_marker(mark, cx);
                    }
                }));
                items.push(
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
                        })
                        .into_any_element(),
                );
            }

            // 表格工具**不再并入本栏**（2026-11-22，STABILITY R6）：并入时光标
            // 一进表格中组就多出 15 个按钮，窄窗口下格式按钮被挤进省略号，
            // 整排按钮位置跳动。现在改为贴在表格上沿的浮动条
            // （`render_table_float`，顶层覆盖层，不占文档高度）。
            // 裁剪入口早先在这里**重复**加了第二次（与上面那份完全相同），
            // 光标进图片块时会出现两个裁剪按钮 —— 一并删掉。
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

        // 字数统计：后台去抖算出来的缓存值，第二栏只读不卡顿。
        // 悬停给出「字 / 词」的口径（`WORD_STATS_TIP`），点击弹出统计明细。
        // 放在四视图按钮**左侧** —— 四个视图按钮贴右缘
        // （用户报「四个视图没有对齐右边边缘」）。
        //
        // 右组整组包进 34 高的行盒、开头加一道分隔线：与左组的
        // 「组前分隔线」对称（用户报「左右图标对齐格式不一样」）。
        let mut right = row_box(2.0).child(sep());
        right = right.child({
            let fonts = self.fonts.clone();
            div()
                .id("antheia-word-stats")
                .relative()
                .flex_shrink_0()
                .px(px(10.0))
                .cursor(gpui::CursorStyle::PointingHand)
                .text_color(hsla(theme.text_faint))
                .text_size(px(11.5))
                .font_family(fonts.body.family.clone())
                .on_hover(Self::tip_watcher_with(
                    &editor,
                    "antheia-word-stats",
                    crate::editor::WORD_STATS_TIP,
                ))
                .on_click({
                    let editor = editor.clone();
                    move |_, _, cx| {
                        editor.update(cx, |e, cx| {
                            e.show_stats = !e.show_stats;
                            cx.notify();
                        });
                    }
                })
                .children(self.word_stats.as_ref().map(|s| s.label()))
        });
        let modes = [
            (ViewMode::Edit, "编辑视图（Ctrl+1）"),
            (ViewMode::Source, "源码视图（Ctrl+2）"),
            (ViewMode::Split, "分栏视图（Ctrl+4）"),
            (ViewMode::Read, "阅读视图（Ctrl+3）"),
        ];
        for (k, (mode, tip)) in modes.iter().enumerate() {
            // 解引用成值：move 闭包捕获引用会借住 modes，活不过循环
            let mode = *mode;
            let tip = *tip;
            let active = self.view_mode == mode;
            let ed = editor.clone();
            let key = SharedString::from(format!("bar-view-{k}"));
            right = right.child(
                div()
                    .id(key.clone())
                    .cursor(gpui::CursorStyle::PointingHand)
                    .w(px(24.0))
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .when(active, |d| d.bg(hsla_alpha(theme.hover)))
                    .hover(move |d| d.bg(hover))
                    .on_hover(Self::tip_watcher_with(&editor, key, tip))
                    .child(
                        gpui::svg()
                            .path(format!("icons/{}.svg", mode.icon()))
                            .size(px(16.0))
                            .text_color(hsla(if active {
                                theme.accent
                            } else {
                                theme.text_muted
                            })),
                    )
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
            .word_stats
            .as_ref()
            .map(|s| {
                let label = s.label();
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

    /// 第二栏末尾的**省略号按钮**：点开弹出被收起按钮的**列表菜单**
    /// （顶层浮层，见 `render_overflow_menu`）。开着时用 accent 提亮，
    /// 一眼能看出「菜单开着」。
    fn render_overflow_button(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = &self.theme;
        let hover = hsla_alpha(theme.hover);
        let open = self.overflow_menu_open;
        let (tip, color) = if open {
            ("收起菜单", hsla(theme.accent))
        } else {
            ("更多工具", hsla(theme.text_muted))
        };
        div()
            .id("fmt-overflow")
            .cursor(gpui::CursorStyle::PointingHand)
            .w(px(24.0))
            .h(px(24.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .text_color(color)
            .hover(move |d| d.bg(hover))
            .when(open, |d| d.bg(hover))
            .on_hover(Self::tip_watcher_with(&cx.entity(), "fmt-overflow", tip))
            .child(
                gpui::svg()
                    .path("icons/ellipsis.svg")
                    .size(px(16.0))
                    .text_color(color),
            )
            .on_click(cx.listener(move |e, ev: &gpui::ClickEvent, _, cx| {
                // 弹层从按钮正下方展开：记下点击位置（窗口坐标）。
                // 键盘触发（Enter）没有坐标，退回原点——可达性够用。
                e.overflow_menu_pos = match ev {
                    gpui::ClickEvent::Mouse(m) => m.up.position,
                    gpui::ClickEvent::Keyboard(_) => gpui::point(px(0.0), px(0.0)),
                };
                e.overflow_menu_open = !e.overflow_menu_open;
                cx.notify();
            }))
            .into_any_element()
    }

    /// 省略号的**弹层菜单**：被收起按钮的列表（图标 + 名称）。挂在
    /// 编辑器根节点（顶层浮层，同 tooltip 的位置约定），从省略号
    /// 正下方展开。点背板或任意一项都会收起；点项先执行动作。
    pub(crate) fn render_overflow_menu(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.overflow_menu_open || self.overflow_menu.is_empty() {
            return None;
        }
        let theme = &self.theme;
        let hover = hsla_alpha(theme.hover);
        let muted = hsla(theme.text_muted);
        let border = hsla(theme.border);
        let surface = hsla(theme.surface);
        let text = hsla(theme.text);
        let pos = self.overflow_menu_pos;
        let font = self.fonts.body.family.clone();
        let rows = self.overflow_menu.iter().enumerate().map(|(i, entry)| {
            // 分隔线（action = None）：纯视觉，保留按钮组的分组视觉
            let Some(action) = entry.action.clone() else {
                return div()
                    .h(px(1.0))
                    .mx(px(6.0))
                    .my(px(3.0))
                    .bg(border)
                    .into_any_element();
            };
            div()
                .id(SharedString::from(format!("ovm-{i}")))
                .h(px(28.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(8.0))
                .rounded_sm()
                .cursor(gpui::CursorStyle::PointingHand)
                .hover(move |d| d.bg(hover))
                .on_click(cx.listener(move |e, _, window, cx| {
                    action(e, window, cx);
                    e.overflow_menu_open = false;
                    cx.notify();
                }))
                .child(
                    gpui::svg()
                        .path(format!("icons/{}.svg", entry.icon))
                        .size(px(14.0))
                        .text_color(muted),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(text)
                        .font_family(font.clone())
                        .child(entry.label.clone()),
                )
                .into_any_element()
        });
        Some(
            // 背板：盖住整窗，点空白只收菜单、不落到正文
            div()
                .absolute()
                .size_full()
                .on_mouse_down(gpui::MouseButton::Left, {
                    cx.listener(|e, _, _, cx| {
                        e.overflow_menu_open = false;
                        cx.notify();
                    })
                })
                .on_mouse_down(gpui::MouseButton::Right, {
                    cx.listener(|e, _, _, cx| {
                        e.overflow_menu_open = false;
                        cx.notify();
                    })
                })
                .child(
                    div()
                        .absolute()
                        .left(px(f32::from(pos.x) - 8.0))
                        .top(px(f32::from(pos.y) + 22.0))
                        .w(px(220.0))
                        .p(px(4.0))
                        .bg(surface)
                        .border_1()
                        .border_color(border)
                        .rounded_md()
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        // 点面板空白不落到背板（否则菜单当场关掉）
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .children(rows),
                )
                .into_any_element(),
        )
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
