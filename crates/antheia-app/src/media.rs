use std::{
    collections::{HashMap, HashSet},
    io::Cursor,
    num::NonZeroUsize,
    path::PathBuf,
    sync::{Arc, OnceLock},
};

use antheia_markdown::BlockKind;
use gpui::{Context, RenderImage, Task};
use lru::LruCache;

use crate::editor::{Editor, ViewMode};

const CACHE_BYTES: usize = 64 * 1024 * 1024;
const MAX_SIDE: u32 = 2048;
/// 远程图片**原始字节**缓存的预算。独立于位图缓存（64MiB）：
/// 位图键含内容宽度，窗口一缩放键就变 —— 字节层不跟着变，
/// 缩放只重解码（几 ms）而不重下载。
const REMOTE_BYTES_BUDGET: usize = 16 * 1024 * 1024;
/// 同时在下载的远程图片上限。与本地渲染的 2 任务上限分开计 ——
/// 网络慢，不该挤占数学/表格渲染的配额。
const REMOTE_MAX_FETCHING: usize = 2;
/// 网络失败后的重试间隔。离线/超时不该被记住一辈子 ——
/// 与位图缓存的**永久** Err 负缓存不同：图是坏的重试没意义，
/// 网络是坏的过一会儿就好了。
const REMOTE_RETRY_TTL: std::time::Duration = std::time::Duration::from_secs(30);

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
enum Source {
    Math(String),
    Mermaid(String),
    Image(PathBuf),
    Svg(PathBuf),
    /// 远程图片。键是完整 URL —— 高度迁移（`sync_media_heights`）
    /// 按 Source 键比对，URL 相同就继承旧高度。
    RemoteUrl(String),
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct Key {
    source: Source,
    width: u32,
    font_size: u32,
    color: [u8; 3],
    dark: bool,
}

pub struct Bitmap {
    pub image: Arc<RenderImage>,
    pub width: f32,
    pub height: f32,
    bytes: usize,
}

struct Entry {
    key: Key,
    width: f32,
    height: f32,
}

fn block_source(
    block: &antheia_markdown::Block,
    block_text: &str,
    base: &std::path::Path,
) -> Option<Source> {
    match &block.kind {
        BlockKind::MathBlock => Some(Source::Math(block.literal.clone())),
        #[cfg(feature = "mermaid")]
        BlockKind::Mermaid => Some(Source::Mermaid(block.literal.clone())),
        BlockKind::Paragraph if block_text.trim_start().starts_with("![") => {
            antheia_markdown::standalone_image(block_text).and_then(|path| {
                // 远程图片：**只放行 http/https**。其余带 scheme 的
                // （ftp/file/…）和 `data:` 一律不认 —— `data:` 内嵌的
                // base64 大图没有编辑价值，还会吃掉整个字节缓存预算。
                if path.starts_with("http://") || path.starts_with("https://") {
                    return Some(Source::RemoteUrl(path));
                }
                if path.contains("://") || path.starts_with("data:") {
                    return None;
                }
                let full = base.join(path);
                if full.extension().and_then(|s| s.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("svg")) {
                    Some(Source::Svg(full))
                } else { Some(Source::Image(full)) }
            })
        }
        _ => None,
    }
}

pub struct MediaState {
    cache: LruCache<Key, Result<Arc<Bitmap>, String>>,
    entries: HashMap<usize, Entry>,
    requests: HashMap<Key, Task<()>>,
    bytes: usize,
    generation: u64,
    /// 远程图片的原始字节，按 URL 键。下载成功后**无条件**写入 ——
    /// 字节与文档状态无关，不存在「过期」；打字把 revision 顶上去
    /// 也只影响位图入缓存，不影响字节层（见完成回调里的注释）。
    remote_bytes: LruCache<String, Arc<Vec<u8>>>,
    remote_byte_count: usize,
    /// 正在下载的 URL。**不随文档 generation 清空**（`requests` 会 ——
    /// 打字每个键都改 generation），否则同一 URL 会并发重复下载。
    remote_fetching: HashSet<String>,
    /// 网络失败的负缓存，带 TTL（`REMOTE_RETRY_TTL`）。
    remote_failed: HashMap<String, std::time::Instant>,
    /// PERF-09：统一口径的统计。命中/淘汰/驻留都在这里；
    /// 「未命中」= 一次解码（`insert` 时计），因为位图的 miss 必然
    /// 触发一次读取 + 解码，那是这个缓存真正在省的代价。
    pub stats: crate::cache_stats::CacheStats,
    /// 命中次数单独放 `Cell`：`bitmap()` 是 `&self`（绘制路径要它），
    /// 而 `CacheStats` 要 `&mut` 才能累加。合并发生在
    /// [`MediaState::cache_stats`]。
    hits: std::cell::Cell<u64>,
}

impl Default for MediaState {
    fn default() -> Self {
        Self {
            cache: LruCache::new(NonZeroUsize::new(128).unwrap()),
            entries: HashMap::new(),
            requests: HashMap::new(),
            bytes: 0,
            generation: u64::MAX,
            remote_bytes: LruCache::new(NonZeroUsize::new(64).unwrap()),
            remote_byte_count: 0,
            remote_fetching: HashSet::new(),
            remote_failed: HashMap::new(),
            stats: crate::cache_stats::CacheStats::default(),
            hits: std::cell::Cell::new(0),
        }
    }
}

impl MediaState {
    fn insert(&mut self, key: Key, value: Result<Arc<Bitmap>, String>) {
        self.stats.miss();
        if let Ok(image) = &value {
            self.bytes += image.bytes;
        }
        if let Some((_, Ok(old))) = self.cache.push(key, value) {
            self.bytes -= old.bytes;
        }
        while self.bytes > CACHE_BYTES {
            if let Some((_, Ok(old))) = self.cache.pop_lru() {
                self.bytes -= old.bytes;
                self.stats.evict();
            } else if self.cache.is_empty() {
                break;
            }
        }
        self.stats.entries = self.cache.len();
        self.stats.bytes = self.bytes;
    }

