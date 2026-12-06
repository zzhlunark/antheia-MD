//! 正文区：拖放 / 鼠标 / 剪贴板事件，分栏或 DocView 内容与占位。

use super::*;

impl Editor {
    /// 正文区的拖放、鼠标与剪贴板 action。
    pub(crate) fn with_content_handlers(&mut self, d: gpui::Stateful<gpui::Div>, _window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let editor = cx.entity();
        let view_mode = self.view_mode;
        d
            .on_drop::<ExternalPaths>({
                let editor = editor.clone();
                move |paths, _window, cx| {
                    editor.update(cx, |e, cx| {
                        if e.view_mode != ViewMode::Split {
                            e.insert_dropped_files(paths, cx);
                        }
                    });
                }
            })
            .on_mouse_down(MouseButton::Left, {
                let editor = editor.clone();
                move |ev: &MouseDownEvent, window, cx| {
                    if view_mode == ViewMode::Split {
                        window.blur();
                        if opens_links(&ev.modifiers) {
                            editor.update(cx, |e, cx| e.open_link_at_point(ev.position, cx));
                        }
                        return;
                    }
                    // 点在右侧滚动条上时**什么都不做**，
                    // 事件原样放行给滚动条自己。
                    //
                    // gpui 的滚动条是 `overflow_y_scroll`
                    // 容器的内部子元素，拖动由 gpui 处理；
                    // 但事件先冒泡到内容区这个处理器，一旦
                    // 这里调 `handle_click` 把光标挪走、
                    // 又把事件吃掉，滚动条就再也拿不到拖拽
                    // —— 这就是「没法按住滚动条拖动」。
                    if editor.read(cx).is_on_scrollbar(ev.position) {
                        return;
                    }
                    // 裁剪模式优先于一切点击：框/把手/取消
                    // 都在这里分派（F-07）。
                    if editor.read(cx).image_crop.is_some() {
                        let consumed = editor.update(cx, |e, cx| {
                            e.image_crop_mouse_down(ev.position, cx)
                        });
                        if consumed {
                            return;
                        }
                    }
                    // 图片拖拽手柄优先于普通点击：
                    // 命中手柄时不能同时把光标挪走
                    if let Some(bi) = editor.read(cx).image_handle_hit(ev.position)
                    {
                        editor.update(cx, |e, cx| {
                            e.begin_image_resize(bi, ev.position, cx);
                        });
                        return;
                    }
                    // 勾选框**不**在这里单独处理：它曾经是
                    // 一份独立实现（`toggle_task`，按块整段
                    // 重写），而那份没有保存/恢复选区，点一下
                    // 光标就跳到行尾。现在统一由 `handle_click`
                    // 里的 `toggle_task_at` 负责，那里改完会把
                    // 光标放回原处。
                    editor.update(cx, |e, cx| {
                        window.activate_window();
                        e.focus.focus(window);
                        e.link_hover = None;
                        // 点回正文 = 放弃链接编辑（BACKLOG B4）。
                        // 早先只有 Esc 和提交会关浮层，点正文
                        // 之后浮层还挂着、继续吞后面的按键。
                        if e.link_popup.is_some() {
                            e.close_link_popup(cx);
                        }
                        if e.begin_table_resize(ev.position) {
                            cx.notify();
                            return;
                        }
                        // Alt / Ctrl+点击 = 打开链接（BACKLOG S1）。
                        // Alt 是本应用的主约定（悬停提示写的就是它），
                        // Ctrl 照顾 Typora 用户的习惯。早先只认 Ctrl，
                        // Alt+点击走成普通定位 —— 「Alt+点击没反应」。
                        //
                        // 放在 `handle_click` **之前**并提前 return：
                        // 打开链接不该顺带把光标挪过去、也不该进入
                        // 拖选状态 —— 用户要的是「打开」，不是「定位」。
                        //
                        // 这里判 modifiers 而不是给 `handle_click`
                        // 加参数：那个签名被五处测试直接调用，加一个
                        // 只有 UI 层关心的布尔值会逼着测试跟着改。
                        if opens_links(&ev.modifiers)
                            && ev.click_count == 1
                            && e.open_link_at_point(ev.position, cx)
                        {
                            cx.stop_propagation();
                            return;
                        }
                        e.handle_click(
                            ev.position,
                            ev.modifiers.shift,
                            ev.click_count,
                            cx,
                        );
                    });
                }
            })
            // 右键：在表格上弹出表格菜单（光标先落进那一格），
            // 其余地方弹出正文菜单（剪切 / 复制 / 粘贴 / 全选）。
            .on_mouse_down(MouseButton::Right, {
                let editor = editor.clone();
                move |ev: &MouseDownEvent, window, cx| {
                    if view_mode == ViewMode::Split {
                        return;
                    }
                    editor.update(cx, |e, cx| {
                        if !e.open_table_menu_at_point(ev.position, window, cx) {
                            e.focus.focus(window);
                            e.open_body_menu(ev.position, cx);
                        }
                    });
                    cx.stop_propagation();
                }
            })
            // ── 中键拖动滚动 ────────────────────
            //
            // 中键按下时记下「鼠标 y + 当前滚动偏移」，之后
            // 鼠标移动多少，内容就反向移动多少 —— 像抓住纸张
            // 拖，而不是像拖动滚动条。
            //
            // 不用 gpui 的 `on_drag`：项目里所有拖动手势都是
            // 「down 记起点 → move 更新 → up 收尾」这一套，沿用
            // 同一套光标状态只有一条路径。
            .on_mouse_down(MouseButton::Middle, {
                let editor = editor.clone();
                move |ev: &MouseDownEvent, _window, cx| {
                    editor.update(cx, |e, cx| {
                        // 平滑滚动已删除（2026-10-30），
                        // 这里不再需要取消动画。
                        e.pan_drag = Some((
                            f32::from(ev.position.y),
                            f32::from(e.scroll.offset().y),
                        ));
                        cx.notify();
                    });
                }
            })
            .on_mouse_up(MouseButton::Middle, {
                let editor = editor.clone();
                move |_: &MouseUpEvent, _window, cx| {
                    editor.update(cx, |e, cx| {
                        if e.pan_drag.take().is_some() {
                            cx.notify();
                        }
                    });
                }
            })
            .on_mouse_move({
                let editor = editor.clone();
                move |ev: &MouseMoveEvent, _window, cx| {
                    editor.update(cx, |e, cx| {
                        // 光标形状改由绘制期的命中条声明
                        // （`resize_strips`，见 DocView）——
                        // 这里**不许**再调 set_window_cursor_style：
                        // 它只允许在绘制期调用，事件期一调就是
                        // debug-assert panic（release 也带断言）。
                        let y = f32::from(ev.position.y);
                        if let Some((from_y, from_off)) = e.pan_drag {
                            // 中键没按住就不平移：`pan_drag`
                            // 可能因「别处松手没收到 up」残留
                            // （body 的兜底 up 会清掉它），不判
                            // 按键它会变成无按键跟滚。
                            if ev.pressed_button == Some(MouseButton::Middle) {
                                // 手势方向：**鼠标往上 → 页面向下走
                                // （看后面的内容）**，与拖动网页一样。
                                //
                                // offset 越负 = 滚得越下。鼠标往上
                                // 移动时 `y - from_y` 为负，要得到更负
                                // 的 offset，所以这里是**加**。
                                // 上一版写反了（鼠标往下才往下滚）。
                                let target = from_off + (y - from_y);
                                e.scroll.set_offset(point(
                                    e.scroll.offset().x,
                                    px(target),
                                ));
                                cx.notify();
                                return;
                            }
                        }
                        if e.table_resize.is_some() {
                            e.update_table_resize(ev.position, cx);
                        } else if e.image_crop.as_ref().is_some_and(|c| c.drag.is_some()) {
                            e.update_image_crop(ev.position, cx);
                        } else if e.image_resize.is_some() {
                            e.update_image_resize(ev.position, cx);
                        } else if e.dragging {
                            e.handle_drag(ev.position, cx);
                        } else if ev.pressed_button.is_none() {
                            e.update_table_insert_hint(ev.position, cx);
                        }
                    });
                }
            })
            .on_mouse_up(MouseButton::Left, {
                let editor = editor.clone();
                move |_: &MouseUpEvent, _window, cx| {
                    editor.update(cx, |e, cx| {
                        // 图片尺寸/裁剪拖拽收尾。放在表格之后：
                        // 两者不会同时进行，谁先结束都一样
                        e.image_resize = None;
                        if let Some(c) = e.image_crop.as_mut() {
                            c.drag = None;
                        }
                        e.end_table_resize();
                        e.handle_release();
                        cx.notify();
                    });
                }
            })
            // 复制/剪切/粘贴走 action，不在 handle_key 里手写快捷键
            .on_action(cx.listener(Self::do_copy))
            .on_action(cx.listener(Self::do_cut))
            .on_action(cx.listener(Self::do_paste))
    }

