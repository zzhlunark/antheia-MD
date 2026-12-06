//! 给外壳用的接口：读写正文、保存状态、大纲、查找高亮、剪贴板与格式命令。
//!
//! 外壳（标题栏、右键菜单、命令面板）与键盘走同一组方法，保证同一操作多个入口行为一致。

use std::ops::Range;

use antheia_engine::Mark;
use antheia_engine::text::Selection;
use antheia_md::Block;

use crate::editor::DocEditor;

/// 大纲中的一项。
#[derive(Debug, Clone, PartialEq)]
pub struct Heading {
    /// 级别 1–6。
    pub level: u8,
    /// 标题文字。
    pub title: String,
    /// 标题在原文中的起点。
    pub at: usize,
}

impl DocEditor {
    /// 全文。
    pub fn text(&self) -> String {
        self.engine.buffer().text()
    }

    /// 记为已保存（之后的改动才算未保存）。
    pub fn mark_saved(&mut self) {
        self.engine.history().seal();
        self.saved_gen = self.engine.buffer().generation();
    }

    /// 字数（中文按字、英文按词）。
    pub fn word_count(&self) -> usize {
        let text = self.engine.buffer().text();
        antheia_md::words::count([text.as_str()])
    }

    /// 光标所在行列（从 1 起）。
    pub fn caret_line_col(&self) -> (usize, usize) {
        let b = self.engine.buffer();
        let head = b.selection().head;
        let line = b.line_of(head);
        let start = b.line_range(line).start;
        (line + 1, b.slice(start..head).chars().count() + 1)
    }

    /// 大纲：所有顶层标题。
    pub fn outline(&self) -> Vec<Heading> {
        let parsed = self.engine.parsed();
        parsed
            .blocks
            .iter()
            .zip(&parsed.ranges)
            .filter_map(|(b, r)| match b {
                Block::Heading(level, inline) => {
                    Some(Heading { level: *level, title: inline.text.trim().to_string(), at: r.start })
                }
                _ => None,
            })
            .collect()
    }

    /// 把光标放到 `at` 并滚进视口。
    pub fn reveal(&mut self, at: usize) {
        self.engine.set_selection(Selection::caret(at.min(self.engine.buffer().len())));
        self.touched(false);
    }

    /// 跳到 `at`（大纲里点的标题）：光标放过去，那一行滑到视口上部。
    pub fn jump_to(&mut self, at: usize) {
        let at = at.min(self.engine.buffer().len());
        self.engine.set_selection(Selection::caret(at));
        self.goal_x = None;
        self.caret.poke();
        let goal = self.engine.laid().and_then(|l| l.point_of(at)).map(|p| p.1 + crate::editor::PAD_TOP - self.viewport_h * 0.12);
        match goal {
            Some(goal) if !antheia_theme::motion::reduced() => self.glide = Some((goal.max(0.0), std::time::Instant::now(), self.scroll_y)),
            Some(goal) => self.scroll_y = goal.max(0.0),
            None => self.follow = true,
        }
        self.revision += 1;
    }

    /// 正在读的位置：视口上部那一块在原文中的起点（大纲据此高亮当前标题）。
    pub fn reading_at(&self) -> usize {
        let Some(laid) = self.engine.laid() else { return 0 };
        // 滑向某处的途中按终点算，高亮不会一路闪过中间的标题。
        let scroll = self.glide.map_or(self.scroll_y, |g| g.0);
        let y = scroll - crate::editor::PAD_TOP + self.viewport_h * 0.2;
        let i = laid.tops.partition_point(|t| *t <= y).saturating_sub(1);
        laid.ranges.get(i).map_or(0, |r| r.start)
    }

    /// 选中 `range` 并滚进视口。
    pub fn select_range(&mut self, range: Range<usize>) {
        self.engine.set_selection(Selection::new(range.start, range.end));
        self.touched(false);
    }

    /// 设置查找命中的高亮。
    pub fn set_highlights(&mut self, ranges: Vec<Range<usize>>) {
        self.highlights = ranges;
        self.revision += 1;
    }

    /// 把 `range` 替换为 `text`（一步撤销）。
    pub fn replace_range(&mut self, range: Range<usize>, text: &str) {
        self.engine.set_selection(Selection::new(range.start, range.end));
        self.engine.insert_text(text);
        self.touched(false);
    }

