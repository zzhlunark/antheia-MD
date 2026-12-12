//! 插入与段落命令（外壳的菜单、命令面板、快捷键共用）：链接、代码块、公式块、引用 / 列表前缀、表格。

use antheia_engine::TableChange;
use std::ops::Range;

use crate::editor::DocEditor;

impl DocEditor {
    /// 把 `range` 换成链接 `[text](url)`，光标放在链接之后。
    pub fn insert_link(&mut self, range: std::ops::Range<usize>, text: &str, url: &str) {
        self.engine.insert_link(range, text, url);
        self.touched(false);
    }

    /// 选区的范围与文字（没有选区时是光标处的空范围）。
    pub fn selected(&self) -> (std::ops::Range<usize>, String) {
        let r = self.engine.buffer().selection().range();
        let text = self.engine.buffer().slice(r.clone()).into_owned();
        (r, text)
    }

    /// 另起一段插入一对围栏（代码块、公式块），光标放在中间。选区作为内容。
    pub fn insert_block(&mut self, open: &str, close: &str) {
        self.engine.insert_block(open, close);
        self.touched(false);
    }

    /// 给选区覆盖的每一行加上 `prefix`；都已有时去掉（引用、列表、任务）。
    pub fn toggle_line_prefix(&mut self, prefix: &str) {
        self.engine.toggle_line_prefix(prefix);
        self.touched(false);
    }

    /// 列表项缩进 / 反缩进（子项一起移动）。
    pub fn indent(&mut self, back: bool) {
        self.engine.tab(back);
        self.touched(false);
    }

    /// 插入空表格。
    pub fn insert_table(&mut self, rows: usize, cols: usize) {
        self.engine.insert_table(rows, cols);
        self.touched(false);
    }

    /// 修改光标所在的表格。
    pub fn table(&mut self, change: TableChange) {
        if self.engine.table_change(change) {
            self.touched(false);
        }
    }

    /// 光标所在处的块类别（工具栏、右键菜单按它取舍）。
    pub fn spot(&self) -> antheia_engine::Spot {
        self.engine.spot()
    }

    /// 是否有选中的文字。
    pub fn has_selection(&self) -> bool {
        !self.engine.buffer().selection().is_empty()
    }

    /// 选区第一行的左上角与最后一行的左下角（窗口坐标）；没有选区、正在拖选时为 `None`。
    pub fn selection_box(&self) -> Option<((f32, f32), (f32, f32))> {
        let sel = self.engine.buffer().selection();
        if sel.is_empty() || self.engine.dragging {
            return None;
        }
        let rects = self.engine.laid()?.selection_rects(sel.start(), sel.end());
        let (first, last) = (rects.first()?, rects.last()?);
        let (ox, oy) = self.origin;
        Some(((ox + first.0, oy + first.1), (ox + last.0, oy + last.1 + last.3)))
    }

    /// 光标是否在表格里（右键菜单据此显示表格操作）。
    pub fn in_table(&self) -> bool {
        self.engine.in_table()
    }

    /// 光标所在行的图片宽度设为行宽的 `percent`%（`None` 恢复原始大小）。
    pub fn image_width(&mut self, percent: Option<u32>) -> bool {
        let ok = self.engine.resize_image(percent.map(antheia_md::resize::Width::Percent));
        if ok {
            self.touched(false);
        }
        ok
    }

    /// 光标所在行是否有图片（右键菜单据此显示图片宽度）。
    pub fn caret_line_has_image(&self) -> bool {
        let b = self.engine.buffer();
        let line = b.slice(b.line_range(b.line_of(b.selection().head))).into_owned();
        line.contains("![") || line.contains("<img")
    }

    /// 粘贴纯文本：表格里的制表符数据按格填入；表格外的多行制表符数据转成表格；其余原样插入。
    pub fn paste_text(&mut self, text: &str) {
        self.engine.paste_text(text);
        self.touched(false);
    }

    /// 插入分隔线（另起一段），光标落到分隔线下面的新段落里。
    pub fn insert_rule(&mut self) {
        self.insert_block("---", "");
        self.engine.enter(false);
        self.touched(false);
    }

