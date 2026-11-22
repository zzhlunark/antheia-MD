//! 侧栏：大纲 / 文件 / 最近 三个 tab，以及「搜索」tab。
//!
//! ## 为什么单独一个文件
//!
//! 侧栏的四个行渲染函数（`sidebar_*_row`）都是纯布局：给定数据、返回
//! 一个 `AnyElement`，不改任何状态。它们与编辑器**没有行为上的耦合**，
//! 只共享主题和字体 —— 放在主文件的自由函数区里，纯粹是因为当初不知道
//! 往哪放。
//!
//! `uniform_list` 要求每一行等高（26px），这是本模块唯一的硬约束；
//! 改行内边距时四个函数要一起看。

use super::*;

impl Editor {
    /// 左侧栏：大纲 / 文件 / 最近。Ctrl+\` 切换。
    pub(super) fn render_sidebar(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> impl gpui::IntoElement {
        let theme = self.theme.clone();
        // 焦点在不在侧栏（BACKLOG S3）。在侧栏里时整个容器描一圈焦点环。
        let tip = crate::theme_bridge::tip_colors(&theme);
        let editor = cx.entity();
        let tab = self.sidebar_tab;
        let show_file_extensions = self.settings.show_file_extensions;

        // 内容区换成 uniform_list：只构建可见行的元素 —— 几千项大纲/文件
        // 也不再每帧全量建树。行高统一 26px（uniform_list 的前提是等高行，
        // 行内一律固定高度，不用 padding 撑）。
        let empty_fonts = self.fonts.clone();
        let empty_msg = move |text: &'static str, t: &Theme| -> gpui::AnyElement {
            gpui::div()
                .px(px(8.0))
                .py(px(10.0))
                .text_color(crate::theme_bridge::hsla(t.text_faint))
                .text_size(px(12.0))
                .font_family(empty_fonts.body.family.clone())
                .child(text)
                .into_any_element()
        };
        let body: gpui::AnyElement = match tab {
            SidebarTab::Outline => {
                if self.outline.is_empty() {
                    empty_msg("本文档没有标题", &theme)
                } else {
                    // 折叠的子标题整段隐藏；「当前这一节」由 doc_view 每帧
                    // 按视口顶部算出来，这里只负责跟随滚动。
                    let visible: Vec<usize> = (0..self.outline.len())
                        .filter(|&k| !self.outline_item_hidden(k))
                        .collect();
                    // 只有当前节离开可见区才跟随，并且只滚到最近的边缘；
                    // 每次换节都 Top 对齐会让整个大纲来回跳。
                    let target = self.active_outline.and_then(|i| self.visible_outline_row(i));
                    if let Some(p) = target
                        && self.last_outline_scroll != Some(p)
                    {
                        self.sidebar_scroll
                            .scroll_to_item(p, gpui::ScrollStrategy::Nearest);
                        self.last_outline_scroll = Some(p);
                    }
                    let outline = self.outline.clone();
                    let collapsed = self.collapsed_outline.clone();
                    let fonts = self.fonts.clone();
                    let t = theme.clone();
                    let list_editor = editor.clone();
                    let sel = self.sidebar_cursor;
                    let active = self.active_outline;
                    gpui::uniform_list(
                        "antheia-sidebar-outline",
                        visible.len(),
                        move |range, _w, _cx| {
                            range
                                .filter_map(|pos| {
                                    let k = *visible.get(pos)?;
                                    let item = outline.get(k)?;
                                    let has_children = outline
                                        .get(k + 1)
                                        .is_some_and(|next| next.level > item.level);
                                    Some(sidebar_outline_row(
                                        k,
                                        item,
                                        has_children,
                                        active == Some(k),
                                        collapsed.contains(&k),
                                        sel == Some(pos),
                                        &t,
                                        &fonts,
                                        &list_editor,
                                    ))
                                })
                                .collect()
                        },
                    )
                    .track_scroll(self.sidebar_scroll.clone())
                    .flex_1()
                    .min_h_0()
                    .into_any_element()
                }
            }
            SidebarTab::Files => {
                if self.files.is_empty() {
                    empty_msg(
                        if self.workspace_root.is_some() {
                            "这个文件夹里没有 Markdown 文件"
                        } else {
                            "同目录下没有 Markdown 文件"
                        },
                        &theme,
                    )
                } else if let Some(root) = self.workspace_root.clone() {
                    // ── 文件夹树（BACKLOG S6）──
                    //
                    // 把树**摊平**成可见行再喂给 `uniform_list`：虚拟列表
                    // 要求按等高下标取行，递归建元素树会让「只建可见行」
                    // 失效（见 `workspace` 模块注释）。
                    let rows = std::sync::Arc::new(crate::workspace::visible_rows(
                        &self.files,
                        &self.collapsed_dirs,
                    ));
                    let current = self.path.clone();
                    let sel = self.sidebar_cursor;
                    let fonts = self.fonts.clone();
                    let t = theme.clone();
                    let list_editor = editor.clone();
                    let list_root = root.clone();
                    gpui::uniform_list(
                        "antheia-sidebar-tree",
                        rows.len(),
                        move |range, _w, _cx| {
                            range
                                .filter_map(|pos| {
                                    let row = rows.get(pos)?;
                                    // 绝对路径 = 根 + 相对路径
                                    let abs = list_root.join(row.path());
                                    Some(match row {
                                        crate::workspace::FileRow::Dir {
                                            path,
                                            name,
                                            depth,
                                            collapsed,
                                        } => sidebar_dir_row(
                                            pos,
                                            path,
                                            name,
                                            *depth,
                                            *collapsed,
                                            sel == Some(pos),
                                            &t,
                                            &fonts,
                                            &list_editor,
                                        ),
                                        crate::workspace::FileRow::File { depth, .. } => {
                                            let display_name = crate::session::display_file_name(
                                                &abs,
                                                show_file_extensions,
                                            );
                                            sidebar_tree_file_row(
                                                pos,
                                                abs,
                                                &display_name,
                                                *depth,
                                                current.as_deref(),
                                                sel == Some(pos),
                                                &t,
                                                &fonts,
                                                &list_editor,
                                            )
                                        }
                                    })
                                })
                                .collect()
                        },
                    )
                    .track_scroll(self.sidebar_scroll.clone())
                    .flex_1()
                    .min_h_0()
                    .into_any_element()
                } else {
                    let files = self.files.clone();
                    let current = self.path.clone();
                    let sel = self.sidebar_cursor;
                    let fonts = self.fonts.clone();
                    let t = theme.clone();
                    let list_editor = editor.clone();
                    gpui::uniform_list(
                        "antheia-sidebar-files",
                        files.len(),
                        move |range, _w, _cx| {
                            range
                                .filter_map(|pos| {
                                    let path = files.get(pos)?.clone();
                                    Some(sidebar_file_row(
                                        pos,
                                        path,
                                        current.as_deref(),
                                        sel == Some(pos),
                                        &t,
                                        &fonts,
                                        show_file_extensions,
                                        &list_editor,
                                    ))
                                })
                                .collect()
                        },
                    )
                    .track_scroll(self.sidebar_scroll.clone())
                    .flex_1()
                    .min_h_0()
                    .into_any_element()
                }
            }
            SidebarTab::Recent => {
                if self.settings.recent.is_empty() {
                    empty_msg("暂无最近文件", &theme)
                } else {
                    let recent = self.settings.recent.clone();
                    let current = self.path.clone();
                    let sel = self.sidebar_cursor;
                    let fonts = self.fonts.clone();
                    let t = theme.clone();
                    let list_editor = editor.clone();
                    gpui::uniform_list(
                        "antheia-sidebar-recent",
                        recent.len(),
                        move |range, _w, _cx| {
                            range
                                .filter_map(|pos| {
                                    let r = recent.get(pos)?;
                                    Some(sidebar_recent_row(
                                        pos,
                                        &r.path,
                                        current.as_deref(),
                                        sel == Some(pos),
                                        &t,
                                        &fonts,
                                        show_file_extensions,
                                        &list_editor,
                                    ))
                                })
                                .collect()
                        },
                    )
                    .track_scroll(self.sidebar_scroll.clone())
                    .flex_1()
                    .min_h_0()
                    .into_any_element()
                }
            }
            SidebarTab::Search => self.render_project_search(&theme, cx),
        };

        // 工作区路径条（BACKLOG S6）：打开文件夹时显示挂的是哪个，
        // 并给一个「收起」。没有它的话，用户看到一棵树却不知道根在哪，
        // 而且没有不经命令面板就能退出的入口。
        let workspace_bar: Option<gpui::AnyElement> = self.workspace_root.as_ref().map(|root| {
            let name = root
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| root.display().to_string());
            let bar_fonts = self.fonts.clone();
            let bar_theme = theme.clone();
            let close_ed = editor.clone();
            gpui::div()
                .flex()
                .items_center()
                .gap_1()
                .px(px(8.0))
                .pt(px(6.0))
                .child(
                    gpui::div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1()
                        .overflow_hidden()
                        // 完整路径放进 tooltip 才看得到；条上只留文件夹名，
                        // 窄侧栏放不下整条路径。图标用 Lucide folder ——
                        // emoji 由系统字体决定、不跟随主题色（图标规范）。
                        .child(
                            gpui::svg()
                                .path("icons/folder.svg")
                                .size(px(12.0))
                                .flex_shrink_0()
                                .text_color(crate::theme_bridge::hsla(bar_theme.text_faint)),
                        )
                        .child(
                            gpui::div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(11.0))
                                .font_family(bar_fonts.body.family.clone())
                                .text_color(crate::theme_bridge::hsla(bar_theme.text_faint))
                                .child(name),
                        ),
                )
                .child(
                    gpui::div()
                        .id("workspace-close")
                        .cursor(gpui::CursorStyle::PointingHand)
                        .px(px(4.0))
                        .rounded_sm()
                        .text_size(px(11.0))
                        .font_family(bar_fonts.body.family.clone())
                        .text_color(crate::theme_bridge::hsla(bar_theme.text_muted))
                        .hover({
                            let hb = crate::theme_bridge::hsla_alpha(bar_theme.hover);
                            move |d| d.bg(hb)
                        })
                        .child("收起")
                        .on_click({
                            let close_ed = close_ed.clone();
                            move |_, _, cx| {
                                cx.stop_propagation();
                                close_ed.update(cx, |e, cx| e.close_workspace(cx));
                            }
                        }),
                )
                .into_any_element()
        });
        // ── 分段控件（Apple Segmented Control）──────────────
        //
        // 四段平分宽度，高亮 pill 在段间**滑动**（150ms ease-out）。
        // 滑动用 `with_animation` 的 id 语义：id 带 `sidebar_seg_seq`，
        // 切 tab 时序号 +1 → id 变 → 动画从头重放；不切 tab 时 id 不变，
        // 动画停在终点（与大纲行高亮的重放模式同源）。起点记录的是
        // 切换**前**的段下标（`sidebar_seg_from`）。
        const SEGMENTS: &[(&str, SidebarTab)] = &[
            ("大纲", SidebarTab::Outline),
            ("文件", SidebarTab::Files),
            ("最近", SidebarTab::Recent),
            ("搜索", SidebarTab::Search),
        ];
        let cur_seg = SEGMENTS
            .iter()
            .position(|(_, t)| *t == tab)
            .unwrap_or(0);
        let seg_from = self.sidebar_seg_from;
        let seg_seq = self.sidebar_seg_seq;
        // 容器左右各 mx(6)：段宽 = (侧栏宽 - 12) / 4。
        let seg_w = ((self.sidebar_w - 12.0) / SEGMENTS.len() as f32).max(24.0);
        let pill = if seg_from == cur_seg {
            // 没有切换发生：静止落在当前段（首帧直接到位，不播动画）。
            gpui::div()
                .absolute()
                .top(px(2.0))
                .left(px(seg_w * cur_seg as f32))
                .w(px(seg_w))
                .h(px(24.0))
                .rounded_sm()
                .bg(crate::theme_bridge::hsla(theme.bg))
                .border_1()
                .border_color(crate::theme_bridge::hsla(theme.border_strong))
                .into_any_element()
        } else {
            let from = seg_w * seg_from as f32;
            let to = seg_w * cur_seg as f32;
            gpui::div()
                .absolute()
                .top(px(2.0))
                .w(px(seg_w))
                .h(px(24.0))
                .rounded_sm()
                .bg(crate::theme_bridge::hsla(theme.bg))
                .border_1()
                .border_color(crate::theme_bridge::hsla(theme.border_strong))
                .with_animation(
                    ("seg-pill", seg_seq),
                    Animation::new(std::time::Duration::from_millis(150))
                        .with_easing(gpui::ease_out_quint()),
                    move |d, delta| d.left(px(from + (to - from) * delta)),
                )
                .into_any_element()
        };
        let segs = SEGMENTS.iter().enumerate().map(|(idx, (label, want))| {
            let active = idx == cur_seg;
            let old_idx = cur_seg;
            let editor = editor.clone();
            gpui::div()
                .id(SharedString::from(format!("seg-{idx}")))
                .cursor(gpui::CursorStyle::PointingHand)
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.0))
                .font_family(self.fonts.body.family.clone())
                .text_color(crate::theme_bridge::hsla(if active {
                    theme.accent
                } else {
                    theme.text_muted
                }))
                .when(!active, |d| {
                    d.hover(|d| d.text_color(crate::theme_bridge::hsla(theme.text)))
                })
                .child(*label)
                .on_click(move |_, window, cx| {
                    editor.update(cx, |e, cx| {
                        if e.sidebar_tab == *want {
                            return;
                        }
                        // 记下滑动起点 = 切换前的段，序号 +1 重放动画。
                        e.sidebar_seg_from = old_idx;
                        e.sidebar_seg_seq += 1;
                        e.sidebar_tab = *want;
                        // 记住最后停留在哪个 tab，下次启动原样展开
                        e.settings.sidebar_tab = match *want {
                            SidebarTab::Outline => "outline",
                            SidebarTab::Files => "files",
                            SidebarTab::Recent => "recent",
                            SidebarTab::Search => "search",
                        }
                        .into();
                        crate::session::save(&e.settings);
                        // 点开搜索 tab 就把焦点交给输入框 —— 这一下点击
                        // 的意图就是「我要搜东西」，还要再点一次输入框
                        // 才能打字的话，功能看起来就是坏的。
                        if *want == SidebarTab::Search {
                            let input = e.project_search.input.clone();
                            input.update(cx, |f, cx| {
                                f.focus.focus(window);
                                cx.notify();
                            });
                        }
                        cx.notify();
                    });
                })
        });
        let tabs = gpui::div()
            .relative()
            .mx(px(6.0))
            .mt(px(8.0))
            // 与下面列表之间留一截呼吸空隙（用户报「挨得太近了」）
            .mb(px(6.0))
            .h(px(28.0))
            .flex()
            .rounded_md()
            .bg(crate::theme_bridge::hsla_alpha(theme.hover))
            // pill 先挂 = 画在段文字的下面
            .child(pill)
            .children(segs);

        // 重命名栏：只在重命名时出现。Enter 确认 / Esc 取消由
        // handle_key 的全局分支处理（输入框不拦这两个键，会冒泡上来）。
        let rename_bar: Option<gpui::AnyElement> = self.rename_target.as_ref().map(|target| {
            let name = target
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let ok_ed = editor.clone();
            let cancel_ed = editor.clone();
            let field_area: gpui::AnyElement = match &self.rename_field {
                Some(f) => gpui::div().flex_1().child(f.clone()).into_any_element(),
                None => gpui::div()
                    .flex_1()
                    .text_size(px(12.0))
                    .font_family(self.fonts.body.family.clone())
                    .text_color(crate::theme_bridge::hsla(theme.text))
                    .child(name)
                    .into_any_element(),
            };
            gpui::div()
                .flex()
                .items_center()
                .gap_1()
                .px(px(8.0))
                .py(px(6.0))
                .border_b_1()
                .border_color(crate::theme_bridge::hsla(theme.border))
                .child(
                    gpui::svg()
                        .path("icons/pencil.svg")
                        .size(px(12.0))
                        .text_color(crate::theme_bridge::hsla(theme.text_faint)),
                )
                .child(field_area)
                .child(
                    crate::icons::icon_button(
                        "rename-ok",
                        "check",
                        "确认",
                        crate::theme_bridge::hsla(theme.accent),
                        crate::theme_bridge::hsla_alpha(theme.hover),
                        18.0,
                        self.tip_on("rename-ok"),
                        tip,
                        Self::tip_watcher(&editor, "rename-ok"),
                    )
                    .on_click(move |_, _, cx| {
                        ok_ed.update(cx, |e, cx| e.confirm_rename(cx));
                    }),
                )
                .child(
                    crate::icons::icon_button(
                        "rename-cancel",
                        "x",
                        "取消",
                        crate::theme_bridge::hsla(theme.text_faint),
                        crate::theme_bridge::hsla_alpha(theme.hover),
                        18.0,
                        self.tip_on("rename-cancel"),
                        tip,
                        Self::tip_watcher(&editor, "rename-cancel"),
                    )
                    .on_click(move |_, _, cx| {
                        cancel_ed.update(cx, |e, cx| e.cancel_rename(cx));
                    }),
                )
                .into_any_element()
        });

        // 侧栏 + 右边缘拖拽条，两者是 flex_row 里的兄弟节点。
        //
        // 为什么拖拽条放在侧栏**外面**而不是在侧栏内部绝对定位：
        //   * 放内部就要吃掉侧栏右侧 6px 的点击面积，大纲整行可点跳转，
        //     会误触；
        //   * 放外面它自然被 `on_mouse_down` / `on_mouse_move` 命中，
        //     不需要在 body 层算「鼠标是否在侧栏边缘」—— 那需要窗口坐标
        //     和侧栏几何，而侧栏几何布局期才有，等于引入第二套坐标。
        //
        // ⚠️ 拖拽条**必须 flex_shrink_0**：侧栏宽度是显式 `w(px(..))`，
        // 拖动条若允许收缩，在窄窗口里会被压到 0 宽，然后永远拖不动。
        //
        // 光标形状不在这里声明（gpui 的 `set_window_cursor_style` 只能在
        // 绘制期调用，事件期调用在 debug-assertions 下直接 panic ——
        // 见 `resize_strips` 的注释）。hover 期的光标改由 `cursor()` 样式
        // 声明，它是布局期的声明、没有那个限制。
        // ── 外层裁剪容器 + 内层滑动画布 ──────────────────────
        //
        // 展开/收起是滑入/滑出动画（见 `sidebar_anim` 字段注释）。gpui
        // 这个版本没有绘制期平移，滑动只能走 margin —— margin 会牵动
        // flex 兄弟的位置，直接在面板上滑会**每帧重排正文**（违反动效
        // 铁律「动效只改绘制坐标，不改文档几何」）。所以拆成三层：
        //   * 外层：定宽 = 侧栏 + 拖拽条，`overflow_hidden`。它的槽位
        //     不随动画变化，正文宽度在动画期间纹丝不动；
        //   * 内层：定宽 = 侧栏，margin 恒为 0 —— 只是一块不动的画布；
        //   * 面板：margin = 滑动偏移、opacity = 淡入淡出。真正动的只有
        //     这一层，滑出外层的部分被裁掉。
        // 拖拽条挂在外层的第二个子项上：它钉在内容边界，不跟着滑。
        // 分隔线（border_r）也从面板挪到了外层 —— 滑动时边缘线纹丝不动，
        // 面板看起来是滑进了边缘线后面（Apple 抽屉的收法）。
        let (slide_x, slide_alpha, animating) = self.sidebar_slide();
        gpui::div()
            .flex()
            .flex_row()
            .min_h_0()
            .flex_shrink_0()
            .w(px(self.sidebar_w + SIDEBAR_DRAG_W))
            .overflow_hidden()
            .border_r_1()
            .border_color(crate::theme_bridge::hsla(theme.border))
            // **整块同色底**（不只动画期间）：分隔线在外层的右缘，面板
            // 底色只画到 sidebar_w，中间那 6px 拖拽条若是透明底，
            // 面板底色和分隔线之间就露一条窗口底色的缝 —— 用户报
            // 「侧栏的背景和侧栏的边框没对齐」就是这个。
            .bg(crate::theme_bridge::hsla(theme.surface))
            .child(
                gpui::div()
                    .flex()
                    .flex_row()
                    .min_h_0()
                    .flex_shrink_0()
                    .w(px(self.sidebar_w))
                    .child(
                        gpui::div()
                            .id("antheia-sidebar")
                            .w(px(self.sidebar_w))
                            .ml(px(slide_x))
                            .opacity(slide_alpha)
                            // **不要 `h_full()`**：它是 `height: 100%`，在高度由内容决定的
                            // flex 行里会把整行一起撑高，于是里面的滚动容器拿不到视口高度，
                            // gpui 认为「没有可滚动区域」—— 表现为**侧栏一打开就滚不动**。
                            // flex 行默认 `align-items: stretch`，不给高度它自己就会填满。
                            .min_h_0()
                            .flex()
                            .flex_col()
                            // 键盘可达（BACKLOG S3）。`track_focus` 让容器能接
                            // `on_key_down`；焦点由 `toggle_sidebar` / 点击侧栏移进来。
                            .track_focus(&self.sidebar_focus)
                            // 点侧栏任何地方都把焦点拉过来（BACKLOG S3）。
                            // 不做这个的话，键盘导航只能靠 Ctrl+\ 进入，
                            // 用鼠标点过去的人会发现方向键还在动正文光标。
                            .on_mouse_down(MouseButton::Left, {
                                let focus_ed = editor.clone();
                                move |_: &MouseDownEvent, window, cx| {
                                    focus_ed.update(cx, |e, _| e.sidebar_focus.focus(window));
                                }
                            })
                            // 焦点环（border_l_2 focus_ring）按用户要求**去掉**：
                            // 侧栏有没有焦点由「能不能用方向键」体现，
                            // 不需要一条彩色竖线（用户报「莫名其妙的蓝线」）。
                            .on_key_down({
                                let key_ed = editor.clone();
                                move |ev: &gpui::KeyDownEvent, window, cx| {
                                    // 搜索框有焦点时按键属于输入框：j/k 是字母，
                                    // 不是「下一个/上一个」，别让列表导航半路截走。
                                    if key_ed
                                        .read(cx)
                                        .project_search
                                        .input
                                        .read(cx)
                                        .focus
                                        .is_focused(window)
                                    {
                                        return;
                                    }
                                    let m = ev.keystroke.modifiers;
                                    // 带 Ctrl/Alt 的组合留给全局快捷键（Ctrl+S 等）
                                    if m.control || m.platform || m.alt {
                                        return;
                                    }
                                    let key = ev.keystroke.key.as_str();
                                    let went = key_ed.update(cx, |e, cx| {
                                        e.sidebar_key(key, m.shift, window, cx)
                                    });
                                    if went {
                                        // 必须挡住：否则方向键会继续漏到正文，
                                        // 侧栏光标和正文光标一起动
                                        cx.stop_propagation();
                                    }
                                }
                            })
                            .bg(crate::theme_bridge::hsla(theme.surface))
                            .children(workspace_bar)
                            .child(tabs)
                            .children(rename_bar)
                            .child(body),
                    ),
            )
            .child({
                let drag_ed = editor.clone();
                let drag_theme = theme.clone();
                gpui::div()
                    .id("antheia-sidebar-resizer")
                    .flex_shrink_0()
                    .w(px(SIDEBAR_DRAG_W))
                    .min_h_0()
                    .cursor(gpui::CursorStyle::ResizeLeftRight)
                    // 把手只有 mouse_down 里「确实开始了」才 stop_propagation
                    // —— 见下面的注释，不开始拖的时候必须放行，否则会挡住
                    // 正文区域的点击。
                    // 只负责「开始拖」。move / up 挂在 body 上（见
                    // `render` 的注释）：指针离开这 6px 之后条本身收不到
                    // 事件，跟随必须由覆盖整个窗口的 body 兜住。
                    .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _, cx| {
                        let started =
                            drag_ed.update(cx, |e, _| e.begin_sidebar_resize(ev.position));
                        if started {
                            cx.stop_propagation();
                        }
                    })
                    // hover 时整条染成强调色：这是「这里可以拖」的唯一提示。
                    // 不做常驻色 —— 6px 的彩条会变成侧栏上一条显眼的装饰线。
                    .hover(move |d| d.bg(crate::theme_bridge::hsla(drag_theme.accent)))
            })
    }

    /// 侧栏「搜索」tab：全项目搜索的输入框 + 结果列表。
    pub(super) fn render_project_search(
        &mut self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let fonts = self.fonts.clone();
        let t = theme.clone();
        let editor = cx.entity();
        let show_file_extensions = self.settings.show_file_extensions;
        let input = self.project_search.input.clone();

        // TextField 是独立实体，默认配色是「白字黑底」。这里每帧把当前
        // 主题写进去（只写字段、不 notify：正在渲染，notify 只会换来
        // 一次多余重绘）。不写的话，浅色主题下搜索框是一块黑底。
        let want_fg = crate::theme_bridge::hsla(theme.text);
        let want_bg = crate::theme_bridge::hsla(theme.bg);
        input.update(cx, |f, _| {
            f.color = want_fg;
            f.background = want_bg;
        });

        // 输入框变化就重新搜（内部有 180ms 防抖）。
        // 每次 render 都挂一次 observe 会累积，所以只在第一次挂 ——
        // 用一个 flag 记住。挂重复的 observe 会让一次按键触发多次搜索，
        // 而搜索要读几百个文件，代价不小。
        if !self.project_search_observed {
            self.project_search_observed = true;
            cx.observe(&input, |e, _, cx| e.run_project_search(cx))
                .detach();
        }

        let header = gpui::div()
            .px(px(8.0))
            .py(px(6.0))
            .child(input);

        let body: gpui::AnyElement = {
            let st = &self.project_search;
            // 打开了文件夹时不需要「当前文档的目录」——搜索范围就是工作区。
            // 早先这里只看 `path`，于是「打开了文件夹但文档还没保存」会显示
            // 「先保存文档」，而搜索其实已经能跑 —— 用户自然觉得它没用。
            if self.path.is_none() && self.workspace_root.is_none() {
                gpui::div()
                    .px(px(10.0))
                    .py(px(8.0))
                    .text_size(px(12.0))
                    .font_family(fonts.body.family.clone())
                    .text_color(crate::theme_bridge::hsla(t.text_faint))
                    .child("打开文件夹或保存文档后才能搜索")
                    .into_any_element()
            } else if let Some(err) = st.result.error.as_ref() {
                gpui::div()
                    .px(px(10.0))
                    .py(px(8.0))
                    .text_size(px(12.0))
                    .font_family(fonts.body.family.clone())
                    .text_color(crate::theme_bridge::hsla(theme.danger))
                    .child(err.clone())
                    .into_any_element()
            } else if st.running {
                gpui::div()
                    .px(px(10.0))
                    .py(px(8.0))
                    .text_size(px(12.0))
                    .font_family(fonts.body.family.clone())
                    .text_color(crate::theme_bridge::hsla(t.text_faint))
                    .child("搜索中…")
                    .into_any_element()
            } else if st.result.hits.is_empty() {
                let msg = if st.result.scanned == 0 {
                    "所在目录没有 Markdown 文件"
                } else {
                    "没有匹配"
                };
                gpui::div()
                    .px(px(10.0))
                    .py(px(8.0))
                    .text_size(px(12.0))
                    .font_family(fonts.body.family.clone())
                    .text_color(crate::theme_bridge::hsla(t.text_faint))
                    .child(msg)
                    .into_any_element()
            } else {
                let hits = st.result.hits.clone();
                let truncated = st.result.truncated;
                let fonts2 = fonts.clone();
                let t2 = t.clone();
                let editor2 = editor.clone();
                // 结果条数封顶 500，直接建成元素列表代价可接受；
                // 但用 uniform_list 更好 —— 行高统一，滚动时只建可见行。
                let n = hits.len() + usize::from(truncated);
                gpui::uniform_list("antheia-project-hits", n, move |range, _w, _cx| {
                    range
                        .filter_map(|pos| {
                            if pos >= hits.len() {
                                return Some(
                                    gpui::div()
                                        .px(px(10.0))
                                        .py(px(3.0))
                                        .text_size(px(11.0))
                                        .font_family(fonts2.body.family.clone())
                                        .text_color(crate::theme_bridge::hsla(t2.text_faint))
                                        .child("结果过多，已截断")
                                        .into_any_element(),
                                );
                            }
                            let hit = hits.get(pos)?;
                            Some(project_hit_row(
                                hit,
                                pos,
                                &t2,
                                &fonts2,
                                show_file_extensions,
                                &editor2,
                            ))
                        })
                        .collect()
                })
                .track_scroll(self.sidebar_scroll.clone())
                .flex_1()
                .min_h_0()
                .into_any_element()
            }
        };

        gpui::div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(body)
            .into_any_element()
    }
}

