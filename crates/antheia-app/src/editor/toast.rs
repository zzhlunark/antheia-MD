//! 操作反馈、错误提示与诊断。

use super::*;

impl Editor {
    /// 弹一条瞬态提示。
    ///
    /// ## 连续触发时的行为
    ///
    /// 后一条**替换**前一条，并把倒计时**重新开始**。不要叠罗汉 ——
    /// 用户连点四下模式按钮，屏幕上应该只有一条、且是他最后选的那个。
    ///
    /// ## 唯一的例外：Error 不被非 Error 覆盖
    ///
    /// 错误不自动消失（见文件头注释），它可能还没被读到；这时一条
    /// 「已切换主题」把它顶掉，用户就永远不知道出过错了（BACKLOG P3）。
    /// 所以非 Error 到达时**排队**（后到的顶掉排队的），Error 被用户
    /// 关掉后再显示。Error 换 Error、Error 换别的照常替换 —— 新错误
    /// 总比旧错误新。
    ///
    /// 定时器到期后清掉 `toast` 并 notify。注意任务里读的是 `cx.entity()`
    /// 而不是闭包捕获：这样即使 editor 被重用也不会有悬垂引用。
    pub fn show_toast(&mut self, text: impl Into<SharedString>, kind: ToastKind, cx: &mut Context<Self>) {
        self.show_toast_inner(text.into(), kind, None, cx);
    }

    /// 更新提示：带「前往下载」动作，**不自动消失**。
    pub(crate) fn show_update_toast(&mut self, version: &str, cx: &mut Context<Self>) {
        self.show_toast_inner(
            format!(
                "发现新版本 {version}（当前 {}）",
                crate::update::CURRENT_VERSION
            )
            .into(),
            ToastKind::Info,
            Some(ToastAction {
                label: "前往下载".into(),
                url: crate::update::RELEASES_PAGE.into(),
            }),
            cx,
        );
    }