    /// PERF-09：把 `Cell` 里的命中数并进统计快照，供角标/日志读取。
    pub fn cache_stats(&self) -> crate::cache_stats::CacheStats {
        let mut s = self.stats;
        s.hits = self.hits.get();
        s
    }

    /// 记下一次远程下载的字节（LRU + 字节预算，模式与 `insert` 相同）。
    fn remember_remote_bytes(&mut self, url: String, bytes: Arc<Vec<u8>>) {
        self.remote_byte_count += bytes.len();
        if let Some((_, old)) = self.remote_bytes.push(url, bytes) {
            self.remote_byte_count -= old.len();
        }
        while self.remote_byte_count > REMOTE_BYTES_BUDGET {
            match self.remote_bytes.pop_lru() {
                Some((_, old)) => self.remote_byte_count -= old.len(),
                None => break,
            }
        }
    }

    /// F-07：这个块的媒体是不是**本地位图**。是就返回原文件路径。
    ///
    /// 裁剪只对本地位图开放：远程图没有文件可裁，SVG/公式/Mermaid
    /// 不是位图语义（它们是矢量渲染结果）。返回 `None` = 不给裁剪入口。
    pub fn local_image_path(&self, owner: usize) -> Option<std::path::PathBuf> {
        match &self.entries.get(&owner)?.key.source {
            Source::Image(path) => Some(path.clone()),
            _ => None,
        }
    }

    pub fn bitmap(&self, owner: usize) -> Option<Arc<Bitmap>> {
        let key = &self.entries.get(&owner)?.key;
        match self.cache.peek(key) {
            Some(Ok(bitmap)) => {
                self.hits.set(self.hits.get() + 1);
                Some(bitmap.clone())
            }
            // 负缓存（解码失败）也算命中：它省掉的正是那次重试
            Some(Err(_)) => {
                self.hits.set(self.hits.get() + 1);
                None
            }
            None => None,
        }
    }