/// 侧栏大纲行。等高 26px（uniform_list 的前提），缩进与折叠按钮照旧。
///
/// ## 高光为什么是「整行」而不是「文字宽度」
///
/// 用户原话：「大纲里面的高光，应该覆盖整个大纲」。之前高光就是背景色
/// 刷在这个盒子身上，但盒子**没有 `w_full()`** —— 它是
/// `uniform_list` 的行根，宽度由内容撑开（`flex` 行里的子项默认
/// `flex-shrink: 0`、宽度取 max-content），于是 `flex_1()` 的文字区
/// 拿到的是「恰好够放下标题」的宽度：标题越短，高光条越短，缩进越深
/// 高光越靠右。看起来就像高亮「跟着光标跑」，而不是「这一节被选中」。
///
/// 修法两件事，缺一不可：
///   1. 行根加 `w_full()` —— 撑满 `uniform_list` 给的宽度；
///   2. 里面那块走 `flex_1()` 的盒子自己**不再** `flex_1()` 撑文字区，
///      而是文字区用 `flex_1()` 吃掉剩余宽度 —— 这本来就在，但前提是
///      行根先有确定宽度，否则 `flex_1()` 分的是「0 剩余空间」。
///
/// ## 高光为什么是「内缩圆角 pill」（Apple 重做）
///
/// 旧版是「整行满宽底色 + 左缘 2px 竖条」：竖条必须**始终占位**
/// （不激活时画成全透明），否则高亮一移动整列标题会横抖 2px。
/// 改成左右各缩 6px 的圆角 pill 之后这个问题不存在了 —— pill 跟着
/// 行走，不贴边、不推文字；「当前节」用 accent 淡染与悬停的中性灰
/// 在色相上区分。竖条与它的占位边框一并移除。
#[allow(clippy::too_many_arguments)]
fn sidebar_outline_row(
    k: usize,
    item: &OutlineItem,
    has_children: bool,
    is_active: bool,
    is_collapsed: bool,
    // 键盘选中行（BACKLOG S3）。与 `is_active`（“当前读到哪一节”）分开：
    // 选中是“你接下来按 Enter 会去哪”，两者可以不在同一行。
    selected: bool,
    theme: &Theme,
    fonts: &Fonts,
    editor: &Entity<Editor>,
) -> gpui::AnyElement {
    let offset = item.offset;
    // 按层级缩进，最多缩 5 级，再深也只差这么点
    let indent = ((item.level as f32) - 1.0).min(5.0) * 12.0;
    let size = match item.level {
        1 => 13.0,
        2 => 12.5,
        _ => 12.0,
    };
    let collapse_editor = editor.clone();
    // 三块内容各自成变量，好让 `with_animation` 只包住「高光底色」那一层。
    //
    // 为什么要把高光和文字拆开：`with_animation` 会把元素包成一个看不到
    // 内部结构的包装类型，包进去就再也没法往里补子节点了。之前高光直接
    // 刷在行根上，行根同时是文字容器 —— 想在文字**下面**垫一层满宽底色
    // 就必须先拆。
    let gutter = if has_children {
        gpui::div()
            .id(SharedString::from(format!("outline-toggle-{offset}")))
            .w(px(14.0))
            .cursor(gpui::CursorStyle::PointingHand)
            .text_color(crate::theme_bridge::hsla(theme.text_muted))
            .child(if is_collapsed { "▸" } else { "▾" })
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                collapse_editor.update(cx, |e, cx| e.toggle_outline_collapsed(k, cx));
            })
            .into_any_element()
    } else {
        gpui::div().w(px(14.0)).child("").into_any_element()
    };
    let label: gpui::AnyElement = gpui::div()
        // 吃掉剩余宽度：这样即使标题很短，「整行」也成立（行根已经是
        // `w_full()`，这一层 `flex_1()` 守住的是**未来**它变成 flex 子项
        // 的那天 —— 去掉它，短标题的高光又会缩回文字宽）。
        .flex_1()
        // 长标题必须截断而不是把侧栏撑宽：`uniform_list` 的行宽取自列表宽，
        // 文字溢出会画出侧栏边界。`overflow_hidden` + `nowrap` 是这一行的
        // 「单行」约定（行高 26px 是 uniform_list 的前提，折行就错位）。
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(item.title.clone())
        .into_any_element();

    let mut row = gpui::div()
        .id(SharedString::from(format!("outline-{offset}")))
        .cursor(gpui::CursorStyle::PointingHand)
        // ⚠️ 高光覆盖整行的关键：行根必须撑满 `uniform_list` 给的宽度。
        // 不加它，行宽 = 内容宽（标题多长就多宽），高光自然只有文字宽。
        // 详细来龙去脉见函数头注释。
        .w_full()
        .h(px(26.0))
        .px(px(6.0))
        .pl(px(6.0 + indent))
        .relative()
        .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
        .text_color(crate::theme_bridge::hsla(if is_active {
            theme.accent
        } else if item.level <= 2 {
            theme.text
        } else {
            theme.text_muted
        }))
        .text_size(px(size))
        .font_family(fonts.body.family.clone())
        .flex()
        .items_center();
    // 选中/当前节的高光层。**绝对定位**而不是刷在行根上：
    //   * 行根上的 `.bg()` 会被 `hover()` 覆盖（hover 也是 bg，样式按
    //     「后写的赢」），当前行悬停时高光会闪一下消失；
    //   * 绝对定位层不参与 flex 布局，加不加它都不影响缩进与文字位置。
    // 左右各缩 6px 画圆角（Apple source list 的内缩选中）：
    //   * 「当前节」= accent 淡染，与悬停的中性灰在色相上区分；
    //   * 仅键盘选中 = 中性 hover 色。
    // 淡入：动画 id 带下标 —— 高亮移到别处时新的一行从头播一遍；
    // 停在原地时状态不变，播完不再请求下一帧。
    if is_active || selected {
        let tint = if is_active {
            crate::theme_bridge::rgba(theme.accent, 0.12)
        } else {
            crate::theme_bridge::hsla_alpha(theme.hover)
        };
        row = row.child(
            gpui::div()
                .absolute()
                .left(px(6.0))
                .right(px(6.0))
                .top_0()
                .bottom_0()
                .rounded_sm()
                .bg(tint)
                .with_animation(
                    ("outline-hl", k as u32),
                    Animation::new(std::time::Duration::from_millis(150))
                        .with_easing(gpui::ease_out_quint()),
                    move |d, delta| d.opacity(delta).bg(tint),
                ),
        );
    }
    row = row
        .child(gutter)
        .child(label)
        .on_click({
            let editor = editor.clone();
            move |_, _w, cx| editor.update(cx, |e, cx| e.scroll_to_outline(k, cx))
        });
    // ⚠️ **分支的两端必须类型一致**：给 `row` 加 `child(...)` 返回的还是
    // 带 `id` 的 `Stateful<Div>`，而 `into_any_element()` 返回 `AnyElement`。
    // 旧版在 if/else 两端分别收口；现在高光层只在上面一处加，直接收口。
    row.into_any_element()
}

