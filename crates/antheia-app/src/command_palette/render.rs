//! 命令面板的渲染（`Editor::render_palette`）。

use super::*;

impl Editor {
    /// 渲染命令面板 / 文件切换器。挂在所有层之上。
    pub fn render_palette(
        &mut self,
        phase: crate::motion::Phase,
        cx: &mut Context<Self>,
    ) -> impl gpui::IntoElement {
        // 开着时切模式（Ctrl+K ↔ Ctrl+P）也重播进场：序号用面板自己的。
        let phase = match phase {
            crate::motion::Phase::Enter(_) => crate::motion::Phase::Enter(self.palette.enter_seq),
            exit => exit,
        };
        let theme = self.theme.clone();
        let editor = cx.entity();
        let query_text = self.palette.query.read(cx).text.clone();
        let mode = self.palette.mode;
        let body_font = self.fonts.body.family.clone();

        let mut list = gpui::div().flex().flex_col();
        match mode {
            PaletteMode::Commands => {
                let hits = self.palette.filtered(&query_text);
                if self.palette.selected >= hits.len() {
                    self.palette.selected = hits.len().saturating_sub(1);
                }
                let selected = self.palette.selected;
                for (pos, &ci) in hits.iter().enumerate() {
                    let cmd = &COMMANDS[ci];
                    let row_editor = editor.clone();
                    let run_editor = editor.clone();
                    let title = CommandPalette::display_title(cmd, self);
                    let is_sel = pos == selected;
                    list = list.child(
                        div()
                            .id(SharedString::from(format!("cmd-{ci}")))
                            .cursor(gpui::CursorStyle::PointingHand)
                            .h(px(ROW_H))
                            .px(px(10.0))
                            .rounded_sm()
                            .flex()
                            .items_center()
                            .gap_2()
                            .map(|d| crate::list_row::with_row_fill(d, crate::list_row::RowState::of(is_sel, false), &theme))
                            .text_color(tb::hsla(if is_sel { theme.accent } else { theme.text }))
                            .text_size(px(12.5))
                            .font_family(body_font.clone())
                            .child(gpui::svg()
                                .path(format!("icons/{}.svg", cmd.kind.icon(self.settings.dark_theme)))
                                .size(px(14.0))
                                .flex_shrink_0()
                                .text_color(tb::hsla(if is_sel { theme.accent } else { theme.text_muted })))
                            .child(div().flex_1().overflow_hidden().child(title))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(tb::hsla(theme.text_faint))
                                    .child(cmd.hint),
                            )
                            // 悬停即选中（和所有命令面板一致的手感），点击执行
                            .on_hover(move |hovered, _, cx| {
                                if *hovered {
                                    row_editor.update(cx, |e, cx| {
                                        e.palette.selected = pos;
                                        cx.notify();
                                    });
                                }
                            })
                            .on_click(move |_, window, cx| {
                                run_editor.update(cx, |e, cx| {
                                    e.run_palette_command(ci, window, cx);
                                });
                            }),
                    );
                }
                if hits.is_empty() {
                    list = list.child(
                        div()
                            .h(px(32.0))
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .text_color(tb::hsla(theme.text_faint))
                            .text_size(px(12.0))
                            .font_family(body_font.clone())
                            .child("没有匹配的命令"),
                    );
                }
            }
            PaletteMode::Files => {
                let hits = self.palette.filtered_files(self, &query_text);
                if self.palette.selected >= hits.len() {
                    self.palette.selected = hits.len().saturating_sub(1);
                }
                let selected = self.palette.selected;
                for (pos, entry) in hits.iter().enumerate() {
                    let row_editor = editor.clone();
                    let open_editor = editor.clone();
                    let path = entry.path.clone();
                    let dir_hint = entry.dir_hint.clone();
                    let is_sel = pos == selected;
                    let is_cur = self.path.as_ref() == Some(&entry.path);
                    list = list.child(
                        div()
                            .id(SharedString::from(format!("quick-{}", entry.path.display())))
                            .cursor(gpui::CursorStyle::PointingHand)
                            .h(px(ROW_H))
                            .px(px(10.0))
                            .rounded_sm()
                            .flex()
                            .items_center()
                            .gap_2()
                            .map(|d| crate::list_row::with_row_fill(d, crate::list_row::RowState::of(is_sel, false), &theme))
                            .text_color(tb::hsla(if is_sel || is_cur {

                                theme.accent
                            } else {
                                theme.text
                            }))
                            .text_size(px(12.5))
                            .font_family(body_font.clone())
                            .child(div().flex_1().min_w_0().truncate().child(entry.label.clone()))
                            .child(
                                div()
                                    .max_w(px(150.0))
                                    .min_w_0()
                                    .text_size(px(11.0))
                                    .text_color(tb::hsla(theme.text_faint))
                                    .truncate()
                                    .child(dir_hint),
                            )
                            .on_hover(move |_hovered, _, cx| {
                                row_editor.update(cx, |e, cx| {
                                    e.palette.selected = pos;
                                    cx.notify();
                                });
                            })
                            .on_click(move |_, window, cx| {
                                open_editor.update(cx, |e, cx| {
                                    e.palette.close();
                                    e.focus.focus(window);
                                    e.request_file_action(
                                        crate::editor::FileAction::Open(path.clone()),
                                        window,
                                        cx,
                                    );
                                });
                            }),
                    );
                }
                if hits.is_empty() {
                    list = list.child(
                        div()
                            .h(px(32.0))
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .text_color(tb::hsla(theme.text_faint))
                            .text_size(px(12.0))
                            .font_family(body_font.clone())
                            .child("没有匹配的文件"),
                    );
                }
            }
        }

