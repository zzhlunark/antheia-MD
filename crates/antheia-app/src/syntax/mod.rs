//! 代码块语法高亮：后台调度、按块缓存与增量复用。

use std::{collections::HashMap, sync::Arc};

use crate::editor::Editor;
use gpui::{Context, Task};

#[cfg(feature = "syntax")]
mod highlight;
#[cfg(feature = "syntax")]
use highlight::*;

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

#[cfg(all(test, feature = "syntax"))]
mod tests;

#[cfg(all(test, feature = "syntax"))]
mod snapshot_tests;