    /// 统计：字数、字符数（不含空白）、段落数、阅读分钟数（中文 400 字 / 分）。
    pub fn stats(&self) -> Stats {
        let buffer = self.engine.buffer();
        let generation = buffer.generation();
        let parsed = std::sync::Arc::downgrade(self.engine.parsed());
        let selection = buffer.selection().range();
        let mut cache = self.stats_cache.borrow_mut();

        let stale = cache.as_ref().is_none_or(|cached| {
            cached.generation != generation || !std::sync::Weak::ptr_eq(&cached.parsed, &parsed)
        });
        if stale {
            let text = buffer.text();
            let words = antheia_md::words::count([text.as_str()]);
            let stats = Stats {
                words,
                chars: text.chars().filter(|c| !c.is_whitespace()).count(),
                lines: buffer.line_count(),
                paragraphs: text.split("\n\n").filter(|p| !p.trim().is_empty()).count(),
                minutes: words.div_ceil(400).max(1),
                selected: 0,
            };
            *cache = Some(StatsCache {
                generation,
                parsed,
                selection: None,
                stats,
            });
        }

        let cached = cache.as_mut().expect("statistics cache was initialized");
        if cached.selection.as_ref() != Some(&selection) {
            cached.stats.selected = if selection.is_empty() {
                0
            } else {
                let selected = buffer.slice(selection.clone());
                antheia_md::words::count([selected.as_ref()])
            };
            cached.selection = Some(selection);
        }
        cached.stats
    }
}

pub(crate) struct StatsCache {
    generation: u64,
    parsed: std::sync::Weak<antheia_md::Markdown>,
    selection: Option<Range<usize>>,
    stats: Stats,
}

/// 文档统计。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub words: usize,
    pub chars: usize,
    pub lines: usize,
    pub paragraphs: usize,
    pub minutes: usize,
    /// 选中部分的字数。
    pub selected: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use antheia_engine::text::Selection;

    fn uncached_stats(editor: &DocEditor) -> Stats {
        let text = editor.engine.buffer().text();
        let words = antheia_md::words::count([text.as_str()]);
        let selection = editor.engine.buffer().selection().range();
        let selected = editor.engine.buffer().slice(selection);
        Stats {
            words,
            chars: text.chars().filter(|c| !c.is_whitespace()).count(),
            lines: editor.engine.buffer().line_count(),
            paragraphs: text.split("\n\n").filter(|p| !p.trim().is_empty()).count(),
            minutes: words.div_ceil(400).max(1),
            selected: antheia_md::words::count([selected.as_ref()]),
        }
    }

    #[test]
    fn cached_stats_match_full_calculation_after_selection_and_edits() {
        let mut editor = DocEditor::new("# 标题\n\nHello, world! 😀\n\n1. 列表 [链接](https://example.com)", None);
        assert_eq!(editor.stats(), uncached_stats(&editor));

        editor.select_range(8..22);
        assert_eq!(editor.stats(), uncached_stats(&editor));

        editor.insert("新文字\n\n");
        assert_eq!(editor.stats(), uncached_stats(&editor));

        editor.undo();
        assert_eq!(editor.stats(), uncached_stats(&editor));

        editor.set_text("替换后的正文\n\n还有第二段");
        assert_eq!(editor.stats(), uncached_stats(&editor));
    }

    #[test]
    fn selecting_empty_range_reports_zero_and_same_range_keeps_count() {
        let mut editor = DocEditor::new("中文 words", None);
        editor.engine.set_selection(Selection::caret(0));
        assert_eq!(editor.stats().selected, 0);

        editor.select_range(0.."中文 words".len());
        let selected = editor.stats().selected;
        editor.engine.set_selection(Selection::new("中文 words".len(), 0));
        assert_eq!(editor.stats().selected, selected);
    }

    #[test]
    fn replacing_engine_with_same_generation_invalidates_cached_stats() {
        let mut editor = DocEditor::new("一段文本", None);
        let before = editor.stats();
        editor.engine = antheia_engine::Engine::new("替换内容和新行\n第二行", None);

        assert_eq!(editor.stats(), uncached_stats(&editor));
        assert_ne!(editor.stats(), before);
    }

    #[test]
    fn delegated_commands_keep_view_updates_and_undo() {
        let mut editor = DocEditor::new("中文", None);
        editor.goal_x = Some(12.0);
        editor.set_heading(2);
        assert_eq!(editor.text(), "## 中文");
        assert_eq!(editor.goal_x, None);
        assert!(editor.follow);
        assert_eq!(editor.revision, 1);
        editor.undo();
        assert_eq!(editor.text(), "中文");

        editor.engine.set_selection(Selection::new(0, "中文".len()));
        editor.paste_text("甲\t乙\n丙\t丁");
        assert_eq!(
            editor.text(),
            "| 甲 | 乙 |\n| --- | --- |\n| 丙 | 丁 |\n\n"
        );
        assert_eq!(editor.revision, 3);
        editor.undo();
        assert_eq!(editor.text(), "中文");
    }
}
