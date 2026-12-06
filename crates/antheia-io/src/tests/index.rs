use crate::index::{initials, rank, scan};

const PATHS: &[&str] = &[
    r"C:\Users\a\Desktop\项目笔记.md",
    r"C:\Users\a\Documents\notes\meeting-2026.md",
    r"C:\Users\a\Documents\readme.md",
    r"C:\Users\a\Documents\项目\计划.md",
];

#[test]
fn pinyin_initials() {
    assert_eq!(initials("项目笔记"), "xmbj");
    assert_eq!(initials("AI 笔记"), "aibj");
}

#[test]
fn ranks_name_hits_first() {
    let r = rank(PATHS.iter().copied(), "xmbj", 5);
    assert!(r[0].to_string_lossy().ends_with("项目笔记.md"));
    let r = rank(PATHS.iter().copied(), "meet", 5);
    assert!(r[0].to_string_lossy().contains("meeting"));
    let r = rank(PATHS.iter().copied(), "项目计划", 5);
    assert!(r[0].to_string_lossy().ends_with("计划.md"), "{r:?}");
    assert!(rank(PATHS.iter().copied(), "zzzz", 5).is_empty());
}

#[test]
fn scan_skips_tool_dirs() {
    let dir = std::env::temp_dir().join(format!("antheia-index-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("node_modules")).unwrap();
    std::fs::create_dir_all(dir.join("notes")).unwrap();
    std::fs::write(dir.join("node_modules/x.md"), "").unwrap();
    std::fs::write(dir.join("notes/a.md"), "").unwrap();
    std::fs::write(dir.join("b.txt"), "").unwrap();
    let got = scan(&[dir.clone()]);
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(got.len(), 1);
    assert!(got[0].ends_with("a.md"));
}
