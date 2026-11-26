//! 媒体（图片 / 公式 / 图表）的位图缓存、按需加载与栅格化。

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

mod layout;
mod raster;
mod request;

pub(crate) use raster::*;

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

#[cfg(test)]
mod tests;
