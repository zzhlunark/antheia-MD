use std::{collections::HashMap, sync::Arc};

use crate::editor::Editor;
use gpui::{Context, Task};

#[derive(Clone, Debug, Hash)]
pub struct Highlight {
    pub len: usize,
    pub color: [u8; 3],
    pub bold: bool,
    pub italic: bool,
}
pub type Highlights = Arc<HashMap<usize, Arc<[Highlight]>>>;

#[cfg(feature = "syntax")]
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CodeKey {
    source: Arc<str>,
    lang: String,
    fence: char,
    fence_len: usize,
    dark: bool,
}

#[cfg(feature = "syntax")]
type CodeLines = Arc<HashMap<usize, Arc<[Highlight]>>>;

#[derive(Default)]
pub struct SyntaxState {
    pub lines: Highlights,
    task: Option<Task<()>>,
    #[cfg(feature = "syntax")]
    cache: HashMap<CodeKey, CodeLines>,
    #[cfg(feature = "syntax")]
    previous: Vec<(usize, CodeKey)>,
    #[cfg(feature = "syntax")]
    pending: Vec<CodeKey>,
    #[cfg(feature = "syntax")]
    generation: u64,
}

#[cfg(feature = "syntax")]
fn code_jobs(doc: &antheia_doc::Document, dark: bool) -> Vec<(usize, CodeKey)> {
    fn visit(
        block: &antheia_markdown::Block,
        doc: &antheia_doc::Document,
        dark: bool,
        remaining: &mut usize,
        out: &mut Vec<(usize, CodeKey)>,
    ) {
        if let antheia_markdown::BlockKind::CodeBlock {
            lang: Some(lang),
            fence,
            fence_len,
            ..
        } = &block.kind
            && *fence_len > 0
            && block.src.len() <= 128 * 1024
            && block.src.len() <= *remaining
        {
            *remaining -= block.src.len();
            out.push((
                block.src.start,
                CodeKey {
                    source: Arc::from(doc.source_range(block.src.clone()).as_ref()),
                    lang: lang.clone(),
                    fence: *fence,
                    fence_len: *fence_len,
                    dark,
                },
            ));
        }
        for child in &block.children {
            visit(child, doc, dark, remaining, out);
        }
    }
    let mut jobs = Vec::new();
    let mut remaining = 2 * 1024 * 1024;
    for block in &doc.block_doc().blocks {
        visit(block, doc, dark, &mut remaining, &mut jobs);
    }
    jobs
}

#[cfg(feature = "syntax")]
impl SyntaxState {
    fn reconcile(&mut self, jobs: &[(usize, CodeKey)]) -> Vec<CodeKey> {
        let keys: std::collections::HashSet<_> = jobs.iter().map(|(_, key)| key).collect();
        self.cache.retain(|key, _| keys.contains(key));
        let mut lines = HashMap::new();
        let mut missing = Vec::new();
        for (index, (start, key)) in jobs.iter().enumerate() {
            if let Some(cached) = self.cache.get(key) {
                // 缓存内部用相对行位置；对外仍是当前文档的绝对字节偏移。
                for (offset, runs) in cached.iter() {
                    lines.insert(start + offset, runs.clone());
                }
            } else {
                if let Some((old_start, old_key)) = self.previous.get(index)
                    && old_key.lang == key.lang
                    && old_key.dark == key.dark
                    && old_key.fence == key.fence
                    && old_key.fence_len == key.fence_len
                {
                    reuse_unchanged_lines(
                        *old_start,
                        old_key,
                        *start,
                        key,
                        &self.lines,
                        &mut lines,
                    );
                }
                if !missing.contains(key) {
                    missing.push(key.clone());
                }
            }
        }
        self.previous = jobs.to_vec();
        self.lines = Arc::new(lines);
        missing
    }
}

