//! 输入辅助：自动配对、智能标点、光标矩形与纵向移动目标列。

use super::*;

/// 某个字节偏移处的光标矩形（窗口坐标）。候选窗定位与滚动跟随都用它。
impl Editor {
    /// 自动配对总开关。仅在可编辑模式下生效。
    pub(crate) fn auto_pair_enabled(&self) -> bool {
        self.settings.auto_pair && self.view_mode != ViewMode::Read
    }

    /// 智能标点：把刚敲下的字符连同前面几个字节一起换成规范符号。
    ///
    /// 返回 `true` 表示已处理（调用方直接 return）。
    ///
    /// ## 为什么在 `auto_pair` 之前跑
    ///
    /// `smart_quote` 会把 `"` 换成单个弯引号，而中文写作要的是一对；
    /// 让这里先看到原始 `"` 才能给对。非中文上下文返回 `false`，
    /// 控制权交回 `auto_pair`，英文段落的行为与以前完全一致。
    ///
    /// ## 只在 `insert_text_in_range` 的单字符路径调用
    ///
    /// 粘贴、输入法整词上屏、撤销重做都**不该**走这里 —— 那些是
    /// 「用户已经决定要这段文本」，再去改标点就是篡改。
    pub(crate) fn apply_smart_punct(
        &mut self,
        typed: char,
        at: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.settings.smart_punct || !self.is_editable() {
            return false;
        }
        // 代码块 / front matter 里一个标点都不能换：那里是字面量。
        if !self.smart_quote_allowed(at) {
            return false;
        }

        // ── 引号：中文上下文给一对 ────────────────────
        //
        // 只在**成对**场合替换。`auto_pair::smart_quote` 已经把半角引号
        // 换成左右之一了，但中文里更常见的是「敲一下就想要一对」。
        // 这两条不冲突：那边处理的是「想要单个弯引号」，这里只在
        // 中文上下文接管。
        if typed == '"' && crate::auto_pair::pairing(typed, None, false).is_none() {
            let prev = self.char_before(at);
            if let Some((open, close)) = crate::smart_punct::cjk_quotes(prev) {
                let mut s = String::with_capacity(8);
                s.push(open);
                s.push(close);
                self.doc.replace(at, at, &s);
                // 光标停在一对引号中间
                let caret = at + open.len_utf8();
                self.doc.set_selection_raw(Selection {
                    anchor: caret,
                    head: caret,
                });
                self.doc.end_undo_group();
                self.after_edit(cx);
                return true;
            }
            return false;
        }

        // ── 破折号 / 省略号：吃掉前面的字符一起换 ────────
        //
        // 需要看光标前最多 3 个字节（`--` 是 2 个，`..` 是 2 个）。
        // 往回 3 字节可能切进汉字 / emoji 中间：向前取整到字符边界，
        // 否则 `source_range` 拿不到这段（小文档返回空、大文档 rope 切片
        // panic），中文后面打 `---` / `...` 就永远不变破折号 / 省略号。
        let back_from = self.doc.floor_boundary(at.saturating_sub(3));
        let before = self.doc.source_range(back_from..at).into_owned();
        // 独立分隔线优先于智能破折号；CommonMark 允许最多三个前导空格。
        if typed == '-' && before.ends_with("--") {
            let line_start = self.doc.line_range(at).start;
            let prefix = self.doc.source_range(line_start..at);
            let indent = prefix.strip_suffix("--").unwrap();
            if indent.len() <= 3 && indent.bytes().all(|b| b == b' ') {
                return false;
            }
        }
        let Some(rep) = crate::smart_punct::replacement(typed, &before) else {
            return false;
        };
        // 前 `rep.back` 个字节 + 刚敲下的这一个，一起换成一个字符
        let from = at - rep.back;
        let mut s = String::with_capacity(4);
        s.push(rep.with);
        self.doc.replace(from, at, &s);
        self.doc.end_undo_group();
        self.after_edit(cx);
        true
    }

    /// 智能引号不能在代码块 / front matter 里改 —— 那里的引号是字面量。
    pub(crate) fn smart_quote_allowed(&self, offset: usize) -> bool {
        self.doc.block_doc().blocks.iter().all(|b| {
            !(b.src.contains(&offset)
                && matches!(
                    b.kind,
                    antheia_markdown::BlockKind::CodeBlock { .. }
                        | antheia_markdown::BlockKind::FrontMatter
                ))
        })
    }

    /// 光标前一个字符（UTF-8）。`offset` 是字节位置。
    pub(crate) fn char_before(&self, offset: usize) -> Option<char> {
        if offset == 0 {
            return None;
        }
        // 往上最多回退 4 个字节（UTF-8 单字符最长 4 字节）
        let start = offset.saturating_sub(4);
        self.doc.source_range(start..offset).chars().next_back()
    }

    /// 光标后一个字符。`offset` 是字节位置。
    pub(crate) fn char_at(&self, offset: usize) -> Option<char> {
        let end = (offset + 4).min(self.doc.len());
        if end <= offset {
            return None;
        }
        self.doc.source_range(offset..end).chars().next()
    }

    /// IME 候选框 / 表格菜单的锚点：光标矩形，**钳在用户看得见的地方**。
    ///
    /// 与绘制共用 [`crate::doc_view::caret_geom`]（引用带借缩进、表格
    /// 横向滚动与裁剪都在那里），不另算一份。表格里滚出裁剪框的光标钳到
    /// 表格可见边；光标行滚出视口（或根本不在本帧画的行里）时钳到视口
    /// 上 / 下沿 —— 候选窗贴着编辑区边缘，而不是落在屏幕外或左上角。
    pub fn caret_rect_at(&self, offset: usize) -> Option<Bounds<Pixels>> {
        let (first, last) = (self.rows.first()?, self.rows.last()?);
        let mut rect = match crate::doc_view::caret_geom(&self.rows, offset) {
            Some(g) => {
                let mut r = g.rect;
                if let Some(clip) = g.clip {
                    r.origin.x = r.origin.x.clamp(clip.left(), clip.right() - r.size.width);
                }
                r
            }
            None => {
                let row = if offset < first.box_.src_start { first } else { last };
                Bounds::new(
                    point(px(row.box_.text_left), px(row.box_.y_top)),
                    gpui::size(px(crate::doc_view::CARET_W), px(row.box_.line_height)),
                )
            }
        };
        let top = px(self.content_top_y());
        let bottom = top + px(self.viewport_height) - rect.size.height;
        rect.origin.y = rect.origin.y.clamp(top, bottom.max(top));
        Some(rect)
    }

    /// 光标还停在上次 ↑/↓ 的落点上（文档也没改）时，那次记住的目标。
    pub(crate) fn live_vertical_goal(&self, head: usize) -> Option<VerticalGoal> {
        self.vertical_goal
            .filter(|g| g.at == head && g.revision == self.doc.revision())
    }

    pub(crate) fn remember_vertical_goal(&mut self, x: f32, at: usize, line: usize) {
        self.vertical_goal = Some(VerticalGoal { x, at, revision: self.doc.revision(), line });
    }
}
