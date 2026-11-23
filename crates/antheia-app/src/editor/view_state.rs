//! 视图状态：主题、字数统计、视图模式、侧栏、项目搜索、命令面板、滚动。
//!
//! ## 共同点
//!
//! 这里改的全是「怎么看」而不是「写了什么」：没有一行改动 `doc` 的正文。
//! 把它们聚在一起，`mod.rs` 里剩下的就是纯粹的编辑内核 —— 想让一个功能
//! 影响文档内容，它就不会落在这份文件里。
//!
//! ## 哪些会连带触发重排
//!
//! - 视图模式切到分屏 / 只读：正文可用宽度变了，折行要重算
//! - 侧栏拖动：同上
//! - 缩放：字号变了，整篇重排
//!
//! 字数统计例外：它看的是源码，与折行无关，所以单独走防抖任务。

use super::*;

impl Editor {
    pub fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        // 起始与**目标**都要记下（目标单独存，见字段注释），
        // 逐帧插值 —— 主题切换不再「啪」一下全屏换色。
        let dark = !self.settings.dark_theme;
        let mut target = crate::theme_bridge::load_theme(dark);
        target.typography = self.theme.typography.clone();
        self.theme_anim = Some((self.theme.clone(), target.clone(), THEME_ANIM_FRAMES));
        self.ensure_theme_anim(cx);
        self.theme = target;
        self.theme_epoch += 1;
        self.schedule_syntax(cx);
        // 主题切换也给一条轻提示。切完之后整个界面都变样了，一句
        // 「已切换到深色 / 浅色」能确认「这是我要的结果」而不是
        // 「我是不是按错了什么」。
        let which = match self.theme.appearance {
            Appearance::Dark => "深色",
            Appearance::Light => "浅色",
        };
        // 主题是持久化项 —— 命令面板和 Ctrl+Shift+T 都走这里，
        // 不写盘的话快捷键切完、重启就回退（BACKLOG P3）。
        // 持久化**目标**而不是 self.theme：动画进行中再按一次时，
        // 渲染层的混合值会把 self.theme 的外观拨回去（t<0.5 时还是
        // 起始外观），按它算方向就错了。target 是动画必然收敛到的终态。
        self.settings.dark_theme = self.theme.appearance == Appearance::Dark;
        crate::session::save(&self.settings);
        self.show_toast(format!("已切换到{}主题", which), ToastKind::Info, cx);
        cx.notify();
    }

    /// 主题动画的帧驱动：16ms 一拍，每拍 notify 一次让 render 重算插值；
    /// 拍到时长已满时再 notify **一次**让 render 画上最终帧，然后收摊。
    pub(super) fn ensure_theme_anim(&mut self, cx: &mut Context<Self>) {
        if self.theme_anim.is_none() || self.theme_anim_task.is_some() {
            return;
        }
        self.theme_anim_task = Some(cx.spawn(async move |this, cx| {
            loop {
                gpui::Timer::after(std::time::Duration::from_millis(16)).await;
                let done = this
                    .update(cx, |e, cx| {
                        let finished = e.theme_anim.is_none();
                        if !finished {
                            cx.notify();
                        }
                        // 收摊必须**无条件**清掉句柄 —— 否则下一轮
                        // toggle 看到「任务还在」就不再排帧，动画停在第 0 帧。
                        if finished {
                            e.theme_anim_task = None;
                        }
                        finished
                    })
                    .ok()
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        }));
    }

    /// 侧栏展开/收起动画的帧驱动：与 `ensure_theme_anim` 同一套模式 ——
    /// ticker 只负责排帧（render 里 notify 不生效），render 每帧把剩余
    /// 帧数往下减，减到 0 清掉动画（那一刻宽度才释放，见 `sidebar_anim`）。
    pub(super) fn ensure_sidebar_anim(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_anim.is_none() || self.sidebar_anim_task.is_some() {
            return;
        }
        self.sidebar_anim_task = Some(cx.spawn(async move |this, cx| {
            loop {
                gpui::Timer::after(std::time::Duration::from_millis(16)).await;
                let done = this
                    .update(cx, |e, cx| {
                        let finished = e.sidebar_anim.is_none();
                        if !finished {
                            cx.notify();
                        }
                        // 收摊必须**无条件**清掉句柄，理由同主题动画。
                        if finished {
                            e.sidebar_anim_task = None;
                        }
                        finished
                    })
                    .ok()
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        }));
    }

    /// 字数统计：编辑后 300ms 去抖，后台线程 O(全文) 计数，
    /// UI 线程只读结果 —— 与语法高亮同一套纪律。
    pub(super) fn schedule_word_stats(&mut self, cx: &mut Context<Self>) {
        if self.word_stats_task.is_some() {
            return;
        }
        self.word_stats_task = Some(cx.spawn(async move |this, cx| {
            gpui::Timer::after(std::time::Duration::from_millis(300)).await;
            this.update(cx, |e, cx| {
                e.word_stats_task = None;
                let rope = e.doc.rope().clone();
                let count = cx.background_executor().spawn(async move {
                    crate::word_stats::count_words(&rope)
                });
                cx.spawn(async move |this, cx| {
                    let stats = count.await;
                    this.update(cx, |e, cx| {
                        e.word_stats = Some(stats);
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            })
            .ok();
        }));
    }

    /// 切换打字机模式（光标行保持垂直居中），并持久化。
    pub fn toggle_typewriter(&mut self, cx: &mut Context<Self>) {
        self.typewriter = !self.typewriter;
        self.settings.typewriter = self.typewriter;
        crate::session::save(&self.settings);
        if self.typewriter {
            self.scroll_caret_into_view(cx);
        }
        cx.notify();
    }

    /// 切换专注模式（非当前段落淡化），并持久化。
    pub fn toggle_focus_mode(&mut self, cx: &mut Context<Self>) {
        self.focus_mode = !self.focus_mode;
        self.settings.focus_mode = self.focus_mode;
        crate::session::save(&self.settings);
        cx.notify();
    }

    /// 发起一次全项目搜索。
    ///
    /// **一定要在后台线程读文件**：一次要读几百个文件，在 UI 线程上做
    /// 会把界面冻住 —— 而这个项目为「输入路径必须快」已经反复打磨过，
    /// 加一个会在 UI 线程扫盘的搜索等于把那些工作全废掉。
    ///
    /// 搜索目录是**当前文档所在目录**；文档没保存过（没有路径）时
    /// 直接给空结果，并让界面显示「先保存文档」而不是假装搜过了。
    pub fn run_project_search(&mut self, cx: &mut Context<Self>) {
        let pattern = self.project_search.input.read(cx).text.clone();
        self.project_search.request += 1;
        let request = self.project_search.request;
        if pattern.is_empty() {
            self.project_search.result = Default::default();
            self.project_search.running = false;
            cx.notify();
            return;
        }
        // 搜索范围（BACKLOG S6）：打开了文件夹就搜整棵树，
        // 否则保持原来的「只扫当前文档同目录」。
        // 「按文件夹组织笔记」是常态 —— 不递归等于搜不到自己
        // 大多数的笔记，但没打开文件夹时也不该突然变重。
        let (dir, scope) = if let Some(root) = self.workspace_root.clone() {
            (root, crate::project_search::SearchScope::Tree)
        } else {
            let Some(dir) = self.path.as_ref().and_then(|p| p.parent()).map(|p| p.to_path_buf())
            else {
                self.project_search.result = Default::default();
                self.project_search.running = false;
                cx.notify();
                return;
            };
            (dir, crate::project_search::SearchScope::Flat)
        };
        // 复用面板里的那几个选项（大小写 / 整词 / 正则），
        // 让「查找」和「项目搜索」对同一个词的理解一致。
        let options = self.search.options;
        self.project_search.running = true;
        self.project_search.result = Default::default();
        self.project_search.task = Some(cx.spawn(async move |this, cx| {
            // 与面板的查找同款防抖：打字过程中不要每个字都扫一次盘
            gpui::Timer::after(std::time::Duration::from_millis(180)).await;
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::project_search::search_dir_in(&dir, &pattern, options, scope)
                })
                .await;
            this.update(cx, |e, cx| {
                // 结果回来晚了就丢掉：用户已经改了查询
                if e.project_search.request != request {
                    return;
                }
                e.project_search.running = false;
                e.project_search.result = result;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// 点开一条项目搜索的命中：打开那个文件，并把光标定位到那一行。
    ///
    /// ⚠️ **不能「先开文件再立刻定位」**：`open_path` 是**异步**的
    /// （文件在后台线程读），调完它之后 `self.doc` 还是**旧文档** ——
    /// 这时按行号定位会落到旧文档上，等新文档装好后光标又被打回行首。
    /// 所以定位要**挂起来**：记下目标行号，等 `install_document`
    /// 装好新文档之后再执行。
    ///
    /// 用行号而不是字节偏移：偏移属于某个文档实例，行号属于文件本身。
    ///
    /// ⚠️ 换文件必须走 `request_file_action`（BACKLOG A1）。直接调
    /// `open_path` 会**绕过未保存检查** —— 用户在项目搜索里点一条命中，
    /// 当前文档的改动就无声没了。`request_file_action` 会先弹「保存/放弃」，
    /// 真的切过去时才由 `perform_file_action` 落到 `open_path`。
    pub fn open_project_hit(
        &mut self,
        hit: &crate::project_search::FileHit,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let path = hit.path.clone();
        let line_no = hit.line_no;
        if self.path.as_ref() == Some(&path) {
            // 已经是当前文档：没有异步加载，可以立刻定位
            self.pending_goto_line = None;
            self.goto_line(line_no, cx);
        } else {
            self.pending_goto_line = Some(line_no);
            self.request_file_action(FileAction::Open(path), window, cx);
            // 不在这里等：`install_document` 会消费 `pending_goto_line`
        }
    }

    /// 把光标移到第 `line_no` 行（1 起）的行首。
    pub fn goto_line(&mut self, line_no: usize, cx: &mut Context<Self>) {
        let layout = self.doc.layout();
        let idx = line_no.saturating_sub(1).min(layout.lines.len().saturating_sub(1));
        let Some(plan) = layout.lines.get(idx) else {
            return;
        };
        let offset = plan.src.start;
        self.doc.set_selection_raw(Selection::caret(offset));
        self.caret_anim.snap();
        self.scroll_caret_into_view(cx);
        cx.notify();
    }

    /// 显式设置外观；相同时不动（设置面板的两个按钮共用它）。
    pub fn set_appearance(&mut self, want: Appearance, cx: &mut Context<Self>) {        if self.theme.appearance != want {
            self.toggle_theme(cx);
        }
    }

    /// 打开 / 关闭命令面板（Ctrl+K）。打开时清空查询、按主题配色输入框、
    /// 把焦点交给它 —— Esc 与点击空白都会把焦点还给正文。
    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.open {
            self.palette.close();
            self.focus.focus(window);
            cx.notify();
            return;
        }
        let theme = self.theme.clone();
        self.palette.query.update(cx, |f, cx| {
            f.set_text(String::new(), cx);
            // 占位符只说要输入什么。**不写 Esc/回车怎么操作** ——
            // 把快捷键当说明书贴在界面上，用户需要时不会去读那里，
            // 不需要时又占掉输入框的文字空间。
            f.set_placeholder("输入命令…", cx);
            f.color = crate::theme_bridge::hsla(theme.text);
            f.background = crate::theme_bridge::hsla(theme.bg);
        });
        self.palette.open();
        self.palette.query.read(cx).focus.focus(window);
        cx.notify();
    }

    /// 快速打开（Ctrl+P）：命令面板的文件模式。
    pub fn open_quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.open {
            self.palette.close();
            self.focus.focus(window);
            cx.notify();
            return;
        }
        // 文件列表跟着目录走：打开面板时刷新一次
        self.refresh_sidebar();
        let theme = self.theme.clone();
        self.palette.query.update(cx, |f, cx| {
            f.set_text(String::new(), cx);
            f.set_placeholder("输入文件名…", cx);
            f.color = crate::theme_bridge::hsla(theme.text);
            f.background = crate::theme_bridge::hsla(theme.bg);
        });
        self.palette.open_files();
        self.palette.query.read(cx).focus.focus(window);
        cx.notify();
    }

    pub fn toggle_view(&mut self, cx: &mut Context<Self>) {
        let next = match self.view_mode {
            ViewMode::Edit => ViewMode::Source,
            ViewMode::Source => ViewMode::Split,
            ViewMode::Split => ViewMode::Read,
            ViewMode::Read => ViewMode::Edit,
        };
        self.set_view(next, cx);
    }

    pub fn set_view(&mut self, m: ViewMode, cx: &mut Context<Self>) {
        if self.view_mode == m {
            return;
        }
        self.view_mode = m;
        // 关键：把视图状态同步给排版层。
        // 不做这一步的话，切视图只是改了个标签。
        self.doc.set_show_all_markers(m == ViewMode::Source);
        self.doc.set_read_only(matches!(m, ViewMode::Read | ViewMode::Split));
        self.scroll_follow_pending = false;
        self.cancel_scroll_anim();
        // 切视图时鼠标可能还按着，但左栏已经不是刚才那个左栏了 ——
        // 残留的拖选会把后续移动都解释成「在源码窗里选字」。
        self.source_selecting = false;
        // 视图也是持久化项：重启后回到上次的视图
        self.settings.view_mode = match m {
            ViewMode::Edit => "edit",
            ViewMode::Source => "source",
            ViewMode::Split => "split",
            ViewMode::Read => "read",
        }
        .into();
        crate::session::save(&self.settings);
        self.reset_caret_blink();
        // 切视图给一条轻提示。用户原来是靠标题栏文字标签知道自己在
        // 哪个模式，现在换成图标了 —— 不给反馈就等于看不出切没切。
        // tooltip 那套不适用于这里：它跟着鼠标跑、而且会超时消失，
        // 切完模式鼠标常常已经挪走了。
        let label = m.label();
        self.show_toast(format!("已切换到{}视图", label), ToastKind::Info, cx);
    }
}
