//! 代码高亮的单元测试：多行高亮、编辑后 token 复用与偏移重映射。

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
