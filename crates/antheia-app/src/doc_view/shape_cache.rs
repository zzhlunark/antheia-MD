//! shaping 缓存：按行内容 / 宽度 / 主题代次键控的 LRU，带命中统计。

use super::*;

/// shape 缓存上限。5000 行的文档，滚动时同时只需要百来个行。
// WrappedLine 保存字形映射和字体数据，单项远大于源码字节。
// 4096 项在长文档滚动后会常驻几十 MB；视口只需要几十项，保留 512
// 足够覆盖快速滚动的热区，也避免缓存成为大文档的主要内存来源。
pub(crate) const SHAPE_CACHE_MAX: usize = 512;

/// `==高亮==` 的底色不透明度。
/// 和背景分不开。用**主题强调色**而不是固定黄，是为了跟随用户选的
/// 主题 —— 深色主题下固定黄色会刺眼。

// ═══════════════════════════════════════════════════════════════
//  shape 缓存
// ═══════════════════════════════════════════════════════════════

/// 缓存键。**少一个字段就会在对应变化后画出旧内容**，所以逐项列全。
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ShapeKey {
    pub(crate) line: u32,
        pub(crate) text_hash: u64,
    /// 文本相同但粗体、代码、链接等样式改变时也必须重新 shaping。
    pub(crate) style_hash: u64,
        pub(crate) width: u32,
        pub(crate) font_size: u32,
        pub(crate) theme_epoch: u32,
        pub(crate) font_epoch: u32,
        pub(crate) view_mode: u32,
    /// 子槽位：0 = 整行排版，`col + 1` = 表格第 `col` 个单元格。
        /// 必须单列一个字段。曾经用 `line + col * 0x4000_0000` 硬凑出一个
        /// 一旦撞上就会拿 A 行的字形去画 B 行。
    pub(crate) sub: u32,
}

/// FNV-1a。够快、够散，且不引依赖。
pub(crate) fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x1000_0000_01b3);
    }
    h
}

pub(crate) fn run_hash(runs: &[antheia_layout::RunSpec]) -> u64 {
    runs.iter().fold(0xcbf2_9ce4_8422_2325, |h, run| {
        let kind = match run.kind {
            SpanKind::Plain => 0,
            SpanKind::Heading(level) => 8 + level as u64,
            SpanKind::Marker => 1,
            SpanKind::Quote => 2,
            SpanKind::InlineCode => 3,
            SpanKind::Literal => 4,
            SpanKind::Html => 5,
            SpanKind::Footnote => 6,
        };
        (h ^ run.len as u64 ^ (kind << 32) ^ ((run.style.key() as u64) << 40))
            .wrapping_mul(0x1000_0000_01b3)
    })
}

pub(crate) struct ShapeCache {
    /// PERF-06：真 LRU（`get` 即提升到最近使用）。
                /// 长文档来回滚两趟，首尾两端的 shape 反复重建。
    /// `lru` crate 已在依赖树里（media 的位图缓存用它）。
    map: lru::LruCache<ShapeKey, Rc<Vec<WrappedLine>>>,
        pub(crate) stats: crate::cache_stats::CacheStats,
}

impl Default for ShapeCache {
    fn default() -> Self {
        Self {
            // ⚠️ 不能用 LruCache::default()：它的容量是 0，put 进去的
            // 项立刻被淘汰，缓存等于不存在（全 miss 的静默退化）。
            map: lru::LruCache::new(
                std::num::NonZeroUsize::new(SHAPE_CACHE_MAX)
                    .expect("SHAPE_CACHE_MAX > 0"),
            ),
            stats: crate::cache_stats::CacheStats::default(),
        }
    }
}

impl ShapeCache {
    pub(crate) fn get(&mut self, key: ShapeKey) -> Option<Rc<Vec<WrappedLine>>> {
        // lru 的 `get` 自带提升：命中即成为最近使用
        if let Some(v) = self.map.get(&key) {
            self.stats.hit();
            return Some(v.clone());
        }
        self.stats.miss();
        None
    }

    pub(crate) fn put(&mut self, key: ShapeKey, value: Rc<Vec<WrappedLine>>) {
        // 容量满时 lru 自动淘汰最久未使用的项。`push` 会返回被挤出的那一对
        // （键相同 = 只是覆盖旧值，不是淘汰），据此记 eviction。
        if let Some((evicted_key, _)) = self.map.push(key, value)
            && evicted_key != key
        {
            self.stats.evict();
        }
        self.stats.entries = self.map.len();
    }

    pub(crate) fn hit_rate(&self) -> f32 {
        self.stats.hit_rate()
    }
}
