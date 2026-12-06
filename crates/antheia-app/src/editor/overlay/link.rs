//! 链接：光标处链接、编辑气泡、Alt 点击打开、悬停提示与锚点跳转。

use super::*;

impl Editor {
    /// 光标所在的链接（若在 `[文字](url)` 的圆括号区间内）。
    ///
    /// 从**上一帧的行内 spans** 反查，不自己扫文档 —— 这是「一次解析」
    /// 原则：pulldown 已判定这是链接，我们只需要它的位置。
    pub(crate) fn link_at_caret(&self) -> Option<crate::link::LinkSpan> {
        // 直接从源码找：往前最近的 `[`，配对 `](`，再配对 `)`。
        // 不从 inline spans 反查 —— 那要先找到块再取 spans，
        // 而链接的判定（pulldown 已做）与手工扫描在这里等价，
        // 少两次查表。
        let caret = self.doc.selection().head;
        let r = caret_range(self);
        let text = self.doc.source_range(r.clone());
        let after = text.find("](")?;
        // parse_at 收的是 `(` 的位置（它自己剥括号）—— `after` 是 `]` 的
        // 位置，+1 才是 `(`。早先的 `after + 1 + 1` 恒差一，
        // Ctrl+Shift+K 从模块拆分那次起就再没打开过（无头测试
        // editing_a_titled_link_keeps_the_title 第一次按就抓住了）。
        crate::link::parse_at(&text, after + 1)
            .filter(|_| r.start <= caret && caret <= r.end)
    }

    /// 打开链接编辑浮层。
    pub(crate) fn open_link_popup(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(link) = self.link_at_caret() else {
            return false;
        };
        // 草稿：url + title 都带上。只写 url 会让 title 静默丢失
        let draft = match &link.title {
            Some(t) => format!("{} \"{}\"", link.url_text, t),
            None => link.url_text.clone(),
        };
        self.link_popup = Some((caret_range(self), draft));
        cx.notify();
        true
    }

    /// 关闭浮层（不保存）。
    pub(crate) fn close_link_popup(&mut self, cx: &mut Context<Self>) {
        if self.link_popup.take().is_some() {
            cx.notify();
        }
    }

    /// 测试专用：直接写入浮层草稿（生产路径走按键事件）。
    #[cfg(test)]
    pub(crate) fn set_link_draft(&mut self, text: String) {
        if let Some((_, draft)) = &mut self.link_popup {
            *draft = text;
        }
    }

    /// 提交草稿：改写文档里那个链接的 url/title。
    pub(crate) fn submit_link_popup(&mut self, cx: &mut Context<Self>) {
        let Some((range, draft)) = self.link_popup.clone() else {
            return;
        };
        self.link_popup = None;
        let text = draft.trim().to_string();
        if text.is_empty() {
            cx.notify();
            return;
        }
        // 只替换 `(...)` 内部（保留 `[文字]` 与定界符）
        let old = self.doc.source_range(range.clone());
        let Some(open) = old.find("](") else {
            cx.notify();
            return;
        };
        let close = old.rfind(')');
        let Some(close) = close else {
            cx.notify();
            return;
        };
        if open + 2 > close {
            cx.notify();
            return;
        }
        let inner = open + 2..close;
        // 新 inner：拆出 url 与标题，**只对 url** 做 `<...>` 包裹。
        //
        // 早先把整段草稿判「含空格就包裹」—— 而带标题的草稿天生是
        // `url "标题"`（含空格），于是被写成 `<url "标题">`，
        // 链接直接坏掉（BACKLOG P3）。
        let (url_part, title_part) = split_draft_url_title(&text);
        let url = wrap_url_if_spaced(url_part);
        let new_inner = match title_part {
            Some(t) => format!("{url} \"{t}\""),
            None => url,
        };
        let mut new_text = String::with_capacity(old.len());
        new_text.push_str(&old[..inner.start]);
        new_text.push_str(&new_inner);
        new_text.push_str(&old[inner.end..]);
        self.doc.replace(range.start, range.end, &new_text);
        self.after_edit(cx);
        cx.notify();
    }

