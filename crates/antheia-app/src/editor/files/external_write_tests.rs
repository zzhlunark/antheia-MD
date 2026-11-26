//! 文件层测试：重命名目标与预选、外部改动判定。

use super::{Editor, rename_destination, rename_seed};

fn temp_file(tag: &str, body: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("antheia-ext-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("doc.md");
    std::fs::write(&path, body).unwrap();
    path
}

fn cleanup(path: &std::path::Path) {
    let _ = std::fs::remove_file(path);
    if let Some(d) = path.parent() {
        let _ = std::fs::remove_dir(d);
    }
}

#[test]
fn rename_destination_keeps_original_extension_and_dotted_stems() {
    assert_eq!(
        rename_destination(std::path::Path::new("notes/2026.11.md"), "2027.03", false),
        std::path::PathBuf::from("notes/2027.03.md")
    );
    assert_eq!(
        rename_destination(std::path::Path::new("notes/v1.2.markdown"), "v2.0.txt", false),
        std::path::PathBuf::from("notes/v2.0.txt.markdown")
    );
    assert_eq!(
        rename_destination(std::path::Path::new("notes/README"), "CONTRIBUTING", false),
        std::path::PathBuf::from("notes/CONTRIBUTING")
    );
    // 显示扩展名时输入是完整文件名
    assert_eq!(
        rename_destination(std::path::Path::new("notes/a.md"), "b.markdown", true),
        std::path::PathBuf::from("notes/b.markdown")
    );
}

/// 显示扩展名时只预选主文件名（多点的文件名只排除最后一段扩展名）；
/// 不显示时只给主文件名并全选。区间是字节偏移，中文名也得落在边界上。
#[test]
fn rename_seed_preselects_only_the_stem() {
    let (text, sel) = rename_seed(std::path::Path::new("d/周报.2026.md"), true);
    assert_eq!(text, "周报.2026.md");
    assert_eq!(&text[sel], "周报.2026");
    let (text, sel) = rename_seed(std::path::Path::new("d/周报.md"), false);
    assert_eq!(text, "周报");
    assert_eq!(sel, 0..text.len());
    let (text, sel) = rename_seed(std::path::Path::new("d/README"), true);
    assert_eq!(&text[sel], "README");
}

/// 盘上比基准新 → 判为「被别人改过」，返回新的时间戳。
#[test]
fn a_newer_file_on_disk_counts_as_an_external_change() {
    let path = temp_file("a", "新内容");
    let now = std::fs::metadata(&path).unwrap().modified().unwrap();
    let old = now - std::time::Duration::from_secs(5);
    assert_eq!(Editor::disk_changed_since(&path, Some(old)), Some(now));
    cleanup(&path);
}

/// 没有基准时间 → 首次保存不能被误判成「被外部改过」。
#[test]
fn a_missing_baseline_never_counts_as_a_change() {
    let path = temp_file("b", "内容");
    assert_eq!(Editor::disk_changed_since(&path, None), None);
    cleanup(&path);
}

/// 盘上和基准一样新（就是我们自己刚存的）→ 不算被改过，
/// 否则每次 Ctrl+S 之后都会弹一次「文件被外部修改」。
#[test]
fn saving_ourselves_does_not_look_like_an_external_change() {
    let path = temp_file("c", "内容");
    let now = std::fs::metadata(&path).unwrap().modified().unwrap();
    assert_eq!(Editor::disk_changed_since(&path, Some(now)), None);
    cleanup(&path);
}