    /// 未激活的媒体块：渲染结果**代替**源码显示（源码行整块让位）。
    pub fn is_displayed(&self, owner: usize, active: Option<usize>, mode: ViewMode) -> bool {
        mode != ViewMode::Source && active != Some(owner) && self.bitmap(owner).is_some()
    }

    /// 激活的媒体块：源码在上、渲染结果**保留**在源码之下（STABILITY R2）。
    ///
    /// 早先激活即「只剩源码」（`is_displayed` 为假就什么都不画），光标一进
    /// 图片 / 公式块，块高从几百像素塌成一行源码，下方内容整体上窜、视角
    /// 跟着跳 —— 用户报的「图片、公式混用时字段偏移」的主要来源。现在激活
    /// 只多出源码那几行，渲染结果原地不动。
    pub fn renders_below(&self, owner: usize, active: Option<usize>, mode: ViewMode) -> bool {
        mode == ViewMode::Edit && active == Some(owner) && self.bitmap(owner).is_some()
    }

    /// 测试专用：某个 URL 是否处于「网络失败、等待重试」状态。
    #[cfg(test)]
    pub(crate) fn remote_failed_contains(&self, url: &str) -> bool {
        self.remote_failed
            .get(url)
            .is_some_and(|t| t.elapsed() < REMOTE_RETRY_TTL)
    }

    /// 测试专用：在途下载数。
    #[cfg(test)]
    pub(crate) fn remote_fetching_len(&self) -> usize {
        self.remote_fetching.len()
    }

    /// 测试专用：字节缓存条数。
    #[cfg(test)]
    pub(crate) fn remote_bytes_len(&self) -> usize {
        self.remote_bytes.len()
    }
}

impl Editor {
    pub fn sync_media_heights(&mut self) {
        let generation = self.doc.generation();
        if self.media.generation != generation {
            // 文本编辑会重排块下标；未改动的媒体高度必须迁移，否则滚动位置会跳变。
            let previous: HashMap<_, _> = self
                .media
                .entries
                .drain()
                .map(|(_, entry)| (entry.key.source.clone(), entry))
                .collect();
            if !previous.is_empty() {
                let base = self
                    .path
                    .as_ref()
                    .and_then(|p| p.parent())
                    .unwrap_or(std::path::Path::new("."));
                for (owner, block) in self.doc.block_doc().blocks.iter().enumerate() {
                    if let Some(source) = block_source(block, &self.doc.source_range(block.src.clone()), base)
                        && let Some(old) = previous.get(&source)
                    {
                        self.media.entries.insert(
                            owner,
                            Entry {
                                key: old.key.clone(),
                                width: old.width,
                                height: old.height,
                            },
                        );
                    }
                }
            }
            self.media.requests.clear();
            self.media.generation = generation;
        }
        let active = self.doc.active_block();
        let mut heights = Vec::new();
        // 激活块（STABILITY R2）：源码行保持自然高度，渲染结果的高度
        // **追加**在块的最后一行之后。
        let mut extras = Vec::new();
        if self.view_mode != ViewMode::Source {
            for (&owner, entry) in &self.media.entries {
                if self.media.bitmap(owner).is_none() {
                    continue;
                }
                let is_active = active == Some(owner);
                // 激活块只在编辑视图里「源码 + 渲染」并排；阅读 / 分栏没有
                // 光标语义，`active_block` 即使有值也按未激活处理。
                if is_active && self.view_mode != ViewMode::Edit {
                    continue;
                }
                let Some(block) = self.doc.block_doc().blocks.get(owner) else {
                    continue;
                };
                let lo = self
                    .doc
                    .layout()
                    .units
                    .partition_point(|u| u.src_start + u.byte_len < block.src.start);
                let scale = (self.content_width / entry.width).min(1.0);
                let rendered = entry.height * scale + 16.0;
                let mut first = true;
                let mut last_line = None;
                for unit in self.doc.layout().units.iter().skip(lo) {
                    if unit.src_start > block.src.end {
                        break;
                    }
                    if unit.owner != owner {
                        continue;
                    }
                    for line in unit.line_start..unit.line_start + unit.line_count {
                        last_line = Some(line);
                        if !is_active {
                            heights.push((line, if first { rendered } else { 0.0 }));
                        }
                        first = false;
                    }
                }
                if is_active && let Some(line) = last_line {
                    extras.push((line, rendered));
                }
            }
        }
        heights.sort_unstable_by_key(|(line, _)| *line);
        extras.sort_unstable_by_key(|(line, _)| *line);
        self.doc.set_display_heights(&heights);
        self.doc.set_display_extras(&extras);
    }