#[cfg(feature = "syntax")]
fn reuse_unchanged_lines(
    old_start: usize,
    old: &CodeKey,
    start: usize,
    key: &CodeKey,
    previous: &Highlights,
    out: &mut HashMap<usize, Arc<[Highlight]>>,
) {
    // 后台更新跨行语法状态前，保留未改动行的字形，避免整块先褪色再着色。
    let old_lines: Vec<_> = old.source.split_inclusive('\n').collect();
    let new_lines: Vec<_> = key.source.split_inclusive('\n').collect();
    let prefix = old_lines
        .iter()
        .zip(&new_lines)
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = old_lines[prefix..]
        .iter()
        .rev()
        .zip(new_lines[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut copy = |old_at: usize, new_at: usize| {
        if let Some(runs) = previous.get(&(old_start + old_at)) {
            out.insert(start + new_at, runs.clone());
        }
    };
    let mut offset = 0;
    for line in &old_lines[..prefix] {
        copy(offset, offset);
        offset += line.len();
    }
    let mut old_at = old.source.len();
    let mut new_at = key.source.len();
    for (a, b) in old_lines
        .iter()
        .rev()
        .zip(new_lines.iter().rev())
        .take(suffix)
    {
        old_at -= a.len();
        new_at -= b.len();
        copy(old_at, new_at);
    }
}

impl Editor {
    pub fn schedule_syntax(&mut self, cx: &mut Context<Self>) {
        #[cfg(feature = "syntax")]
        {
            let dark = self.theme.appearance == antheia_theme::Appearance::Dark;
            let jobs = code_jobs(&self.doc, dark);
            let missing = self.syntax.reconcile(&jobs);
            // 普通段落的编辑只平移已有高亮；也不能取消仍适用的后台任务。
            if missing == self.syntax.pending {
                return;
            }
            self.syntax.task = None;
            self.syntax.pending = missing.clone();
            self.syntax.generation = self.syntax.generation.wrapping_add(1);
            if missing.is_empty() {
                return;
            }
            let generation = self.syntax.generation;
            let document_epoch = self.document_epoch;
            self.syntax.task = Some(cx.spawn(async move |this, cx| {
                gpui::Timer::after(std::time::Duration::from_millis(120)).await;
                let highlighted = cx
                    .background_executor()
                    .spawn(async move {
                        missing
                            .into_iter()
                            .map(|key| {
                                let lines = Arc::new(highlight(&key));
                                (key, lines)
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;
                this.update(cx, |e, cx| {
                    if e.document_epoch != document_epoch || e.syntax.generation != generation {
                        return;
                    }
                    e.syntax.cache.extend(highlighted);
                    e.syntax.pending.clear();
                    e.schedule_syntax(cx);
                    cx.notify();
                })
                .ok();
            }));
        }
        #[cfg(not(feature = "syntax"))]
        let _ = cx;
    }
}

#[cfg(feature = "syntax")]
fn highlight(key: &CodeKey) -> HashMap<usize, Arc<[Highlight]>> {
    use std::sync::OnceLock;
    use syntect::{
        easy::HighlightLines,
        highlighting::{FontStyle, ThemeSet},
        parsing::SyntaxSet,
    };
    static SYNTAX: OnceLock<SyntaxSet> = OnceLock::new();
    static THEMES: OnceLock<ThemeSet> = OnceLock::new();
    let syntax = SYNTAX.get_or_init(SyntaxSet::load_defaults_newlines);
    let themes = THEMES.get_or_init(ThemeSet::load_defaults);
    let theme = &themes.themes[if key.dark {
        "base16-ocean.dark"
    } else {
        "InspiredGitHub"
    }];
    let mut out = HashMap::new();
    let Some(language) = syntax.find_syntax_by_token(&key.lang) else {
        return out;
    };
    let mut highlighter = HighlightLines::new(language, theme);
    let mut start = 0;
    for (i, raw) in key.source.split_inclusive('\n').enumerate() {
        let text = raw.trim_end_matches(['\r', '\n']);
        let trimmed = text.trim_start();
        let closing_len = trimmed.chars().take_while(|c| *c == key.fence).count();
        let closing = closing_len >= key.fence_len && trimmed[closing_len..].trim().is_empty();
        if i > 0 && !closing {
            if let Ok(tokens) = highlighter.highlight_line(raw, syntax) {
                let mut runs = Vec::new();
                let mut position = 0;
                for (style, token) in tokens {
                    let len = token.len().min(text.len().saturating_sub(position));
                    position += len;
                    if len == 0 {
                        continue;
                    }
                    runs.push(Highlight {
                        len,
                        color: [style.foreground.r, style.foreground.g, style.foreground.b],
                        bold: style.font_style.contains(FontStyle::BOLD),
                        italic: style.font_style.contains(FontStyle::ITALIC),
                    });
                }
                if position == text.len() {
                    out.insert(start, Arc::from(runs));
                }
            }
        }
        start += raw.len();
    }
    out
}

#[cfg(all(test, feature = "syntax"))]
mod tests {
    use super::*;
    use antheia_doc::{Document, Selection};
    use antheia_layout::LayoutParams;

    #[test]
    fn multiline_highlight_preserves_source_bytes() {
        let text = "```rust\n/* comment\ncontinues */\nlet name = \"hello\";\n```\n";
        let doc = Document::new(text, LayoutParams::default());
        let (_, key) = code_jobs(&doc, true).remove(0);
        let colors = highlight(&key);
        assert_eq!(colors.len(), 3);
        for (start, runs) in colors {
            let line = text[start..].split('\n').next().unwrap();
            assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), line.len());
        }
    }

    #[test]
    fn prose_edits_reuse_tokens_and_remap_offsets() {
        let mut doc = Document::new(
            "prose\n\n```rust\nlet x = 1;\n```\n",
            LayoutParams::default(),
        );
        let jobs = code_jobs(&doc, true);
        let mut state = SyntaxState::default();
        for (_, key) in &jobs {
            state.cache.insert(key.clone(), Arc::new(highlight(key)));
        }
        assert!(state.reconcile(&jobs).is_empty());
        let old = state.lines[&15].clone();
        doc.set_selection_raw(Selection::caret(0));
        doc.insert("longer\n");
        assert!(state.reconcile(&code_jobs(&doc, true)).is_empty());
        assert!(Arc::ptr_eq(&old, &state.lines[&22]));
        assert!(!state.lines.contains_key(&15));
        doc.replace(22, 25, "const");
        assert_eq!(state.reconcile(&code_jobs(&doc, true)).len(), 1);
        assert!(state.lines.is_empty());
    }

    #[test]
    fn code_edit_keeps_unchanged_lines_until_background_result() {
        let mut doc = Document::new(
            "```rust\nlet a = 1;\nlet b = 2;\nlet c = 3;\n```\n",
            LayoutParams::default(),
        );
        let jobs = code_jobs(&doc, true);
        let mut state = SyntaxState::default();
        state
            .cache
            .insert(jobs[0].1.clone(), Arc::new(highlight(&jobs[0].1)));
        state.reconcile(&jobs);
        let first = state.lines[&8].clone();
        let last = state.lines[&30].clone();
        doc.replace(26, 27, "200");
        let jobs = code_jobs(&doc, true);
        assert_eq!(state.reconcile(&jobs).len(), 1);
        assert!(Arc::ptr_eq(&first, &state.lines[&8]));
        assert!(Arc::ptr_eq(&last, &state.lines[&32]));
        assert!(!state.lines.contains_key(&19));
        // 防抖期间继续改普通文本，也不能清掉临时保留的高亮。
        doc.set_selection_raw(Selection::caret(doc.len()));
        doc.insert("\n\ntail");
        state.reconcile(&code_jobs(&doc, true));
        assert!(Arc::ptr_eq(&first, &state.lines[&8]));
    }
}