    /// 复制选区。
    pub fn copy(&mut self) {
        let sel = self.engine.buffer().selection();
        if !sel.is_empty() {
            cpui::clipboard::set_text(&self.engine.buffer().slice(sel.range()));
        }
    }

    /// 剪切选区。
    pub fn cut(&mut self) {
        if self.engine.buffer().selection().is_empty() {
            return;
        }
        self.copy();
        self.engine.insert_text("");
        self.touched(false);
    }

    /// 粘贴纯文本。
    pub fn paste(&mut self) {
        if let Some(text) = cpui::clipboard::text() {
            self.engine.insert_text(&text.replace("\r\n", "\n"));
            self.touched(false);
        }
    }

    /// 切换行内格式。
    pub fn format(&mut self, mark: Mark) {
        self.engine.toggle_mark(mark);
        self.touched(false);
    }

    /// 撤销。
    pub fn undo(&mut self) {
        self.engine.undo();
        self.touched(false);
    }

    /// 重做。
    pub fn redo(&mut self) {
        self.engine.redo();
        self.touched(false);
    }

    /// 全选。
    pub fn select_all(&mut self) {
        self.engine.select_all();
        self.touched(false);
    }

    /// 把当前行改为 `level` 级标题（0 为正文）。
    pub fn set_heading(&mut self, level: u8) {
        let b = self.engine.buffer();
        let line = b.line_range(b.line_of(b.selection().head));
        let text = b.slice(line.clone()).into_owned();
        let body = text.trim_start_matches('#').trim_start();
        let prefix = if level == 0 { String::new() } else { format!("{} ", "#".repeat(level as usize)) };
        let caret = line.start + prefix.len() + body.len();
        self.engine.set_selection(Selection::new(line.start, line.end));
        self.engine.insert_text(&format!("{prefix}{body}"));
        self.engine.set_selection(Selection::caret(caret));
        self.touched(false);
    }

    /// 正文字号。
    pub fn set_font_size(&mut self, size: f32) {
        self.base = size.clamp(11.0, 28.0);
        self.revision += 1;
    }

    /// 源码模式（整篇显示原文）。
    pub fn set_source_mode(&mut self, on: bool) {
        self.key.source = on;
        self.engine.source = on;
        self.follow = true;
        self.revision += 1;
    }

    /// 是否在源码模式。
    pub fn source_mode(&self) -> bool {
        self.key.source
    }

    /// 只读（阅读模式、分栏预览）：不露原文、拒绝修改。
    pub fn set_readonly(&mut self, on: bool) {
        self.engine.readonly = on;
        self.engine.live = !on;
        self.revision += 1;
    }

    /// 整篇换成 `text`（分栏预览跟随源码；一步撤销）。只读时也生效。
    pub fn set_text(&mut self, text: &str) {
        if self.engine.buffer().len() == text.len() && self.engine.buffer().text() == text {
            return;
        }
        let ro = std::mem::replace(&mut self.engine.readonly, false);
        let len = self.engine.buffer().len();
        let caret = self.engine.buffer().selection().head.min(text.len());
        self.engine.set_selection(Selection::new(0, len));
        self.engine.insert_text(text);
        let caret = self.engine.buffer().floor_boundary(caret);
        self.engine.set_selection(Selection::caret(caret));
        self.engine.readonly = ro;
        self.revision += 1;
    }

    /// 滚动位置占可滚动范围的比例（分栏同步滚动用）。
    pub fn scroll_ratio(&self) -> f32 {
        let total = self.engine.laid().map_or(0.0, |l| l.height);
        if total <= self.viewport_h { 0.0 } else { (self.scroll_y / (total - self.viewport_h * 0.5)).clamp(0.0, 1.0) }
    }

    /// 按比例滚动。
    pub fn set_scroll_ratio(&mut self, r: f32) {
        let total = self.engine.laid().map_or(0.0, |l| l.height);
        self.scroll_y = (r * (total - self.viewport_h * 0.5)).max(0.0);
        self.revision += 1;
    }

    /// 在光标处插入文字（外壳的粘贴、插入图片等用）。
    pub fn insert(&mut self, text: &str) {
        self.engine.insert_text(text);
        self.touched(false);
    }
}