    /// 媒体渲染结果在窗口里的矩形 `(x, y, w, h)`。
    ///
    /// 绘制、缩放手柄命中、裁剪框命中**全部读这一个函数** —— 早先三处各写
    /// 一份「`y_top + 8` + 按宽度属性缩放」，R2 让激活块的图片落到源码行
    /// 之下以后，三份公式必然分叉。
    ///
    /// 未激活：图片占整行，从 `y_top + 8` 起；激活：图片在本行源码之下，
    /// 从 `y_top + 行高 − 追加高 + 8` 起（追加高只挂在块的最后一行上，其余
    /// 行返回 `None`）。
    pub(crate) fn media_image_rect(&self, row: &crate::editor::PaintedRow) -> Option<(f32, f32, f32, f32)> {
        let owner = row.plan.block_index;
        let active = self.doc.active_block();
        let displayed = self.media.is_displayed(owner, active, self.view_mode);
        let extra = if !displayed && self.media.renders_below(owner, active, self.view_mode) {
            self.doc.display_extra_of(row.line)
        } else {
            0.0
        };
        if !displayed && extra <= 0.0 {
            return None;
        }
        let bitmap = self.media.bitmap(owner)?;
        let max_w = row.box_.content_width;
        // 宽度属性读**整块**源码：激活的多行块里，最后一行（`$$` 之类）
        // 并不含 `{width=N%}`。
        let src = self
            .doc
            .block_doc()
            .blocks
            .get(owner)
            .map(|b| self.doc.source_range(b.src.clone()))
            .unwrap_or_default();
        let target_w = match crate::image_resize::parse_width_attr(&src) {
            Some(attr) => max_w * attr.percent / 100.0,
            None => max_w,
        };
        // 图片本身比目标窄时**不放大**：矢量/小图拉大会糊
        let scale = (target_w / bitmap.width).min(1.0).max(0.01);
        let width = bitmap.width * scale;
        let left = row.box_.text_left + (row.box_.content_width - width) * 0.5;
        let top = if displayed {
            row.box_.y_top + 8.0
        } else {
            row.box_.y_top + row.box_.height - extra + 8.0
        };
        Some((left, top, width, bitmap.height * scale))
    }