        // 进出场：面板 `fast` 淡入 + 上滑、遮罩淡入；关掉后 `micro` 退场。
        let panel = div()
            .id("antheia-palette-panel")
            .flex()
            .flex_col()
            .w(px(460.0))
            .rounded_lg()
            .border_1()
            .border_color(tb::hsla(theme.border))
            .bg(tb::hsla(theme.surface))
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .p(px(8.0))
                    .border_b_1()
                    .border_color(tb::hsla(theme.border))
                    .child(self.palette.query.clone()),
            )
            // ⚠️ 滚动**只在外层容器上**。
            //
            // 原来的写法把 `overflow_y_scroll()` 加在整个面板上（包括
            // 输入框），于是滚轮在面板里滚动时，滚动量会继续传给下层
            // 的正文 —— 用户看到「命令面板滚动会使得底下也滚动」。
            //
            // 改法：
            // 1. 面板本身不滚动，只有列表滚动
            // 2. 面板拦掉滚轮事件（`on_scroll_wheel` + `stop_propagation`），
            //    不让它漏到下面去
            // 3. 挂 `track_scroll`，让「跟随选中项」能拿到真实偏移
            .child(
                div()
                    .id("antheia-palette-list")
                    .max_h(px(LIST_MAX_H))
                    .overflow_y_scroll()
                    .track_scroll(&self.palette.scroll)
                    // 面板内的滚轮到此为止，不要传给正文
                    .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                    .p(px(4.0))
                    .child(list),
            );
        // 动效必须是链式最后一步（with_animation 返回包装类型，不能再补子节点）。
        let panel = crate::motion::panel(panel, "palette-panel", phase);

        let mask = div()
            .absolute()
            .inset_0()
            // 与设置面板同一套中性压暗；浅色主题下用 theme.bg 只会洗白正文。
            .bg(crate::theme_bridge::hsla_alpha(theme.scrim))
            .flex()
            // ⚠️ **垂直居中**（原来 `items_start` + `pt(64.0)` 是贴顶的）。
            // 命令面板出现在视野中央是通用预期；贴顶会让眼睛每次都要
            // 往上找。
            .items_center()
            .justify_center()
            // 遮罩本身也拦滚动，避免滚轮落在面板外时滚到正文
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|e, _, window, cx| {
                    e.palette.close();
                    // 查询框持有焦点；关掉面板必须还回正文，否则之后
                    // 所有按键都被 handle_key 的焦点门禁吞掉。
                    e.focus.focus(window);
                    cx.notify();
                }),
            )
            .child(panel);
        crate::motion::mask(mask, "palette-mask", phase)
    }
}
