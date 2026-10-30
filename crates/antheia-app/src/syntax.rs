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
#[derive(Clone, Debug)]
struct CodeKey {
    source: Arc<str>,
    lang: String,
    fence: char,
    fence_len: usize,
    dark: bool,
    /// 当前的语法配色。**必须进 key**：切主题时要重新高亮，
    /// 不能拿旧主题算出来的颜色接着用。
    colors: antheia_theme::SyntaxColors,
    /// 块源码的内容哈希（解析时算好，见 markdown 的 `content_hash`）。
    ///
    /// ## 为什么手写 Hash/Eq（BACKLOG 性能尾巴）
    ///
    /// 早先 derive 的 Hash 对 `Arc<str>` 按**内容**哈希 —— reconcile
    /// 每个按键都要为每个代码块建 HashSet：100KB 代码 ≈ 150–250µs/按键
    /// 全花在重复哈希没变的代码上。现在哈希只碰这个 u64；判等在哈希
    /// 命中后先试指针相等（同一块复用的 Arc），再退内容比较兜底碰撞。
    chash: u64,
}

#[cfg(feature = "syntax")]
impl PartialEq for CodeKey {
    fn eq(&self, other: &Self) -> bool {
        self.chash == other.chash
            && self.lang == other.lang
            && self.fence == other.fence
            && self.fence_len == other.fence_len
            && self.dark == other.dark
            && self.colors == other.colors
            && (Arc::ptr_eq(&self.source, &other.source) || **&self.source == **&other.source)
    }
}

#[cfg(feature = "syntax")]
impl Eq for CodeKey {}

#[cfg(feature = "syntax")]
impl std::hash::Hash for CodeKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.chash.hash(state);
        self.lang.hash(state);
        self.fence.hash(state);
        self.fence_len.hash(state);
        self.dark.hash(state);
        self.colors.hash(state);
    }
}

#[cfg(feature = "syntax")]
type CodeLines = Arc<HashMap<usize, Arc<[Highlight]>>>;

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
    /// PERF-05：源码快照，按内容哈希复用。`code_jobs` 每次调度都为
    /// 每个代码块复制源码 —— 未变的块（绝大多数）本可以从这份快照
    /// 直接拿同一个 Arc，零复制。容量 256；超出时最久未用的快照被
    /// 淘汰，代价只是那一次重新复制。
    #[cfg(feature = "syntax")]
    snapshots: lru::LruCache<u64, Arc<str>>,
    /// PERF-05：上一次调度**新复制**的源码字节数（0 = 全部命中快照）。
    #[cfg(feature = "syntax")]
    pub copied_bytes_last_schedule: u64,
    /// PERF-09：统一口径的缓存统计。
    ///
    /// 「命中/未命中」按**代码块**计：`reconcile` 里每个 job 一次查询，
    /// 命中 = 直接拿到高亮结果（含 `previous` 逐行复用那条路），
    /// 未命中 = 进了 `missing` 等后台重算。淘汰按 `retain` 丢掉的块数计。
    #[cfg(feature = "syntax")]
    pub stats: crate::cache_stats::CacheStats,
}

#[cfg(feature = "syntax")]
impl Default for SyntaxState {
    fn default() -> Self {
        Self {
            lines: Highlights::default(),
            task: None,
            cache: HashMap::new(),
            previous: Vec::new(),
            pending: Vec::new(),
            generation: 0,
            // ⚠️ 不能用 LruCache::default()（容量 0，快照永远存不住）
            snapshots: lru::LruCache::new(std::num::NonZeroUsize::new(256).unwrap()),
            copied_bytes_last_schedule: 0,
            stats: crate::cache_stats::CacheStats::default(),
        }
    }
}