    /// 为可见块请求媒体。返回值表示本帧是否新增/变更了 `entries`
    /// （缓存命中的块会立刻拿到尺寸）—— 调用方据此决定要不要再同步一次
    /// 高度，避免每帧把同一份高度表重复算两遍。
    pub fn request_visible_media(&mut self, owners: &[usize], cx: &mut Context<Self>) -> bool {
        if self.view_mode == ViewMode::Source {
            return false;
        }
        let mut entries_changed = false;
        let color = self.theme.text;
        let epoch = self.document_epoch;
        let revision = self.doc.revision();
        for &owner in owners {
            let Some(block) = self.doc.block_doc().blocks.get(owner) else {
                continue;
            };
            let base = self
                .path
                .as_ref()
                .and_then(|p| p.parent())
                .unwrap_or(std::path::Path::new("."));
            let source = block_source(block, &self.doc.source_range(block.src.clone()), base);
            let Some(source) = source else {
                continue;
            };
            let key = Key {
                source,
                width: self.content_width.ceil().clamp(1.0, MAX_SIDE as f32) as u32,
                font_size: self.theme.typography.body_size.to_bits(),
                color: [color.r, color.g, color.b],
                dark: self.theme.appearance == antheia_theme::Appearance::Dark,
            };
            if self
                .media
                .entries
                .get(&owner)
                .is_some_and(|entry| entry.key != key)
            {
                self.media.entries.remove(&owner);
                entries_changed = true;
            }
            if let Some(result) = self.media.cache.get(&key) {
                if let Ok(bitmap) = result {
                    if self.media.entries.get(&owner).is_none() {
                        self.media.entries.insert(
                            owner,
                            Entry {
                                key: key.clone(),
                                width: bitmap.width,
                                height: bitmap.height,
                            },
                        );
                        entries_changed = true;
                    }
                }
                continue;
            }
            // ── 远程图片：独立的在途集合 / 并发预算 / 负缓存 ──
            let Source::RemoteUrl(url) = &key.source else {
                local_request(self, key, epoch, revision, cx);
                continue;
            };
            let url = url.clone();
            if self
                .media
                .remote_failed
                .get(&url)
                .is_some_and(|t| t.elapsed() < REMOTE_RETRY_TTL)
            {
                continue;
            }
            if self.media.remote_fetching.contains(&url)
                || self.media.remote_fetching.len() >= REMOTE_MAX_FETCHING
            {
                continue;
            }
            // 字节层命中就不用走网络，只重解码（窗口缩放改宽度后的常态）。
            let cached_bytes = self.media.remote_bytes.peek(&url).cloned();
            self.media.remote_fetching.insert(url.clone());
            let task_key = key.clone();
            let width = key.width;
            // 句柄必须 **detach**：gpui 的 Task 被 drop 是**取消**不是分离
            // （async_task 的语义），不 detach 的话下载活不过这一帧。
            // 在途判定靠 `remote_fetching`，收尾靠完成回调里的 remove；
            // 不能塞进 `requests` —— 那个表会随 generation 清空，清空
            // 就是在途判定失效（并发重复下载）。
            cx.spawn(async move |this, cx| {
                let task_url = url.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        std::panic::catch_unwind(move || {
                            let bytes = match cached_bytes {
                                Some(bytes) => bytes,
                                None => Arc::new(crate::http::fetch_image(&task_url)?),
                            };
                            let bitmap = decode_remote(&bytes, width)?;
                            Ok((bytes, bitmap))
                        })
                        .unwrap_or_else(|_| Err("Remote image fetch failed".to_string()))
                    })
                    .await;
                this.update(cx, |e, cx| {
                    e.media.remote_fetching.remove(&url);
                    match result {
                        Ok((bytes, bitmap)) => {
                            // 字节**无条件**入缓存：它按 URL 键、与文档无关，
                            // 没有过期可言。位图那一半才有 staleness 问题 ——
                            // 下载用了几秒、用户已经打字（revision 变了）时，
                            // 只丢位图这一半；下一帧重新请求会从 remote_bytes
                            // 解码（几 ms），**不再走网络**。
                            e.media.remember_remote_bytes(url, bytes);
                            if e.document_epoch != epoch || e.doc.revision() != revision {
                                return;
                            }
                            e.media.insert(task_key, Ok(bitmap));
                        }
                        Err(msg) => {
                            // 网络失败进 TTL 负缓存（失败当下也记，否则
                            // staleness return 会让每帧都重新发起请求）。
                            // 顺带清掉已过期的旧条目，防 URL 多了之后无限涨。
                            e.media
                                .remote_failed
                                .retain(|_, t| t.elapsed() < REMOTE_RETRY_TTL * 2);
                            e.media.remote_failed.insert(url, std::time::Instant::now());
                            let _ = msg;
                            if e.document_epoch != epoch || e.doc.revision() != revision {
                                return;
                            }
                        }
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        entries_changed
    }
}

/// 本地媒体（数学/Mermaid/本地图片/SVG）的请求路径。
///
/// 与远程路径分开是因为生命周期不同：本地渲染毫秒级、受
/// 「revision 变了就丢」约束没有代价；远程下载要几秒，必须豁免
/// （见上面的完成回调）。并发预算也是分开的。
fn local_request(editor: &mut Editor, key: Key, epoch: u64, revision: u64, cx: &mut Context<Editor>) {
    if editor.media.requests.contains_key(&key) || editor.media.requests.len() >= 2 {
        return;
    }
    let task_key = key.clone();
    let task = cx.spawn(async move |this, cx| {
        gpui::Timer::after(std::time::Duration::from_millis(180)).await;
        let work_key = task_key.clone();
        let result = cx
            .background_executor()
            .spawn(async move {
                std::panic::catch_unwind(|| render(&work_key))
                    .unwrap_or_else(|_| Err("Media render failed".into()))
            })
            .await;
        this.update(cx, |e, cx| {
            e.media.requests.remove(&task_key);
            if e.document_epoch != epoch || e.doc.revision() != revision {
                return;
            }
            e.media.insert(task_key, result);
            cx.notify();
        })
        .ok();
    });
    editor.media.requests.insert(key, task);
}

fn render(key: &Key) -> Result<Arc<Bitmap>, String> {
    let (rgba, scale) = match &key.source {
        Source::Math(latex) => {
            let svg = antheia_math::render_svg(
                latex,
                f32::from_bits(key.font_size) as f64 * 1.25,
                key.color,
            )?;
            raster_svg(&svg, key.width)?
        }
        Source::Mermaid(source) => {
            #[cfg(feature = "mermaid")]
            {
                if source.len() > 64 * 1024 {
                    return Err("Diagram exceeds 64 KiB".into());
                }
                let theme = if key.dark { "dark" } else { "default" };
                let source = format!(
                    "---\nconfig:\n  theme: {theme}\n  htmlLabels: false\n  flowchart:\n    htmlLabels: false\n---\n{source}"
                );
                let control = merman::OperationControl::new()
                    .with_deadline(std::time::Duration::from_secs(2));
                let output = merman::Renderer::new()
                    .render(merman::RenderRequest::svg(
                        &source,
                        control,
                        merman::SvgRequest::default(),
                    ))
                    .map_err(|e| e.to_string())?;
                let merman::RenderOutput::Svg(Some(output)) = output else {
                    return Err("No diagram".into());
                };
                raster_svg(output.svg(), key.width)?
            }
            #[cfg(not(feature = "mermaid"))]
            {
                let _ = source;
                return Err("Mermaid feature is disabled".into());
            }
        }
        Source::Image(path) => {
            let bytes =
                antheia_io::read_asset(path, 32 * 1024 * 1024).map_err(|e| e.to_string())?;
            decode_raster(&bytes, key.width)?
        }
        Source::Svg(path) => {
            let svg = antheia_io::read_asset(path, 8 * 1024 * 1024).map_err(|e| e.to_string())?;
            let svg = String::from_utf8(svg).map_err(|e| e.to_string())?;
            raster_svg(&svg, key.width)?
        }
        // 远程图片不走这里：它的字节在下载任务里拿，解码走 `decode_remote`。
        // `render()` 只处理「源码即字节来源」的本地媒体。
        Source::RemoteUrl(_) => unreachable!("remote images are fetched in request_visible_media"),
    };
    Ok(into_bitmap(rgba, scale))
}

/// 远程图片的解码：按**内容**（不是 URL 后缀）走位图或 SVG 光栅化。
fn decode_remote(bytes: &[u8], width: u32) -> Result<Arc<Bitmap>, String> {
    if crate::http::looks_like_svg(bytes) {
        let svg = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
        let (rgba, scale) = raster_svg(svg, width)?;
        Ok(into_bitmap(rgba, scale))
    } else {
        let (rgba, scale) = decode_raster(bytes, width)?;
        Ok(into_bitmap(rgba, scale))
    }
}

/// 测试专用：直接从字节解码（给 `--ignored` 的真网冒烟用，
/// 绕开「必须在编辑器里可见」这一层）。
#[cfg(test)]
pub(crate) fn test_decode_remote(bytes: &[u8], width: u32) -> Result<Arc<Bitmap>, String> {
    decode_remote(bytes, width)
}

/// 位图解码，与本地图片同一套限制（尺寸/内存上限 + 缩略到目标宽）。
fn decode_raster(bytes: &[u8], width: u32) -> Result<(image::RgbaImage, f32), String> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(|e| e.to_string())?;
    Ok((image.thumbnail(width, MAX_SIDE).to_rgba8(), 1.0))
}

/// RGBA → BGRA + 打包成可绘制的 `Bitmap`。渲染路径的公共收尾。
fn into_bitmap(mut rgba: image::RgbaImage, scale: f32) -> Arc<Bitmap> {
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let (width, height) = rgba.dimensions();
    let bytes = rgba.len();
    Arc::new(Bitmap {
        image: Arc::new(RenderImage::new([image::Frame::new(rgba)])),
        width: width as f32 / scale,
        height: height as f32 / scale,
        bytes,
    })
}

pub(crate) fn raster_svg(svg: &str, max_width: u32) -> Result<(image::RgbaImage, f32), String> {
    static FONTS: OnceLock<Arc<resvg::usvg::fontdb::Database>> = OnceLock::new();
    let options = resvg::usvg::Options {
        fontdb: FONTS
            .get_or_init(|| {
                let mut db = resvg::usvg::fontdb::Database::new();
                db.load_system_fonts();
                Arc::new(db)
            })
            .clone(),
        ..Default::default()
    };
    let tree = resvg::usvg::Tree::from_str(svg, &options).map_err(|e| e.to_string())?;
    let size = tree.size();
    let scale = (max_width as f32 * 2.0 / size.width())
        .min(MAX_SIDE as f32 / size.width())
        .min(MAX_SIDE as f32 / size.height())
        .min(2.0);
    let width = (size.width() * scale).ceil().max(1.0) as u32;
    let height = (size.height() * scale).ceil().max(1.0) as u32;
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err("Rendered media is too large".into());
    }
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(width, height).ok_or("Image allocation failed")?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let mut bytes = pixmap.take();
    // tiny-skia 的 RGBA 已预乘 alpha；GPUI 的图片通道接收未预乘 BGRA。
    for pixel in bytes.chunks_exact_mut(4) {
        let alpha = pixel[3] as u32;
        if alpha > 0 {
            for c in &mut pixel[..3] {
                *c = ((*c as u32 * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    let image = image::RgbaImage::from_raw(width, height, bytes).ok_or("Invalid image buffer")?;
    Ok((image, scale))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_source_routes_remote_and_rejects_other_schemes() {
        let block = antheia_markdown::Block::new(0..0, BlockKind::Paragraph);
        let base = std::path::Path::new(".");
        let src = |text: &str| block_source(&block, text, base);

        // http/https 认成 RemoteUrl
        assert_eq!(
            src("![图](https://example.com/a.png)"),
            Some(Source::RemoteUrl("https://example.com/a.png".into()))
        );
        assert_eq!(
            src("![图](http://example.com/a.png)"),
            Some(Source::RemoteUrl("http://example.com/a.png".into()))
        );
        // 其余 scheme / data: 一律不认（不崩、也不当本地路径去读盘）
        assert_eq!(src("![图](ftp://example.com/a.png)"), None);
        assert_eq!(src("![图](file:///etc/passwd)"), None);
        assert_eq!(src("![图](data:image/png;base64,iVBOR)"), None);
        // 本地路径照旧
        assert!(matches!(
            src("![图](local.png)"),
            Some(Source::Image(_))
        ));
        assert!(matches!(src("![图](vec.svg)"), Some(Source::Svg(_))));
    }

    #[test]
    fn math_raster_is_nonblank_and_bounded() {
        let key = Key {
            source: Source::Math(r"\frac{a}{b}+x^2".into()),
            width: 600,
            font_size: 16.0f32.to_bits(),
            color: [230, 220, 210],
            dark: true,
        };
        let bitmap = render(&key).unwrap();
        assert!(bitmap.width > 10.0 && bitmap.height > 10.0);
        assert!(
            bitmap
                .image
                .as_bytes(0)
                .unwrap()
                .chunks_exact(4)
                .any(|p| p[3] != 0)
        );
        assert!(bitmap.bytes <= MAX_SIDE as usize * MAX_SIDE as usize * 4);
    }
    #[cfg(feature = "mermaid")]
    #[test]
    fn mermaid_raster_contains_real_pixels() {
        let key = Key {
            source: Source::Mermaid("flowchart LR\nA[Start] --> B[Done]".into()),
            width: 600,
            font_size: 16.0f32.to_bits(),
            color: [0, 0, 0],
            dark: false,
        };
        let bitmap = render(&key).unwrap();
        assert!(
            bitmap
                .image
                .as_bytes(0)
                .unwrap()
                .chunks_exact(4)
                .any(|p| p[3] != 0)
        );
    }

    /// F-09：常用 Mermaid 图表类型覆盖。
    ///
    /// 按使用频率排的八类（Mermaid 官方文档的排序基本就是使用频率）。
    /// 每类要求：渲染成功且产出**非空**像素 —— 空图（解析成空白画布）
    /// 比报错更隐蔽，用户看到的是「图没了」。
    #[cfg(feature = "mermaid")]
    #[test]
    fn common_mermaid_diagram_types_render_with_real_pixels() {
        let pie = "pie title 占比\n\"甲\" : 40\n\"乙\" : 60";
        let cases: [(&str, String); 8] = [
            (
                "流程图",
                "flowchart TD\nA[开始] --> B{判断}\nB -->|是| C[结束]\nB -->|否| A".into(),
            ),
            (
                "时序图",
                "sequenceDiagram\nparticipant U as 用户\nparticipant S as 服务器\nU->>S: 请求\nS-->>U: 响应".into(),
            ),
            (
                "类图",
                "classDiagram\nclass Animal {\n  +String name\n  +speak()\n}".into(),
            ),
            (
                "状态图",
                "stateDiagram-v2\n[*] --> 空闲\n空闲 --> 运行: 启动\n运行 --> [*]".into(),
            ),
            (
                "ER 图",
                "erDiagram\nUSER ||--o{ ORDER : places\nORDER ||--|{ LINE : contains".into(),
            ),
            ("饼图", pie.into()),
            (
                "甘特图",
                "gantt\ntitle 计划\nsection 一\n任务1 :a1, 2024-01-01, 3d\n任务2 :after a1, 2d".into(),
            ),
            (
                "git 图",
                "gitGraph\ncommit\nbranch dev\ncommit\ncheckout main\nmerge dev".into(),
            ),
        ];
        let mut failed: Vec<String> = Vec::new();
        for (label, src) in cases {
            let key = Key {
                source: Source::Mermaid(src),
                width: 600,
                font_size: 16.0f32.to_bits(),
                color: [0, 0, 0],
                dark: false,
            };
            match render(&key) {
                Ok(bitmap) => {
                    let has_pixels = bitmap
                        .image
                        .as_bytes(0)
                        .unwrap()
                        .chunks_exact(4)
                        .any(|p| p[3] != 0);
                    assert!(has_pixels, "[{label}] 渲染出了空白图（解析成空画布）");
                }
                Err(e) => failed.push(format!("{label}: {e}")),
            }
        }
        assert!(
            failed.is_empty(),
            "常用图表类型渲染失败：\n{}",
            failed.join("\n")
        );
    }

    /// F-09：非法 Mermaid 源码**不能 panic**，只能报错（错误由上层画
    /// 成降级提示，编辑器不受影响）。
    #[cfg(feature = "mermaid")]
    #[test]
    fn broken_mermaid_fails_gracefully() {
        let key = Key {
            source: Source::Mermaid("flowchart TD\nA -->[[[ 这不是合法语法".into()),
            width: 600,
            font_size: 16.0f32.to_bits(),
            color: [0, 0, 0],
            dark: false,
        };
        // 结果无非两种：Err（好），或渲染出空白图（也算可接受——
        // merman 对未知语法可能产出空画布）。唯独不能 panic。
        let _ = render(&key);
    }
}
