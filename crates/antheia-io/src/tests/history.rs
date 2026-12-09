use crate::history::History;
use std::path::Path;

fn only_history_dir(root: &std::path::Path) -> std::path::PathBuf {
    std::fs::read_dir(root)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
}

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
    h.try_moved(a, b).unwrap();
    assert!(h.list(a).is_empty());
    assert_eq!(h.list(b).len(), 1);
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn concurrent_same_timestamp_records_leave_only_complete_snapshots() {
    let (history, root) = store("same-time-concurrent");
    let doc = Path::new("/notes/same-time.md");
    let mut workers = Vec::new();
    for index in 0..24 {
        let history = history.clone();
        workers.push(std::thread::spawn(move || {
            history
                .record_at(doc, &format!("snapshot-{index}"), 10_000_000)
                .unwrap();
        }));
    }
    for worker in workers {
        worker.join().unwrap();
    }

    let versions = history.list(doc);
    assert!(versions.len() >= 1);
    for version in versions {
        let text = history.load(doc, version.at).unwrap();
        assert!(text.starts_with("snapshot-"));
    }
    assert!(
        std::fs::read_dir(only_history_dir(&root))
            .unwrap()
            .all(|entry| !entry.unwrap().file_name().to_string_lossy().ends_with(".tmp"))
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn same_timestamp_record_preserves_the_existing_snapshot() {
    let (history, root) = store("same-time");
    let doc = Path::new("/notes/same-time-sequential.md");
    history.record_at(doc, "first", 10_000).unwrap();
    history.record_at(doc, "second", 10_000).unwrap();

    let versions = history.list(doc);
    assert_eq!(versions.len(), 2);
    assert_eq!(history.load(doc, versions[0].at).unwrap(), "second");
    assert_eq!(history.load(doc, versions[1].at).unwrap(), "first");
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn document_path_case_is_distinct_on_case_sensitive_platforms() {
    let (history, root) = store("case-sensitive");
    let upper = Path::new("/notes/Case.md");
    let lower = Path::new("/notes/case.md");
    history.record_at(upper, "upper", 1_000).unwrap();
    history.record_at(lower, "lower", 1_000).unwrap();

    if !cfg!(windows) {
        assert_eq!(history.load(upper, 1_000).unwrap(), "upper");
        assert_eq!(history.load(lower, 1_000).unwrap(), "lower");
        assert_eq!(history.list(upper).len(), 1);
        assert_eq!(history.list(lower).len(), 1);
    } else {
        assert_eq!(history.list(upper), history.list(lower));
    }
    std::fs::remove_dir_all(root).ok();
}
