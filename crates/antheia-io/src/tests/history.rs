use crate::history::History;
use std::path::Path;

fn store(tag: &str) -> (History, std::path::PathBuf) {
    let root = std::env::temp_dir().join(format!("antheia-hist-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    (History::new(&root), root)
}

#[test]
fn records_loads_and_dedupes() {
    let (h, root) = store("a");
    let doc = Path::new("/notes/a.md");
    h.record_at(doc, "one", 1_000).unwrap();
    h.record_at(doc, "one", 2_000).unwrap();
    assert_eq!(h.list(doc).len(), 1);
    h.record_at(doc, "two", 10_000_000).unwrap();
    let list = h.list(doc);
    assert_eq!(list.len(), 2);
    assert_eq!(h.load(doc, list[0].at).unwrap(), "two");
    assert_eq!(h.load(doc, list[1].at).unwrap(), "one");
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn autosave_bursts_merge() {
    let (h, root) = store("b");
    let doc = Path::new("/notes/b.md");
    h.record_at(doc, "v1", 0).unwrap();
    h.record_at(doc, "v2", 10_000_000).unwrap();
    h.record_at(doc, "v3", 10_060_000).unwrap();
    let list = h.list(doc);
    assert_eq!(list.len(), 2, "五分钟内的第二次保存覆盖上一份");
    assert_eq!(h.load(doc, list[0].at).unwrap(), "v3");
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn follows_renames() {
    let (h, root) = store("c");
    let (a, b) = (Path::new("/notes/c.md"), Path::new("/notes/d.md"));
    h.record_at(a, "x", 0).unwrap();
    h.moved(a, b);
    assert!(h.list(a).is_empty());
    assert_eq!(h.list(b).len(), 1);
    std::fs::remove_dir_all(root).ok();
}
