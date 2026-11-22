//! 提示条（tooltip 气泡）与轻提示（toast）的显隐状态与绘制。
//!
//! ## 两者为什么放在一起
//!
//! 它们是同一套「临时浮层」的两个形态，共享同一个约束：**不要常驻**。
//!
//! - tooltip：悬停图标时出现的名称气泡，鼠标移开就消失
//! - toast：保存成功、复制成功这类一次性反馈，自动消失
//!
//! 两者的定时器语义也一致：每次触发都**重置**倒计时，而不是叠加 ——
//! 连点五次按钮只该看到一个气泡，不是五个。
//!
//! ## 错误提示不自动消失
//!
//! `ToastKind::Error` 是唯一不自动关闭的：保存失败、写盘失败这类事
//! 用户必须看到并处理，让它三秒后自己消失等于藏起来。

use super::*;

impl Editor {
    /// 气泡 tooltip 的悬停状态。`key = None` 表示鼠标离开了。
    /// 只在真的变化时 notify，防止同一按钮的重复 enter/leave 抖动。
    pub fn set_hover_tip(&mut self, key: Option<SharedString>, cx: &mut Context<Self>) {
        if self.hover_tip != key {
            self.hover_tip = key;
            if self.hover_tip.is_none() {
                // 离开时把文本也清掉，否则浮层会停在最后那个按钮上
                self.tip_text = None;
                self.tip_pos = None;
            }
            cx.notify();
        }
    }

    /// 该按钮的气泡是否应当显示（`hover_tip` 记的就是按钮 id）。
    pub fn tip_on(&self, key: &str) -> bool {
        self.hover_tip.as_ref().map(|s| s.as_ref()) == Some(key)
    }