#[cfg(feature = "syntax")]
fn code_jobs(
    doc: &antheia_doc::Document,
    theme: &antheia_theme::Theme,
    snapshots: &mut lru::LruCache<u64, Arc<str>>,
    copied: &mut u64,
) -> Vec<(usize, CodeKey)> {
    fn visit(
        block: &antheia_markdown::Block,
        doc: &antheia_doc::Document,
        theme: &antheia_theme::Theme,
        remaining: &mut usize,
        snapshots: &mut lru::LruCache<u64, Arc<str>>,
        copied: &mut u64,
        out: &mut Vec<(usize, CodeKey)>,
    ) {
        if let antheia_markdown::BlockKind::CodeBlock {
            lang: Some(lang),
            fence,
            fence_len,
            chash,
            ..
        } = &block.kind
            && *fence_len > 0
            && block.src.len() <= 128 * 1024
            && block.src.len() <= *remaining
        {
            *remaining -= block.src.len();
            // PERF-05：同 chash 必然同内容 —— 快照命中就复用同一个
            // Arc，未变的代码块零复制。未命中（首次 / 内容变了）才复制。
            let source = match snapshots.get(chash) {
                Some(a) => a.clone(),
                None => {
                    let a: Arc<str> = Arc::from(doc.source_range(block.src.clone()).as_ref());
                    snapshots.put(*chash, a.clone());
                    *copied += block.src.len() as u64;
                    a
                }
            };
            out.push((
                block.src.start,
                CodeKey {
                    source,
                    lang: lang.clone(),
                    fence: *fence,
                    fence_len: *fence_len,
                    dark: theme.appearance == antheia_theme::Appearance::Dark,
                    colors: theme.syntax.clone(),
                    chash: *chash,
                },
            ));
        }
        for child in &block.children {
            visit(child, doc, theme, remaining, snapshots, copied, out);
        }
    }
    let mut jobs = Vec::new();
    let mut remaining = 2 * 1024 * 1024;
    for block in &doc.block_doc().blocks {
        visit(block, doc, theme, &mut remaining, snapshots, copied, &mut jobs);
    }
    jobs
}

