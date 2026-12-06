use crate::plain_path;
use std::path::{Path, PathBuf};

#[test]
fn strips_verbatim_prefix() {
    assert_eq!(plain_path(Path::new(r"\\?\E:\desktop\a.md")), PathBuf::from(r"E:\desktop\a.md"));
    assert_eq!(plain_path(Path::new(r"\\?\UNC\srv\share\a.md")), PathBuf::from(r"\\srv\share\a.md"));
    assert_eq!(plain_path(Path::new(r"E:\desktop")), PathBuf::from(r"E:\desktop"));
}

#[test]
fn keeps_prefix_when_needed() {
    assert_eq!(plain_path(Path::new(r"\\?\E:\a\con.md")), PathBuf::from(r"\\?\E:\a\con.md"));
    assert_eq!(plain_path(Path::new(r"\\?\E:\a\b. ")), PathBuf::from(r"\\?\E:\a\b. "));
    assert_eq!(plain_path(Path::new(r"\\?\Volume{x}\a")), PathBuf::from(r"\\?\Volume{x}\a"));
}