/// 侧栏文件行：文件名 + 行内重命名 / 删除按钮。
#[allow(clippy::too_many_arguments)]
fn sidebar_file_row(
    pos: usize,
    path: PathBuf,
    current: Option<&std::path::Path>,
    selected: bool,
    theme: &Theme,
    fonts: &Fonts,
    show_file_extensions: bool,
    editor: &Entity<Editor>,
) -> gpui::AnyElement {
    let is_cur = current == Some(path.as_path());
    let label = crate::session::display_file_name(&path, show_file_extensions);
    let faint = crate::theme_bridge::hsla(theme.text_faint);
    let hover_bg = crate::theme_bridge::hsla_alpha(theme.hover);
    let danger = crate::theme_bridge::hsla(theme.danger);
    // tooltip 配色走主题 token（成套取，见 theme_bridge::tip_colors）
    let tip = crate::theme_bridge::tip_colors(&theme);
    // 行内两个操作：重命名、删除。点击要拦住，别冒泡成「打开文件」。
    let rename_ed = editor.clone();
    let rename_path = path.clone();
    let del_ed = editor.clone();
    let del_path = path.clone();
    gpui::div()
        .id(SharedString::from(format!("file-{pos}")))
        .cursor(gpui::CursorStyle::PointingHand)
        // **行占满整栏**：uniform_list 的行宽取内容宽 —— 不加它，
        // 行只有「文件名 + 按钮」那么长，右端留一段空白，按钮也
        // 贴不到右缘（用户报「每个文件应该是一行」）。
        .w_full()
        .h(px(26.0))
        .px(px(8.0))
        .rounded_sm()
        .relative()
        .flex()
        .items_center()
        .gap_1()
        .hover(|d| d.bg(hover_bg))
        // 键盘选中：用与 hover 同一档的底色（不引入新颜色，
        // 深浅主题都已校过对比度）。不再加竖条 —— 2px 边框会把
        // 文字推得横抖一下。
        .when(selected, |d| d.bg(hover_bg))
        .text_color(crate::theme_bridge::hsla(if is_cur {
            theme.accent
        } else {
            theme.text_muted
        }))
        .text_size(px(12.0))
        .font_family(fonts.body.family.clone())
        // 当前文件 = 内缩圆角 pill（Apple source list 的选中样式），
        // 绝对定位层画在文字下面，不参与布局。
        .when(is_cur, |d| {
            d.child(
                gpui::div()
                    .absolute()
                    .left(px(6.0))
                    .right(px(6.0))
                    .top_0()
                    .bottom_0()
                    .rounded_sm()
                    .bg(crate::theme_bridge::rgba(theme.accent, 0.12)),
            )
        })
        .child(gpui::div().flex_1().min_w_0().truncate().child(label.clone()))
        .child(
            // 气泡走**顶层浮层**（`icon_button_floating` + `tip_watcher_with`）：
            // 这是 `uniform_list` 里的一行，行内 `deferred` 气泡会被列表
            // 边界裁掉 —— 用户报的「侧边栏 tooltip 被截断」。
            crate::icons::icon_button_floating(
                SharedString::from(format!("file-rename-{pos}")),
                "pencil",
                faint,
                hover_bg,
                18.0,
                tip,
                Editor::tip_watcher_with(
                    editor,
                    format!("file-rename-{pos}"),
                    "重命名",
                ),
            )
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                rename_ed.update(cx, |e, cx| e.start_rename(rename_path.clone(), cx));
            }),
        )
        .child(
            crate::icons::icon_button_floating(
                SharedString::from(format!("file-del-{pos}")),
                "trash-2",
                danger,
                hover_bg,
                18.0,
                tip,
                Editor::tip_watcher_with(editor, format!("file-del-{pos}"), "删除"),
            )
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                del_ed.update(cx, |e, cx| {
                    e.delete_file_at(del_path.clone(), window, cx)
                });
            }),
        )
        .on_click({
            let editor = editor.clone();
            move |_, window, cx| {
                editor.update(cx, |e, cx| {
                    e.request_file_action(FileAction::Open(path.clone()), window, cx)
                });
            }
        })
        .into_any_element()
}