#[cfg(feature = "syntax")]
impl SyntaxState {
    fn reconcile(&mut self, jobs: &[(usize, CodeKey)]) -> Vec<CodeKey> {
        let keys: std::collections::HashSet<_> = jobs.iter().map(|(_, key)| key).collect();
        let before = self.cache.len();
        self.cache.retain(|key, _| keys.contains(key));
        // PERF-09：被 retain 丢掉的就是淘汰（块被删 / 源码或主题变了）
        for _ in self.cache.len()..before {
            self.stats.evict();
        }
        let mut lines = HashMap::new();
        let mut missing = Vec::new();
        for (index, (start, key)) in jobs.iter().enumerate() {
            if let Some(cached) = self.cache.get(key) {
                self.stats.hit();
                // 缓存内部用相对行位置；对外仍是当前文档的绝对字节偏移。
                for (offset, runs) in cached.iter() {
                    lines.insert(start + offset, runs.clone());
                }
            } else {
                self.stats.miss();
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
        self.stats.entries = self.cache.len();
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
            // PERF-05：快照常驻 SyntaxState —— 未变的代码块每次调度
            // 都从快照复用同一个 Arc，零复制；copied 是本次新复制的字节。
            let mut copied = 0u64;
            let jobs = code_jobs(&self.doc, &self.theme, &mut self.syntax.snapshots, &mut copied);
            self.syntax.copied_bytes_last_schedule = copied;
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
        highlighting::{HighlightState, Highlighter, ThemeSet},
        parsing::{ParseState, ScopeStack, SyntaxSet},
    };
    static SYNTAX: OnceLock<SyntaxSet> = OnceLock::new();
    static THEMES: OnceLock<ThemeSet> = OnceLock::new();
    let syntax = SYNTAX.get_or_init(SyntaxSet::load_defaults_newlines);
    let themes = THEMES.get_or_init(ThemeSet::load_defaults);
    // syntect 的主题只用来**分词和拿字体样式**（粗体/斜体），
    // 颜色一律丢给 `scope_color()` 按 `Theme.syntax` 重新算。
    //
    // ## 为什么不再直接用 syntect 自带主题的颜色
    //
    // 原来这里直接用 `base16-ocean.dark` / `InspiredGitHub` 的配色，
    // 后果是**代码块和正文是两套设计体系**：暗色正文换成了 Apple 深灰
    // 体系（#1C1C1E 背景 + 系统蓝强调），代码块却还是 base16 的深蓝底，
    // 摆在一起像贴了张截图。`Theme.syntax` 那 11 个字段当时**全项目零消费**。
    //
    // 现在让代码块也吃主题色，两者终于是同一套配色了。
    let theme = &themes.themes[if key.dark {
        "base16-ocean.dark"
    } else {
        "InspiredGitHub"
    }];
    let mut out = HashMap::new();
    let Some(language) = syntax.find_syntax_by_token(&key.lang) else {
        return out;
    };
    // ⚠️ 这里**不能用 `HighlightLines`**：`highlight_line()` 只回
    // `(Style, &str)`，丢掉了 scope —— 而我们恰恰要按 scope 取主题色。
    // 所以直接下到 `ParseState` + `HighlightState` + `HighlightIterator`，
    // 每步之后读 `state.path`（公开的 `ScopeStack`）拿到当前 scope。
    let mut parse_state = ParseState::new(language);
    let highlighter = Highlighter::new(theme);
    let mut highlight_state = HighlightState::new(&highlighter, ScopeStack::new());
    let mut start = 0;
    for (i, raw) in key.source.split_inclusive('\n').enumerate() {
        let text = raw.trim_end_matches(['\r', '\n']);
        let trimmed = text.trim_start();
        let closing_len = trimmed.chars().take_while(|c| *c == key.fence).count();
        let closing = closing_len >= key.fence_len && trimmed[closing_len..].trim().is_empty();
        let Ok(ops) = parse_state.parse_line(raw, syntax) else {
            start += raw.len();
            continue;
        };
        if i > 0 && !closing {
            // ⚠️ 不用 HighlightIterator：它只回 (Style, &str)，
            // 把 scope 丢掉了 —— 而我们恰恰要按 scope 取主题色。
            // 而且它持有 &mut HighlightState，我们没法同时读
            // state.path。所以这里**自己按 ops 切分**：ops 是
            // (字节偏移, ScopeStackOp)，按偏移把这一行切成若干段，
            // 每段对应一个 scope stack，再从主题取色。
            let mut runs = Vec::new();
            let mut position = 0usize;
            for (idx, (offset, op)) in ops.iter().enumerate() {
                // 这一 op 生效前的范围是 [position, offset)
                let end = (*offset).min(text.len());
                if end > position {
                    let seg = &raw[position..end];
                    let style = style_from_path(&key.colors, &highlight_state.path);
                    runs.push(Highlight {
                        len: seg.len(),
                        color: style.0,
                        bold: style.1,
                        italic: style.2,
                    });
                    position = end;
                }
                let _ = idx;
                // 应用这一 op，更新 scope stack
                let _ = highlight_state.path.apply(op);
            }
            // 收尾：最后一个 op 之后的残段
            if position < text.len() {
                let seg = &raw[position..text.len()];
                let style = style_from_path(&key.colors, &highlight_state.path);
                runs.push(Highlight {
                    len: seg.len(),
                    color: style.0,
                    bold: style.1,
                    italic: style.2,
                });
                position = text.len();
            }
            if position >= text.len() {
                out.insert(start, Arc::from(runs));
            }
        }
        start += raw.len();
    }
    out
}

/// 从 scope stack 算出 (颜色, 粗体, 斜体)。
///
/// 颜色来自主题；粗体/斜体由**scope 语义**决定，沿用编辑器的通行约定：
/// * 注释 → 斜体（几乎所有配色都这么做，用来把注释和代码拉开）
/// * ntity.name.function / 类型名 → 粗体
/// * keyword / storage → 粗体
///
/// 不再从 syntect 主题读 ont_style —— 那个信息同样只能通过
/// HighlightIterator 拿到，而我们为了 scope 已经绕开它了。
/// 按 scope 自算反而更可控：换主题时字形样式不会跟着漂。
fn style_from_path(
    c: &antheia_theme::SyntaxColors,
    path: &syntect::parsing::ScopeStack,
) -> ([u8; 3], bool, bool) {
    let color = scope_color(c, path);
    let mut bold = false;
    let mut italic = false;
    for scope in path.as_slice() {
        let s = scope.build_string();
        if s.contains("comment") {
            italic = true;
        }
        if s.contains("keyword")
            || s.contains("storage")
            || s.contains("entity.name.function")
            || s.contains("entity.name.type")
            || s.contains("entity.name.class")
        {
            bold = true;
        }
    }
    (color, bold, italic)
}

/// 把一个 scope stack 映射到主题里的语法色。
///
/// 按 **最具体优先** 匹配：syntect 的 scope stack 是「父 → 子 → 孙」
/// 由粗到细排列的，越靠后越具体。所以**倒序**遍历，第一个命中的就是
/// 最贴合的那条规则。
///
/// 匹配不到就退回 `plain`（= 代码正文色），这与任何编辑器的行为一致：
/// 想不出该上什么色就不上色。
#[cfg(feature = "syntax")]
fn scope_color(
    c: &antheia_theme::SyntaxColors,
    path: &syntect::parsing::ScopeStack,
) -> [u8; 3] {
    let pick = |rgb: antheia_theme::Rgb| [rgb.r, rgb.g, rgb.b];
    // 倒序：从最具体的 scope 往上找
    let scopes = path.as_slice();
    for i in (0..scopes.len()).rev() {
        let s = scopes[i].build_string();
        // 顺序有讲究：`constant.numeric` 要在 `constant` 之前判，
        // `keyword.operator` 要在 `keyword` 之前判 —— 否则会被更宽的
        // 前缀先匹配走，数字变成关键字色、运算符变成关键字色。
        let hit = if s.contains("comment") {
            Some(c.comment)
        } else if s.contains("string") || s.contains("regexp") {
            Some(c.string)
        } else if s.contains("constant.numeric") || s.contains("numeric") {
            Some(c.number)
        } else if s.contains("constant") {
            Some(c.constant)
        } else if s.contains("entity.other.attribute") || s.contains("attribute") {
            Some(c.attribute)
        } else if s.contains("entity.name.function")
            || s.contains("support.function")
            || s.contains("function")
            || s.contains("method")
        {
            Some(c.function)
        } else if s.contains("entity.name.type")
            || s.contains("entity.name.class")
            || s.contains("support.type")
            || s.contains("support.class")
            || s.contains("type")
        {
            Some(c.type_name)
        } else if s.contains("keyword.operator") {
            Some(c.operator)
        } else if s.contains("keyword") || s.contains("storage") || s.contains("modifier") {
            Some(c.keyword)
        } else if s.contains("punctuation") || s.contains("meta.brace") {
            Some(c.punctuation)
        } else if s.contains("operator") {
            Some(c.operator)
        } else {
            None
        };
        if let Some(rgb) = hit {
            return pick(rgb);
        }
    }
    // 兜底：注释类插槽在 syntect 里也可能只挂在 `meta` 上，此时用
    // 主题的 plain。斜体/粗体仍由 `style` 决定，所以纯文本段落
    // 依旧保留“注释斜体”这类排版语义。
    pick(c.plain)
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
        let mut snapshots = lru::LruCache::new(std::num::NonZeroUsize::new(256).unwrap());
        let mut copied = 0u64;
        let (_, key) = code_jobs(&doc, &antheia_theme::DARK, &mut snapshots, &mut copied).remove(0);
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
        let mut snapshots = lru::LruCache::new(std::num::NonZeroUsize::new(256).unwrap());
        let mut copied = 0u64;
        let jobs = code_jobs(&doc, &antheia_theme::DARK, &mut snapshots, &mut copied);
        let mut state = SyntaxState::default();
        for (_, key) in &jobs {
            state.cache.insert(key.clone(), Arc::new(highlight(key)));
        }
        assert!(state.reconcile(&jobs).is_empty());
        let old = state.lines[&15].clone();
        doc.set_selection_raw(Selection::caret(0));
        doc.insert("longer\n");
        assert!(state.reconcile(&code_jobs(&doc, &antheia_theme::DARK, &mut snapshots, &mut copied)).is_empty());
        assert!(Arc::ptr_eq(&old, &state.lines[&22]));
        assert!(!state.lines.contains_key(&15));
        doc.replace(22, 25, "const");
        assert_eq!(state.reconcile(&code_jobs(&doc, &antheia_theme::DARK, &mut snapshots, &mut copied)).len(), 1);
        assert!(state.lines.is_empty());
    }

    #[test]
    fn code_edit_keeps_unchanged_lines_until_background_result() {
        let mut snapshots = lru::LruCache::new(std::num::NonZeroUsize::new(256).unwrap());
        let mut copied = 0u64;
        let mut doc = Document::new(
            "```rust\nlet a = 1;\nlet b = 2;\nlet c = 3;\n```\n",
            LayoutParams::default(),
        );
        let jobs = code_jobs(&doc, &antheia_theme::DARK, &mut snapshots, &mut copied);
        let mut state = SyntaxState::default();
        state
            .cache
            .insert(jobs[0].1.clone(), Arc::new(highlight(&jobs[0].1)));
        state.reconcile(&jobs);
        let first = state.lines[&8].clone();
        let last = state.lines[&30].clone();
        doc.replace(26, 27, "200");
        let jobs = code_jobs(&doc, &antheia_theme::DARK, &mut snapshots, &mut copied);
        assert_eq!(state.reconcile(&jobs).len(), 1);
        assert!(Arc::ptr_eq(&first, &state.lines[&8]));
        assert!(Arc::ptr_eq(&last, &state.lines[&32]));
        assert!(!state.lines.contains_key(&19));
        // 防抖期间继续改普通文本，也不能清掉临时保留的高亮。
        doc.set_selection_raw(Selection::caret(doc.len()));
        doc.insert("\n\ntail");
        state.reconcile(&code_jobs(&doc, &antheia_theme::DARK, &mut snapshots, &mut copied));
        assert!(Arc::ptr_eq(&first, &state.lines[&8]));
    }
}

#[cfg(all(test, feature = "syntax"))]
mod snapshot_tests {
    use super::*;
    use antheia_doc::Document;
    use antheia_layout::LayoutParams;

