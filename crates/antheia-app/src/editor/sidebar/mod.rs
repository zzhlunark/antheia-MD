//! 大纲、文件与最近文件。虚拟列表的行高统一为 26px。

use super::*;

mod actions;
mod chrome;
mod rows;

pub(crate) use rows::*;

impl Editor {
    /// 左侧栏：大纲 / 文件 / 最近。Ctrl+\` 切换。
    pub(super) fn render_sidebar(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> impl gpui::IntoElement {
        let theme = self.theme.clone();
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
        // 折叠动效的进度（播完即 `None`，不再要帧）。
        let now = std::time::Instant::now();
        let fold_t = |at: std::time::Instant| {
            crate::motion::progress(now - at, crate::motion::FAST, crate::motion::ease_out_cubic)
        };
        let outline_fold = self
            .outline_fold
            .map(|(k, at)| (k, fold_t(at)))
            .filter(|(_, t)| *t < 1.0);
        let dir_fold = self
            .dir_fold
            .clone()
            .map(|(p, at)| (p, fold_t(at)))
            .filter(|(_, t)| *t < 1.0);
        if outline_fold.is_some() || dir_fold.is_some() {
            window.request_animation_frame();
        }
        let body: gpui::AnyElement = match tab {
            SidebarTab::Outline => {
                if self.outline.is_empty() {
                    empty_msg("没有标题", &theme)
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
                    // 刚切换那一节的子树范围 `(节, 子树尾, 进度)`。
                    let fold_span = outline_fold.and_then(|(f, t)| {
                        let level = outline.get(f)?.level;
                        let end = (f + 1..outline.len())
                            .find(|&j| outline[j].level <= level)
                            .unwrap_or(outline.len());
                        Some((f, end, t))
                    });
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
                                    let is_collapsed = collapsed.contains(&k);
                                    let mut motion = RowMotion::settled(!is_collapsed);
                                    if let Some((f, end, t)) = fold_span {
                                        if f == k {
                                            motion.turn = if is_collapsed { 1.0 - t } else { t };
                                        } else if f < k && k < end {
                                            motion.reveal = t;
                                        }
                                    }
                                    Some(sidebar_outline_row(
                                        k,
                                        item,
                                        has_children,
                                        active == Some(k),
                                        motion,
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
                    empty_msg("没有 Markdown 文件", &theme)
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
                    let rename = self.file_rename.as_ref().map(|rename| (rename.path.clone(), rename.field.clone()));
                    gpui::uniform_list(
                        "antheia-sidebar-tree",
                        rows.len(),
                        move |range, _w, _cx| {
                            range
                                .filter_map(|pos| {
                                    let row = rows.get(pos)?;
                                    // 绝对路径 = 根 + 相对路径
                                    let abs = list_root.join(row.path());
                                    let folded = matches!(
                                        row,
                                        crate::workspace::FileRow::Dir { collapsed: true, .. }
                                    );
                                    let mut motion = RowMotion::settled(!folded);
                                    if let Some((dir, t)) = &dir_fold {
                                        if row.path() == dir.as_path() {
                                            motion.turn = if folded { 1.0 - t } else { *t };
                                        } else if row.path().starts_with(dir) {
                                            motion.reveal = *t;
                                        }
                                    }
                                    Some(match row {
                                        crate::workspace::FileRow::Dir {
                                            path,
                                            name,
                                            depth,
                                            collapsed,
                                        } => sidebar_dir_row(
                                            pos,
                                            path,
                                            &abs,
                                            name,
                                            *depth,
                                            *collapsed,
                                            motion,
                                            sel == Some(pos),
                                            &t,
                                            &fonts,
                                            &list_editor,
                                        ),
                                        crate::workspace::FileRow::File { depth, .. } => {
                                            sidebar_file_row(
                                                pos,
                                                abs,
                                                *depth,
                                                motion.reveal,
                                                current.as_deref(),
                                                sel == Some(pos),
                                                &t,
                                                &fonts,
                                                show_file_extensions,
                                                rename.as_ref(),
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
                    let rename = self.file_rename.as_ref().map(|rename| (rename.path.clone(), rename.field.clone()));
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
                                        0,
                                        1.0,
                                        current.as_deref(),
                                        sel == Some(pos),
                                        &t,
                                        &fonts,
                                        show_file_extensions,
                                        rename.as_ref(),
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
                    empty_msg("没有最近文件", &theme)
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
        };

        // 工作区路径条（BACKLOG S6）：打开文件夹时显示挂的是哪个，
        // 并给一个「收起」。没有它的话，用户看到一棵树却不知道根在哪，
        // 而且没有不经命令面板就能退出的入口。
        let workspace_bar = self.sidebar_workspace_bar(cx);
        let tabs = self.sidebar_tabs(window, cx);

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
        // ── 定宽裁剪框 + 整块滑动的抽屉 ──────────────────────
        //
        // 展开/收起是滑入/滑出动画（见 `sidebar_reveal` 字段注释）。gpui
        // 这个版本没有绘制期平移，滑动只能走 margin —— margin 会牵动
        // flex 兄弟的位置，所以抽屉放在一个定宽（侧栏 + 拖拽条）、
        // `overflow_hidden` 的裁剪框里：框的宽度不随动画变，抽屉
        // （底色 + 分隔线 + 面板 + 拖拽条）整块按 margin 滑，滑出框的
        // 部分被裁掉。收起播完时框里已经空了，布局提交拿掉这个槽位时
        // 屏幕上没有任何东西突然消失；正文的位置由 `doc_shift_x` 接住。
        // 面板内容另做淡入淡出，抽屉底色保持不透明（不透出下面的正文）。
        let (slide_x, slide_alpha) = self.sidebar_slide();
        let drawer = gpui::div()
            .flex()
            .flex_row()
            .min_h_0()
            .flex_shrink_0()
            .w(px(self.sidebar_w + SIDEBAR_DRAG_W))
            .ml(px(slide_x))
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
                                    if !key_ed.read(cx).sidebar_focus.is_focused(window) {
                                        return;
                                    }
                                    let m = ev.keystroke.modifiers;
                                    // 带 Ctrl/Alt 的组合留给全局快捷键（Ctrl+S 等）
                                    if m.control || m.platform || m.alt {
                                        return;
                                    }
                                    let key = ev.keystroke.key.as_str();
                                    let went = key_ed.update(cx, |e, cx| e.sidebar_key(key, window, cx));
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
            });
        gpui::div()
            .flex()
            .flex_row()
            .min_h_0()
            .flex_shrink_0()
            .w(px(self.sidebar_w + SIDEBAR_DRAG_W))
            .overflow_hidden()
            .child(drawer)
    }

}