    /// 把当前选区包成一个链接（BACKLOG S2）。
    ///
    /// 早先只有「编辑**已有**链接」的浮层，没有任何「新建链接」的入口 ——
    /// 想加链接只能手打 `[文字](url)`，还得自己记语法。
    ///
    /// 做法：直接写成 `[选区文字](url)`（`url` 是字面占位），把 `url`
    /// 选中并打开浮层。填地址走的是**已有的**那条编辑路径，提交逻辑
    /// 不用分叉；用户直接键入就能覆盖掉占位。
    ///
    /// 返回 `false` 表示没有选区，调用方自己决定要不要提示。
    pub(crate) fn linkify_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let r = self.doc.selection().range();
        if r.is_empty() {
            return false;
        }
        // 选区里的换行会破坏行内链接语法 —— 换成空格
        let text = self.doc.source_range(r.clone()).replace(['\n', '\r'], " ");
        let ins = format!("[{text}](url)");
        let a = self.doc.snap_offset(r.start);
        let b = self.doc.snap_offset(r.end.max(a));
        self.doc.replace(a, b, &ins);
        // 光标选中 `url` 这三个字节，键入即覆盖
        let url_start = a + 1 + text.len() + 2; // "[" + 文字 + "]("
        let url_end = url_start + 3; // "url"
        self.doc.set_selection_raw(Selection {
            anchor: url_start,
            head: url_end,
        });
        self.after_edit(cx);
        self.open_link_popup(cx);
        cx.notify();
        true
    }

    /// Alt / Ctrl+点击打开链接（BACKLOG S1）。返回 `true` 表示点在链接上、
    /// 已经交给系统打开了（调用方据此不再把这次点击当定位用）。
    ///
    /// 命中判定用**行内扫描**而不是 `link_at_caret`：后者要的是「光标所在
    /// 位置的那个链接」，而这里的位置来自鼠标，文档里还没有对应光标。
    ///
    /// 引用标注（`[^1]`）与脚注定义也是 Ctrl+点击 = 跳转（双向，见
    /// `footnote_jump_target` 的测试）；`#锚点` 跳到 slug 相同的标题。
    pub(crate) fn open_link_at_point(
        &mut self,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        let off = self.offset_for_point(pos);
        // 引用标注 / 脚注定义：`[^id]`，双向跳
        if self.point_in_footnote_span(off)
            && let Some(target) = self.doc.footnote_jump_target(off)
        {
            self.jump_to_offset(target, cx);
            return true;
        }
        let Some((_, url)) = self.link_target_at(off) else {
            return false;
        };
        let dir = self.path.as_deref().and_then(std::path::Path::parent);
        match crate::link::classify(&url, dir) {
            // `#anchor` 是站内锚点，浏览器语义是「跳到本页某个标题」：
            // slug 匹配大纲里的标题，命中就把光标跳过去。
            LinkTarget::Anchor(anchor) => {
                if !self.jump_to_anchor(&anchor, cx) {
                    self.show_toast("没有找到锚点对应的标题", ToastKind::Warning, cx);
                }
            }
            // 本地 Markdown：在新标签里打开（已开着就切过去）。
            LinkTarget::Markdown { path, .. } => {
                if path.is_file() {
                    self.open_in_new_tab(path, cx);
                } else {
                    self.show_toast(format!("找不到文件：{}", path.display()), ToastKind::Error, cx);
                }
            }
            LinkTarget::LocalFile(path) => {
                if let Err(why) = crate::opener::open_external(&path.to_string_lossy()) {
                    self.show_toast(why, ToastKind::Error, cx);
                }
            }
            LinkTarget::Web(url) => {
                if let Err(why) = crate::opener::open_external(&url) {
                    self.show_toast(why, ToastKind::Error, cx);
                }
            }
        }
        true
    }

    /// 指针移动：悬停到链接上时记下它，好画「Alt+点击打开」提示。
    ///
    /// `offset_for_point` 总会给出**最近**的偏移（指针在行尾空白、甚至
    /// 侧栏上也一样），所以还要求那个偏移的光标几何真的贴着指针：
    /// 横向一个字宽、纵向在行内。分栏模式下左侧是源码，不提示；有浮层
    /// （菜单、面板、设置）盖着正文时也不提示。
    pub(crate) fn update_link_hover(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let covered = self.context_menu.is_some()
            || self.palette.open
            || self.show_settings
            || self.overflow_menu_open;
        let hit = (self.view_mode != ViewMode::Split && !covered)

            .then(|| self.offset_for_point(pos))
            .filter(|&off| {
                crate::doc_view::caret_geom(&self.rows, off).is_some_and(|g| {
                    let r = g.rect;
                    (r.origin.x - pos.x).abs() <= px(LINK_HOVER_SLOP)
                        && pos.y >= r.origin.y
                        && pos.y <= r.origin.y + r.size.height
                })
            })
            .and_then(|off| self.link_target_at(off))
            .map(|(range, _)| range);
        let same = match (&self.link_hover, &hit) {
            (Some((a, _)), Some(b)) => a == b,
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.link_hover = hit.map(|r| (r, pos));
            cx.notify();
        }
    }

    /// 悬停提示「Alt+点击打开」：指针下方一点，悬停期间不跟着指针抖。
    pub(crate) fn render_link_hint(&self) -> Option<gpui::AnyElement> {
        let (_, at) = self.link_hover.as_ref()?;
        if self.link_popup.is_some() {
            return None;
        }
        let theme = &self.theme;
        Some(
            gpui::div()
                .absolute()
                .left(at.x + px(10.0))
                .top(at.y + px(18.0))
                .px(px(8.0))
                .h(px(24.0))
                .flex()
                .items_center()
                .rounded(px(theme.radius_sm))
                .bg(crate::theme_bridge::hsla(theme.tooltip_bg))
                .text_color(crate::theme_bridge::hsla(theme.tooltip_fg))
                .border_1()
                .border_color(crate::theme_bridge::hsla(theme.tooltip_border))
                .text_size(px(12.0))
                .whitespace_nowrap()
                .shadow_md()
                .child("Alt+点击打开")
                .with_animation("link-hint", crate::motion::enter(), |d, t| d.opacity(t))
                .into_any_element(),
        )
    }

    /// `off` 是否落在**引用标注 / 脚注定义**（`[^id]`）里。行内扫描，
    /// 与 [`Self::link_target_at`] 同一套理由：链接语法不跨行，扫一行够。
    fn point_in_footnote_span(&self, off: usize) -> bool {
        let Some(li) = self.doc.line_index_of(off) else {
            return false;
        };
        let line = self.doc.line_range(li);
        let text = self.doc.source_range(line.clone());
        let mut i = 0usize;
        while let Some(rel) = text[i..].find("[^") {
            let s = i + rel;
            let Some(close) = text[s + 2..].find(']') else {
                break;
            };
            let e = s + 2 + close + 1;
            if off < line.start + e {
                return off >= line.start + s;
            }
            i = e;
        }
        false
    }

    /// 跳转到指定源码偏移（光标落位 + 平滑滚动跟随）。脚注/锚点跳转
    /// 共用，滚动走既有的 （含光标吸出块首标记）。
    fn jump_to_offset(&mut self, target: usize, cx: &mut Context<Self>) {
        let at = self.doc.floor_boundary(target);
        self.doc.set_selection_raw(Selection::caret(at));
        self.scroll_to_offset(at, cx);
        self.reset_caret_blink();
        cx.notify();
    }

    /// 跳到 slug 相同的标题（`#站内锚点`）。匹配规则仿 GitHub：
    /// 小写、空白折叠成 `-`、其余标点丢弃（中文保留）。
    fn jump_to_anchor(&mut self, anchor: &str, cx: &mut Context<Self>) -> bool {
        let want = slugify(anchor);
        let target = self
            .outline
            .iter()
            .find(|it| slugify(&it.title) == want)
            .map(|it| it.offset);
        match target {
            Some(t) => {
                self.jump_to_offset(t, cx);
                true
            }
            None => false,
        }
    }

    /// 找出 `off` 落在哪个链接上，返回它在源码里的区间（`[` 到 `)`）
    /// 与解码后的 **url**（不是链接文字）。
    ///
    /// 只在 `off` 所在的那一行里找：链接语法不允许跨行，扫一行就够，
    /// 也不会把相邻两行的 `[...]` 误配成一对。
    ///
    /// 区间用「`[` … 闭合 `)`」自己量，url/title 的解析交给
    /// [`crate::link::parse_at`] —— 转义、尖括号、title 那些规则只在
    /// 那一处维护，不在这里重写一遍。
    pub(crate) fn link_target_at(&self, off: usize) -> Option<(std::ops::Range<usize>, String)> {
        let line = self.doc.line_index_of(off)?;
        let line_range = self.doc.line_range(line);
        let start = line_range.start;
        let text = self.doc.source_range(line_range);
        let base = off.saturating_sub(start);
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] != b'[' {
                i += 1;
                continue;
            }
            // `[` 之后要找 `](`：中间的链接文字里不允许出现未转义的 `]`
            let Some(rel) = text[i + 1..].find("](") else {
                return None;
            };
            let after_bracket = i + 1 + rel + 1;
            let Some(span) = crate::link::parse_at(&text, after_bracket) else {
                i += 1;
                continue;
            };
            // url 到下一个 `)` 为止（`parse_at` 已经认过转义，这里
            // 用同样的规则找到闭合位置）
            let close = closing_paren(&text, after_bracket + 1)?;
            if base >= i && base <= close {
                return Some((start + i..start + close + 1, span.url_text));
            }

            i = close;
        }
        None
    }
}

/// 从 `from`（`(` 之后）往后找闭合的 `)`，跳过 `\)` 与 `<...>` 内部。
pub(crate) fn closing_paren(text: &str, from: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = from;
    let mut in_angle = bytes.get(i) == Some(&b'<');
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'>' if in_angle => {
                in_angle = false;
                i += 1;
            }
            b')' if !in_angle => return Some(i),
            b'(' if !in_angle => return None,
            _ => i += 1,
        }
    }
    None
}

/// GitHub 风格的标题 slug：小写、空白折叠成 `-`、丢掉字母/数字/中文
/// 以外的字符。`#站内锚点` 与大纲标题用同一个函数比对，两边永不分叉。
pub(crate) fn slugify(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_dash = true; // 行首的连字符去掉
    for ch in s.chars() {
        let c = ch.to_lowercase().next().unwrap_or(ch);
        if c.is_alphanumeric() {
            // 中文/字母/数字保留（to_lowercase 对中文是恒等）
            out.push(c);
            last_dash = false;
        } else if c.is_whitespace() || c == '-' || c == '_' {
            if !last_dash {
                out.push('-');
                last_dash = true;
            }
        }
        // 其余标点丢弃
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}