    fn doc_with_code() -> Document {
        Document::new(
            "```rust
let a = 1;
```

正文。

```rust
let b = 2;
```
",
            LayoutParams::default(),
        )
    }

    /// **未变的代码块不再复制源码**（PERF-05）：第二次调度全部命中
    /// 快照（copied == 0），且 CodeKey.source 与第一次是**同一个 Arc**
    /// —— 后续 reconcile 的判等走指针路径，连内容比较都省了。
    #[test]
    fn unchanged_blocks_reuse_the_snapshot_arc() {
        let mut doc = doc_with_code();
        let mut snapshots = lru::LruCache::new(std::num::NonZeroUsize::new(256).unwrap());
        let mut copied = 0u64;
        let jobs1 = code_jobs(&doc, &antheia_theme::DARK, &mut snapshots, &mut copied);
        assert!(copied > 0, "首次调度必须复制（前置条件）");
        let sources1: Vec<_> = jobs1.iter().map(|(_, k)| k.source.clone()).collect();

        let copied_after_first = copied;
        let jobs2 = code_jobs(&doc, &antheia_theme::DARK, &mut snapshots, &mut copied);
        assert_eq!(jobs1.len(), jobs2.len());
        assert_eq!(
            copied, copied_after_first,
            "内容未变时不许再复制源码"
        );
        for ((_, k2), a1) in jobs2.iter().zip(&sources1) {
            assert!(
                Arc::ptr_eq(&k2.source, a1),
                "同 chash 必须复用同一个 Arc（零复制）"
            );
        }
    }

    /// 内容变了 → chash 变 → 新快照、旧快照保留（别的块还在用）。
    #[test]
    fn an_edited_block_gets_a_fresh_snapshot() {
        let mut doc = doc_with_code();
        let mut snapshots = lru::LruCache::new(std::num::NonZeroUsize::new(256).unwrap());
        let mut copied = 0u64;
        let jobs1 = code_jobs(&doc, &antheia_theme::DARK, &mut snapshots, &mut copied);
        let old_arc = jobs1[0].1.source.clone();

        // 改第一个代码块的内容（找到它的源码区间，替换一个字符）
        let (start, end) = {
            let b = &doc.block_doc().blocks[0];
            (b.src.start, b.src.end)
        };
        doc.replace(start, end, "```rust
let a = 100;
```
");
        let jobs2 = code_jobs(&doc, &antheia_theme::DARK, &mut snapshots, &mut copied);
        assert_ne!(jobs2[0].1.chash, jobs1[0].1.chash, "内容变了 chash 必须变");
        assert!(
            !Arc::ptr_eq(&old_arc, &jobs2[0].1.source),
            "新内容必须有新快照"
        );
        // 第二个未变的块仍复用旧快照
        assert!(
            Arc::ptr_eq(&jobs1[1].1.source, &jobs2[1].1.source),
            "未变的第二个块必须复用快照"
        );
    }
}
