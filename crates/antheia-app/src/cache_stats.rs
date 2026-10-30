//! 缓存统计的统一口径（PERF-09）。
//!
//! ## 为什么要统一
//!
//! 四个缓存（shape / syntax / math / media）各自有容量和淘汰策略，但
//! **没有一个共同的「命中、重建、驻留」口径**。结果是调容量只能凭感觉：
//! 「shape 缓存 512 够不够」这种问题，早先只能看 `cache=xx%` 一个数字
//! （而且那个数字只有 shape 有），另外三个完全是黑箱。
//!
//! 这里只做一件事：**同名字段、同一语义**。各缓存自己持一个实例，
//! 各自累加，角标与日志按需汇总 —— 不做全局注册表，不做跨线程收集。
//!
//! ## 为什么不做成 trait / 泛型
//!
//! 四个缓存的键值类型、淘汰时机、容量单位（条 / 字节）都不同，
//! 抽一个 trait 只会得到四个 `impl` 里各写一遍累加。这里就是一个
//! 纯数据 struct + 几个 `#[inline]` 累加方法，谁有统计需求谁持一个。

/// 一个缓存的运行统计。
///
/// 全部字段都是**累计值**（自进程启动或自上次 `reset`），不是瞬时值。
/// 这样「命中率」只需要两次读数相减，不需要滑动窗口。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    /// 命中次数（直接拿到已有结果，没重算）
    pub hits: u64,
    /// 未命中次数（重算了）
    pub misses: u64,
    /// 被淘汰的次数（容量或预算挤出去的）
    pub evictions: u64,
    /// 当前驻留的条目数
    pub entries: usize,
    /// 当前驻留的字节数。**只对按字节计预算的缓存有意义**
    /// （media 的位图、math 的排版结果）；按条数计的缓存填 0。
    pub bytes: usize,
}

impl CacheStats {
    /// 记一次命中。热路径调用，`#[inline]` 保证不额外压栈。
    #[inline]
    pub fn hit(&mut self) {
        self.hits += 1;
    }

    /// 记一次未命中。
    #[inline]
    pub fn miss(&mut self) {
        self.misses += 1;
    }

    /// 记一次淘汰。
    #[inline]
    pub fn evict(&mut self) {
        self.evictions += 1;
    }

    /// 命中率 `0.0..=1.0`。一次都没查过时返回 0（不是 NaN）。
    pub fn hit_rate(&self) -> f32 {
        let total = self.hits + self.misses;
        if total == 0 {
            return 0.0;
        }
        self.hits as f32 / total as f32
    }

    /// 总查询次数。
    pub fn lookups(&self) -> u64 {
        self.hits + self.misses
    }

    /// 角标/日志用的一行摘要，例如 `syntax 87% (1.2k/1.4k)`。
    pub fn summary(&self, label: &str) -> String {
        if self.lookups() == 0 {
            return format!("{label} -");
        }
        format!(
            "{label} {:.0}% ({}/{})",
            self.hit_rate() * 100.0,
            compact(self.hits),
            compact(self.lookups())
        )
    }

    /// 把驻留规模并进一行（`bytes > 0` 时按 KB 报，否则按条数）。
    pub fn residency(&self) -> String {
        if self.bytes > 0 {
            format!("{}KB/{}", self.bytes / 1024, self.entries)
        } else {
            format!("{}", self.entries)
        }
    }
}

/// 大数字压缩成 `1.2k` / `3.4M`，角标一行放得下。
fn compact(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        format!("{n}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_untouched_cache_reports_zero_rate_not_nan() {
        let s = CacheStats::default();
        assert_eq!(s.hit_rate(), 0.0);
        assert_eq!(s.lookups(), 0);
        assert_eq!(s.summary("shape"), "shape -");
    }

    #[test]
    fn counters_add_up_and_the_rate_is_hits_over_lookups() {
        let mut s = CacheStats::default();
        for _ in 0..7 {
            s.hit();
        }
        for _ in 0..3 {
            s.miss();
        }
        s.evict();
        assert_eq!(s.lookups(), 10);
        assert!((s.hit_rate() - 0.7).abs() < 1e-6);
        assert_eq!(s.evictions, 1);
        assert_eq!(s.summary("shape"), "shape 70% (7/10)");
    }

    /// 角标只有一行位置，大数字必须压缩。
    #[test]
    fn big_counts_are_compacted_for_the_badge() {
        let mut s = CacheStats::default();
        for _ in 0..1234 {
            s.hit();
        }
        for _ in 0..56 {
            s.miss();
        }
        assert_eq!(s.summary("shape"), "shape 96% (1.2k/1.3k)");
    }

    /// 驻留口径：按字节计的报 KB，按条数计的只报条数。
    #[test]
    fn residency_reports_bytes_when_the_cache_tracks_them() {
        let count_only = CacheStats { entries: 12, ..Default::default() };
        assert_eq!(count_only.residency(), "12");
        let byte_based = CacheStats { entries: 3, bytes: 40 * 1024, ..Default::default() };
        assert_eq!(byte_based.residency(), "40KB/3");
    }
}
