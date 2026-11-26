//! 高亮快照复用的单元测试：未改代码块复用同一 Arc、改过的块重新生成。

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
    let doc = doc_with_code();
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
