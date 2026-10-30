//! 设置面板（Ctrl+,）。
//!
//! ## 为什么单独一个文件
//!
//! 面板本身就是一组「行 + 开关」的堆叠，四百行里几乎没有逻辑，全是布局。
//! 留在 `mod.rs` 里会把主编辑器那些真正需要阅读的编辑逻辑推得太远 ——
//! 找 `backspace` 要先翻过一屏按钮定义。
//!
//! 面板里每一项都是**改完立即生效并落盘**，没有「应用」按钮：编辑器的
//! 设置就该这样，改了马上能看到效果、不满意马上改回来。

use super::*;

impl Editor {
    /// 设置面板（Ctrl+,）。绝对定位盖在最上层，每一项改动**立即生效并落盘**，
    /// 没有「应用」按钮 —— 编辑器的设置就该这样，改了马上能看到。
    pub(super) fn render_settings(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = self.theme.clone();
        let editor = cx.entity();
        let body_font = self.fonts.body.family.clone();
        let dark = self.theme.appearance == Appearance::Dark;
        let autosave_on = self.autosave;
        let font_size = self.doc.params().body_size;

        // 面板里反复出现的小选择块。激活态用 accent 描边 + hover 底色。
        let choice = |id: &'static str, label: &'static str, active: bool| -> gpui::Stateful<gpui::Div> {
            gpui::div()
                .id(id)
                .cursor(gpui::CursorStyle::PointingHand)
                .px(px(10.0))
                .py(px(3.0))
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
        let row_label = |label: &'static str| -> gpui::Div {
            gpui::div()
                .w(px(72.0))
                .text_size(px(12.5))
                .font_family(body_font.clone())
                .text_color(crate::theme_bridge::hsla(theme.text_muted))
                .child(label)
        };

        // 各选项的点击行为。全部「改完就存」，与标题栏的开关保持同一纪律。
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
                });
            })
        };
        let ed = editor.clone();
        let close_btn = choice("set-close", "关闭", false).on_click(move |_, _, cx| {
            ed.update(cx, |e, cx| {
                e.cancel_font_field(cx);
                e.show_settings = false;
                cx.notify();
            });
        });

        let panel = gpui::div()
            .flex()
            .flex_col()
            .gap_3()
            .w(px(400.0))
            .p(px(18.0))
            .rounded_lg()
            .border_1()
            .border_color(crate::theme_bridge::hsla(theme.border))
            .bg(crate::theme_bridge::hsla(theme.surface))
            .shadow_lg()
            // 点面板本体不要触发背景层的「点击空白处关闭」
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                gpui::div()
                    .text_size(px(14.0))
                    .font_family(body_font.clone())
                    .text_color(crate::theme_bridge::hsla(theme.text))
                    .child("设置"),
            )
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(row_label("外观"))
                    .child(dark_btn)
                    .child(light_btn),
            )
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(row_label("字号"))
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
                    .child(font_reset),
            )
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(row_label("自动保存"))
                    .child(autosave_btn)
                    .when(autosave_on, |d| {
                        d.child(interval(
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
                    }),
            )
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(row_label("写作"))
                    .child({
                        let ed = editor.clone();
                        choice("set-typewriter", "打字机", self.typewriter).on_click(move |_, _, cx| {
                            ed.update(cx, |e, cx| e.toggle_typewriter(cx));
                        })
                    })
                    .child({
                        let ed = editor.clone();
                        choice("set-focus", "专注", self.focus_mode).on_click(move |_, _, cx| {
                            ed.update(cx, |e, cx| e.toggle_focus_mode(cx));
                        })
                    }),
            )
            // ── 输入辅助 ──────────────────────────────────
            //
            // 这两项都**改变用户敲键的结果**，所以必须能关：
            // 自动配对会和「我就想打一个左括号」打架，连按加速会和
            // 「按住删除慢慢对位」打架。设置了出口，默认值才站得住。
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(row_label("输入辅助"))
                    .child({
                        let ed = editor.clone();
                        choice("set-auto-pair", "自动配对", self.auto_pair).on_click(
                            move |_, _, cx| {
                                ed.update(cx, |e, cx| {
                                    e.auto_pair = !e.auto_pair;
                                    e.settings.auto_pair = e.auto_pair;
                                    crate::session::save(&e.settings);
                                    cx.notify();
                                });
                            },
                        )
                    })
                    .child({
                        let ed = editor.clone();
                        choice("set-bs-rush", "连按加速", self.backspace_rush_on).on_click(
                            move |_, _, cx| {
                                ed.update(cx, |e, cx| {
                                    e.backspace_rush_on = !e.backspace_rush_on;
                                    e.settings.backspace_rush = e.backspace_rush_on;
                                    crate::session::save(&e.settings);
                                    // 关掉时立刻清掉进度，否则下次打开
                                    // 会从上一个档位继续，显得莫名其妙。
                                    if !e.backspace_rush_on {
                                        e.backspace_rush.reset();
                                    }
                                    cx.notify();
                                });
                            },
                        )
                    })
                    .child({
                        let ed = editor.clone();
                        choice("set-smart-punct", "智能标点", self.settings.smart_punct)
                            .on_click(move |_, _, cx| {
                                ed.update(cx, |e, cx| {
                                    e.settings.smart_punct = !e.settings.smart_punct;
                                    crate::session::save(&e.settings);
                                    cx.notify();
                                });
                            })
                    }),
            )
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(row_label("字体"))
                    .child({
                        // 行内输入 + ✓/✕：与侧栏重命名同一套交互。
                        // 应用 = 重建 Fonts 并 epoch 自增（shape 缓存全部
                        // 作废），立即生效；留空 = 回到自动探测。
                        if let Some(f) = &self.font_field {
                            let ed_ok = editor.clone();
                            let ed_cancel = editor.clone();
                            let tip = crate::theme_bridge::tip_colors(&theme);
                            gpui::div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(f.clone())
                                .child(
                                    crate::icons::icon_button(
                                        "font-ok",
                                        "check",
                                        "应用（Enter）",
                                        crate::theme_bridge::hsla(theme.accent),
                                        crate::theme_bridge::hsla_alpha(theme.hover),
                                        18.0,
                                        self.tip_on("font-ok"),
                                        tip,
                                        Self::tip_watcher(&editor, "font-ok"),
                                    )
                                    .on_click(move |_, _, cx| {
                                        ed_ok.update(cx, |e, cx| e.apply_font_field(cx));
                                    }),
                                )
                                .child(
                                    crate::icons::icon_button(
                                        "font-cancel",
                                        "x",
                                        "取消（Esc）",
                                        crate::theme_bridge::hsla(theme.text_muted),
                                        crate::theme_bridge::hsla_alpha(theme.hover),
                                        18.0,
                                        self.tip_on("font-cancel"),
                                        tip,
                                        Self::tip_watcher(&editor, "font-cancel"),
                                    )
                                    .on_click(move |_, _, cx| {
                                        ed_cancel.update(cx, |e, cx| e.cancel_font_field(cx));
                                    }),
                                )
                                .into_any_element()
                        } else {
                            let ed = editor.clone();
                            gpui::div()
                                .id("set-font")
                                .cursor(gpui::CursorStyle::PointingHand)
                                .px(px(10.0))
                                .py(px(3.0))
                                .rounded_sm()
                                .text_size(px(12.0))
                                .font_family(body_font.clone())
                                .text_color(crate::theme_bridge::hsla(theme.text))
                                .border_1()
                                .border_color(crate::theme_bridge::hsla(theme.border))
                                .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                                .child(
                                    if self.settings.font_family.trim().is_empty() {
                                        "自动探测".to_string()
                                    } else {
                                        self.settings.font_family.trim().to_string()
                                    },
                                )
                                .on_click(move |_, window, cx| {
                                    ed.update(cx, |e, cx| e.begin_font_edit(window, cx));
                                })
                                .into_any_element()
                        }
                    }),
            )
            // ── 显示 ──────────────────────────────────────
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(row_label("显示"))
                    .child({
                        let ed = editor.clone();
                        choice("set-gutter", "行号", self.show_line_numbers).on_click(
                            move |_, _, cx| {
                                ed.update(cx, |e, cx| {
                                    e.show_line_numbers = !e.show_line_numbers;
                                    e.settings.line_numbers = e.show_line_numbers;
                                    crate::session::save(&e.settings);
                                    // 行号栏会改正文的可用宽度 → 折行重算。
                                    // 不 notify 的话要等下一次编辑才看到效果。
                                    cx.notify();
                                });
                            },
                        )
                    })
                    .child({
                        let ed = editor.clone();
                        choice("set-indent-guides", "缩进线", self.settings.indent_guides).on_click(
                            move |_, _, cx| {
                                ed.update(cx, |e, cx| {
                                    e.settings.indent_guides = !e.settings.indent_guides;
                                    crate::session::save(&e.settings);
                                    // 参考线是纯绘制，改的只是开关，
                                    // 但要让画面重画一次。
                                    cx.notify();
                                });
                            },
                        )
                    })
                    .child({
                        // 开发者模式（BACKLOG Debug）：角标 + 逐帧 debug.log。
                        // 排查「哪里卡」时打开，平时关着 —— 探针全部挂在
                        // 这个开关后面，关着不做任何统计。
                        let ed = editor.clone();
                        choice("set-debug", "性能角标", self.settings.debug).on_click(
                            move |_, _, cx| {
                                ed.update(cx, |e, cx| {
                                    e.settings.debug = !e.settings.debug;
                                    e.show_perf = e.settings.debug;
                                    crate::session::save(&e.settings);
                                    cx.notify();
                                });
                            },
                        )
                    }),
            )
            // ── PDF 页眉页脚（F-08）────────────────────────
            //
            // 做成**预设档位**而不是自由文本输入框：后者要接一整套
            // 行内编辑状态机（焦点、Enter/Esc、失焦提交），而真实需求
            // 几乎全落在「不要 / 只要页码 / 页码 + 标题」这三种里。
            // 要自定义更复杂的模板，直接改 settings.json 的
            // `pdf_header` / `pdf_footer`（支持 {title} {page} {pages}）。
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(row_label("PDF 页脚"))
                    .children(
                        [
                            ("set-pdf-footer-none", "无", ""),
                            ("set-pdf-footer-page", "页码", "{page} / {pages}"),
                            ("set-pdf-footer-title", "页码+标题", "{title} · {page} / {pages}"),
                        ]
                        .into_iter()
                        .map(|(id, label, template)| {
                            let ed = editor.clone();
                            let cur = self.settings.pdf_footer.clone();
                            let active = cur == template;
                            choice(id, label, active).on_click(move |_, _, cx| {
                                let t = template.to_string();
                                ed.update(cx, |e, cx| {
                                    e.settings.pdf_footer = t;
                                    crate::session::save(&e.settings);
                                    cx.notify();
                                });
                            })
                        }),
                    ),
            )
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(row_label("PDF 页眉"))
                    .children(
                        [
                            ("set-pdf-header-none", "无", ""),
                            ("set-pdf-header-title", "标题", "{title}"),
                        ]
                        .into_iter()
                        .map(|(id, label, template)| {
                            let ed = editor.clone();
                            let cur = self.settings.pdf_header.clone();
                            let active = cur == template;
                            choice(id, label, active).on_click(move |_, _, cx| {
                                let t = template.to_string();
                                ed.update(cx, |e, cx| {
                                    e.settings.pdf_header = t;
                                    crate::session::save(&e.settings);
                                    cx.notify();
                                });
                            })
                        }),
                    ),
            )
            // ── 行滑动动效 ────────────────────────────────
            //
            // 三档 + 关闭。之所以做成可调：这是纯手感偏好（有人喜欢
            // 干脆利落，有人喜欢柔和），替所有人定一个值不合适。
            // 「关」是一个正当选项，不是降级。
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(row_label("行滑动"))
                    .children(
                        [
                            ("set-shift-off", "关", 0.0f32),
                            ("set-shift-fast", "快", 20.0),
                            ("set-shift-mid", "适中", 32.0),
                            ("set-shift-slow", "慢", 56.0),
                        ]
                        .into_iter()
                        .map(|(id, label, tau)| {
                            let ed = editor.clone();
                            let cur = self.settings.line_shift_tau_ms;
                            // 浮点比较：设置是我们自己写进去的几个定值，
                            // 用 0.5 的容差足够，不用 `==`。
                            let active = (cur - tau).abs() < 0.5;
                            choice(id, label, active).on_click(move |_, _, cx| {
                                ed.update(cx, |e, cx| {
                                    e.settings.line_shift_tau_ms = tau;
                                    e.line_shift.set_tau_ms(tau);
                                    crate::session::save(&e.settings);
                                    cx.notify();
                                });
                            })
                        }),
                    ),
            )
            // ── 图片存放 ──────────────────────────────────
            //
            // 三档对应三种真实习惯（见 `image_location` 模块）：
            // 打包一篇文档要连图一起带走 → 每篇一个目录；目录要干净 →
            // 统一 assets/；单文件分发 → 同目录。没有一种能通吃。
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(row_label("图片位置"))
                    .children(
                        [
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
                        }),
                    ),
            )
            // 面板底部只有一个「关闭」按钮。
            //
            // 原来旁边还挂着一行灰色的「Esc 退出」——那正是「把快捷键
            // 当说明书贴在界面上」：用户需要时不会想到去读那里，
            // 不需要时它只是一块噪音。按钮本身已经说清楚了。
            .child(
                gpui::div()
                    .flex()
                    .justify_end()
                    .child(close_btn),
            );

        // 背景层：半透明 + 点空白处关闭。
        gpui::div()
            .absolute()
            .inset_0()
            .bg(crate::theme_bridge::rgba(theme.bg, 0.45))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|e, _, _, cx| {
                    e.cancel_font_field(cx);
                    e.show_settings = false;
                    cx.notify();
                }),
            )
            .child(panel)
    }
}