    /// 正文区的内容：分栏（源码 + 预览）或 DocView，外加欢迎页与占位提示。
    pub(crate) fn with_content_body(&mut self, d: gpui::Stateful<gpui::Div>, _window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let editor = cx.entity();
        let theme = self.theme.clone();
        let view_mode = self.view_mode;
        d
            .when(view_mode == ViewMode::Split, |d| {
                let source_pane = {
                    let rope = self.doc.rope().clone();
                    let mono = self.fonts.mono.family.clone();
                    let font = self.fonts.mono.clone();
                    let color = crate::theme_bridge::hsla(theme.text);
                    let faint = crate::theme_bridge::hsla(theme.text_faint);
                    let caret_base = crate::theme_bridge::hsla(theme.caret);
                    let caret_alpha = if self.focused { self.caret_anim.alpha } else { 0.0 };
                    let caret_color = gpui::Hsla {
                        a: caret_base.a * caret_alpha,
                        ..caret_base
                    };
                    let selection = crate::theme_bridge::hsla_alpha(theme.selection);
                    let caret = self.doc.selection().head;
                    let caret_line = rope.byte_to_line(caret);
                    let sel = self.doc.selection().range();
                    let editor = cx.entity();
                    gpui::uniform_list(
                        "antheia-split-source",
                        rope.len_lines(),
                        move |range, window, _cx| {
                            range
                                .map(|i| {
                                    let line = rope.line(i).to_string();
                                    let text = SharedString::from(line.trim_end_matches('\n').to_owned());
                                    let start = rope.line_to_byte(i);
                                    let end = start + text.len();
                                    let caret_here = i == caret_line;
                                    let intersects = sel.start < sel.end
                                        && sel.start < end
                                        && sel.end > start;
                                    // 只在需要横坐标的行上 shaping：
                                    // 等宽字体下每行 shaping 都会命中
                                    // 文本系统的缓存，但仍不该对整屏
                                    // 无关行白跑一遍。
                                    let shaped = (caret_here || intersects).then(|| {
                                        crate::editor::source_pane::shape_source_line(
                                            window,
                                            &font,
                                            text.clone(),
                                            color,
                                        )
                                    });
                                    let mut fills = Vec::new();
                                    if intersects
                                        && let Some(shaped) = &shaped
                                    {
                                        let from = sel.start.max(start) - start;
                                        let to = sel.end.min(end) - start;
                                        if to > from {
                                            let x0 = shaped.x_for_index(from);
                                            let x1 = shaped.x_for_index(to);
                                            if x1 > x0 {
                                                fills.push(
                                                    gpui::div()
                                                        .absolute()
                                                        .left(x0)
                                                        .top(px(0.0))
                                                        .w(x1 - x0)
                                                        .h(px(SOURCE_ROW_H))
                                                        .bg(selection)
                                                        .into_any_element(),
                                                );
                                            }
                                        }
                                    }
                                    let caret_x = if caret_here {
                                        let idx = caret.clamp(start, end) - start;
                                        shaped
                                            .as_ref()
                                            .map(|s| s.x_for_index(idx))
                                            .unwrap_or(px(0.0))
                                    } else {
                                        px(0.0)
                                    };
                                    gpui::div()
                                        .relative()
                                        .h(px(SOURCE_ROW_H))
                                        .flex()
                                        .items_center()
                                        .px(px(crate::editor::source_pane::SOURCE_PAD_X))
                                        .text_size(px(
                                            crate::editor::source_pane::SOURCE_FONT_SIZE,
                                        ))
                                        .font_family(mono.clone())
                                        .text_color(color)
                                        .child(
                                            gpui::div()
                                                .w(px(crate::editor::source_pane::SOURCE_GUTTER_W))
                                                .flex()
                                                .justify_end()
                                                .pr(px(10.0))
                                                .text_size(px(11.0))
                                                .text_color(faint)
                                                .child(format!("{}", i + 1)),
                                        )
                                        .child(
                                            gpui::div()
                                                .flex_1()
                                                .relative()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .children(fills)
                                                .when(
                                                    caret_here && caret_alpha > 0.01,
                                                    |d| {
                                                        d.child(
                                                            gpui::div()
                                                                .absolute()
                                                                .left(caret_x)
                                                                .top(px(3.0))
                                                                .w(px(2.0))
                                                                .h(px(SOURCE_ROW_H - 6.0))
                                                                .bg(caret_color),
                                                        )
                                                    },
                                                )
                                                .child(text),
                                        )
                                })
                                .collect()
                        },
                    )
                    .track_scroll(self.source_scroll.clone())
                    .track_focus(&self.focus)
                    // ⚠️ 处理器挂在**列表层**而不是每一行：
                    // uniform_list 的行 hitbox 在本 gpui 版本
                    // 不参与 mouse_down 命中（列表自身的
                    // hitbox 参与 —— 实测），行号由「列表顶 +
                    // 已滚距离 + 点击 y - 列表顶 y」推出。
                    // 列表顶与视口高度同源（`content_top_y`）。
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        move |ev: &gpui::MouseDownEvent, window, cx| {
                            if ev.button != gpui::MouseButton::Left {
                                return;
                            }
                            editor.update(cx, |e, cx| {
                                e.source_click(
                                    ev.position,
                                    ev.modifiers.shift,
                                    ev.click_count,
                                    window,
                                    cx,
                                );
                            });
                            // 不让事件冒泡到正文命中测试
                            cx.stop_propagation();
                        },
                    )
                    .w(gpui::relative(0.5))
                    .h_full()
                    .bg(crate::theme_bridge::hsla(theme.surface))
                    .into_any_element()
                };
                d.child(source_pane).child(
                    gpui::div()
                        .id("antheia-split-rendered")
                        .w(gpui::relative(0.5))
                        .h_full()
                        .relative()
                        .overflow_y_scroll()
                        .overflow_x_scroll()
                        .scrollbar_width(px(8.0))
                        .track_scroll(&self.scroll)
                        .child(DocView::new(editor.clone())),
                ).child(gpui::canvas(|_, _, _| (), {
                    let editor = editor.clone();
                    move |bounds, (), window, cx| {
                        let focus = editor.read(cx).focus.clone();
                        window.handle_input(
                            &focus,
                            crate::ime::element_input_handler(bounds, editor.clone()),
                            cx,
                        );
                    }
                }).absolute().left_0().top_0().w(gpui::relative(0.5)).h_full())
            })
            .when(view_mode != ViewMode::Split, |d| {
                // ⚠️ **不要把 DocView 再包一层 div。**
                //
                // 外层 `antheia-content` 自己就是滚动容器
                // （`overflow_y_scroll` + `track_scroll`）。
                // 中间插一层 `.relative().size_full()` 会遮断
                // 滚动链：gpui 算出的可滚动区域变成 0，
                // 表现为「滚轮只滑一点点就停」。这是回归事故。
                d.child(DocView::new(editor.clone()))
            })
            // 空文档时的灰色占位提示。
            //
            // 画成**独立的绝对定位层**而不是文档内容：内容会
            // 被保存进文件、也会被退格删掉；提示只能影响绘制。
            //
            // 它是 `DocView` 的**兄弟**节点，不是父节点 —— 包一层
            // 父节点会遮断滚动（见上）。
            //
            // `left` / `top` 与 `DocView` 的视口内边距用同一组
            // 常量，正好落在第一行文字的排版起点；`top` 还要减去
            // 当前滚动偏移，否则滚动时提示会浮在原处不动。
            // 无路径的空文档 → 欢迎页（打开 / 新建 / 最近文件）；
            // 有路径的空文档（新建标签还没写）→ 原灰色占位，
            // 别让欢迎页盖住一张「正在写的新纸」。
            .when(self.welcome_visible(), |d| {
                d.child(self.render_welcome(cx))
            })
            .when(self.placeholder_visible(), |d| {

                // 左边界必须用 `content_left`，不能用 `PAD_X`：
                // 正文是**居中**排的（还会计入行号栏宽度），
                // 宽窗口下两者能差一百多像素 —— 这就是「灰色
                // 提示没对齐」的原因。
                // `content_area_width` 是上面刚算好的「内容区
                // 宽度」（已扣侧栏、已按分栏折半），正是
                // DocView 排版时用的那个宽度。
                let left = crate::doc_view::content_left(
                    px(self.content_area_width),
                    &self.theme,
                ) + crate::doc_view::gutter_inset(self.show_line_numbers)
                    + self.doc_shift_x;
                d.child(
                    gpui::div()
                        .id("antheia-placeholder")
                        .absolute()
                        .left(px(left))
                        .top(px(
                            crate::doc_view::PAD_TOP
                                - f32::from(self.scroll.offset().y),
                        ))
                        // 不拦鼠标：点提示应当像点空白一样
                        // 把光标放到文档开头
                        .cursor(gpui::CursorStyle::IBeam)
                        .text_size(px(self.doc.params().body_size))
                        // 比 `text_faint` 再淡一档：它是提示
                        // 不是内容，不能让人误以为文档里有字
                        .text_color(gpui::Hsla {
                            a: 0.55,
                            ..crate::theme_bridge::hsla(theme.text_faint)
                        })
                        .child(PLACEHOLDER),
                )
            })
    }
}

// ═══════════════════════════════════════════════════════════════
//  IME
// ═══════════════════════════════════════════════════════════════