/// 树里的一个**目录**行（BACKLOG S6）：点击折叠/展开。
///
/// 缩进用 `padding_left` 而不是嵌套 div：行高必须恒为 26px
/// （`uniform_list` 的前提），而嵌套会给布局多一层自由度。
fn sidebar_dir_row(
    pos: usize,
    rel: &std::path::Path,
    name: &str,
    depth: usize,
    collapsed: bool,
    selected: bool,
    theme: &Theme,
    fonts: &Fonts,
    editor: &Entity<Editor>,
) -> gpui::AnyElement {
    let indent = 6.0 + depth as f32 * 12.0;
    let hover_bg = crate::theme_bridge::hsla_alpha(theme.hover);
    // ▶ / ▼ 用文字而不是 svg：这两个字形所有字体都有，不必再加资源
    let chevron = if collapsed { "▶" } else { "▼" };
    let toggle_ed = editor.clone();
    let rel_owned = rel.to_path_buf();
    gpui::div()
        .id(SharedString::from(format!("tree-dir-{pos}")))
        .cursor(gpui::CursorStyle::PointingHand)
        .h(px(26.0))
        .pl(px(indent))
        .pr(px(8.0))
        .flex()
        .items_center()
        .gap_1()
        .hover(move |d| d.bg(hover_bg))
        // 键盘选中：与 hover 同一档底色。竖条已去掉 —— 2px 边框会把
        // 整行文字推得横抖一下。
        .when(selected, |d| d.bg(hover_bg))
        .text_color(crate::theme_bridge::hsla(theme.text_muted))
        .text_size(px(12.0))
        .font_family(fonts.body.family.clone())
        .child(
            gpui::div()
                .text_size(px(8.0))
                .text_color(crate::theme_bridge::hsla(theme.text_faint))
                .child(chevron),
        )
        .child(gpui::div().flex_1().min_w_0().truncate().child(name.to_string()))
        .on_click(move |_, _, cx| {
            toggle_ed.update(cx, |e, cx| e.toggle_dir_collapsed(rel_owned.clone(), cx));
        })
        .into_any_element()
}

