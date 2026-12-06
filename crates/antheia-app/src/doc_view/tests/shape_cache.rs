//! shaping 缓存的 LRU 淘汰与命中统计。

use super::*;

    /// 新项 —— 被摸过的必须活下来，没摸过的第二名被淘汰。早先是近似
/// FIFO：淘汰的是「最早放进来的」，长文档往返滚动时首尾两端反复重建。
#[test]
fn touching_the_oldest_entry_saves_it_from_eviction() {
    let mut cache = ShapeCache::default();
    // 填满 512 项
    for i in 0..SHAPE_CACHE_MAX as u32 {
        cache.put(
            test_shape_key(i),
            Rc::new(Vec::new()),
        );
    }
    // 摸第 0 项（最老）
    assert!(cache.get(test_shape_key(0)).is_some());

    // 放入一项新的 → 被淘汰的应该是第 1 项（没被摸过的最老者）
    cache.put(
        test_shape_key(SHAPE_CACHE_MAX as u32),
        Rc::new(Vec::new()),
    );
    assert!(
        cache.get(test_shape_key(0)).is_some(),
        "被摸过的最老项必须活下来"
    );
    assert!(
        cache.get(test_shape_key(1)).is_none(),
        "没被摸过的第二名应被淘汰"
    );
    assert!(
        cache.get(test_shape_key(SHAPE_CACHE_MAX as u32)).is_some(),
        "新项必须在"
    );
}

fn test_shape_key(line: u32) -> ShapeKey {
    ShapeKey {
        line,
        text_hash: line as u64,
        style_hash: 0,
        width: 700,
        font_size: 16,
        theme_epoch: 0,
        font_epoch: 0,
        view_mode: 0,
        sub: 0,
    }
}

/// 命中计数照常工作（PERF 线的 cache% 依赖它）。
#[test]
fn hit_and_miss_counters_track_access() {
    let mut cache = ShapeCache::default();
    let k = test_shape_key(7);
    cache.put(k, Rc::new(Vec::new()));
    let (h0, m0) = (cache.stats.hits, cache.stats.misses);
    let _ = cache.get(k);
    let _ = cache.get(test_shape_key(8));
    assert_eq!(cache.stats.hits, h0 + 1, "命中 +1");
    assert_eq!(cache.stats.misses, m0 + 1, "未命中 +1");
}

/// PERF-09：淘汰要计数，而「覆盖同一个键」不算淘汰。
        /// 把它算成淘汰会让角标上的淘汰数虚高到没有参考价值。
#[test]
fn overwriting_a_key_is_not_an_eviction() {
    let mut cache = ShapeCache::default();
    let k = test_shape_key(1);
    cache.put(k, Rc::new(Vec::new()));
    cache.put(k, Rc::new(Vec::new()));
    assert_eq!(cache.stats.evictions, 0, "覆盖同一个键不算淘汰");
    assert_eq!(cache.stats.entries, 1);
}

/// 容量满了之后继续塞新键，必须真的记到淘汰。
#[test]
fn filling_past_capacity_records_evictions() {
    let mut cache = ShapeCache::default();
    for i in 0..SHAPE_CACHE_MAX + 5 {
        cache.put(test_shape_key(i as u32), Rc::new(Vec::new()));
    }
    assert_eq!(cache.stats.entries, SHAPE_CACHE_MAX, "驻留不超过容量");
    assert_eq!(cache.stats.evictions, 5, "超出 5 个就淘汰 5 次");
}
