//! 设置面板（Ctrl+,）。
//!
//! ## 布局（用户定的方向：分组卡片式设置页）
//!
//! 面板做大（560px），设置项按**分组卡片**组织：外观 / 编辑器 / 写作 /
//! 文件与导出。每组一个圆角卡片，组标题在卡片外；每行「设置名在左、
//! 控件在右」的 Apple 设置行结构。面板内容超高时**滚动**。
//!
//! 面板里每一项都是**改完立即生效并落盘**，没有「应用」按钮：编辑器的
//! 设置就该这样，改了马上能看到效果、不满意马上改回来。

use super::*;

impl Editor {
    /// 关闭设置面板，并把焦点还给正文。
    ///
    /// 用户一旦点过字体选择器，焦点就留在那个查询框上；关掉面板后
    /// `handle_key` 的 `focus.is_focused` 门禁会吞掉所有按键 ——
    /// 症状就是「光标完全动不了」。
    pub(super) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_font_picker(cx);
        self.show_settings = false;
        self.focus.focus(window);
        cx.notify();
    }

    /// 设置面板（Ctrl+,）。绝对定位盖在最上层，每一项改动**立即生效并落盘**。
    pub(super) fn render_settings(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = self.theme.clone();
        let editor = cx.entity();
        let body_font = self.fonts.body.family.clone();
        let dark = self.theme.appearance == Appearance::Dark;
        let autosave_on = self.autosave;
        let font_size = self.doc.params().body_size;
        // 进场动画序号（render 里从关到开的那一帧 +1，见 mod.rs）。
        let enter_seq = self.settings_enter_seq;

        // ── 行构造 ─────────────────────────────────────────
        // Apple 设置行：**设置名在左、控件在右**，行高 34。
        let label = |text: &'static str| {
            gpui::div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(12.5))
                .font_family(body_font.clone())
                .text_color(crate::theme_bridge::hsla(theme.text))
                .child(text)
            .into_any_element()
        };
        let row = |label: gpui::AnyElement, control: gpui::AnyElement| -> gpui::AnyElement {
            gpui::div()
                .h(px(34.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(label)
                .child(control)
                .into_any_element()
        };
        // 分组卡片：组标题在卡片外，卡片承载行。
        let section = |title: &'static str, rows: Vec<gpui::AnyElement>| {
            gpui::div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    gpui::div()
                        .text_size(px(11.0))
                        .font_family(body_font.clone())
                        .text_color(crate::theme_bridge::hsla(theme.text_faint))
                        .child(title),
                )
                .child(
                    gpui::div()
                        .flex()
                        .flex_col()
                        .rounded_md()
                        .border_1()
                        .border_color(crate::theme_bridge::hsla(theme.border))
                        .bg(crate::theme_bridge::hsla_alpha(theme.hover))
                        .px(px(12.0))
                        .py(px(4.0))
                        .children(rows),
                )
        };

        // 面板里反复出现的小选择块。激活态用 accent 描边 + hover 底色。
        let choice = |id: &'static str, label: &'static str, active: bool| -> gpui::Stateful<gpui::Div> {
            gpui::div()
                .id(id)
                .cursor(gpui::CursorStyle::PointingHand)
                .px(px(10.0))
                .h(px(26.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .text_size(px(12.0))
                .font_family(body_font.clone())
                .text_color(crate::theme_bridge::hsla(if active {
                    theme.accent
                } else {
                    theme.text_muted
                }))
                .border_1()
                .border_color(crate::theme_bridge::hsla(if active {
                    theme.accent
                } else {
                    theme.border
                }))
                .when(active, |d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                .child(label)
        };

        // ── 各选项的点击行为。全部「改完就存」，与标题栏的开关保持同一纪律。
        let ed = editor.clone();
        let dark_btn = choice("set-dark", "深色", dark).on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| {
                e.set_appearance(Appearance::Dark, cx);
                e.settings.dark_theme = true;
                crate::session::save(&e.settings);
            });
        });
        let ed = editor.clone();
        let light_btn = choice("set-light", "浅色", !dark).on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| {
                e.set_appearance(Appearance::Light, cx);
                e.settings.dark_theme = false;
                crate::session::save(&e.settings);
            });
        });
        let ed = editor.clone();
        let font_minus = choice("set-font-minus", "A −", false).on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| e.zoom(-1.0, cx));
        });
        let ed = editor.clone();
        let font_plus = choice("set-font-plus", "A +", false).on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| e.zoom(1.0, cx));
        });
        let ed = editor.clone();
        let font_reset = choice("set-font-reset", "复位", false).on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| {
                let mut p = e.doc.params();
                p.body_size = antheia_theme::DARK.typography.body_size;
                e.theme.typography.body_size = p.body_size;
                e.theme_epoch += 1;
                e.doc.set_params(p);
                e.settings.font_size = p.body_size;
                crate::session::save(&e.settings);
                cx.notify();
            });
        });
        let ed = editor.clone();
        let autosave_btn =
            choice("set-autosave", if autosave_on { "开" } else { "关" }, autosave_on).on_click(
                move |_, _, cx| {
                    ed.update(cx, |e, cx| {
                        e.autosave = !e.autosave;
                        e.settings.autosave = e.autosave;
                        crate::session::save(&e.settings);
                        e.ensure_autosave_timer(cx);
                        if e.autosave {
                            e.save(cx);
                        }
                        cx.notify();
                    });
                },
            );
        // 间隔三档。点完立刻保存并重排定时器。
        let interval = |ed: Entity<Editor>, id: &'static str, label: &'static str, ms: u64, cur: u64| {
            choice(id, label, cur == ms).on_click(move |_, _, cx| {
                ed.update(cx, |e, cx| {
                    e.settings.autosave_ms = ms;
                    crate::session::save(&e.settings);
                    e.ensure_autosave_timer(cx);
                    cx.notify();
                })
            })
        };
        let ed = editor.clone();
        let close_btn = choice("set-close", "关闭", false).on_click(move |_, window, cx| {
            ed.update(cx, |e, cx| e.close_settings(window, cx));
        });

        // ── 组 1：外观 ─────────────────────────────────────
        let sec_appearance = section(
            "外观",
            vec![
                row(
                    label("主题"),
                    {
                        let c = gpui::div().flex().items_center().gap(px(6.0));
                        c.child(dark_btn).child(light_btn).into_any_element()
                    },
                ),
                row(
                    label("字号"),
                    {
                        let c = gpui::div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(font_minus)
                            .child(
                                gpui::div()
                                    .w(px(52.0))
                                    .text_center()
                                    .text_size(px(12.5))
                                    .font_family(body_font.clone())
                                    .text_color(crate::theme_bridge::hsla(theme.text))
                                    .child(format!("{font_size:.0} px")),
                            )
                            .child(font_plus)
                            .child(font_reset);
                        c.into_any_element()
                    },
                ),
            ],
        );

        // ── 组 2：编辑器 ───────────────────────────────────
        // 字体行：选择器入口（显示实际生效的族名，见 `font_picker`）。
        let font_value = if self.settings.font_family.trim().is_empty() {
            format!("默认（{}）", self.fonts.body.family)
        } else {
            self.settings.font_family.trim().to_string()
        };
        let ed = editor.clone();
        let font_row = gpui::div()
            .id("set-font")
            .cursor(gpui::CursorStyle::PointingHand)
            .flex()
            .items_center()
            .gap_1()
            .pl(px(10.0))
            .pr(px(6.0))
            .h(px(26.0))
            .max_w(px(280.0))
            .rounded_sm()
            .text_size(px(12.0))
            .font_family(body_font.clone())
            .text_color(crate::theme_bridge::hsla(theme.text))
            .border_1()
            .border_color(crate::theme_bridge::hsla(theme.border))
            .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
            .child(gpui::div().min_w_0().flex_1().truncate().child(font_value))
            .child(
                gpui::svg()
                    .path("icons/chevron-down.svg")
                    .size(px(12.0))
                    .text_color(crate::theme_bridge::hsla(theme.text_muted)),
            )
            .on_click(move |_, window, cx| {
                ed.update(cx, |e, cx| e.open_font_picker(window, cx));
            });
        let ed = editor.clone();
        let gutter_btn = choice(
            "set-gutter",
            if self.show_line_numbers { "开" } else { "关" },
            self.show_line_numbers,
        )
        .on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| {
                e.show_line_numbers = !e.show_line_numbers;
                e.settings.line_numbers = e.show_line_numbers;
                crate::session::save(&e.settings);
                // 行号栏会改正文的可用宽度 → 折行重算。
                cx.notify();
            });
        });
        let ed = editor.clone();
        let indent_btn = choice(
            "set-indent-guides",
            if self.settings.indent_guides { "开" } else { "关" },
            self.settings.indent_guides,
        )
        .on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| {
                e.settings.indent_guides = !e.settings.indent_guides;
                crate::session::save(&e.settings);
                cx.notify();
            });
        });
        let ed = editor.clone();
        let debug_btn = choice(
            "set-debug",
            if self.settings.debug { "开" } else { "关" },
            self.settings.debug,
        )
        .on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| {
                e.settings.debug = !e.settings.debug;
                e.show_perf = e.settings.debug;
                crate::session::save(&e.settings);
                cx.notify();
            });
        });
        let ed = editor.clone();
        let updates_btn = choice(
            "set-check-updates",
            if self.settings.check_updates { "开" } else { "关" },
            self.settings.check_updates,
        )
        .on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| {
                e.settings.check_updates = !e.settings.check_updates;
                crate::session::save(&e.settings);
                cx.notify();
            });
        });
        let sec_editor = section(
            "编辑器",
            vec![
                row(label("字体"), font_row.into_any_element()),
                row(label("行号"), gutter_btn.into_any_element()),
                row(label("缩进线"), indent_btn.into_any_element()),
                row(label("性能角标"), debug_btn.into_any_element()),
                row(label("检查更新"), updates_btn.into_any_element()),
            ],
        );

        // ── 组 3：写作 ─────────────────────────────────────
        let ed = editor.clone();
        let typewriter_btn = choice(
            "set-typewriter",
            if self.typewriter { "开" } else { "关" },
            self.typewriter,
        )
        .on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| e.toggle_typewriter(cx));
        });
        let ed = editor.clone();
        let focus_btn = choice(
            "set-focus",
            if self.focus_mode { "开" } else { "关" },
            self.focus_mode,
        )
        .on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| e.toggle_focus_mode(cx));
        });
        // 这两项都**改变用户敲键的结果**，所以必须能关：自动配对会和
        // 「我就想打一个左括号」打架，连按加速会和「按住删除慢慢对位」打架。
        let ed = editor.clone();
        let auto_pair_btn = choice(
            "set-auto-pair",
            if self.auto_pair { "开" } else { "关" },
            self.auto_pair,
        )
        .on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| {
                e.auto_pair = !e.auto_pair;
                e.settings.auto_pair = e.auto_pair;
                crate::session::save(&e.settings);
                cx.notify();
            });
        });
        let ed = editor.clone();
        let bs_rush_btn = choice(
            "set-bs-rush",
            if self.backspace_rush_on { "开" } else { "关" },
            self.backspace_rush_on,
        )
        .on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| {
                e.backspace_rush_on = !e.backspace_rush_on;
                e.settings.backspace_rush = e.backspace_rush_on;
                crate::session::save(&e.settings);
                // 关掉时立刻清掉进度，否则下次打开会从上一个档位继续。
                if !e.backspace_rush_on {
                    e.backspace_rush.reset();
                }
                cx.notify();
            });
        });
        let ed = editor.clone();
        let smart_punct_btn = choice(
            "set-smart-punct",
            if self.settings.smart_punct { "开" } else { "关" },
            self.settings.smart_punct,
        )
        .on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| {
                e.settings.smart_punct = !e.settings.smart_punct;
                crate::session::save(&e.settings);
                cx.notify();
            });
        });
        let sec_writing = section(
            "写作",
            vec![
                row(label("打字机"), typewriter_btn.into_any_element()),
                row(label("专注模式"), focus_btn.into_any_element()),
                row(label("自动配对"), auto_pair_btn.into_any_element()),
                row(label("连按加速"), bs_rush_btn.into_any_element()),
                row(label("智能标点"), smart_punct_btn.into_any_element()),
                row(
                    label("自动保存"),
                    {
                        let c = gpui::div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(autosave_btn);
                        let c = if autosave_on {
                            c.child(interval(
                                editor.clone(),
                                "set-int-fast",
                                "1.2 秒",
                                1200,
                                self.settings.autosave_ms,
                            ))
                            .child(interval(
                                editor.clone(),
                                "set-int-mid",
                                "3 秒",
                                3000,
                                self.settings.autosave_ms,
                            ))
                            .child(interval(
                                editor.clone(),
                                "set-int-slow",
                                "5 秒",
                                5000,
                                self.settings.autosave_ms,
                            ))
                        } else {
                            c
                        };
                        c.into_any_element()
                    },
                ),
            ],
        );

        // ── 组 4：文件与导出 ───────────────────────────────
        let ed = editor.clone();
        let ext_show_btn = choice(
            "set-extension-show",
            "显示",
            self.settings.show_file_extensions,
        )
        .on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| {
                e.settings.show_file_extensions = true;
                crate::session::save(&e.settings);
                cx.notify();
            });
        });
        let ed = editor.clone();
        let ext_hide_btn = choice(
            "set-extension-hide",
            "隐藏",
            !self.settings.show_file_extensions,
        )
        .on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| {
                e.settings.show_file_extensions = false;
                crate::session::save(&e.settings);
                cx.notify();
            });
        });
        let ed = editor.clone();
        let img_btns: Vec<gpui::AnyElement> = [
            ("set-img-same", "同目录", "same"),
            ("set-img-assets", "assets/", "assets"),
            ("set-img-perdoc", "每篇一个", "per-doc"),
        ]
        .into_iter()
        .map(|(id, label, key)| {
            let ed = editor.clone();
            let active = self.settings.image_location == key;
            choice(id, label, active).on_click(move |_, _, cx| {
                ed.update(cx, |e, cx| {
                    e.settings.image_location = key.to_string();
                    crate::session::save(&e.settings);
                    cx.notify();
                });
            })
        })
        .map(|el| el.into_any_element())
        .collect();
        let ed = editor.clone();
        let pdf_footer_btns: Vec<gpui::AnyElement> = [
            ("set-pdf-footer-none", "无", ""),
            ("set-pdf-footer-page", "页码", "{page} / {pages}"),
            ("set-pdf-footer-title", "页码+标题", "{title} · {page} / {pages}"),
        ]
        .into_iter()
        .map(|(id, label, template)| {
            let ed = editor.clone();
            let active = self.settings.pdf_footer == template;
            choice(id, label, active).on_click(move |_, _, cx| {
                let t = template.to_string();
                ed.update(cx, |e, cx| {
                    e.settings.pdf_footer = t;
                    crate::session::save(&e.settings);
                    cx.notify();
                });
            })
        })
        .map(|el| el.into_any_element())
        .collect();
        let ed = editor.clone();
        let pdf_header_btns: Vec<gpui::AnyElement> = [
            ("set-pdf-header-none", "无", ""),
            ("set-pdf-header-title", "标题", "{title}"),
        ]
        .into_iter()
        .map(|(id, label, template)| {
            let ed = editor.clone();
            let active = self.settings.pdf_header == template;
            choice(id, label, active).on_click(move |_, _, cx| {
                let t = template.to_string();
                ed.update(cx, |e, cx| {
                    e.settings.pdf_header = t;
                    crate::session::save(&e.settings);
                    cx.notify();
                });
            })
        })
        .map(|el| el.into_any_element())
        .collect();
        let sec_files = section(
            "文件与导出",
            vec![
                row(
                    label("扩展名"),
                    {
                        let c = gpui::div().flex().items_center().gap(px(6.0));
                        c.child(ext_show_btn).child(ext_hide_btn).into_any_element()
                    },
                ),
                row(
                    label("图片位置"),
                    gpui::div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .children(img_btns)
                        .into_any_element(),
                ),
                row(
                    label("PDF 页脚"),
                    gpui::div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .children(pdf_footer_btns)
                        .into_any_element(),
                ),
                row(
                    label("PDF 页眉"),
                    gpui::div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .children(pdf_header_btns)
                        .into_any_element(),
                ),
            ],
        );

        // ── 面板组装 ───────────────────────────────────────
        // 头部（标题 + 关闭）不滚动；分组卡片超高时滚动。
        let header = gpui::div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(18.0))
            .pt(px(14.0))
            .pb(px(10.0))
            .child(
                gpui::div()
                    .text_size(px(14.0))
                    .font_family(body_font.clone())
                    .text_color(crate::theme_bridge::hsla(theme.text))
                    .child("设置"),
            )
            .child(
                gpui::div()
                    .id("set-close-x")
                    .cursor(gpui::CursorStyle::PointingHand)
                    .w(px(24.0))
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                    .child(
                        // 24 容器的 2/3 档（16px），与查找栏的关闭（26 容器
                        // 16px）同一档 —— 关闭叉号全项目只允许 16 / 12 两档。
                        gpui::svg()
                            .path("icons/x.svg")
                            .size(px(16.0))
                            .text_color(crate::theme_bridge::hsla(theme.text_muted)),
                    )
                    .on_click(move |_, window, cx| {
                        ed.update(cx, |e, cx| e.close_settings(window, cx));
                    }),
            );

        let panel = gpui::div()
            .id("antheia-settings-panel")
            .flex()
            .flex_col()
            .w(px(560.0))
            .max_h(px(self.viewport_height.max(1.0) - 60.0))
            .rounded_lg()
            .border_1()
            .border_color(crate::theme_bridge::hsla(theme.border))
            .bg(crate::theme_bridge::hsla(theme.surface))
            .shadow_lg()
            // 点面板本体不要触发背景层的「点击空白处关闭」
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(
                gpui::div()
                    .id("antheia-settings-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.settings_scroll)
                    .px(px(18.0))
                    .pb(px(14.0))
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(sec_appearance)
                    .child(sec_editor)
                    .child(sec_writing)
                    .child(sec_files),
            )
            // 进场动效：淡入 + 4px 上滑（id 带序号，每次打开重放）。
            .with_animation(
                ("settings-panel", enter_seq),
                gpui::Animation::new(std::time::Duration::from_millis(PANEL_ENTER_MS)),
                |d, delta| d.opacity(delta).mt(px(4.0 * (1.0 - delta))),
            );

        // 背景层：中性压暗（不随主题插值 —— 深浅两套都要「压暗」，
        // 用 theme.bg 在浅色主题下只会把正文洗白，看不出模态感）。
        // 遮罩自己吞掉滚轮：浮层在前台时，滚轮不许穿透到后面的正文，
        // 也不许冒泡到 body 上触发 Ctrl+滚轮缩放。
        gpui::div()
            .absolute()
            .inset_0()
            .bg(gpui::Hsla { h: 0.0, s: 0.0, l: 0.0, a: 0.34 })
            .flex()
            .items_center()
            .justify_center()
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|e, _, window, cx| e.close_settings(window, cx)),
            )
            .child(panel)
            // 遮罩淡入是链式最后一步。
            .with_animation(
                ("settings-mask", enter_seq),
                gpui::Animation::new(std::time::Duration::from_millis(MASK_FADE_MS)),
                |d, delta| d.opacity(delta),
            )
    }
}