/// 树里的一个**文档**行：点击打开。与平铺的 `sidebar_file_row` 的区别是
/// 多了缩进、并且不显示重命名/删除按钮（树里这两个操作还是走右键
/// 或平铺视图 —— 一行里塞下缩进 + 两个按钮会挤散文件名）。
fn sidebar_tree_file_row(
    pos: usize,
    abs: PathBuf,
    name: &str,
    depth: usize,
    current: Option<&std::path::Path>,
    selected: bool,
    theme: &Theme,
    fonts: &Fonts,
    editor: &Entity<Editor>,
) -> gpui::AnyElement {
    let is_cur = current == Some(abs.as_path());
    let indent = 6.0 + depth as f32 * 12.0;
    let hover_bg = crate::theme_bridge::hsla_alpha(theme.hover);
    let open_ed = editor.clone();
    let open_path = abs.clone();
    gpui::div()
        .id(SharedString::from(format!("tree-file-{pos}")))
        .cursor(gpui::CursorStyle::PointingHand)
        .w_full()
        .h(px(26.0))
        .pl(px(indent))
        .pr(px(8.0))
        .relative()
        .flex()
        .items_center()
        .gap_1()
        .hover(move |d| d.bg(hover_bg))
        // 键盘选中：与 hover 同一档底色（竖条已去掉，理由同上）。
        .when(selected, |d| d.bg(hover_bg))
        .text_color(crate::theme_bridge::hsla(if is_cur {
            theme.accent
        } else {
            theme.text_muted
        }))
        .text_size(px(12.0))
        .font_family(fonts.body.family.clone())
        // 当前文件 = 内缩圆角 pill（与平铺文件行同款）。
        .when(is_cur, |d| {
            d.child(
                gpui::div()
                    .absolute()
                    .left(px(6.0))
                    .right(px(6.0))
                    .top_0()
                    .bottom_0()
                    .rounded_sm()
                    .bg(crate::theme_bridge::rgba(theme.accent, 0.12)),
            )
        })
        .child(gpui::div().flex_1().overflow_hidden().child(name.to_string()))
        .on_click(move |_, window, cx| {
            open_ed.update(cx, |e, cx| {
                e.request_file_action(FileAction::Open(open_path.clone()), window, cx)
            });
        })
        .into_any_element()
}

