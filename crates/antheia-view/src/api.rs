//! 给外壳用的接口：读写正文、保存状态、大纲、查找高亮、剪贴板与格式命令。
//!
//! 外壳（标题栏、右键菜单、命令面板）与键盘走同一组方法，保证同一操作多个入口行为一致。

use std::ops::Range;

use antheia_engine::Mark;
use antheia_engine::text::{Edit, EditKind, Selection, Transaction};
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

/// 指针下可复制的代码块或 mermaid 图。
#[derive(Debug, Clone, PartialEq)]
pub struct CodeSpot {
    /// 块露在编辑区里的部分（窗口坐标）。
    pub rect: cpui::Rect,
    /// 要复制的文字：代码本身，不含围栏和语言行；图则是源码。
    pub text: std::sync::Arc<str>,
    /// 顶层块序号，区分不同的块。
    pub block: usize,
    /// 右上角语言标签的范围（窗口坐标）。
    pub label: Option<cpui::Rect>,
    /// 块的底色（不透明），按钮底色取自它。
    pub fill: cpui::Color,
}

impl DocEditor {
    /// 指针 `(px, py)` 下的排好的代码块；光标所在的块（露出源码）、拖选中、指针不在编辑区时为 `None`。
    pub fn code_under(&self, px: f32, py: f32) -> Option<CodeSpot> {
        if self.drag_anchor.is_some() || !self.area.contains(px, py) {
            return None;
        }
        let laid = self.engine.laid()?;
        let (ox, oy) = self.origin;
        let i = laid.block_at(py - oy);
        let caret = laid
            .point_of(self.engine.buffer().selection().head)
            .map(|p| laid.block_at(p.1));
        if caret == Some(i) && !self.engine.readonly {
            return None;
        }
        let top = *laid.tops.get(i)?;
        use antheia_engine::typeset::Item;
        let items = &laid.blocks.get(i)?.1.items;
        let (rect, text) = items.iter().find_map(|it| match it {
            Item::Code { rect, text, .. } => Some((*rect, text.clone())),
            _ => None,
        })?;
        let r = cpui::Rect::new(ox + rect.x, oy + top + rect.y, rect.w, rect.h);
        if !r.contains(px, py) {
            return None;
        }
        let label = items.iter().find_map(|it| match it {
            Item::Text {
                x, baseline, size, ..
            } if *x > rect.x + rect.w * 0.5 && *baseline < rect.y + size * 2.5 => {
                let x0 = ox + x - 3.0;
                Some(cpui::Rect::new(
                    x0,
                    oy + top + baseline - size - 2.0,
                    r.x + r.w - x0 - 2.0,
                    size + 6.0,
                ))
            }
            _ => None,
        });
        let base = crate::paint::color(self.theme.surface);
        let fill = items.iter().find_map(|it| match it {
            Item::Fill { rect: f, color, .. } if *f == rect => Some(crate::paint::color(*color)),
            _ => None,
        });
        let fill = fill.map_or(base, |f| base.mix(f.alpha(1.0), f.a));
        Some(CodeSpot {
            rect: r.intersect(self.area),
            text,
            block: i,
            label,
            fill,
        })
    }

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
                Block::Heading(level, inline) => Some(Heading {
                    level: *level,
                    title: inline.text.trim().to_string(),
                    at: r.start,
                }),
                _ => None,
            })
            .collect()
    }

    /// 把光标放到 `at` 并滚进视口。
    pub fn reveal(&mut self, at: usize) {
        self.engine
            .set_selection(Selection::caret(at.min(self.engine.buffer().len())));
        self.touched(false);
    }

    /// 跳到 `at`（大纲里点的标题）：光标放过去，那一行滑到视口上部。
    pub fn jump_to(&mut self, at: usize) {
        let at = at.min(self.engine.buffer().len());
        self.engine.set_selection(Selection::caret(at));
        self.goal_x = None;
        self.caret.poke();
        let goal = self
            .engine
            .laid()
            .and_then(|l| l.point_of(at))
            .map(|p| p.1 + crate::editor::PAD_TOP - self.viewport_h * 0.12);
        match goal {
            Some(goal) if !antheia_theme::motion::reduced() => {
                self.glide = Some((goal.max(0.0), std::time::Instant::now(), self.scroll_y))
            }
            Some(goal) => self.scroll_y = goal.max(0.0),
            None => self.follow = true,
        }
        self.revision += 1;
    }

    /// 正在读的位置：视口上部那一块在原文中的起点（大纲据此高亮当前标题）。
    pub fn reading_at(&self) -> usize {
        let Some(laid) = self.engine.laid() else {
            return 0;
        };
        // 滑向某处的途中按终点算，高亮不会一路闪过中间的标题。
        let scroll = self.glide.map_or(self.scroll_y, |g| g.0);
        let y = scroll - crate::editor::PAD_TOP + self.viewport_h * 0.2;
        let i = laid.tops.partition_point(|t| *t <= y).saturating_sub(1);
        laid.ranges.get(i).map_or(0, |r| r.start)
    }

    /// 选中 `range` 并滚进视口。
    pub fn select_range(&mut self, range: Range<usize>) {
        self.engine
            .set_selection(Selection::new(range.start, range.end));
        self.touched(false);
    }

    /// 设置查找命中的高亮。
    pub fn set_highlights(&mut self, ranges: Vec<Range<usize>>) {
        self.highlights = ranges;
        self.revision += 1;
    }

    /// 把 `range` 替换为 `text`（一步撤销）。
    pub fn replace_range(&mut self, range: Range<usize>, text: &str) {
        self.engine
            .set_selection(Selection::new(range.start, range.end));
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
        let prefix = if level == 0 {
            String::new()
        } else {
            format!("{} ", "#".repeat(level as usize))
        };
        let caret = line.start + prefix.len() + body.len();
        self.engine
            .set_selection(Selection::new(line.start, line.end));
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

    /// 让只读预览跟随另一编辑器，只复制有变化的文字并局部更新解析。
    pub fn sync_text_from(&mut self, source: &DocEditor) {
        let old = self.engine.buffer();
        let new = source.engine.buffer();
        let (old_rope, new_rope) = (old.rope(), new.rope());
        let (old_len, new_len) = (old.len(), new.len());
        if old_len == new_len && old_rope.bytes().eq(new_rope.bytes()) {
            return;
        }
        let mut prefix = 0;
        for (old, new) in old_rope.chars().zip(new_rope.chars()) {
            if old != new {
                break;
            }
            prefix += old.len_utf8();
        }
        let max_suffix = old_len.min(new_len).saturating_sub(prefix);
        let mut suffix = 0;
        for (old, new) in old_rope
            .chars_at(old_rope.len_chars())
            .reversed()
            .zip(new_rope.chars_at(new_rope.len_chars()).reversed())
        {
            if old != new || suffix + old.len_utf8() > max_suffix {
                break;
            }
            suffix += old.len_utf8();
        }
        let old_end = old_len - suffix;
        let new_end = new_len - suffix;
        let replacement = new.slice(prefix..new_end).into_owned();
        let caret = new.floor_boundary(self.engine.buffer().selection().head.min(new_len));
        let readonly = std::mem::replace(&mut self.engine.readonly, false);
        self.engine.apply(
            Transaction::single(Edit::replace(prefix..old_end, replacement))
                .with_selection(Selection::caret(caret)),
            EditKind::Other,
        );
        self.engine.readonly = readonly;
        self.revision += 1;
    }

    /// 滚动位置占可滚动范围的比例（分栏同步滚动用）。
    pub fn scroll_ratio(&self) -> f32 {
        let total = self.engine.laid().map_or(0.0, |l| l.height);
        if total <= self.viewport_h {
            0.0
        } else {
            (self.scroll_y / (total - self.viewport_h * 0.5)).clamp(0.0, 1.0)
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_sync_updates_only_the_changed_range() {
        let text = "开头\n\n中间 😀 文字\n\n结尾";
        let mut source = DocEditor::new(text, None);
        let mut preview = DocEditor::new(text, None);
        preview.set_readonly(true);
        let start = text.find("中间").unwrap();
        source.replace_range(start..start + "中间".len(), "修改后的内容");
        preview.sync_text_from(&source);
        assert_eq!(preview.text(), source.text());
        assert!(preview.engine.readonly);
        assert_eq!(preview.engine.stats.0, 1);
        assert_eq!(preview.engine.stats.1, 0);
    }

    #[test]
    fn preview_sync_handles_prefix_suffix_and_unicode_changes() {
        let mut source = DocEditor::new("前段😀中段尾段", None);
        let mut preview = DocEditor::new("前段😀中段尾段", None);
        preview.set_readonly(true);
        source.set_text("前段😺新的中段尾段");
        preview.sync_text_from(&source);
        assert_eq!(preview.text(), "前段😺新的中段尾段");
        source.set_text("新前段😺新的中段");
        preview.sync_text_from(&source);
        assert_eq!(preview.text(), source.text());
    }

    #[test]
    fn preview_sync_keeps_caret_on_a_new_character_boundary() {
        let mut source = DocEditor::new("甲乙丙", None);
        let mut preview = DocEditor::new("甲乙丙", None);
        preview.set_readonly(true);
        preview.engine.set_selection(Selection::caret("甲乙".len()));
        source.set_text("甲😀丙");
        preview.sync_text_from(&source);
        let caret = preview.engine.buffer().selection().head;
        assert_eq!(caret, "甲".len());
        assert!(source.text().is_char_boundary(caret));
    }

    #[test]
    fn preview_sync_skips_identical_source() {
        let text = "相同内容\n\n不触发编辑";
        let source = DocEditor::new(text, None);
        let mut preview = DocEditor::new(text, None);
        preview.set_readonly(true);
        let generation = preview.engine.buffer().generation();
        preview.sync_text_from(&source);
        assert_eq!(preview.engine.buffer().generation(), generation);
        assert_eq!(preview.engine.stats, (0, 0));
    }

    #[test]
    fn preview_sync_handles_empty_documents() {
        let mut source = DocEditor::new("有内容", None);
        let mut preview = DocEditor::new("有内容", None);
        preview.set_readonly(true);
        source.set_text("");
        preview.sync_text_from(&source);
        assert_eq!(preview.text(), "");
        source.set_text("从空文档开始");
        preview.sync_text_from(&source);
        assert_eq!(preview.text(), "从空文档开始");
    }

    #[test]
    fn set_text_replaces_unicode_text_in_one_undo_step() {
        let mut editor = DocEditor::new("开头😀原文结尾", None);
        editor.set_readonly(true);
        editor.set_text("新开头😺修改后的内容结尾");
        assert_eq!(editor.text(), "新开头😺修改后的内容结尾");
        assert!(editor.engine.readonly);
        editor.engine.readonly = false;
        editor.engine.undo().unwrap();
        assert_eq!(editor.text(), "开头😀原文结尾");
    }
}
