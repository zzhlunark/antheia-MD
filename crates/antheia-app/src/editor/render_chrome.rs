//! 根节点外壳：兜底事件处理与外部修改横幅。

use super::*;

impl Editor {
    /// 根节点的兜底事件：拖拽收尾、中键平移、悬停、按键与缩放滚轮。
    pub(crate) fn with_root_handlers(&mut self, d: gpui::Div, _window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        d
            // 侧栏拖拽与滚动条滑块的**兜底收尾**。
            //
            // 拖拽条只有 6px 宽、滑块更窄，指针一拖就离开它们了 —— 拖进
            // 正文区之后鼠标松开的事件如果只挂在拖拽条/滑块上，它们收不到
            // （gpui 的 up 只派发给光标所在元素），对应状态就一直留着：
            // `sidebar_resize` 残留会让宽度不写盘；`scrollbar_drag` 残留
            // 更糟，用户报过「滚动条没按住也能拖」。挂在 body 上（事件冒泡
            // 到最外层）保证无论在哪松手都能收尾。
            //
            // 这只是**兜底**：真正的收尾仍由拖拽条/滑块自己的 on_mouse_up
            // 负责，两处都用 `take()`，天然幂等。
            .on_mouse_up(MouseButton::Left, cx.listener(|e, _, _, cx| {
                e.end_sidebar_resize();
                e.source_selecting = false;
                if e.scrollbar_drag.take().is_some() {
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Middle, cx.listener(|e, _, _, cx| {
                if e.pan_drag.take().is_some() {
                    cx.notify();
                }
            }))
            // 滚动条拖动的**跟随**挂在 body 上，而不是滑块上。
            //
            // `on_mouse_move` 只派发给光标悬停着的元素（`hitbox.is_hovered`，
            // 按**上一帧**的几何判定）。长文档里滑块只有 28px（`MIN_THUMB_H`
            // 下限），快速拖动时鼠标一帧就能滑出它上一次渲染的位置 ——
            // 滑块收不到 move 就不动，光标还在它外面，之后永远收不到，
            // 表现就是用户报的「范围一大，拖到一半停住然后卡住」。
            // body 覆盖整个窗口，拖动中光标逃不出去；没在拖拽时第一个
            // 判断就返回，零开销。几何在事件当下现算（滑块位置每帧都在变，
            // 事件回调里不能信任何捕获的旧值）。
            .on_mouse_move(cx.listener(|e, ev: &gpui::MouseMoveEvent, window, cx| {
                // 侧栏拖拽同样必须挂在 body 上：拖拽条只有 6px 宽，
                // 指针一旦甩出去（幅度大、速度快），条本身再也收不到
                // move —— 表现就是「只有鼠标贴着边缘时才拖得动」。
                if e.in_sidebar_resize() {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        e.update_sidebar_resize(ev.position, cx);
                    } else {
                        e.end_sidebar_resize();
                        cx.notify();
                    }
                    return;
                }
                // 分栏左栏拖选：同一理由挂在 body 上，指针甩到右栏也继续选。
                if e.source_selecting {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        e.source_drag_update(ev.position, window, cx);
                    } else {
                        e.source_selecting = false;
                    }
                    return;
                }
                if ev.pressed_button.is_none() {
                    e.update_link_hover(ev.position, cx);
                }
                let Some(grab) = e.scrollbar_drag else {
                    return;
                };
                // 残留状态不拖（没按住左键），见上面 up 兜底的注释。
                if ev.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                let viewport_h = e.viewport_height;
                let content_h = e.doc.total_height();
                let Some(m) = crate::scrollbar::scrollbar_metrics(
                    viewport_h,
                    content_h,
                    -f32::from(e.scroll.offset().y),
                    viewport_h,
                ) else {
                    return;
                };
                let in_track = f32::from(ev.position.y) - e.scrollbar_origin_y();
                let want = crate::scrollbar::scroll_for_thumb_top(
                    viewport_h,
                    content_h,
                    (in_track - grab).max(0.0),
                    m.track_h,
                );
                e.scroll.set_offset(point(e.scroll.offset().x, px(-want)));
                cx.notify();
            }))
            .on_key_down(cx.listener(|e, ev, window, cx| {
                e.handle_key(ev, window, cx);
            }))
            // Ctrl + 滚轮缩放。
            //
            // 放在最外层的 body 上而不是编辑区上：滚轮事件从子往父冒泡，
            // 编辑区自己会先处理纵向滚动，所以必须**先**在 body 截住
            // Ctrl 态这一种情况，其余情况原样放行给下层。
            //
            // cx.stop_propagation() 只在真的缩放时调用 —— 不按 Ctrl 的
            // 普通滚轮必须继续冒泡，否则整个页面滚不动。
            .on_scroll_wheel(cx.listener(|e, ev: &gpui::ScrollWheelEvent, _window, cx| {
                // ── 宽表横向滚动 ──
                // Shift+滚轮（Windows 的水平滚轮语义）或触控板横扫
                //（delta.x）：悬停的表格若溢出，横向滚动归它，页面不动。
                // 纯纵向滚轮原样放行 —— 表格不抢页面滚动。
                let (dx_raw, dy) = match ev.delta {
                    gpui::ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
                    gpui::ScrollDelta::Lines(l) => (l.x * 24.0, l.y * 24.0),
                };
                let mut dx = dx_raw;
                if ev.modifiers.shift {
                    dx += dy;
                }
                if dx != 0.0
                    && let Some((id, new_scroll)) = e.table_scroll_target(ev.position, dx)
                {
                    e.table_scroll_x.insert(id, new_scroll);
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                if !(ev.modifiers.control || ev.modifiers.platform) {
                    return; // 普通滚动：放行
                }
                // Pixels 是像素增量；Lines 是「行」增量，按一行约 24px 折算
                let dy = match ev.delta {
                    gpui::ScrollDelta::Pixels(p) => f32::from(p.y),
                    gpui::ScrollDelta::Lines(p) => p.y * 24.0,
                };
                if dy == 0.0 {
                    return;
                }
                // 向上滚 = 放大。阶梯取 1px，一次滚轮格通常 40~120px，
                // 会连跳好几级 —— 所以对增量做压缩，避免一下从 11 冲到 26。
                let step = (dy.abs() / 60.0).clamp(0.5, 2.0);
                e.zoom(if dy > 0.0 { step } else { -step }, cx);
                cx.stop_propagation();
            }))
    }

    /// 外部修改横幅：「重新加载」与「保留我的版本」两个出路。
    pub(crate) fn with_external_warning(&mut self, d: gpui::Div, _window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let editor = cx.entity();
        let theme = self.theme.clone();
        d
            .when(self.external_warning, |d| {
                let editor = editor.clone();
                let path = self.path.clone();
                let editor2 = editor.clone();
                d.child(
                    gpui::div()
                        .id("antheia-external-warning")
                        .h(px(28.0))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .gap_3()
                        .bg(crate::theme_bridge::hsla(theme.callout_warning.bg))
                        .text_color(crate::theme_bridge::hsla(theme.callout_warning.fg))
                        .text_size(px(12.0))
                        // 必须给两个**明确的出路**。早先只有「重新加载」一个
                        // 点击目标，用户想保住自己的版本时无路可走 ——
                        // 而 `save()` 又会中止（见 A2 的写前比对），于是
                        // 文档变成「存不下去也回不去」。
                        .child("文件已被外部修改。")
                        // F-06：有 base 快照时提供三路合并 —— 本地与外部
                        // 改了不同段落时，两条老路（整份重载 / 整份覆盖）
                        // 都会丢一边的工作。
                        .when(self.external_base.is_some(), {
                            let ed = editor.clone();
                            move |d| {
                                d.child(
                                    gpui::div()
                                        .id("ext-merge")
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .hover(|d| {
                                            d.bg(crate::theme_bridge::hsla_alpha(
                                                theme.hover,
                                            ))
                                        })
                                        .child("尝试合并")
                                        .on_click(move |_, _, cx| {
                                            ed.update(cx, |e, cx| {
                                                e.try_merge_external(cx)
                                            });
                                        }),
                                )
                            }
                        })
                        .child(
                            gpui::div()
                                .id("ext-reload")
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded_sm()
                                .cursor_pointer()
                                .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                                .child("重新加载")
                                .on_click(move |_, window, cx| {
                                    if let Some(path) = path.clone() {
                                        editor.update(cx, |e, cx| {
                                            e.external_warning = false;
                                            e.request_file_action(
                                                FileAction::Open(path),
                                                window,
                                                cx,
                                            );
                                        });
                                    }
                                }),
                        )
                        .child(
                            gpui::div()
                                .id("ext-overwrite")
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded_sm()
                                .cursor_pointer()
                                .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                                .child("用当前内容覆盖")
                                .on_click(move |_, window, cx| {
                                    editor2.update(cx, |e, cx| {
                                        e.external_warning = false;
                                        // 把基准对齐到盘上的当前 mtime，
                                        // 让 `save()` 的写前比对通过。
                                        e.external_stamp = e
                                            .path
                                            .as_ref()
                                            .and_then(|p| {
                                                std::fs::metadata(p)
                                                    .and_then(|m| m.modified())
                                                    .ok()
                                            });
                                        e.save(cx);
                                        let _ = window;
                                    });
                                }),
                        ),
                )
            })
    }
}