/// 侧栏「最近」行。数据来自 settings.recent，点击直接打开。
fn sidebar_recent_row(
    pos: usize,
    path_str: &str,
    current: Option<&std::path::Path>,
    selected: bool,
    theme: &Theme,
    fonts: &Fonts,
    show_file_extensions: bool,
    editor: &Entity<Editor>,
) -> gpui::AnyElement {
    let path = PathBuf::from(path_str);
    let is_cur = current == Some(path.as_path());
    let label = crate::session::display_file_name(&path, show_file_extensions);
    gpui::div()
        .id(SharedString::from(format!("recent-{pos}")))
        .cursor(gpui::CursorStyle::PointingHand)
        .w_full()
        .h(px(26.0))
        .px(px(8.0))
        .rounded_sm()
        .relative()
        .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
        // 键盘选中：与 hover 同一档底色（竖条已去掉，理由同上）。
        .when(selected, |d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
        .text_color(crate::theme_bridge::hsla(if is_cur {
            theme.accent
        } else {
            theme.text_muted
        }))
        .text_size(px(12.0))
        .font_family(fonts.body.family.clone())
        .flex()
        .items_center()
        // 当前文件 = 内缩圆角 pill（与文件行同款）。
        .when(is_cur, |d| {
            d.child(
                gpui::div()
                    .absolute()
                    .left(px(6.0))
                    .right(px(6.0))
                    .top_0()
                    .bottom_0()
                    .rounded_sm()
                    .bg(crate::theme_bridge::rgba(theme.accent, 0.12)),
            )
        })
        .child(gpui::div().flex_1().min_w_0().truncate().child(label))
        .on_click({
            let editor = editor.clone();
            move |_, window, cx| {
                editor.update(cx, |e, cx| {
                    e.request_file_action(FileAction::Open(path.clone()), window, cx)
                });
            }
        })
        .into_any_element()
}

/// 项目搜索的一条结果：文件名 · 行号 · 行内容（命中处高亮）。
///
/// 高亮是把这一行切成三段（前 / 命中 / 后）分别上色，而不是画一个
/// 矩形覆盖 —— 侧栏是虚拟列表，行元素在滚动时会被重建，
/// 用「画上去的矩形」需要额外的坐标追踪，而分段上色是纯声明式的。
fn project_hit_row(
    hit: &crate::project_search::FileHit,
    pos: usize,
    theme: &Theme,
    fonts: &Fonts,
    show_file_extensions: bool,
    editor: &Entity<Editor>,
) -> gpui::AnyElement {
    let name = crate::session::display_file_name(&hit.path, show_file_extensions);
    // 行内容按**字符**切开（`col` 是字符下标），多字节字符才不会被切坏
    let chars: Vec<char> = hit.line_text.chars().collect();
    let start = hit.col.start.min(chars.len());
    let end = hit.col.end.min(chars.len()).max(start);
    let before: String = chars[..start].iter().collect();
    let matched: String = chars[start..end].iter().collect();
    let after: String = chars[end..].iter().collect();

    // 行内容截断：侧栏很窄，整行塞进去会被裁掉尾部。
    // 从命中处**往前留一点上下文**再截，而不是从头截 ——
    // 否则命中在后面时，用户看到的全是无关的前文。
    const CONTEXT_BEFORE: usize = 8;
    const MAX_TAIL: usize = 40;
    let head_skip = start.saturating_sub(CONTEXT_BEFORE);
    let before_trim: String = before.chars().skip(head_skip).collect();
    let after_trim: String = after.chars().take(MAX_TAIL).collect();
    let lead = if head_skip > 0 { "…" } else { "" };
    let tail = if after.chars().count() > MAX_TAIL { "…" } else { "" };

    gpui::div()
        .id(SharedString::from(format!("projhit-{pos}")))
        .cursor(gpui::CursorStyle::PointingHand)
        .h(px(34.0))
        .px(px(8.0))
        .flex()
        .flex_col()
        .justify_center()
        .gap_0p5()
        .rounded_sm()
        .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
        .font_family(fonts.body.family.clone())
        .on_click({
            let editor = editor.clone();
            let hit = hit.clone();
            move |_, window, cx| {
                editor.update(cx, |e, cx| e.open_project_hit(&hit, window, cx));
            }
        })
        .child(
            gpui::div()
                .flex()
                .gap_1()
                .text_size(px(11.0))
                .text_color(crate::theme_bridge::hsla(theme.text_muted))
                .overflow_hidden()
                .child(gpui::div().flex_1().min_w_0().truncate().child(name))
                .child(
                    gpui::div()
                        .flex_shrink_0()
                        .text_color(crate::theme_bridge::hsla(theme.text_faint))
                        .child(format!(":{}", hit.line_no)),
                ),
        )
        .child(
            gpui::div()
                .flex()
                .text_size(px(11.5))
                .overflow_hidden()
                .whitespace_nowrap()
                .child(
                    gpui::div()
                        .text_color(crate::theme_bridge::hsla(theme.text_faint))
                        .child(format!("{lead}{before_trim}")),
                )
                .child(
                    gpui::div()
                        .text_color(crate::theme_bridge::hsla(theme.accent))
                        .child(matched),
                )
                .child(
                    gpui::div()
                        .text_color(crate::theme_bridge::hsla(theme.text_muted))
                        .child(format!("{after_trim}{tail}")),
                ),
        )
        .into_any_element()

}

// ═══════════════════════════════════════════════════════════════
//  侧栏键盘导航（BACKLOG S3）
// ═══════════════════════════════════════════════════════════════

impl Editor {
    /// 「文件」tab 的可见行数。
    ///
    /// 打开文件夹时是**树的可见行**（含目录行、不含折叠掉的），
    /// 否则就是平铺文件数。键盘下标与屏幕上看到的行必须一一对应。
    fn file_row_count(&self) -> usize {
        if self.workspace_root.is_some() {
            crate::workspace::visible_rows(&self.files, &self.collapsed_dirs).len()
        } else {
            self.files.len()
        }
    }

    /// 当前 tab 的列表项数。搜索 tab 的结果是嵌套的（文件 → 命中），
    /// 这里按「可见行」计，与 `uniform_list` 的构建逻辑保持一致。
    pub(crate) fn sidebar_item_count(&self) -> usize {
        match self.sidebar_tab {
            SidebarTab::Outline => (0..self.outline.len())
                .filter(|&k| !self.outline_item_hidden(k))
                .count(),
            SidebarTab::Files => self.file_row_count(),
            SidebarTab::Recent => self.settings.recent.len(),
            // 搜索 tab 的导航交给输入框自己（它有焦点、↑↓ 已被文本框
            // 消费），侧栏不抢。
            SidebarTab::Search => 0,
        }
    }

    /// 打开文件后把「文件 / 最近」tab 的列表滚到当前文件。
    ///
    /// 大纲 tab 有自己的跟随逻辑（活动节离开可视区才滚）；文件与最近
    /// 此前完全不动 —— 当前文件在屏幕外时用户根本找不到它。只在当前
    /// tab 就是文件/最近时才滚：用户正在看大纲，不要替他换注意力。
    pub(crate) fn scroll_sidebar_to_current(&mut self, cx: &mut Context<Self>) {
        if !self.sidebar {
            return;
        }
        let idx = match self.sidebar_tab {
            SidebarTab::Files => {
                let current = self.path.clone();
                match self.workspace_root.as_ref() {
                    // 树视图：当前文件的**可见行**下标（折叠的行不算）
                    Some(root) => {
                        let root = root.clone();
                        crate::workspace::visible_rows(&self.files, &self.collapsed_dirs)
                            .iter()
                            .position(|row| {
                                matches!(row, crate::workspace::FileRow::File { path, .. }
                                    if root.join(path) == current.clone().unwrap_or_default())
                            })
                    }
                    // 平铺视图：当前文件被排到最前（见 refresh_sidebar），通常
                    // 已经在视野里，但列表很长时还是要兜一次
                    None => self
                        .files
                        .iter()
                        .position(|p| Some(p) == current.as_ref()),
                }
            }
            SidebarTab::Recent => {
                let current = self.path.clone();
                self.settings
                    .recent
                    .iter()
                    .position(|r| Some(PathBuf::from(&r.path)) == current)
            }
            _ => None,
        };
        if let Some(i) = idx {
            self.sidebar_scroll
                .scroll_to_item(i, gpui::ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    /// 键盘移动选中行。返回 `true` 表示这次按键被侧栏消费了。
    ///
    /// `delta` 为正向下。越过两端就停在边界（不环绕）—— 环绕会让
    /// 「一直按 ↓」永远停不下来，用户找不到尽头。
    pub(crate) fn sidebar_move_cursor(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let n = self.sidebar_item_count();
        if n == 0 {
            return false;
        }
        let cur = self.sidebar_cursor.unwrap_or(0) as isize;
        let next = (cur + delta).clamp(0, n as isize - 1) as usize;
        self.sidebar_cursor = Some(next);
        self.sidebar_scroll
            // 只有 `Top`。对单列表来说它已经够用：选中行被对齐到顶部，
            // 向下走时视野里总能看到接下来的几行。
            .scroll_to_item(next, gpui::ScrollStrategy::Top);
        cx.notify();
        true
    }

    /// 执行当前选中的那一项（Enter）。
    pub(crate) fn sidebar_activate(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(pos) = self.sidebar_cursor else {
            return false;
        };
        match self.sidebar_tab {
            SidebarTab::Outline => {
                // 光标按「可见行」走，要换算回大纲数组下标
                let visible: Vec<usize> = (0..self.outline.len())
                    .filter(|&k| !self.outline_item_hidden(k))
                    .collect();
                let Some(&k) = visible.get(pos) else {
                    return false;
                };
                self.scroll_to_outline(k, cx);
            }
            SidebarTab::Files => {
                if self.workspace_root.is_some() {
                    // 树：目录行 = 折叠/展开，文件行 = 打开（BACKLOG S6）
                    let rows = crate::workspace::visible_rows(&self.files, &self.collapsed_dirs);
                    let Some(row) = rows.get(pos) else {
                        return false;
                    };
                    match row {
                        crate::workspace::FileRow::Dir { path, .. } => {
                            let rel = path.clone();
                            self.toggle_dir_collapsed(rel, cx);
                        }
                        crate::workspace::FileRow::File { path, .. } => {
                            let Some(root) = self.workspace_root.clone() else {
                                return false;
                            };
                            let abs = root.join(path);
                            self.request_file_action(FileAction::Open(abs), window, cx);
                        }
                    }
                    return true;
                }
                let Some(path) = self.files.get(pos).cloned() else {
                    return false;
                };
                self.request_file_action(FileAction::Open(path), window, cx);
            }
            SidebarTab::Recent => {
                let Some(entry) = self.settings.recent.get(pos) else {
                    return false;
                };
                let path = std::path::PathBuf::from(&entry.path);
                self.request_file_action(FileAction::Open(path), window, cx);
            }
            SidebarTab::Search => return false,
        }
        true
    }

    /// 折叠 / 展开文件夹树里的一个目录（BACKLOG S6）。
    pub(crate) fn toggle_dir_collapsed(
        &mut self,
        rel: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        if !self.collapsed_dirs.remove(&rel) {
            self.collapsed_dirs.insert(rel);
        }
        // 折叠会改变可见行数，键盘选中下标得重置，
        // 否则下一次按 Enter 会去执行一行已经不在屏幕上的内容
        self.sidebar_cursor = None;
        cx.notify();
    }

    /// 切换侧栏显示（BACKLOG S3）。
    ///
    /// 与早先两处内联的 `self.sidebar = !self.sidebar` 不同：这里还负责**把键盘焦点
    /// 送进去 / 送回来**。侧栏没有焦点时，就算看得见也按不动 ——
    /// 而“看得见但按不动”正是用户报的那个问题。
    pub fn toggle_sidebar(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let expanding = !self.sidebar;
        self.sidebar = expanding;
        // 侧栏可见性是持久化项 —— Ctrl+\、命令面板、标题栏按钮都走
        // 这里，不写盘的话快捷键切完、重启就回退（BACKLOG P3）。
        self.settings.sidebar = self.sidebar;
        crate::session::save(&self.settings);
        if self.sidebar {
            // 刚展开才需要数据
            self.refresh_sidebar();
            // 展开就把键盘焦点送进去（BACKLOG S3）。用户按下
            // Ctrl+\ 的意图就是“我要用下面那个面板”。
            self.sidebar_focus.focus(window);
        } else {
            // 收起：选中行清掉，焦点还给正文
            self.sidebar_cursor = None;
            self.focus.focus(window);
        }
        // 滑入/滑出动画（见 `sidebar_anim` 字段注释：几何只在首尾离散
        // 变化，动画期间正文零重排）。动画中再切一次 = 从当前位置重新
        // 播一段到新目标 —— 不做反向续播，叠加只会更复杂。
        self.sidebar_anim = Some((expanding, SIDEBAR_ANIM_FRAMES));
        self.ensure_sidebar_anim(cx);
        cx.notify();
    }

    /// 侧栏的按键入口。焦点在侧栏时由 `on_key_down` 调到这里。
    ///
    /// 返回 `true` 表示已消费，调用方应 `stop_propagation` ——
    /// 否则方向键会继续漏到正文，把光标也一起挪走。
    pub(crate) fn sidebar_key(
        &mut self,
        key: &str,
        shift: bool,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match key {
            "down" | "j" => self.sidebar_move_cursor(1, cx),
            "up" | "k" => self.sidebar_move_cursor(-1, cx),
            "home" => {
                self.sidebar_cursor = None;
                self.sidebar_move_cursor(1, cx)
            }
            "end" => {
                let n = self.sidebar_item_count();
                if n == 0 {
                    false
                } else {
                    self.sidebar_cursor = Some(n);
                    self.sidebar_move_cursor(-1, cx)
                }
            }
            "enter" => self.sidebar_activate(window, cx),
            // Esc：把焦点还给正文 —— 这是「我不想在侧栏里了」的统一退出口
            "escape" => {
                self.focus.focus(window);
                cx.notify();
                true
            }
            // Ctrl+\ 再按一次 = 收起侧栏（与打开时同一个键，符合直觉）
            "\\" => {
                self.toggle_sidebar(window, cx);
                true
            }
            _ => false,
        }
    }
}