    /// 命令面板「检查更新」：手动动作要有回声，成功 / 失败都弹 toast
    /// —— 与启动时的静默检查不同。不受 `settings.check_updates` 管。
    pub(crate) fn check_updates(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { crate::update::check() })
                .await;
            this.update(cx, |e, cx| match result {
                Ok(Some(version)) => e.show_update_toast(&version, cx),
                Ok(None) => e.show_toast(
                    format!("已是最新版本（{}）", crate::update::CURRENT_VERSION),
                    ToastKind::Success,
                    cx,
                ),
                Err(err) => e.show_toast(format!("检查更新失败：{err}"), ToastKind::Error, cx),
            })
            .ok();
        })
        .detach();
    }

    fn show_toast_inner(
        &mut self,
        text: SharedString,
        kind: ToastKind,
        action: Option<ToastAction>,
        cx: &mut Context<Self>,
    ) {
        let toast = Toast {
            text,
            kind,
            action,
        };
        if self.toast.as_ref().is_some_and(|t| t.kind == ToastKind::Error)
            && kind != ToastKind::Error
        {
            self.queued_toast = Some(toast);
            return;
        }
        let has_action = toast.action.is_some();
        self.toast = Some(toast);
        self.toast_task = None;
        // 带动作的不排自动消失定时器 —— 用户要点击它；
        // 要走也得用户自己关（关闭按钮对有动作的 toast 一样在）。
        if !has_action
            && let Some(after) = kind.auto_dismiss()
        {
            self.toast_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(after)
                    .await;
                this.update(&mut cx.clone(), |e, cx| {
                    e.toast = None;
                    cx.notify();
                })
                .ok();
            }));
        }
        cx.notify();
    }

    // ── 文档诊断（F-10）────────────────────────────────
    //
    // 命令面板「文档诊断」的两个出口：一行进 toast（用户当场看），
    // 完整报告进 debug.log（开发者模式开着时，「发日志回来」用）。

    /// 一行诊断摘要：规模 / 行数 / 增量命中率 / 回退次数 / 撤销深度。
    ///
    /// 增量命中率是「大文档为什么慢」的第一判据：长期低于 90% 说明
    /// 编辑经常触发全量解析，该看回退原因了。
    pub fn diagnostics_line(&self) -> String {
        let diag = self.doc.parse_diag();
        let size = format_size(self.doc.len());
        format!(
            "{} · {} 行 · 增量 {:.0}% · 全量 {} 次（撤销不计 {}）· 撤销栈 {}",
            size,
            self.doc.line_count(),
            diag.hit_rate() * 100.0,
            diag.full_total(),
            diag.full_no_voucher,
            self.doc.undo_depth(),
        )
    }

    /// 完整诊断报告（落 debug.log / 截图用）。
    pub fn diagnostics_report(&self) -> String {
        let diag = self.doc.parse_diag();
        let st = self.doc.stats();
        let shape = self.perf.shape_cache;
        let syntax = self.syntax.stats;
        let math = self.inline_math.stats;
        let media = self.media.cache_stats();
        let path = self
            .path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "(未命名)".into());
        format!(
            "DIAG title={} size={}B lines={} visual={} blocks={}
             DIAG parse: incremental={} fallback_rejected={} full_no_voucher={} hit={:.1}%
             DIAG cost: parse={}µs plan={}µs reindex={}µs layout={}µs
             DIAG cache: shape {}/512 ({} hit) syntax {} math {}B/{} media {}B/{}
             DIAG other: undo={} measured_heights={} gen={} rev={}",
            path,
            self.doc.len(),
            self.doc.line_count(),
            self.doc.visual_lines_total(),
            st.blocks,
            diag.incremental,
            diag.fallback_rejected,
            diag.full_no_voucher,
            diag.hit_rate() * 100.0,
            st.parse_us,
            st.plan_us,
            st.reindex_us,
            st.layout_us,
            shape.entries,
            format_pct(shape.hit_rate()),
            syntax.entries,
            math.bytes / 1024,
            math.entries,
            media.bytes / 1024,
            media.entries,
            self.doc.undo_depth(),
            self.doc.measured_height_lines(),
            self.doc.generation(),
            self.doc.revision(),
        )
    }

    /// 主动关掉 toast（关闭按钮、以及任何「这个反馈已经没意义了」的地方）。
    /// 关掉 Error 后若还有排队的提示，立刻顶上来。
    pub fn dismiss_toast(&mut self, cx: &mut Context<Self>) {
        if self.toast.take().is_some() {
            self.toast_task = None;
            if let Some(queued) = self.queued_toast.take() {
                let kind = queued.kind;
                self.toast = Some(queued);
                if let Some(after) = kind.auto_dismiss() {
                    self.toast_task = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(after)
                            .await;
                        this.update(&mut cx.clone(), |e, cx| {
                            e.toast = None;
                            cx.notify();
                        })
                        .ok();
                    }));
                }
            }
            cx.notify();
        }
    }

    /// 当前 toast 的内容（测试与调试用）。返回克隆，不暴露内部结构。
    pub fn toast(&self) -> Option<Toast> {
        self.toast.clone()
    }

    /// 瞬态提示贴在右下角，自动消失，不遮挡当前编辑位置。
    pub(super) fn render_toast(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let Some(toast) = self.toast.clone() else {
            return gpui::div().into_any_element();
        };
        let theme = self.theme.clone();
        let editor = cx.entity();

        // 左边竖条的颜色：严重度。错误用 danger（会停住等用户关），
        // 成功用 success，其余用 accent。
        let bar = match toast.kind {
            ToastKind::Error => theme.danger,
            ToastKind::Success => theme.success,
            ToastKind::Info => theme.accent,
        };

        gpui::div()
            .absolute()
            .bottom(px(TOAST_BOTTOM))
            .right(px(TOAST_RIGHT))
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .pl(px(4.0))
                    .pr(px(10.0))
                    .py(px(6.0))
                    .rounded_md()
                    .bg(crate::theme_bridge::hsla(theme.surface))
                    .border_1()
                    .border_color(crate::theme_bridge::hsla(theme.border_strong))
                    .shadow_lg()
                    // 关闭按钮。错误态是**必须**有的（不会自动消失），
                    // 普通态也给 —— 用户明说「可以关掉的那种」。
                    .child({
                        let entity = editor.clone();
                        gpui::div()
                            .id("antheia-toast-close")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(18.0))
                            .h(px(18.0))
                            .rounded_sm()
                            .cursor(gpui::CursorStyle::PointingHand)
                            .text_color(crate::theme_bridge::hsla(theme.text_faint))
                            .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                            .child(
                                // 18 容器的 2/3 档（12px）：x 图标全项目只有
                                // 16 / 12 两档，11px 是独有的第四种规格。
                                gpui::svg()
                                    .path("icons/x.svg")
                                    .size(px(12.0))
                                    .text_color(crate::theme_bridge::hsla(theme.text_faint)),
                            )
                            .on_click(move |_, _, cx| {
                                entity.update(cx, |e, cx| e.dismiss_toast(cx));
                                cx.stop_propagation();
                            })
                    })
                    .child(
                        gpui::div()
                            .text_size(px(12.5))
                            .font_family(self.fonts.body.family.clone())
                            .text_color(crate::theme_bridge::hsla(theme.text))
                            .whitespace_nowrap()
                            .child(toast.text.clone()),
                    )
                    // 动作按钮（更新提示的「前往下载」）。独立子元素而非
                    // 整条可点：正文区域保持不吃鼠标事件，下面的文字
                    // 照样能选。
                    .children(toast.action.clone().map(|action| {
                        let editor = editor.clone();
                        gpui::div()
                            .id("antheia-toast-action")
                            .flex()
                            .items_center()
                            .cursor(gpui::CursorStyle::PointingHand)
                            .text_size(px(12.5))
                            .font_family(self.fonts.body.family.clone())
                            .text_color(crate::theme_bridge::hsla(theme.accent))
                            .hover(|d| d.bg(crate::theme_bridge::hsla_alpha(theme.hover)))
                            .rounded_sm()
                            .px(px(6.0))
                            .py(px(2.0))
                            .whitespace_nowrap()
                            .child(action.label)
                            .on_click(move |_, _, cx| {
                                let _ = crate::opener::open_external(&action.url);
                                editor.update(cx, |e, cx| e.dismiss_toast(cx));
                                cx.stop_propagation();
                            })
                    }))
                    // 左边一条彩条标严重度。用绝对定位贴在最左，
                    // 让它看起来是 toast 自己的一部分而不是独立元素。
                    .child(
                        gpui::div()
                            .absolute()
                            .left(px(0.0))
                            .top(px(0.0))
                            .bottom(px(0.0))
                            .w(px(3.0))
                            .rounded_md()
                            .bg(crate::theme_bridge::hsla(bar)),
                    )
                    .with_animation(
                        "toast-slide-in",
                        gpui::Animation::new(std::time::Duration::from_millis(160)),
                        |d, delta| {
                            d.opacity(delta)
                                .mb(px(-8.0 * (1.0 - delta)))
                        },
                    ),
            )
            .into_any_element()
    }
}

/// 字节数 → 人类可读（诊断行用）。
fn format_size(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1}MB", bytes as f64 / 1024.0 / 1024.0)
    } else if bytes >= 1024 {
        format!("{:.0}KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes}B")
    }
}

/// 命中率 → 百分比字符串。
fn format_pct(rate: f32) -> String {
    format!("{:.0}%", rate * 100.0)
}