    /// 给悬停 tooltip 上一条超时。
    ///
    /// ## 为什么需要
    ///
    /// 原来只靠「鼠标离开」来清。但鼠标完全可以**停在按钮上不动**，
    /// 于是气泡一直挂着；更要紧的是：模式切换后标题栏按钮位置变了，
    /// 而 `tip_pos` 还是切换那一刻的鼠标坐标 —— 气泡就钉在原地，
    /// 用户看到的是「右上角一块常驻 UI」。
    ///
    /// 加超时也符合平台惯例：macOS / Windows 的 tooltip 都有寿命。
    ///
    /// ## 为什么单独提一个方法
    ///
    /// 第一版把这段逻辑直接写在 `tip_watcher_with` 的闭包里，结果
    /// **测试没法驱动它** —— 闭包里的 `cx.spawn` 只有真的 hover 才跑，
    /// 测试里手动设 `tip_text` 完全绕开了定时器。行为没被钉住，
    /// 等于没测。提成方法后测试可以直接调。
    ///
    /// `tip_task` 先置 `None`：连击相邻按钮时后一次要取消前一次的
    /// 倒计时，否则先弹出的那个可能把后弹出的那个一起带走。
    pub fn arm_tip_timeout(&mut self, cx: &mut Context<Self>) {
        self.tip_task = None;
        self.tip_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(TIP_TIMEOUT)
                .await;
            this.update(&mut cx.clone(), |e, cx| {
                if e.tip_text.is_some() {
                    e.tip_text = None;
                    e.tip_pos = None;
                    e.hover_tip = None;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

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

    /// 悬停回调工厂：进入时记下 key，离开时**只清自己的**（防止相邻
    /// 按钮的 leave 事件晚于下一个按钮的 enter、把别人的气泡掐掉）。
    ///
    /// `label` 是气泡要显示的文字 —— 现在由**顶层浮层**统一画
    /// （见 `Editor::tip_text` 的注释：行内的 `deferred` 气泡会被
    /// `uniform_list` 裁掉），所以这里必须把文字和鼠标位置一起记下来。
    pub fn tip_watcher_with(
        entity: &Entity<Self>,
        key: impl Into<SharedString> + Clone + 'static,
        label: impl Into<SharedString> + 'static,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let entity = entity.clone();
        let key = key.into();
        // 先落成 `SharedString`：悬停回调是 `'static`，借不了调用方的 `&str`。
        // 早先要求 `label: &'static str`，于是所有提示都只能是字面量 ——
        // 「保存失败」这类提示带不出真正的原因（BACKLOG U3）。
        let label: SharedString = label.into();
        move |hovered, window, cx| {
            let key = key.clone();
            let pos = window.mouse_position();
            entity.update(cx, |e, cx| {
                if *hovered {
                    e.tip_text = Some(label.clone());
                    e.tip_pos = Some(pos);
                    e.set_hover_tip(Some(key), cx);
                    e.arm_tip_timeout(cx);
                } else if e.tip_on(key.as_ref()) {
                    e.tip_task = None;
                    e.set_hover_tip(None, cx);
                }
            });
        }
    }

    /// 悬停回调工厂（不带文字）—— 只维护显隐状态。
    ///
    /// 保留给那些**气泡仍挂在行内**的场景（不在虚拟列表里的按钮，
    /// 行内 `deferred` 就够了）。新代码优先用 `tip_watcher_with`。
    pub fn tip_watcher(
        entity: &Entity<Self>,
        key: impl Into<SharedString> + Clone + 'static,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let entity = entity.clone();
        let key = key.into();
        move |hovered, _, cx| {
            let key = key.clone();
            entity.update(cx, |e, cx| {
                if *hovered {
                    e.set_hover_tip(Some(key), cx);
                } else if e.tip_on(key.as_ref()) {
                    e.set_hover_tip(None, cx);
                }
            });
        }
    }

    /// 顶层 tooltip 浮层。
    ///
    /// ## 为什么必须在顶层
    ///
    /// 原来的做法是每个按钮自己挂一个 `deferred` 气泡。`deferred` 只把
    /// 绘制**推迟到本层之后**，**不会突破父级的裁剪矩形**。侧栏是
    /// `uniform_list`（虚拟列表，行被裁到列表边界），于是行内按钮的
    /// 气泡一伸出手就没了 —— 用户看到的就是「tooltip 被截断」。
    ///
    /// 现在改成：悬停时把「文本 + 鼠标位置」写进 `tip_text` / `tip_pos`
    /// （见 `tip_watcher_with`），由这里在**窗口根节点**上画一个
    /// `absolute()` 的浮层。根节点没有裁剪容器，气泡可以伸出侧栏、
    /// 甚至伸出窗口边缘。
    ///
    /// ## 定位
    ///
    /// 鼠标位置右下方偏移一点点，靠近窗口右/下边缘时**翻到另一侧**，
    /// 免得被窗口边裁掉（这是唯一还需要自己做裁剪判断的地方）。
    pub(super) fn render_tip_overlay(&mut self) -> impl gpui::IntoElement {
        let Some(text) = self.tip_text.clone() else {
            return gpui::div().into_any_element();
        };
        let pos = self.tip_pos.unwrap_or_else(|| gpui::point(px(0.0), px(0.0)));

        // 气泡尺寸估算：中文按 ~13px/字、等宽拉丁按 ~7px/字。
        // tooltip 文字都很短，估算够用；估大一点没坏处。
        let est_w = text
            .chars()
            .map(|c| if c.is_ascii() { 7.0 } else { 13.0 })
            .sum::<f32>()
            + 24.0; // 左右内边距
        const GAP: f32 = 14.0;
        const EST_H: f32 = 26.0;

        // 水平方向**以光标为中心**，而不是固定往右偏 14px。
        //
        // 早先是 `x = pos.x + GAP`，气泡的左沿永远比鼠标靠右一截；
        // 标题栏右侧那排按钮（视图切换、保存、设置）本来就贴着窗口右边，
        // 于是气泡要么被翻到左边（跳变），要么整体看起来「偏了」。
        // 居中之后气泡正好压在按钮下方，偏移感消失。
        let mut x = f32::from(pos.x) - est_w / 2.0;
        // 垂直方向放在光标**下方**一点，不压住鼠标
        let mut y = f32::from(pos.y) + GAP;

        // 边界保护：窗口宽度拿不到（`on_hover` 只给位置），用
        // `viewport_width` 兜底 —— 它在渲染期由 window 尺寸更新，
        // 比早先写死的 1200 靠谱。
        let win_w = if self.content_area_width > 1.0 {
            self.content_area_width + if self.sidebar { self.sidebar_w } else { 0.0 }
        } else {
            1200.0
        };
        if x + est_w > win_w - 4.0 {
            x = (win_w - est_w - 4.0).max(4.0);
        }
        if x < 4.0 {
            x = 4.0;
        }
        if y + EST_H > 760.0 {
            y = (f32::from(pos.y) - EST_H - GAP).max(4.0);
        }

        gpui::div()
            .absolute()
            .left(px(x))
            .top(px(y))
            // 浮层**不挂任何 handler**，所以不吃鼠标事件 —— 气泡出现在
            // 光标附近时不会把底层按钮的 hover 打断、造成气泡闪烁。
            .child(
                gpui::div()
                    .px(px(10.0))
                    .h(px(26.0))
                    .flex()
                    .items_center()
                    .rounded_md()
                    // 配色走主题 token，**深浅不同**：
                    // 深色下是深灰浮岛（靠投影从深色页面浮起）；
                    // 浅色下是白底深字（与 toast / 设置面板统一）。
                    .bg(crate::theme_bridge::hsla(self.theme.tooltip_bg))
                    .text_color(crate::theme_bridge::hsla(self.theme.tooltip_fg))
                    // 描边：浅色主题下白色气泡与 `#FCFCFA` 页面只差
                    // 1.03:1，没有这条线边界就看不出来。深色下几乎
                    // 不可见，留着无害。
                    .border_1()
                    .border_color(crate::theme_bridge::hsla(self.theme.tooltip_border))
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .font_family(self.fonts.body.family.clone())
                    .whitespace_nowrap()
                    .shadow_lg()
                    .child(text)
                    .with_animation(
                        "tip-fade-overlay",
                        gpui::Animation::new(std::time::Duration::from_millis(120)),
                        |d, delta| d.opacity(delta),
                    ),
            )
            .into_any_element()
    }

    /// 瞬态提示（toast）：**右上角**，会自动消失，带关闭按钮。
    ///
    /// ## 位置为什么是右上角
    ///
    /// 用户原话「请把轻提示改为右上角，而不是中间」。上一次改动把它从
    /// 「贴左边」修到了居中（见旧注释里的 `w_full` 坑），但居中的问题
    /// 不只是位置：它悬在**正文正中间**，遮住的就是用户正在读的那行字；
    /// 而且居中盒子宽度随文案变化，每次弹出都在视线中央晃一下。右上角
    /// 是标题栏右侧按钮区（视图模式 / 保存 / 菜单）的正下方，视线不需要
    /// 离开顶部，正文一个字都不盖。
    ///
    /// ## 定位写法（这里踩过坑，别改回去）
    ///
    /// 用 `.absolute().top(..).right(..)`，**没有** `left_0()`、**没有**
    /// `w_full()`、**没有** `justify_center()`：
    ///
    /// * 旧写法是 `left_0() + right_0() + w_full() + justify_center()`。
    ///   `left_0() + right_0()` 本身**不会**把盒子撑到父宽（它缩到内容宽），
    ///   必须靠 `w_full()` 补 —— 而 `w_full()` 一旦在，盒子就横贯整个
    ///   窗口，哪怕内容贴右，它仍然**整行命中**，会让下面的元素收不到
    ///   事件（虽然 toast 自己没挂 handler，但多一层满宽盒子没必要）。
    /// * 只写 `right(..)` 时盒子宽度由内容决定、右边缘贴住 —— 这正是
    ///   我们要的，而且不依赖 `w_full` 这个易忘的补丁。
    ///
    /// ## 纵向为什么是 40px
    ///
    /// 标题栏高 34px（`TITLEBAR_H`），toast 顶边 40px 就留了 6px 间隙，
    /// 盖不到任何按钮。再往上就会压住标题栏的保存 / 菜单按钮。
    ///
    /// 横向贴 12px：与标题栏右侧按钮组的内边距同一档，视觉上对齐。
    ///
    /// ## 为什么不在 hover 时出现
    ///
    /// 悬停提示是 tooltip 的活（而且 tooltip 会跟着鼠标跑）。
    /// toast 只对**已完成的动作**做确认 —— 「模式已切到阅读」这类
    /// 信息是一次性的，跟手指走反而打扰。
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
            .top(px(TOAST_TOP))
            // 右边距与标题栏右侧按钮组的 padding 一致，toast 的右边缘
            // 正好落在菜单按钮的右边缘下方 —— 一眼看得出它属于「右侧」。
            .right(px(TOAST_RIGHT))
            // **不要**再加 `left_0()` / `w_full()` / `justify_center()`。
            // 见函数头注释：它们是为了「横贯整行再居中」而存在的，
            // 现在靠 `right()` 已经贴右，加回来反而多一层满宽盒子。
            //
            // toast **不吃鼠标事件**（只有关闭按钮吃），所以正文被盖住时
            // 照样能选到下面的文字；同时也避免挡住 tooltip 的 hover。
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
                    // 进场动效：淡入 + 从上方滑入 8px。
                    //
                    // `delta` 由 gpui 在动画期间从 0 插值到 1，所以
                    // `1.0 - delta` 就是「还没走完的距离」。
                    // 出场动画没法在同一元素上做两段（gpui 的动画是
                    // 单向的），所以消失是即时的 —— 但消失本是次要的，
                    // 进场顺滑就已经达到了「UI 要有动效」的要求。
                    .with_animation(
                        "toast-slide-in",
                        gpui::Animation::new(std::time::Duration::from_millis(160)),
                        |d, delta| {
                            d.opacity(delta)
                                // 注意这里是负 margin：从上面 8px 滑下来
                                .mt(px(-8.0 * (1.0 - delta)))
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
